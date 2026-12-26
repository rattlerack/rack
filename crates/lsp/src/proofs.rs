//! A crate's proofs/, as far as the goal panel needs it: what its files declare, and where the start of a proof goes.
//!
//! The start is the compiler's text, which `rack check` gives with a goal. It is put into a person's file only when it has the
//! one form that is known here, and it is only ever inserted: nothing that is there is changed.

use rack_source::{Lexeme, Lexed, lex_antt};

use crate::decide::ProofsFile;

/// What whatever cites a goal in proofs/Lib.antt starts with.
const PRELUDE: &str = "from RattleGenerated.Prelude use ThisTarget";
const HEADER: &str = "mod proofs ⦃this_target : ThisTarget⦄ where";

/// Words before the name that a line declares.
const MARKS: [&str; 8] = ["pub", "abbrev", "unfoldable", "ruleset", "data", "record", "axiom", "instance"];

/// Something that a file declares at its top.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Declared {
    pub name: String,
    /// Its lines, from 1: those of its signature and of its definition.
    pub first: u32,
    pub last: u32,
    /// The words of all that.
    words: Vec<String>,
}

impl Declared {
    /// Whether it says that it answers goals: it has the type of the goal of its name, or of all a function's.
    pub fn answers(&self) -> bool {
        let has = |end: &str| self.words.iter().any(|w| w.strip_suffix(end) == Some(&self.name));
        self.name.ends_with("-by_hand") || ["-goal", "-needs", "-given"].iter().any(|end| has(end))
    }
}

/// One import: a module, what it brings, each with the name that it gets here, and its lines.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Import {
    module: String,
    names: Vec<(String, String)>,
    first: u32,
    last: u32,
}

/// A file of proofs/.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Proofs {
    pub declared: Vec<Declared>,
    imports: Vec<Import>,
    /// The line of the header that takes the target, as Lib.antt has it.
    header: Option<u32>,
    /// It has more at its top than imports, that header and what it declares.
    more: bool,
    /// An import stands behind the first column, where the compiler does not take it below the header.
    indented: bool,
}

/// A token with its line, from 1, and its column, from 0.
struct At<'a> {
    token: Lexed<'a>,
    line: u32,
    column: usize,
}

fn tokens(text: &str) -> Vec<At<'_>> {
    let (mut line, mut start) = (1, 0);
    let mut out = Vec::new();
    for token in lex_antt(text) {
        if !matches!(token.kind, Lexeme::Space | Lexeme::Comment) {
            out.push(At { token, line, column: token.at - start });
        }
        for (i, _) in token.text.bytes().enumerate().filter(|(_, b)| *b == b'\n') {
            line += 1;
            start = token.at + i + 1;
        }
    }
    out
}

/// The first and the last line, from 1, of each comment that goes over several, and whether the last one is never closed.
fn long_comments(text: &str) -> (Vec<(usize, usize)>, bool) {
    let mut line = 1;
    let mut out = Vec::new();
    let mut open = false;
    for t in lex_antt(text) {
        let end = line + t.text.matches('\n').count();
        if t.kind == Lexeme::Comment && t.text.starts_with("{-") {
            open = t.text.matches("{-").count() > t.text.matches("-}").count();
            if end > line {
                out.push((line, end));
            }
        }
        line = end;
    }
    (out, open)
}

/// Reads `from MODULE use NAME as OTHER, ..` or `use MODULE as NAME`, without the `pub` before it.
fn import(of: &[At]) -> Import {
    let text = |i: usize| of.get(i).map_or("", |t| t.token.text);
    let mut i = 1;
    let mut module = String::new();
    while i < of.len() && !["use", "as"].contains(&text(i)) {
        module.push_str(text(i));
        i += 1;
    }
    let mut names = Vec::new();
    if text(0) == "from" {
        for one in of.get(i + 1..).unwrap_or_default().split(|t| t.token.text == ",") {
            let words: Vec<&str> = one.iter().map(|t| t.token.text).collect();
            if let Some(name) = words.first() {
                let here = words.iter().position(|w| *w == "as").and_then(|at| words.get(at + 1)).unwrap_or(name);
                names.push((name.to_string(), here.to_string()));
            }
        }
    }
    Import { module, names, first: of[0].line, last: of[of.len() - 1].line }
}

impl Proofs {
    pub fn read(text: &str) -> Proofs {
        let tokens = tokens(text);
        // What a module in the file declares stands at the column of its `pub`s, and all else at the first.
        let (mut inner, mut depth, mut line) = (0, 0usize, 0);
        let mut starts = Vec::new();
        for (i, t) in tokens.iter().enumerate() {
            if t.line != line && depth == 0 {
                if ["pub", "abbrev"].contains(&t.token.text) {
                    inner = t.column;
                }
                if t.column == 0 || t.column == inner {
                    starts.push(i);
                }
            }
            line = t.line;
            match t.token.text {
                "(" | "{" | "⦃" => depth += 1,
                ")" | "}" | "⦄" => depth = depth.saturating_sub(1),
                _ => {}
            }
        }
        let mut out = Proofs::default();
        for (n, from) in starts.iter().enumerate() {
            let all = &tokens[*from..starts.get(n + 1).copied().unwrap_or(tokens.len())];
            let own = &all[all.iter().take_while(|t| MARKS.contains(&t.token.text)).count()..];
            let Some(first) = own.first() else {
                out.more = true;
                continue;
            };
            let (lines, last) = (all[0].line, all[all.len() - 1].line);
            // The compiler takes no file whose contents are indented below its header.
            let below = || tokens.get(from + own.len()).is_none_or(|t| t.column == 0 && t.line > last);
            match first.token.text {
                "from" | "use" => {
                    out.indented |= all[0].column > 0;
                    out.imports.push(Import { first: lines, ..import(own) });
                }
                "mod" if out.header.is_none() && !out.more && out.declared.is_empty() && written(own) == written(&self::tokens(HEADER)) && below() => out.header = Some(last),
                "mod" | "infix" | "infixl" | "infixr" | "open" => out.more = true,
                name => {
                    let words = own.iter().map(|t| t.token.text.to_string());
                    match out.declared.last_mut().filter(|d| d.name == name) {
                        Some(d) => {
                            d.last = last;
                            d.words.extend(words);
                        }
                        None => out.declared.push(Declared { name: name.into(), first: lines, last, words: words.collect() }),
                    }
                }
            }
        }
        out
    }

    /// What a start may do with proofs/Lib.antt.
    pub fn as_library(&self) -> ProofsFile {
        if self.header.is_some() {
            ProofsFile::TakesTarget
        } else if self.more || self.indented || !self.declared.is_empty() || self.imports.iter().any(|i| i.module == "RattleGenerated.Prelude") {
            ProofsFile::Declares
        } else {
            ProofsFile::OnlyImports
        }
    }

    /// What it declares at a line, from 1: the comments above it are its own.
    pub fn at(&self, line: u32) -> Option<&Declared> {
        let above = self.declared.iter().rev().find(|d| d.first <= line);
        let below = || self.declared.iter().find(|d| d.first > line);
        above.filter(|d| line <= d.last).or_else(below).or(above)
    }
}

fn written(of: &[At]) -> String {
    of.iter().map(|t| t.token.text).collect::<Vec<_>>().join(" ")
}

/// The start of one goal's proof, read from the compiler's text for it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Beginning {
    imports: Vec<Import>,
    /// The declaration, whole.
    body: Vec<String>,
    name: String,
}

/// An insertion into proofs/Lib.antt: before a line, from 0, at a character of it, which is its start but at the file's end.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Insertion {
    pub line: usize,
    pub character: usize,
    pub text: String,
}

impl Beginning {
    /// Reads the start of the proof `name`. It has to be the header, imports and one declaration of that very name, and
    /// nothing else: `None` for anything that rack does not know to be that.
    pub fn read(text: &str, name: &str) -> Option<Beginning> {
        let lines: Vec<&str> = text.lines().collect();
        let [PRELUDE, HEADER, rest @ ..] = &lines[..] else { return None };
        if text.chars().any(|c| c.is_control() && c != '\n') {
            return None;
        }
        let read = Proofs::read(text);
        let [declared] = &read.declared[..] else { return None };
        // The first import is the header's.
        let imports = read.imports.get(1..)?.to_vec();
        let count = rest.iter().take_while(|l| l.starts_with("from Rattle.")).count();
        let body = &rest[count..];
        let signature = body.first()?.strip_prefix("pub ")?.strip_prefix(name)?.strip_prefix(" {")?;
        let code: Vec<&&str> = body[1..].iter().filter(|l| !l.starts_with("-- ")).collect();
        let [definition] = code[..] else { return None };
        let goal = format!("{name}-goal");
        let fits = !read.more
            && imports.len() == count
            && imports.iter().all(|i| i.first == i.last && !i.names.is_empty() && i.names.iter().all(|(a, b)| a == b))
            && declared.name == name
            && signature.contains("} : ")
            && imports.iter().any(|i| i.module.ends_with(".crate.needs") && i.names.iter().any(|(n, _)| *n == goal))
            && declared.words.contains(&goal)
            && definition.strip_prefix(name).is_some_and(|d| d.starts_with(' ') && d.contains(" = "));
        fits.then(|| Beginning { imports, body: body.iter().map(|l| l.to_string()).collect(), name: name.into() })
    }

    /// The insertions that put it into proofs/Lib.antt, whose text is `lib`, as far as [`Proofs::as_library`] lets it. None
    /// where its comments leave no line for one: nothing is written into a comment.
    pub fn insertions(&self, lib: &str) -> Option<Vec<Insertion>> {
        let there = Proofs::read(lib);
        let count = lib.lines().count();
        let (comments, open) = long_comments(lib);
        if open {
            return None;
        }
        // The first place after a line that is in no comment. A header's needs none: its import begins a line.
        let below = |mut line: usize| {
            while let Some((_, last)) = comments.iter().find(|(first, last)| (*first..*last).contains(&line)) {
                line = *last;
            }
            line
        };
        // After a line, from 1; 0 is before them all.
        let after = |line: usize, text: String| {
            if line < count || lib.is_empty() || lib.ends_with('\n') {
                return Insertion { line, character: 0, text };
            }
            let last = lib.lines().last().unwrap_or("");
            Insertion { line: count - 1, character: last.encode_utf16().count(), text: format!("\n{}", text.trim_end_matches('\n')) }
        };
        let mut imports = String::new();
        for i in &self.imports {
            let has = |name: &str| there.imports.iter().any(|o| o.module == i.module && o.names.iter().any(|(n, here)| n == name && here == name));
            let missing: Vec<&str> = i.names.iter().map(|(n, _)| n.as_str()).filter(|n| !has(n)).collect();
            if !missing.is_empty() {
                imports.push_str(&format!("from {} use {}\n", i.module, missing.join(", ")));
            }
        }
        let mut out = Vec::new();
        let first = there.imports.iter().map(|i| i.first).min();
        // Imports stand above every declaration, so after the last one that is there.
        let last = there.imports.iter().map(|i| i.last).chain(there.header).max().map_or(count, |l| l as usize);
        if there.header.is_none() {
            let header = format!("{PRELUDE}\n{HEADER}\n\n");
            match first {
                Some(first) => out.push(after(first as usize - 1, header)),
                None if count == 0 => imports.insert_str(0, &header),
                None => imports.insert_str(0, &format!("\n{header}")),
            }
        }
        if !imports.is_empty() {
            let place = below(last);
            // Something stands behind the comment, on the line that it ends on.
            if place != last && tokens(lib).iter().any(|t| t.line as usize == place) {
                return None;
            }
            out.push(after(place, imports));
        }
        out.push(after(count, format!("\n{}\n", self.body.join("\n"))));
        if lib.contains("\r\n") {
            out.iter_mut().for_each(|i| i.text = i.text.replace('\n', "\r\n"));
        }
        Some(out)
    }
}

/// `text` with the insertions, which stand in its order.
pub fn inserted(text: &str, insertions: &[Insertion]) -> String {
    let mut out = String::with_capacity(text.len());
    let mut done = 0;
    for i in insertions {
        let line = text.split_inclusive('\n').take(i.line).map(str::len).sum::<usize>();
        let mut units = 0;
        let within = text[line..].char_indices().find(|(_, c)| {
            let here = units == i.character;
            units += c.len_utf16();
            here
        });
        let at = within.map_or(text.len(), |(n, _)| line + n);
        out.push_str(&text[done..at]);
        out.push_str(&i.text);
        done = at;
    }
    out.push_str(&text[done..]);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    const START: &str = "from RattleGenerated.Prelude use ThisTarget
mod proofs ⦃this_target : ThisTarget⦄ where
from Rattle.goals.crate.needs use two-returns-goal
pub two-returns {𝓁} : two-returns-goal {𝓁}
-- A tactic sees inside an `unfoldable` spec only with the line `unfolding NAME` here.
two-returns known = grind_qf";

    const BODY: &str = "
pub two-returns {𝓁} : two-returns-goal {𝓁}
-- A tactic sees inside an `unfoldable` spec only with the line `unfolding NAME` here.
two-returns known = grind_qf
";

    fn put(lib: &str) -> String {
        inserted(lib, &Beginning::read(START, "two-returns").unwrap().insertions(lib).unwrap())
    }

    #[test]
    fn a_start_goes_into_each_file_that_can_take_it() {
        let head = "from RattleGenerated.Prelude use ThisTarget\nmod proofs ⦃this_target : ThisTarget⦄ where\n";
        let needs = "from Rattle.goals.crate.needs use two-returns-goal\n";
        let tactic = "pub from Rattle.core.specs.Lemmas.Auto use auto as default_tactic\n";
        assert_eq!(put(""), format!("{head}\n{needs}{BODY}"));
        // As rack init makes it: the header goes above the import, below the comment.
        assert_eq!(Proofs::read(&format!("-- The tactic.\n\n{tactic}")).as_library(), ProofsFile::OnlyImports);
        assert_eq!(put(&format!("-- The tactic.\n\n{tactic}")), format!("-- The tactic.\n\n{head}\n{tactic}{needs}{BODY}"));
        assert_eq!(put("-- Nothing yet."), format!("-- Nothing yet.\n\n{head}\n{needs}{BODY}").trim_end());
        // Below what is there, whether or not its last line ends.
        let other = "\npub g {𝓁} : g-needs {𝓁}\ng = record {\n  returns = λ _. refl;\n}";
        let lib = format!("{head}{tactic}use Rattle.goals.crate.needs as needs\n{other}");
        assert_eq!(Proofs::read(&lib).as_library(), ProofsFile::TakesTarget);
        let want = format!("{head}{tactic}use Rattle.goals.crate.needs as needs\n{needs}{other}\n{BODY}");
        assert_eq!(put(&lib), want.trim_end());
        assert_eq!(put(&format!("{lib}\n")), want);
        assert_eq!(put(&format!("{head}{tactic}").replace('\n', "\r\n")), format!("{head}{tactic}{needs}{BODY}").replace('\n', "\r\n"));
    }

    #[test]
    fn nothing_is_imported_twice() {
        let head = "from RattleGenerated.Prelude use ThisTarget\nmod proofs ⦃this_target : ThisTarget⦄ where\n";
        let count = |lib: &str| put(lib).lines().filter(|l| l.contains(".crate.needs") || l.trim_start().starts_with("two-returns-goal")).count();
        for there in ["from Rattle.goals.crate.needs use two-returns-goal\n", "from Rattle.goals.crate.needs use up-goal,\n  two-returns-goal\n"] {
            let lib = format!("{head}{there}");
            assert_eq!(put(&lib), format!("{lib}{BODY}"));
            assert_eq!(count(&lib), there.lines().count());
        }
        // The same module without it, and it by another name, bring nothing of that name.
        for there in ["from Rattle.goals.crate.needs use up-goal\n", "from Rattle.goals.crate.needs use two-returns-goal as g\n"] {
            let lib = format!("{head}{there}");
            assert_eq!(put(&lib), format!("{lib}from Rattle.goals.crate.needs use two-returns-goal\n{BODY}"));
        }
    }

    #[test]
    fn nothing_is_written_into_a_comment() {
        let head = "from RattleGenerated.Prelude use ThisTarget\nmod proofs ⦃this_target : ThisTarget⦄ where\n";
        let needs = "from Rattle.goals.crate.needs use two-returns-goal\n";
        // One that begins on the last import's line, with another that begins where it ends.
        let long = "from Rattle.goals.crate.needs use up-goal {- goes\non -} {- and\non -}\n";
        assert_eq!(put(&format!("{head}{long}")), format!("{head}{long}{needs}{BODY}"));
        // One that ends on the first import's line.
        let tactic = "pub from Rattle.core.specs.Lemmas.Auto use auto as default_tactic\n";
        let lib = format!("-- c\n{{- goes\n{{- in -}} on -}} {tactic}");
        assert_eq!(Proofs::read(&lib).as_library(), ProofsFile::Declares, "an import has to begin its line");
        // One that ends above it is left where it is.
        let lib = format!("-- c\n{{- goes\non -}}\n{tactic}");
        assert_eq!(put(&lib), format!("-- c\n{{- goes\non -}}\n{head}\n{tactic}{needs}{BODY}"));
        // One behind which something stands, and one that nothing closes, leave no place.
        let start = Beginning::read(START, "two-returns").unwrap();
        for lib in [format!("{head}from Rattle.a.specs use b {{- goes\non -}} pub x : b\n"), format!("{head}{{- goes on\n")] {
            assert_eq!(start.insertions(&lib), None, "{lib}");
        }
    }

    #[test]
    fn a_file_that_declares_without_the_target_is_left_alone() {
        for lib in [
            "lemma : ℕ\nlemma = 1\n",
            "pub ruleset default_tactic = (auto, x)\n",
            "pub mod More\n",
            "mod proofs where\n",
            "from RattleGenerated.Prelude use ThisTarget\n",
            "x : ℕ\nx = 1\nmod proofs ⦃this_target : ThisTarget⦄ where\n",
            // With the header, and all else indented below it: "this module needs a file of its own".
            "from RattleGenerated.Prelude use ThisTarget\nmod proofs ⦃this_target : ThisTarget⦄ where\n  pub x : ℕ\n  x = 1\n",
            "from RattleGenerated.Prelude use ThisTarget\nmod proofs ⦃this_target : ThisTarget⦄ where -- c\n\n  -- d\n  pub from Rattle.core.specs.Lemmas.Auto use auto as default_tactic\n",
        ] {
            assert_eq!(Proofs::read(lib).as_library(), ProofsFile::Declares, "{lib}");
        }
    }

    #[test]
    fn only_a_start_of_the_known_form_is_one() {
        assert!(Beginning::read(START, "two-returns").is_some());
        assert!(Beginning::read(START, "two").is_none() && Beginning::read(START, "two-returns-clause-small").is_none());
        let generic = START.replace("known =", "generics known =").replace(" : two-", " : ⦃the-A : A-Hidden {𝓁}⦄ → two-").replace("\npub", "\nfrom Rattle.other.contracts use A-Hidden\npub").replace("{𝓁} :", "{m 𝓁} :");
        assert!(Beginning::read(&generic, "two-returns").is_some(), "{generic}");
        for (from, to) in [
            ("mod proofs", "mod invariants"),
            ("from RattleGenerated.Prelude use ThisTarget\n", ""),
            ("use two-returns-goal\n", "use other-goal\n"),
            ("from Rattle.goals.crate.needs", "from Elsewhere.needs"),
            ("\npub two", "\ntwo"),
            ("= grind_qf", "= grind_qf\npub other : ℕ\nother = 1"),
            ("= grind_qf", "= grind_qf\n\npub mod More"),
            ("= grind_qf", ""),
            ("= grind_qf", "= grind_qf\ttab"),
        ] {
            assert!(START.contains(from));
            assert_eq!(Beginning::read(&START.replacen(from, to, 1), "two-returns"), None, "{from:?} {to:?}");
        }
    }

    #[test]
    fn what_a_file_declares_is_found_with_its_lines() {
        let text = "-- c\nmod proofs ⦃this_target : ThisTarget⦄ where\n\npub f {𝓁} :\n    needs.f-needs {𝓁}\nf = record {\nreturns = x;\n}\n\n-- About g.\nabbrev pub f-returns : ℕ\nf-returns 0 = 1\nf-returns _ = 2\n\nmod inner where\n  pub by : g-goal\n  by = 1\n";
        let all = Proofs::read(text);
        let seen: Vec<_> = all.declared.iter().map(|d| (d.name.as_str(), d.first, d.last, d.answers())).collect();
        assert_eq!(seen, [("f", 4, 8, true), ("f-returns", 11, 13, false), ("by", 16, 17, false)]);
        let at = |line| all.at(line).unwrap().name.as_str();
        assert_eq!([at(1), at(6), at(9), at(12), at(40)], ["f", "f", "f-returns", "f-returns", "by"]);
        assert_eq!(Proofs::read("").at(1), None);
    }
}
