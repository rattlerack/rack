//! rack's tests of search and info.

use std::collections::BTreeMap;

use rack_failure::Code;
use rack_schema::{Archive, PackageRecord, Payload, Status, Time};

use super::*;

fn release(name: &str, version: &str, description: &str, state: Status) -> PackageRecord {
    PackageRecord {
        name: name.into(),
        version: version.into(),
        owner: "alice".into(),
        description: description.into(),
        homepage: format!("https://example.test/{name}"),
        license: "MIT".into(),
        dependencies: BTreeMap::new(),
        archive: Archive { url: format!("https://registry.rattlerack.test/releases/{name}/release/{version}/{name}-{version}.tar.gz"), sha256: "a".repeat(64), size_bytes: 10 },
        source_commit: "b".repeat(40),
        source_path: format!("registry/submissions/{name}/{version}/source"),
        supported_sdks: vec!["0.1.0".into()],
        proof_report_sha256_by_sdk: BTreeMap::from([("0.1.0".into(), "c".repeat(64))]),
        proof_report_url_by_sdk: BTreeMap::from([("0.1.0".into(), format!("https://registry.rattlerack.test/releases/{name}/release/{version}/report.json"))]),
        state,
        reason: (state != Status::Active).then(|| "a reason".into()),
        published_at: rack_schema::parse_time("2026-12-19T00:00:00Z").unwrap(),
    }
}

fn payload(releases: Vec<PackageRecord>) -> Payload {
    let owners = releases.iter().map(|r| (r.name.clone(), format!("owner-of-{}", r.name.trim_start_matches("rt_")))).collect();
    Payload {
        registry_id: String::new(),
        sequence: 7,
        issued_at: Time::from_unix(0),
        expires_at: Time::from_unix(0),
        sdks: vec![],
        packages: releases,
        owners,
        previous_payload_sha256: None,
    }
}

#[test]
fn search_lists_newest_active() {
    let p = payload(vec![
        release("rt_hex", "1.0.9", "Hex encoding", Status::Active),
        release("rt_hex", "1.0.10", "Hex encoding and decoding", Status::Active),
        release("rt_hex", "1.1.0", "Hex, yanked", Status::Yanked),
        release("rt_crc32", "1.0.0", "CRC-32 checksum of HEX text", Status::Active),
        release("rt_packet", "1.0.0", "Framed packets", Status::Revoked),
    ]);
    let res = search(&p, "HeX").unwrap();
    let names: Vec<&str> = res.packages.iter().map(|h| h.name.as_str()).collect();
    assert_eq!(names, ["rt_crc32", "rt_hex"]);
    assert_eq!((res.packages[1].latest.as_str(), res.packages[1].description.as_str()), ("1.0.10", "Hex encoding and decoding"), "rt_hex's latest: want the newest active, by number");
    let all = search(&p, "").unwrap();
    assert!(all.packages.len() == 2 && all.catalog_sequence == 7, "an empty query lists {:?}; a package with no active release is not listed", all.packages);
    assert!(search(&p, "packet").unwrap().packages.is_empty(), "a revoked package is listed");
    assert_eq!(search(&p, "a\x01").unwrap_err().code, Code::InvalidArgument, "a control character");
}

#[test]
fn search_lists_at_most_100() {
    let releases = (0..120).map(|i| release(&format!("rt_p{i:03}"), "1.0.0", "package", Status::Active)).collect();
    let res = search(&payload(releases), "").unwrap();
    assert!(res.packages.len() == MAX_SEARCH_RESULTS && res.truncated && res.packages[99].name == "rt_p099", "{} listed, truncated {}", res.packages.len(), res.truncated);
}

#[test]
fn info_shows_a_release() {
    let p = payload(vec![
        release("rt_hex", "1.0.9", "Hex", Status::Active),
        release("rt_hex", "1.0.10", "Hex", Status::Active),
        release("rt_hex", "1.1.0", "Hex", Status::Yanked),
        release("rt_packet", "1.0.0", "Packets", Status::Revoked),
    ]);
    let res = info(&p, "rt_hex", None).unwrap();
    assert!(res.version == "1.0.10" && res.state == "active" && res.owner == "owner-of-hex" && res.publisher == "alice", "default release: {res:?}");
    assert!(res.versions.len() == 3 && res.versions[0].version == "1.1.0" && res.versions[0].state == "yanked", "versions: {:?}", res.versions);
    assert!(res.proof_reports.len() == 1 && res.proof_reports[0].sdk == "0.1.0" && !res.proof_scope.is_empty(), "proof reports: {:?}", res.proof_reports);
    let yanked = info(&p, "rt_hex", Some("1.1.0")).unwrap();
    assert!(yanked.state == "yanked" && yanked.reason.is_some(), "an exact historical record: {yanked:?}");
    for (name, version, code) in [
        ("rt_none", None, Code::Resolution),
        ("rt_hex", Some("9.9.9"), Code::Resolution),
        ("rt_packet", None, Code::Resolution),
        ("hex", None, Code::InvalidArgument),
        ("rt_hex", Some("1.0"), Code::InvalidArgument),
    ] {
        assert_eq!(info(&p, name, version).unwrap_err().code, code, "info {name} {version:?}");
    }
    assert_eq!(info(&p, "rt_packet", Some("1.0.0")).unwrap().state, "revoked", "a revoked release's record");
}
