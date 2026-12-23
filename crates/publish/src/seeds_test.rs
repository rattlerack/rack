//! The seed cans (registry/seeds).

use std::path::PathBuf;

use rack_schema::{SdkBazel, SdkManifest, SdkTools};

use crate::fixture_test::deps;
use crate::*;

fn registry() -> PathBuf {
    PathBuf::from(concat!(env!("CARGO_MANIFEST_DIR"), "/../../registry"))
}

/// What generation reads of SDK 0.1.0.
fn sdk_010() -> SdkManifest {
    SdkManifest {
        id: "0.1.0".into(),
        sdk_module_version: "0.1.0".into(),
        target: String::new(),
        source_repo: String::new(),
        source_commit: String::new(),
        patch_set_sha256: String::new(),
        deps_lock_sha256: String::new(),
        bazel_version: String::new(),
        compiler_sha256: String::new(),
        proof_report_sha256: String::new(),
        tools: SdkTools { bazel: String::new(), rattle: String::new(), antt: String::new() },
        bazel: SdkBazel { module: "rattle".into(), registry: String::new(), distdir: String::new(), build_flags: vec![] },
        proof_report: String::new(),
        sbom: String::new(),
    }
}

// The seed cans are cans the publication policy accepts for SDK 0.1.0, each packs to
// the same bytes every time, and tincan depends on hexbite and buzztail 1.0.0 (F16).
#[test]
fn test_seeds_are_publishable_cans() {
    let want = [("buzztail", deps(&[])), ("hexbite", deps(&[])), ("tincan", deps(&[("buzztail", "1.0.0"), ("hexbite", "1.0.0")]))];
    for (name, deps) in want {
        let tree = read_project(&registry().join("seeds").join(name)).unwrap();
        let can = check_can(&tree, &sdk_010()).unwrap_or_else(|e| panic!("{name}: {e}"));
        let m = &can.manifest;
        assert!(m.name == name && m.version == "1.0.0" && m.kind == "lib" && m.dependencies == deps, "{name}: rack.toml is {m:?}");
        assert_eq!(can.metadata.license, "Apache-2.0", "{name}");
        let first = pack(&m.name, &m.version, &tree).unwrap();
        let again = pack(&m.name, &m.version, &tree).unwrap();
        assert!(first == again, "{name} packs to other bytes the second time");
    }
}

// The archive of each seed is the one recorded here, so a change to a byte of what rack packs is
// seen: every digest an index names would no longer be that of its source.
#[test]
fn test_seeds_pack_to_the_recorded_archives() {
    for (name, digest, size) in [
        ("buzztail", "1423bf03f0c4e3d5abdac0af515c54cf75ad9e814496c23039b6400926e8f990", 7196),
        ("hexbite", "77d3fb81eb4129f81e7823781ad2998f90e1611723268c2da8a447fa722607bd", 8557),
        ("tincan", "83cc6dc9691f1e980a1e3a21b19a64944d1a7eee2ee6ce9f4faf79531a224717", 10341),
    ] {
        let archive = pack(name, "1.0.0", &read_project(&registry().join("seeds").join(name)).unwrap()).unwrap();
        assert_eq!((rack_project::sha256(&archive).as_str(), archive.len()), (digest, size), "{name}");
    }
}
