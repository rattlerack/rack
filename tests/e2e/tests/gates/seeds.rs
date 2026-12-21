//! The seed libraries' gate on the real SDK (F16, T06, T07), through the CLI. A maintainer's
//! registry, signed with the test key and served as the fixture origin, starts with the SDK; each
//! seed library of registry/seeds is locked and prepared by its author, matches its committed
//! submission in registry/submissions, is reviewed (by test identities: the real review records
//! belong to the real registry), built with every proof checked and its tests run, uploaded,
//! published and served in a new signed snapshot. A package whose proof is false is refused by the
//! checked build and never catalogued. The example of examples/demo then adds rt_packet, locks the
//! graph, is tested, built, run and verified, and prints exactly "Rattle".

use std::fs;
use std::path::Path;
use std::process::Command;

use rack_e2e::*;
use rack_project::{BUILD_FILE, INITIAL_VERSION, LOCK_FILE, MANIFEST_FILE, MODULE_FILE};
use rack_publish::{SOURCE_DIR, SUBMISSION_FILE, prepare, read_project};
use rack_registrytest::{Outcome, digest};
use rack_schema::Submission;

use crate::publication::Registry;

/// The order the seed libraries are published in: each after the libraries it depends on.
const SEEDS: [&str; 3] = ["rt_crc32", "rt_hex", "rt_packet"];

pub fn seeds_and_the_example() -> Outcome {
    let (rack, archive) = real_sdk()?;
    let origin = public_origin()?;
    let manifest = manifest_of(&archive);
    let sdk = publish_sdk(&origin, &manifest, &archive, a_minute_ago().add(-60 * 60));
    let site = Site::new("e2e-seeds", &origin);
    let a = site.place("a");
    let work = a.work();
    let update = std::env::var_os("RACK_E2E_UPDATE_SUBMISSIONS");

    // The maintainer's registry, with the SDK in snapshot 1.
    let mut registry = Registry::start(&rack, &site, &a, &sdk);
    registry.deploy(&a, &origin, 1);
    a.rack(&rack, 0, &["sdk", "install", &manifest.id]);
    a.rack(&rack, 0, &["sdk", "default", &manifest.id]);

    for (i, name) in SEEDS.into_iter().enumerate() {
        // The author: a copy of the seed, locked and prepared.
        copy_into(&[repository().join("registry/seeds").join(name)], &work.join("seeds"));
        let lib = work.join("seeds").join(name);
        a.cli(&rack, &lib, 0, &["lock"]);
        let prepared = work.join(format!("{name}-submission"));
        let p = a.cli(&rack, &lib, 0, &["package", "prepare", "--out", prepared.to_str().unwrap()]);
        let committed = match &update {
            None => repository().join("registry/submissions").join(name).join("1.0.0"),
            Some(folder) => {
                let to = Path::new(folder).join(name).join("1.0.0");
                copy_into(&[prepared.join(SOURCE_DIR), prepared.join(SUBMISSION_FILE)], &to);
                to
            }
        };
        same_submission(&prepared, &committed);

        // The maintainer: the committed submission, reviewed, built and published.
        let submission = registry.submit(&a, name, "1.0.0", &committed);
        let out = site.path().join(format!("{name}-build"));
        let b = registry.build(&a, &submission, &manifest.id, &out, text(&p["sha256"]));
        registry.publish(&a, &origin, &manifest.id, &out, &b);
        registry.deploy(&a, &origin, i as i64 + 2);

        // A consumer sees the release, its SDK attestation and its archive digest.
        let info = a.rack(&rack, 0, &["info", name]);
        assert!(info["version"] == "1.0.0" && info["state"] == "active" && info["archive"]["sha256"] == p["sha256"], "info {name}: {info}");
        assert_eq!(info["supportedSdks"], serde_json::json!([manifest.id]), "info {name}");
        let reports = info["proofReports"].as_array().unwrap();
        assert!(reports.len() == 1 && reports[0]["sha256"] == b.record.proof_report_sha256_by_sdk[&manifest.id].as_str(), "info {name}: {info}");
    }

    false_proof_is_never_published(&rack, &a, &mut registry, &site, &manifest);
    example_runs(&rack, &a);
    Ok(())
}

/// A package whose proof is false: its author's prepare refuses it, and a submission made without
/// that check is refused by the checked build and never catalogued.
fn false_proof_is_never_published(rack: &Path, a: &Place, registry: &mut Registry, site: &Site, sdk: &rack_schema::SdkManifest) {
    let work = a.work();
    a.cli(rack, &work, 0, &["init", "rt_badproof", "--kind", "lib"]);
    let bad = work.join("rt_badproof");
    edit(&bad.join("src/lib.rt"), "ensures { result ≡ specs.clamped value low high }", "ensures { result ≡ low }");
    a.cli(rack, &bad, 0, &["lock"]);
    let refused = a.cli(rack, &bad, 6, &["package", "prepare", "--out", work.join("bad-submission").to_str().unwrap()]);
    assert_eq!(refused["code"], "PROOF_FAILED", "prepare of a false proof: {refused}");
    let unchecked = work.join("bad-unchecked");
    prepare(&read_project(&bad).unwrap(), sdk, &digest(&fs::read(bad.join(LOCK_FILE)).unwrap()), &unchecked).unwrap();
    let submission = registry.submit(a, "rt_badproof", INITIAL_VERSION, &unchecked);
    let refused = a.cli(rack, site.path(), 6, &registry.build_args(&submission, &sdk.id, &site.path().join("bad-build")));
    assert_eq!(refused["code"], "PROOF_FAILED", "the checked build of a false proof: {refused}");
    assert_eq!(a.rack(rack, 5, &["info", "rt_badproof"])["code"], "RESOLUTION", "a package that was never published has info");
}

/// The example program: rt_packet added and locked with its graph, then tested, built, run and
/// verified with the example's source.
fn example_runs(rack: &Path, a: &Place) {
    let work = a.work();
    a.cli(rack, &work, 0, &["init", "demo", "--kind", "bin"]);
    let demo = work.join("demo");
    let found = a.rack(rack, 0, &["search", "packet"]);
    assert!(found["packages"].as_array().unwrap().iter().any(|p| p["name"] == "rt_packet"), "search packet: {found}");
    a.cli(rack, &demo, 0, &["add", "rt_packet@1.0.0"]);
    assert_eq!(packages(&a.cli(rack, &demo, 0, &["lock"])), ["rt_crc32@1.0.0", "rt_hex@1.0.0", "rt_packet@1.0.0"]);
    let example = repository().join("examples/demo");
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

/// A prepared submission is a committed one: the same source files, and the same submission.json
/// but for the lock's digest, which names the author's own lock.
fn same_submission(prepared: &Path, committed: &Path) {
    assert_eq!(files(&prepared.join(SOURCE_DIR)), files(&committed.join(SOURCE_DIR)), "the prepared source is not the committed one");
    let read = |dir: &Path| {
        let mut s = Submission::parse(&fs::read(dir.join(SUBMISSION_FILE)).unwrap()).unwrap();
        s.lock_sha256 = String::new();
        s
    };
    assert_eq!(read(prepared), read(committed), "the prepared submission.json is not the committed one");
}
