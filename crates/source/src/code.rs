//! The words of Rattle and Rust-dialect source outside its comments and literals, and from them whether a crate shows a test, and
//! whether it calls foreign code or is called by it, and whether it names a crate of Rattle's library that it is given only then.
//!
//! Rattle's compiler alone knows a crate's tests, since a macro may write one. So this reading decides only whether
//! BUILD.bazel has a test target, and a build of a crate without one has the compiler confirm that there is no test
//! (rack-workflow's staged builds).
//!
//! It knows no AnTT, so it reads the text of a contract as if it were Rattle: the words of one count too, and a quote in a comment there
//! starts a string.

use crate::lex::{Lexeme, Unclosed, lex, rattle_token};

/// A piece of source outside comments and literals.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Token<'a> {
    /// A name or a keyword.
    Word(&'a [u8]),
    /// Punctuation, or bytes that have no place in the language.
    Mark(&'a [u8]),
}

/// The pieces of `source` but its spaces and comments, each with its line, from 1.
fn pieces(source: &[u8]) -> impl Iterator<Item = (Lexeme, &[u8], usize)> {
    let (mut i, mut line, mut unclosed) = (0, 1, Unclosed::default());
    std::iter::from_fn(move || {
        while i < source.len() {
            let (kind, len) = rattle_token(source, i, &mut unclosed);
            let (text, at) = (&source[i..i + len], line);
            i += len;
            line += text.iter().filter(|b| **b == b'\n').count();
            if !matches!(kind, Lexeme::Space | Lexeme::Comment | Lexeme::Doc | Lexeme::InnerDoc) {
                return Some((kind, text, at));
            }
        }
        None
    })
}

/// The tokens of `source`, each with its line, from 1. A lifetime and a number are neither.
fn tokens(source: &[u8]) -> impl Iterator<Item = (usize, Token<'_>)> {
    pieces(source).filter_map(|(kind, text, at)| match kind {
        Lexeme::Word => Some((at, Token::Word(text))),
        Lexeme::Mark => Some((at, Token::Mark(text))),
        _ => None,
    })
}

/// What a source has of foreign code, which Rattle links with a program's own.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct ForeignCode {
    /// It declares C functions in an `extern` block, or names a type of theirs.
    pub calls: bool,
    /// It has a function that C can call. Rattle proves no program as a whole that has one.
    pub called: bool,
    /// The line of the first `extern "Rust"` block, whose functions only rustc links.
    pub rust: Option<usize>,
}

/// What `source` has of foreign code, in a macro's rules too. Each starts with `extern`: before `{` it begins a block, before `fn` and a
/// name a function, and before `fn(` a type. An `extern "Rattle"` block declares Rattle's own functions, and `extern crate` a crate.
pub fn foreign_code(source: &[u8]) -> ForeignCode {
    let (mut found, mut all) = (ForeignCode::default(), pieces(source));
    let mut next = || all.next();
    let mut now = next();
    while let Some((kind, text, at)) = now {
        now = next();
        if kind != Lexeme::Word || text != b"extern" {
            continue;
        }
        let mut abi: &[u8] = b"\"C\"";
        if let Some((Lexeme::Quoted, text, _)) = now {
            abi = text;
            now = next();
        }
        let names = |abi: &[u8], name: &[u8]| abi.windows(name.len()).any(|w| w == name);
        match now {
            Some((Lexeme::Mark, b"{", _)) if names(abi, b"\"Rattle\"") => {}
            Some((Lexeme::Mark, b"{", _)) if names(abi, b"\"Rust\"") => found.rust = found.rust.or(Some(at)),
            Some((Lexeme::Mark, b"{", _)) => found.calls = true,
            Some((Lexeme::Word, b"fn", _)) if !names(abi, b"\"Rattle\"") => {
                now = next();
                if matches!(now, Some((Lexeme::Mark, b"(", _))) { found.calls = true } else { found.called = true }
            }
            _ => {}
        }
    }
    found
}

/// The first condition on a feature that `source` writes, by its line and the feature's name: `feature = "NAME"` in a `cfg`, a `cfg_attr` or a
/// `cfg!`, in a macro's rules too.
pub fn written_feature(source: &[u8]) -> Option<(usize, String)> {
    let all: Vec<_> = pieces(source).collect();
    let is = |i: usize, kind: Lexeme, text: &[u8]| all.get(i).is_some_and(|(k, t, _)| *k == kind && *t == text);
    let conditions = (0..all.len()).filter(|i| is(*i, Lexeme::Word, b"cfg") || is(*i, Lexeme::Word, b"cfg_attr"));
    conditions.into_iter().find_map(|i| {
        let open = if is(i + 1, Lexeme::Mark, b"!") { i + 2 } else { i + 1 };
        if !is(open, Lexeme::Mark, b"(") {
            return None;
        }
        let mut depth = 0;
        for at in open..all.len() {
            match all[at] {
                (Lexeme::Mark, b"(", _) => depth += 1,
                (Lexeme::Mark, b")", _) => depth -= 1,
                (Lexeme::Word, b"feature", line) if is(at + 1, Lexeme::Mark, b"=") => {
                    if let Some((Lexeme::Quoted, name, _)) = all.get(at + 2) {
                        return Some((line, String::from_utf8_lossy(name).trim_matches('"').to_string()));
                    }
                }
                _ => {}
            }
            if depth == 0 {
                break;
            }
        }
        None
    })
}

/// Where `source` stands as it is read: a module, or a block inside one.
#[derive(Default)]
struct Scope {
    /// The scope around it, whose names it sees too. A module sees none of those around it.
    outer: Option<usize>,
    /// It gives the name to something else, such as `use std::process;` or `mod process`.
    is_other: bool,
    /// It takes all the names of a module, one of which may be this.
    takes_all: bool,
    /// A path in it starts with the name.
    starts_path: bool,
    /// So does the path of a `use` in it.
    is_used: bool,
}

/// Whether `source` names the crate `name`, which no line of rack.toml gives it: by `use name::..`, `::name::..`, `extern crate name`, or
/// a path `name::..` where nothing else has that name. What the name means after a `use other::*;` cannot be told here, and such a
/// path alone names no crate: a `use` of the crate does.
pub fn names_crate(source: &[u8], name: &str) -> bool {
    let name = name.as_bytes();
    let all: Vec<Token> = tokens(source).map(|(_, t)| t).collect();
    let is = |i: usize, t: Token| all.get(i) == Some(&t);
    let (word, path) = (|i: usize, w: &'static [u8]| is(i, Token::Word(w)), Token::Mark(b"::"));
    let (mut scopes, mut open, mut i) = (vec![Scope::default()], vec![0], 0);
    while i < all.len() {
        let here = *open.last().expect("the file's own scope is never closed");
        match all[i] {
            Token::Word(b"use") if !is(i + 1, Token::Mark(b"<")) => {
                let end = (i..all.len()).find(|n| is(*n, Token::Mark(b";"))).unwrap_or(all.len());
                if used(&all[i + 1..end], name, &mut scopes[here]) {
                    return true;
                }
                i = end;
            }
            Token::Word(b"extern") if word(i + 1, b"crate") && is(i + 2, Token::Word(name)) => return true,
            Token::Word(b"mod") => {
                scopes[here].is_other |= is(i + 1, Token::Word(name));
                if is(i + 2, Token::Mark(b"{")) {
                    scopes.push(Scope::default());
                    open.push(scopes.len() - 1);
                    i += 2;
                }
            }
            Token::Mark(b"{") => {
                scopes.push(Scope { outer: Some(here), ..Scope::default() });
                open.push(scopes.len() - 1);
            }
            Token::Mark(b"}") if open.len() > 1 => drop(open.pop()),
            Token::Word(w) if w == name && is(i + 1, path) => {
                let after = |n: usize| i.checked_sub(n).map(|at| all[at]);
                match after(1) {
                    // `::name::..` is the crate, and in `a::name::..` or `<A>::name::..` it is something of another.
                    Some(t) if t == path => {
                        if !matches!(after(2), Some(Token::Word(w)) if !STARTS_PATH.contains(&w)) && !matches!(after(2), Some(Token::Mark(b">" | b">>" | b"]" | b")"))) {
                            return true;
                        }
                    }
                    Some(Token::Mark(b"$" | b".")) => {}
                    _ => scopes[here].starts_path = true,
                }
            }
            _ => {}
        }
        i += 1;
    }
    let seen = |from: usize| std::iter::successors(Some(from), |n| scopes[*n].outer);
    (0..scopes.len()).any(|n| {
        let is_other = seen(n).any(|s| scopes[s].is_other);
        !is_other && (scopes[n].is_used || scopes[n].starts_path && !seen(n).any(|s| scopes[s].takes_all))
    })
}

/// The keywords after which a path may begin with `::`.
const STARTS_PATH: [&[u8]; 12] = [b"as", b"break", b"dyn", b"else", b"for", b"if", b"impl", b"in", b"match", b"mut", b"return", b"while"];

/// Reads the tree of one `use`, between that word and its semicolon, into `scope`. True where it names the crate whatever else has the name.
fn used(tree: &[Token], name: &[u8], scope: &mut Scope) -> bool {
    // For each open brace, whether what it holds starts a path of its own, as in `use {std::fs, process::Command};`.
    let (mut starts, mut around, mut last, mut from_root) = (true, vec![], None, false);
    let mut root = false;
    for (i, t) in tree.iter().enumerate() {
        let next = tree.get(i + 1);
        match t {
            Token::Mark(b"::") if starts => from_root = true,
            Token::Mark(b"::") => {}
            Token::Mark(b"{") => {
                around.push((starts, last, from_root));
            }
            Token::Mark(b"}" | b",") => {
                let (outer, before, rooted) = if *t == Token::Mark(b"}") { around.pop().unwrap_or((true, None, false)) } else { around.last().copied().unwrap_or((true, None, false)) };
                (starts, last, from_root, root) = (outer, before, rooted, false);
            }
            Token::Mark(b"*") => scope.takes_all = true,
            Token::Word(b"as") => {
                scope.is_other |= next == Some(&Token::Word(name)) && !root;
                (starts, last) = (false, None);
            }
            Token::Word(w) => {
                if starts {
                    root = *w == name;
                    if root && from_root {
                        return true;
                    }
                    scope.is_used |= root;
                } else {
                    // What `self` stands for is the word before it.
                    let named = if *w == b"self" { last } else { Some(*w) };
                    let ends = !matches!(next, Some(Token::Mark(b"::") | Token::Word(b"as")));
                    scope.is_other |= ends && !root && named == Some(name) && tree[..i].last() != Some(&Token::Word(b"as"));
                }
                (starts, last) = (false, Some(*w));
            }
            Token::Mark(_) => {}
        }
    }
    false
}

/// Whether `source` shows a test, or anything that may be one: an attribute `test`, or a `cfg` or `cfg_attr` that names
/// `test`, in a macro's rules too.
pub fn shows_tests(source: &[u8]) -> bool {
    let mut all = tokens(source).map(|(_, t)| t).peekable();
    while let Some(t) = all.next() {
        if t != Token::Mark(b"#") {
            continue;
        }
        all.next_if_eq(&Token::Mark(b"!"));
        if all.next_if_eq(&Token::Mark(b"[")).is_none() {
            continue;
        }
        // `r#test` is `test`.
        let first = matches!(all.peek(), Some(Token::Word(b"test" | b"cfg" | b"cfg_attr" | b"r")));
        let mut depth = 1;
        while depth > 0 {
            match all.next() {
                Some(Token::Mark(b"[")) => depth += 1,
                Some(Token::Mark(b"]")) => depth -= 1,
                Some(Token::Word(b"test")) if first => return true,
                Some(_) => {}
                None => return false,
            }
        }
    }
    false
}

/// The targets that a crate's root file says it supports, in a `#![targets("…")]`, and the line that says it; none when it
/// says nothing of them, and so supports each that its dependencies do.
pub fn written_targets(root: &str) -> Option<(usize, Vec<String>)> {
    let mut all = lex(root).into_iter().filter(|t| !matches!(t.kind, Lexeme::Space | Lexeme::Comment | Lexeme::Doc | Lexeme::InnerDoc)).peekable();
    // A crate's own attributes come before its first item.
    while all.next_if(|t| t.text == "#").is_some() && all.next_if(|t| t.text == "!").is_some() && all.next_if(|t| t.text == "[").is_some() {
        let (mut depth, mut inside) = (1, Vec::new());
        while depth > 0 {
            let t = all.next()?;
            depth += i32::from(t.text == "[") - i32::from(t.text == "]");
            inside.push(t);
        }
        if inside[0].text == "targets" {
            let line = 1 + root[..inside[0].at].matches('\n').count();
            return Some((line, inside.iter().filter(|t| t.kind == Lexeme::Quoted).map(|t| t.text.trim_matches('"').to_string()).collect()));
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_targets_of_a_crate_are_those_its_root_writes() {
        let of = |source: &str| written_targets(source).map(|(line, targets)| (line, targets.join(" ")));
        for (source, want) in [
            ("//! Hex.\n#![total]\n#![targets(\"x86_64-linux\")]\npub fn a() {}", Some((3, "x86_64-linux"))),
            ("#![targets(\"x86_64-linux\", /* a Mac */\n    \"aarch64-macos\")]", Some((1, "x86_64-linux aarch64-macos"))),
            ("// #![targets(\"x86_64-linux\")]\n#![uses([a], [b])]\n# ! [ targets(\"aarch64-macos\") ]", Some((3, "aarch64-macos"))),
            ("#![total]\n#[derive(Clone)]\nstruct A;", None),
            ("pub mod inner { #![targets(\"x86_64-linux\")] }", None),
            ("const S: &str = \"#![targets(\\\"x86_64-linux\\\")]\";", None),
            ("#![targets(", None),
            ("", None),
        ] {
            assert_eq!(of(source), want.map(|(line, targets)| (line, targets.to_string())), "{source}");
        }
    }

    #[test]
    fn foreign_code_is_told_from_what_only_names_it() {
        const NONE: ForeignCode = ForeignCode { calls: false, called: false, rust: None };
        let (calls, called) = (ForeignCode { calls: true, ..NONE }, ForeignCode { called: true, ..NONE });
        for (source, want) in [
            ("unsafe extern \"C\" {\n    safe fn crc32(bytes: &[u8]) -> u32;\n}", calls),
            ("unsafe extern /* C's */ {}", calls),
            ("unsafe extern r\"C\" { fn f(); }", calls),
            ("fn by(f: extern \"C\" fn(u8) -> u8) {}", calls),
            ("macro_rules! c { ($n:ident) => { unsafe extern \"C\" { fn $n(); } }; }", calls),
            ("pub extern \"C\" fn area(x: u8) -> u8 { x }", called),
            ("macro_rules! c { ($n:ident) => { extern \"C\" fn $n() {} }; }", called),
            ("unsafe extern \"C\" { fn f(); }\nextern \"C\" fn g() {}", ForeignCode { calls: true, called: true, rust: None }),
            ("//! Text.\n#[rust_path = \"std\"]\nextern \"Rust\" { type String; }", ForeignCode { rust: Some(3), ..NONE }),
            ("unsafe extern \"Rattle\" { fn allocate(); }", NONE),
            ("extern crate alloc;", NONE),
            ("// extern \"C\" {}\n/// extern \"C\" fn a() {}\nconst S: &str = \"extern \\\"C\\\" {\";", NONE),
            ("fn external() {} struct r#extern;", NONE),
        ] {
            assert_eq!(foreign_code(source.as_bytes()), want, "{source}");
        }
    }

    #[test]
    fn a_feature_is_read_where_a_condition_names_it() {
        for (source, want) in [
            ("//! Fast.\n#[cfg(feature = \"fast\")]\npub fn f() {}", Some((2, "fast"))),
            ("#![cfg_attr(not(feature = \"std\"), no_std)]", Some((1, "std"))),
            ("pub fn f() -> bool {\n    cfg!(all(unix, feature = \"simd\"))\n}", Some((2, "simd"))),
            ("#[cfg(unix)] fn a() {}\n#[cfg(any(\n    feature = \"a\",\n    feature = \"b\",\n))] fn b() {}", Some((3, "a"))),
            ("macro_rules! m { () => { #[cfg(feature = \"x\")] mod x; }; }", Some((1, "x"))),
            ("#[cfg(target_feature = \"avx2\")] fn a() {}", None),
            ("#[cfg(unix)] fn a() { let feature = \"x\"; }", None),
            ("// #[cfg(feature = \"fast\")]\nconst S: &str = \"cfg(feature = 1)\";", None),
            ("#[doc(cfg)] fn cfg(feature: u8) {}", None),
            ("", None),
        ] {
            assert_eq!(written_feature(source.as_bytes()), want.map(|(line, name)| (line, name.to_string())), "{source}");
        }
    }

    // Rust's own `std::process` has the name too, which most programs mean by it.
    #[test]
    fn a_crate_is_named_by_the_paths_that_lead_to_it() {
        for source in [
            "use process::Command;",
            "use process::{Command, Stdio};",
            "use process;",
            "use process as p;\nfn a() { p::Command::new(\"cc\"); }",
            "use ::process::Command;",
            "use {std::fs, process::Command};",
            "pub use process::Output;",
            "extern crate process;",
            "fn a() { process::Command::new(\"cc\"); }",
            "fn a() -> process::Output { b() }",
            "fn a() { let c = ::process::Command::new(\"cc\"); }",
            "fn a() { return ::process::b(); }",
            "use std::process;\nfn a() { ::process::Command::new(\"cc\"); }",
            "macro_rules! run { ($n:expr) => { ::process::Command::new($n) }; }",
            "mod a { use std::process; fn b() { process::exit(1) } }\nmod c { fn d() { process::Command::new(\"cc\"); } }",
            "use std::process;\nmod c { use process::Command; }",
            "fn a() { use std::process; process::exit(1) }\nfn b() { process::Command::new(\"cc\"); }",
            "mod tests { use super::*; use process::Command; }",
        ] {
            assert!(names_crate(source.as_bytes(), "process"), "{source}");
        }
        for source in [
            "",
            "use std::process;\nfn a() { process::exit(1) }",
            "use std::process;\nuse process::exit;",
            "use std::process::Command;",
            "use std::process::{self, ExitCode};\nfn a() { process::exit(1) }",
            "use std::{env, process};\nfn a() { process::exit(1) }",
            "use std::{env, process::{self, ExitCode}};\nfn a() { process::exit(1) }",
            "use {std::process, std::env};\nfn a() { process::exit(1) }",
            "use std::{fs, process::ExitCode, env};",
            "use crate::work as process;\nfn a() { process::run() }",
            "mod process;\nuse process::run;",
            "mod process { pub fn run() {} }\nfn a() { process::run() }",
            "fn a() { std::process::exit(1) }",
            "fn a() { core :: process :: abort() }",
            "fn a() { crate::process::run(); self::process::run(); super::process::run() }",
            "macro_rules! run { () => { $crate::process::run() }; }",
            "fn a() { if x { use std::process; if y { process::exit(1) } } }",
            "fn a() { process::exit(1) }\nuse std::process;",
            "use std::process;\nmod tests { use super::*; fn a() { process::exit(1) } }",
            "// use process::Command;\nconst S: &str = \"process::Command\";",
            "fn process(process: u8) -> u8 { process }",
            "fn a() { b.process::<u8>(); <A as B>::process::<u8>() }",
            "use processes::Command;",
        ] {
            assert!(!names_crate(source.as_bytes(), "process"), "{source}");
        }
    }

    // A crate with tests is never taken for one without, wherever its tests are written.
    #[test]
    fn a_source_that_may_have_a_test_shows_it() {
        for source in [
            "#[test]\nfn a() {}",
            "#[test] fn a() {}",
            "# /* why */ [ test ]\nfn a() {}",
            "#[r#test] fn a() {}",
            "mod inner { mod deeper { #[test] #[should_panic] fn a() {} } }",
            "#[cfg(test)]\nmod tests;",
            "#![cfg(test)]\nfn helper() {}",
            "#[cfg(all(target_os = \"linux\", test))] mod tests { }",
            "#[cfg_attr(feature = \"x\", test)] fn a() {}",
            "macro_rules! each { ($n:ident) => { #[test] fn $n() {} }; }",
            "const Q: char = '\"'; #[test] fn a() {} const R: char = '\"';",
            "const Q: char = '\\''; #[test] fn a() {}",
            "const S: &str = r#\"a \" b\"#; #[test] fn a() {}",
            "const S: &str = \"\\\\\"; #[test] fn a() {}",
            "fn f<'a>(x: &'a u8) {} #[test] fn a() {}",
            "/* a /* nested */ comment */ #[test] fn a() {}",
            "// 가 '\n#[test] fn a() {}",
        ] {
            assert!(shows_tests(source.as_bytes()), "{source}");
        }
    }

    #[test]
    fn a_source_without_a_test_shows_none() {
        for source in [
            "",
            "/// Say `#[test]` to write a test.\nfn a() {}",
            "/* #[test] fn a() {} */",
            "const S: &str = \"#[test]\"; const R: &str = r#\"\"#[test]\"#;",
            "fn test() {} mod tests {} fn b() { test() }",
            "#[uses(test)] fn a() {}",
            "#[doc = \"test\"] #[derive(Clone)] struct A([u8; 2]);",
            "#[cfg(feature = \"test\")] fn a() {}",
            "#[total] fn a() -> u8 ensures { result ≡ 7 } { 7 }",
        ] {
            assert!(!shows_tests(source.as_bytes()), "{source}");
        }
    }
}
