//! The --json result: one JSON document on stdout, its objects' members in a fixed order and
//! its strings escaped as section 8.1's encoder escapes them (no HTML escaping; U+2028, U+2029
//! and invalid UTF-8 escaped).

use std::collections::BTreeMap;

/// A JSON value with its object members in the order they are written.
#[derive(Debug, Clone, PartialEq)]
pub enum J {
    Null,
    Bool(bool),
    Int(i64),
    Str(String),
    Arr(Vec<J>),
    Obj(Vec<(String, J)>),
}

impl J {
    /// An object with these members, in this order.
    pub fn obj<'k>(members: impl IntoIterator<Item = (&'k str, J)>) -> J {
        J::Obj(members.into_iter().map(|(k, v)| (k.to_string(), v)).collect())
    }

    /// An object of a map's members, by key.
    pub fn map(m: &BTreeMap<String, String>) -> J {
        J::Obj(m.iter().map(|(k, v)| (k.clone(), J::Str(v.clone()))).collect())
    }

    /// An object whose members are sorted by name, as a map is written.
    pub fn sorted(mut members: Vec<(String, J)>) -> J {
        members.sort_by(|a, b| a.0.cmp(&b.0));
        J::Obj(members)
    }

    pub fn str(s: impl Into<String>) -> J {
        J::Str(s.into())
    }

    pub fn strs(items: &[String]) -> J {
        J::Arr(items.iter().map(|s| J::Str(s.clone())).collect())
    }

    pub fn opt(s: &Option<String>) -> J {
        s.as_ref().map_or(J::Null, |s| J::Str(s.clone()))
    }

    /// The value followed by a newline.
    pub fn encode(&self) -> Vec<u8> {
        let mut out = Vec::new();
        self.write(&mut out);
        out.push(b'\n');
        out
    }

    fn write(&self, out: &mut Vec<u8>) {
        match self {
            J::Null => out.extend_from_slice(b"null"),
            J::Bool(b) => out.extend_from_slice(if *b { b"true" } else { b"false" }),
            J::Int(n) => out.extend_from_slice(n.to_string().as_bytes()),
            J::Str(s) => write_string(out, s.as_bytes()),
            J::Arr(items) => {
                out.push(b'[');
                for (i, v) in items.iter().enumerate() {
                    if i > 0 {
                        out.push(b',');
                    }
                    v.write(out);
                }
                out.push(b']');
            }
            J::Obj(members) => {
                out.push(b'{');
                for (i, (k, v)) in members.iter().enumerate() {
                    if i > 0 {
                        out.push(b',');
                    }
                    write_string(out, k.as_bytes());
                    out.push(b':');
                    v.write(out);
                }
                out.push(b'}');
            }
        }
    }
}

/// Writes a JSON string: quotes and backslashes escaped, control characters as \b, \f, \n, \r,
/// \t or \u00XX, U+2028 and U+2029 as \u2028 and \u2029, and each invalid UTF-8 byte as \ufffd.
fn write_string(out: &mut Vec<u8>, s: &[u8]) {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    out.push(b'"');
    let mut i = 0;
    while i < s.len() {
        let b = s[i];
        if b < 0x80 {
            match b {
                b'"' | b'\\' => out.extend_from_slice(&[b'\\', b]),
                0x08 => out.extend_from_slice(b"\\b"),
                0x0c => out.extend_from_slice(b"\\f"),
                b'\n' => out.extend_from_slice(b"\\n"),
                b'\r' => out.extend_from_slice(b"\\r"),
                b'\t' => out.extend_from_slice(b"\\t"),
                0x00..=0x1f => out.extend_from_slice(&[b'\\', b'u', b'0', b'0', HEX[(b >> 4) as usize], HEX[(b & 0xf) as usize]]),
                _ => out.push(b),
            }
            i += 1;
            continue;
        }
        let n = utf8_len(&s[i..]);
        if n == 0 {
            out.extend_from_slice(b"\\ufffd");
            i += 1;
            continue;
        }
        let c = &s[i..i + n];
        if c == "\u{2028}".as_bytes() {
            out.extend_from_slice(b"\\u2028");
        } else if c == "\u{2029}".as_bytes() {
            out.extend_from_slice(b"\\u2029");
        } else {
            out.extend_from_slice(c);
        }
        i += n;
    }
    out.push(b'"');
}

/// The length of the valid UTF-8 character at the start of `s`, or 0 when it is not one.
fn utf8_len(s: &[u8]) -> usize {
    let n = match s[0] {
        0xc2..=0xdf => 2,
        0xe0..=0xef => 3,
        0xf0..=0xf4 => 4,
        _ => return 0,
    };
    if s.len() >= n && std::str::from_utf8(&s[..n]).is_ok() { n } else { 0 }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_strings_are_escaped_as_section_8_1_says() {
        let s = J::str("a\"b\\c<&>\u{1}\u{8}\u{c}\n\r\t\u{7f}é\u{2028}\u{2029}");
        assert_eq!(String::from_utf8(s.encode()).unwrap(), "\"a\\\"b\\\\c<&>\\u0001\\b\\f\\n\\r\\t\u{7f}é\\u2028\\u2029\"\n");
        let mut out = Vec::new();
        write_string(&mut out, b"a\xffb\xe2\x80");
        assert_eq!(out, b"\"a\\ufffdb\\ufffd\\ufffd\"");
    }
}
