//! rack's tests of search and info.

use std::collections::BTreeMap;

use rack_failure::Code;
use rack_schema::{Archive, CanRecord, Payload, Status, Time};

use super::*;

fn release(name: &str, version: &str, description: &str, state: Status) -> CanRecord {
    CanRecord {
        name: name.into(),
        version: version.into(),
        owner: "alice".into(),
        description: description.into(),
        homepage: format!("https://example.test/{name}"),
        license: "MIT".into(),
        dependencies: BTreeMap::new(),
        kinds: Default::default(),
        archive: Archive { url: format!("https://registry.rattlerack.test/releases/{name}/release/{version}/{name}-{version}.tar.gz"), sha256: "a".repeat(64), size_bytes: 10 },
        source_repo: format!("https://github.com/alice/{name}"),
        source_commit: "b".repeat(40),
        source_path: ".".into(),
        reviewed: true,
        supported_toolchains: vec!["0.1.0".into()],
        proof_report_sha256_by_toolchain: BTreeMap::from([("0.1.0".into(), "c".repeat(64))]),
        proof_report_url_by_toolchain: BTreeMap::from([("0.1.0".into(), format!("https://registry.rattlerack.test/releases/{name}/release/{version}/report.json"))]),
        state,
        reason: (state != Status::Active).then(|| "a reason".into()),
        published_at: rack_schema::parse_time("2026-12-19T00:00:00Z").unwrap(),
    }
}

fn payload(releases: Vec<CanRecord>) -> Payload {
    let owners = releases.iter().map(|r| (r.name.clone(), format!("owner-of-{}", r.name))).collect();
    Payload {
        registry_id: String::new(),
        sequence: 7,
        issued_at: Time::from_unix(0),
        toolchains: vec![],
        cans: releases,
        owners,
        previous_payload_sha256: None,
    }
}

#[test]
fn search_lists_newest_active() {
    let p = payload(vec![
        release("hexbite", "1.0.9", "Hex encoding", Status::Active),
        release("hexbite", "1.0.10", "Hex encoding and decoding", Status::Active),
        release("hexbite", "1.1.0", "Hex, yanked", Status::Yanked),
        release("buzztail", "1.0.0", "CRC-32 checksum of HEX text", Status::Active),
        release("tincan", "1.0.0", "Framed packets", Status::Revoked),
    ]);
    let res = search(&p, "HeX").unwrap();
    let names: Vec<&str> = res.cans.iter().map(|h| h.name.as_str()).collect();
    assert_eq!(names, ["hexbite", "buzztail"], "the one with the word in its name is first");
    assert_eq!((res.cans[0].latest.as_str(), res.cans[0].description.as_str()), ("1.0.10", "Hex encoding and decoding"), "hexbite's latest: want the newest active, by number");
    // A can's name need not say what it does: its description does, and is searched too.
    let coils = payload(vec![release("coil", "1.0.0", "Base64 text of bytes", Status::Active)]);
    assert_eq!(search(&coils, "base64").unwrap().cans[0].name, "coil");
    let all = search(&p, "").unwrap();
    assert!(all.cans.len() == 2 && all.catalog_sequence == 7, "an empty query lists {:?}; a can with no active release is not listed", all.cans);
    assert!(search(&p, "packet").unwrap().cans.is_empty(), "a revoked can is listed");
    assert_eq!(search(&p, "a\x01").unwrap_err().code, Code::InvalidArgument, "a control character");
}

#[test]
fn search_lists_at_most_100() {
    let releases = (0..120).map(|i| release(&format!("p{i:03}"), "1.0.0", "can", Status::Active)).collect();
    let res = search(&payload(releases), "").unwrap();
    assert!(res.cans.len() == MAX_SEARCH_RESULTS && res.truncated && res.cans[99].name == "p099", "{} listed, truncated {}", res.cans.len(), res.truncated);
}

/// `registry/search/cases.json`, which the site's search is tested on too.
#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct Cases {
    /// The cans of the registry on 29 December 2026, with their descriptions.
    crates: BTreeMap<String, String>,
    /// What people typed that day, and what it finds, in order.
    words: BTreeMap<String, Vec<String>>,
    rules: Vec<Rule>,
}

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct Rule {
    says: String,
    crates: Option<BTreeMap<String, String>>,
    finds: BTreeMap<String, Vec<String>>,
}

fn cases() -> Cases {
    serde_json::from_str(include_str!("../../../registry/search/cases.json")).unwrap()
}

fn wrong(crates: &BTreeMap<String, String>, finds: &BTreeMap<String, Vec<String>>) -> Vec<String> {
    let p = payload(crates.iter().map(|(name, description)| release(name, "1.0.0", description, Status::Active)).collect());
    let found = |query: &str| search(&p, query).unwrap().cans.into_iter().map(|h| h.name).collect::<Vec<_>>();
    finds.iter().filter(|(query, want)| found(query) != **want).map(|(query, want)| format!("{query:?} finds {:?}, not {want:?}", found(query))).collect()
}

#[test]
fn plain_words_find_their_can() {
    let c = cases();
    assert_eq!(c.words.len(), 61);
    assert_eq!(wrong(&c.crates, &c.words), Vec::<String>::new());
    let none: Vec<&String> = c.words.iter().filter(|(_, finds)| finds.is_empty()).map(|(query, _)| query).collect();
    assert_eq!(none, ["utf-8"], "what no can does");
}

#[test]
fn search_keeps_each_of_its_rules() {
    let c = cases();
    for r in &c.rules {
        assert_eq!(wrong(r.crates.as_ref().unwrap_or(&c.crates), &r.finds), Vec::<String>::new(), "{}", r.says);
    }
}

#[test]
fn info_shows_a_release() {
    let p = payload(vec![
        release("hexbite", "1.0.9", "Hex", Status::Active),
        release("hexbite", "1.0.10", "Hex", Status::Active),
        release("hexbite", "1.1.0", "Hex", Status::Yanked),
        release("tincan", "1.0.0", "Packets", Status::Revoked),
    ]);
    let res = info(&p, "hexbite", None).unwrap();
    assert!(res.version == "1.0.10" && res.state == "active" && res.owner == "owner-of-hexbite" && res.publisher == "alice", "default release: {res:?}");
    assert!(res.versions.len() == 3 && res.versions[0].version == "1.1.0" && res.versions[0].state == "yanked", "versions: {:?}", res.versions);
    assert!(res.proof_reports.len() == 1 && res.proof_reports[0].toolchain == "0.1.0" && !res.proof_scope.is_empty(), "proof reports: {:?}", res.proof_reports);
    let yanked = info(&p, "hexbite", Some("1.1.0")).unwrap();
    assert!(yanked.state == "yanked" && yanked.reason.is_some(), "an exact historical record: {yanked:?}");
    for (name, version, code) in [
        ("none", None, Code::Resolution),
        ("hexbite", Some("9.9.9"), Code::Resolution),
        ("tincan", None, Code::Resolution),
        ("hex-bite", None, Code::InvalidArgument),
        ("hexbite", Some("1.0"), Code::InvalidArgument),
    ] {
        assert_eq!(info(&p, name, version).unwrap_err().code, code, "info {name} {version:?}");
    }
    assert_eq!(info(&p, "tincan", Some("1.0.0")).unwrap().state, "revoked", "a revoked release's record");
}

// Each is what `cargo add` of cargo 1.100.1 takes with these versions in the registry.
#[test]
fn the_newest_is_no_pre_release_where_there_is_another() {
    for (versions, newest) in [
        (&["1.0.0", "1.1.0-rc.1"][..], "1.0.0"),
        (&["0.1.0-preview.9", "0.1.0-preview.23"], "0.1.0-preview.23"),
        (&["0.1.0", "0.1.0-preview.23"], "0.1.0"),
        (&["2.0.9+zstd.1.5.5", "2.0.8"], "2.0.9+zstd.1.5.5"),
    ] {
        let p = payload(versions.iter().map(|v| release("wire", v, "Frames", Status::Active)).collect());
        assert_eq!(search(&p, "").unwrap().cans[0].latest, newest, "{versions:?}");
        assert_eq!(info(&p, "wire", None).unwrap().version, newest, "{versions:?}");
    }
    // Once the release is yanked, the pre-release is what there is.
    let p = payload(vec![release("wire", "1.0.0", "Frames", Status::Yanked), release("wire", "1.1.0-rc.1", "Frames", Status::Active)]);
    assert_eq!(search(&p, "").unwrap().cans[0].latest, "1.1.0-rc.1");
    let p = payload(vec![release("wire", "0.1.0-preview.9", "Frames", Status::Active), release("wire", "0.1.0", "Frames", Status::Active), release("wire", "0.1.0-preview.23", "Frames", Status::Active)]);
    let shown = info(&p, "wire", Some("0.1.0-preview.9")).unwrap();
    assert_eq!(shown.versions.iter().map(|v| v.version.as_str()).collect::<Vec<_>>(), ["0.1.0", "0.1.0-preview.23", "0.1.0-preview.9"]);
    let p = payload(vec![release("wire", "2.0.9+zstd.1.5.5", "Frames", Status::Active)]);
    assert_eq!(info(&p, "wire", Some("2.0.9")).unwrap().version, "2.0.9+zstd.1.5.5");
    let e = info(&p, "wire", Some("2.0")).unwrap_err();
    assert!(e.code == Code::InvalidArgument && e.to_string().contains("\"2.0\" is not a version: its patch version is missing"), "{e}");
}
