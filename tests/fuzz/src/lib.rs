//! What each fuzz target holds of every input, and the inputs it starts from.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::LazyLock;

use rack_registrytest::{Catalog, Entry, REGISTRY_ID, SyntheticToolchain, digest, linux_file, pack, record, root, sign};
use rack_schema::{Envelope, MACOS_ARM64, Manifest, Mode, PlatformFile, PlatformProof, Platforms, Status, Time, canonical, canonical_bytes, parse, parse_https_url, parse_release_url};
use rack_transport::{Limits, extract};
use rack_trust::Store;

/// When the envelope target's catalog was issued, and the time it is accepted at.
const ISSUED: Time = Time::from_unix(1_797_811_200);
const NOW: Time = ISSUED.add(60);

/// A target: its name, its property, and its seeds.
pub type Target = (&'static str, fn(&[u8]), Vec<Vec<u8>>);

/// Every target.
pub fn targets() -> Vec<Target> {
    vec![("json", json, json_seeds()), ("tar", tar, tar_seeds()), ("envelope", envelope, envelope_seeds()), ("platforms", platforms, platforms_seeds()), ("uri", uri, uri_seeds()), ("manifest", manifest, manifest_seeds())]
}

/// Any input either fails to parse or has a canonical form that parses back to itself.
pub fn json(data: &[u8]) {
    for mode in [Mode::Strict, Mode::IJson] {
        let Ok(v) = parse(data, mode, 1 << 20) else { continue };
        let once = canonical(&v).expect("a parsed value has a canonical form");
        let twice = canonical_bytes(&once, mode, 0).expect("a canonical form parses");
        assert!(once == twice, "the canonical form is not stable: {:?} then {:?}", String::from_utf8_lossy(&once), String::from_utf8_lossy(&twice));
    }
}

fn json_seeds() -> Vec<Vec<u8>> {
    let seeds: [&[u8]; 7] = [
        br#"{"b":[1,-2,9007199254740991],"a":{"z":null,"y":"x\u00e9\ud83d\ude00"}}"#,
        br#"{"a":1,"a":2}"#,
        br#""\ud800""#,
        b"1.5",
        b"[[[[]]]]",
        b"\"\xff\"",
        br#"{"\u0000":"\b\f\n\r\t"}"#,
    ];
    seeds.map(<[u8]>::to_vec).to_vec()
}

/// A folder of one input's, removed when dropped.
struct Scratch(PathBuf);

impl Scratch {
    fn new() -> Scratch {
        use std::sync::atomic::{AtomicU64, Ordering};
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let dir = std::env::temp_dir().join(format!("rack-fuzz-{}-{}", std::process::id(), NEXT.fetch_add(1, Ordering::Relaxed)));
        std::fs::create_dir(&dir).unwrap_or_else(|e| panic!("{}: {e}", dir.display()));
        Scratch(dir)
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        std::fs::remove_dir_all(&self.0).unwrap_or_else(|e| panic!("{}: {e}", self.0.display()));
    }
}

/// Whatever the archive, extraction either fails leaving nothing, or writes only regular files and
/// folders inside its destination.
pub fn tar(data: &[u8]) {
    let scratch = Scratch::new();
    let dest = scratch.0.join("out");
    match extract(data, &dest, Limits { files: 64, bytes: 1 << 20, file_bytes: 1 << 19 }, "") {
        Err(_) => {
            let left: Vec<_> = std::fs::read_dir(&scratch.0).unwrap().map(|e| e.unwrap().path()).collect();
            assert!(left.is_empty(), "a failed extraction left {left:?}");
        }
        Ok(_) => {
            let beside: Vec<_> = std::fs::read_dir(&scratch.0).unwrap().map(|e| e.unwrap().path()).collect();
            assert!(beside == [dest.clone()], "an extraction wrote outside its destination: {beside:?}");
            only_files_and_folders(&dest);
        }
    }
}

fn only_files_and_folders(dir: &Path) {
    for entry in std::fs::read_dir(dir).unwrap() {
        let entry = entry.unwrap();
        let kind = entry.file_type().unwrap();
        assert!(kind.is_file() || kind.is_dir(), "wrote {}, which is {kind:?}", entry.path().display());
        if kind.is_dir() {
            only_files_and_folders(&entry.path());
        }
    }
}

fn tar_seeds() -> Vec<Vec<u8>> {
    let archive = |name: &str, entry: Entry| pack("top", &BTreeMap::from([(name.to_string(), entry)]));
    let (one, other) = (archive("a", Entry::exe("x")), archive("b", Entry::file("y")));
    let two_streams = [one.clone(), other].concat();
    vec![one, archive("../../evil", Entry::file("x")), archive("l", Entry { body: b"/".to_vec(), executable: false, link: true }), b"not an archive".to_vec(), two_streams]
}

/// No envelope is accepted unless its payload carries a valid signature by the trusted key, and a
/// refusal never writes trust state.
pub fn envelope(data: &[u8]) {
    let scratch = Scratch::new();
    let store = Store { root: root(), dir: scratch.0.join("rattlerack"), lock_wait: rack_trust::DEFAULT_LOCK_WAIT };
    match store.accept(data, Some(beside(data).lists()), NOW) {
        Err(_) => assert!(store.current().is_err(), "a refused envelope left a trusted catalog"),
        Ok(catalog) => {
            let e = Envelope::parse(data).expect("an accepted envelope parses");
            assert!(
                rack_trust::verify_signature(&root().public_key, &e.payload, &e.signature) && e.key_id == root().key_id(),
                "accepted an envelope without a valid signature by the trusted key"
            );
            assert_eq!(catalog.parsed.registry_id, REGISTRY_ID, "accepted a catalog of another registry");
        }
    }
}

/// The lists that are served beside a catalog.
struct Served {
    platforms: Vec<u8>,
    cans: Vec<u8>,
}

impl Served {
    fn lists(&self) -> rack_trust::Lists<'_> {
        rack_trust::Lists { platforms: &self.platforms, cans: &self.cans }
    }
}

/// Those that stand beside the seeds' catalog, or none beside another.
fn beside(data: &[u8]) -> Served {
    let valid = valid_catalog();
    if data == valid.envelope() { Served { platforms: valid.platforms_envelope(), cans: valid.cans_envelope() } } else { Served { platforms: vec![], cans: vec![] } }
}

fn valid_catalog() -> Catalog {
    let toolchain = SyntheticToolchain::new("0.1.0");
    let toolchains = vec![record(&toolchain.manifest, &toolchain.archive(), Status::Active, ISSUED)];
    Catalog { sequence: 1, issued: ISSUED, previous: None, toolchains, cans: vec![], files: vec![], before: None, before_cans: None }
}

fn envelope_seeds() -> Vec<Vec<u8>> {
    let valid = valid_catalog().envelope();
    let unsigned = format!(r#"{{"schema":1,"keyId":"{}","payload":"e30=","signature":""}}"#, root().key_id());
    vec![valid, unsigned.into_bytes(), b"{}".to_vec()]
}

/// The catalog that a platform list is taken beside.
static BESIDE: LazyLock<Catalog> = LazyLock::new(valid_catalog);

/// A platform list that parses is the canonical form of what was read. No list is taken with a catalog
/// unless the trusted key signed it and it was made with that catalog, and a refusal of it never
/// writes trust state. The input is tried as the served file, and as a payload that the trusted key
/// signed, whose reading no signature keeps an input from.
pub fn platforms(data: &[u8]) {
    if let Ok(list) = Platforms::parse(data) {
        assert!(canonical(&list.value()).expect("a parsed list encodes") == data, "a platform list's round trip differs");
    }
    for served in [data.to_vec(), sign(data.to_vec())] {
        let scratch = Scratch::new();
        let store = Store { root: root(), dir: scratch.0.join("rattlerack"), lock_wait: rack_trust::DEFAULT_LOCK_WAIT };
        if store.accept(&BESIDE.envelope(), Some(rack_trust::Lists { platforms: &served, cans: &BESIDE.cans_envelope() }), NOW).is_err() {
            assert!(store.current().is_err(), "a catalog whose platform list was refused is trusted");
            continue;
        }
        let e = Envelope::parse(&served).expect("a list that was taken parses");
        assert!(rack_trust::verify_signature(&root().public_key, &e.payload, &e.signature) && e.key_id == root().key_id(), "took a platform list without a valid signature by the trusted key");
        let list = Platforms::parse(&e.payload).expect("a list that was taken parses");
        let beside = (REGISTRY_ID, BESIDE.sequence, digest(&BESIDE.payload()));
        assert!((list.registry_id.as_str(), list.sequence, list.catalog_payload_sha256) == beside, "took a platform list that was not made with its catalog");
    }
}

fn platforms_seeds() -> Vec<Vec<u8>> {
    // The first list that the registry served, of another key: as it was served, and what it signs.
    let served = include_bytes!("../served/platforms-10.json");
    let payload = Envelope::parse(served).expect("the served list parses").payload;
    // One beside the target's catalog, and one with another platform and a proof on it.
    let own = BESIDE.platforms();
    let linux = linux_file(&BESIDE.toolchains[0]);
    let mut more = own.clone();
    more.files.push(PlatformFile { platform: MACOS_ARM64.into(), status: Status::Revoked, ..linux.clone() });
    more.proofs.push(PlatformProof { name: "tincan".into(), version: "1.0.0".into(), toolchain: linux.toolchain, platform: MACOS_ARM64.into(), report_sha256: "0".repeat(64), report_url: "https://registry.rattlerack.test/tincan/proof.json".into() });
    let encoded = [&own, &more].map(|l| canonical(&l.value()).expect("a seed encodes"));
    [vec![served.to_vec(), payload, BESIDE.platforms_envelope()], encoded.to_vec()].concat()
}

/// An accepted URL is https, has a host, and carries no user information or fragment; a release
/// URL also has no port and no query.
pub fn uri(data: &[u8]) {
    let Ok(s) = std::str::from_utf8(data) else { return };
    if let Ok(u) = parse_https_url(s) {
        assert!(u.scheme == "https" && !u.hostname().is_empty() && !u.has_user && u.fragment.is_empty(), "accepted {s:?} as {u:?}");
    }
    if let Ok(u) = parse_release_url(s) {
        assert!(u.host == u.hostname() && u.raw_query.is_empty(), "accepted the release URL {s:?}");
    }
}

fn uri_seeds() -> Vec<Vec<u8>> {
    [
        "https://releases.example.org/p/release/1.0.0/f.tar.gz",
        "https://example.org/x?y=1",
        "http://example.org",
        "https://user@host/",
        "https://h/#f",
        "https:///x",
        "https://h:8443/x",
        "javascript:alert(1)",
    ]
    .map(|s| s.as_bytes().to_vec())
    .to_vec()
}

/// A manifest either fails or, written anew, reads back as the same one; and an edit of its own text
/// that adds a dependency and takes it away reads back so too.
pub fn manifest(data: &[u8]) {
    let Ok(m) = Manifest::parse(data) else { return };
    assert!(Manifest::parse(m.text().as_bytes()).as_ref() == Ok(&m), "a manifest's round trip differs");
    let mut more = m.clone();
    more.dependencies.insert("fuzz".into(), "9.9.9".into());
    // A manifest named fuzz cannot depend on itself, and one at the size limit cannot grow.
    if more.check().is_err() || data.len() + 256 > rack_schema::MAX_MANIFEST_BYTES {
        return;
    }
    let edited = more.edit(data).expect("a dependency can be added");
    m.edit(&edited).expect("a dependency can be removed or set back");
}

fn manifest_seeds() -> Vec<Vec<u8>> {
    let head = "schema = 1\nname = \"demo\"\nkind = \"bin\"\nversion = \"0.1.0\"\ntoolchain = \"0.1.0\"\n";
    [
        format!("{head}\n[dependencies]\ntincan = \"1.0.0\"\n"),
        format!("{head}description = 'Hex' # mine\nhomepage = \"https://example.test/x\"\nlicense = \"MIT\"\nconst-eval = true\n"),
        format!("{head}dependencies = {{ hexbite = \"1.0.0\", tincan = \"1.0.0\" }}\n"),
        format!("{head}dependencies.hexbite = \"1.0.0\"\n"),
        head.replace("demo", "rattle"),
    ]
    .map(String::into_bytes)
    .to_vec()
}

#[cfg(test)]
mod tests {
    // The platform lists' target starts from one that is taken, so its inputs reach every decision on a list.
    #[test]
    fn a_seed_of_the_platform_lists_is_taken() {
        let scratch = super::Scratch::new();
        let store = super::Store { root: super::root(), dir: scratch.0.join("rattlerack"), lock_wait: rack_trust::DEFAULT_LOCK_WAIT };
        let list = super::BESIDE.platforms_envelope();
        assert!(super::platforms_seeds().contains(&list));
        store.accept(&super::BESIDE.envelope(), Some(rack_trust::Lists { platforms: &list, cans: &super::BESIDE.cans_envelope() }), super::NOW).unwrap();
    }

    // Each target holds of its seeds and of every input a past run failed on (regressions/TARGET/).
    #[test]
    fn targets_hold_of_seeds_and_regressions() {
        let regressions = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("regressions");
        for (name, property, seeds) in super::targets() {
            assert!(!seeds.is_empty(), "{name} has no seeds");
            seeds.iter().for_each(|s| property(s));
            let Ok(kept) = std::fs::read_dir(regressions.join(name)) else { continue };
            for file in kept {
                property(&std::fs::read(file.unwrap().path()).unwrap());
            }
        }
    }
}
