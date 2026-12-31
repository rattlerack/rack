//! Files, as the protocol names them, and places in their text, which it counts in UTF-16 units from 0.

use std::path::{Component, Path, PathBuf};

use serde_json::{Value, json};

/// The path that a `file:` URI names; `None` for any other URI, and for another host's file.
pub fn path_of(uri: &str) -> Option<PathBuf> {
    let rest = uri.strip_prefix("file://")?;
    let path = rest.strip_prefix("localhost").unwrap_or(rest);
    if !path.starts_with('/') {
        return None;
    }
    let mut out = Vec::with_capacity(path.len());
    let mut bytes = path.bytes();
    while let Some(b) = bytes.next() {
        if b == b'%' {
            let hex = |b: Option<u8>| b.and_then(|b| (b as char).to_digit(16));
            out.push((hex(bytes.next())? * 16 + hex(bytes.next())?) as u8);
        } else {
            out.push(b);
        }
    }
    Some(PathBuf::from(String::from_utf8(out).ok()?))
}

/// The URI of an absolute path.
pub fn uri_of(path: &Path) -> String {
    use std::os::unix::ffi::OsStrExt;
    let mut out = String::from("file://");
    for b in path.as_os_str().as_bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'/' | b'-' | b'.' | b'_' | b'~' => out.push(*b as char),
            _ => out.push_str(&format!("%{b:02X}")),
        }
    }
    out
}

/// A path without `.` and `..`, by its text alone.
pub fn clean(path: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for c in path.components() {
        match c {
            Component::ParentDir => {
                out.pop();
            }
            Component::CurDir => {}
            c => out.push(c),
        }
    }
    out
}

fn utf16(s: &str) -> usize {
    s.chars().map(char::len_utf16).sum()
}

/// The range that a mark covers, from a compiler's line and column, which count characters from 1: the word there, or
/// without a column the line's text. A place past the text's end is brought back to it.
pub fn range(text: &str, line: u32, column: Option<u32>) -> Value {
    let lines: Vec<&str> = text.lines().collect();
    let at = (line.max(1) as usize - 1).min(lines.len().saturating_sub(1));
    let whole = lines.get(at).copied().unwrap_or("");
    let indent = whole.chars().take_while(|c| c.is_whitespace()).count();
    let count = whole.trim_end().chars().count();
    let start = column.map_or(indent, |c| c.max(1) as usize - 1).min(count);
    let word = |c: &char| c.is_alphanumeric() || *c == '_';
    let end = match column {
        None => count,
        Some(_) => start + whole.chars().skip(start).take_while(word).count().max(1).min(count - start),
    };
    let unit = |n: usize| utf16(&whole.chars().take(n).collect::<String>());
    json!({"start": {"line": at, "character": unit(start)}, "end": {"line": at, "character": unit(end)}})
}

/// The byte of a text that a position names, if the text has it.
pub fn byte_of(text: &str, line: usize, character: usize) -> Option<usize> {
    let start = if line == 0 { 0 } else { text.match_indices('\n').nth(line - 1)?.0 + 1 };
    let whole = text[start..].split('\n').next()?;
    let mut units = 0;
    for (i, c) in whole.char_indices() {
        if units >= character {
            return Some(start + i);
        }
        units += c.len_utf16();
    }
    (units >= character).then_some(start + whole.len())
}

/// The range that some bytes of a text take.
pub fn span(text: &str, bytes: std::ops::Range<usize>) -> Value {
    let at = |byte: usize| {
        let before = &text[..byte];
        let start = before.rfind('\n').map_or(0, |i| i + 1);
        json!({"line": before.matches('\n').count(), "character": utf16(&before[start..])})
    };
    json!({"start": at(bytes.start), "end": at(bytes.end)})
}

/// Whether a name of Rattle's stands at this byte, or ends there.
pub fn is_name(text: &str, byte: usize) -> bool {
    rack_source::lex(text).iter().any(|t| t.kind == rack_source::Lexeme::Word && !t.antt && !rack_source::is_keyword(t) && (t.at..=t.at + t.text.len()).contains(&byte))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_uri_names_the_path_it_was_made_from() {
        for path in ["/home/a/src/lib.rt", "/a b/ℕ%20/x#?.antt"] {
            assert_eq!(path_of(&uri_of(Path::new(path))).as_deref(), Some(Path::new(path)));
        }
        assert_eq!(path_of("file:///a%3Ab").as_deref(), Some(Path::new("/a:b")));
        for other in ["untitled:Untitled-1", "file://elsewhere/a", "file:///a%2", "file:///%ff"] {
            assert_eq!(path_of(other), None, "{other}");
        }
    }

    #[test]
    fn a_mark_covers_the_word_or_the_line() {
        let text = "fn f() {\n    𝓁 ≤ valu + 1  \n\n}\n";
        let r = |line, column| {
            let v = range(text, line, column);
            (v["start"]["line"].as_u64().unwrap(), v["start"]["character"].as_u64().unwrap(), v["end"]["character"].as_u64().unwrap())
        };
        // 𝓁 is one character, and two units.
        assert_eq!(r(2, Some(9)), (1, 9, 13), "a word");
        assert_eq!(r(2, Some(7)), (1, 7, 8), "a sign");
        assert_eq!(r(2, None), (1, 4, 17), "a line without its spaces");
        assert_eq!(r(3, Some(1)), (2, 0, 0), "an empty line");
        assert_eq!(r(99, Some(99)), (3, 1, 1), "past the end");
        assert_eq!(range("", 1, None), json!({"start": {"line": 0, "character": 0}, "end": {"line": 0, "character": 0}}));
    }

    #[test]
    fn a_position_is_a_byte_and_back() {
        let text = "fn f() {\n    𝓁 ≤ valu\n}";
        let at = text.find("valu").unwrap();
        assert_eq!(span(text, at..at + 4), json!({"start": {"line": 1, "character": 9}, "end": {"line": 1, "character": 13}}));
        assert_eq!([byte_of(text, 1, 9), byte_of(text, 0, 0), byte_of(text, 2, 1)], [Some(at), Some(0), Some(text.len())]);
        assert_eq!([byte_of(text, 1, 99), byte_of(text, 9, 0)], [None, None]);
    }

    #[test]
    fn a_path_is_cleaned_by_its_text() {
        assert_eq!(clean(Path::new("/given/editor/a/../../../toolchain/./x")), Path::new("/toolchain/x"));
    }
}
