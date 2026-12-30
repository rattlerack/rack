//! The maintainer's checked build.

use std::cell::RefCell;

use rack_failure::{Code, code_of};
use rack_schema::{LockedCan, ProofReport, ProofReportStep};
use rack_transport::Cas;

use crate::fixture_test::*;
use crate::registry_test::Fixture;
use crate::*;

// Build stages the reviewed can, gives the checker the ledger's releases its minimum
// versions reach with their archives fetched and verified, and writes an output that, once its tests
// have run, publication accepts. The check sees a view of the cache with those archives alone (S05),
// never the cache itself. The checker stands for the sandboxed Bazel run, which the end-to-end
// tests run with the real toolchain.
#[test]
fn test_build_runs_the_check_on_the_ledgers_graph() {
    let mut f = Fixture::new();
    // hexbite was published when the registry had another host, which its record names for good.
    f.reg.state.config.release_registry = "https://before.rattlerack.test/releases".into();
    let rel = f.submit_tree("hexbite", "1.0.0", &[], "alice");
    let hex = f.publish(&rel);
    f.reopen();
    let hex_url = f.state.root().can_url(&hex.archive.url);
    assert!(hex.archive.url.starts_with("https://before.") && hex_url.starts_with(rack_registrytest::RELEASES), "{} is fetched from {hex_url}", hex.archive.url);
    let rel = f.submit_tree("tincan", "1.0.0", &[("hexbite", "1.0.0")], "bob");
    let c = f.review(&rel, "").unwrap();
    let cas = Cas::new(f.temp("cas"));
    // An archive the cache holds for something else, which the check must not see.
    let other = b"another archive";
    let held = cas.path(&rack_project::sha256(other));
    rack_project::ensure_private_dir(held.parent().unwrap()).unwrap();
    write_file(&held, other);
    let seen: RefCell<Option<CheckRequest>> = RefCell::new(None);
    let log_dir = f.temp("log");
    let log_file = log_dir.join("events.json");
    write_file(&log_file, br#"{"id":{}}"#);
    let graph = vec![LockedCan { name: "hexbite".into(), version: "1.0.0".into(), archive_sha256: hex.archive.sha256.clone(), dependencies: Default::default() }];
    // Whether the toolchain's rules record proof results, and what they gave.
    let results = RefCell::new(true);
    let results_file = log_dir.join("results.tar.gz");
    write_file(&results_file, b"proof results");
    let check = |req: &CheckRequest| -> rack_failure::Result<Proved> {
        *seen.borrow_mut() = Some(req.clone());
        for name in [rack_project::MANIFEST_FILE, rack_project::MODULE_FILE, rack_project::BUILD_FILE, "src/lib.rt", LICENSE_FILE] {
            assert!(req.dir.join(name).exists(), "the staged project lacks {name}");
        }
        let mut want = Vec::new();
        for r in &req.releases {
            let data = std::fs::read(req.cas.join("sha256").join(&r.record.archive.sha256)).unwrap_or_default();
            assert_eq!(rack_project::sha256(&data), r.record.archive.sha256, "{}'s archive is not in the check's cache", r.record.name);
            want.push(r.record.archive.sha256.clone());
        }
        let mut have: Vec<String> = std::fs::read_dir(req.cas.join("sha256")).unwrap().map(|e| e.unwrap().file_name().to_string_lossy().into_owned()).collect();
        have.sort();
        assert_eq!(have, want, "the check's cache holds more than the releases' archives");
        Ok(Proved {
            build: ProofReportStep { targets: vec!["//:tincan".into()], exit_code: 0, events_sha256: rack_project::sha256(b"b") },
            graph: graph.clone(),
            events: log_file.clone(),
            installs: false, results: results.borrow().then(|| results_file.clone()),
        })
    };
    let run_of = |graph: Vec<LockedCan>| Tested {
        test: ProofReportStep { targets: vec!["//:tincan_test".into()], exit_code: 0, events_sha256: rack_project::sha256(b"t") },
        tests: [("//:tincan_test".to_string(), "PASSED".to_string())].into(),
        graph,
        events: log_file.clone(),
    };
    let policy = f.server.policies().1;

    // An archive served with other bytes is refused before the build.
    f.server.put(&hex_url, b"not the archive".to_vec());
    let out = f.temp("build");
    let now = f.tick();
    let err = build(&f.state, &c, &check, &cas, &f.cancel, &policy, &out, now).unwrap_err();
    assert_eq!(code_of(&err), Code::Integrity, "a dependency archive with other bytes: {err}");
    assert!(seen.borrow().is_none(), "the check ran with an unverified dependency");

    let hex_archive = pack("hexbite", "1.0.0", &lib_tree(&f.toolchain.manifest, "hexbite", "1.0.0", &[])).unwrap();
    f.server.put(&hex_url, hex_archive);
    let out = f.temp("build");
    let now = f.tick();
    let rec = build(&f.state, &c, &check, &cas, &f.cancel, &policy, &out, now).unwrap();
    let req = seen.borrow().clone().unwrap();
    assert!(req.releases.len() == 1 && req.releases[0].record.name == "hexbite" && req.toolchain.id == "0.1.0" && req.cas != cas.dir, "the check got {req:?}");
    assert!(!req.dir.exists(), "the staged project was left behind");
    assert!(!req.cas.exists(), "the check's view of the cache was left behind");
    assert!(out.join(EVIDENCE_DIR).join("build/events.json").exists(), "the evidence was not kept");

    // None of the can's code has run, and its report says so: it is not published before its tests have.
    let b = read_built(&out).unwrap();
    assert!(b.parsed.test.is_none() && b.parsed.tests.is_empty(), "{:?}", b.parsed);
    f.upload(&rec, &b.archive, &b.report);
    let untested = f.publish_build(&rel, &out).unwrap_err();
    assert!(rule_of(&untested) == RULE_REPORT && untested.to_string().contains("records no run of tests"), "{untested}");
    let files = |dir: &std::path::Path| -> std::collections::BTreeSet<String> { std::fs::read_dir(dir).unwrap().map(|e| e.unwrap().file_name().to_string_lossy().into_owned()).collect() };
    let before = files(&out);
    // Tests that did not run, that fail, or that resolved to another graph leave the build as it was.
    let run = |f: &mut Fixture, c: &Candidate, tester: Tester| {
        let now = f.tick();
        test(&f.state, c, &out, tester, &cas, &f.cancel, &policy, now)
    };
    assert_eq!(rule_of(&run(&mut f, &c, &|_| Ok(None)).unwrap_err()), RULE_REPORT, "a can with tests, of which none ran");
    let failed = run(&mut f, &c, &|_| Err(rack_failure::Error::new(Code::TestFailed, "a test failed"))).unwrap_err();
    assert_eq!(code_of(&failed), Code::TestFailed);
    let other = run(&mut f, &c, &|_| Ok(Some(run_of(vec![])))).unwrap_err();
    assert!(code_of(&other) == Code::Resolution && other.to_string().contains("the build resolved to hexbite@1.0.0 but the tests to no can"), "{other}");
    let changed = Candidate { entry: b"another entry".to_vec(), ..c.clone() };
    assert_eq!(rule_of(&run(&mut f, &changed, &|_| Ok(Some(run_of(graph.clone())))).unwrap_err()), RULE_MUTATION, "another candidate than was built");
    assert_eq!((files(&out), read_built(&out).unwrap().report), (before.clone(), b.report.clone()));

    // They pass: the report gets their run, and nothing else changes, whatever they do to the project they ran in.
    let rec = run(&mut f, &c, &|req| {
        assert!(req.dir.join("src/lib.rt").exists() && req.releases.len() == 1);
        Ok(Some(run_of(graph.clone())))
    })
    .unwrap();
    let was = b.parsed.clone();
    let b = read_built(&out).unwrap();
    assert_eq!(b.parsed.test.clone().unwrap().targets, ["//:tincan_test"]);
    assert_eq!(ProofReport { test: None, tests: Default::default(), ..b.parsed.clone() }, was);
    assert_eq!(rec, b.record);
    let named = |report: &[u8]| format!("proof-tincan-1.0.0-toolchain-0.1.0-{}.json", rack_project::sha256(report));
    let mut want = before;
    assert!(want.remove(&named(&rack_schema::canonical(&was.value()).unwrap())) && want.insert(named(&b.report)));
    assert_eq!(files(&out), want);
    assert!(out.join(EVIDENCE_DIR).join("test/events.json").exists());
    assert_eq!(code_of(&run(&mut f, &c, &|_| Ok(None)).unwrap_err()), Code::InvalidArgument, "tested twice");
    assert!(b.parsed.graph[0].name == "hexbite" && b.parsed.source_commit == c.record.source_commit && rec.archive.sha256 == c.record.archive.sha256, "the report: {:?}", b.parsed);
    f.upload(&rec, &b.archive, &b.report);
    // The report names the build's proof results by digest and URL; they are published with it, and
    // only once they are uploaded as they were made.
    let named = b.parsed.results.clone().expect("the report names no proof results");
    assert_eq!((named.sha256.clone(), named.size_bytes), (rack_project::sha256(b"proof results"), 13));
    let name = named.url.rsplit('/').next().unwrap();
    assert!(name == format!("results-tincan-1.0.0-toolchain-0.1.0-{}.tar.gz", named.sha256) && std::fs::read(out.join(name)).unwrap() == b"proof results", "{}", named.url);
    let missing = f.publish_build(&rel, &out).unwrap_err();
    assert!(code_of(&missing) == Code::Policy && missing.to_string().contains(&named.url), "publishing with no uploaded results: {missing}");
    f.server.put(&named.url, b"other results".to_vec());
    let other = f.publish_build(&rel, &out).unwrap_err();
    assert!(code_of(&other) == Code::Policy && other.to_string().contains(&named.url), "publishing with other uploaded results: {other}");
    f.server.put(&named.url, b"proof results".to_vec());
    let kept = out.join(name);
    std::fs::write(&kept, b"proof resultz").unwrap();
    assert_eq!(code_of(&f.publish_build(&rel, &out).unwrap_err()), Code::Policy, "publishing with results changed in the build's output");
    std::fs::write(&kept, b"proof results").unwrap();
    f.publish_build(&rel, &out).expect("publishing the build");

    // A toolchain whose rules record none: the report says nothing of them.
    results.replace(false);
    let out = f.temp("build-none");
    let now = f.tick();
    build(&f.state, &c, &check, &cas, &f.cancel, &policy, &out, now).unwrap();
    assert!(read_built(&out).unwrap().parsed.results.is_none());
}
