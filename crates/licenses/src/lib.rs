//! The texts of the licences a published library may use (specification section 5), and whether
//! a LICENSE file is one of them.
//!
//! Each identifier of `rack_schema::LICENSES` has its text, from the SPDX licence list. In a
//! template, `<<copyright>>` and `<<holder>>` stand for the copyright lines and the holder's name,
//! which differ from library to library. Apache-2.0's is the licence's own text, whose appendix's
//! copyright line is the field.

use std::sync::OnceLock;

/// The copyright line of Apache-2.0's appendix.
pub const APACHE_COPYRIGHT: &str = "Copyright [yyyy] [name of copyright owner]";

/// The end of Apache-2.0's terms, before the appendix that shows how to apply it.
const APACHE_END: &str = "END OF TERMS AND CONDITIONS";

/// The most a field may hold, in characters.
const WILDCARD_MAX: usize = 1000;

const TEXTS: &[(&str, &str)] = &[
    ("Apache-2.0", include_str!("../texts/Apache-2.0.txt")),
    ("MIT", include_str!("../texts/MIT.txt")),
    ("BSD-2-Clause", include_str!("../texts/BSD-2-Clause.txt")),
    ("BSD-3-Clause", include_str!("../texts/BSD-3-Clause.txt")),
    ("ISC", include_str!("../texts/ISC.txt")),
    ("Zlib", include_str!("../texts/Zlib.txt")),
];

/// The text of the Apache License 2.0, as the Apache Software Foundation publishes it.
pub fn apache2() -> &'static [u8] {
    include_bytes!("../texts/Apache-2.0.txt")
}

/// Why rack's licence texts cannot be read.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Error(pub String);

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for Error {}

/// The template of a licence: its text with the fields marked, or `None` for an identifier rack
/// has no text of.
pub fn template(id: &str) -> Result<Option<String>, Error> {
    let Some((_, text)) = TEXTS.iter().find(|(i, _)| *i == id) else {
        return Ok(None);
    };
    if id != "Apache-2.0" {
        return Ok(Some(text.to_string()));
    }
    if !text.contains(APACHE_COPYRIGHT) {
        return Err(Error("the Apache-2.0 text has no appendix copyright line".into()));
    }
    Ok(Some(text.replacen(APACHE_COPYRIGHT, "<<copyright>>", 1)))
}

/// Folds case and collapses every run of white space to one space, so that a licence's line
/// breaks and indentation do not matter.
fn normalize(s: &str) -> String {
    let lower: String = s.chars().flat_map(char::to_lowercase).collect();
    lower.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// A licence template over normalized text: literal pieces, each field between two of them
/// standing for 1 to 1000 characters.
struct Pattern {
    pieces: Vec<String>,
}

/// The fields of a normalized template: `<<` then one or more of a-z then `>>`.
fn split_fields(norm: &str) -> Vec<String> {
    let b = norm.as_bytes();
    let mut pieces = Vec::new();
    let mut last = 0;
    let mut i = 0;
    while i + 1 < b.len() {
        if b[i] == b'<' && b[i + 1] == b'<' {
            let mut j = i + 2;
            while j < b.len() && b[j].is_ascii_lowercase() {
                j += 1;
            }
            if j > i + 2 && j + 1 < b.len() && b[j] == b'>' && b[j + 1] == b'>' {
                pieces.push(norm[last..i].to_string());
                last = j + 2;
                i = j + 2;
                continue;
            }
        }
        i += 1;
    }
    pieces.push(norm[last..].to_string());
    pieces
}

impl Pattern {
    fn compile(text: &str) -> Pattern {
        Pattern { pieces: split_fields(&normalize(text)) }
    }

    /// Whether the normalized text is the template, whole.
    fn matches(&self, norm: &str) -> bool {
        let Some(rest) = norm.strip_prefix(self.pieces[0].as_str()) else {
            return false;
        };
        let mut reachable = vec![norm.len() - rest.len()];
        for piece in &self.pieces[1..] {
            let mut next = Vec::new();
            for &start in &reachable {
                // Each end of a field of 1 to 1000 characters, followed by the piece.
                for (count, (offset, c)) in norm[start..].char_indices().enumerate() {
                    if count == WILDCARD_MAX {
                        break;
                    }
                    let end = start + offset + c.len_utf8();
                    if norm[end..].starts_with(piece.as_str()) {
                        next.push(end + piece.len());
                    }
                }
            }
            next.sort_unstable();
            next.dedup();
            if next.is_empty() {
                return false;
            }
            reachable = next;
        }
        reachable.contains(&norm.len())
    }
}

fn patterns() -> &'static Result<Vec<(&'static str, Vec<Pattern>)>, Error> {
    static PATTERNS: OnceLock<Result<Vec<(&'static str, Vec<Pattern>)>, Error>> = OnceLock::new();
    PATTERNS.get_or_init(|| {
        let mut out = Vec::new();
        for &id in rack_schema::LICENSES {
            let text = template(id)?.ok_or_else(|| Error(format!("rack has no text of {id}")))?;
            let mut texts = vec![text.clone()];
            // Apache-2.0 is often distributed without its appendix, which only shows how to
            // apply the licence.
            if id == "Apache-2.0" {
                let i = text.find(APACHE_END).ok_or_else(|| Error("the Apache-2.0 template has no END OF TERMS AND CONDITIONS".into()))?;
                texts.push(text[..i + APACHE_END.len()].to_string());
            }
            out.push((id, texts.iter().map(|t| Pattern::compile(t)).collect()));
        }
        Ok(out)
    })
}

/// Whether a LICENSE file's text is the licence with SPDX identifier `id`: its text, apart from
/// case, white space and the copyright lines.
pub fn matches(id: &str, text: &[u8]) -> Result<bool, Error> {
    let all = patterns().as_ref().map_err(Clone::clone)?;
    let Some((_, patterns)) = all.iter().find(|(i, _)| *i == id) else {
        return Ok(false);
    };
    let norm = normalize(&String::from_utf8_lossy(text));
    Ok(patterns.iter().any(|p| p.matches(&norm)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use rack_schema::LICENSES;

    fn filled(id: &str) -> String {
        if id == "Apache-2.0" {
            return String::from_utf8(apache2().to_vec()).unwrap();
        }
        template(id).unwrap().unwrap().replace("<<copyright>>", "Copyright (c) 2026 Example Authors").replace("<<holder>>", "Example Authors")
    }

    // Each licence's LICENSE matches its own identifier, with any copyright lines, and no other.
    #[test]
    fn test_matches() {
        for id in LICENSES {
            for other in LICENSES {
                let ok = matches(other, filled(id).as_bytes()).unwrap();
                assert_eq!(ok, id == other, "{id}'s text matches {other}: {ok}");
            }
        }
        // Reflowed and with the appendix filled in, Apache-2.0 still matches; its terms alone do
        // too.
        let apache = filled("Apache-2.0").replace(APACHE_COPYRIGHT, "Copyright 2026 Example Authors");
        let reflowed = apache.split_whitespace().collect::<Vec<_>>().join("\n");
        assert!(matches("Apache-2.0", reflowed.as_bytes()).unwrap(), "a filled-in, reflowed Apache-2.0 does not match");
        let full = filled("Apache-2.0");
        let terms = &full[..full.find(APACHE_END).unwrap() + APACHE_END.len()];
        assert!(matches("Apache-2.0", terms.as_bytes()).unwrap(), "Apache-2.0's terms without the appendix do not match");
        let evil = filled("MIT") + "\nAlso, you may not use this for evil.\n";
        assert!(!matches("MIT", evil.as_bytes()).unwrap(), "MIT with an added condition matches");
    }

    // A copyright field holds at most 1000 characters.
    #[test]
    fn test_field_is_bounded() {
        let text = |n: usize| template("MIT").unwrap().unwrap().replace("<<copyright>>", &"c".repeat(n));
        assert!(matches("MIT", text(1000).as_bytes()).unwrap());
        assert!(!matches("MIT", text(1001).as_bytes()).unwrap());
    }

    // The embedded Apache-2.0 text is the repository's own LICENSE.
    #[test]
    fn test_apache2_is_the_repositorys_license() {
        let data = std::fs::read(concat!(env!("CARGO_MANIFEST_DIR"), "/../../LICENSE")).unwrap();
        assert!(data == apache2(), "the embedded Apache-2.0 text differs from LICENSE");
    }
}
