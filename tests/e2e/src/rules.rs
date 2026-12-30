//! What Rattle's rules take, read from the .bzl files of a toolchain, and how that compares with what rack knows of them. Bazel does not run for it:
//! the files are read for the few forms in which they declare an attribute or a parameter, and one that is written otherwise is an error.

use std::collections::{BTreeMap, BTreeSet};

use rack_project::{ATTRIBUTES, Rule, Unsaid};
use rack_schema::LIBRARIES;
use rack_source::starlark::{Kind, Token, Value, tokens, unquoted};

/// The files that declare what the rules take, in rattle/bazel. The attributes in checked.bzl are the rules' own, but one that is not would count.
pub const RULE_FILES: [&str; 5] = ["rules.bzl", "proofs.bzl", "foreign.bzl", "limits.bzl", "checked.bzl"];

/// The rules of rules.bzl that say nothing of a crate: they link one to what is no program of Rattle's.
const OTHER_RULES: [&str; 2] = ["rattle_exports", "rattle_join"];

/// What a rule takes, each with what it is where it is not given; none where the files do not say.
pub type Takes = BTreeMap<String, Option<Value>>;

type Span = std::ops::Range<usize>;

/// A .bzl file, or several one after another.
struct Files<'a> {
    text: &'a str,
    tokens: Vec<Token<'a>>,
}

impl<'a> Files<'a> {
    fn at(&self, i: usize) -> &'a str {
        self.tokens.get(i).map_or("", |t| t.text)
    }

    fn line(&self, i: usize) -> usize {
        self.tokens.get(i).map_or(0, |t| t.line)
    }

    /// Whether a statement of a file itself starts here, and not one of a function.
    fn is_outside(&self, i: usize) -> bool {
        self.tokens.get(i).is_some_and(|t| t.kind != Kind::End && (t.at == 0 || self.text.as_bytes()[t.at - 1] == b'\n') && (i == 0 || self.tokens[i - 1].kind == Kind::End))
    }

    /// The parts of these tokens between the marks `mark` that are in no bracket among them.
    fn parts(&self, span: Span, mark: &str) -> Vec<Span> {
        let (mut parts, mut from, mut i) = (vec![], span.start, span.start);
        while i < span.end {
            if self.at(i) == mark {
                parts.push(from..i);
                from = i + 1;
            }
            i = self.tokens[i].closes.max(i) + 1;
        }
        parts.push(from..span.end);
        parts.retain(|p| !p.is_empty());
        parts
    }

    /// The inside of the bracket that opens here.
    fn inside(&self, open: usize) -> Span {
        open + 1..self.tokens[open].closes
    }

    /// The value of the statement `NAME = …` of a file itself.
    fn assigned(&self, name: &str) -> Option<Span> {
        let at = (0..self.tokens.len()).find(|i| self.at(*i) == name && self.at(i + 1) == "=" && self.is_outside(*i))?;
        let mut end = at + 2;
        while end < self.tokens.len() && self.tokens[end].kind != Kind::End {
            end = self.tokens[end].closes.max(end) + 1;
        }
        Some(at + 2..end)
    }

    /// The parameters of a function and its body.
    fn function(&self, name: &str) -> Option<(Span, Span)> {
        let at = (0..self.tokens.len()).find(|i| self.at(*i) == "def" && self.at(i + 1) == name && self.is_outside(*i))?;
        let parameters = self.inside(at + 2);
        let start = parameters.end + 2;
        let end = (start..self.tokens.len()).find(|i| self.is_outside(*i)).unwrap_or(self.tokens.len());
        Some((parameters, start..end))
    }

    /// A plain value, or that of a constant.
    fn value(&self, span: Span) -> Result<Value, String> {
        let words: Vec<&str> = self.tokens[span.clone()].iter().map(|t| t.text).collect();
        let kind = self.tokens[span.start].kind;
        let int = |text: &str| text.parse().map(Value::Int).map_err(|e| format!("line {}: {text}: {e}", self.line(span.start)));
        match (&words[..], kind) {
            (["None"], _) => Ok(Value::None),
            (["True"], _) => Ok(Value::Bool(true)),
            (["False"], _) => Ok(Value::Bool(false)),
            (["[", "]"], _) => Ok(Value::List(vec![])),
            (["{", "}"], _) => Ok(Value::Dict(vec![])),
            (["-", number], _) => int(&format!("-{number}")),
            ([number], Kind::Number) => int(number),
            ([text], Kind::Text) => Ok(Value::Text(unquoted(text))),
            ([name], Kind::Name) => self.assigned(name).ok_or(format!("line {}: no file gives {name}", self.line(span.start))).and_then(|value| self.value(value)),
            _ => Err(format!("line {}: the default {} is not one that is read here", self.line(span.start), words.join(" "))),
        }
    }

    /// The attributes of an expression: dictionaries, and names of such, between `|`.
    fn attributes(&self, span: Span) -> Result<Takes, String> {
        let mut all = Takes::new();
        for part in self.parts(span, "|") {
            let (first, line) = (self.at(part.start), self.line(part.start));
            if first == "{" && part.len() == self.inside(part.start).len() + 2 {
                for entry in self.parts(self.inside(part.start), ",") {
                    let key = self.tokens[entry.start];
                    if key.kind != Kind::Text || self.at(entry.start + 1) != ":" || self.at(entry.start + 2) != "attr" || self.at(entry.start + 5) != "(" {
                        return Err(format!("line {}: `{}` starts no attribute that is read here", key.line, key.text));
                    }
                    all.insert(unquoted(key.text), self.default_of(self.at(entry.start + 4), self.inside(entry.start + 5))?);
                }
            } else if part.len() == 1 && self.tokens[part.start].kind == Kind::Name {
                let value = self.assigned(first).ok_or(format!("line {line}: no file gives {first}"))?;
                all.extend(self.attributes(value)?);
            } else {
                return Err(format!("line {line}: `{first}` starts no attributes that are read here"));
            }
        }
        Ok(all)
    }

    /// What an attribute of this kind is where it is not given.
    fn default_of(&self, kind: &str, arguments: Span) -> Result<Option<Value>, String> {
        let given = |name: &str| self.parts(arguments.clone(), ",").into_iter().find(|a| self.at(a.start) == name && self.at(a.start + 1) == "=").map(|a| a.start + 2..a.end);
        // A label's is a target of the rules' own.
        if kind == "label" || given("mandatory").is_some() {
            return Ok(if given("default").is_some() { None } else { Some(Value::None) });
        }
        if let Some(default) = given("default") {
            // A list of the rules' own targets.
            return if kind == "label_list" { Ok(None) } else { self.value(default).map(Some) };
        }
        Ok(Some(match kind {
            "bool" => Value::Bool(false),
            "int" => Value::Int(0),
            "string" => Value::Text(String::new()),
            "string_list" | "label_list" => Value::List(vec![]),
            "string_dict" => Value::Dict(vec![]),
            other => return Err(format!("line {}: attr.{other} is not read here", self.line(arguments.start))),
        }))
    }

    /// The named parameters of a function.
    fn parameters(&self, name: &str) -> Result<Takes, String> {
        let (parameters, _) = self.function(name).ok_or(format!("no file has the function {name}"))?;
        let named = self.parts(parameters, ",").into_iter().filter(|p| self.at(p.start) != "**");
        named.map(|p| Ok((self.at(p.start).to_string(), if p.len() > 2 { Some(self.value(p.start + 2..p.end)?) } else { None }))).collect()
    }

    /// The attributes that `NAME = rule(…)` declares.
    fn rule(&self, name: &str) -> Result<Takes, String> {
        let missing = || format!("no file has the rule {name}");
        let value = self.assigned(name).filter(|v| self.at(v.start) == "rule").ok_or_else(missing)?;
        let attrs = self.parts(self.inside(value.start + 1), ",").into_iter().find(|a| self.at(a.start) == "attrs").ok_or_else(missing)?;
        self.attributes(attrs.start + 2..attrs.end)
    }

    /// The texts of the first list after these words in the body of a function.
    fn list_after(&self, function: &str, words: &[&str]) -> Result<BTreeSet<String>, String> {
        let missing = || format!("{function} has no list after `{}`", words.join(" "));
        let (_, body) = self.function(function).ok_or_else(missing)?;
        let at = body.clone().find(|i| words.iter().enumerate().all(|(n, w)| self.at(i + n) == *w)).map(|i| i + words.len()).filter(|i| self.at(*i) == "[").ok_or_else(missing)?;
        Ok(self.tokens[self.inside(at)].iter().filter(|t| t.kind == Kind::Text).map(|t| unquoted(t.text)).collect())
    }

    /// What a function itself gives the first call of `called` in it: its arguments by their names, those that have only a place as the parameters there.
    fn gives(&self, function: &str, called: &str) -> Result<BTreeSet<String>, String> {
        let missing = || format!("{function} does not call {called}");
        let (_, body) = self.function(function).ok_or_else(missing)?;
        let at = body.clone().find(|i| self.at(*i) == called && self.at(i + 1) == "(").ok_or_else(missing)?;
        let (parameters, _) = self.function(called).ok_or_else(missing)?;
        let places: Vec<&str> = self.parts(parameters, ",").iter().map(|p| self.at(p.start)).collect();
        let arguments = self.parts(self.inside(at + 1), ",");
        Ok(arguments.iter().enumerate().filter(|(_, a)| self.at(a.start) != "**").map(|(n, a)| if self.at(a.start + 1) == "=" { self.at(a.start) } else { places[n] }.to_string()).collect())
    }
}

/// What each of Rattle's rules takes that says something of a crate: its parameters, and the attributes that it passes on. `texts` are those of
/// [`RULE_FILES`], in any order.
pub fn taken_by_rules(texts: &[&str]) -> Result<BTreeMap<Rule, Takes>, String> {
    let text = texts.join("\n");
    let f = Files { text: &text, tokens: tokens(&text).map_err(|why| why.to_string())? };
    let public = |takes: Takes| takes.into_iter().filter(|(name, _)| !name.starts_with('_')).collect::<Takes>();
    // A parameter stands before the attribute that it is made into.
    let of = |rule: Rule, own: &str| Ok::<Takes, String>(public(f.rule(own)?.into_iter().chain(f.parameters(rule.name())?).collect()));
    let (library, binary) = (of(Rule::Library, "_library")?, of(Rule::Binary, "_binary")?);
    // A test takes what its harness, a program, does not get from the rule itself, and some that it keeps.
    let given = f.gives("_harness", Rule::Binary.name())?;
    let mut test: Takes = binary.iter().filter(|(name, _)| !given.contains(*name)).map(|(name, default)| (name.clone(), default.clone())).collect();
    test.extend(f.list_after(Rule::Test.name(), &["for", "key", "in"])?.into_iter().map(|name| (name, None)));
    test.extend(f.parameters(Rule::Test.name())?);
    let script = f.parameters(Rule::Script.name())?;
    for i in (0..f.tokens.len()).filter(|i| f.at(*i) == "def" && f.is_outside(*i)) {
        let name = f.at(i + 1);
        if name.starts_with("rattle_") && Rule::named(name).is_none() && name != "rattle_logic" && !OTHER_RULES.contains(&name) {
            return Err(format!("the rule {name} is new: rack has to know whether it says something of a crate"));
        }
    }
    Ok([(Rule::Library, library), (Rule::Binary, binary), (Rule::Test, test), (Rule::Script, script)].into())
}

/// Whether rack takes for the default of an attribute what the rules have for it.
fn is_default(unsaid: Unsaid, default: &Value) -> bool {
    // An empty list says as little as none, but where rack tells the two apart.
    unsaid.is(default) && (*default != Value::None || matches!(unsaid, Unsaid::Nothing | Unsaid::Empty))
}

/// In what rack's table of attributes is not that of these rules, each by its name.
pub fn undecided_attributes(rules: &BTreeMap<Rule, Takes>) -> Vec<String> {
    let mut wrong = vec![];
    for (rule, takes) in rules {
        let known: BTreeMap<&str, Unsaid> = ATTRIBUTES.iter().filter(|a| a.rules.contains(rule)).map(|a| (a.name, a.unsaid)).collect();
        for (name, default) in takes {
            match (known.get(name.as_str()), default) {
                (None, _) => wrong.push(format!("{} takes `{name}`, which rack has not decided on", rule.name())),
                (Some(unsaid), Some(default)) if !is_default(*unsaid, default) => wrong.push(format!("{} has {default} for `{name}` where it is not given, and rack takes it for {unsaid:?}", rule.name())),
                _ => {}
            }
        }
        wrong.extend(known.keys().filter(|name| !takes.contains_key(**name)).map(|name| format!("{} takes no `{name}` any more", rule.name())));
    }
    wrong
}

/// In what rack's table of Rattle's libraries is not that of a toolchain, whose rattle/library has these folders with a BUILD.bazel.
pub fn undecided_libraries(folders: &BTreeSet<String>) -> Vec<String> {
    let known: BTreeSet<String> = LIBRARIES.iter().map(|l| l.name.to_string()).collect();
    let new = folders.difference(&known).map(|name| format!("Rattle's library has `{name}`, which rack has not decided on"));
    new.chain(known.difference(folders).map(|name| format!("Rattle's library has no `{name}` any more"))).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Rules as Rattle writes them, with few attributes.
    const RULES: &str = r#"
"""Rules, with a word about _library = rule(attrs = {"no": attr.bool()})."""
load(":limits.bzl", "LIMIT_ATTRIBUTES")

_DEFAULT_FUEL = -1  # The compiler's.
_ATTRIBUTES = LIMIT_ATTRIBUTES | {
    "deps": attr.label_list(doc = "The crates, that it names.", providers = [CrateInfo]),
    "fuel": attr.int(default = _DEFAULT_FUEL),
    "proved": attr.bool(doc = "Whether.", default = True),
    "root": attr.label(allow_single_file = [".rt"], mandatory = True),
}
_LEVEL = {"o3": attr.bool()}
_library = rule(implementation = _library_impl, attrs = _ATTRIBUTES)
_binary = rule(
    implementation = _binary_impl,
    attrs = _ATTRIBUTES | _LEVEL | {"env": attr.string_dict(), "level": attr.string(values = ["", "a"])},
    executable = True,
)

def rattle_library(name, deps = [], cc_deps = None, **kwargs):
    """A crate."""
    _library(name = name, **kwargs)

def rattle_binary(name, deps = [], stack = 0, **kwargs):
    _binary(name = name, **kwargs)

def rattle_build_script(name, root = "build.rt", tags = []):
    pass

def _harness(name, root, with_tests, attributes):
    rattle_binary(name, [with_tests, "x"], root = root, **attributes)

def rattle_test(name, crate, **kwargs):
    own = {key: kwargs.pop(key) for key in ["args", "size"] if key in kwargs}
    _harness(name, "plain.rt", crate, kwargs)
"#;
    const LIMITS: &str = "LIMIT_ATTRIBUTES = {\n    \"_limits\": attr.label_list(default = [\"//bazel:\" + name for name in LIMITS]),\n}\n";

    fn shown(takes: &Takes) -> Vec<String> {
        takes.iter().map(|(name, default)| format!("{name} {}", default.as_ref().map_or("?".into(), Value::to_string))).collect()
    }

    #[test]
    fn what_the_rules_take_is_read_with_its_defaults() {
        let rules = taken_by_rules(&[RULES, LIMITS]).unwrap();
        assert_eq!(shown(&rules[&Rule::Library]), ["cc_deps None", "deps []", "fuel -1", "name ?", "proved True", "root None"]);
        assert_eq!(shown(&rules[&Rule::Binary]), ["deps []", "env {}", "fuel -1", "level \"\"", "name ?", "o3 False", "proved True", "root None", "stack 0"]);
        assert_eq!(shown(&rules[&Rule::Test]), ["args ?", "crate ?", "env {}", "fuel -1", "level \"\"", "name ?", "o3 False", "proved True", "size ?", "stack 0"]);
        assert_eq!(shown(&rules[&Rule::Script]), ["name ?", "root \"build.rt\"", "tags []"]);
    }

    #[test]
    fn what_cannot_be_read_of_the_rules_is_an_error() {
        for (from, to, want) in [
            ("_LEVEL = {\"o3\": attr.bool()}", "", "no file gives _LEVEL"),
            ("{\"o3\": attr.bool()}", "{\"o3\": _bool()}", "`\"o3\"` starts no attribute"),
            ("{\"o3\": attr.bool()}", "{\"o3\": attr.output()}", "attr.output is not read here"),
            ("{\"o3\": attr.bool()}", "dict(o3 = attr.bool())", "`dict` starts no attributes"),
            ("default = True", "default = not X", "the default not X is not one that is read here"),
            ("def rattle_test(", "def rattle_bench(name):\n    pass\n\ndef rattle_test(", "the rule rattle_bench is new"),
            ("for key in [", "for key in OWN + [", "rattle_test has no list after `for key in`"),
            ("def rattle_build_script", "def build_script", "no file has the function rattle_build_script"),
        ] {
            assert!(RULES.contains(from), "{from}");
            let e = taken_by_rules(&[&RULES.replacen(from, to, 1), LIMITS]).unwrap_err();
            assert!(e.contains(want), "{to}: {e}");
        }
    }

    // The table is held against the rules both ways, and by what an attribute is that nobody gives.
    #[test]
    fn what_rack_has_not_decided_on_and_what_is_gone_is_named() {
        let of = |unsaid: Unsaid| match unsaid {
            Unsaid::Nothing => None,
            Unsaid::False => Some(Value::Bool(false)),
            Unsaid::True => Some(Value::Bool(true)),
            Unsaid::Int(n) => Some(Value::Int(n)),
            Unsaid::Text(text) => Some(Value::Text(text.into())),
            Unsaid::Empty => Some(Value::List(vec![])),
        };
        let mut rules: BTreeMap<Rule, Takes> = Rule::ALL.into_iter().map(|rule| (rule, ATTRIBUTES.iter().filter(|a| a.rules.contains(&rule)).map(|a| (a.name.to_string(), of(a.unsaid))).collect())).collect();
        assert_eq!(undecided_attributes(&rules), Vec::<String>::new());
        let library = rules.get_mut(&Rule::Library).unwrap();
        library.insert("lto".into(), Some(Value::Bool(false)));
        library.remove("sliced");
        library.insert("proved".into(), Some(Value::Bool(false)));
        library.insert("cc_deps".into(), Some(Value::None));
        library.insert("fuel".into(), Some(Value::None));
        assert_eq!(
            undecided_attributes(&rules),
            [
                "rattle_library has None for `fuel` where it is not given, and rack takes it for Int(-1)",
                "rattle_library takes `lto`, which rack has not decided on",
                "rattle_library has False for `proved` where it is not given, and rack takes it for True",
                "rattle_library takes no `sliced` any more",
            ]
        );
        let mut folders: BTreeSet<String> = LIBRARIES.iter().map(|l| l.name.to_string()).collect();
        assert_eq!(undecided_libraries(&folders), Vec::<String>::new());
        folders.remove("heap");
        folders.insert("net".into());
        assert_eq!(undecided_libraries(&folders), ["Rattle's library has `net`, which rack has not decided on", "Rattle's library has no `heap` any more"]);
    }
}
