//! What a crate lacks that its build file or its rack.toml can give it, read from the compiler's own words: a library of the
//! toolchain above all. The compiler names what it did not find, and not where that could be from; so where the name alone does not say it,
//! the source at the place of the error does.

use rack_schema::{LIBRARIES, Libraries, Library};
use rack_source::{Lexeme, lex};

/// What an error of the compiler says that a crate lacks.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Lack {
    /// A library of the toolchain that the crate is not given.
    Library(&'static str),
    /// A library that it is given has the name of a module of its own.
    Clash(&'static str),
    /// Its rule does not say `const_eval`, which a constant of its needs.
    ConstEval,
    /// A variable of the build: its name, where the source at the place has it as a text.
    Variable(Option<String>),
    /// An AnTT library that is not Rattle's, by the first name of the import.
    AnttLibrary(String),
    /// Leave to rest a proof on this axiom.
    Axiom(String),
    /// Nothing that its build file could give: a library that it names, which has no such item.
    InLibrary { library: &'static str, item: String },
}

/// What the compiler's `message` says is lacking, if it is one of these.
///
/// `place_line` is the source line of its place with the column there, as the compiler counts it: in characters, from 1. The lines above
/// may come before that line in the text, and help where a `use` goes over several. Without it, only what the message itself names is known.
///
/// It is [`Lack::Library`] only where the name can be the library's. Three times the library is no cure all the same, which only the
/// compiler can tell once it is given: where it has no such item, where a macro of the crate makes a value of the name, and
/// where the crate has a module of that name that lacks the macro called.
pub fn lack(message: &str, place_line: Option<(&str, usize)>) -> Option<Lack> {
    let Some((text, column)) = place_line else { return read(message, None, Libraries::default()) };
    let lines: Vec<&str> = text.lines().collect();
    let line_at = |line: usize| lines.get(line.checked_sub(1)?).map(|l| l.to_string());
    read(message, Spot::of(lines.len(), column, &line_at).as_mut(), Libraries::default())
}

/// The libraries that a crate is given beside those that every crate has.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct Given {
    pub all: Libraries,
    /// Those of its tests alone.
    pub tests: Libraries,
}

/// [`lack`], for a crate of which it is known what it is given: a library that it has is not what it lacks, and one that it has not is neither
/// what clashes nor what its path names. `text` is that of the place's file, and the place has a line and a column there.
pub(crate) fn lack_of(message: &str, place: Option<(&str, usize, usize)>, given: Given) -> Option<Lack> {
    let lines: Vec<&str> = place.iter().flat_map(|(text, ..)| text.lines()).collect();
    let line_at = |line: usize| lines.get(line.checked_sub(1)?).map(|l| l.to_string());
    let mut spot = place.and_then(|(_, line, column)| Spot::of(line, column, &line_at));
    let has = |name: &str| Libraries::named(name).is_none() || given.all.and(given.tests).has(name);
    match read(message, spot.as_mut(), given.all)? {
        Lack::Library(name) if given.all.has(name) => None,
        Lack::Clash(name) | Lack::InLibrary { library: name, .. } if !has(name) => None,
        lack => Some(lack),
    }
}

/// The libraries that the errors in `said` ask for, all that the compiler wrote. `line_at` gives a line of a file, by the path that the
/// compiler has for it and from 1; it is asked for that of each error, and for those above it where they decide.
pub fn missing_libraries(said: &str, line_at: &dyn Fn(&str, usize) -> Option<String>) -> Libraries {
    let asked = |(message, place): (String, Option<rack_failure::Place>)| {
        let line_at = |line: usize| line_at(&place.as_ref()?.file, line);
        let mut spot = place.as_ref().and_then(|p| Spot::of(p.line as usize, p.column? as usize, &line_at));
        match read(&message, spot.as_mut(), Libraries::default())? {
            Lack::Library(name) => Libraries::named(name),
            _ => None,
        }
    };
    rack_bazel::errors_of(said).into_iter().filter_map(asked).collect()
}

fn library(name: &str) -> Option<&'static Library> {
    LIBRARIES.iter().find(|l| l.name == name)
}

/// The name in `message` between what comes before it and after it.
fn named<'m>(message: &'m str, before: &str, after: &str) -> Option<&'m str> {
    message.strip_prefix(before)?.strip_suffix(after)
}

/// `has` are the libraries that the crate is known to be given: one of those lacks the macro that a path of it names.
fn read(message: &str, spot: Option<&mut Spot>, has: Libraries) -> Option<Lack> {
    if let Some(name) = named(message, "nothing named `", "` is in scope") {
        return unknown(name, spot);
    }
    if message.starts_with("no macro named `") {
        return spot?.called().and_then(|path| match Libraries::named(&path[0]) {
            Some(_) if !has.has(&path[0]) => Some(Lack::Library(library(&path[0])?.name)),
            _ => in_library(&path),
        });
    }
    if let Some(name) = named(message, "`", "` could mean more than one thing") {
        let library = library(name).filter(|l| Libraries::named(l.name).is_some())?;
        return spot.is_none_or(|s| s.may_be_a_crate(name)).then_some(Lack::Clash(library.name));
    }
    if message == "this name could mean more than one thing" {
        let path = spot?.called()?;
        return Libraries::named(&path[0]).and_then(|_| Some(Lack::Clash(library(&path[0])?.name)));
    }
    if message.contains("the crate's rule lacks `const_eval = True`") {
        return Some(Lack::ConstEval);
    }
    if message.starts_with("the build gives no variable of this name") {
        return Some(Lack::Variable(spot.and_then(|s| s.variable())));
    }
    if let Some(axiom) = named(message, "this rests on the axiom `", "`") {
        return Some(Lack::Axiom(axiom.into()));
    }
    let (module, why) = message.strip_prefix("module `")?.split_once("`: not found: `")?;
    let (first, _) = why.split_once("` is no child of the module that writes it")?;
    imported(module, first)
}

/// What an import lacks whose `module` was not found, since nothing has the `first` name of its path. A crate's own parts, and what
/// is below `Rattle` and no library of it, are for its author to look at.
fn imported(module: &str, first: &str) -> Option<Lack> {
    let mut names = module.split('.');
    match names.next()? {
        "Rattle" => {
            let name = names.next()?;
            Libraries::named(name).and_then(|_| Some(Lack::Library(library(name)?.name)))
        }
        "specs" | "proofs" | "lemmas" | "crate" | "package" => None,
        _ => Some(Lack::AnttLibrary(first.into())),
    }
}

/// What is lacking where nothing has the name `name`.
fn unknown(name: &str, spot: Option<&mut Spot>) -> Option<Lack> {
    let given = || Libraries::named(name).and_then(|_| Some(Lack::Library(library(name)?.name)));
    // Where the place is the call of a macro of another crate, the name is in what that writes.
    let Some(spot) = spot.filter(|s| s.word(0) == Some(name)) else { return given() };
    match spot.start() {
        Start::Below(mut path) => {
            path.push(name.into());
            in_library(&path)
        }
        Start::Unknown => None,
        // Of a type's own names the compiler has other words.
        Start::AfterBracket => given(),
        Start::First { imported } => given().filter(|_| imported || spot.may_be_a_path()),
    }
}

/// The item of a path that starts with a library and goes on.
fn in_library(path: &[String]) -> Option<Lack> {
    let (first, item) = path.split_first()?;
    Some(Lack::InLibrary { library: library(first)?.name, item: item.join("::") })
}

/// The macros of `std` whose arguments are values: a name alone there is no path.
const TAKE_VALUES: [&str; 21] = [
    "assert", "assert_eq", "assert_ne", "dbg", "debug_assert", "debug_assert_eq", "debug_assert_ne", "eprint", "eprintln", "format", "format_args", "matches", "panic", "print", "println", "todo", "unimplemented", "unreachable",
    "vec", "write", "writeln",
];

/// Where the path starts that the name at a place is of.
enum Start {
    /// With that name. `imported` says that a `use` or an `extern crate` brings it.
    First { imported: bool },
    /// With these, which come before it.
    Below(Vec<String>),
    /// After a bracket: with a type, such as `<T>::name`, or with the name where a comparison or an `impl<T>` ends there.
    AfterBracket,
    /// With a name that a macro is given.
    Unknown,
}

/// The tokens around a place, without spaces, comments and documentation.
struct Spot<'a> {
    /// Those of its line from the place on.
    after: Vec<String>,
    /// Those before it, from the nearest: of its line, and of as many lines above as were asked for.
    before: Vec<String>,
    /// The first line that `before` has.
    line: usize,
    line_at: &'a dyn Fn(usize) -> Option<String>,
}

/// The tokens of a line, each with where it starts, in bytes.
fn tokens(line: &str) -> Vec<(usize, String)> {
    let shown = |k: Lexeme| !matches!(k, Lexeme::Space | Lexeme::Comment | Lexeme::Doc | Lexeme::InnerDoc);
    lex(line).into_iter().filter(|t| shown(t.kind)).map(|t| (t.at, t.text.to_string())).collect()
}

fn is_word(token: &str) -> bool {
    token.starts_with(|c: char| c == '_' || c.is_ascii_alphabetic()) && token.chars().all(|c| c == '_' || c.is_ascii_alphanumeric())
}

/// Whether a word may be a part of a path, and is none of those that come before one.
fn is_segment(token: &str) -> bool {
    is_word(token) && (matches!(token, "crate" | "self" | "super" | "Self") || !lex(token).first().is_some_and(rack_source::is_keyword))
}

impl<'a> Spot<'a> {
    /// The place at this line and column, both from 1, if there is one.
    fn of(line: usize, column: usize, line_at: &'a dyn Fn(usize) -> Option<String>) -> Option<Spot<'a>> {
        let text = line_at(line)?;
        let (at, _) = text.char_indices().nth(column.checked_sub(1)?)?;
        let (before, after): (Vec<_>, Vec<_>) = tokens(&text).into_iter().partition(|(start, _)| *start < at);
        Some(Spot { after: after.into_iter().map(|(_, t)| t).collect(), before: before.into_iter().rev().map(|(_, t)| t).collect(), line, line_at })
    }

    fn word(&self, n: usize) -> Option<&str> {
        self.after.get(n).map(String::as_str)
    }

    /// The token `n` before the nearest that is before the place.
    fn back(&mut self, n: usize) -> Option<&str> {
        while self.before.len() <= n {
            let above = self.line.checked_sub(1).filter(|l| *l > 0)?;
            let text = (self.line_at)(above)?;
            self.line = above;
            self.before.extend(tokens(&text).into_iter().rev().map(|(_, t)| t));
        }
        self.before.get(n).map(String::as_str)
    }

    /// Which token before the place, from `n` on, opens the brackets that are around it.
    fn opening(&mut self, mut n: usize) -> Option<usize> {
        let mut closed = 0usize;
        loop {
            match self.back(n)? {
                ")" | "]" | "}" => closed += 1,
                "(" | "[" | "{" if closed == 0 => return Some(n),
                "(" | "[" | "{" => closed -= 1,
                _ => {}
            }
            n += 1;
        }
    }

    /// Where the path starts that the name at the place is of, through the braces of a `use`.
    fn start(&mut self) -> Start {
        let (mut path, mut n) = (Vec::new(), 0);
        let first = |path: Vec<String>, imported| if path.is_empty() { Start::First { imported } } else { Start::Below(path) };
        loop {
            match self.back(n) {
                Some("::") => match self.back(n + 1).map(str::to_string) {
                    Some(name) if is_segment(&name) => {
                        if self.back(n + 2) == Some("$") && name != "crate" {
                            return Start::Unknown;
                        }
                        path.insert(0, name);
                        n += 2;
                    }
                    Some(end) if matches!(end.as_str(), ">" | ">>" | ")" | "]") => return if path.is_empty() { Start::AfterBracket } else { Start::Below(path) },
                    // It starts at the crates.
                    _ => {
                        let imported = matches!(self.back(n + 1), Some("use"));
                        return first(path, imported);
                    }
                },
                Some(token @ ("{" | ",")) => {
                    let open = if token == "{" { Some(n) } else { self.opening(n + 1) };
                    let around = open.filter(|o| self.back(*o) == Some("{")).map(|o| o + 1);
                    match around.filter(|a| matches!(self.back(*a), Some("::" | "{" | "," | "use"))) {
                        Some(around) => n = around,
                        None => return first(path, false),
                    }
                }
                Some("use") => return first(path, true),
                Some("crate") => {
                    let imported = self.back(n + 1) == Some("extern");
                    return first(path, imported);
                }
                _ => return first(path, false),
            }
        }
    }

    /// Whether the name at the place, with which a path starts, can be more than a name alone, which is a value's or a type's: another
    /// comes after it, or it is what a macro is given, that may write a path with it.
    fn may_be_a_path(&mut self) -> bool {
        if self.word(1) == Some("::") {
            return true;
        }
        let mut n = 0;
        while let Some(open) = self.opening(n) {
            if self.back(open + 1) == Some("!") {
                return self.back(open + 2).is_some_and(|name| !TAKE_VALUES.contains(&name));
            }
            if self.back(open) == Some("{") {
                return false;
            }
            n = open + 1;
        }
        false
    }

    /// Whether the name at the place can be that of a crate.
    fn may_be_a_crate(&mut self, name: &str) -> bool {
        self.word(0) != Some(name) || matches!(self.start(), Start::First { imported } if imported || self.may_be_a_path())
    }

    /// The path of the macro that is called at the place, if it has more than a name and starts with one.
    fn called(&mut self) -> Option<Vec<String>> {
        let mut n = 0;
        if self.word(0) == Some("::") {
            // What a macro is given comes before it, and is not in the place.
            if self.back(0).is_some_and(is_segment) {
                return None;
            }
            n = 1;
        }
        let mut path = vec![self.word(n).filter(|t| is_segment(t))?.to_string()];
        while self.word(n + 1) == Some("::") {
            path.push(self.word(n + 2).filter(|t| is_segment(t))?.to_string());
            n += 2;
        }
        (path.len() > 1).then_some(path)
    }

    /// The variable that an `env!` at the place names.
    fn variable(&self) -> Option<String> {
        let call = self.after.iter().position(|t| t == "!")?;
        let ["env", "!", "(" | "[" | "{", name, ..] = &self.after.get(call.checked_sub(1)?..)?.iter().map(String::as_str).collect::<Vec<_>>()[..] else { return None };
        Some(name.strip_prefix('"')?.strip_suffix('"')?.to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const NOT_FOUND: &str = "is no child of the module that writes it and no module that a `use` line of it brings, and it is neither this library's name nor that of a library that it declares as a dependency";

    /// What the compiler says of a source, where `^` is in front of the place, in a file of this and nothing else.
    fn at(message: &str, source: &str) -> Option<Lack> {
        let place = source.find('^').expect("the source shows the place");
        let text = source.replacen('^', "", 1);
        let end = text[place..].find('\n').map_or(text.len(), |i| place + i);
        let column = text[..place].chars().rev().take_while(|c| *c != '\n').count() + 1;
        lack(message, Some((&text[..end], column)))
    }

    fn item(library: &'static str, item: &str) -> Option<Lack> {
        Some(Lack::InLibrary { library, item: item.into() })
    }

    /// Each is what toolchain 0.33.440 says, and giving the library is the cure.
    #[test]
    fn a_library_is_missing_where_a_path_or_an_import_starts_with_its_name() {
        for (name, source) in [
            ("alloc", "use ^alloc::vec::Vec;"),
            ("os", "use ^os::lock::RawLock;"),
            ("access", "use ^access::Lent;"),
            ("heap", "use ^heap::trim;"),
            ("global", "use ^global::Lease;"),
            ("arena", "use ^arena::Arena;"),
            ("bump", "use ^bump::PerThread;"),
            ("process", "use ^process::Command;"),
            ("alloc", "extern crate ^alloc;"),
            ("alloc", "extern crate ^alloc as a;"),
            ("access", "#[macro_use]\nextern crate ^access;"),
            ("alloc", "pub fn f(x: ::^alloc::vec::Vec<u8>) { drop(x) }"),
            ("alloc", "pub fn f(x: ^alloc::vec::Vec<u8>) { drop(x) }"),
            ("alloc", "pub fn f(x: Option<^alloc::vec::Vec<u8>>) { drop(x) }"),
            ("alloc", "pub fn f() -> usize { let v: Vec<u8> = ^alloc::vec::Vec::new(); v.len() }"),
            ("alloc", "#[derive(^alloc::Thing)]"),
            ("alloc", "pub use ^alloc::vec as v;"),
            ("alloc", "use ::^alloc;"),
            ("heap", "use ^heap;"),
            ("heap", "use ^heap as h;"),
            ("heap", "use {^heap, std::mem};"),
            ("alloc", "use {^alloc::vec::Vec as V, std::mem};"),
            ("alloc", "use {\n    std::mem::{self, swap},\n    ^alloc::vec::Vec as V,\n};"),
            ("alloc", "impl ^alloc::boxed::X for S {}"),
            ("alloc", "macro_rules! make { ($k:ident) => { pub fn f(x: $k::vec::Vec<u8>) { drop(x) } }; }\nmake!(^alloc);"),
            ("alloc", "make! {\n    first: [one, two],\n    ^alloc\n}"),
            ("alloc", "macro_rules! make { () => { use ^alloc::vec::Vec as V; pub fn f(x: V<u8>) { drop(x) } }; }"),
            ("alloc", "#[cfg(test)] mod tests { use ^alloc::vec::Vec; }"),
            ("heap", "pub fn f() { /* ñé漢 */ ^heap::trim(); }"),
            ("heap", "pub fn f() {\n\t\t^heap::trim(); }"),
            ("heap", "pub fn f(xs: &[u8]) { g(xs, ^heap::trim); }"),
            ("heap", "pub fn f(a: usize, b: S<2>) -> bool { a > ::^heap::LEAST }"),
            ("alloc", "impl<T> ::^alloc::boxed::X for S<T> {}"),
            ("arena", "pub struct S(pub(crate) ::^arena::Arena);"),
            ("heap", "pub fn f() {\n    let s = S { a, b: 2 };\n    ^heap::trim();\n}"),
        ] {
            assert_eq!(at(&format!("nothing named `{name}` is in scope"), source), Some(Lack::Library(name)), "{source}");
        }
        // The name is in what a macro of another crate writes, and the place is its call; and an error without a place.
        assert_eq!(at("nothing named `alloc` is in scope", "^other::make! { x }"), Some(Lack::Library("alloc")));
        assert_eq!(lack("nothing named `alloc` is in scope", None), Some(Lack::Library("alloc")));
    }

    /// With the library given too, the compiler refuses each of these.
    #[test]
    fn no_library_is_missing_where_its_name_is_that_of_something_else() {
        for source in [
            "pub fn f() -> u8 { let x = ^heap; x }",
            "pub fn f() -> u8 { ^heap() }",
            "pub fn f(x: ^heap) { drop(x) }",
            "pub fn f() { ^heap { a: 1 }; }",
            "pub fn f() { g(1, ^heap); }",
            "pub fn f() { println!(\"{}\", ^heap); }",
            "pub fn f() { assert_eq!((1, [^heap]), g()); }",
            "#[derive(^heap)]",
            "use self::^heap::X;",
            "use crate::^heap::X;",
            "use super::super::^heap::X;",
            "use $crate::^heap::X;",
            "pub fn f() { $x::^heap::trim(); }",
            "pub fn f() { $std::^heap::trim(); }",
            "pub fn f() { serde::^heap::trim(); }",
            "use serde::{\n    de::{self, Error},\n    ^heap::X,\n};",
        ] {
            assert_eq!(at("nothing named `heap` is in scope", source), None, "{source}");
        }
        for name in ["serde", "std", "core", "third_party", "alloc2"] {
            assert_eq!(at(&format!("nothing named `{name}` is in scope"), &format!("use ^{name}::Serialize;")), None, "{name}");
        }
        assert_eq!(lack("`u8` has no method `heap` in scope", None), None);
        assert_eq!(lack("expected a value", None), None);
    }

    #[test]
    fn an_item_that_a_library_lacks_is_named_with_the_library() {
        let nothing = |name: &str, source: &str| at(&format!("nothing named `{name}` is in scope"), source);
        assert_eq!(nothing("string", "use alloc::^string::String;"), item("alloc", "string"));
        assert_eq!(nothing("string", "use alloc::{vec::Vec as V, ^string::String as S};"), item("alloc", "string"));
        assert_eq!(nothing("Nope", "use ::alloc::vec::^Nope;"), item("alloc", "vec::Nope"));
        assert_eq!(nothing("error", "use core::^error::Error;"), item("core", "error"));
        assert_eq!(nothing("System", "use std::alloc::^System;"), item("std", "alloc::System"));
        // The name of a library, but in another.
        assert_eq!(nothing("heap", "pub fn f() { std::process::^heap::x(); }"), item("std", "process::heap"));
        assert_eq!(nothing("heap", "use std::{\n    mem,\n    ^heap::X,\n};"), item("std", "heap"));
        assert_eq!(nothing("heap", "use std::{mem::{self, swap}, collections::{BTreeMap, ^heap::Y}};"), item("std", "collections::heap"));
        assert_eq!(nothing("S", "use crate::alloc::^S;"), None);
    }

    /// The message has the macro's name alone.
    #[test]
    fn the_library_of_a_macro_is_read_in_the_path_of_its_call() {
        let no_macro = |name: &str, source: &str| at(&format!("no macro named `{name}` is in scope"), source);
        assert_eq!(no_macro("lent_local", "^access::lent_local! { mod m: u8, uses [std] }"), Some(Lack::Library("access")));
        assert_eq!(no_macro("lent_local", "pub fn f() { ^::access::lent_local!(); }"), Some(Lack::Library("access")));
        assert_eq!(no_macro("lent_local", "macro_rules! m { () => { ^access::lent_local!{} }; }"), Some(Lack::Library("access")));
        assert_eq!(no_macro("nothing", "pub fn f() { ^std::nothing!(); }"), item("std", "nothing"));
        for source in ["^lent_local! {}", "^crate::lent_local! {}", "^serde::access::lent_local! {}", "macro_rules! m { ($x:ident) => { $x^::lent_local!{} }; }"] {
            assert_eq!(no_macro("lent_local", source), None, "{source}");
        }
        assert_eq!(lack("no macro named `lent_local` is in scope", None), None);
    }

    /// What a crate has decides it where the words are the same.
    #[test]
    fn a_library_that_a_crate_has_is_not_what_it_lacks() {
        let given = |all: &[&str], tests: &[&str]| {
            let set = |names: &[&str]| names.iter().filter_map(|n| Libraries::named(n)).collect::<Libraries>();
            Given { all: set(all), tests: set(tests) }
        };
        let of = |message: &str, line: &str, given: Given| lack_of(message, Some((&format!("//! Text.\n{line}\n"), 2, 1 + line.find("access").or(line.find("string")).unwrap())), given);
        const NO_MACRO: &str = "no macro named `lent_local` is in scope";
        assert_eq!(of(NO_MACRO, "access::lent_local! {}", given(&[], &[])), Some(Lack::Library("access")));
        assert_eq!(of(NO_MACRO, "access::lent_local! {}", given(&["access"], &[])), item("access", "lent_local"));
        // The crate itself is compiled without what its tests have.
        assert_eq!(of(NO_MACRO, "access::lent_local! {}", given(&[], &["access"])), Some(Lack::Library("access")));
        assert_eq!(of("nothing named `access` is in scope", "use access::Lent;", given(&["access"], &[])), None);
        const NO_STRING: &str = "nothing named `string` is in scope";
        assert_eq!(of(NO_STRING, "use alloc::string::String;", given(&["alloc"], &[])), item("alloc", "string"));
        // Then `alloc` is a module of the crate's own.
        assert_eq!(of(NO_STRING, "use alloc::string::String;", given(&["access"], &[])), None);
        const CLASH: &str = "`access` could mean more than one thing";
        assert_eq!(of(CLASH, "use access::Lent;", given(&[], &["access"])), Some(Lack::Clash("access")));
        assert_eq!(of(CLASH, "use access::Lent;", given(&["alloc"], &[])), None);
    }

    #[test]
    fn an_import_of_a_proof_lacks_a_library_of_rattles_or_another() {
        let not_found = |module: &str, first: &str| lack(&format!("module `{module}`: not found: `{first}` {NOT_FOUND}"), None);
        for name in ["arena", "bump", "process"] {
            assert_eq!(not_found(&format!("Rattle.{name}"), &format!("Rattle.{name}")), Some(Lack::Library(library(name).unwrap().name)));
            // In a ghost block.
            assert_eq!(not_found(&format!("Rattle.{name}.specs"), "Rattle"), Some(Lack::Library(library(name).unwrap().name)));
        }
        for name in ["mathlib", "reals_classical", "mylogic"] {
            assert_eq!(not_found(name, name), Some(Lack::AnttLibrary(name.into())));
        }
        assert_eq!(not_found("mathlib.Logic", "mathlib"), Some(Lack::AnttLibrary("mathlib".into())));
        for (module, first) in [("Rattle.nosuch", "Rattle.nosuch"), ("Rattle", "Rattle"), ("Rattle.std.nosuch", "Rattle"), ("specs", "specs"), ("proofs.Wire", "proofs")] {
            assert_eq!(not_found(module, first), None, "{module}");
        }
        assert_eq!(lack("module `Rattle.heap.specs` has no `Heap` that can be named from here (names in it that begin alike: `heap_definition`)", None), None);
    }

    #[test]
    fn a_library_clashes_where_its_name_is_that_of_a_module_too() {
        assert_eq!(at("`heap` could mean more than one thing", "mod m { use super::*; use ^heap::S; }"), Some(Lack::Clash("heap")));
        assert_eq!(at("this name could mean more than one thing", "mod m { use super::*; ^access::lent_local!{} }"), Some(Lack::Clash("access")));
        assert_eq!(lack("`process` could mean more than one thing", None), Some(Lack::Clash("process")));
        for (message, source) in [
            ("`heap` could mean more than one thing", "pub fn f() { T::^heap(); }"),
            ("`heap` could mean more than one thing", "pub fn f() { <T as A>::^heap(); }"),
            ("`heap` could mean more than one thing", "pub fn f() { let x = ^heap; }"),
            ("`wire` could mean more than one thing", "use ^wire::S;"),
            ("this name could mean more than one thing", "^serde::json!{}"),
            ("this name could mean more than one thing", "x.^heap()"),
        ] {
            assert_eq!(at(message, source), None, "{message}: {source}");
        }
    }

    #[test]
    fn a_constant_a_variable_and_an_axiom_are_read() {
        for item in ["core::sync::atomic::plain::Atomic", "core::mem::size_of", "std::thread::local_key::LocalKey", "other::width", "core::num::unsigned::powers::impl-u32::pow", "generated_5515cc7a453fbe40"] {
            let message = format!("the codegen interfaces don't describe `{item}`, so one is out of date, or a constant needs it and the crate's rule lacks `const_eval = True`");
            assert_eq!(lack(&message, None), Some(Lack::ConstEval));
        }
        const NO_VARIABLE: &str = "the build gives no variable of this name, as with `--env`";
        for (source, name) in [
            ("pub fn f() -> &'static str { ^env!(\"CARGO_PKG_VERSION\") }", Some("CARGO_PKG_VERSION")),
            ("pub fn f() -> &'static str { ^std::env!(\"X\", \"say\") }", Some("X")),
            // Its name is on another line, or a macro of the crate's has it.
            ("pub fn f() -> &'static str { ^env!(\n \"X\") }", None),
            ("pub fn f() -> &'static str { ^m!(\"X\") }", None),
        ] {
            assert_eq!(at(NO_VARIABLE, source), Some(Lack::Variable(name.map(String::from))), "{source}");
        }
        for axiom in ["Prim.Axiom.lem", "Rattle.axiom_declared.crate.proofs.n"] {
            assert_eq!(lack(&format!("this rests on the axiom `{axiom}`"), None), Some(Lack::Axiom(axiom.into())));
        }
    }

    #[test]
    fn every_library_that_the_compiler_asks_for_is_found_in_what_it_wrote() {
        let files = [
            ("two/src/lib.rt", "use heap::trim;\nuse alloc::vec::Vec as V;\npub fn f() -> u8 { process }\naccess::lent_local! { mod m: u8, uses [std] }\n"),
            ("two/src/a.rt", "use std::{\n    mem,\n    bump::X,\n};\n"),
        ];
        let line_at = |file: &str, line: usize| files.iter().find(|(f, _)| *f == file)?.1.lines().nth(line - 1).map(String::from);
        let said = "\u{1b}[1merror: nothing named `heap` is in scope\u{1b}[0m\n --> two/src/lib.rt:1:5\n  |\n1 | use heap::trim;\n  |     ^^^^\n\n\
            error: nothing named `alloc` is in scope\n --> two/src/lib.rt:2:5\n  |\n2 | use alloc::vec::Vec as V;\n  |     ^^^^^\n\n\
            warning: nothing named `os` is in scope\n --> two/src/lib.rt:2:5\n\n\
            error: nothing named `process` is in scope\n --> two/src/lib.rt:3:20\n  |\n3 | pub fn f() -> u8 { process }\n  |                    ^^^^^^^\n\n\
            error: no macro named `lent_local` is in scope\n --> two/src/lib.rt:4:1\n  |\n4 | access::lent_local! { mod m: u8, uses [std] }\n  | ^^^^^^^\n\n\
            error: nothing named `bump` is in scope\n --> two/src/a.rt:3:5\n  |\n3 |     bump::X,\n  |     ^^^^\n\n\
            error: module `Rattle.arena`: not found: `Rattle.arena` is no child of the module that writes it and no module that a `use` line of it brings\n --> two/proofs/Lib.antt:2:6\n\nfound 6 errors\n";
        let names = |said: &str| missing_libraries(said, &line_at).iter().map(|l| l.name).collect::<Vec<_>>();
        assert_eq!(names(said), ["access", "alloc", "arena", "heap"]);
        assert_eq!(names("found 1 error\n"), [""; 0]);
        // A failure of any length is read whole: rack shows no more than twenty errors.
        let many: String = (1..=30).map(|n| format!("error: expected a value\n --> two/src/lib.rt:{n}:1\n\n")).collect();
        assert_eq!(names(&format!("{many}{said}")), ["access", "alloc", "arena", "heap"]);
    }
}
