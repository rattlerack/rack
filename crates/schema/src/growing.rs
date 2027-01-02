//! The documents that may grow, by the rules of specification section 7.4, and the one reader of all of them.
//!
//! A field that this rack does not know is passed over, at every level, and the order of the fields does not matter. What a rack may
//! not pass over has a name, which the document, or the entry that it is about, lists in `needs`: a rack that lacks one of the document's
//! names reads nothing more of it, and one that lacks one of an entry's does not use that entry. A document of another form has another number
//! in `schema`, which is such a need too. The documents from before these rules, such as the catalog, have a fixed form.
//!
//! The fields of a document's first form keep that form for good, also in an entry that needs what a reader lacks: a rack refuses the whole
//! document where one of them is missing or is something else. Whoever needs another shape adds a field and a need, and never gives an old field a
//! new type.

use std::collections::BTreeSet;

use crate::Error;
use crate::encode::{m, strings};
use crate::fields::*;
use crate::json::{MAX_SAFE_INTEGER, Member, Mode, Value, parse};

/// What this rack understands beyond the first form of these documents, by the names that `needs` has for it.
pub const UNDERSTANDS: &[&str] = &[];

/// The form of these documents that this rack reads.
const FORM: i64 = 1;

/// The longest text in such a document, in bytes, known or not.
const MAX_TEXT_BYTES: usize = 1 << 16;
/// The most elements of a list, and the most fields of an object, known or not.
const MAX_ELEMENTS: usize = 1 << 16;
/// The most names that a document or an entry may need.
const MAX_NEEDS: usize = 64;

/// Reads a document of at most `limit` bytes. Numbers are whole, no field is there twice, and the nesting has the bound of
/// [`parse`]; a text or a list that is too long is named by its field.
pub(crate) fn parse_growing(data: &[u8], limit: usize) -> Result<Value, Error> {
    let v = parse(data, Mode::Strict, limit)?;
    bounded(&v, "")?;
    Ok(v)
}

fn bounded(v: &Value, path: &str) -> Result<(), Error> {
    match v {
        Value::String(s) => bounded_bytes(MAX_TEXT_BYTES)(s, path),
        Value::Array(elements) => {
            few(elements.len(), path)?;
            elements.iter().enumerate().try_for_each(|(i, v)| bounded(v, &index(path, i)))
        }
        Value::Object(members) => {
            few(members.len(), path)?;
            members.iter().try_for_each(|f| {
                bounded_bytes(MAX_TEXT_BYTES)(&f.name, path)?;
                bounded(&f.value, &join(path, &f.name))
            })
        }
        Value::Null | Value::Bool(_) | Value::Number(_) => Ok(()),
    }
}

fn few(n: usize, path: &str) -> Result<(), Error> {
    if n > MAX_ELEMENTS { Err(field_error(path, format!("has {n} entries, more than {MAX_ELEMENTS}"))) } else { Ok(()) }
}

/// Opens a document of the kind `kind`, with what it needs, all of which is among `understands`. Nothing else of it is read before that
/// is known: where it needs more, its other fields may mean something else.
pub(crate) fn open<'a>(v: &'a Value, kind: &'static str, understands: &[&str]) -> Result<(Object<'a>, Vec<String>), Error> {
    let mut o = as_object(v, "")?;
    o.string("kind", &one_of(&[kind]))?;
    let form = o.integer("schema", 1, MAX_SAFE_INTEGER)?;
    if form != FORM {
        return Err(Error::NeedsNewerRack(vec![format!("form {form} of it")]));
    }
    let needs = o.needs()?;
    let unknown = not_understood(&needs, understands);
    if unknown.is_empty() { Ok((o, needs)) } else { Err(Error::NeedsNewerRack(unknown)) }
}

/// The Lean model's `unknown` (formal/RackFormal/Promotions.lean): those of some names that are not among `understands`.
pub fn not_understood(needs: &[String], understands: &[impl AsRef<str>]) -> Vec<String> {
    needs.iter().filter(|n| !understands.iter().any(|u| u.as_ref() == n.as_str())).cloned().collect()
}

/// The fields that every such document begins with.
pub(crate) fn heading(kind: &str, needs: &[String]) -> Vec<Member> {
    vec![m("schema", Value::int(FORM)), m("kind", Value::str(kind)), m("needs", strings(needs))]
}

/// The name of something that a document or an entry needs: `[a-z][a-z0-9-]{0,63}`.
fn check_need(s: &str, path: &str) -> Result<(), Error> {
    let plain = s.starts_with(|c: char| c.is_ascii_lowercase()) && s.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-');
    if plain && s.len() <= 64 { Ok(()) } else { Err(field_error(path, format!("{s:?} is not the name of something to understand: 1 to 64 of a-z, 0-9 and -, the first a letter"))) }
}

/// The name of a platform: `[a-z][a-z0-9_.-]{0,63}`. One that the table of platforms does not have is another computer's, whatever it looks
/// like, and no reason to refuse the document. The platform list asks for more, since the racks from before these rules read that one.
pub(crate) fn check_platform_name(s: &str, path: &str) -> Result<(), Error> {
    let plain = s.starts_with(|c: char| c.is_ascii_lowercase()) && s.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || "_.-".contains(c));
    if plain && s.len() <= 64 { Ok(()) } else { Err(field_error(path, format!("{s:?} is not a platform's name: 1 to 64 of a-z, 0-9, _, . and -, the first a letter"))) }
}

impl Object<'_> {
    /// Reads the field `needs`: what a rack has to understand, by name, each once.
    pub fn needs(&mut self) -> Result<Vec<String>, Error> {
        let (values, path) = self.array("needs", MAX_NEEDS)?;
        let mut seen = BTreeSet::new();
        values
            .iter()
            .enumerate()
            .map(|(i, v)| {
                let at = index(&path, i);
                let name = as_string(v, &at, &check_need)?;
                if seen.insert(name.clone()) { Ok(name) } else { Err(field_error(&at, format!("repeats {name:?}"))) }
            })
            .collect()
    }

    /// The fields that no reader asked for, which this rack does not know. Whoever writes the document again keeps them.
    pub fn others(&self) -> Vec<Member> {
        self.unread().cloned().collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn open_as(text: &str, understands: &[&str]) -> Result<Vec<String>, Error> {
        let v = parse_growing(text.as_bytes(), 1 << 20)?;
        open(&v, "wings", understands).map(|(o, _)| o.others().into_iter().map(|f| f.name).collect())
    }

    #[test]
    fn a_field_that_is_not_known_is_passed_over_wherever_it_stands() {
        for text in [
            r#"{"schema":1,"kind":"wings","needs":[],"span":{"many":[true,null,-7]}}"#,
            r#"{ "span": {"many": [true, null, -7]}, "needs": [], "kind": "wings", "schema": 1 }"#,
        ] {
            assert_eq!(open_as(text, &[]).unwrap(), ["span"]);
        }
    }

    #[test]
    fn what_a_document_needs_and_this_rack_lacks_is_named_before_anything_else() {
        let text = r#"{"schema":1,"kind":"wings","needs":["feathers","lift"],"registryId":7}"#;
        assert_eq!(open_as(text, &["lift"]), Err(Error::NeedsNewerRack(vec!["feathers".into()])));
        assert_eq!(open_as(text, &["lift", "feathers"]).unwrap(), ["registryId"]);
        // Nothing but its kind and its number is asked of a later form.
        let e = open_as(r#"{"schema":2,"kind":"wings"}"#, &[]).unwrap_err();
        assert!(e.to_string().contains("form 2") && e.to_string().contains("rack self update"), "{e}");
    }

    #[test]
    fn a_document_that_breaks_a_rule_is_refused_by_the_field() {
        let long = "x".repeat(MAX_TEXT_BYTES + 1);
        let many = vec!["0"; MAX_ELEMENTS + 1].join(",");
        let deep = format!("{}{}", "[".repeat(64), "]".repeat(64));
        for (text, why) in [
            (r#"{"schema":1,"kind":"tails","needs":[]}"#.to_string(), "kind: \"tails\" is not one of wings"),
            (r#"{"schema":0,"kind":"wings","needs":[]}"#.into(), "schema: must be from 1"),
            (r#"{"schema":1,"kind":"wings"}"#.into(), "needs: is required"),
            (r#"{"schema":1,"kind":"wings","needs":["a","a"]}"#.into(), "needs[1]: repeats"),
            (r#"{"schema":1,"kind":"wings","needs":["A b"]}"#.into(), "needs[0]: \"A b\" is not the name"),
            (r#"{"schema":1,"kind":"wings","needs":[],"a":1,"a":1}"#.into(), "duplicate member name \"a\""),
            (r#"{"schema":1,"kind":"wings","needs":[],"a":{"b":1.5}}"#.into(), "1.5 is not an integer"),
            (format!(r#"{{"schema":1,"kind":"wings","needs":[],"a":["{long}"]}}"#), "a[0]: has 65537 bytes"),
            (format!(r#"{{"schema":1,"kind":"wings","needs":[],"a":{{"b":[{many}]}}}}"#), "a.b: has 65537 entries"),
            (format!(r#"{{"schema":1,"kind":"wings","needs":[],"a":{deep}}}"#), "nesting deeper than 64"),
            (r#"{"schema":1,"kind":"wings","needs":[]"#.into(), "unexpected end of input"),
        ] {
            let e = open_as(&text, &[]).expect_err(why).to_string();
            assert!(e.contains(why), "{why}: {e}");
        }
        assert!(matches!(parse_growing(&[b' '; 9], 8), Err(Error::TooLarge { size: 9, limit: 8 })));
    }
}
