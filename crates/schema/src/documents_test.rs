//! rack's tests of the documents.

use std::collections::BTreeMap;

use crate::*;

const DIGEST_A: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
const DIGEST_B: &str = "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb";
const COMMIT_A: &str = "0123456789abcdef0123456789abcdef01234567";
const REGISTRY: &str = "3f1c2a64-7b1e-4c0d-9a55-2f6b8e9d1c42";

/// 2026-12-19T00:00:00Z.
const ISSUED: Time = Time::from_unix(1797638400);

fn map(pairs: &[(&str, &str)]) -> BTreeMap<String, String> {
    pairs.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect()
}

fn sample_toolchain() -> ToolchainRecord {
    ToolchainRecord {
        id: "0.1.0".into(),
        toolchain_module_version: "0.1.0".into(),
        target: platform(LINUX_X86_64).unwrap().target.clone(),
        source_repo: "https://github.com/rattlerack/rattle".into(),
        source_commit: COMMIT_A.into(),
        patch_set_sha256: DIGEST_A.into(),
        deps_lock_sha256: DIGEST_A.into(),
        bazel_version: "9.3.1".into(),
        compiler_sha256: DIGEST_B.into(),
        archive: Archive {
            url: format!("https://registry.rattlerack.test/releases/rattle-toolchain/release/0.1.0/toolchain-{DIGEST_A}.tar.gz"),
            sha256: DIGEST_A.into(),
            size_bytes: 833398491,
        },
        status: Status::Active,
        created_at: ISSUED,
        proof_report_sha256: DIGEST_B.into(),
        notes: String::new(),
    }
}

fn sample_can(name: &str, version: &str) -> CanRecord {
    CanRecord {
        name: name.into(),
        version: version.into(),
        owner: "octo-cat".into(),
        description: "A test library".into(),
        homepage: "https://example.org/lib".into(),
        license: "MIT".into(),
        dependencies: BTreeMap::new(),
        kinds: Default::default(),
        archive: Archive {
            url: format!("https://registry.rattlerack.test/releases/{name}/release/{version}/{DIGEST_A}.tar.gz"),
            sha256: DIGEST_A.into(),
            size_bytes: 4096,
        },
        source_repo: format!("https://github.com/alice/{name}"),
        source_commit: COMMIT_A.into(),
        source_path: format!("cans/{name}"),
        reviewed: true,
        supported_toolchains: vec!["0.1.0".into()],
        proof_report_sha256_by_toolchain: map(&[("0.1.0", DIGEST_B)]),
        proof_report_url_by_toolchain: map(&[("0.1.0", "https://registry.rattlerack.test/releases/hexbite/release/1.0.0/report.json")]),
        state: Status::Active,
        reason: None,
        published_at: ISSUED,
    }
}

fn sample_payload() -> Payload {
    Payload {
        registry_id: REGISTRY.into(),
        sequence: 1,
        issued_at: ISSUED,
        toolchains: vec![sample_toolchain()],
        cans: vec![sample_can("hexbite", "1.0.0")],
        owners: map(&[("hexbite", "octo-cat")]),
        previous_payload_sha256: None,
    }
}

fn canon(v: &Value) -> Vec<u8> {
    canonical(v).unwrap()
}

/// Parses a canonical document generically, applies `f`, and returns its canonical bytes, so
/// that a test can change one field of a valid document.
fn edit(doc: &[u8], f: impl FnOnce(&mut Value)) -> Vec<u8> {
    let mut v = parse(doc, Mode::Strict, 0).unwrap();
    f(&mut v);
    canon(&v)
}

/// The value at a dotted path of member names and array indexes, such as `toolchains.0.archive`.
fn at<'a>(mut v: &'a mut Value, path: &str) -> &'a mut Value {
    for step in path.split('.') {
        v = match v {
            Value::Array(a) => &mut a[step.parse::<usize>().unwrap()],
            Value::Object(members) => &mut members.iter_mut().find(|m| m.name == step).unwrap_or_else(|| panic!("no member {step}")).value,
            _ => panic!("{step} of a scalar"),
        };
    }
    v
}

fn members(v: &mut Value) -> &mut Vec<Member> {
    match v {
        Value::Object(members) => members,
        _ => panic!("not an object"),
    }
}

fn set(v: &mut Value, name: &str, to: Value) {
    let ms = members(v);
    match ms.iter_mut().find(|m| m.name == name) {
        Some(member) => member.value = to,
        None => ms.push(m(name, to)),
    }
}

fn want_field_error<T: std::fmt::Debug>(name: &str, got: Result<T, Error>, path: &str) {
    match got {
        Err(Error::Field(fe)) => assert_eq!(fe.path, path, "{name}: error at {:?} ({fe}), want {path:?}", fe.path),
        other => panic!("{name}: got {other:?}, want a field error at {path:?}"),
    }
}

#[test]
fn payload_valid_and_round_trips() {
    let doc = canon(&sample_payload().value());
    let p = Payload::parse(&doc).unwrap();
    assert_eq!(canon(&p.value()), doc);
    assert_eq!(p, sample_payload());
}

#[test]
fn payload_rejects() {
    let base = canon(&sample_payload().value());
    let cases: Vec<(&str, Box<dyn FnOnce(&mut Value)>, &str)> = vec![
        ("unknown payload field", Box::new(|v| set(v, "mirror", Value::str("x"))), "mirror"),
        ("sequence 0", Box::new(|v| set(v, "sequence", Value::int(0))), "sequence"),
        ("bad registry id", Box::new(|v| set(v, "registryId", Value::str(REGISTRY.to_uppercase()))), "registryId"),
        ("an expiry, which no catalog has", Box::new(|v| set(v, "expiresAt", Value::str(format_time(ISSUED)))), "expiresAt"),
        ("time with offset", Box::new(|v| set(v, "issuedAt", Value::str("2026-12-19T00:00:00+00:00"))), "issuedAt"),
        ("previous at sequence 1", Box::new(|v| set(v, "previousPayloadSha256", Value::str(DIGEST_A))), "previousPayloadSha256"),
        ("no previous after 1", Box::new(|v| set(v, "sequence", Value::int(2))), "previousPayloadSha256"),
        ("toolchain module version", Box::new(|v| set(at(v, "toolchains.0"), "toolchainModuleVersion", Value::str("0.2.0"))), "toolchains[0].toolchainModuleVersion"),
        ("toolchain target", Box::new(|v| set(at(v, "toolchains.0"), "target", Value::str("linux-arm64"))), "toolchains[0].target"),
        ("toolchain short commit", Box::new(|v| set(at(v, "toolchains.0"), "sourceCommit", Value::str("3237c149"))), "toolchains[0].sourceCommit"),
        (
            "toolchain archive too large",
            Box::new(|v| set(at(v, "toolchains.0.archive"), "sizeBytes", Value::int(MAX_TOOLCHAIN_ARCHIVE_BYTES + 1))),
            "toolchains[0].archive.sizeBytes",
        ),
        (
            "toolchain archive not release",
            Box::new(|v| set(at(v, "toolchains.0.archive"), "url", Value::str("https://example.org/toolchain.tar.gz"))),
            "toolchains[0].archive.url",
        ),
        ("toolchain http repo", Box::new(|v| set(at(v, "toolchains.0"), "sourceRepo", Value::str("http://github.com/x/y"))), "toolchains[0].sourceRepo"),
        ("toolchain status", Box::new(|v| set(at(v, "toolchains.0"), "status", Value::str("deleted"))), "toolchains[0].status"),
        ("toolchain notes too long", Box::new(|v| set(at(v, "toolchains.0"), "notes", Value::str("n".repeat(MAX_TOOLCHAIN_NOTES_BYTES + 1)))), "toolchains[0].notes"),
        ("toolchain unknown field", Box::new(|v| set(at(v, "toolchains.0"), "extra", Value::int(1))), "toolchains[0].extra"),
        ("can license", Box::new(|v| set(at(v, "cans.0"), "license", Value::str("GPL-3.0-only"))), "cans[0].license"),
        ("can description empty", Box::new(|v| set(at(v, "cans.0"), "description", Value::str(""))), "cans[0].description"),
        (
            "can archive too large",
            Box::new(|v| set(at(v, "cans.0.archive"), "sizeBytes", Value::int(MAX_CAN_ARCHIVE + 1))),
            "cans[0].archive.sizeBytes",
        ),
        ("can source path escapes", Box::new(|v| set(at(v, "cans.0"), "sourcePath", Value::str("../etc"))), "cans[0].sourcePath"),
        ("can no toolchains", Box::new(|v| set(at(v, "cans.0"), "supportedToolchains", Value::arr(vec![]))), "cans[0].supportedToolchains"),
        (
            "can report map mismatch",
            Box::new(|v| set(at(v, "cans.0"), "proofReportSha256ByToolchain", string_map(&map(&[("0.2.0", DIGEST_B)])))),
            "cans[0].proofReportSha256ByToolchain.0.2.0",
        ),
        ("yanked without reason", Box::new(|v| set(at(v, "cans.0"), "state", Value::str("yanked"))), "cans[0].reason"),
        ("active with reason", Box::new(|v| set(at(v, "cans.0"), "reason", Value::str("why"))), "cans[0].reason"),
        ("can owner login", Box::new(|v| set(at(v, "cans.0"), "owner", Value::str("-bad"))), "cans[0].owner"),
        (
            "can depends on itself",
            Box::new(|v| set(at(v, "cans.0"), "dependencies", string_map(&map(&[("hexbite", "1.0.0")])))),
            "cans[0].dependencies",
        ),
        ("owners missing can", Box::new(|v| set(v, "owners", string_map(&map(&[])))), "owners.hexbite"),
        (
            "owners extra can",
            Box::new(|v| set(v, "owners", string_map(&map(&[("hexbite", "octo-cat"), ("other", "octo-cat")])))),
            "owners.other",
        ),
        (
            "repeated toolchain",
            Box::new(|v| {
                let Value::Array(a) = at(v, "toolchains") else { panic!() };
                a.push(a[0].clone());
            }),
            "toolchains[1]",
        ),
        (
            "repeated release",
            Box::new(|v| {
                let Value::Array(a) = at(v, "cans") else { panic!() };
                a.push(a[0].clone());
            }),
            "cans[1]",
        ),
    ];
    for (name, f, path) in cases {
        want_field_error(name, Payload::parse(&edit(&base, f)), path);
    }
    // A payload whose bytes are not canonical is refused even when its content is valid.
    let mut spaced = b" ".to_vec();
    spaced.extend_from_slice(&base);
    assert!(Payload::parse(&spaced).is_err(), "non-canonical payload parsed");
}

#[test]
fn envelope_rejects() {
    let good = format!(r#"{{"schema":1,"keyId":"{DIGEST_A}","payload":"e30=","signature":"{}=="}}"#, "A".repeat(86));
    Envelope::parse(good.as_bytes()).expect("valid envelope");
    for (name, doc) in [
        ("unpadded payload", good.replacen(r#""e30=""#, r#""e30""#, 1)),
        ("url-safe base64", good.replacen(r#""e30=""#, r#""e3-_""#, 1)),
        ("short signature", good.replacen(&format!("{}==", "A".repeat(86)), &format!("{}==", "A".repeat(84)), 1)),
        ("uppercase key id", good.replacen(DIGEST_A, &DIGEST_A.to_uppercase(), 1)),
        ("extra field", good.replacen(r#""schema":1"#, r#""schema":1,"key":"x""#, 1)),
        ("non-canonical base64", good.replacen(r#""e30=""#, r#""e31=""#, 1)),
    ] {
        assert!(Envelope::parse(doc.as_bytes()).is_err(), "{name}: parsed");
    }
}

fn member(folder: &str, name: &str) -> LockedMember {
    LockedMember {
        folder: folder.into(),
        name: name.into(),
        manifest_sha256: DIGEST_A.into(),
        generated_module_sha256: DIGEST_A.into(),
        generated_build_sha256: DIGEST_B.into(),
    }
}

fn sample_lock() -> Lock {
    Lock {
        members: vec![member(".", "demo")],
        registry_id: REGISTRY.into(),
        catalog_sequence: 7,
        catalog_payload_sha256: DIGEST_B.into(),
        toolchain_id: "0.1.0".into(),
        toolchain_archive_sha256: DIGEST_A.into(),
        bazel_version: "9.3.1".into(),
        cans: vec![
            LockedCan { name: "buzztail".into(), version: "1.0.0".into(), archive_sha256: DIGEST_A.into(), dependencies: BTreeMap::new() },
            LockedCan { name: "hexbite".into(), version: "1.0.0".into(), archive_sha256: DIGEST_B.into(), dependencies: BTreeMap::new() },
        ],
        upstream_inputs_sha256: DIGEST_A.into(),
    }
}

#[test]
fn lock_valid_and_rejects() {
    let doc = canon(&sample_lock().value());
    let got = Lock::parse(&doc).unwrap();
    assert_eq!(canon(&got.value()), doc);
    let unsorted = edit(&doc, |v| {
        let Value::Array(a) = at(v, "cans") else { panic!() };
        a.swap(0, 1);
    });
    want_field_error("unsorted cans", Lock::parse(&unsorted), "cans[1]");
    // A workspace's lock has a member for each folder, in their order.
    let several = Lock { members: vec![member("crates/a", "a"), member("crates/b", "b")], ..sample_lock() };
    assert_eq!(Lock::parse(&canon(&several.value())).unwrap(), several);
    for (what, members, path) in [
        ("no member", vec![], "members"),
        ("unsorted members", vec![member("crates/b", "b"), member("crates/a", "a")], "members[1]"),
        ("a folder twice", vec![member("crates/a", "a"), member("crates/a", "b")], "members[1]"),
        ("a folder above the lock's", vec![member("../a", "a")], "members[0].folder"),
    ] {
        want_field_error(what, Lock::parse(&canon(&Lock { members, ..sample_lock() }.value())), path);
    }
    want_field_error("a toolchain under another name", Lock::parse(&edit(&doc, |v| set(v, "sdkId", Value::str("0.1.0")))), "sdkId");
    want_field_error("unknown can field", Lock::parse(&edit(&doc, |v| set(at(v, "cans.0"), "path", Value::str("/home/x")))), "cans[0].path");
}

#[test]
fn config_and_trust_state() {
    for c in [Config::default(), Config { default_toolchain: Some("0.1.0".into()) }] {
        let doc = canon(&c.value());
        assert_eq!(canon(&Config::parse(&doc).unwrap().value()), doc, "config round trip");
    }
    assert!(Config::parse(br#"{"schema":1,"defaultToolchain":"latest"}"#).is_err(), "config with a non-version default parsed");
    let ts = TrustState {
        registry_id: REGISTRY.into(),
        sequence: 3,
        payload_sha256: DIGEST_A.into(),
        envelope: Envelope { key_id: DIGEST_B.into(), payload: b"{}".to_vec(), signature: vec![0; 64] },
    };
    let doc = canon(&ts.value());
    assert_eq!(canon(&TrustState::parse(&doc).unwrap().value()), doc, "trust state round trip");
}

#[test]
fn parse_release_url_of_a_version_with_a_suffix() {
    let at = |version: &str, file: &str| format!("https://releases.example.test/wire/release/{version}/{file}");
    for (version, file) in [("0.1.0-preview.23", "can-wire-0.1.0-preview.23.tar.gz"), ("2.0.9%2Bzstd.1.5.5", "can-wire-2.0.9%2Bzstd.1.5.5.tar.gz")] {
        parse_release_url(&at(version, file)).unwrap_or_else(|e| panic!("{version}: {e}"));
    }
    assert_eq!(address_part("2.0.9+zstd.1.5.5"), "2.0.9%2Bzstd.1.5.5");
    // A server may take a plus sign that stands for itself for a space.
    for (version, file) in [("2.0.9+a", "x.tar.gz"), ("2.0.9", "x-2.0.9+a.tar.gz"), ("2.0.9%2ba", "x.tar.gz"), ("2.0.9-", "x.tar.gz"), ("2.0.9%2B", "x.tar.gz"), ("%2B2.0.9", "x.tar.gz")] {
        assert!(parse_release_url(&at(version, file)).is_err(), "{version}/{file}");
    }
}

#[test]
fn parse_release_url_cases() {
    for good in [
        "https://releases.example.org/rack/release/1.0.0/rack-1.0.0.tar.gz".to_string(),
        format!("https://releases.example.org/hexbite/nightly/0.1.12/{DIGEST_A}.tar.gz"),
        "https://example.org/lab/one/rattle-toolchain/release/0.1.0/toolchain_1.json".to_string(),
    ] {
        parse_release_url(&good).unwrap_or_else(|e| panic!("{good}: {e}"));
    }
    for bad in [
        "http://releases.example.org/rack/release/1.0.0/file",
        "https://releases.example.org:8443/rack/release/1.0.0/file",
        "https://user@releases.example.org/rack/release/1.0.0/file",
        "https://releases.example.org/rack/release/1.0.0/file?x=1",
        "https://releases.example.org/rack/release/1.0.0/file?",
        "https://releases.example.org/rack/release/1.0.0/file#frag",
        "https://releases.example.org/../rack/release/1.0.0/file",
        "https://releases.example.org/rack/release/1.0.0/..",
        "https://releases.example.org/rack/release/1.0.0/a%2Fb",
        "https://releases.example.org/rack/release/1.0.0/fi le",
        "https://releases.example.org/rack/release/1.0.0/",
        "https://releases.example.org//rack/release/1.0.0/file",
        "https://releases.example.org/rack/beta/1.0.0/file",
        "https://releases.example.org/rack/release/1.0/file",
        "https://releases.example.org/Rack/release/1.0.0/file",
        "https://releases.example.org/release/1.0.0/file",
        "https://github.com/owner/repo/releases/download/v1.0.0/file.tar.gz",
        "https:///rack/release/1.0.0/file",
        "",
    ] {
        assert!(parse_release_url(bad).is_err(), "{bad:?} parsed as a release URL");
    }
}

// A review names a reviewer who is not the submitter: the separate recorded review of S06 is never
// the author's own. It names the commit of the index that lists the version, whole.
#[test]
fn review_needs_an_independent_reviewer() {
    let review = |submitter: &str, commit: &str, reviewer: &str| {
        format!(r#"{{"indexCommit":"{commit}","name":"hexbite","reviewer":"{reviewer}","schema":1,"submitter":"{submitter}","version":"1.0.0"}}"#)
    };
    let commit = "6439b5810c2131cd0c5399f5dbbbc4973835e8ef";
    Review::parse(review("alice", commit, "carol").as_bytes()).expect("a review by a second person");
    for reviewer in ["alice", "ALICE"] {
        assert!(Review::parse(review("alice", commit, reviewer).as_bytes()).is_err(), "reviewer {reviewer}: accepted");
    }
    for bad in ["", "main", &commit[..12], &commit.to_uppercase()] {
        assert!(Review::parse(review("alice", bad, "carol").as_bytes()).is_err(), "index commit {bad:?}: accepted");
    }
}

// A review that nobody else gave says so with a null reviewer, never by leaving it out.
#[test]
fn review_without_a_reviewer_says_so() {
    let review = |members: &str| format!(r#"{{"indexCommit":"6439b5810c2131cd0c5399f5dbbbc4973835e8ef","name":"hexbite","schema":1,"submitter":"alice","version":"1.0.0"{members}}}"#);
    let r = Review::parse(review(r#","reviewer":null"#).as_bytes()).unwrap();
    assert_eq!(r.reviewer, None);
    assert_eq!(Review::parse(&canon(&r.value())).unwrap(), r);
    for bad in ["", r#","reviewer":"""#, r#","reviewer":null,"approval":"yes""#, r#","reviewer":null,"pullRequest":"https://github.com/o/r/pull/1""#] {
        assert!(Review::parse(review(bad).as_bytes()).is_err(), "accepted {bad}");
    }
}

// A release's record says that it is not reviewed, and nothing when it is, so there is one way to
// write each.
#[test]
fn a_record_says_only_that_a_release_is_not_reviewed() {
    let mut p = sample_payload();
    assert!(p.cans[0].reviewed && !String::from_utf8(canon(&p.value())).unwrap().contains("reviewed"));
    p.cans[0].reviewed = false;
    let data = String::from_utf8(canon(&p.value())).unwrap();
    assert!(data.contains(r#""reviewed":false"#) && !Payload::parse(data.as_bytes()).unwrap().cans[0].reviewed, "{data}");
    let err = Payload::parse(data.replace(r#""reviewed":false"#, r#""reviewed":true"#).as_bytes()).unwrap_err();
    assert_eq!(err.field().map(|f| f.path.as_str()), Some("cans[0].reviewed"), "{err}");
}

// Neither a release's record nor a locked can bounds how many dependencies it names.
#[test]
fn records_and_locks_name_any_number_of_dependencies() {
    let many: BTreeMap<String, String> = (0..200).map(|i| (format!("d{i}"), "1.0.0".to_string())).collect();
    let mut p = sample_payload();
    p.cans[0].dependencies = many.clone();
    assert_eq!(Payload::parse(&canon(&p.value())).unwrap().cans[0].dependencies, many);
    let mut l = sample_lock();
    l.cans[0].dependencies = many.clone();
    assert_eq!(Lock::parse(&canon(&l.value())).unwrap().cans[0].dependencies, many);
}
