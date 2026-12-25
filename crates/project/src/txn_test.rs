//! rack's tests of project transactions, freshness and the lock.

use std::collections::BTreeMap;
use std::fs;
use std::time::Duration;

use rack_failure::Code;
use rack_schema::{Lock, LockedCan, LockedMember, Manifest, ToolchainManifest};

use super::*;
use crate::generate_test::{demo, test_toolchain};
use crate::race_test::temp_dir;

fn read(path: &std::path::Path) -> String {
    match fs::read(path) {
        Ok(d) => String::from_utf8_lossy(&d).into_owned(),
        Err(e) => format!("<{e}>"),
    }
}

fn files(pairs: &[(&str, &str)]) -> BTreeMap<String, Vec<u8>> {
    pairs.iter().map(|(k, v)| (k.to_string(), v.as_bytes().to_vec())).collect()
}

const SECOND: Duration = Duration::from_secs(1);

#[test]
fn commit_replaces_every_file() {
    let dir = temp_dir("commit");
    fs::write(dir.join(MANIFEST_FILE), "old manifest").unwrap();
    let p = Project::open(&dir, SECOND).unwrap();
    p.commit(&files(&[(MANIFEST_FILE, "m"), (LOCK_FILE, "l"), (MODULE_FILE, "mod")])).unwrap();
    for (name, want) in [(MANIFEST_FILE, "m"), (LOCK_FILE, "l"), (MODULE_FILE, "mod")] {
        assert_eq!(read(&dir.join(name)), want, "{name}");
    }
    let entries: Vec<String> = fs::read_dir(p.state("")).unwrap().map(|e| e.unwrap().file_name().to_string_lossy().into_owned()).collect();
    assert_eq!(entries, vec!["project.lock".to_string()], ".rack holds {entries:?}");
    assert!(p.commit(&files(&[("src/main.rt", "x")])).is_err(), "a transaction wrote a source file");
    p.close().unwrap();
    remove_tree(&dir).unwrap();
}

/// The journal as Go's encoding/json writes it.
fn go_journal(entries: &[(&str, &str)]) -> String {
    let items: Vec<String> = entries.iter().map(|(n, d)| format!("{{\"name\":\"{n}\",\"sha256\":\"{}\"}}", sha256(d.as_bytes()))).collect();
    format!("[{}]", items.join(","))
}

// A crash after the commit point: the journal and some staged files remain, one file already
// moved. Opening the project finishes the transaction.
#[test]
fn open_finishes_a_committed_transaction() {
    let dir = temp_dir("finish");
    fs::write(dir.join(MANIFEST_FILE), "old manifest").unwrap();
    fs::write(dir.join(LOCK_FILE), "new lock").unwrap(); // already moved
    let txn = dir.join(STATE_DIR).join("txn");
    fs::create_dir_all(&txn).unwrap();
    fs::write(txn.join(MANIFEST_FILE), "new manifest").unwrap();
    fs::write(txn.join("journal.json"), go_journal(&[(MANIFEST_FILE, "new manifest"), (LOCK_FILE, "new lock")])).unwrap();
    Project::open(&dir, SECOND).unwrap().close().unwrap();
    assert_eq!(read(&dir.join(MANIFEST_FILE)), "new manifest", "the transaction was not finished");
    assert_eq!(read(&dir.join(LOCK_FILE)), "new lock");
    assert!(!txn.exists(), "the transaction folder remains");
    remove_tree(&dir).unwrap();
}

// The journal's bytes are fixed, so that any rack finishes a transaction another began.
#[test]
fn commit_writes_the_journal_as_fixed() {
    let entries = vec![(LOCK_FILE.to_string(), sha256(b"l")), (MANIFEST_FILE.to_string(), sha256(b"m"))];
    assert_eq!(String::from_utf8(txn::journal_for_test(&entries)).unwrap(), go_journal(&[(LOCK_FILE, "l"), (MANIFEST_FILE, "m")]));
}

// A crash before the commit point leaves only a staging folder, which is discarded: the
// project's files are as they were.
#[test]
fn open_discards_an_uncommitted_transaction() {
    let dir = temp_dir("discard");
    fs::write(dir.join(LOCK_FILE), "committed lock").unwrap();
    let staging = dir.join(STATE_DIR).join(format!("{TEMP_PREFIX}txn-123"));
    fs::create_dir_all(&staging).unwrap();
    fs::write(staging.join(LOCK_FILE), "half-written lock").unwrap();
    Project::open(&dir, SECOND).unwrap().close().unwrap();
    assert_eq!(read(&dir.join(LOCK_FILE)), "committed lock", "an uncommitted transaction changed the lock");
    assert!(!staging.exists(), "the staging folder remains");
    remove_tree(&dir).unwrap();
}

// A damaged transaction is reported, never guessed at.
#[test]
fn open_refuses_a_damaged_transaction() {
    let dir = temp_dir("damaged");
    fs::create_dir_all(dir.join(STATE_DIR).join("txn")).unwrap();
    assert_eq!(Project::open(&dir, SECOND).unwrap_err().code, Code::Io);
    remove_tree(&dir).unwrap();
}

#[test]
fn concurrent_operations_are_serialized() {
    let dir = temp_dir("serialized");
    let p = Project::open(&dir, SECOND).unwrap();
    assert_eq!(Project::open(&dir, Duration::from_millis(100)).unwrap_err().code, Code::Locked, "a second operation");
    p.close().unwrap();
    Project::open(&dir, SECOND).expect("after release").close().unwrap();
    remove_tree(&dir).unwrap();
}

// The freshness verdicts, one fact broken at a time.
#[test]
fn check_fresh_verdicts() {
    let dir = temp_dir("fresh");
    let p = Project::open(&dir, SECOND).unwrap();
    let m = demo();
    let module = generate_module(&m, &test_toolchain()).unwrap();
    let build = generate_build(&m, false).unwrap();
    let manifest_sha = manifest_sha256(&m).unwrap();
    let alone = Workspace::alone(m.clone(), vec![]).unwrap();
    let lock = || Lock {
        members: vec![LockedMember { folder: ".".into(), name: "demo".into(), manifest_sha256: manifest_sha.clone(), generated_module_sha256: sha256(&module), generated_build_sha256: sha256(&build) }],
        registry_id: String::new(),
        catalog_sequence: 0,
        catalog_payload_sha256: String::new(),
        toolchain_id: "0.1.0".into(),
        toolchain_archive_sha256: String::new(),
        bazel_version: String::new(),
        cans: vec![],
        upstream_inputs_sha256: String::new(),
    };
    let write = |m: &[u8], b: &[u8]| {
        fs::write(dir.join(MODULE_FILE), m).unwrap();
        fs::write(dir.join(BUILD_FILE), b).unwrap();
    };
    write(&module, &build);
    p.check_fresh(&alone, Some(&lock()), &test_toolchain()).expect("fresh");
    let mut older = demo();
    older.dependencies.remove("hexbite");
    let old_module = generate_module(&older, &test_toolchain()).unwrap();
    let mut edited = module.clone();
    edited.extend_from_slice(b"# mine\n");
    type Prepare = fn(Lock) -> Option<Lock>;
    let cases: [(&str, Prepare, Option<Vec<u8>>, &str); 8] = [
        ("another project's", |mut l| { l.members[0].name = "other".into(); Some(l) }, Some(module.clone()), "this project alone"),
        ("no lock", |_| None, Some(module.clone()), "no rack.lock"),
        ("manifest changed", |mut l| { l.members[0].manifest_sha256 = sha256(b""); Some(l) }, Some(module.clone()), "rack.toml changed"),
        ("toolchain changed", |mut l| { l.toolchain_id = "0.2.0".into(); Some(l) }, Some(module.clone()), "written for toolchain 0.2.0"),
        ("hand edit", Some, Some(edited), "lock --regenerate"),
        ("outdated", Some, Some(old_module), "not what rack.toml and src/ generate"),
        ("missing", Some, None, "not what rack.toml and src/ generate"),
        ("lock digests", |mut l| { l.members[0].generated_build_sha256 = sha256(b""); Some(l) }, Some(module.clone()), "records other generated files"),
    ];
    for (name, prepare, module_on_disk, mention) in cases {
        match &module_on_disk {
            None => fs::remove_file(dir.join(MODULE_FILE)).unwrap(),
            Some(data) => write(data, &build),
        }
        let l = prepare(lock());
        let err = p.check_fresh(&alone, l.as_ref(), &test_toolchain()).expect_err(name);
        assert!(err.code == Code::StaleLock && err.to_string().contains(mention), "{name}: {err}");
    }
    p.close().unwrap();
    remove_tree(&dir).unwrap();
}

// The project's own version is no part of what a lock rests on: a project that changes nothing else
// has its lock fresh and its generated files as they are. A changed need, toolchain, name or kind makes
// the lock stale, and the error says so.
#[test]
fn a_version_alone_leaves_the_lock_fresh() {
    let dir = temp_dir("version");
    let p = Project::open(&dir, SECOND).unwrap();
    let m = demo();
    let (module, build) = (generate_module(&m, &test_toolchain()).unwrap(), generate_build(&m, false).unwrap());
    fs::write(dir.join(MODULE_FILE), &module).unwrap();
    fs::write(dir.join(BUILD_FILE), &build).unwrap();
    let lock = Lock {
        members: vec![LockedMember { folder: ".".into(), name: m.name.clone(), manifest_sha256: manifest_sha256(&m).unwrap(), generated_module_sha256: sha256(&module), generated_build_sha256: sha256(&build) }],
        registry_id: String::new(),
        catalog_sequence: 0,
        catalog_payload_sha256: String::new(),
        toolchain_id: m.toolchain.clone(),
        toolchain_archive_sha256: String::new(),
        bazel_version: String::new(),
        cans: vec![],
        upstream_inputs_sha256: String::new(),
    };
    let check = |change: fn(&mut Manifest)| {
        let mut m = demo();
        change(&mut m);
        let toolchain = ToolchainManifest { id: m.toolchain.clone(), ..test_toolchain() };
        p.check_fresh(&Workspace::alone(m, vec![]).unwrap(), Some(&lock), &toolchain)
    };
    check(|m| m.version = "0.2.7".into()).expect("a changed version");
    type Change = fn(&mut Manifest);
    let stale: [(&str, Change, &str); 4] = [
        ("need", |m| *m.dependencies.get_mut("tincan").unwrap() = "1.0.1".into(), "rack.toml changed"),
        ("toolchain", |m| m.toolchain = "0.2.0".into(), "rack.toml changed"),
        ("kind", |m| m.kind = "lib".into(), "rack.toml changed"),
        ("name", |m| m.name = "other".into(), "by the name rack.toml gives it"),
    ];
    for (what, change, mention) in stale {
        let err = check(change).expect_err(what);
        assert!(err.code == Code::StaleLock && err.to_string().contains(mention), "{what}: {err}");
    }
    p.close().unwrap();
    remove_tree(&dir).unwrap();
}

#[test]
fn decide_generated_verdicts() {
    let states = [GeneratedState::Current, GeneratedState::Stale, GeneratedState::Missing, GeneratedState::Modified];
    for m in states {
        for b in states {
            for regen in [false, true] {
                let got = decide_generated(&[GeneratedState::Current, m, b], regen);
                let edited = m == GeneratedState::Modified || b == GeneratedState::Modified;
                let want = match (edited, regen) {
                    (false, _) => GeneratedVerdict::Write,
                    (true, true) => GeneratedVerdict::WriteWithBackup,
                    (true, false) => GeneratedVerdict::Refuse,
                };
                assert_eq!(got, want, "{m} {b} regenerate={regen}");
            }
        }
    }
}

#[test]
fn lock_round_trip() {
    let dir = temp_dir("lock");
    let l = Lock {
        members: vec![LockedMember { folder: ".".into(), name: "m".into(), manifest_sha256: sha256(b"m"), generated_module_sha256: sha256(b"g"), generated_build_sha256: sha256(b"b") }],
        registry_id: "7d4f9a2e-3c1b-4e8a-9f60-1b2c3d4e5f60".into(),
        catalog_sequence: 3,
        catalog_payload_sha256: sha256(b"p"),
        toolchain_id: "0.1.0".into(),
        toolchain_archive_sha256: sha256(b"s"),
        bazel_version: "9.3.1".into(),
        cans: vec![LockedCan { name: "a".into(), version: "1.0.0".into(), archive_sha256: sha256(b"a"), dependencies: BTreeMap::new() }],
        upstream_inputs_sha256: sha256(b"u"),
    };
    let data = encode_lock(&l).unwrap();
    fs::write(dir.join(LOCK_FILE), &data).unwrap();
    let (back, raw) = read_lock(&dir).unwrap().unwrap();
    assert_eq!(raw, data);
    assert_eq!(encode_lock(&back).unwrap(), data, "the lock does not round-trip");
    let mut extra = data[..data.len() - 1].to_vec();
    extra.extend_from_slice(br#","extra":1}"#);
    fs::write(dir.join(LOCK_FILE), &extra).unwrap();
    assert_eq!(read_lock(&dir).unwrap_err().code, Code::StaleLock, "an unknown field");
    let empty = temp_dir("nolock");
    assert!(read_lock(&empty).unwrap().is_none(), "no lock");
    remove_tree(&dir).unwrap();
    remove_tree(&empty).unwrap();
}
