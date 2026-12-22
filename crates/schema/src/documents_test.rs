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

fn sample_sdk() -> SdkRecord {
    SdkRecord {
        id: "0.1.0".into(),
        sdk_module_version: "0.1.0".into(),
        target: SDK_TARGET.into(),
        source_repo: "https://github.com/rattlerack/rattle".into(),
        source_commit: COMMIT_A.into(),
        patch_set_sha256: DIGEST_A.into(),
        deps_lock_sha256: DIGEST_A.into(),
        bazel_version: "9.3.1".into(),
        compiler_sha256: DIGEST_B.into(),
        archive: Archive {
            url: format!("https://registry.rattlerack.test/releases/rattlerack-sdk/release/0.1.0/sdk-{DIGEST_A}.tar.gz"),
            sha256: DIGEST_A.into(),
            size_bytes: 833398491,
        },
        status: Status::Active,
        created_at: ISSUED,
        proof_report_sha256: DIGEST_B.into(),
        notes: String::new(),
    }
}

fn sample_package(name: &str, version: &str) -> PackageRecord {
    PackageRecord {
        name: name.into(),
        version: version.into(),
        owner: "octo-cat".into(),
        description: "A test library".into(),
        homepage: "https://example.org/lib".into(),
        license: "MIT".into(),
        dependencies: BTreeMap::new(),
        archive: Archive {
            url: format!("https://registry.rattlerack.test/releases/{name}/release/{version}/{DIGEST_A}.tar.gz"),
            sha256: DIGEST_A.into(),
            size_bytes: 4096,
        },
        source_commit: COMMIT_A.into(),
        source_path: format!("packages/{name}"),
        supported_sdks: vec!["0.1.0".into()],
        proof_report_sha256_by_sdk: map(&[("0.1.0", DIGEST_B)]),
        proof_report_url_by_sdk: map(&[("0.1.0", "https://registry.rattlerack.test/releases/rt_hex/release/1.0.0/report.json")]),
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
        expires_at: ISSUED.add(CATALOG_LIFETIME),
        sdks: vec![sample_sdk()],
        packages: vec![sample_package("rt_hex", "1.0.0")],
        owners: map(&[("rt_hex", "octo-cat")]),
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

/// The value at a dotted path of member names and array indexes, such as `sdks.0.archive`.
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

fn remove(v: &mut Value, name: &str) {
    let ms = members(v);
    let i = ms.iter().position(|m| m.name == name).unwrap_or_else(|| panic!("no member {name}"));
    ms.remove(i);
}

fn want_field_error<T: std::fmt::Debug>(name: &str, got: Result<T, Error>, path: &str) {
    match got {
        Err(Error::Field(fe)) => assert_eq!(fe.path, path, "{name}: error at {:?} ({fe}), want {path:?}", fe.path),
        other => panic!("{name}: got {other:?}, want a field error at {path:?}"),
    }
}

const MANIFEST: &[u8] = br#"{"schema":1,"name":"demo","kind":"bin","version":"0.1.0","sdk":"0.1.0","dependencies":{"rt_packet":"1.0.0"}}"#;

#[test]
fn manifest_valid_and_round_trips() {
    let m = Manifest::parse(MANIFEST).unwrap();
    assert_eq!((m.name.as_str(), m.kind.as_str(), m.dependencies["rt_packet"].as_str()), ("demo", "bin", "1.0.0"));
    assert_eq!(canon(&m.value()), canonical_bytes(MANIFEST, Mode::Strict, 0).unwrap());
}

#[test]
fn manifest_rejects() {
    let cases: Vec<(&str, Box<dyn FnOnce(&mut Value)>, &str)> = vec![
        ("unknown field", Box::new(|v| set(v, "registry", Value::str("x"))), "registry"),
        ("missing field", Box::new(|v| remove(v, "sdk")), "sdk"),
        ("schema 2", Box::new(|v| set(v, "schema", Value::int(2))), "schema"),
        ("reserved name", Box::new(|v| set(v, "name", Value::str("rattle"))), "name"),
        ("bad name", Box::new(|v| set(v, "name", Value::str("Demo"))), "name"),
        ("name is a dependency", Box::new(|v| set(v, "name", Value::str("rt_packet"))), "name"),
        ("bad kind", Box::new(|v| set(v, "kind", Value::str("app"))), "kind"),
        ("leading zero version", Box::new(|v| set(v, "version", Value::str("01.0.0"))), "version"),
        ("prerelease version", Box::new(|v| set(v, "version", Value::str("1.0.0-rc1"))), "version"),
        ("dependency outside rt_", Box::new(|v| set(v, "dependencies", string_map(&map(&[("hex", "1.0.0")])))), "dependencies.hex"),
        ("dependency version", Box::new(|v| set(v, "dependencies", string_map(&map(&[("rt_hex", "1.0")])))), "dependencies.rt_hex"),
        ("dependency as number", Box::new(|v| set(v, "dependencies", Value::obj(vec![m("rt_hex", Value::int(1))]))), "dependencies.rt_hex"),
    ];
    for (name, f, path) in cases {
        want_field_error(name, Manifest::parse(&edit(MANIFEST, f)), path);
    }
    let many: BTreeMap<String, String> = (0..=MAX_DIRECT_DEPS).map(|i| (format!("rt_d{}", "x".repeat(i)), "1.0.0".to_string())).collect();
    want_field_error("33 dependencies", Manifest::parse(&edit(MANIFEST, |v| set(v, "dependencies", string_map(&many)))), "dependencies");

    for (name, raw) in [
        ("duplicate key", r#"{"schema":1,"schema":1,"name":"demo","kind":"bin","version":"0.1.0","sdk":"0.1.0","dependencies":{}}"#),
        ("float schema", r#"{"schema":1.0,"name":"demo","kind":"bin","version":"0.1.0","sdk":"0.1.0","dependencies":{}}"#),
        ("not an object", "[]"),
    ] {
        assert!(Manifest::parse(raw.as_bytes()).is_err(), "{name}: parsed");
    }
    assert!(matches!(Manifest::parse(" ".repeat(MAX_MANIFEST_BYTES + 1).as_bytes()), Err(Error::TooLarge { .. })), "oversize manifest");
}

// The manifest fuzz target's seeds: a manifest either fails or writes back as one that parses to the same
// canonical bytes.
#[test]
fn manifest_seeds_round_trip() {
    for seed in [MANIFEST, br#"{"schema":1,"name":"rattle","kind":"lib","version":"1.0.0","sdk":"0.1.0","dependencies":{}}"#] {
        let Ok(m) = Manifest::parse(seed) else { continue };
        let out = canon(&m.value());
        let again = Manifest::parse(&out).expect("a written manifest parses");
        assert_eq!(canon(&again.value()), out);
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
        ("expiry not 14 days", Box::new(|v| set(v, "expiresAt", Value::str(format_time(ISSUED.add(CATALOG_LIFETIME + 1))))), "expiresAt"),
        ("time with offset", Box::new(|v| set(v, "issuedAt", Value::str("2026-12-19T00:00:00+00:00"))), "issuedAt"),
        ("previous at sequence 1", Box::new(|v| set(v, "previousPayloadSha256", Value::str(DIGEST_A))), "previousPayloadSha256"),
        ("no previous after 1", Box::new(|v| set(v, "sequence", Value::int(2))), "previousPayloadSha256"),
        ("sdk module version", Box::new(|v| set(at(v, "sdks.0"), "sdkModuleVersion", Value::str("0.2.0"))), "sdks[0].sdkModuleVersion"),
        ("sdk target", Box::new(|v| set(at(v, "sdks.0"), "target", Value::str("linux-arm64"))), "sdks[0].target"),
        ("sdk short commit", Box::new(|v| set(at(v, "sdks.0"), "sourceCommit", Value::str("3237c149"))), "sdks[0].sourceCommit"),
        (
            "sdk archive too large",
            Box::new(|v| set(at(v, "sdks.0.archive"), "sizeBytes", Value::int(MAX_SDK_ARCHIVE_BYTES + 1))),
            "sdks[0].archive.sizeBytes",
        ),
        (
            "sdk archive not release",
            Box::new(|v| set(at(v, "sdks.0.archive"), "url", Value::str("https://example.org/sdk.tar.gz"))),
            "sdks[0].archive.url",
        ),
        ("sdk http repo", Box::new(|v| set(at(v, "sdks.0"), "sourceRepo", Value::str("http://github.com/x/y"))), "sdks[0].sourceRepo"),
        ("sdk status", Box::new(|v| set(at(v, "sdks.0"), "status", Value::str("deleted"))), "sdks[0].status"),
        ("sdk notes too long", Box::new(|v| set(at(v, "sdks.0"), "notes", Value::str("n".repeat(MAX_SDK_NOTES_BYTES + 1)))), "sdks[0].notes"),
        ("sdk unknown field", Box::new(|v| set(at(v, "sdks.0"), "extra", Value::int(1))), "sdks[0].extra"),
        ("package license", Box::new(|v| set(at(v, "packages.0"), "license", Value::str("GPL-3.0-only"))), "packages[0].license"),
        ("package description empty", Box::new(|v| set(at(v, "packages.0"), "description", Value::str(""))), "packages[0].description"),
        (
            "package archive too large",
            Box::new(|v| set(at(v, "packages.0.archive"), "sizeBytes", Value::int(MAX_PACKAGE_ARCHIVE + 1))),
            "packages[0].archive.sizeBytes",
        ),
        ("package source path escapes", Box::new(|v| set(at(v, "packages.0"), "sourcePath", Value::str("../etc"))), "packages[0].sourcePath"),
        ("package no sdks", Box::new(|v| set(at(v, "packages.0"), "supportedSdks", Value::arr(vec![]))), "packages[0].supportedSdks"),
        (
            "package report map mismatch",
            Box::new(|v| set(at(v, "packages.0"), "proofReportSha256BySdk", string_map(&map(&[("0.2.0", DIGEST_B)])))),
            "packages[0].proofReportSha256BySdk.0.2.0",
        ),
        ("yanked without reason", Box::new(|v| set(at(v, "packages.0"), "state", Value::str("yanked"))), "packages[0].reason"),
        ("active with reason", Box::new(|v| set(at(v, "packages.0"), "reason", Value::str("why"))), "packages[0].reason"),
        ("package owner login", Box::new(|v| set(at(v, "packages.0"), "owner", Value::str("-bad"))), "packages[0].owner"),
        (
            "package depends on itself",
            Box::new(|v| set(at(v, "packages.0"), "dependencies", string_map(&map(&[("rt_hex", "1.0.0")])))),
            "packages[0].dependencies",
        ),
        ("owners missing package", Box::new(|v| set(v, "owners", string_map(&map(&[])))), "owners.rt_hex"),
        (
            "owners extra package",
            Box::new(|v| set(v, "owners", string_map(&map(&[("rt_hex", "octo-cat"), ("rt_other", "octo-cat")])))),
            "owners.rt_other",
        ),
        (
            "repeated sdk",
            Box::new(|v| {
                let Value::Array(a) = at(v, "sdks") else { panic!() };
                a.push(a[0].clone());
            }),
            "sdks[1]",
        ),
        (
            "repeated release",
            Box::new(|v| {
                let Value::Array(a) = at(v, "packages") else { panic!() };
                a.push(a[0].clone());
            }),
            "packages[1]",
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

#[test]
fn lock_valid_and_rejects() {
    let l = Lock {
        manifest_sha256: DIGEST_A.into(),
        registry_id: REGISTRY.into(),
        catalog_sequence: 7,
        catalog_payload_sha256: DIGEST_B.into(),
        sdk_id: "0.1.0".into(),
        sdk_archive_sha256: DIGEST_A.into(),
        bazel_version: "9.3.1".into(),
        packages: vec![
            LockedPackage { name: "rt_crc32".into(), version: "1.0.0".into(), archive_sha256: DIGEST_A.into(), dependencies: BTreeMap::new() },
            LockedPackage { name: "rt_hex".into(), version: "1.0.0".into(), archive_sha256: DIGEST_B.into(), dependencies: BTreeMap::new() },
        ],
        upstream_inputs_sha256: DIGEST_A.into(),
        generated_module_sha256: DIGEST_A.into(),
        generated_build_sha256: DIGEST_B.into(),
    };
    let doc = canon(&l.value());
    let got = Lock::parse(&doc).unwrap();
    assert_eq!(canon(&got.value()), doc);
    let unsorted = edit(&doc, |v| {
        let Value::Array(a) = at(v, "packages") else { panic!() };
        a.swap(0, 1);
    });
    want_field_error("unsorted packages", Lock::parse(&unsorted), "packages[1]");
    want_field_error("unknown package field", Lock::parse(&edit(&doc, |v| set(at(v, "packages.0"), "path", Value::str("/home/x")))), "packages[0].path");
}

#[test]
fn config_and_trust_state() {
    for c in [Config::default(), Config { default_sdk: Some("0.1.0".into()) }] {
        let doc = canon(&c.value());
        assert_eq!(canon(&Config::parse(&doc).unwrap().value()), doc, "config round trip");
    }
    assert!(Config::parse(br#"{"schema":1,"defaultSdk":"latest"}"#).is_err(), "config with a non-version default parsed");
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
fn parse_release_url_cases() {
    for good in [
        "https://releases.example.org/rack/release/1.0.0/rack-1.0.0.tar.gz".to_string(),
        format!("https://releases.example.org/rt_hex/nightly/0.1.12/{DIGEST_A}.tar.gz"),
        "https://example.org/lab/one/rattlerack-sdk/release/0.1.0/sdk_1.json".to_string(),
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

// A review names a reviewer who is neither the maintainer nor the submitter: the separate
// recorded review of S06 is never the author's own.
#[test]
fn review_needs_an_independent_reviewer() {
    let review = |submitter: &str, maintainer: &str, reviewer: &str| {
        format!(
            r#"{{"maintainer":"{maintainer}","name":"rt_hex","pullRequest":"https://github.com/o/r/pull/1","reviewer":"{reviewer}","schema":1,"submitter":"{submitter}","version":"1.0.0"}}"#
        )
    };
    Review::parse(review("alice", "bob", "carol").as_bytes()).expect("a review by a third person");
    Review::parse(review("alice", "alice", "carol").as_bytes()).expect("a maintainer publishing their own library, with an independent reviewer");
    for (s, mt, r) in [("alice", "bob", "alice"), ("alice", "bob", "ALICE"), ("alice", "bob", "bob"), ("alice", "bob", "Bob")] {
        assert!(Review::parse(review(s, mt, r).as_bytes()).is_err(), "submitter {s}, maintainer {mt}, reviewer {r}: accepted");
    }
}
