//! The promotion list of specification section 7.4: a signed document with a number of its own, which says which toolchains
//! were promoted for each platform, one after another. It points to a file of the platform list by toolchain and platform, and
//! repeats nothing of it. It is signed in an [`Envelope`](crate::Envelope), as the catalog is.
//!
//! Each entry says which rack is the oldest that can use the toolchain. Every rack reads that, the platform, the toolchain and
//! whether it was taken back; one that is older reads nothing more of it, so any other field may be new there.

use crate::Error;
use crate::canonical::canonical;
use crate::documents::MAX_PAYLOAD_BYTES;
use crate::encode::{m, nullable};
use crate::fields::*;
use crate::json::{MAX_SAFE_INTEGER, Mode, Value, parse};
use crate::platforms::check_platform;
use crate::time::{Time, format_time};
use crate::version::Version;

/// What the document says it is, so that it is never taken for another that the same key signs.
const KIND: &str = "promotions";

/// The most entries of a list: 1,024 toolchains for 8 platforms.
const MAX_PROMOTIONS: usize = 1024 * 8;
/// The longest reason for which a toolchain is taken back, in characters.
const MAX_REASON: usize = 512;

/// The field of an entry that alone may change, and only from null to a reason.
pub const TAKEN_BACK: &str = "takenBack";

/// That a toolchain was promoted for a platform.
#[derive(Debug, Clone, PartialEq)]
pub struct Promotion {
    pub platform: String,
    pub toolchain: String,
    /// The oldest rack that can use it.
    pub rack: String,
    /// Why it was taken back, if it was.
    pub taken_back: Option<String>,
    /// The entry as it was signed, with what a rack that is too old for it does not know.
    record: Value,
}

impl Promotion {
    /// A promotion made now.
    pub fn new(platform: &str, toolchain: &str, rack: &str, promoted_at: Time) -> Result<Promotion, Error> {
        let record = Value::obj(vec![
            m("platform", Value::str(platform)),
            m("toolchain", Value::str(toolchain)),
            m("rack", Value::str(rack)),
            m("promotedAt", Value::str(format_time(promoted_at))),
            m(TAKEN_BACK, Value::Null),
        ]);
        Promotion::read(&record, "", &Version::of(crate::THIS_RACK))
    }

    /// Reads an entry as the rack of version `own` does.
    fn read(v: &Value, path: &str, own: &Version) -> Result<Promotion, Error> {
        let mut o = as_object(v, path)?;
        let platform = o.string("platform", &check_platform)?;
        let toolchain = o.string("toolchain", &check_version)?;
        let rack = o.string("rack", &check_version)?;
        let taken_back = o.nullable_string(TAKEN_BACK, &bounded_text(1, MAX_REASON))?;
        if Version::of(&rack) <= *own {
            o.time("promotedAt")?;
            o.done()?;
        }
        Ok(Promotion { platform, toolchain, rack, taken_back, record: v.clone() })
    }

    /// The entry, taken back for a reason.
    pub fn take_back(&self, reason: &str) -> Result<Promotion, Error> {
        bounded_text(1, MAX_REASON)(reason, TAKEN_BACK)?;
        let Value::Object(mut members) = self.record.clone() else { unreachable!("an entry is an object") };
        members.iter_mut().filter(|f| f.name == TAKEN_BACK).for_each(|f| f.value = Value::str(reason));
        Ok(Promotion { taken_back: Some(reason.into()), record: Value::Object(members), ..self.clone() })
    }

    /// The entry as a JSON value.
    pub fn value(&self) -> Value {
        self.record.clone()
    }
}

/// A promotion list, the bytes an envelope signs.
#[derive(Debug, Clone, PartialEq)]
pub struct Promotions {
    pub registry_id: String,
    /// Its own number, one higher with each list, which is not a catalog's.
    pub number: i64,
    pub issued_at: Time,
    /// The catalog whose platform list has each file that is named here.
    pub catalog_sequence: i64,
    pub catalog_payload_sha256: String,
    /// In the order of promotion.
    pub promotions: Vec<Promotion>,
    /// The digest of the list before it; none for the first.
    pub previous_payload_sha256: Option<String>,
}

impl Promotions {
    /// Reads a list, which must be in RFC 8785 canonical form, as this rack does.
    pub fn parse(data: &[u8]) -> Result<Promotions, Error> {
        Promotions::read(data, &Version::of(crate::THIS_RACK))
    }

    /// Reads a list as the rack of version `own` does.
    pub fn read(data: &[u8], own: &Version) -> Result<Promotions, Error> {
        let v = parse(data, Mode::Strict, MAX_PAYLOAD_BYTES)?;
        if canonical(&v)? != data {
            return Err(field_error("", "the promotion list is not in RFC 8785 canonical form"));
        }
        let mut o = as_object(&v, "")?;
        o.schema_version()?;
        o.string("kind", &one_of(&[KIND]))?;
        let registry_id = o.string("registryId", &check_uuid)?;
        let number = o.integer("number", 1, MAX_SAFE_INTEGER)?;
        let issued_at = o.time("issuedAt")?;
        let catalog_sequence = o.integer("catalogSequence", 1, MAX_SAFE_INTEGER)?;
        let catalog_payload_sha256 = o.string("catalogPayloadSha256", &check_digest)?;
        let (values, path) = o.array("promotions", MAX_PROMOTIONS)?;
        let promotions = values.iter().enumerate().map(|(i, v)| Promotion::read(v, &index(&path, i), own)).collect::<Result<_, _>>()?;
        let previous_payload_sha256 = o.nullable_string("previousPayloadSha256", &check_digest)?;
        o.done()?;
        if (number == 1) != previous_payload_sha256.is_none() {
            return Err(field_error("previousPayloadSha256", "must be null for list 1, and the digest of the list before it for any other"));
        }
        Ok(Promotions { registry_id, number, issued_at, catalog_sequence, catalog_payload_sha256, promotions, previous_payload_sha256 })
    }

    /// The list as a JSON value.
    pub fn value(&self) -> Value {
        Value::obj(vec![
            m("schema", Value::int(1)),
            m("kind", Value::str(KIND)),
            m("registryId", Value::str(&self.registry_id)),
            m("number", Value::int(self.number)),
            m("issuedAt", Value::str(format_time(self.issued_at))),
            m("catalogSequence", Value::int(self.catalog_sequence)),
            m("catalogPayloadSha256", Value::str(&self.catalog_payload_sha256)),
            m("promotions", Value::arr(self.promotions.iter().map(Promotion::value).collect())),
            m("previousPayloadSha256", nullable(&self.previous_payload_sha256)),
        ])
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const ENTRY: &str = r#"{"platform":"linux-x86_64","toolchain":"0.2.0","rack":"0.1.0","promotedAt":"2027-01-02T00:00:00Z","takenBack":null}"#;

    fn list(entries: &str) -> Vec<u8> {
        let text = format!(
            r#"{{"schema":1,"kind":"promotions","registryId":"3f1c2a64-7b1e-4c0d-9a55-2f6b8e9d1c42","number":1,"issuedAt":"2027-01-02T00:00:00Z","catalogSequence":34,"catalogPayloadSha256":"{}","promotions":[{entries}],"previousPayloadSha256":null}}"#,
            "a".repeat(64)
        );
        canonical(&parse(text.as_bytes(), Mode::Strict, 1 << 20).unwrap()).unwrap()
    }

    fn changed(from: &str, to: &str) -> Vec<u8> {
        let text = String::from_utf8(list(ENTRY)).unwrap();
        assert_eq!(text.matches(from).count(), 1, "{from} in {text}");
        text.replace(from, to).into_bytes()
    }

    #[test]
    fn a_list_is_written_as_it_was_read() {
        let data = list(ENTRY);
        let l = Promotions::read(&data, &Version::of("0.1.0")).unwrap();
        assert_eq!(canonical(&l.value()).unwrap(), data);
        let made = Promotion::new("linux-x86_64", "0.2.0", "0.1.0", l.issued_at).unwrap();
        assert_eq!(canonical(&made.value()).unwrap(), canonical(&l.promotions[0].value()).unwrap());
        let back = made.take_back("it loses proofs").unwrap();
        assert_eq!(back.taken_back.as_deref(), Some("it loses proofs"));
        let again = Promotions::read(&list(&String::from_utf8(canonical(&back.value()).unwrap()).unwrap()), &Version::of("0.1.0")).unwrap();
        assert_eq!(again.promotions[0].taken_back, back.taken_back);
        assert!(made.take_back("").is_err());
    }

    // An entry that needs a later rack may have any field besides the four that every rack reads, and the same one is refused by the rack that it
    // names, which has to know its form.
    #[test]
    fn an_entry_that_needs_a_later_rack_may_say_what_this_one_does_not_know() {
        let data = list(r#"{"platform":"linux-x86_64","toolchain":"0.3.0","rack":"2.0.0","takenBack":null,"promotedAt":[7],"wings":{"many":true}}"#);
        let l = Promotions::read(&data, &Version::of("1.9.9")).unwrap();
        assert_eq!((l.promotions[0].toolchain.as_str(), l.promotions[0].rack.as_str()), ("0.3.0", "2.0.0"));
        assert_eq!(canonical(&l.value()).unwrap(), data, "what it does not know is kept");
        for own in ["2.0.0", "2.0.1"] {
            assert!(Promotions::read(&data, &Version::of(own)).is_err(), "rack {own}");
        }
        for field in ["platform", "toolchain", "rack", "takenBack"] {
            let text = String::from_utf8(data.clone()).unwrap().replace(&format!("\"{field}\":"), &format!("\"{field}s\":"));
            let data = canonical(&parse(text.as_bytes(), Mode::Strict, 1 << 20).unwrap()).unwrap();
            let e = Promotions::read(&data, &Version::of("1.9.9")).unwrap_err().to_string();
            assert!(e.contains(&format!("promotions[0].{field}: is required")), "{field}: {e}");
        }
    }

    #[test]
    fn a_list_of_another_form_is_refused_by_the_field() {
        for (from, to, why) in [
            (r#""kind":"promotions""#, r#""kind":"platforms""#, "kind"),
            (r#""number":1"#, r#""number":0"#, "number"),
            (r#""number":1"#, r#""number":2"#, "previousPayloadSha256: must be null for list 1"),
            (r#""schema":1"#, r#""schema":1,"wings":1"#, "wings: is not a known field"),
            (r#""platform":"linux-x86_64""#, r#""platform":"Linux""#, "promotions[0].platform"),
            (r#""toolchain":"0.2.0""#, r#""toolchain":"0.2""#, "promotions[0].toolchain"),
            (r#""takenBack":null"#, r#""takenBack":"""#, "promotions[0].takenBack"),
            (r#""toolchain":"0.2.0""#, r#""toolchain":"0.2.0","wings":1"#, "promotions[0].wings: is not a known field"),
        ] {
            let e = Promotions::read(&changed(from, to), &Version::of("0.1.0")).unwrap_err().to_string();
            assert!(e.contains(why), "{to}: {e}");
        }
        let e = Promotions::read(&changed(r#""schema":1"#, r#""schema": 1"#), &Version::of("0.1.0")).unwrap_err().to_string();
        assert!(e.contains("canonical"), "{e}");
    }
}
