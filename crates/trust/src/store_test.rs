//! rack's tests of the trust store.

use std::collections::BTreeMap;
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};

use ed25519_dalek::{Signer, SigningKey};
use rack_failure::Code;
use rack_schema::{Cans, Archive, Envelope, CanRecord, LINUX_X86_64, MACOS_ARM64, Payload, PlatformFile, Platforms, ToolchainRecord, Time, platform};

use super::*;

const REGISTRY_ID: &str = "3f1c2a64-7b1e-4c0d-9a55-2f6b8e9d1c42";
const OTHER_ID: &str = "00000000-0000-4000-8000-000000000000";
const DIGEST_A: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
const DIGEST_B: &str = "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb";
const COMMIT_A: &str = "0123456789abcdef0123456789abcdef01234567";

/// 2026-12-19T00:00:00Z.
const ISSUED: Time = Time::from_unix(1797638400);
const NOW: Time = ISSUED.add(3600);

fn signing_key() -> SigningKey {
    SigningKey::from_bytes(&[1; 32])
}

fn other_key() -> SigningKey {
    SigningKey::from_bytes(&[2; 32])
}

fn root() -> Root {
    Root { origin: "https://registry.example".into(), registry_id: REGISTRY_ID.into(), public_key: signing_key().verifying_key().to_bytes(), review: rack_schema::ReviewPolicy::Required }
}

fn key_id(k: &SigningKey) -> String {
    sha256_hex(k.verifying_key().as_bytes())
}

fn toolchain(id: &str) -> ToolchainRecord {
    ToolchainRecord {
        id: id.into(),
        toolchain_module_version: id.into(),
        target: platform(LINUX_X86_64).unwrap().target.clone(),
        source_repo: "https://github.com/rattlerack/rattle".into(),
        source_commit: COMMIT_A.into(),
        patch_set_sha256: DIGEST_A.into(),
        deps_lock_sha256: DIGEST_A.into(),
        bazel_version: "9.3.1".into(),
        compiler_sha256: DIGEST_B.into(),
        archive: Archive { url: format!("https://registry.rattlerack.test/releases/rattle-toolchain/release/0.1.0/{DIGEST_A}.tar.gz"), sha256: DIGEST_A.into(), size_bytes: 1000 },
        status: rack_schema::Status::Active,
        created_at: ISSUED,
        proof_report_sha256: DIGEST_B.into(),
        notes: String::new(),
    }
}

pub(crate) fn release(name: &str, version: &str) -> CanRecord {
    CanRecord {
        name: name.into(),
        version: version.into(),
        owner: "octo-cat".into(),
        description: "A library".into(),
        homepage: "https://example.org".into(),
        license: "MIT".into(),
        dependencies: BTreeMap::new(),
        kinds: Default::default(),
        archive: Archive { url: format!("https://registry.rattlerack.test/releases/hexbite/release/1.0.0/{DIGEST_A}.tar.gz"), sha256: DIGEST_A.into(), size_bytes: 100 },
        source_repo: format!("https://github.com/alice/{name}"),
        source_commit: COMMIT_A.into(),
        source_path: format!("cans/{name}"),
        reviewed: true,
        supported_toolchains: vec!["0.1.0".into()],
        proof_report_sha256_by_toolchain: [("0.1.0".to_string(), DIGEST_B.to_string())].into(),
        proof_report_url_by_toolchain: [("0.1.0".to_string(), "https://registry.rattlerack.test/releases/hexbite/release/1.0.0/report.json".to_string())].into(),
        state: rack_schema::Status::Active,
        reason: None,
        published_at: ISSUED,
    }
}

/// A payload under construction.
#[derive(Clone)]
struct Draft {
    registry: String,
    seq: i64,
    issued: Time,
    previous: Option<String>,
    toolchains: Vec<ToolchainRecord>,
    cans: Vec<CanRecord>,
}

fn first_catalog() -> Draft {
    Draft { registry: REGISTRY_ID.into(), seq: 1, issued: ISSUED, previous: None, toolchains: vec![toolchain("0.1.0")], cans: vec![release("hexbite", "1.0.0")] }
}

impl Draft {
    /// The catalog after this one, chained to it.
    fn next(&self) -> Draft {
        Draft { seq: self.seq + 1, previous: Some(payload_hash(&self.payload())), ..self.clone() }
    }

    fn payload(&self) -> Vec<u8> {
        let owners = self.cans.iter().map(|p| (p.name.clone(), p.owner.clone())).collect();
        let p = Payload {
            registry_id: self.registry.clone(),
            sequence: self.seq,
            issued_at: self.issued,
            toolchains: self.toolchains.clone(),
            cans: self.cans.clone(),
            owners,
            previous_payload_sha256: self.previous.clone(),
        };
        rack_schema::canonical(&p.value()).unwrap()
    }

    fn envelope(&self) -> Vec<u8> {
        signed(&self.payload(), &signing_key(), &key_id(&signing_key()))
    }
}

/// The envelope of `payload`, signed by `key` and naming `id`.
fn signed(payload: &[u8], key: &SigningKey, id: &str) -> Vec<u8> {
    let e = Envelope { key_id: id.into(), payload: payload.to_vec(), signature: key.sign(payload).to_bytes().to_vec() };
    rack_schema::canonical(&e.value()).unwrap()
}

fn signed_list(list: &Platforms) -> Vec<u8> {
    signed(&rack_schema::canonical(&list.value()).unwrap(), &signing_key(), &key_id(&signing_key()))
}

fn signed_cans(list: &Cans) -> Vec<u8> {
    signed(&rack_schema::canonical(&list.value()).unwrap(), &signing_key(), &key_id(&signing_key()))
}

/// Accepts a catalog with this platform list beside it.
fn with_list(s: &Store, envelope: &[u8], platforms: &[u8]) -> rack_failure::Result<Catalog> {
    s.accept(envelope, Some(crate::Lists { platforms, cans: &beside(s, envelope).cans }), NOW)
}

/// The lists that a registry serves beside a catalog.
struct Served {
    platforms: Vec<u8>,
    cans: Vec<u8>,
}

impl Served {
    fn lists(&self) -> crate::Lists<'_> {
        crate::Lists { platforms: &self.platforms, cans: &self.cans }
    }
}

/// The lists that a registry serves beside the catalog of `envelope`, each chained to the last that `s` keeps of a
/// lower number: neither has a file or a can. Nothing for an envelope that has no catalog.
fn beside(s: &Store, envelope: &[u8]) -> Served {
    let Some((env, p)) = Envelope::parse(envelope).ok().and_then(|e| Payload::parse(&e.payload).ok().map(|p| (e, p))) else { return Served { platforms: vec![], cans: vec![] } };
    let before = |path: &dyn Fn(i64) -> PathBuf| (1..p.sequence).rev().find_map(|n| fs::read(path(n)).ok()).map(|l| payload_hash(&Envelope::parse(&l).unwrap().payload));
    let catalog = payload_hash(&env.payload);
    let platforms = Platforms { registry_id: p.registry_id.clone(), sequence: p.sequence, catalog_payload_sha256: catalog.clone(), files: vec![], proofs: vec![], previous_payload_sha256: before(&|n| s.platforms_path(n)) };
    let cans = Cans { registry_id: p.registry_id.clone(), sequence: p.sequence, catalog_payload_sha256: catalog, cans: vec![], needs: vec![], owners: Default::default(), proofs: vec![], previous_payload_sha256: before(&|n| s.cans_path(n)) };
    Served { platforms: signed_list(&platforms), cans: signed_cans(&cans) }
}

/// A store in a folder of its own, removed when the test is done with it.
struct TestStore {
    store: Store,
    base: PathBuf,
}

impl std::ops::Deref for TestStore {
    type Target = Store;
    fn deref(&self) -> &Store {
        &self.store
    }
}

impl Drop for TestStore {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.base);
    }
}

fn new_store() -> TestStore {
    static NEXT: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
    let n = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let base = std::env::temp_dir().join(format!("rack-trust-{}-{n}", std::process::id()));
    let _ = fs::remove_dir_all(&base);
    TestStore { store: Store::new(root(), base.join("rattlerack")), base }
}

/// Every file under `dir` with its bytes, to show that nothing changed. The transaction lock
/// file, which an operation makes before it decides anything, is empty and holds no state, so
/// it is left out.
fn tree(dir: &Path) -> BTreeMap<PathBuf, Vec<u8>> {
    let mut files = BTreeMap::new();
    let Ok(entries) = fs::read_dir(dir) else { return files };
    for entry in entries {
        let path = entry.unwrap().path();
        if path.is_dir() {
            files.extend(tree(&path));
        } else if path.file_name().unwrap() != "trust.lock" {
            files.insert(path.clone(), fs::read(&path).unwrap());
        }
    }
    files
}

fn accept(s: &Store, envelope: &[u8], at: Time) {
    s.accept(envelope, Some(beside(s, envelope).lists()), at).unwrap_or_else(|e| panic!("accept: {e}"));
}

/// Checks that `s` refuses `envelope` with `code` and `exit`, for `reason` if one is given,
/// and that its state is byte for byte what it was.
fn refused(name: &str, s: &Store, envelope: &[u8], at: Time, code: Code, exit: i32, reason: Option<Reason>) {
    let before = tree(&s.dir);
    let err = match s.accept(envelope, Some(beside(s, envelope).lists()), at) {
        Ok(_) => panic!("{name}: accepted"),
        Err(e) => e,
    };
    assert_eq!(err.code, code, "{name}: {err}");
    assert_eq!(err.code.exit_status(), exit, "{name}");
    if let Some(r) = reason {
        assert!(err.to_string().contains(&r.to_string()), "{name}: {err}, want the reason {r:?}");
    }
    assert_eq!(tree(&s.dir), before, "{name}: the state changed");
}

#[test]
fn accept_records_catalog_and_state() {
    let s = new_store();
    let c = first_catalog();
    accept(&s, &c.envelope(), NOW);
    assert_eq!(fs::read(s.dir.join("catalog/1.json")).unwrap(), c.envelope());
    assert_eq!(s.current().unwrap().parsed.sequence, 1);
    assert_eq!(fs::metadata(s.dir.join("trust-state.json")).unwrap().permissions().mode() & 0o777, 0o600);
    // The same catalog again is accepted and changes nothing.
    let before = tree(&s.dir);
    accept(&s, &c.envelope(), NOW);
    assert_eq!(tree(&s.dir), before, "accepting the trusted catalog again changed the state");
    // Its successor, chained, is accepted and becomes the trusted catalog.
    accept(&s, &c.next().envelope(), NOW);
    assert_eq!(s.current().unwrap().parsed.sequence, 2);
}

// T02: each refusal exits with its code and status and changes nothing.
#[test]
fn t02_refusals() {
    let first = first_catalog();

    // A forged signature.
    let s = new_store();
    accept(&s, &first.envelope(), NOW);
    let payload = first.next().payload();
    let mut e = Envelope { key_id: key_id(&signing_key()), payload: payload.clone(), signature: signing_key().sign(&payload).to_bytes().to_vec() };
    e.signature[0] ^= 1;
    let forged = rack_schema::canonical(&e.value()).unwrap();
    refused("forged signature", &s, &forged, NOW, Code::Signature, 4, Some(Reason::BadSignature));

    // The payload altered after signing.
    let s = new_store();
    let good = first.payload();
    let mut altered = first.clone();
    altered.cans = vec![release("evil", "1.0.0")];
    let e = Envelope { key_id: key_id(&signing_key()), payload: altered.payload(), signature: signing_key().sign(&good).to_bytes().to_vec() };
    refused("altered payload", &s, &rack_schema::canonical(&e.value()).unwrap(), NOW, Code::Signature, 4, Some(Reason::BadSignature));

    // The wrong key.
    let s = new_store();
    refused("signed and named by another key", &s, &signed(&first.payload(), &other_key(), &key_id(&other_key())), NOW, Code::Signature, 4, Some(Reason::WrongKey));
    refused("named as ours, signed by another", &s, &signed(&first.payload(), &other_key(), &key_id(&signing_key())), NOW, Code::Signature, 4, Some(Reason::BadSignature));

    // The wrong registry UUID.
    let s = new_store();
    let mut c = first_catalog();
    c.registry = OTHER_ID.into();
    refused("wrong UUID", &s, &c.envelope(), NOW, Code::Signature, 4, Some(Reason::WrongRegistry));

    // A lower sequence.
    let s = new_store();
    accept(&s, &first.envelope(), NOW);
    accept(&s, &first.next().envelope(), NOW);
    refused("rollback to 1", &s, &first.envelope(), NOW, Code::Integrity, 4, Some(Reason::Rollback));

    // The same sequence with a changed payload.
    let s = new_store();
    accept(&s, &first.envelope(), NOW);
    let mut other = first_catalog();
    other.cans.push(release("buzztail", "1.0.0"));
    refused("equivocation", &s, &other.envelope(), NOW, Code::Integrity, 4, Some(Reason::Equivocation));

    // A missing chain.
    let s = new_store();
    accept(&s, &first.envelope(), NOW);
    let mut n = first.next();
    n.previous = Some(DIGEST_A.into());
    refused("chain to another payload", &s, &n.envelope(), NOW, Code::Integrity, 4, Some(Reason::BrokenChain));

    // One issued in the future.
    let s = new_store();
    let mut future = first_catalog();
    future.issued = NOW.add(10 * 60);
    refused("issued in the future", &s, &future.envelope(), NOW, Code::Integrity, 4, Some(Reason::IssuedInFuture));

    // A mutated immutable record.
    let s = new_store();
    accept(&s, &first.envelope(), NOW);
    // Two sequences ahead: no chain to check, the records are compared.
    let mut n = first.next().next();
    n.previous = Some(DIGEST_B.into());
    let mut mutated = release("hexbite", "1.0.0");
    mutated.archive.sha256 = DIGEST_B.into();
    n.cans = vec![mutated];
    refused("release archive changed", &s, &n.envelope(), NOW, Code::Integrity, 4, Some(Reason::CanMutated));
    let mut toolchain_changed = first.next();
    let mut changed = toolchain("0.1.0");
    changed.compiler_sha256 = DIGEST_A.into();
    toolchain_changed.toolchains = vec![changed];
    refused("toolchain compiler changed", &s, &toolchain_changed.envelope(), NOW, Code::Integrity, 4, Some(Reason::ToolchainMutated));
    let mut dropped = first.next();
    dropped.cans = vec![];
    refused("release removed", &s, &dropped.envelope(), NOW, Code::Integrity, 4, Some(Reason::CanRemoved));

    // A revoked record returned to use.
    let s = new_store();
    let mut second = first.next();
    let mut revoked = release("hexbite", "1.0.0");
    revoked.state = rack_schema::Status::Revoked;
    revoked.reason = Some("key compromise".into());
    second.cans = vec![revoked];
    accept(&s, &first.envelope(), NOW);
    accept(&s, &second.envelope(), NOW);
    let mut third = second.next();
    third.cans = vec![release("hexbite", "1.0.0")];
    refused("unrevoked release", &s, &third.envelope(), NOW, Code::Integrity, 4, Some(Reason::CanUnrevoked));

    // A malformed envelope.
    let s = new_store();
    refused("not JSON", &s, b"{", NOW, Code::Integrity, 4, None);
    refused("duplicate key", &s, br#"{"schema":1,"schema":1}"#, NOW, Code::Integrity, 4, None);

    // A damaged trust state.
    let s = new_store();
    accept(&s, &first.envelope(), NOW);
    let path = s.dir.join("trust-state.json");
    let mut data = fs::read(&path).unwrap();
    let mid = data.len() / 2;
    data[mid] ^= 0x01;
    fs::write(&path, data).unwrap();
    refused("damaged trust state", &s, &first.next().envelope(), NOW, Code::Io, 7, None);
}

// T02: yanked and revoked toolchains and releases, by the use policy.
#[test]
fn t02_yanked_and_revoked_records() {
    let mut c = first_catalog();
    let mut yanked_toolchain = toolchain("0.2.0");
    yanked_toolchain.status = rack_schema::Status::Yanked;
    yanked_toolchain.notes = "miscompiles shifts".into();
    let mut revoked_toolchain = toolchain("0.3.0");
    revoked_toolchain.status = rack_schema::Status::Revoked;
    c.toolchains.extend([yanked_toolchain, revoked_toolchain]);
    let mut yanked = release("buzztail", "1.0.0");
    yanked.state = rack_schema::Status::Yanked;
    yanked.reason = Some("wrong polynomial".into());
    let mut revoked = release("tincan", "1.0.0");
    revoked.state = rack_schema::Status::Revoked;
    revoked.reason = Some("malicious upload".into());
    c.cans.extend([yanked, revoked]);
    let s = new_store();
    let cat = s.accept(&c.envelope(), Some(beside(&s, &c.envelope()).lists()), NOW).unwrap();
    let check = |name: &str, got: rack_failure::Result<Option<String>>, code: Option<Code>, exit: i32, warns: bool| match (got, code) {
        (Ok(warning), None) => assert_eq!(warning.is_some(), warns, "{name}: warning {warning:?}"),
        (Err(e), Some(code)) => {
            assert_eq!((e.code, e.code.exit_status()), (code, exit), "{name}: {e}");
            assert!(!warns);
        }
        (got, code) => panic!("{name}: {got:?}, want {code:?}"),
    };
    check("active release", cat.use_can("hexbite", "1.0.0", Use::Fresh), None, 0, false);
    check("yanked release, new lock", cat.use_can("buzztail", "1.0.0", Use::Fresh), Some(Code::Yanked), 5, false);
    check("yanked release, locked while active", cat.use_can("buzztail", "1.0.0", Use::Locked(Status::Active)), None, 0, true);
    check("yanked release, locked while yanked", cat.use_can("buzztail", "1.0.0", Use::Locked(Status::Yanked)), Some(Code::Yanked), 5, false);
    check("revoked release, locked", cat.use_can("tincan", "1.0.0", Use::Locked(Status::Active)), Some(Code::Revoked), 4, false);
    check("unknown release", cat.use_can("none", "1.0.0", Use::Fresh), Some(Code::Resolution), 5, false);
    check("active toolchain", cat.use_toolchain("0.1.0", LINUX_X86_64, Use::Fresh), None, 0, false);
    check("yanked toolchain, new install", cat.use_toolchain("0.2.0", LINUX_X86_64, Use::Fresh), Some(Code::Yanked), 5, false);
    check("yanked toolchain, locked while active", cat.use_toolchain("0.2.0", LINUX_X86_64, Use::Locked(Status::Active)), None, 0, true);
    check("revoked toolchain", cat.use_toolchain("0.3.0", LINUX_X86_64, Use::Locked(Status::Active)), Some(Code::Revoked), 4, false);
    check("unknown toolchain", cat.use_toolchain("9.9.9", LINUX_X86_64, Use::Fresh), Some(Code::ToolchainMissing), 3, false);
}

#[test]
fn current_refuses_a_missing_catalog() {
    let s = new_store();
    assert_eq!(s.current().unwrap_err().code, Code::CacheMiss);
}

// A catalog is accepted and used however long ago it was issued. Past ninety days it is said to be
// old, with its age; to the second at ninety it is not. What it revokes stays refused.
#[test]
fn an_old_catalog_is_used_and_said_to_be_old() {
    const DAY: i64 = 24 * 60 * 60;
    let mut c = first_catalog();
    c.toolchains[0].status = rack_schema::Status::Revoked;
    let revoked = c.toolchains[0].id.clone();
    for (after, days) in [(0, None), (90 * DAY, None), (90 * DAY + 1, Some(90)), (365 * DAY, Some(365)), (20 * 365 * DAY, Some(7300))] {
        let now = ISSUED.add(after);
        let s = new_store();
        accept(&s, &c.envelope(), now);
        let cat = s.current().unwrap();
        let warning = cat.age_warning(now);
        assert_eq!(warning.is_some(), days.is_some(), "{after} seconds after its issue: {warning:?}");
        if let (Some(w), Some(days)) = (&warning, days) {
            assert!(w.contains(&format!("catalog 1 is {days} days old")) && w.contains(&rack_schema::format_time(ISSUED)), "{w}");
        }
        assert_eq!(cat.use_toolchain(&revoked, LINUX_X86_64, Use::Fresh).unwrap_err().code, Code::Revoked);
        // An older catalog than the one trusted is refused at any age.
        accept(&s, &c.next().envelope(), now);
        refused("a rollback", &s, &c.envelope(), now, Code::Integrity, 4, Some(Reason::Rollback));
    }
}

// A lock's historical snapshot: verified by its signature, registry, sequence and payload
// digest, whatever its age, and cached by sequence.
#[test]
fn snapshot_of_a_lock() {
    let s = new_store();
    let c = first_catalog();
    let envelope = c.envelope();
    let digest = payload_hash(&c.payload());
    assert_eq!(s.snapshot(1, &digest).unwrap_err().code, Code::CacheMiss, "not cached");
    let mut other_registry = first_catalog();
    other_registry.registry = OTHER_ID.into();
    for (name, envelope, seq, digest, code) in [
        ("another key", signed(&c.payload(), &other_key(), &key_id(&other_key())), 1, digest.clone(), Code::Signature),
        ("a forged one", signed(&c.payload(), &other_key(), &key_id(&signing_key())), 1, digest.clone(), Code::Signature),
        ("another registry", other_registry.envelope(), 1, digest.clone(), Code::Signature),
        ("another sequence", envelope.clone(), 2, digest.clone(), Code::Integrity),
        ("another payload", envelope.clone(), 1, payload_hash(b"x"), Code::Integrity),
    ] {
        assert_eq!(s.record_snapshot(&envelope, seq, &digest).unwrap_err().code, code, "{name}");
    }
    assert!(!s.catalog_path(1).exists(), "a refused snapshot was cached");
    // It verifies whatever its age: the latest catalog's states are what apply.
    assert_eq!(s.record_snapshot(&envelope, 1, &digest).unwrap().parsed.sequence, 1);
    assert_eq!(s.snapshot(1, &digest).unwrap().envelope, envelope);
    assert_eq!(s.snapshot(1, &payload_hash(b"x")).unwrap_err().code, Code::Integrity, "the cached snapshot under another digest");
    // A cached file that was altered is refused, not trusted by its name.
    fs::write(s.catalog_path(1), first_catalog().next().envelope()).unwrap();
    assert!(s.snapshot(1, &digest).is_err(), "an altered cached snapshot was accepted");
}

// The envelope fuzz target's seeds: no envelope is accepted unless its payload carries a valid signature
// by the trusted key, and a refusal never writes trust state.
#[test]
fn envelope_seeds() {
    let seeds: Vec<Vec<u8>> = vec![
        first_catalog().envelope(),
        format!(r#"{{"schema":1,"keyId":"{}","payload":"e30=","signature":""}}"#, key_id(&signing_key())).into_bytes(),
        b"{}".to_vec(),
    ];
    for data in seeds {
        let s = new_store();
        match s.accept(&data, Some(beside(&s, &data).lists()), NOW) {
            Err(_) => assert!(s.current().is_err(), "a refused envelope left a trusted catalog"),
            Ok(cat) => {
                let env = Envelope::parse(&data).unwrap();
                assert!(verify_signature(&root().public_key, &env.payload, &env.signature) && env.key_id == root().key_id());
                assert_eq!(cat.parsed.registry_id, REGISTRY_ID);
            }
        }
    }
}

// A can's file is at the registry's own host, whichever host its record names, and at the path the record gives.
#[test]
fn a_cans_file_is_at_the_registrys_own_host() {
    let at = |origin: &str, url: &str| Root { origin: origin.into(), ..root() }.can_url(url);
    let file = "/hexbite/release/1.0.0/can-hexbite-1.0.0.tar.gz";
    for recorded in ["https://before.example", "https://registry.example", "https://registry.example.before.example"] {
        for origin in ["https://registry.example", "https://registry.example/"] {
            assert_eq!(at(origin, &format!("{recorded}{file}")), format!("https://registry.example{file}"));
        }
    }
    assert_eq!(at("https://registry.example", "https://before.example"), "https://registry.example");
}

/// Linux's or another platform's file of toolchain 0.1.0, whose archive has this digest.
fn file(platform: &str, sha256: &str) -> PlatformFile {
    PlatformFile {
        toolchain: "0.1.0".into(),
        platform: platform.into(),
        archive: Archive { url: format!("https://github.com/rattlerack/rattle/releases/download/v1/{platform}.tar.gz"), sha256: sha256.into(), size_bytes: 1000 },
        compiler_sha256: DIGEST_B.into(),
        upstream_inputs_sha256: DIGEST_B.into(),
        proof_report_sha256: DIGEST_B.into(),
        created_at: ISSUED,
        status: rack_schema::Status::Active,
        notes: "a bad build".into(),
    }
}

fn list_of(c: &Draft, files: Vec<PlatformFile>, before: Option<String>) -> Platforms {
    Platforms { registry_id: REGISTRY_ID.into(), sequence: c.seq, catalog_payload_sha256: payload_hash(&c.payload()), files, proofs: vec![], previous_payload_sha256: before }
}

// A catalog and the platform list beside it are taken together or not at all, and what is refused changes nothing.
#[test]
fn a_catalog_is_taken_with_its_platform_list_or_not_at_all() {
    let s = new_store();
    let (first, second) = (first_catalog(), first_catalog().next());
    let one = list_of(&first, vec![file(LINUX_X86_64, DIGEST_A)], None);
    let digest = |l: &Platforms| payload_hash(&rack_schema::canonical(&l.value()).unwrap());
    let two = list_of(&second, one.files.clone(), Some(digest(&one)));
    assert_eq!(s.list_wanted(&first.envelope()).unwrap(), Some(1));
    with_list(&s, &first.envelope(), &signed_list(&one)).unwrap();
    assert_eq!(fs::read(s.dir.join("platforms/1.json")).unwrap(), signed_list(&one));
    assert_eq!(s.current().unwrap().platforms, Some(one.clone()));

    // The trusted catalog again needs no list, and has the one that is kept.
    assert_eq!(s.list_wanted(&first.envelope()).unwrap(), None);
    assert_eq!(s.accept(&first.envelope(), None, NOW).unwrap().platforms, Some(one.clone()));
    assert_eq!(s.list_wanted(&second.envelope()).unwrap(), Some(2));

    let before = tree(&s.dir);
    let other = Platforms { catalog_payload_sha256: DIGEST_A.into(), ..two.clone() };
    let unchained = Platforms { previous_payload_sha256: None, ..two.clone() };
    let changed = Platforms { files: vec![file(LINUX_X86_64, DIGEST_B)], ..two.clone() };
    let forged = signed(&rack_schema::canonical(&two.value()).unwrap(), &other_key(), &key_id(&signing_key()));
    for (what, list, code) in [
        ("none", None, Code::Internal),
        ("the one before", Some(signed_list(&one)), Code::Integrity),
        ("another catalog's", Some(signed_list(&other)), Code::Integrity),
        ("one that does not follow", Some(signed_list(&unchained)), Code::Integrity),
        ("one that changes a file", Some(signed_list(&changed)), Code::Integrity),
        ("a forged one", Some(forged), Code::Signature),
        ("the catalog itself", Some(second.envelope()), Code::Integrity),
    ] {
        let e = list.as_deref().map_or_else(|| s.accept(&second.envelope(), None, NOW), |list| with_list(&s, &second.envelope(), list)).expect_err(what);
        assert_eq!(e.code, code, "{what}: {e}");
        assert_eq!(tree(&s.dir), before, "{what}: the state changed");
    }
    with_list(&s, &second.envelope(), &signed_list(&two)).unwrap();
    assert_eq!(s.current().unwrap().platforms, Some(two));

    // An envelope that the registry's key did not sign is refused before its number is asked for.
    let foreign = signed(&second.payload(), &other_key(), &key_id(&signing_key()));
    assert_eq!(s.list_wanted(&foreign).unwrap_err().code, Code::Signature);
}

// A catalog that a rack from before the first list took is trusted as it is, and gets its list the next time.
#[test]
fn a_catalog_taken_without_a_list_gets_one() {
    let s = new_store();
    let c = first_catalog();
    accept(&s, &c.envelope(), NOW);
    fs::remove_file(s.platforms_path(1)).unwrap();
    assert_eq!(s.current().unwrap().platforms, None);
    assert_eq!(s.current().unwrap().toolchain_file("0.1.0", LINUX_X86_64).unwrap_err().code, Code::CacheMiss);
    assert_eq!(s.list_wanted(&c.envelope()).unwrap(), Some(1));
    accept(&s, &c.envelope(), NOW);
    assert!(s.current().unwrap().platforms.is_some());

    // The same of a rack that took a catalog and its platform list, from before the list of cans.
    fs::remove_file(s.cans_path(1)).unwrap();
    assert!(s.current().unwrap().platforms.is_some());
    assert_eq!(s.list_wanted(&c.envelope()).unwrap(), Some(1));
    accept(&s, &c.envelope(), NOW);
    assert_eq!(s.list_wanted(&c.envelope()).unwrap(), None);

    // A list that is damaged where it is kept is said to be, and never overlooked.
    let kept = fs::read(s.cans_path(1)).unwrap();
    fs::write(s.cans_path(1), "{}").unwrap();
    let e = s.current().unwrap_err();
    assert!(e.code == Code::Io && e.to_string().contains("cans/1.json"), "{e}");
    fs::write(s.cans_path(1), kept).unwrap();
    fs::write(s.platforms_path(1), "{}").unwrap();
    let e = s.current().unwrap_err();
    assert!(e.code == Code::Io && e.to_string().contains("platforms/1.json"), "{e}");
}

// What is withdrawn on one platform is refused there alone; a file is given for the platform that asks, and a
// toolchain that is not out for it is said to be out elsewhere, on platforms that this rack need not know.
#[test]
fn a_toolchain_is_given_and_refused_by_platform() {
    use rack_schema::Status::{Active, Revoked, Yanked};
    let cat = |status, files: Vec<PlatformFile>| {
        let mut c = first_catalog();
        c.toolchains[0].status = status;
        let s = new_store();
        with_list(&s, &c.envelope(), &signed_list(&list_of(&c, files, None))).unwrap()
    };
    let mac = |status| PlatformFile { status, ..file(MACOS_ARM64, DIGEST_B) };
    let linux = || file(LINUX_X86_64, DIGEST_A);
    let (fresh, locked) = (Use::Fresh, Use::Locked(Status::Active));
    let code = |c: &Catalog, platform: &str, use_: Use| c.use_toolchain("0.1.0", platform, use_).map_err(|e| (e.code, e.to_string()));

    let c = cat(Active, vec![linux(), mac(Yanked)]);
    assert_eq!((code(&c, LINUX_X86_64, fresh), c.toolchain_status("0.1.0", LINUX_X86_64)), (Ok(None), Some(Active)));
    assert_eq!(code(&c, MACOS_ARM64, fresh), Err((Code::Yanked, "toolchain 0.1.0 for macos-arm64 is yanked: choose another toolchain".into())));
    assert_eq!(code(&c, MACOS_ARM64, locked), Ok(Some("toolchain 0.1.0 for macos-arm64 is yanked: a bad build".into())));
    assert_eq!(c.toolchain_status("0.1.0", MACOS_ARM64), Some(Yanked));
    let c = cat(Active, vec![linux(), mac(Revoked)]);
    assert!(code(&c, LINUX_X86_64, locked).is_ok() && code(&c, MACOS_ARM64, locked).unwrap_err().0 == Code::Revoked);
    let c = cat(Revoked, vec![linux(), mac(Active)]);
    assert_eq!(code(&c, MACOS_ARM64, locked), Err((Code::Revoked, "toolchain 0.1.0 is revoked and can no longer be used".into())));

    let c = cat(Active, vec![linux(), file("windows-x86_64", DIGEST_B)]);
    assert_eq!(c.toolchain_file("0.1.0", LINUX_X86_64).unwrap().archive.sha256, DIGEST_A);
    let e = c.toolchain_file("0.1.0", MACOS_ARM64).unwrap_err();
    assert!(e.code == Code::ToolchainMissing && e.to_string().contains("toolchain 0.1.0 is not out for this Mac. It is out for linux-x86_64 and windows-x86_64"), "{e}");
    // Linux's file is the catalog's own.
    let e = cat(Active, vec![file(LINUX_X86_64, DIGEST_B)]).toolchain_file("0.1.0", LINUX_X86_64).unwrap_err();
    assert_eq!(e.code, Code::Integrity, "{e}");
}

// The newest promotion list is kept, and no older one takes its place. It is held to the catalog that is trusted now, whichever it was made with.
#[test]
fn the_newest_promotion_list_is_kept() {
    use rack_schema::{Promotion, Promotions};
    let s = new_store();
    let c = first_catalog();
    let sign = |p: &Promotions| signed(&rack_schema::canonical(&p.value()).unwrap(), &signing_key(), &key_id(&signing_key()));
    let digest = |p: &Promotions| payload_hash(&rack_schema::canonical(&p.value()).unwrap());
    let here = Client::this(LINUX_X86_64);
    let one = Promotions {
        needs: vec![],
        registry_id: REGISTRY_ID.into(),
        number: 1,
        issued_at: ISSUED,
        catalog_sequence: 1,
        catalog_payload_sha256: payload_hash(&c.payload()),
        promotions: vec![Promotion::new(LINUX_X86_64, "0.1.0", "0.1.0", ISSUED).unwrap()],
        previous_payload_sha256: None,
        others: vec![],
    };
    let two = Promotions { number: 2, previous_payload_sha256: Some(digest(&one)), ..one.clone() };
    assert_eq!(s.accept_promotions(&sign(&one), &here).unwrap_err().code, Code::CacheMiss, "there is no catalog to hold it to");
    assert!(!s.promotions_path().exists());

    let list = list_of(&c, vec![file(LINUX_X86_64, DIGEST_A)], None);
    with_list(&s, &c.envelope(), &signed_list(&list)).unwrap();
    assert_eq!(s.promoted(&here).unwrap(), Kept::None);
    s.accept_promotions(&sign(&one), &here).unwrap();
    s.accept_promotions(&sign(&two), &here).unwrap();
    assert_eq!(fs::read(s.promotions_path()).unwrap(), sign(&two));
    let before = tree(&s.dir);
    let forged = signed(&rack_schema::canonical(&two.value()).unwrap(), &other_key(), &key_id(&signing_key()));
    for (what, envelope, code) in [("an older one", sign(&one), Code::Integrity), ("a forged one", forged, Code::Signature)] {
        let e = s.accept_promotions(&envelope, &here).expect_err(what);
        assert_eq!(e.code, code, "{what}: {e}");
        assert_eq!(tree(&s.dir), before, "{what}: the state changed");
    }
    s.accept_promotions(&sign(&two), &here).unwrap();
    assert_eq!(tree(&s.dir), before, "the same list again changed the state");

    // A later catalog that yanks the toolchain leaves the list as it is, and nothing promoted.
    let linux = |s: &Store| match s.promoted(&here).unwrap() {
        Kept::Taken(p) => p.current().map(|e| e.toolchain.clone()),
        other => panic!("{other:?}"),
    };
    assert_eq!(linux(&s).as_deref(), Some("0.1.0"));
    let mut later = c.next();
    later.toolchains[0].status = rack_schema::Status::Yanked;
    let payload = rack_schema::canonical(&list.value()).unwrap();
    with_list(&s, &later.envelope(), &signed_list(&list_of(&later, list.files.clone(), Some(payload_hash(&payload))))).unwrap();
    assert_eq!(linux(&s), None);

    // One that a newer rack took is no damage: whoever goes back to this rack is told to update, and not to remove it.
    let newer = Promotions { number: 3, needs: vec!["feathers".into()], previous_payload_sha256: Some(digest(&two)), ..one.clone() };
    let e = s.accept_promotions(&sign(&newer), &here).unwrap_err();
    assert!(e.to_string().contains("(feathers): run `rack self update`"), "{e}");
    assert_eq!(fs::read(s.promotions_path()).unwrap(), sign(&two), "the last one that was taken stays");
    s.accept_promotions(&sign(&newer), &Client { understands: vec!["feathers".into()], ..here.clone() }).unwrap();
    assert!(matches!(s.promoted(&here).unwrap(), Kept::NeedsNewerRack(why) if why.contains("(feathers): run `rack self update`")));
    let e = s.accept_promotions(&sign(&two), &here).unwrap_err();
    assert!(e.code == Code::Integrity && e.to_string().contains("rack self update") && !e.to_string().contains("remove"), "{e}");

    fs::write(s.promotions_path(), "{}").unwrap();
    let e = s.promoted(&here).unwrap_err();
    assert!(e.code == Code::Io && e.to_string().contains("promotions.json"), "{e}");
}
