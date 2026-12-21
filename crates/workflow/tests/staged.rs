//! rack's staged builds and tests on the real SDK.
//!
//! The test binary is the sandbox's init too, as rack's executable is: started with
//! INIT_COMMAND, it runs the init. Otherwise it runs the tests its arguments name, by substring,
//! or exactly with --exact. They run only when RACK_SUPPORTED_HOST=1 says they run on a supported
//! host (Ubuntu 24.04 with bubblewrap, started as the only process of a delegated cgroup scope)
//! and RACK_TEST_SDK names an unpacked SDK folder, and are skipped otherwise.

use std::collections::BTreeMap;
use std::fs;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::{Path, PathBuf};
use std::time::Duration;

use rack_bazel::{BUILD_LIMITS, INIT_COMMAND, Limits, Sandbox};
use rack_failure::Code;
use rack_registrytest::{Home, fixtures};
use rack_schema::{Manifest, PackageRecord, SdkManifest, Time};
use rack_transport::Cancel;
use rack_workflow::{LIBRARY_OUTPUTS, Staged, StagedRun, build_staged, test_staged};

type Outcome = Result<(), String>;

fn main() {
    let args: Vec<String> = std::env::args().collect();
    if args.get(1).map(String::as_str) == Some(INIT_COMMAND) {
        std::process::exit(rack_bazel::init(&args[2..]));
    }
    type Test = (&'static str, fn() -> Outcome);
    let tests: Vec<Test> = vec![("diamond_resolves_builds_and_tests", diamond_resolves_builds_and_tests), ("library_proofs_and_tests", library_proofs_and_tests)];
    let exact = args.iter().any(|a| a == "--exact");
    let filters: Vec<&str> = args[1..].iter().filter(|a| !a.starts_with("--")).map(String::as_str).collect();
    if args.iter().any(|a| a == "--list") {
        for (name, _) in &tests {
            println!("{name}: test");
        }
        return;
    }
    let chosen: Vec<_> = tests.iter().filter(|(name, _)| filters.is_empty() || filters.iter().any(|f| if exact { name == f } else { name.contains(f) })).collect();
    let (mut passed, mut failed, mut skipped) = (0, 0, 0);
    println!("\nrunning {} tests", chosen.len());
    for (name, f) in chosen {
        match catch_unwind(AssertUnwindSafe(f)) {
            Ok(Ok(())) => {
                passed += 1;
                println!("test {name} ... ok");
            }
            Ok(Err(why)) => {
                skipped += 1;
                println!("test {name} ... skipped: {why}");
            }
            Err(_) => {
                failed += 1;
                println!("test {name} ... FAILED");
            }
        }
    }
    println!("\ntest result: {}. {passed} passed; {failed} failed; {skipped} skipped\n", if failed == 0 { "ok" } else { "FAILED" });
    if failed > 0 {
        std::process::exit(101);
    }
}

/// The sandbox and the unpacked SDK these tests build with, on the supported host of section
/// 1.3. There, a sandbox that cannot be made is a failure, not a skip.
fn real_sdk() -> Result<(Sandbox, PathBuf, SdkManifest), String> {
    if std::env::var("RACK_SUPPORTED_HOST").as_deref() != Ok("1") {
        return Err("needs a supported host: run with RACK_SUPPORTED_HOST=1 in a delegated scope (systemd-run --user --scope -p Delegate=yes)".into());
    }
    let Some(dir) = std::env::var_os("RACK_TEST_SDK") else {
        return Err("needs an unpacked SDK: set RACK_TEST_SDK to its folder".into());
    };
    let s = Sandbox::new().unwrap_or_else(|e| panic!("the supported host cannot make a sandbox: {e}"));
    let dir = PathBuf::from(dir);
    let m = SdkManifest::parse(&fs::read(dir.join(rack_schema::SDK_MANIFEST_NAME)).unwrap()).unwrap();
    Ok((s, dir, m))
}

/// Section 11's build limits, scaled to a test host.
fn test_limits() -> Limits {
    Limits { memory_bytes: 12 << 30, cpus: 4, timeout: Duration::from_secs(20 * 60), ..BUILD_LIMITS }
}

/// The fixture libraries' archives in a cache folder, with their releases.
fn fixture_packages(home: &Home, sdk_id: &str) -> (PathBuf, Vec<PackageRecord>) {
    let cas = home.path().join("cas");
    fs::create_dir_all(cas.join("sha256")).unwrap();
    let mut records = Vec::new();
    for l in fixtures(sdk_id, "0.9.0") {
        let archive = l.archive().unwrap();
        let r = l.record(&archive, Time::now());
        fs::write(cas.join("sha256").join(&r.archive.sha256), archive).unwrap();
        records.push(r);
    }
    (cas, records)
}

/// A project from the templates with these dependencies and, when given, this src/main.rt or
/// src/lib.rt.
fn new_project(home: &Home, sdk: &SdkManifest, name: &str, kind: &str, deps: &BTreeMap<String, String>, source: &str) -> (PathBuf, Manifest) {
    let dir = rack_project::init(home.path(), name, kind, sdk).unwrap().path;
    let mut m = rack_project::read_manifest(&dir).unwrap();
    m.dependencies = deps.clone();
    fs::write(dir.join(rack_project::MANIFEST_FILE), rack_project::encode_manifest(&m).unwrap()).unwrap();
    fs::write(dir.join(rack_project::MODULE_FILE), rack_project::generate_module(&m, sdk).unwrap()).unwrap();
    fs::write(dir.join(rack_project::BUILD_FILE), rack_project::generate_build(&m).unwrap()).unwrap();
    if !source.is_empty() {
        fs::write(dir.join(if kind == "lib" { "src/lib.rt" } else { "src/main.rt" }), source).unwrap();
    }
    (dir, m)
}

fn staged(dir: &Path, m: &Manifest, sdk_dir: &Path, sdk: &SdkManifest, releases: Vec<rack_registry::Release>, cas: Option<PathBuf>) -> Staged {
    Staged {
        project: dir.into(),
        manifest: m.clone(),
        sdk_dir: sdk_dir.into(),
        sdk: sdk.clone(),
        releases,
        cas_dir: cas,
        jobs: 3,
        memory_mb: 8000,
        limits: test_limits(),
        overrides: BTreeMap::new(),
        expect: None,
    }
}

fn diagnostics(r: &Option<StagedRun>) -> String {
    r.as_ref().and_then(|r| r.outcome.as_ref()).map(|o| o.diagnostics.clone()).unwrap_or_default()
}

const DIAMOND_APP: &str = "//! Exits with the level of the rt_base that the graph selected.\n\n#[total]\nfn main() -> u8 {\n    rt_left::left()\n}\n\n#[test]\nfn both_sides_agree() {\n    assert!(rt_left::left() == rt_right::right());\n}\n";

// T04 and T06 on the real SDK: the diamond resolves to rt_base 1.1.0 (the largest requested
// minimum, not the newest 1.2.0), builds with every proof checked into a program that exits with
// 11, and its tests pass.
fn diamond_resolves_builds_and_tests() -> Outcome {
    let (s, sdk_dir, sdk) = real_sdk()?;
    let home = Home::new("diamond");
    let (cas, records) = fixture_packages(&home, &sdk.id);
    let deps: BTreeMap<String, String> = [("rt_left", "1.0.0"), ("rt_right", "1.0.0")].iter().map(|(n, v)| (n.to_string(), v.to_string())).collect();
    let (dir, m) = new_project(&home, &sdk, "app", "bin", &deps, DIAMOND_APP);
    let d = rack_registry::walk(&records, &deps, None).unwrap();
    let releases = d.releases.values().map(|r| rack_registry::Release { record: r.clone(), yanked: false }).collect();
    let st = staged(&dir, &m, &sdk_dir, &sdk, releases, Some(cas));
    let cancel = Cancel::new();
    let (run, err) = build_staged(&cancel, &s, &st, &home.path().join("out-build"));
    if let Err(e) = err {
        panic!("build: {e}\n{}", diagnostics(&run));
    }
    let run = run.unwrap();
    let graph: Vec<String> = run.graph.iter().map(|p| rack_registry::key(&p.name, &p.version)).collect();
    assert_eq!(graph.join(" "), "rt_base@1.1.0 rt_left@1.0.0 rt_right@1.0.0");
    assert!(run.artifacts.len() == 1 && run.events_log.is_some(), "artifacts {:?}, events {:?}", run.artifacts, run.events_log);
    let status = std::process::Command::new(&run.artifacts[0]).status().unwrap();
    assert_eq!(status.code(), Some(11), "the program exited with {status}, want status 11 (rt_base 1.1.0)");
    let (run, err) = test_staged(&cancel, &s, &st, &home.path().join("out-test"));
    if let Err(e) = err {
        panic!("test: {e}\n{}", diagnostics(&run));
    }
    let tests = run.unwrap().outcome.unwrap().tests;
    assert_eq!(tests.get("//:app_test").map(String::as_str), Some("PASSED"), "tests {tests:?}");
    Ok(())
}

// T06: a library from the template builds into its compiled crate; a false proof fails as a proof
// failure and a failing test as a test failure.
fn library_proofs_and_tests() -> Outcome {
    let (s, sdk_dir, sdk) = real_sdk()?;
    let home = Home::new("library");
    let (dir, m) = new_project(&home, &sdk, "rt_example", "lib", &BTreeMap::new(), "");
    let st = staged(&dir, &m, &sdk_dir, &sdk, vec![], None);
    let cancel = Cancel::new();
    let (run, err) = build_staged(&cancel, &s, &st, &home.path().join("out-build"));
    if let Err(e) = err {
        panic!("build: {e}\n{}", diagnostics(&run));
    }
    let artifacts = run.unwrap().artifacts;
    assert_eq!(artifacts.len(), LIBRARY_OUTPUTS.len(), "artifacts {artifacts:?}");
    for a in &artifacts {
        assert!(fs::metadata(a).is_ok_and(|m| m.is_file()), "{}", a.display());
    }
    let source = fs::read_to_string(dir.join("src/lib.rt")).unwrap();
    let false_proof = source.replacen("ensures { result ≡ specs.clamped value low high }", "ensures { result ≡ value }", 1);
    fs::write(dir.join("src/lib.rt"), false_proof).unwrap();
    let (run, err) = test_staged(&cancel, &s, &st, &home.path().join("out-false"));
    assert_eq!(err.as_ref().err().map(|e| e.code), Some(Code::ProofFailed), "a false proof: {err:?}\n{}", diagnostics(&run));
    let failing = source.replacen("assert!(clamp(42, 10, 100) == 42);", "assert!(clamp(42, 10, 100) == 43);", 1);
    fs::write(dir.join("src/lib.rt"), failing).unwrap();
    let (run, err) = test_staged(&cancel, &s, &st, &home.path().join("out-failing"));
    assert_eq!(err.as_ref().err().map(|e| e.code), Some(Code::TestFailed), "a failing test: {err:?}\n{}", diagnostics(&run));
    Ok(())
}
