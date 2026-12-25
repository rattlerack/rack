//! What rack reads in Rattle and Rust-dialect source: its words outside comments and literals,
//! and from them whether a crate shows a test.
//!
//! Rattle's compiler alone knows a crate's tests, since a macro may write one. So this reading
//! decides only whether BUILD.bazel has a test target, and a build of a crate without one has the
//! compiler confirm that there is no test (rack-workflow's staged builds).

use std::path::Path;

use rack_failure::{Code, Error, Result};

/// A piece of source outside comments and literals.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Token<'a> {
    /// A name or a keyword.
    Word(&'a [u8]),
    /// Any other byte that is not white space.
    Mark(u8),
}

/// The tokens of `source`, each with its line, from 1.
pub fn tokens(source: &[u8]) -> Tokens<'_> {
    Tokens { s: source, i: 0, line: 1 }
}

pub struct Tokens<'a> {
    s: &'a [u8],
    i: usize,
    line: usize,
}

impl<'a> Iterator for Tokens<'a> {
    type Item = (usize, Token<'a>);

    fn next(&mut self) -> Option<Self::Item> {
        let s = self.s;
        while self.i < s.len() {
            let i = self.i;
            let c = s[i];
            if let Some(end) = skipped(&s[i..]) {
                let end = (i + end).min(s.len());
                self.line += s[i..end].iter().filter(|b| **b == b'\n').count();
                self.i = end;
            } else if c == b'_' || c.is_ascii_alphabetic() {
                let word = s[i..].iter().take_while(|b| **b == b'_' || b.is_ascii_alphanumeric()).count();
                self.i += word;
                return Some((self.line, Token::Word(&s[i..i + word])));
            } else {
                self.i += 1;
                return Some((self.line, Token::Mark(c)));
            }
        }
        None
    }
}

/// How many bytes the white space, comment or literal that starts `s` has, or `None` for code. What
/// is not closed ends with the source.
fn skipped(s: &[u8]) -> Option<usize> {
    let c = s[0];
    if c.is_ascii_whitespace() {
        return Some(1);
    }
    if s.starts_with(b"//") {
        return Some(s.iter().position(|b| *b == b'\n').unwrap_or(s.len()));
    }
    if s.starts_with(b"/*") {
        let (mut depth, mut i) = (0, 0);
        while i < s.len() {
            if s[i..].starts_with(b"/*") {
                depth += 1;
                i += 2;
            } else if s[i..].starts_with(b"*/") {
                depth -= 1;
                i += 2;
            } else {
                i += 1;
            }
            if depth == 0 {
                break;
            }
        }
        return Some(i);
    }
    if c == b'"' || ((c == b'b' || c == b'c') && s.get(1) == Some(&b'"')) {
        let mut i = if c == b'"' { 1 } else { 2 };
        while i < s.len() && s[i] != b'"' {
            i += if s[i] == b'\\' { 2 } else { 1 };
        }
        return Some(i + 1);
    }
    if is_raw_string(s) {
        let open = s.iter().position(|b| *b == b'"').expect("a raw string has a quote");
        let mut end = vec![b'"'];
        end.extend(s[..open].iter().filter(|b| **b == b'#'));
        let rest = &s[open + 1..];
        return Some(rest.windows(end.len()).position(|w| w == end).map_or(s.len(), |k| open + 1 + k + end.len()));
    }
    if c == b'\'' {
        // A character literal ('x', '\n', '\u{..}'), or a lifetime.
        if s.len() > 2 && s[1] == b'\\'
            && let Some(k) = s[3..].iter().position(|b| *b == b'\'')
        {
            return Some(3 + k + 1);
        }
        let size = utf8_rune_len(&s[1..]);
        if size > 0 && s.get(1 + size) == Some(&b'\'') {
            return Some(1 + size + 1);
        }
    }
    None
}

/// The length of the first UTF-8 character of `s`: 0 at the end, 1 for an invalid byte.
fn utf8_rune_len(s: &[u8]) -> usize {
    let n = match s.first() {
        None => return 0,
        Some(0xc2..=0xdf) => 2,
        Some(0xe0..=0xef) => 3,
        Some(0xf0..=0xf4) => 4,
        Some(_) => return 1,
    };
    if s.len() >= n && std::str::from_utf8(&s[..n]).is_ok() { n } else { 1 }
}

/// Whether `s` starts a raw string literal: r"…", r#"…"#, br"…" or cr"…".
fn is_raw_string(s: &[u8]) -> bool {
    let s = if s.starts_with(b"br") || s.starts_with(b"cr") { &s[1..] } else { s };
    let Some(rest) = s.strip_prefix(b"r") else { return false };
    let hashes = rest.iter().take_while(|b| **b == b'#').count();
    rest[hashes..].starts_with(b"\"")
}

/// Whether `source` shows a test, or anything that may be one: an attribute `test`, or a `cfg` or
/// `cfg_attr` that names `test`, in a macro's rules too.
pub fn shows_tests(source: &[u8]) -> bool {
    let mut all = tokens(source).map(|(_, t)| t).peekable();
    while let Some(t) = all.next() {
        if t != Token::Mark(b'#') {
            continue;
        }
        all.next_if_eq(&Token::Mark(b'!'));
        if all.next_if_eq(&Token::Mark(b'[')).is_none() {
            continue;
        }
        // `r#test` is `test`.
        let first = matches!(all.peek(), Some(Token::Word(b"test" | b"cfg" | b"cfg_attr" | b"r")));
        let mut depth = 1;
        while depth > 0 {
            match all.next() {
                Some(Token::Mark(b'[')) => depth += 1,
                Some(Token::Mark(b']')) => depth -= 1,
                Some(Token::Word(b"test")) if first => return true,
                Some(_) => {}
                None => return false,
            }
        }
    }
    false
}

/// Whether any source of the project in `dir` shows a test ([`shows_tests`]): every file under its
/// src/, whatever its name, since a module's path may give any. One that cannot be read is an
/// error, and never a crate without tests.
pub fn project_shows_tests(dir: &Path) -> Result<bool> {
    fn walk(path: &Path, shown: &str) -> Result<bool> {
        let cannot = |e| Error::wrap(Code::Io, e, format!("cannot read {shown}, to see whether the crate has tests")).with("file", shown);
        let meta = std::fs::symlink_metadata(path).map_err(cannot)?;
        if meta.is_dir() {
            for e in std::fs::read_dir(path).map_err(cannot)? {
                let e = e.map_err(cannot)?;
                if walk(&e.path(), &format!("{shown}/{}", e.file_name().to_string_lossy()))? {
                    return Ok(true);
                }
            }
            return Ok(false);
        }
        if !meta.is_file() {
            return Err(Error::new(Code::Io, format!("{shown} is not a regular file or folder: a project's sources are its own files")).with("file", shown));
        }
        Ok(shows_tests(&std::fs::read(path).map_err(cannot)?))
    }
    let src = dir.join("src");
    match std::fs::symlink_metadata(&src) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(false),
        _ => walk(&src, "src"),
    }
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

    #[test]
    fn a_projects_tests_are_found_in_any_file_of_its_sources() {
        let dir = std::env::temp_dir().join(format!("rack-shows-tests-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("src/deep/er")).unwrap();
        assert!(!project_shows_tests(&dir).unwrap());
        std::fs::write(dir.join("src/lib.rs"), "#[path = \"deep/er/t.inc\"] mod t;").unwrap();
        // Outside src/, nothing is the crate's.
        std::fs::create_dir_all(dir.join("tests")).unwrap();
        std::fs::write(dir.join("tests/a.rt"), "#[test] fn a() {}").unwrap();
        assert!(!project_shows_tests(&dir).unwrap());
        std::fs::write(dir.join("src/deep/er/t.inc"), "#[test] fn a() {}").unwrap();
        assert!(project_shows_tests(&dir).unwrap());
        std::fs::remove_file(dir.join("src/deep/er/t.inc")).unwrap();
        std::os::unix::fs::symlink("/nowhere", dir.join("src/deep/er/t.rt")).unwrap();
        let e = project_shows_tests(&dir).unwrap_err();
        assert!(e.code == Code::Io && e.to_string().contains("src/deep/er/t.rt"), "{e}");
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
