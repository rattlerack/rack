//! The seed libraries and their submissions (testdata/documents/registry).

use std::path::PathBuf;

use rack_schema::{SdkBazel, SdkManifest, SdkTools, Submission};

use crate::fixture_test::deps;
use crate::*;

fn registry() -> PathBuf {
    PathBuf::from(concat!(env!("CARGO_MANIFEST_DIR"), "/../../testdata/documents/registry"))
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

const SEEDS: [&str; 3] = ["rt_crc32", "rt_hex", "rt_packet"];

// The seed libraries are packages the publication policy accepts for SDK 0.1.0, each packs to
// the same bytes every time, and rt_packet depends on rt_hex and rt_crc32 1.0.0 (F16).
#[test]
fn test_seeds_are_publishable_packages() {
    let want = [("rt_crc32", deps(&[])), ("rt_hex", deps(&[])), ("rt_packet", deps(&[("rt_crc32", "1.0.0"), ("rt_hex", "1.0.0")]))];
    for (name, deps) in want {
        let tree = read_project(&registry().join("seeds").join(name)).unwrap();
        let pkg = check_package(&tree, &sdk_010()).unwrap_or_else(|e| panic!("{name}: {e}"));
        let m = &pkg.manifest;
        assert!(m.name == name && m.version == "1.0.0" && m.kind == "lib" && m.dependencies == deps, "{name}: rack.json is {m:?}");
        assert_eq!(pkg.metadata.license, "Apache-2.0", "{name}");
        let first = pack(&m.name, &m.version, &tree).unwrap();
        let again = pack(&m.name, &m.version, &tree).unwrap();
        assert!(first == again, "{name} packs to other bytes the second time");
    }
}

// Each seed's committed submission is the one rack package prepare makes from the seed: the same
// files in source/, and a submission.json that names that archive, manifest, metadata and those
// files for SDK 0.1.0. Only its lock digest is the author's own. Its archive digest and size are
// those of the archive rack packs, so a change to a byte of it is seen here.
#[test]
fn test_seed_submissions_are_the_seeds() {
    for name in SEEDS {
        let seed = read_project(&registry().join("seeds").join(name)).unwrap();
        let dir = registry().join("submissions").join(name).join("1.0.0");
        let source = read_dir(&dir.join(SOURCE_DIR), &|_| false).unwrap();
        assert!(file_hashes(&source) == file_hashes(&seed), "{name}: the submission's source/ is not the seed");
        let sub = Submission::parse(&std::fs::read(dir.join(SUBMISSION_FILE)).unwrap()).unwrap();
        let pkg = check_package(&seed, &sdk_010()).unwrap();
        let archive = pack(name, "1.0.0", &seed).unwrap();
        assert_eq!(sub.archive_sha256, rack_project::sha256(&archive), "{name}: the archive is not the recorded one");
        assert_eq!(sub.size_bytes, archive.len() as i64, "{name}");
        assert!(
            sub.name == name
                && sub.version == "1.0.0"
                && sub.sdk_id == "0.1.0"
                && sub.manifest_sha256 == rack_project::manifest_sha256(&pkg.manifest).unwrap()
                && sub.author_metadata == pkg.metadata
                && sub.source_file_hashes == file_hashes(&seed),
            "{name}: submission.json does not describe the seed: {sub:?}"
        );
    }
}
