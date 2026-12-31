//! Crates without tests: each command that gives a verdict builds one, says that it has no tests, and
//! refuses it when the compiler finds code of its tests that its sources do not show. Bazel is played
//! here, with the theorem file that Rattle's compiler leaves; tests/staged.rs has the real one.

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use rack_bazel::{Confine, RunResult, Spec};
use rack_failure::{Code, Result};
use rack_transport::Cancel;

use crate::workflow_test::{Fixture, lock_by_hand, want_code};
use crate::*;

pub(crate) const PLAIN: &str = "//! Seven.\n\n/// Seven.\n#[total]\npub fn seven() -> u8\n    ensures { result ≡ 7 }\n{\n    7\n}\n";
const TESTED: &str = "\n#[test]\nfn is_seven() {\n    assert!(seven() == 7);\n}\n";

/// What the compiler lists of the foreign contracts that a program takes on trust.
const LISTED: &str = "this verdict is conditional: it holds if these do\n\naxiom app::ffi::crc32, of the symbol `crc32`\n    #[total]\n    pub safe fn crc32(bytes: &[u8]) -> u32;\n\nNo theorem covers the executable.\n";

/// How a run of the played Bazel fails.
#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub(crate) enum Fails {
    #[default]
    Nothing,
    /// An action of this kind of this target.
    Action(&'static str, &'static str),
    /// An action of this kind of this target, which ended with this status and no answer.
    Ended(&'static str, &'static str, i32),
    /// The test target, whose harness ran.
    Test,
    /// The same action, once the kernel has ended a process for want of memory.
    ShortOfMemory(&'static str, &'static str),
    /// Bazel itself, in no action.
    Bazel,
    /// Nothing, but the user ended it.
    Cancelled,
}

/// Bazel as it answers for a project with no dependency: every target builds and every test passes.
#[derive(Clone, Default)]
pub(crate) struct Played {
    /// What the compiler writes as the theorem of the crate with its tests: nothing, when it has none.
    pub theorem: &'static str,
    /// What it writes of how far a program's verdict reaches, when it writes that file.
    pub reach: Option<&'static str>,
    /// What fails of each run but a resolution.
    pub fails: Fails,
    /// The command and targets of each run.
    pub ran: Arc<Mutex<Vec<String>>>,
    /// What Bazel's own cache held for each run that had one, or nothing where the run was to fill it.
    pub shared: Arc<Mutex<Vec<Option<String>>>>,
}

impl Confine for Played {
    fn run(&self, _: &Cancel, spec: &Spec) -> Result<RunResult> {
        let has = |word: &str| spec.command.iter().any(|w| w == word);
        if has("mod") {
            let graph = r#"{"key":"<root>","name":"","dependencies":[{"key":"rattle@_","name":"rattle","dependencies":[]}]}"#;
            spec.stdout.as_ref().unwrap().lock().unwrap().write_all(graph.as_bytes()).unwrap();
            return Ok(RunResult::default());
        }
        let targets: Vec<&str> = spec.command.iter().skip_while(|w| *w != "--").skip(1).map(String::as_str).collect();
        self.ran.lock().unwrap().push(format!("{} {}", if has("test") { "test" } else { "build" }, targets.join(" ")));
        for t in &targets {
            // The project's own, a member's (@NAME//:TARGET), or the program that rack links over a library.
            let (member, label) = t.split_once("//").unwrap();
            let (package, target) = label.split_once(':').unwrap();
            let folder = if member.is_empty() { PathBuf::from(package) } else { Path::new(".rack/members").join(member.trim_start_matches('@')).join(package) };
            let build = std::fs::read_to_string(spec.input.as_ref().unwrap().join(folder).join("BUILD.bazel")).unwrap();
            assert!(build.contains(&format!("name = \"{target}\"")), "{t} is no target of\n{build}");
        }
        if has("--disk_cache=/scratch/shared") {
            // The sandbox's init copies what is given into the scratch, where alone the run writes.
            let taken = spec.copies.get("shared").map(|from| {
                assert_eq!(from, "/given/shared");
                std::fs::read_to_string(spec.given["shared"].join("core")).unwrap()
            });
            self.shared.lock().unwrap().push(taken);
        }
        let write = |rel: String, body: &str| {
            let path = spec.export_dir.as_ref().unwrap().join(rel);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, body).unwrap();
        };
        let mut events = String::new();
        for t in targets.iter().filter(|_| has("test")).filter(|t| t.ends_with("_test")) {
            events.push_str(&format!("{{\"id\":{{\"testSummary\":{{\"label\":\"{t}\"}}}},\"testSummary\":{{\"overallStatus\":\"{}\"}}}}\n", if self.fails == Fails::Test { "FAILED" } else { "PASSED" }));
        }
        let failed = match self.fails {
            Fails::Action(label, kind) => Some((label, kind, 1)),
            Fails::ShortOfMemory(label, kind) => Some((label, kind, 137)),
            Fails::Ended(label, kind, status) => Some((label, kind, status)),
            _ => None,
        };
        if let Some((label, kind, status)) = failed {
            events.push_str(&format!("{{\"id\":{{}},\"action\":{{\"success\":false,\"exitCode\":1,\"label\":\"@@{label}\",\"type\":\"{kind}\",\"failureDetail\":{{\"spawn\":{{\"code\":\"NON_ZERO_EXIT\",\"spawnExitCode\":{status}}}}}}}}}\n"));
        }
        events.push_str("{\"id\":{},\"finished\":{}}\n");
        for log in &spec.logs {
            write(format!("logs/{log}"), if log == rack_bazel::EVENTS_LOG { &events } else { "ok      wire::is_seven\n1 passed, 0 failed\n" });
        }
        for r in &spec.results {
            assert!(!(has("test") && r.ends_with(".verdict.reach.json")), "a run of tests asks for {r}, and the compiler writes none for a test");
            match (r.ends_with(".verdict.reach.json"), self.reach) {
                (true, None) => {}
                (true, Some(reach)) => write(format!("results/{r}"), reach),
                _ if r.ends_with(".verdict.axioms") => write(format!("results/{r}"), LISTED),
                _ => write(format!("results/{r}"), if r.ends_with(".tests.theorem") { self.theorem } else { "built" }),
            }
        }
        for tree in spec.trees.iter().filter(|t| t.path == "shared") {
            write(format!("trees/{}/core", tree.path), "compiled once");
        }
        Ok(RunResult {
            exit_code: match self.fails {
                Fails::Nothing | Fails::Cancelled => 0,
                Fails::Test => 3,
                _ => 1,
            },
            oom_kills: matches!(self.fails, Fails::ShortOfMemory(..)).into(),
            cancelled: self.fails == Fails::Cancelled,
            ..RunResult::default()
        })
    }
}

/// A library of this source, locked.
pub(crate) fn library(f: &Fixture, source: &str) -> PathBuf {
    let dir = f.project("wire", "lib");
    std::fs::write(dir.join("src/lib.rt"), source).unwrap();
    write_generated(f, &dir);
    lock_by_hand(f, &dir);
    dir
}

/// What rack lock writes in BUILD.bazel for the sources as they are.
fn write_generated(f: &Fixture, dir: &Path) {
    let p = f.open(dir);
    let w = rack_project::Workspace::alone(rack_project::read_manifest(dir).unwrap(), vec![]).unwrap();
    let g = p.read_generated(&w, &generation_toolchain("0.1.0"), None).unwrap().remove(0);
    p.close().unwrap();
    std::fs::write(dir.join(rack_project::BUILD_FILE), g.want_build).unwrap();
}

pub(crate) fn with<T>(f: &Fixture, theorem: &'static str, run: impl Fn(&Env) -> T) -> (T, Vec<String>) {
    let played = Played { theorem, ..Played::default() };
    let sandbox = || Ok(Box::new(played.clone()) as Box<dyn Confine>);
    let result = run(&Env { sandbox: &sandbox, ..f.env() });
    let ran = played.ran.lock().unwrap().clone();
    (result, ran)
}

/// The registry's build of the library in `dir`, and the run of its tests.
fn registry(e: &Env, dir: &Path, cas: &Path) -> Result<(rack_publish::Proved, Option<rack_publish::Tested>)> {
    registry_sharing(e, dir, cas, None)
}

/// The same, with the toolchain's own libraries compiled once in the folder `shared`.
fn registry_sharing(e: &Env, dir: &Path, cas: &Path, shared: Option<&Path>) -> Result<(rack_publish::Proved, Option<rack_publish::Tested>)> {
    std::fs::create_dir_all(cas).unwrap();
    let inst = e.manager.use_toolchain(&Cancel::new(), "0.1.0").unwrap();
    let shared = shared.map(|folder| registry_shared(e, &inst, folder)).transpose()?;
    let req = rack_publish::CheckRequest { dir: dir.into(), toolchain: inst.manifest.clone(), releases: vec![], cas: cas.into() };
    let result = registry_prove(e, &inst, shared.as_deref(), None, &req).and_then(|proved| Ok((proved, registry_test(e, &inst, shared.as_deref(), None, &req)?)));
    inst.release().unwrap();
    result
}

// The toolchain's own libraries are compiled in a run that has no can in it, once for all the checks that share them, and
// each run of a check is given them to copy. A check that shares nothing has no such cache at all.
#[test]
fn registry_checks_share_the_toolchains_own_compiled_code() {
    let f = Fixture::new();
    let (one, other) = (library(&f, PLAIN), library(&f, &format!("{PLAIN}{TESTED}")));
    let played = Played::default();
    let sandbox = || Ok(Box::new(played.clone()) as Box<dyn Confine>);
    let e = Env { sandbox: &sandbox, ..f.env() };
    let took = || std::mem::take(&mut *played.shared.lock().unwrap());
    let folder = f.temp("shared");
    for dir in [&one, &other] {
        registry_sharing(&e, dir, &f.temp("cas"), Some(&folder)).unwrap();
    }
    let ran = std::mem::take(&mut *played.ran.lock().unwrap());
    assert_eq!(ran, ["build //:shared //:shared_test", "build //:wire", "build //:wire", "test //:wire //:wire_test"]);
    let compiled = || Some("compiled once".to_string());
    assert_eq!(took(), [None, compiled(), compiled(), compiled()]);
    // It is kept by the toolchain that compiled it, and nothing else is left beside it.
    let inst = f.manager.use_toolchain(&Cancel::new(), "0.1.0").unwrap();
    let left: Vec<_> = std::fs::read_dir(&folder).unwrap().map(|e| e.unwrap().file_name().into_string().unwrap()).collect();
    assert_eq!(left, std::slice::from_ref(&inst.record.archive_sha256));
    inst.release().unwrap();
    registry(&e, &one, &f.temp("cas")).unwrap();
    assert!(took().is_empty(), "a check that shares nothing had a cache");
}

#[test]
fn a_library_without_tests_is_tested_verified_prepared_and_checked() {
    let f = Fixture::new();
    let dir = library(&f, PLAIN);
    let build = std::fs::read_to_string(dir.join("BUILD.bazel")).unwrap();
    assert!(!build.contains("_test"), "{build}");

    let (r, ran) = with(&f, "", |e| test(e, &dir, &Pick::Here, false, None, false).unwrap());
    assert!(r.passed && r.tested == [Tested { name: "wire".into(), target: None, tests: vec![], left_out: 0, unchanged_since: None }], "{r:?}");
    assert_eq!(ran, ["build //:wire"]);

    let (refused, ran) = with(&f, "", |e| test(e, &dir, &Pick::Here, false, Some("is_seven"), false));
    want_code("a name of no test", refused, Code::InvalidArgument, "no test is named is_seven: wire has no tests");
    assert!(ran.is_empty(), "that it has none is on record: {ran:?}");
    std::fs::write(dir.join("src/lib.rt"), format!("{PLAIN}\n")).unwrap();
    let (refused, ran) = with(&f, "", |e| test(e, &dir, &Pick::Here, false, Some("is_seven"), false));
    want_code("a name of no test, after a change", refused, Code::InvalidArgument, "no test is named is_seven: wire has no tests");
    assert_eq!(ran, ["build //:wire"], "the proofs are checked before the name is refused");
    let (refused, ran) = with(&f, "", |e| test(e, &dir, &Pick::Here, false, Some("is seven"), false));
    want_code("what is no name", refused, Code::InvalidArgument, "\"is seven\" is no test's name");
    assert!(ran.is_empty(), "{ran:?}");

    let (r, ran) = with(&f, "", |e| verify(e, &dir, &Pick::Here, false, None).unwrap());
    let report = std::fs::read_to_string(r.trust_report_path).unwrap();
    assert!(report.contains("`wire` has no tests") && report.contains("built `//:wire` in") && !report.contains("wire_test"), "{report}");
    assert_eq!(ran, ["build //:wire"]);

    let out = f.temp("prepared");
    let (_, ran) = with(&f, "", |e| can_prepare(e, &dir, &[], &out).unwrap());
    assert!(out.exists());
    assert_eq!(ran, ["build //:wire"], "a library without tests is built once");

    let ((_, tested), ran) = with(&f, "", |e| registry(e, &dir, &f.temp("cas")).unwrap());
    assert!(tested.is_none(), "{tested:?}");
    assert_eq!(ran, ["build //:wire"], "the registry builds a library without tests once");
}

// A library that does not declare what its functions may do, as rack init makes it, is prepared, with a warning that names it, what the
// lack costs whoever uses it, and the file and the line to write. Written so, nothing more is said of it.
#[test]
fn a_library_whose_allowances_are_not_declared_is_prepared_with_a_warning() {
    let f = Fixture::new();
    let dir = library(&f, PLAIN);
    let prepare = |out: &str| {
        let out = f.temp(out);
        with(&f, "", |e| can_prepare(e, &dir, &[], &out).unwrap());
        assert!(out.exists());
        f.said()
    };
    let said = prepare("undeclared");
    let warned: Vec<&str> = said.lines().filter(|l| l.contains("specs/Allows.antt")).collect();
    let [warned] = warned[..] else { panic!("{said}") };
    for part in ["warning", "wire has no specs/Allows.antt", "cannot call them", "`pub mod Allows` in specs/Lib.antt", "(\"\", unrestricted)"] {
        assert!(warned.contains(part), "no {part:?} in: {warned}");
    }

    let from = said.find("from Prim.Native.String use String\n").expect("the file to write");
    let end = "allowances = [ (\"\", no_more) ]\n";
    let file = &said[from..from + said[from..].find(end).expect("its list") + end.len()];
    let whole = [rack_source::Allowed { path: String::new(), allowance: rack_source::Allowance::NoMore }];
    assert_eq!(rack_source::read_allowances(file).as_deref(), Ok(&whole[..]));
    assert!(include_str!("../../../docs/how-to/publish-a-can.md").contains(&format!("```antt\n{file}```")), "the guide shows another file than:\n{file}");
    std::fs::write(dir.join("specs/Allows.antt"), file).unwrap();
    let before = f.said().len();
    prepare("declared");
    assert!(!f.said()[before..].contains("Allows.antt"), "{}", f.said());
}

// A macro of another crate can write a test that the project's sources do not show. Its tests would not
// run, so nothing may pass.
#[test]
fn tests_that_only_the_compiler_finds_are_refused() {
    let f = Fixture::new();
    let dir = library(&f, PLAIN);
    let (theorem, says) = ("the theorem of a test", "wire has code for its tests, and its sources show no #[test]");
    want_code("rack test", with(&f, theorem, |e| test(e, &dir, &Pick::Here, false, None, false)).0, Code::TestFailed, says);
    want_code("rack verify", with(&f, theorem, |e| verify(e, &dir, &Pick::Here, false, None).map(|r| r.verified)).0, Code::TestFailed, says);
    let out = f.temp("prepared");
    want_code("rack can prepare", with(&f, theorem, |e| can_prepare(e, &dir, &[], &out).map(|_| ())).0, Code::TestFailed, says);
    assert!(!out.exists());
    want_code("the registry's check", with(&f, theorem, |e| registry(e, &dir, &f.temp("cas")).map(|_| ())).0, Code::TestFailed, says);
}

// A first test makes the generated files stale; locked again, the project has its test target.
#[test]
fn a_first_test_brings_the_test_target() {
    let f = Fixture::new();
    let dir = library(&f, PLAIN);
    std::fs::write(dir.join("src/lib.rt"), format!("{PLAIN}{TESTED}")).unwrap();
    want_code("a test since the lock", with(&f, "", |e| test(e, &dir, &Pick::Here, false, None, false)).0, Code::StaleLock, "BUILD.bazel are not what rack.toml and src/ generate: run `rack lock`");
    write_generated(&f, &dir);
    lock_by_hand(&f, &dir);
    let (r, ran) = with(&f, "a theorem", |e| test(e, &dir, &Pick::Here, false, None, false).unwrap());
    assert_eq!(r.tested, [Tested { name: "wire".into(), target: Some("//:wire_test".into()), tests: vec!["wire::is_seven".into()], left_out: 0, unchanged_since: None }]);
    assert_eq!(ran, ["test //:wire //:wire_test"]);
}

const FFI: &str = "unsafe extern \"C\" {\n    #[total]\n    pub safe fn abs(n: i32) -> i32;\n}\n";

// Nothing links a library, so a misspelled C library would be the first user's to find. Where the tests are linked there is no need for more,
// nor where there is no C.
#[test]
fn a_library_over_c_without_tests_is_linked_before_it_is_published() {
    let f = Fixture::new();
    for (source, want) in [(PLAIN.to_string(), "build //:wire"), (format!("{PLAIN}{FFI}"), "build //:wire //.rack/linked:wire_linked_test"), (format!("{PLAIN}{FFI}{TESTED}"), "build //:wire")] {
        let dir = library(&f, &source);
        let (_, ran) = with(&f, "", |e| can_prepare(e, &dir, &[], &f.temp("prepared")).unwrap());
        assert_eq!(ran[0], want, "{source}");
        let (_, ran) = with(&f, "", |e| registry(e, &dir, &f.temp("cas")).unwrap());
        assert_eq!(ran[0], want, "{source}");
        // Whoever builds it links what they build.
        let (_, ran) = with(&f, "", |e| build(e, &dir, &Pick::Here, false).unwrap());
        assert!(!ran[0].contains("linked"), "{ran:?}");
    }
}
