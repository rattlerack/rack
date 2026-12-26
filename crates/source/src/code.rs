//! The words of Rattle and Rust-dialect source outside its comments and literals, and from them whether a crate shows a test.
//!
//! Rattle's compiler alone knows a crate's tests, since a macro may write one. So this reading decides only whether
//! BUILD.bazel has a test target, and a build of a crate without one has the compiler confirm that there is no test
//! (rack-workflow's staged builds).
//!
//! It knows no AnTT, so it reads the text of a contract as if it were Rattle: the words of one count too, and a quote in a comment there
//! starts a string.

use crate::lex::{Lexeme, Unclosed, rattle_token};

/// A piece of source outside comments and literals.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Token<'a> {
    /// A name or a keyword.
    Word(&'a [u8]),
    /// Punctuation, or bytes that have no place in the language.
    Mark(&'a [u8]),
}

/// The tokens of `source`, each with its line, from 1. A lifetime and a number are neither.
pub fn tokens(source: &[u8]) -> impl Iterator<Item = (usize, Token<'_>)> {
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

#[cfg(test)]
mod tests {
    use super::*;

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
