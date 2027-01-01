//! What the author of a crate says of it in a BUILD.bazel of their own, and rack does not take over: rack writes that file itself, from rack.toml
//! and the sources. It is read before rack puts its own in that place, so that nothing of it is lost without a word.

use std::collections::{BTreeSet, HashMap, HashSet};

use rack_failure::Result;
use rack_schema::{LIBRARIES, Manifest};
use rack_source::starlark::{self, Argument, Call, Given, Value};

use crate::attributes::{Rule, known};
use crate::said::{Fate, Verdict, verdict};
use crate::source::Files;
use crate::workspace::{Part, Workspace};

/// The names under which Bazel looks for a package's build file, in its order.
pub const BUILD_FILES: [&str; 2] = [crate::generate::BUILD_FILE, "BUILD"];

/// The most that a message has of a value, in characters.
const MAX_VALUE: usize = 80;

/// The most crates or labels that one sentence names.
const MAX_NAMED: usize = 12;

/// One thing that a build file says and rack does not take over.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NotTaken {
    /// The build file, as whoever asked knows it.
    pub file: String,
    pub line: Option<usize>,
    /// The attribute, or none where it is of the whole file.
    pub name: Option<String>,
    pub fate: Fate,
    /// What it says, why rack does not take it over, and the way out.
    pub why: String,
}

impl NotTaken {
    /// The line that tells of it.
    pub fn told(&self) -> String {
        match self.line {
            Some(line) => format!("{}:{line}: {}", self.file, self.why),
            None => format!("{}: {}", self.file, self.why),
        }
    }
}

/// A crate that rack makes of a package, with its root as its author knows it.
struct Made {
    name: String,
    rule: Rule,
    root: String,
}

/// What `build`, the file `file` of its author's, says of the crates of the package `manifest`, and rack does not take over. `files` are the package's,
/// `at` its folder among them, and `whence` is what its rack.toml is to whoever asked. Of a file that rack cannot read it says that alone.
pub fn not_taken<'a>(manifest: &Manifest, files: impl Into<Files<'a>>, (file, build): (&str, &[u8]), whence: &str) -> Result<Vec<NotTaken>> {
    let files = files.into();
    let w = Workspace::alone(manifest.clone(), vec![])?.unrolled(files)?;
    let rule = if manifest.kind == "bin" { Rule::Binary } else { Rule::Library };
    let made = w.members.iter().filter(|m| m.is_built()).map(|m| {
        let root = if let Part::Bin { root, .. } = &m.part { root.clone() } else { m.root(files) };
        Made { name: m.manifest.name.clone(), rule, root }
    });
    let mut c = Comparison { manifest, whence, file, script: files.has_script(".")?, own_library: false, told: HashSet::new(), out: vec![] };
    match starlark::read(build) {
        Ok(read) => c.compare(&read, &made.collect::<Vec<_>>()),
        Err(why) => c.unreadable(&why.to_string()),
    }
    Ok(c.out)
}

/// The same of a build file that is not at hand, for this reason.
pub fn unreadable(file: &str, why: &str) -> NotTaken {
    NotTaken { file: file.into(), line: None, name: None, fate: Fate::Note, why: format!("rack could not read this file, since {why}: compare it with rack.toml yourself, for what it says is not taken over") }
}

/// Settles what is not taken over with what whoever asked names as left out. What can go is given back, to be told as notes; else the lines that say
/// why not, with the names of what is not settled.
pub fn settled(found: Vec<NotTaken>, left_out: &[String]) -> std::result::Result<Vec<NotTaken>, Unsettled> {
    let said: Vec<(String, Fate)> = found.iter().map(|n| (n.name.clone().unwrap_or_default(), n.fate)).collect();
    let (unsettled, unknown) = match verdict(&said, left_out) {
        Verdict::Go { .. } => return Ok(found),
        Verdict::Refuse { unsettled, unknown } => (unsettled, unknown),
    };
    let stops = |n: &NotTaken| matches!(n.fate, Fate::Key | Fate::Named | Fate::Refused) && unsettled.contains(&n.name.as_deref().unwrap_or_default());
    let mut names: Vec<String> = unsettled.iter().chain(&unknown).map(|name| name.to_string()).collect();
    names.sort();
    names.dedup();
    let unknown = unknown.iter().map(|name| name.to_string()).collect();
    let (stopping, notes) = found.iter().cloned().partition(stops);
    Err(Unsettled { stopping, notes, unknown, names })
}

/// What keeps a crate from going on without what its author says.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Unsettled {
    pub stopping: Vec<NotTaken>,
    /// What does not.
    pub notes: Vec<NotTaken>,
    /// Those named as left out that the file does not say.
    pub unknown: Vec<String>,
    /// The attributes of what stops it, and the unknown ones, in the order of the alphabet.
    pub names: Vec<String>,
}

struct Comparison<'a> {
    manifest: &'a Manifest,
    whence: &'a str,
    file: &'a str,
    /// The crate has a build.rt.
    script: bool,
    /// The file is of Rattle's own repository, where `//library` is Rattle's.
    own_library: bool,
    /// What is in `out`: of two tests that say the same, one line tells.
    told: HashSet<(Option<String>, String)>,
    out: Vec<NotTaken>,
}

/// Names for a sentence: some of them, where there are many.
fn some(names: &[String]) -> String {
    let shown: Vec<String> = names.iter().take(MAX_NAMED).map(|n| format!("`{}`", printable(n))).collect();
    match names.len() - shown.len() {
        0 => shown.join(", "),
        more => format!("{} and {more} more", shown.join(", ")),
    }
}

/// A text of a stranger's without what would move a terminal's cursor, and cut where it is long.
fn printable(text: &str) -> String {
    let mut out: String = text.chars().take(MAX_VALUE).flat_map(|c| if c.is_control() { c.escape_default().collect::<Vec<_>>() } else { vec![c] }).collect();
    if text.chars().nth(MAX_VALUE).is_some() {
        out.push('…');
    }
    out
}

/// Whether an attribute can have this name.
fn is_word(name: &str) -> bool {
    !name.is_empty() && name.bytes().all(|b| b == b'_' || b.is_ascii_alphanumeric())
}

/// A label by its parts: the repository's name, or none for the file's own, the package and the target.
struct Label<'a> {
    repository: Option<&'a str>,
    package: Option<&'a str>,
    target: &'a str,
}

fn label(text: &str) -> Label<'_> {
    let bare = text.trim_start_matches('@');
    let (repository, rest) = match (bare.len() < text.len(), bare.split_once("//")) {
        (true, Some((repository, rest))) => (Some(repository), Some(rest)),
        (true, None) => return Label { repository: Some(bare), package: Some(""), target: bare },
        (false, _) => (None, text.strip_prefix("//")),
    };
    let Some(rest) = rest else {
        return Label { repository, package: None, target: text.strip_prefix(':').unwrap_or(text) };
    };
    match rest.split_once(':') {
        Some((package, target)) => Label { repository, package: Some(package), target },
        None => Label { repository, package: Some(rest), target: rest.rsplit('/').next().unwrap_or_default() },
    }
}

/// The texts that a list has directly, and the rest of it.
fn texts(value: &Value) -> (Vec<&str>, Vec<&Value>) {
    let mut out = (vec![], vec![]);
    let all = if let Value::List(all) = value { &all[..] } else { std::slice::from_ref(value) };
    for v in all {
        match v {
            Value::Text(text) => out.0.push(text.as_str()),
            Value::Files(patterns) => out.0.extend(patterns.iter().map(String::as_str)),
            other => out.1.push(other),
        }
    }
    out
}

/// Whether the crate `call` has this root, which is where the rule looks for one where none is given.
fn has_root(call: &Call, made: &Made) -> bool {
    match argument(call, "root").map(|a| &a.value) {
        None | Some(Value::None) => {
            let usual = if made.rule == Rule::Binary { "src/main." } else { "src/lib." };
            made.root.strip_prefix(usual).is_some_and(|ending| !ending.contains('/'))
        }
        Some(Value::Text(root)) => label(root).target == made.root,
        Some(_) => false,
    }
}

fn argument<'a>(call: &'a Call, name: &str) -> Option<&'a Argument> {
    call.arguments.iter().find(|a| name_of(a) == Some(name))
}

/// The attribute that an argument gives. By its place only the name is given, which is the first.
fn name_of(a: &Argument) -> Option<&str> {
    match &a.given {
        Given::Named(name) => Some(name),
        Given::At(0) => Some("name"),
        _ => None,
    }
}

/// The name that a call gives its target, as far as it is read.
fn target_of(call: &Call) -> Option<&str> {
    if let Value::Text(name) = &argument(call, "name")?.value { Some(name) } else { None }
}

impl Comparison<'_> {
    fn add(&mut self, line: Option<usize>, name: Option<&str>, fate: Fate, why: String) {
        let name = name.map(String::from);
        if self.told.insert((name.clone(), why.clone())) {
            self.out.push(NotTaken { file: self.file.into(), line, name, fate, why });
        }
    }

    fn unreadable(&mut self, why: &str) {
        self.out.push(unreadable(self.file, why));
    }

    fn compare(&mut self, read: &starlark::File, made: &[Made]) {
        let theirs: HashMap<&str, &starlark::Load> = read.loads.iter().map(|l| (l.name.as_str(), l)).collect();
        let is_rules = |from: &str| from.ends_with("//bazel:rules.bzl");
        self.own_library = read.loads.iter().any(|l| l.from == "//bazel:rules.bzl");
        let mut rules: Vec<(Rule, &Call)> = vec![];
        let mut macros = BTreeSet::new();
        for call in &read.calls {
            match theirs.get(call.function.as_str()) {
                Some(l) if is_rules(&l.from) => rules.extend(Rule::named(&l.theirs).map(|rule| (rule, call))),
                Some(l) if l.from.starts_with("//") || l.from.starts_with(':') || Rule::named(&l.theirs).is_some() => drop(macros.insert((call.function.clone(), l.from.clone()))),
                Some(_) => {}
                None => rules.extend(Rule::named(&call.function).map(|rule| (rule, call))),
            }
        }
        if !macros.is_empty() {
            let names: Vec<String> = macros.into_iter().map(|(name, from)| format!("{name} from {from}")).collect();
            self.add(None, None, Fate::Note, format!("rack does not read what a function of another file makes: {}. What it says of the crate is not taken over", some(&names)));
        }
        let mut met: BTreeSet<usize> = BTreeSet::new();
        for m in made {
            match self.choose(&rules, m) {
                Some(at) => {
                    met.insert(at);
                    self.crate_of(&rules, rules[at]);
                }
                None if rules.iter().any(|(rule, _)| *rule != Rule::Script) => {
                    self.add(None, None, Fate::Note, format!("no {} here is made of {}, so rack compared {} with none", m.rule.name(), m.root, self.whence));
                }
                None => {}
            }
        }
        let others: Vec<String> = rules.iter().enumerate().filter(|(at, (rule, _))| matches!(rule, Rule::Library | Rule::Binary) && !met.contains(at)).map(|(_, (rule, call))| target_of(call).unwrap_or(rule.name()).to_string()).collect();
        if !met.is_empty() && !others.is_empty() {
            self.add(None, None, Fate::Note, format!("it makes other crates too, {}: rack makes a folder's one library, or its program and those of src/bin/. Another crate needs a folder and a rack.toml of its own", some(&others)));
        }
    }

    /// Which of the rules makes a crate: the one with its root. Of several it is the one with its name, or the first, and what was taken is said.
    fn choose(&mut self, rules: &[(Rule, &Call)], made: &Made) -> Option<usize> {
        let of_kind = || rules.iter().enumerate().filter(|(_, (rule, _))| *rule == made.rule);
        let named = |at: &usize| target_of(rules[*at].1) == Some(made.name.as_str());
        let mut fit: Vec<usize> = of_kind().filter(|(_, (_, call))| has_root(call, made)).map(|(at, _)| at).collect();
        if fit.is_empty() {
            // One whose root is not read may be it.
            fit = of_kind().filter(|(_, (_, call))| argument(call, "root").is_some_and(|a| a.value.unread().is_some())).map(|(at, _)| at).collect();
        }
        let at = fit.iter().copied().find(named).or(fit.first().copied())?;
        if fit.len() > 1 && !named(&at) {
            let shown = |at: usize| target_of(rules[at].1).unwrap_or("one whose name rack could not read").to_string();
            let others: Vec<String> = fit.iter().filter(|o| **o != at).map(|o| shown(*o)).collect();
            self.add(Some(rules[at].1.line), None, Fate::Note, format!("several rules may make {}, and none is named {}: rack compared the first, {}, and not {}", made.root, made.name, some(&[shown(at)]), some(&others)));
        }
        Some(at)
    }

    /// What the rule of a crate says, and those of its tests and of its build script.
    fn crate_of(&mut self, rules: &[(Rule, &Call)], (rule, call): (Rule, &Call)) {
        self.call(rule, call);
        self.no_longer(rule, call);
        let named_in = |call: &Call, by: &str| if let Some(Value::Text(text)) = argument(call, by).map(|a| &a.value) { Some(label(text).target.to_string()) } else { None };
        let own = target_of(call);
        for (_, test) in rules.iter().filter(|(rule, test)| *rule == Rule::Test && own.is_some() && named_in(test, "crate").as_deref() == own) {
            self.call(Rule::Test, test);
        }
        let script = named_in(call, "build_script");
        for (_, call) in rules.iter().filter(|(rule, call)| *rule == Rule::Script && script.is_some() && target_of(call) == script.as_deref()) {
            self.call(Rule::Script, call);
        }
    }

    /// What rack.toml says of how the crate is compiled and its author's rule does not. An author who takes it out of a later version says so by nothing
    /// else. Where rack cannot read which attributes the rule has, it says that alone.
    fn no_longer(&mut self, rule: Rule, call: &Call) {
        let m = self.manifest;
        let features = (!m.crate_features.is_empty()).then(|| format!("`crate-features = [{}]`", m.crate_features.iter().map(|f| format!("\"{f}\"")).collect::<Vec<_>>().join(", ")));
        // Without an edition the rules are those of 2024.
        let edition = m.crate_edition.as_ref().filter(|e| *e != "2024").map(|e| format!("`crate-edition = \"{e}\"`"));
        let env = (!m.crate_env.is_empty()).then(|| format!("{} in [crate-env]", m.crate_env.iter().map(|(name, value)| format!("`{name} = \"{value}\"`")).collect::<Vec<_>>().join(", ")));
        for (name, line) in [("crate_features", features), ("crate_edition", edition), ("crate_env", env)] {
            let gives = |value: &Value| !known(rule, name).is_some_and(|(unsaid, ..)| unsaid.is(value));
            let may_say = |a: &Argument| match (name_of(a), &a.value) {
                (Some(given), value) => given == name && gives(value),
                (None, Value::Dict(all)) if a.given == Given::Spread => all.iter().any(|(key, value)| if let Value::Text(key) = key { key == name && gives(value) } else { true }),
                (None, _) => true,
            };
            if let Some(line) = line
                && !call.arguments.iter().any(may_say)
            {
                self.add(Some(call.line), Some(name), Fate::Named, format!("{name}: the author gives none here, and {} has {line}: take that out", self.whence));
            }
        }
    }

    fn call(&mut self, rule: Rule, call: &Call) {
        for a in &call.arguments {
            match (name_of(a), &a.value) {
                (Some(name), value) => self.said(rule, call, name, value, a.line),
                (None, Value::Dict(all)) if a.given == Given::Spread => {
                    for (name, value) in all {
                        match name {
                            Value::Text(name) if is_word(name) => self.said(rule, call, name, value, a.line),
                            other => self.add(Some(a.line), None, Fate::Note, format!("rack could not read which attribute of {} {} is", rule.name(), printable(&other.to_string()))),
                        }
                    }
                }
                (None, value) => self.add(Some(a.line), None, Fate::Note, format!("rack could not read which attributes of {} these are: {}", rule.name(), printable(&value.to_string()))),
            }
        }
    }

    /// What one attribute says that rack does not take over.
    fn said(&mut self, rule: Rule, call: &Call, name: &str, value: &Value, line: usize) {
        let shown = format!("{name} = {}", printable(&value.to_string()));
        let Some((unsaid, fate, why)) = known(rule, name) else {
            if *value != Value::None {
                self.add(Some(line), Some(name), Fate::Named, format!("{shown}: rack knows no such attribute of {}", rule.name()));
            }
            return;
        };
        if unsaid.is(value) || self.has(rule, call, name, value) {
            return;
        }
        let why = why.replace("{}", self.whence);
        match name {
            "deps" | "test_deps" => return self.crates(rule, name, value, line, &why),
            "srcs" | "specs" | "proofs" => return self.files(name, value, line, fate, &why),
            "axioms" if rule != Rule::Library => return self.axioms(value, line, fate, &why),
            _ => {}
        }
        match (fate, value.unread()) {
            (Fate::Taken | Fate::Silent, _) => {}
            // It may be what rack does anyway, which only whoever reads the file can tell.
            (Fate::Key | Fate::Refused, Some(unread)) => self.add(Some(line), Some(name), Fate::Named, format!("{name}: rack could not read its value, {}. Where it is other than {}, {why}", printable(unread), printable(&default_of(unsaid)))),
            (_, Some(unread)) => self.add(Some(line), Some(name), fate, format!("{name}: rack could not read its value, {}. {}", printable(unread), sentence(&why))),
            _ => self.add(Some(line), Some(name), fate, format!("{shown}: {why}")),
        }
    }

    /// Whether rack.toml or the crate's own files say what this attribute does.
    fn has(&self, rule: Rule, call: &Call, name: &str, value: &Value) -> bool {
        match name {
            "const_eval" => self.manifest.const_eval,
            "large" | "proof_megabytes" | "threads" => self.manifest.large,
            // The root by which the rule was chosen, unless its value was not read.
            "root" if rule != Rule::Script => value.unread().is_none(),
            "root" => self.script,
            // A script compiles what it links, whoever has written it.
            "cc_deps" => self.script || argument(call, "build_script").is_some_and(|script| matches!(value, Value::List(all) if all.iter().all(|v| *v == script.value))),
            // Rattle's own, which are what it has where none is given.
            "logic" => matches!(value, Value::Text(text) if matches!(label(text), Label { repository: Some("rattle"), package: Some("bazel"), target: "checked_logic" | "checked_linux_logic" })),
            // The rules of today are those of 2024.
            "crate_edition" => *value == Value::Text(self.manifest.crate_edition.clone().unwrap_or("2024".into())),
            "crate_features" => {
                let (features, rest) = texts(value);
                rest.is_empty() && matches!(value, Value::List(_)) && features.into_iter().collect::<BTreeSet<_>>() == self.manifest.crate_features.iter().map(String::as_str).collect()
            }
            "crate_env" => matches!(value, Value::Dict(all) if all.len() == self.manifest.crate_env.len()
                && all.iter().all(|(name, value)| matches!((name, value), (Value::Text(name), Value::Text(value)) if self.manifest.crate_env.get(name) == Some(value)))),
            _ => false,
        }
    }

    /// The crates of `deps`: those of Rattle's library are the compiler's to ask for, and rack.toml names the others.
    fn crates(&mut self, rule: Rule, name: &str, value: &Value, line: usize, why: &str) {
        let (labels, rest) = texts(value);
        let m = self.manifest;
        let is_there = |krate: &str| match (rule, name) {
            (Rule::Script, _) => m.build_dependencies.contains_key(krate),
            (_, "deps") => m.dependencies.contains_key(krate),
            _ => m.dependencies.contains_key(krate) || m.test_dependencies.contains_key(krate),
        };
        let lacking: Vec<String> = labels.into_iter().filter(|text| !self.is_library(text) && !is_there(label(text).target)).map(String::from).collect();
        if !lacking.is_empty() {
            self.add(Some(line), Some(name), Fate::Named, format!("{name} has {}: {why}", some(&lacking)));
        }
        if let Some(unread) = rest.first() {
            self.add(Some(line), Some(name), Fate::Note, format!("{name}: rack could not read all of it, for {}. A crate that this gives has to be in {} too", printable(&unread.to_string()), self.whence));
        }
    }

    /// Whether a label is of a crate of Rattle's library.
    fn is_library(&self, text: &str) -> bool {
        let l = label(text);
        let of_rattle = match l.repository {
            Some(repository) => repository.split(['+', '~']).next() == Some("rattle"),
            None => self.own_library,
        };
        of_rattle && l.package.and_then(|p| p.strip_prefix("library/")) == Some(l.target) && LIBRARIES.iter().any(|library| library.name == l.target)
    }

    /// Files that lie where rack does not look for them.
    fn files(&mut self, name: &str, value: &Value, line: usize, fate: Fate, why: &str) {
        let folders: &[&str] = match name {
            "srcs" => &["src/"],
            // A program of src/bin has its own beside it.
            "specs" => &["specs/", "lemmas/", "src/bin/"],
            _ => &["proofs/", "src/bin/"],
        };
        let (labels, rest) = texts(value);
        // A target whose name is no path may stand for any files.
        let is_path = |text: &&str| label(text).target.contains(['/', '.', '*']);
        let elsewhere: Vec<String> = labels.iter().filter(|text| label(text).repository.is_some() || !folders.iter().any(|folder| label(text).target.starts_with(folder))).map(|t| t.to_string()).collect();
        let (paths, targets): (Vec<String>, Vec<String>) = elsewhere.into_iter().partition(|text| is_path(&text.as_str()));
        if !paths.is_empty() {
            self.add(Some(line), Some(name), fate, format!("{name} has {}: {why}", some(&paths)));
        }
        let unread: Vec<String> = targets.into_iter().chain(rest.iter().map(|v| v.to_string())).collect();
        if !unread.is_empty() {
            self.add(Some(line), Some(name), Fate::Note, format!("{name}: rack could not read which files these are: {}. {}", some(&unread), sentence(why)));
        }
    }

    /// The axioms of a program: those of foreign code are its crates, which rack tells from the sources, and those of a logic have a dot.
    fn axioms(&mut self, value: &Value, line: usize, fate: Fate, why: &str) {
        let (names, rest) = texts(value);
        let of_logic: Vec<String> = names.into_iter().filter(|n| n.contains('.')).map(String::from).collect();
        if !of_logic.is_empty() {
            self.add(Some(line), Some("axioms"), fate, format!("axioms has {}: {why}", some(&of_logic)));
        }
        if let Some(unread) = rest.first() {
            self.add(Some(line), Some("axioms"), Fate::Named, format!("axioms: rack could not read all of it, for {}. If one of them is a logic's, as `Prim.Axiom.lem` is, {why}", printable(&unread.to_string())));
        }
    }
}

/// `why` as a sentence of its own.
fn sentence(why: &str) -> String {
    let mut chars = why.chars();
    match chars.next() {
        // A name keeps its spelling.
        Some(_) if why.starts_with("rack ") => why.into(),
        Some(first) => first.to_uppercase().chain(chars).collect(),
        None => String::new(),
    }
}

/// How a BUILD file writes what an attribute is where it is not given.
fn default_of(unsaid: crate::attributes::Unsaid) -> String {
    use crate::attributes::Unsaid;
    match unsaid {
        Unsaid::Nothing => "None".into(),
        Unsaid::False => "False".into(),
        Unsaid::True => "True".into(),
        Unsaid::Int(n) => n.to_string(),
        Unsaid::Text(text) => format!("{text:?}"),
        Unsaid::Empty => "empty".into(),
    }
}

#[cfg(test)]
mod tests;
