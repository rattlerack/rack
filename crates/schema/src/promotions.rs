//! The promotion list of specification section 7.4: a signed document with a number of its own, which says which toolchains were promoted for
//! each platform, one after another. It points to a file of the platform list by toolchain and platform, and repeats nothing of it. It is
//! signed in an [`Envelope`](crate::Envelope), as the catalog is, and may grow by the rules of [`growing`](crate::growing).

use crate::Error;
use crate::documents::MAX_PAYLOAD_BYTES;
use crate::encode::{m, nullable, strings};
use crate::fields::*;
use crate::growing::{UNDERSTANDS, check_platform_name, heading, open, parse_growing};
use crate::json::{MAX_SAFE_INTEGER, Member, Value};
use crate::time::{Time, format_time};

/// What the document says it is, so that it is never taken for another that the same key signs.
const KIND: &str = "promotions";

/// The most entries of a list: 1,024 toolchains for 8 platforms.
const MAX_PROMOTIONS: usize = 1024 * 8;
/// The longest reason for which a toolchain is taken back, in characters.
const MAX_REASON: usize = 512;

/// That a toolchain was promoted for a platform.
#[derive(Debug, Clone, PartialEq)]
pub struct Promotion {
    /// Any platform: one that this rack does not know is another computer's.
    pub platform: String,
    pub toolchain: String,
    /// The oldest rack that can use it.
    pub rack: String,
    pub promoted_at: Time,
    /// What a rack has to understand to use it, by name.
    pub needs: Vec<String>,
    /// Why it was taken back, if it was.
    pub taken_back: Option<String>,
    /// The fields that this rack does not know.
    pub others: Vec<Member>,
}

impl Promotion {
    /// A promotion that needs nothing beyond the first form.
    pub fn new(platform: &str, toolchain: &str, rack: &str, promoted_at: Time) -> Result<Promotion, Error> {
        let made = Promotion { platform: platform.into(), toolchain: toolchain.into(), rack: rack.into(), promoted_at, needs: vec![], taken_back: None, others: vec![] };
        Promotion::read(&made.value(), "")
    }

    fn read(v: &Value, path: &str) -> Result<Promotion, Error> {
        let mut o = as_object(v, path)?;
        Ok(Promotion {
            platform: o.string("platform", &check_platform_name)?,
            toolchain: o.string("toolchain", &check_version)?,
            rack: o.string("rack", &check_version)?,
            promoted_at: o.time("promotedAt")?,
            needs: o.needs()?,
            taken_back: o.nullable_string("takenBack", &bounded_text(1, MAX_REASON))?,
            others: o.others(),
        })
    }

    /// The entry, taken back for a reason.
    pub fn take_back(&self, reason: &str) -> Result<Promotion, Error> {
        bounded_text(1, MAX_REASON)(reason, "takenBack")?;
        Ok(Promotion { taken_back: Some(reason.into()), ..self.clone() })
    }

    /// The entry as a JSON value.
    pub fn value(&self) -> Value {
        let known = vec![
            m("platform", Value::str(&self.platform)),
            m("toolchain", Value::str(&self.toolchain)),
            m("rack", Value::str(&self.rack)),
            m("promotedAt", Value::str(format_time(self.promoted_at))),
            m("needs", strings(&self.needs)),
            m("takenBack", nullable(&self.taken_back)),
        ];
        Value::obj(known.into_iter().chain(self.others.iter().cloned()).collect())
    }
}

/// A promotion list, the bytes an envelope signs.
#[derive(Debug, Clone, PartialEq)]
pub struct Promotions {
    /// What a rack has to understand to take the list, by name.
    pub needs: Vec<String>,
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
    /// The fields that this rack does not know.
    pub others: Vec<Member>,
}

impl Promotions {
    /// Reads a list as this rack does.
    pub fn parse(data: &[u8]) -> Result<Promotions, Error> {
        Promotions::read(data, UNDERSTANDS)
    }

    /// Whether the document says that it is a promotion list, of whatever form.
    pub fn is(data: &[u8]) -> bool {
        let Ok(Value::Object(members)) = parse_growing(data, MAX_PAYLOAD_BYTES) else { return false };
        members.iter().any(|m| m.name == "kind" && matches!(&m.value, Value::String(kind) if kind == KIND))
    }

    /// Reads a list as a rack does that understands these names.
    pub fn read(data: &[u8], understands: &[&str]) -> Result<Promotions, Error> {
        let v = parse_growing(data, MAX_PAYLOAD_BYTES)?;
        let (mut o, needs) = open(&v, KIND, understands)?;
        let registry_id = o.string("registryId", &check_uuid)?;
        let number = o.integer("number", 1, MAX_SAFE_INTEGER)?;
        let issued_at = o.time("issuedAt")?;
        let catalog_sequence = o.integer("catalogSequence", 1, MAX_SAFE_INTEGER)?;
        let catalog_payload_sha256 = o.string("catalogPayloadSha256", &check_digest)?;
        let (values, path) = o.array("promotions", MAX_PROMOTIONS)?;
        let promotions = values.iter().enumerate().map(|(i, v)| Promotion::read(v, &index(&path, i))).collect::<Result<_, _>>()?;
        let previous_payload_sha256 = o.nullable_string("previousPayloadSha256", &check_digest)?;
        if (number == 1) != previous_payload_sha256.is_none() {
            return Err(field_error("previousPayloadSha256", "must be null for list 1, and the digest of the list before it for any other"));
        }
        Ok(Promotions { needs, registry_id, number, issued_at, catalog_sequence, catalog_payload_sha256, promotions, previous_payload_sha256, others: o.others() })
    }

    /// The list as a JSON value.
    pub fn value(&self) -> Value {
        let mut members = heading(KIND, &self.needs);
        members.extend([
            m("registryId", Value::str(&self.registry_id)),
            m("number", Value::int(self.number)),
            m("issuedAt", Value::str(format_time(self.issued_at))),
            m("catalogSequence", Value::int(self.catalog_sequence)),
            m("catalogPayloadSha256", Value::str(&self.catalog_payload_sha256)),
            m("promotions", Value::arr(self.promotions.iter().map(Promotion::value).collect())),
            m("previousPayloadSha256", nullable(&self.previous_payload_sha256)),
        ]);
        members.extend(self.others.iter().cloned());
        Value::obj(members)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::canonical::canonical;

    const ENTRY: &str = r#"{"platform":"linux-x86_64","toolchain":"0.2.0","rack":"0.1.0","promotedAt":"2027-01-02T00:00:00Z","needs":[],"takenBack":null}"#;

    fn list(entries: &str) -> String {
        format!(
            r#"{{"schema":1,"kind":"promotions","needs":[],"registryId":"3f1c2a64-7b1e-4c0d-9a55-2f6b8e9d1c42","number":1,"issuedAt":"2027-01-02T00:00:00Z","catalogSequence":34,"catalogPayloadSha256":"{}","promotions":[{entries}],"previousPayloadSha256":null}}"#,
            "a".repeat(64)
        )
    }

    fn read(text: &str) -> Result<Promotions, Error> {
        Promotions::read(text.as_bytes(), &[])
    }

    #[test]
    fn a_list_is_written_as_it_was_read() {
        let l = read(&list(ENTRY)).unwrap();
        let written = canonical(&l.value()).unwrap();
        assert_eq!(Promotions::read(&written, &[]).unwrap(), l);
        assert_eq!(Promotion::new("linux-x86_64", "0.2.0", "0.1.0", l.issued_at).unwrap(), l.promotions[0]);
        assert!(Promotion::new("Linux", "0.2.0", "0.1.0", l.issued_at).is_err());
        assert!(l.promotions[0].take_back("").is_err());
        assert_eq!(l.promotions[0].take_back("it loses proofs").unwrap().taken_back.as_deref(), Some("it loses proofs"));
    }

    // Whoever adds a field to a list that says more than this rack knows loses none of that, also where an entry is taken back.
    #[test]
    fn what_is_not_known_of_a_list_is_read_over_and_kept() {
        let more = list(&ENTRY.replace(r#""needs":[]"#, r#""wings":{"many":true},"needs":["feathers"]"#)).replace(r#""number":1"#, r#""number":1,"tail":[7]"#);
        let l = read(&more).unwrap();
        assert_eq!((l.promotions[0].needs.as_slice(), l.others[0].name.as_str()), (["feathers".to_string()].as_slice(), "tail"));
        let mut back = l.clone();
        back.promotions[0] = l.promotions[0].take_back("it loses proofs").unwrap();
        let again = Promotions::read(&canonical(&back.value()).unwrap(), &[]).unwrap();
        assert_eq!(again, back);
        assert_eq!((again.others, again.promotions[0].others.clone()), (l.others, l.promotions[0].others.clone()));
        // A platform that no rack has heard of is a name like any other.
        for name in ["plan9-riscv64", "linux-x86_64-musl", "android", "windows-x86_64-v3.1"] {
            assert_eq!(read(&list(&ENTRY.replace("linux-x86_64", name))).unwrap().promotions[0].platform, name);
        }
    }

    #[test]
    fn a_list_without_a_field_or_with_another_value_is_refused_by_the_field() {
        let whole = list(ENTRY);
        for field in ["registryId", "number", "issuedAt", "catalogSequence", "catalogPayloadSha256", "promotions", "previousPayloadSha256"] {
            let e = read(&whole.replace(&format!("\"{field}\":"), &format!("\"{field}s\":"))).unwrap_err().to_string();
            assert!(e.contains(&format!("{field}: is required")), "{field}: {e}");
        }
        for field in ["platform", "toolchain", "rack", "promotedAt", "needs", "takenBack"] {
            let e = read(&list(&ENTRY.replace(&format!("\"{field}\":"), &format!("\"{field}s\":")))).unwrap_err().to_string();
            assert!(e.contains(&format!("promotions[0].{field}: is required")), "{field}: {e}");
        }
        for (from, to, why) in [
            (r#""number":1"#, r#""number":0"#, "number: must be from 1"),
            (r#""number":1"#, r#""number":2"#, "previousPayloadSha256: must be null for list 1"),
            (r#""platform":"linux-x86_64""#, r#""platform":"Linux x86""#, "promotions[0].platform: \"Linux x86\" is not a platform's name"),
            (r#""toolchain":"0.2.0""#, r#""toolchain":"0.2""#, "promotions[0].toolchain"),
            (r#""rack":"0.1.0""#, r#""rack":null"#, "promotions[0].rack: must be a string, not null"),
            (r#""takenBack":null"#, r#""takenBack":"""#, "promotions[0].takenBack"),
        ] {
            assert_eq!(whole.matches(from).count(), 1, "{from}");
            let e = read(&whole.replace(from, to)).unwrap_err().to_string();
            assert!(e.contains(why), "{to}: {e}");
        }
    }
}
