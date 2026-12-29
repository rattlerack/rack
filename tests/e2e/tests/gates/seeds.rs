//! The seed cans' gate on the real toolchain (F16, T06, T07), through the CLI. A maintainer's
//! registry, signed with the test key and served as the fixture origin, starts with the toolchain; each
//! seed can of registry/seeds is committed in a repository of its own, locked and prepared by its
//! author, listed in an index of cans, built with every proof checked and its tests run, uploaded,
//! published and served in a new signed snapshot. A can whose proof is false is refused by the
//! checked build and never catalogued. The example of examples/demo then adds tincan, locks the
//! graph, is tested, built, run and verified, and prints exactly "Rattle".

use std::fs;
use std::path::Path;
use std::process::Command;

use rack_e2e::*;
use rack_project::{BUILD_FILE, INITIAL_VERSION, MANIFEST_FILE, MODULE_FILE};
use rack_publish::{Built, compare_with_commit, prepare, read_project, source_of};
use rack_registrytest::{Origin, Outcome};
use serde_json::Value;

use crate::publication::{Listed, Registry, commit_project};

/// The order the seed cans are published in: each after the cans it depends on.
const SEEDS: [&str; 3] = ["buzztail", "hexbite", "tincan"];
/// The one of them that a second person reviewed. The registry asks for no review, as production's asks for none, so the others go without.
const REVIEWED: &str = SEEDS[0];

pub fn seeds_and_the_example() -> Outcome {
    let (rack, archive) = real_toolchain()?;
    let origin = public_origin()?;
    let manifest = manifest_of(&archive);
    let toolchain = publish_toolchain(&origin, &manifest, &archive, a_minute_ago().add(-60 * 60));
    let site = Site::new("e2e-seeds", &origin);
    let a = site.place("a");

    // The maintainer's registry, with the toolchain in snapshot 1.
    let mut registry = Registry::start(&rack, &site, &a, &toolchain);
    registry.deploy(&a, &origin, 1);
    a.rack(&rack, 0, &["toolchain", "install", &manifest.id]);
    a.rack(&rack, 0, &["toolchain", "default", &manifest.id]);

    for (i, name) in SEEDS.into_iter().enumerate() {
        let (_, p, b) = publish_seed(&rack, &a, &mut registry, &origin, &site, &manifest.id, name, i as i64 + 2);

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

/// Has a seed's author prepare it with a toolchain, and the maintainer list, build, publish and serve it in snapshot
/// `sequence`. Returns the version, what its author's prepare said, and the build.
#[allow(clippy::too_many_arguments)]
fn publish_seed(rack: &Path, a: &Place, registry: &mut Registry, origin: &Origin, site: &Site, toolchain: &str, name: &str, sequence: i64) -> (Listed, Value, Built) {
    // The author: a copy of the seed, with the toolchain selected, locked, committed and prepared.
    let work = a.work();
    copy_into(&[repository().join("registry/seeds").join(name)], &work.join("seeds"));
    let lib = work.join("seeds").join(name);
    a.cli(rack, &lib, 0, &["toolchain", "use", toolchain]);
    a.cli(rack, &lib, 0, &["lock"]);
    commit_project(&lib);
    let p = a.cli(rack, &lib, 0, &["can", "prepare", "--out", work.join(format!("{name}-prepared")).to_str().unwrap()]);

    // The maintainer: the version listed, built and published.
    let mut listed = registry.list(a, &lib, "1.0.0", &fs::read_to_string(text(&p["versionPath"])).unwrap());
    listed.reviewer = (name == REVIEWED).then_some("test-reviewer");
    let out = site.path().join(format!("{name}-build"));
    let b = registry.build(a, &listed, toolchain, &out, text(&p["sha256"]));
    registry.publish(a, origin, &listed, toolchain, &out, &b);
    registry.deploy(a, origin, sequence);
    (listed, p, b)
}

/// Published cans are checked with a toolchain that came after them. The seeds are published with the toolchain that
/// `RACK_E2E_ARCHIVE_BEFORE` holds, and then built with the one under test, each once those it uses are recorded with it, and not
/// before: recording is enough, and the catalog is signed once, for all of them. Each release then has both toolchains, its
/// archive and what it said of its review as they were, and proof results from a toolchain that records them, which a user who has only the newer one takes; and that user's
/// program calls them.
pub fn published_cans_take_another_toolchain() -> Outcome {
    let (rack, archive) = real_toolchain()?;
    let before = std::env::var_os("RACK_E2E_ARCHIVE_BEFORE").ok_or("needs RACK_E2E_ARCHIVE_BEFORE, the archive of a toolchain that is older than the one under test")?;
    let before = fs::read(&before).unwrap_or_else(|e| panic!("{}: {e}", Path::new(&before).display()));
    let origin = public_origin()?;
    let issued = a_minute_ago().add(-60 * 60);
    let (old, new) = (manifest_of(&before), manifest_of(&archive));
    assert_ne!(old.id, new.id, "both archives are of one toolchain");
    let records = [publish_toolchain(&origin, &old, &before, issued), publish_toolchain(&origin, &new, &archive, issued)];
    // The origin has both now, and the host needs its memory for the builds.
    drop((before, archive));
    let site = Site::new("e2e-another-toolchain", &origin);
    let a = site.place("a");
    let mut registry = Registry::start(&rack, &site, &a, &records[0]);
    registry.add_toolchain(&a, &records[1]);
    registry.deploy(&a, &origin, 1);
    for id in [&old.id, &new.id] {
        a.rack(&rack, 0, &["toolchain", "install", id]);
    }
    a.rack(&rack, 0, &["toolchain", "default", &old.id]);
    let published: Vec<_> = SEEDS.into_iter().enumerate().map(|(i, name)| publish_seed(&rack, &a, &mut registry, &origin, &site, &old.id, name, i as i64 + 2)).collect();

    // tincan uses the other two, which the newer toolchain has not checked yet.
    let (tincan, ..) = published.last().unwrap();
    let early = a.cli(&rack, site.path(), 8, &registry.build_args(tincan, &new.id, &site.path().join("too-early")));
    assert!(early["code"] == "POLICY" && early["details"]["rule"] == "dependency", "tincan before the cans it uses: {early}");

    let able = new.bazel.build_flags.iter().any(|f| f == "--define=reuse=off");
    for (listed, p, first) in &published {
        let out = site.path().join(format!("{}-again", listed.name));
        let b = registry.build_as("attest", &a, listed, &new.id, &out, text(&p["sha256"]));
        assert_eq!(b.archive, first.archive, "{}'s archive", listed.name);
        assert_eq!(b.results.is_some(), able, "{}'s proof results", listed.name);
        registry.record(&a, &origin, listed, &new.id, &out, &b);
    }
    registry.deploy(&a, &origin, SEEDS.len() as i64 + 2);
    for (listed, p, _) in &published {
        let info = a.rack(&rack, 0, &["info", &listed.name]);
        assert_eq!(info["supportedToolchains"], serde_json::json!([old.id, new.id]), "info {}", listed.name);
        assert!(info["archive"]["sha256"] == p["sha256"] && info["proofReports"].as_array().unwrap().len() == 2, "info {}: {info}", listed.name);
        assert_eq!(info["reviewed"], listed.name == REVIEWED, "what {} says of its review: {info}", listed.name);
    }

    // A user who has the newer toolchain alone.
    let user = site.place("user");
    user.rack(&rack, 0, &["toolchain", "install", &new.id]);
    user.rack(&rack, 0, &["toolchain", "default", &new.id]);
    user.cli(&rack, &user.work(), 0, &["init", "takes_them", "--kind", "lib"]);
    let project = user.work().join("takes_them");
    user.cli(&rack, &project, 0, &["add", "tincan@1.0.0"]);
    user.cli(&rack, &project, 0, &["lock"]);
    let built = user.cli(&rack, &project, 0, &["build"]);
    if able {
        let mut taken = 0;
        let report: Value = serde_json::from_slice(&fs::read(user.kept(&project, "reports/proof-results.json")).unwrap()).unwrap();
        for name in SEEDS {
            let steps: Vec<_> = report["steps"].as_array().unwrap().iter().filter(|s| text(&s["step"]).starts_with(&format!("@{name}//"))).collect();
            assert!(!steps.is_empty() && steps.iter().all(|s| s["taken"] == "published"), "{name}: {report}");
            taken += steps.len();
        }
        assert_eq!(built["proofResults"]["published"], taken, "{built}");
        println!("the user's build took {taken} published proof results of {} cans", SEEDS.len());
    }
    assert_eq!(user.cli(&rack, &project, 0, &["verify"])["proofsChecked"], true);
    // A program that calls the cans, which a project that only lists them does not show.
    example_runs(&rack, &user, &new.id);
    Ok(())
}

/// A can whose proof is false: its author's prepare refuses it, and a version listed without
/// that check is refused by the checked build and never catalogued.
fn false_proof_is_never_published(rack: &Path, a: &Place, registry: &mut Registry, site: &Site, toolchain: &rack_schema::ToolchainManifest) {
    let work = a.work();
    a.cli(rack, &work, 0, &["init", "badproof", "--kind", "lib"]);
    let bad = work.join("badproof");
    rack_registrytest::fill_in(&bad);
    edit(&bad.join("src/lib.rt"), "ensures { result ≡ specs.clamped value low high }", "ensures { result ≡ low }");
    a.cli(rack, &bad, 0, &["lock"]);
    commit_project(&bad);
    let refused = a.cli(rack, &bad, 6, &["can", "prepare", "--out", work.join("bad-prepared").to_str().unwrap()]);
    assert_eq!(refused["code"], "PROOF_FAILED", "prepare of a false proof: {refused}");
    let unchecked = work.join("bad-unchecked");
    let tree = read_project(&bad, &[]).unwrap();
    let source = source_of(&bad, &compare_with_commit(&bad, &tree).unwrap(), &[]).unwrap();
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
