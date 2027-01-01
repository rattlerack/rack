//! The list of cans of specification section 7.4: the third signed document beside the catalog. It has the releases
//! that a rack from before it could not take, which the catalog therefore does not list, and their proofs on the
//! platforms that the catalog does not speak of. It is signed in an [`Envelope`](crate::Envelope), as the catalog is.
//!
//! Each record says which rack is the oldest that can use the release. A rack that is older reads that, the name and the
//! version, and nothing more of the record or of its proofs, so a later kind of can needs no other list. It follows
//! `formal/RackFormal/Cans.lean`: [`Cans::read`] is its `read`; a defect is fixed there first.

use std::collections::{BTreeMap, BTreeSet};

use crate::Error;
use crate::canonical::canonical;
use crate::documents::{CanKind, CanRecord, MAX_CAN_RELEASES, MAX_PAYLOAD_BYTES, Payload, check_owners};
use crate::encode::{m, nullable, string_map};
use crate::fields::*;
use crate::json::{MAX_SAFE_INTEGER, Mode, Value, parse};
use crate::licence::check_licence;
use crate::platforms::{MAX_PROOFS, PlatformProof, read_proofs};
use crate::version::{Version, slot};

/// What the document says it is, so that it is never taken for a catalog or a platform list: one key signs all three.
const KIND: &str = "cans";

/// The version of this rack, which every crate of it has.
pub const THIS_RACK: &str = env!("CARGO_PKG_VERSION");

/// The first rack that reads the list, and with it cans under other licences than the first and in versions of more than three
/// numbers. A later kind of can has a version of its own, such as [`KINDS_RACK`].
pub const FIRST_RACK: &str = "0.419.0";

/// The first rack that takes a can of several programs or with files that are installed.
pub const KINDS_RACK: &str = "0.429.0";

/// The first rack that takes from a can's BUILD.bazel which libraries of the toolchain it is given ([`CanKind::Libraries`]).
pub const LIBRARIES_RACK: &str = "0.433.0";

/// The first rack that takes files of terms by the names that people give them ([`CanKind::Terms`]).
pub const TERMS_RACK: &str = "0.492.0";

/// The first rack that takes from a can's rack.toml with which features, edition and variables it is compiled, and which licence files it has from elsewhere ([`CanKind::Settings`]).
pub const SETTINGS_RACK: &str = "0.500.0";

/// The field of a record that says which rack it needs.
const RACK: &str = "rack";

/// The oldest rack that can use what a release itself has. It never changes for a release that is published.
pub fn rack_for(r: &CanRecord) -> &'static str {
    if r.kinds.contains(&CanKind::Settings) {
        SETTINGS_RACK
    } else if r.kinds.contains(&CanKind::Terms) {
        TERMS_RACK
    } else if r.kinds.contains(&CanKind::Libraries) {
        LIBRARIES_RACK
    } else if r.kinds.is_empty() {
        FIRST_RACK
    } else {
        KINDS_RACK
    }
}

/// What a record says before all else: which release it is, and the oldest rack that can use it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Need {
    pub name: String,
    pub version: String,
    pub rack: String,
}

impl Need {
    /// What is said of a release that this rack is too old for.
    pub fn told(&self) -> String {
        format!("{} {} needs rack {} or newer: update rack", self.name, self.version, self.rack)
    }

    /// The model's later: whether the rack `own` is too old for the release.
    fn later(&self, own: &Version) -> bool {
        Version::of(&self.rack) > *own
    }
}

/// A list of cans, the bytes an envelope signs. It has the number of the catalog it stands beside.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Cans {
    pub registry_id: String,
    pub sequence: i64,
    pub catalog_payload_sha256: String,
    /// The releases that this rack can use, whose licences are held to the form of an expression alone: a newer registry may
    /// take one that this rack does not know.
    pub cans: Vec<CanRecord>,
    /// What each record says first, in the order of the list, those that need a later rack too.
    pub needs: Vec<Need>,
    pub owners: BTreeMap<String, String>,
    pub proofs: Vec<PlatformProof>,
    /// The digest of the list before it; none for the first, which may stand beside any catalog.
    pub previous_payload_sha256: Option<String>,
}

impl Cans {
    /// Reads a list, which must be in RFC 8785 canonical form, as this rack does.
    pub fn parse(data: &[u8]) -> Result<Cans, Error> {
        Cans::read(data, &Version::of(THIS_RACK))
    }

    /// Reads a list as the rack of version `own` does.
    pub fn read(data: &[u8], own: &Version) -> Result<Cans, Error> {
        let v = parse(data, Mode::Strict, MAX_PAYLOAD_BYTES)?;
        if canonical(&v)? != data {
            return Err(field_error("", "the list of cans is not in RFC 8785 canonical form"));
        }
        let mut o = as_object(&v, "")?;
        o.schema_version()?;
        o.string("kind", &one_of(&[KIND]))?;
        let registry_id = o.string("registryId", &check_uuid)?;
        let sequence = o.integer("sequence", 1, MAX_SAFE_INTEGER)?;
        let catalog_payload_sha256 = o.string("catalogPayloadSha256", &check_digest)?;
        let (values, path) = o.array("cans", MAX_CAN_RELEASES)?;
        let (mut cans, mut needs, mut seen) = (Vec::new(), Vec::new(), BTreeSet::new());
        // A name, a version or an owner of a form that this rack does not know is no more than a text to it.
        let text = bounded_text(1, 256);
        for (i, v) in values.iter().enumerate() {
            let at = index(&path, i);
            let mut r = as_object(v, &at)?;
            let need = Need { name: r.string("name", &text)?, version: r.string("version", &text)?, rack: r.string(RACK, &check_version)? };
            if !seen.insert((need.name.clone(), slot(&need.version))) {
                return Err(field_error(&at, format!("repeats release {}@{}, or one that differs from it only after a + or in the case of letters", need.name, need.version)));
            }
            if !need.later(own) {
                cans.push(CanRecord::read_with(v, &at, &check_licence, &[RACK])?);
            }
            needs.push(need);
        }
        let later: Vec<&Need> = needs.iter().filter(|n| n.later(own)).collect();
        let owners = o.string_map("owners", Some(MAX_CAN_RELEASES), &text, &text)?;
        for r in &cans {
            check_login(owners.get(&r.name).map_or("", String::as_str), &join("owners", &r.name))?;
        }
        check_owners(needs.iter().map(|n| &n.name), &owners)?;
        let (values, path) = o.array("proofs", MAX_PROOFS)?;
        let proofs = read_proofs(values, &path, &|name, version| later.iter().any(|n| n.name == name && n.version == version))?;
        let previous_payload_sha256 = o.nullable_string("previousPayloadSha256", &check_digest)?;
        o.done()?;
        Ok(Cans { registry_id, sequence, catalog_payload_sha256, cans, needs, owners, proofs, previous_payload_sha256 })
    }

    /// The releases that need a later rack than this one.
    pub fn later(&self) -> impl Iterator<Item = &Need> {
        self.needs.iter().filter(|n| !self.cans.iter().any(|r| r.name == n.name && r.version == n.version))
    }

    /// The list, for whoever signs or shows all of it: refused where a release in it needs a later rack than this one.
    pub fn whole(self) -> Result<Cans, Error> {
        let later = self.later().next().map(Need::told);
        later.map_or(Ok(self), |told| Err(field_error("cans", told)))
    }

    /// The list as a JSON value, of which this rack knows every release.
    pub fn value(&self) -> Value {
        let record = |n: &Need| {
            let r = self.cans.iter().find(|r| r.name == n.name && r.version == n.version).expect("a list that is written has the record of each release");
            r.value_with(vec![m(RACK, Value::str(&n.rack))])
        };
        Value::obj(vec![
            m("schema", Value::int(1)),
            m("kind", Value::str(KIND)),
            m("registryId", Value::str(&self.registry_id)),
            m("sequence", Value::int(self.sequence)),
            m("catalogPayloadSha256", Value::str(&self.catalog_payload_sha256)),
            m("cans", Value::arr(self.needs.iter().map(record).collect())),
            m("owners", string_map(&self.owners)),
            m("proofs", Value::arr(self.proofs.iter().map(PlatformProof::value).collect())),
            m("previousPayloadSha256", nullable(&self.previous_payload_sha256)),
        ])
    }
}

impl Payload {
    /// Adds the releases of the list beside this catalog, and their owners: what a client reads as one.
    pub fn join(&mut self, l: &Cans) {
        self.cans.extend(l.cans.iter().cloned());
        self.owners.extend(l.owners.iter().filter(|(name, _)| l.cans.iter().any(|r| r.name == **name)).map(|(n, o)| (n.clone(), o.clone())));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::CanKind;

    fn list(records: &str, owners: &str, proofs: &str) -> Vec<u8> {
        let text = format!(r#"{{"schema":1,"kind":"cans","registryId":"3f1c2a64-7b1e-4c0d-9a55-2f6b8e9d1c42","sequence":1,"catalogPayloadSha256":"{}","cans":[{records}],"owners":{{{owners}}},"proofs":[{proofs}],"previousPayloadSha256":null}}"#, "a".repeat(64));
        canonical(&parse(text.as_bytes(), Mode::Strict, 1 << 20).unwrap()).unwrap()
    }

    // What a rack does not know of a record that needs a later one stops nothing. The same record is refused by the rack that it names, which
    // has to know its form.
    #[test]
    fn a_record_that_needs_a_later_rack_is_passed_over() {
        let record = r#"{"name":"Tools 2","version":"3rd","rack":"2.0.0","programs":["saw"],"owner":7}"#;
        let data = list(record, r#""Tools 2":"an owner of another kind""#, r#"{"name":"Tools 2","version":"3rd","platform":"moon","seal":[1]}"#);
        let l = Cans::read(&data, &Version::of("1.9.9")).unwrap();
        assert_eq!((l.cans.len(), l.proofs.len(), l.later().map(Need::told).collect::<Vec<_>>()), (0, 0, vec!["Tools 2 3rd needs rack 2.0.0 or newer: update rack".to_string()]));
        assert!(l.whole().unwrap_err().to_string().contains("Tools 2 3rd needs rack 2.0.0 or newer"));
        for own in ["2.0.0", "2.0.1"] {
            assert!(Cans::read(&data, &Version::of(own)).is_err(), "rack {own}");
        }
        // What every rack reads first is there and of its form, and a release is listed once.
        for (records, why) in [
            (r#"{"name":"a","version":"1.0.0"}"#.to_string(), "cans[0].rack: is required"),
            (r#"{"name":"a","version":"1.0.0","rack":"2"}"#.into(), "cans[0].rack: \"2\" is not"),
            (r#"{"name":"a","version":"1.0.0-RC","rack":"2.0.0"},{"name":"a","version":"1.0.0-rc+b","rack":"2.0.0"}"#.into(), "cans[1]: repeats release a@1.0.0-rc+b"),
        ] {
            let e = Cans::read(&list(&records, r#""a":"b""#, ""), &Version::of("1.0.0")).unwrap_err();
            assert!(e.to_string().contains(why), "{records}: {e}");
        }
    }

    // A record names the kinds of its can. A rack from before the kind passes the release over by the rack that it needs, whatever the word, and uses
    // the rest; the first that knows the kind reads it, and refuses a word that it does not know.
    #[test]
    fn a_record_that_names_kinds_is_read_by_the_racks_that_know_them() {
        let digest = "b".repeat(64);
        let record = |name: &str, rack: &str, kinds: &str| {
            format!(
                r#"{{"name":"{name}","version":"1.0.0","rack":"{rack}",{kinds}"owner":"alice","description":"d","homepage":"https://example.test/x","license":"MIT","dependencies":{{}},"archive":{{"url":"https://cans.test/{name}/release/1.0.0/{name}.tar.gz","sha256":"{digest}","sizeBytes":1}},"sourceRepo":"https://github.com/alice/x","sourceCommit":"{}","sourcePath":".","supportedToolchains":["0.1.0"],"proofReportSha256ByToolchain":{{"0.1.0":"{digest}"}},"proofReportUrlByToolchain":{{"0.1.0":"https://cans.test/{name}/release/1.0.0/r.json"}},"state":"active","reason":null,"publishedAt":"2026-12-31T00:00:00Z"}}"#,
                "c".repeat(40)
            )
        };
        let read = |kinds: &str, own: &str| Cans::read(&list(&[record("gnu", FIRST_RACK, ""), record("several", KINDS_RACK, kinds)].join(","), r#""gnu":"alice","several":"alice""#, ""), &Version::of(own));
        let both = r#""kinds":["installed-files","programs"],"#;
        let libraries = read(r#""kinds":["libraries"],"#, KINDS_RACK).unwrap();
        assert_eq!(rack_for(&libraries.cans[1]), LIBRARIES_RACK, "it is listed as one that needs this rack");
        for kinds in [both, r#""kinds":["wings"],"#] {
            let older = read(kinds, "0.419.12296").unwrap();
            assert_eq!((older.cans.iter().map(|r| r.name.as_str()).collect::<Vec<_>>(), older.later().map(Need::told).collect::<Vec<_>>()), (vec!["gnu"], vec![format!("several 1.0.0 needs rack {KINDS_RACK} or newer: update rack")]));
        }
        let l = read(both, KINDS_RACK).unwrap();
        assert_eq!(l.cans[1].kinds.iter().copied().collect::<Vec<_>>(), [CanKind::InstalledFiles, CanKind::Programs]);
        assert_eq!((rack_for(&l.cans[0]), rack_for(&l.cans[1])), (FIRST_RACK, KINDS_RACK));
        // A can with such a line needs the rack that knows it, whatever else it has, and the rack before that one says so.
        let settings = r#""kinds":["settings","terms"],"#;
        let before = Cans::read(&list(&record("several", SETTINGS_RACK, settings), r#""several":"alice""#, ""), &Version::of(TERMS_RACK)).unwrap();
        assert_eq!(before.later().map(Need::told).collect::<Vec<_>>(), [format!("several 1.0.0 needs rack {SETTINGS_RACK} or newer: update rack")]);
        assert_eq!(rack_for(&read(settings, SETTINGS_RACK).unwrap().cans[1]), SETTINGS_RACK);
        assert!(!format!("{:?}", l.cans[0].value()).contains("kinds"), "a record of no kind is as it ever was");
        for (kinds, why) in [(r#""kinds":["wings"],"#, "cans[1].kinds[0]"), (r#""kinds":[],"#, "cans[1].kinds: must name each kind once"), (r#""kinds":["programs","programs"],"#, "must name each kind once")] {
            let e = read(kinds, KINDS_RACK).unwrap_err().to_string();
            assert!(e.contains(why), "{kinds}: {e}");
        }
    }

    // The rack that writes a list reads all of it, and no rack from before the list says that it does.
    #[test]
    fn the_first_rack_is_no_later_than_this_one() {
        assert!(Version::of(FIRST_RACK) <= Version::of(THIS_RACK) && Version::of(FIRST_RACK) > Version::of("0.409.11952"));
        assert!(Version::of(KINDS_RACK) > Version::of(FIRST_RACK) && Version::of(LIBRARIES_RACK) > Version::of(KINDS_RACK));
        assert!(Version::of(TERMS_RACK) > Version::of(LIBRARIES_RACK) && Version::of(SETTINGS_RACK) > Version::of(TERMS_RACK));
        assert!(Version::of(SETTINGS_RACK) <= Version::of(THIS_RACK));
    }
}
