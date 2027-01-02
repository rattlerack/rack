//! What each fuzz target holds of every input, and the inputs it starts from.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::LazyLock;

use rack_failure::Code;
use rack_registrytest::{Catalog, Entry, REGISTRY_ID, SyntheticToolchain, digest, linux_file, pack, promotions_after, record, root, sign};
use rack_schema::{
    Envelope, LINUX_X86_64, MACOS_ARM64, Manifest, Mode, PlatformFile, PlatformProof, Platforms, Promotion, Promotions, Status, Time, Value, canonical, canonical_bytes, m, parse, parse_https_url, parse_release_url,
};
use rack_transport::{Limits, extract};
use rack_trust::{Client, Place, Store};

/// When the envelope target's catalog was issued, and the time it is accepted at.
const ISSUED: Time = Time::from_unix(1_797_811_200);
const NOW: Time = ISSUED.add(60);

/// A target: its name, its property, and its seeds.
pub type Target = (&'static str, fn(&[u8]), Vec<Vec<u8>>);

/// Every target.
pub fn targets() -> Vec<Target> {
    vec![("json", json, json_seeds()), ("tar", tar, tar_seeds()), ("envelope", envelope, envelope_seeds()), ("platforms", platforms, platforms_seeds()), ("promotions", promotions, promotions_seeds()), ("uri", uri, uri_seeds()), ("manifest", manifest, manifest_seeds())]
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

/// The catalog that a promotion list is held to, with two toolchains.
static LISTED: LazyLock<Catalog> = LazyLock::new(|| {
    let toolchains = ["0.1.0", "0.2.0"].map(|id| {
        let toolchain = SyntheticToolchain::new(id);
        record(&toolchain.manifest, &toolchain.archive(), Status::Active, ISSUED)
    });
    Catalog { toolchains: toolchains.to_vec(), ..valid_catalog() }
});

/// The list that was taken before: one toolchain for Linux, taken back, and the other.
static TAKEN: LazyLock<Promotions> = LazyLock::new(|| {
    let mut list = LISTED.promotions(&[(LINUX_X86_64, "0.1.0", "0.1.0"), (LINUX_X86_64, "0.2.0", "0.1.0")]);
    list.promotions[0] = list.promotions[0].take_back("it loses proofs").expect("a reason");
    list
});

/// The files of a store that has taken [`LISTED`]: made once, since taking a catalog costs far more than an input's own decisions.
static LISTED_STORE: LazyLock<Vec<(PathBuf, Vec<u8>)>> = LazyLock::new(|| {
    let scratch = Scratch::new();
    let store = Store { root: root(), dir: scratch.0.join("rattlerack"), lock_wait: rack_trust::DEFAULT_LOCK_WAIT };
    store.accept(&LISTED.envelope(), Some(rack_trust::Lists { platforms: &LISTED.platforms_envelope(), cans: &LISTED.cans_envelope() }), NOW).expect("the target's catalog is taken");
    let (mut folders, mut files) = (vec![store.dir], vec![]);
    while let Some(folder) = folders.pop() {
        for entry in std::fs::read_dir(folder).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                folders.push(path);
            } else {
                files.push((path.strip_prefix(&scratch.0).unwrap().to_path_buf(), std::fs::read(&path).unwrap()));
            }
        }
    }
    files
});

/// A store that trusts [`LISTED`], with the list that was taken before, if one was.
fn listed_store(scratch: &Scratch, before: Option<&[u8]>) -> Store {
    let store = Store { root: root(), dir: scratch.0.join("rattlerack"), lock_wait: rack_trust::DEFAULT_LOCK_WAIT };
    for (file, bytes) in LISTED_STORE.iter() {
        write_private(&scratch.0.join(file), bytes);
    }
    if let Some(before) = before {
        write_private(&store.promotions_path(), before);
    }
    store
}

/// A file for its owner alone, in folders that are so too, whatever the umask: rack takes no store that others may write.
fn write_private(file: &Path, bytes: &[u8]) {
    use std::io::Write;
    use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt};
    std::fs::DirBuilder::new().recursive(true).mode(0o700).create(file.parent().unwrap()).unwrap();
    std::fs::OpenOptions::new().write(true).create_new(true).mode(0o600).open(file).unwrap().write_all(bytes).unwrap();
}

/// A promotion list that parses, written anew, reads back as the same one, with what this rack does not know of it. No list is taken
/// unless the trusted key signed it, for this registry, and it keeps what the one before it says; a refusal leaves that one in its place.
/// Whatever is taken, no toolchain is promoted that this rack cannot use, that was taken back, or that has no file for this computer. The
/// input is tried as the served file and as a payload that the trusted key signed, each as the first list and after another.
pub fn promotions(data: &[u8]) {
    if let Ok(list) = Promotions::parse(data) {
        let written = canonical(&list.value()).expect("a parsed list encodes");
        assert!(Promotions::parse(&written).as_ref() == Ok(&list), "a promotion list's round trip differs");
    }
    let (client, taken) = (Client::this(LINUX_X86_64), sign(payload_of(&TAKEN)));
    for served in [data.to_vec(), sign(data.to_vec())] {
        for before in [None, Some(taken.as_slice())] {
            let scratch = Scratch::new();
            let store = listed_store(&scratch, before);
            let kept = || std::fs::read(store.promotions_path()).ok();
            let promoted = match store.accept_promotions(&served, &client) {
                Ok(promoted) => promoted,
                Err(e) => {
                    // A store that rack cannot use refuses every list, and then this would hold of anything.
                    assert!(e.code != Code::Io, "the list was not decided on: {e}");
                    assert!(kept().as_deref() == before, "a refused promotion list changed what is kept");
                    continue;
                }
            };
            let e = Envelope::parse(&served).expect("a list that was taken parses");
            assert!(rack_trust::verify_signature(&root().public_key, &e.payload, &e.signature) && e.key_id == root().key_id(), "took a promotion list without a valid signature by the trusted key");
            let list = Promotions::parse(&e.payload).expect("a list that was taken parses");
            assert!(list.registry_id == REGISTRY_ID && list.catalog_sequence <= LISTED.sequence, "took a promotion list of another registry, or of a later catalog");
            if before.is_some() {
                holds_what_was_taken(&list);
            }
            if let Some(now) = promoted.current() {
                assert!(now.platform == LINUX_X86_64 && now.taken_back.is_none() && client.lacks(now).is_none(), "promotes what this computer cannot use: {now:?}");
                assert!(LISTED.toolchains.iter().any(|t| t.id == now.toolchain), "promotes a toolchain that the catalog does not list: {now:?}");
                assert!(promoted.place(&now.toolchain) == Place::Promoted, "the promoted toolchain is not said to be: {now:?}");
            }
        }
    }
}

/// The list is the one that was taken before, or a later one that has each of its promotions in its place, and restores none.
fn holds_what_was_taken(list: &Promotions) {
    if list.number == TAKEN.number {
        assert!(payload_of(list) == payload_of(&TAKEN), "took another list of the same number");
        return;
    }
    assert!(list.number > TAKEN.number, "took an older promotion list");
    for (i, old) in TAKEN.promotions.iter().enumerate() {
        let new = list.promotions.get(i).expect("a later list has each promotion");
        let same = Promotion { taken_back: old.taken_back.clone(), others: old.others.clone(), ..new.clone() } == *old;
        assert!(same && (old.taken_back.is_none() || new.taken_back == old.taken_back), "took a list that changes a promotion: {new:?}");
    }
}

fn payload_of(list: &Promotions) -> Vec<u8> {
    canonical(&list.value()).expect("a promotion list encodes")
}

/// The lists that the target takes after [`TAKEN`], or without it: what comes next, by what a later list may do.
fn later_lists() -> Vec<Promotions> {
    let next = promotions_after(&TAKEN);
    let of = |platform: &str, toolchain: &str, rack: &str| Promotion::new(platform, toolchain, rack, ISSUED).expect("a seed promotion");
    let (mut back, mut more, mut newer) = (next.clone(), next.clone(), next.clone());
    back.promotions[1] = back.promotions[1].take_back("it is slow").expect("a reason");
    more.promotions.push(of(LINUX_X86_64, "0.1.0", "0.1.0"));
    more.promotions.push(Promotion { others: vec![m("seasons", Value::str("four"))], ..of("moon-riscv64", "9.0.0", "0.1.0") });
    more.others = vec![m("seasons", Value::str("four"))];
    newer.promotions.push(of(LINUX_X86_64, "0.1.0", "999.0.0"));
    newer.promotions.push(Promotion { needs: vec!["feathers".into()], ..of(LINUX_X86_64, "0.2.0", "0.1.0") });
    vec![next, back, more, newer]
}

/// Lists that the target takes in no case after [`TAKEN`]: each breaks one thing that a later list has to keep.
fn refused_lists() -> Vec<Promotions> {
    let next = promotions_after(&TAKEN);
    let (mut restored, mut dropped, mut changed, mut unlisted) = (next.clone(), next.clone(), next.clone(), next.clone());
    restored.promotions[0].taken_back = None;
    dropped.promotions.pop();
    changed.promotions[1].rack = "0.1.1".into();
    unlisted.promotions.push(Promotion::new(LINUX_X86_64, "0.3.0", "0.1.0", ISSUED).expect("a seed promotion"));
    let needs = Promotions { needs: vec!["feathers".into()], ..next.clone() };
    let elsewhere = Promotions { registry_id: "00000000-0000-4000-8000-000000000000".into(), ..next.clone() };
    let unchained = Promotions { previous_payload_sha256: Some("0".repeat(64)), ..next.clone() };
    let same_number = Promotions { issued_at: NOW, ..TAKEN.clone() };
    let later_catalog = Promotions { catalog_sequence: LISTED.sequence + 1, ..next };
    vec![restored, dropped, changed, unlisted, needs, elsewhere, unchained, same_number, later_catalog]
}

fn promotions_seeds() -> Vec<Vec<u8>> {
    let payloads: Vec<Vec<u8>> = [vec![TAKEN.clone()], later_lists(), refused_lists()].concat().iter().map(payload_of).collect();
    let served: Vec<Vec<u8>> = payloads.iter().map(|p| sign(p.clone())).collect();
    // A later list with the signature of the one before it.
    let (one, other) = (Envelope::parse(&served[0]).expect("a seed parses"), Envelope::parse(&served[1]).expect("a seed parses"));
    let mixed = canonical(&Envelope { signature: one.signature, ..other }.value()).expect("a seed encodes");
    [payloads, served, vec![mixed]].concat()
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

    // The promotion lists' target starts from lists that are taken, first and after another, so its inputs reach every decision on one.
    #[test]
    fn the_seeds_of_the_promotion_lists_are_taken() {
        let (seeds, client) = (super::promotions_seeds(), super::Client::this(super::LINUX_X86_64));
        let taken = super::sign(super::payload_of(&super::TAKEN));
        assert!(seeds.contains(&taken));
        let scratch = super::Scratch::new();
        let first = super::listed_store(&scratch, None);
        first.accept_promotions(&taken, &client).unwrap();
        assert_eq!(std::fs::read(first.promotions_path()).unwrap(), taken);
        for list in super::later_lists() {
            let served = super::sign(super::payload_of(&list));
            assert!(seeds.contains(&served));
            for before in [None, Some(taken.as_slice())] {
                let scratch = super::Scratch::new();
                super::listed_store(&scratch, before).accept_promotions(&served, &client).unwrap();
            }
        }
        for list in super::refused_lists() {
            let scratch = super::Scratch::new();
            super::listed_store(&scratch, Some(&taken)).accept_promotions(&super::sign(super::payload_of(&list)), &client).unwrap_err();
        }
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
