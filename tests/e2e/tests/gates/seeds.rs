//! The seed cans' gate on the real toolchain (F16, T06, T07), through the CLI. A maintainer's
//! registry, signed with the test key and served as the fixture origin, starts with the toolchain; each
//! seed can of registry/seeds is committed in a repository of its own, locked and prepared by its
//! author, listed in an index of cans, reviewed (by test identities), built with every proof checked and its tests run, uploaded,
//! published and served in a new signed snapshot. A can whose proof is false is refused by the
//! checked build and never catalogued. The example of examples/demo then adds tincan, locks the
//! graph, is tested, built, run and verified, and prints exactly "Rattle".

use std::fs;
use std::path::Path;
use std::process::Command;

use rack_e2e::*;
use rack_project::{BUILD_FILE, INITIAL_VERSION, MANIFEST_FILE, MODULE_FILE};
use rack_publish::{compare_with_commit, prepare, read_project, source_of};
use rack_registrytest::Outcome;

use crate::publication::{Registry, commit_project};

/// The order the seed cans are published in: each after the cans it depends on.
const SEEDS: [&str; 3] = ["buzztail", "hexbite", "tincan"];

pub fn seeds_and_the_example() -> Outcome {
    let (rack, archive) = real_toolchain()?;
    let origin = public_origin()?;
    let manifest = manifest_of(&archive);
    let toolchain = publish_toolchain(&origin, &manifest, &archive, a_minute_ago().add(-60 * 60));
    let site = Site::new("e2e-seeds", &origin);
    let a = site.place("a");
    let work = a.work();

    // The maintainer's registry, with the toolchain in snapshot 1.
    let mut registry = Registry::start(&rack, &site, &a, &toolchain);
    registry.deploy(&a, &origin, 1);
    a.rack(&rack, 0, &["toolchain", "install", &manifest.id]);
    a.rack(&rack, 0, &["toolchain", "default", &manifest.id]);

    for (i, name) in SEEDS.into_iter().enumerate() {
        // The author: a copy of the seed, with the toolchain under test selected, locked, committed and prepared.
        copy_into(&[repository().join("registry/seeds").join(name)], &work.join("seeds"));
        let lib = work.join("seeds").join(name);
        a.cli(&rack, &lib, 0, &["toolchain", "use", &manifest.id]);
        a.cli(&rack, &lib, 0, &["lock"]);
        commit_project(&lib);
        let p = a.cli(&rack, &lib, 0, &["can", "prepare", "--out", work.join(format!("{name}-prepared")).to_str().unwrap()]);

        // The maintainer: the version listed, reviewed, built and published.
        let listed = registry.list(&a, &lib, "1.0.0", &fs::read_to_string(text(&p["versionPath"])).unwrap());
        let out = site.path().join(format!("{name}-build"));
        let b = registry.build(&a, &listed, &manifest.id, &out, text(&p["sha256"]));
        registry.publish(&a, &origin, &listed, &manifest.id, &out, &b);
        registry.deploy(&a, &origin, i as i64 + 2);

        // A consumer sees the release, its toolchain attestation and its archive digest.
        let info = a.rack(&rack, 0, &["info", name]);
        assert!(info["version"] == "1.0.0" && info["state"] == "active" && info["archive"]["sha256"] == p["sha256"], "info {name}: {info}");
        assert_eq!(info["supportedToolchains"], serde_json::json!([manifest.id]), "info {name}");
        let reports = info["proofReports"].as_array().unwrap();
        assert!(reports.len() == 1 && reports[0]["sha256"] == b.record.proof_report_sha256_by_toolchain[&manifest.id].as_str(), "info {name}: {info}");
    }

    false_proof_is_never_published(&rack, &a, &mut registry, &site, &manifest);
    example_runs(&rack, &a, &manifest.id);
    Ok(())
}

/// A can whose proof is false: its author's prepare refuses it, and a version listed without
/// that check is refused by the checked build and never catalogued.
fn false_proof_is_never_published(rack: &Path, a: &Place, registry: &mut Registry, site: &Site, toolchain: &rack_schema::ToolchainManifest) {
    let work = a.work();
    a.cli(rack, &work, 0, &["init", "badproof", "--kind", "lib"]);
    let bad = work.join("badproof");
    edit(&bad.join("src/lib.rt"), "ensures { result ≡ specs.clamped value low high }", "ensures { result ≡ low }");
    a.cli(rack, &bad, 0, &["lock"]);
    commit_project(&bad);
    let refused = a.cli(rack, &bad, 6, &["can", "prepare", "--out", work.join("bad-prepared").to_str().unwrap()]);
    assert_eq!(refused["code"], "PROOF_FAILED", "prepare of a false proof: {refused}");
    let unchecked = work.join("bad-unchecked");
    let tree = read_project(&bad).unwrap();
    let source = source_of(&bad, &compare_with_commit(&bad, &tree).unwrap()).unwrap();
    let (_, table) = prepare(&tree, toolchain, source.as_ref(), &unchecked).unwrap().version.unwrap();
    let listed = registry.list(a, &bad, INITIAL_VERSION, &table);
    let refused = a.cli(rack, site.path(), 6, &registry.build_args(&listed, &toolchain.id, &site.path().join("bad-build")));
    assert_eq!(refused["code"], "PROOF_FAILED", "the checked build of a false proof: {refused}");
    assert_eq!(a.rack(rack, 5, &["info", "badproof"])["code"], "RESOLUTION", "a can that was never published has info");
}

/// The example program: tincan added and locked with its graph, which gives the example's own files once the
/// example is moved to the toolchain under test, then tested, built, run and verified with the example's source.
fn example_runs(rack: &Path, a: &Place, toolchain: &str) {
    let work = a.work();
    a.cli(rack, &work, 0, &["init", "demo", "--kind", "bin"]);
    let demo = work.join("demo");
    let found = a.rack(rack, 0, &["search", "packet"]);
    assert!(found["cans"].as_array().unwrap().iter().any(|p| p["name"] == "tincan"), "search packet: {found}");
    a.cli(rack, &demo, 0, &["add", "tincan@1.0.0"]);
    assert_eq!(cans(&a.cli(rack, &demo, 0, &["lock"])), ["buzztail@1.0.0", "hexbite@1.0.0", "tincan@1.0.0"]);
    copy_into(&[repository().join("examples/demo")], &work.join("example"));
    let example = work.join("example/demo");
    a.cli(rack, &example, 0, &["toolchain", "use", toolchain]);
    a.cli(rack, &example, 0, &["lock"]);
    for name in [MANIFEST_FILE, MODULE_FILE, BUILD_FILE] {
        assert_eq!(fs::read_to_string(demo.join(name)).unwrap(), fs::read_to_string(example.join(name)).unwrap(), "the demo's {name} is not the example's");
    }
    for dir in ["src", "proofs", "specs"] {
        fs::remove_dir_all(demo.join(dir)).unwrap();
    }
    copy_into(&[example.join("src"), example.join("proofs")], &demo);
    assert_eq!(a.cli(rack, &demo, 0, &["test"])["passed"], true);
    let built = a.cli(rack, &demo, 0, &["build"]);
    let ran: Ran = Command::new(text(&built["artifactPath"])).output().unwrap().into();
    assert!(ran.code == 0 && ran.stdout == "Rattle\n", "the native program: {ran:?}");
    let ran = a.raw(rack, &demo, &["run"]);
    assert!(ran.code == 0 && ran.stdout == "Rattle\n", "rack run: {ran:?}");
    assert_eq!(a.cli(rack, &demo, 0, &["verify"])["proofsChecked"], true);
}
