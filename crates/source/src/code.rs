//! The words of Rattle and Rust-dialect source outside its comments and literals, and from them whether a crate shows a test, and
//! whether it calls foreign code or is called by it.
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

/// The tokens of `source`, each with its line, from 1. A lifetime and a number are neither.
fn tokens(source: &[u8]) -> impl Iterator<Item = (usize, Token<'_>)> {
    let (mut i, mut line, mut unclosed) = (0, 1, Unclosed::default());
    std::iter::from_fn(move || {
        while i < source.len() {
            let (kind, len) = rattle_token(source, i, &mut unclosed);
            let (text, at) = (&source[i..i + len], line);
            i += len;
            line += text.iter().filter(|b| **b == b'\n').count();
            match kind {
                Lexeme::Word => return Some((at, Token::Word(text))),
                Lexeme::Mark => return Some((at, Token::Mark(text))),
                _ => {}
            }
        }
        None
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
    let (mut found, mut i, mut line, mut unclosed) = (ForeignCode::default(), 0, 1, Unclosed::default());
    let mut next = || {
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
    };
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
