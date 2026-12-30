//! The proofs of a published release on a platform, from its checked build there to the platform list.

use std::path::{Path, PathBuf};

use rack_failure::Code;
use rack_schema::{Change, LINUX_X86_64, MACOS_ARM64, PlatformProof, ProofReport, ProofReportStep, Status};
use rack_transport::Cas;

use crate::fixture_test::*;
use crate::registry_test::{Fixture, platform_file};
use crate::*;

/// The digest of the Mac's archive of toolchain 0.1.0.
fn of_mac() -> String {
    "a".repeat(64)
}

/// A registry with hexbite 1.0.0, checked on Linux, and toolchain 0.1.0 for a Mac.
fn registry() -> Fixture {
    registry_of("")
}

/// The same, whose crate has this line at its head.
fn registry_of(head: &str) -> Fixture {
    let mut f = Fixture::new();
    let tree = lib_tree(&f.toolchain.manifest, "hexbite", "1.0.0", &[]);
    let source = [head.as_bytes(), tree.get("src/lib.rt").unwrap()].concat();
    let rel = f.submit(&tree.set("src/lib.rt", &source), "alice", None);
    f.publish(&rel);
    let now = f.tick();
    let m = f.toolchain.manifest.clone();
    let file = rack_schema::PlatformFile { compiler_sha256: m.compiler_sha256, proof_report_sha256: m.proof_report_sha256, ..platform_file(MACOS_ARM64) };
    f.state.append(Change::AddFile(file), now).unwrap();
    f
}

/// Checks hexbite on a platform. The checker stands for the sandboxed Bazel run, and gives proof results.
fn proved(f: &mut Fixture, version: &str, platform: &str, archive: &str, tests: bool) -> rack_failure::Result<(PathBuf, PlatformProof)> {
    let (out, now, cas) = (f.temp("proved"), f.tick(), Cas::new(f.temp("cas")));
    let files = f.temp("made");
    write_file(&files.join("events.json"), b"{}");
    write_file(&files.join("results.tar.gz"), b"a Mac's proof results");
    let step = |target: &str| ProofReportStep { targets: vec![target.into()], exit_code: 0, events_sha256: rack_project::sha256(b"events") };
    let out_now = out.clone();
    let prove_it = |req: &CheckRequest| -> rack_failure::Result<Proved> {
        for name in [rack_project::MANIFEST_FILE, rack_project::MODULE_FILE, rack_project::BUILD_FILE, "src/lib.rt", LICENSE_FILE] {
            assert!(req.dir.join(name).exists(), "the staged project lacks {name}");
        }
        std::fs::copy(files.join("results.tar.gz"), req.dir.join("results.tar.gz")).unwrap();
        Ok(Proved { build: step("//:hexbite"), graph: vec![], events: files.join("events.json"), installs: false, results: Some(req.dir.join("results.tar.gz")) })
    };
    // What the build gave is taken before the can's code runs, which is in the tests alone.
    let test_it = |req: &CheckRequest| -> rack_failure::Result<Option<Tested>> {
        file(&out_now, "results-");
        write_file(&req.dir.join("results.tar.gz"), b"what a test made up");
        Ok(tests.then(|| Tested { test: step("//:hexbite_test"), tests: [("//:hexbite_test".to_string(), "PASSED".to_string())].into(), graph: vec![], events: files.join("events.json") }))
    };
    let proof = prove(&f.state, ("hexbite", version), platform, &f.toolchain.manifest, archive, (&prove_it, &test_it), &cas, &f.cancel, &f.server.policies().1, &out, now)?;
    Ok((out, proof))
}

fn add(f: &mut Fixture, out: &Path) -> rack_failure::Result<rack_schema::LedgerEvent> {
    let now = f.tick();
    let uploads = Uploads { policy: f.server.policies().1, scratch: f.reg.home.path().to_path_buf(), cancel: &f.cancel };
    add_proof(&mut f.reg.state, out, &uploads, now)
}

/// The one file in a folder whose name starts so.
fn file(out: &Path, stem: &str) -> PathBuf {
    let found: Vec<PathBuf> = std::fs::read_dir(out).unwrap().map(|e| e.unwrap().path()).filter(|p| p.file_name().unwrap().to_string_lossy().starts_with(stem)).collect();
    assert_eq!(found.len(), 1, "{stem}: {found:?}");
    found[0].clone()
}

#[test]
fn a_release_is_checked_on_a_platform_and_its_proofs_are_listed() {
    let mut f = registry();
    let before = f.state.ledger.release("hexbite", "1.0.0").cloned();
    let (out, proof) = proved(&mut f, "1.0.0", MACOS_ARM64, &of_mac(), true).unwrap();
    // Its files have names of their own beside Linux's, and nothing else is left.
    let (report, results) = (file(&out, "proof-"), file(&out, "results-"));
    let name = |p: &Path| p.file_name().unwrap().to_string_lossy().into_owned();
    assert_eq!(name(&report), format!("proof-hexbite-1.0.0-toolchain-0.1.0-macos-arm64-{}.json", proof.report_sha256));
    assert_eq!(name(&results), format!("results-hexbite-1.0.0-toolchain-0.1.0-macos-arm64-{}.tar.gz", rack_project::sha256(b"a Mac's proof results")));
    assert_eq!(std::fs::read_dir(&out).unwrap().count(), 4, "the report, the results, the record and the evidence");
    let parsed = ProofReport::parse(&std::fs::read(&report).unwrap()).unwrap();
    let results_url = parsed.results.clone().unwrap().url;
    assert_eq!((parsed.toolchain.archive_sha256.clone(), results_url.rsplit('/').next().unwrap().to_string()), (of_mac(), name(&results)));

    // It is recorded once what it names is up, as it was made.
    let refused = |f: &mut Fixture, what: &str, url: &str| {
        let e = add(f, &out).expect_err(what);
        assert!(rule_of(&e) == RULE_UPLOAD && e.to_string().contains(url), "{what}: {e}");
    };
    refused(&mut f, "nothing is up", &proof.report_url);
    f.server.put(&proof.report_url, std::fs::read(&report).unwrap());
    refused(&mut f, "no results are up", &results_url);
    f.server.put(&results_url, b"other".to_vec());
    refused(&mut f, "other results are up", &results_url);
    f.server.put(&results_url, std::fs::read(&results).unwrap());
    add(&mut f, &out).unwrap();
    assert_eq!(rule_of(&add(&mut f, &out).unwrap_err()), rule_of(&proved(&mut f, "1.0.0", MACOS_ARM64, &of_mac(), true).unwrap_err()), "a second proof");

    // The catalog's record is as it was, and a client finds the report by its platform.
    assert_eq!(f.state.ledger.release("hexbite", "1.0.0").cloned(), before);
    let envelope = f.snapshot();
    let cat = f.taken(&f.client(), &envelope).unwrap();
    let here = |platform: &str| cat.proved("hexbite", "1.0.0", "0.1.0", platform);
    assert_eq!(here(MACOS_ARM64).here, Some(rack_trust::PublishedReport { sha256: &proof.report_sha256, url: &proof.report_url }));
    assert_eq!(here(LINUX_X86_64).platforms, [LINUX_X86_64, MACOS_ARM64]);
    assert_ne!(here(LINUX_X86_64).here, here(MACOS_ARM64).here);
}

#[test]
fn a_check_on_a_platform_is_of_a_published_release_and_the_ledgers_toolchain() {
    let mut f = registry();
    let refuse = |f: &mut Fixture, what: &str, version: &str, platform: &str, archive: &str, tests: bool, why: &str| {
        let e = proved(f, version, platform, archive, tests).map(|_| ()).expect_err(what);
        assert!(e.to_string().contains(why), "{what}: {e}");
        e.code
    };
    assert_eq!(refuse(&mut f, "on Linux", "1.0.0", LINUX_X86_64, &of_mac(), true, "rack registry build"), Code::Policy);
    assert_eq!(refuse(&mut f, "a version that is not published", "2.0.0", MACOS_ARM64, &of_mac(), true, "is not published"), Code::Policy);
    assert_eq!(refuse(&mut f, "a platform without the toolchain", "1.0.0", "windows-x86_64", &of_mac(), true, "for windows-x86_64"), Code::Policy);
    assert_eq!(refuse(&mut f, "another archive's toolchain", "1.0.0", MACOS_ARM64, &"9".repeat(64), true, "came from the archive"), Code::Integrity);
    assert_eq!(refuse(&mut f, "tests that were not run", "1.0.0", MACOS_ARM64, &of_mac(), false, "records no run of tests"), Code::Policy);

    // An output that was changed since, or that says something else, is not recorded.
    let edited = |what: &str, edit: &dyn Fn(&mut ProofReport), why: &str| {
        let mut f = registry();
        let (out, mut proof) = proved(&mut f, "1.0.0", MACOS_ARM64, &of_mac(), true).unwrap();
        let at = file(&out, "proof-");
        let mut report = ProofReport::parse(&std::fs::read(&at).unwrap()).unwrap();
        edit(&mut report);
        let data = rack_schema::canonical(&report.value()).unwrap();
        std::fs::remove_file(&at).unwrap();
        let digest = rack_project::sha256(&data);
        proof.report_url = proof.report_url.replace(&proof.report_sha256, &digest);
        proof.report_sha256 = digest;
        std::fs::write(out.join(proof.report_url.rsplit('/').next().unwrap()), &data).unwrap();
        std::fs::write(out.join(PROOF_FILE), rack_schema::canonical(&proof.value()).unwrap()).unwrap();
        f.server.put(&proof.report_url, data);
        let e = add(&mut f, &out).expect_err(what);
        assert!(rule_of(&e) == RULE_REPORT && e.to_string().contains(why), "{what}: {e}");
    };
    let linux = f.toolchain.record.archive.sha256.clone();
    edited("Linux's toolchain", &|r| r.toolchain.archive_sha256 = linux.clone(), "toolchain.archiveSha256");
    edited("another release", &|r| r.version = "1.0.1".into(), "version is");
    edited("another can's archive", &|r| r.archive_sha256 = "0".repeat(64), "archiveSha256");
    edited("no tests", &|r| { r.test = None; r.tests.clear() }, "records no run of tests");
    edited("results of another address", &|r| r.results.as_mut().unwrap().url = "https://registry.rattlerack.test/releases/hexbite/release/1.0.0/x.tar.gz".into(), "the proof results' URL");

    let (out, _) = proved(&mut f, "1.0.0", MACOS_ARM64, &of_mac(), true).unwrap();
    std::fs::write(file(&out, "proof-"), b"{}").unwrap();
    assert!(add(&mut f, &out).unwrap_err().to_string().contains("is not the one platform-proof.json names"));
    // A release that is revoked is proved nowhere any more.
    let now = f.tick();
    set_release(&mut f.reg.state, "hexbite", "1.0.0", Status::Revoked, "broken", now).unwrap();
    assert_eq!(proved(&mut f, "1.0.0", MACOS_ARM64, &of_mac(), true).map(|_| ()).unwrap_err().code, Code::Policy);
}

// The compiler would say it only once most of the build is done.
#[test]
fn a_crate_that_names_other_targets_is_refused_before_its_build() {
    let on_mac = |head: &str| proved(&mut registry_of(head), "1.0.0", MACOS_ARM64, &of_mac(), true).map(|_| ());
    let e = on_mac("// A can.\n#![targets(\"x86_64-linux\")]\n").unwrap_err();
    assert!(rule_of(&e) == RULE_SOURCE && e.to_string().contains("line 2 of its src/lib.rt names x86_64-linux alone") && e.to_string().contains("adds \"aarch64-macos\""), "{e}");
    on_mac("#![targets(\"x86_64-linux\", \"aarch64-macos\")]\n").unwrap();
}
