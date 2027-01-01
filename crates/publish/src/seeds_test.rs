//! The seed cans (registry/seeds).

use std::path::PathBuf;

use rack_schema::{ToolchainBazel, ToolchainManifest, ToolchainTools};

use crate::fixture_test::deps;
use crate::*;

fn registry() -> PathBuf {
    PathBuf::from(concat!(env!("CARGO_MANIFEST_DIR"), "/../../registry"))
}

/// A seed's files. Each is published from a repository of its own, so what covers rack's is not its own.
fn seed(name: &str) -> Tree {
    read_dir(&registry().join("seeds").join(name), &|rel| !in_can(rel)).unwrap()
}

/// What generation reads of toolchain 0.1.0.
fn toolchain_010() -> ToolchainManifest {
    ToolchainManifest {
        id: "0.1.0".into(),
        toolchain_module_version: "0.1.0".into(),
        target: String::new(),
        source_repo: String::new(),
        source_commit: String::new(),
        patch_set_sha256: String::new(),
        deps_lock_sha256: String::new(),
        bazel_version: String::new(),
        compiler_sha256: String::new(),
        proof_report_sha256: String::new(),
        tools: ToolchainTools { bazel: String::new(), rattle: String::new(), antt: String::new() },
        bazel: ToolchainBazel { module: "rattle".into(), registry: String::new(), distdir: String::new(), build_flags: vec![] },
        proof_report: String::new(),
        sbom: String::new(),
    }
}

// The seed cans are cans the publication policy accepts for toolchain 0.1.0, each packs to
// the same bytes every time, and tincan depends on hexbite and buzztail 1.0.0 (F16).
#[test]
fn test_seeds_are_publishable_cans() {
    let want = [("buzztail", deps(&[])), ("hexbite", deps(&[])), ("tincan", deps(&[("buzztail", "1.0.0"), ("hexbite", "1.0.0")]))];
    for (name, deps) in want {
        let tree = seed(name);
        let can = check_can(&tree, &toolchain_010()).unwrap_or_else(|e| panic!("{name}: {e}"));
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
        ("buzztail", "dc16c6fe4d6685068834c40167c1bed8aa43ecff59ae5dee31e71717c7705da6", 7186),
        ("hexbite", "b28a2d6e75dd94b7fffc7cbecec4628a690f6d3e81069ec1b26addbcb5232310", 8547),
        ("tincan", "686c769c5c96646a29ab68552a5c641ced23bf6095e5f97ed520fd54d67d40d5", 10336),
    ] {
        let archive = pack(name, "1.0.0", &seed(name)).unwrap();
        assert_eq!((rack_project::sha256(&archive).as_str(), archive.len()), (digest, size), "{name}");
    }
}
