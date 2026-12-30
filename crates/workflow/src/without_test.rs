//! What a build, a test and a verify make of a library whose proofs are missing on this platform. Bazel is played here: it
//! leaves the proof results that Rattle's rules leave, by what the stage asks for; tests/e2e has the real one.

use std::collections::BTreeSet;
use std::fs;
use std::sync::{Arc, Mutex};

use rack_bazel::{Confine, KeptResults, RunResult, Spec};
use rack_failure::{Code, Result};
use rack_transport::Cancel;

use crate::proofs_test::{record_of, results_with};
use crate::workflow_test::{MacProject, told, want_code};
use crate::*;

/// The proof steps of a crate that Rattle's rules make, by what they write.
const STEPS: [&str; 3] = ["contracts", "theorem", "typing"];

/// One run of Bazel: its command line, and what the stage's packages say.
#[derive(Clone, Debug)]
struct Ran {
    line: String,
    build: String,
    /// The package that asks for the project's own proofs, where there is one.
    own: Option<String>,
}

#[derive(Clone, Default)]
struct Played(Arc<Mutex<Vec<Ran>>>);

impl Confine for Played {
    fn run(&self, _: &Cancel, spec: &Spec) -> Result<RunResult> {
        let has = |word: &str| spec.command.iter().any(|w| w == word);
        if has("mod") {
            let rattle = r#"{"key":"rattle@_","name":"rattle","dependencies":[]}"#;
            let wire = r#",{"key":"can.wire@1.0.0","name":"can.wire","dependencies":[{"key":"rattle@_","name":"rattle","unexpanded":true}]}"#;
            // As Bazel does, from the module that is staged.
            let module = fs::read_to_string(spec.input.as_ref().unwrap().join("MODULE.bazel")).unwrap();
            let graph = format!(r#"{{"key":"<root>","name":"","dependencies":[{rattle}{}]}}"#, if module.contains("can.wire") { wire } else { "" });
            spec.stdout.as_ref().unwrap().lock().unwrap().write_all(graph.as_bytes()).unwrap();
            return Ok(RunResult::default());
        }
        // The program itself, under rack run.
        if !has("build") && !has("test") {
            return Ok(RunResult { started: true, ..RunResult::default() });
        }
        let input = spec.input.as_ref().unwrap();
        let ran = Ran {
            line: spec.command.iter().skip_while(|w| !["build", "test"].contains(&w.as_str())).filter(|w| !w.starts_with("--") || *w == "--norun_validations").cloned().collect::<Vec<_>>().join(" "),
            build: fs::read_to_string(input.join("BUILD.bazel")).unwrap(),
            own: fs::read_to_string(input.join(".rack/own/BUILD.bazel")).ok(),
        };
        let out = spec.export_dir.as_ref().unwrap();
        let write = |rel: &str, body: &[u8]| {
            fs::create_dir_all(out.join(rel).parent().unwrap()).unwrap();
            fs::write(out.join(rel), body).unwrap();
        };
        let mut events = String::new();
        if has("test") {
            events.push_str("{\"id\":{\"testSummary\":{\"label\":\"//:app_test\"}},\"testSummary\":{\"overallStatus\":\"PASSED\"}}\n");
        }
        events.push_str("{\"id\":{},\"finished\":{}}\n");
        for log in &spec.logs {
            write(&format!("logs/{log}"), if log == rack_bazel::EVENTS_LOG { events.as_bytes() } else { b"ok      app::t\n1 passed, 0 failed\n" });
        }
        for r in &spec.results {
            let body = if r.ends_with(".reach.json") { r#"{"format": 1, "target": "aarch64-macos", "starts_threads": false, "notes": ["whole"]}"# } else if r.ends_with(".tests.theorem") && !ran.build.contains("rattle_test(") { "" } else { r };
            write(&format!("results/{r}"), body.as_bytes());
        }
        // A library's contracts are made for whoever is proved above it; the rest is made where its proofs are asked for.
        let wire = ran.own.as_ref().is_none_or(|own| own.contains("//:wire"));
        for (folder, name, steps) in [("", "app", &["theorem"][..]), ("external/can.wire+/", "wire", if wire { &STEPS[..] } else { &STEPS[..1] })] {
            for step in steps.iter().filter(|_| spec.gather.is_some()) {
                let (output, key) = (format!("{name}.{step}"), rack_registrytest::digest(format!("{name}.{step}").as_bytes()));
                let at = format!("gathered/{folder}{output}{}", rack_bazel::RECORD_SUFFIX);
                match spec.given.iter().find(|(_, dir)| dir.join(format!("{key}.tar")).exists()) {
                    Some((origin, _)) => write(&format!("{at}/{key}.taken"), KeptResults::inside(origin).as_bytes()),
                    None => write(&format!("{at}/{key}.tar"), &record_of(&key, &[&output])),
                }
            }
        }
        self.0.lock().unwrap().push(ran);
        Ok(RunResult::default())
    }
}

/// What a command on the Mac's project gives, the runs of Bazel and what rack said.
fn on<T>(p: &MacProject, run: impl Fn(&Env) -> T) -> (T, Vec<Ran>, String) {
    p.said.lock().unwrap().clear();
    let played = Played::default();
    let sandbox = || Ok(Box::new(played.clone()) as Box<dyn Confine>);
    let result = run(&Env { manager: &p.mac, sandbox: &sandbox, progress: told(&p.said), ..p.f.env() });
    let (ran, said) = (played.0.lock().unwrap().clone(), String::from_utf8(p.said.lock().unwrap().clone()).unwrap());
    (result, ran, said)
}

const WARNING: &str = "warning: wire 1.0.0: proved on Linux, not yet on macOS";

/// The whole of a project, whose program is proved as a whole.
fn assert_whole(built: &BuildResult, ran: &[Ran], said: &str) {
    assert!(built.proofs_checked && built.not_proved.is_empty() && built.built[0].verdict == Some(true), "{built:?}");
    assert!(ran.len() == 1 && ran[0].line == "build //:app" && ran[0].own.is_none() && !ran[0].build.contains("proved = False"), "{ran:?}");
    assert!(!said.contains("warning:"), "{said}");
}

// Nobody proved the library for a Mac: the project builds, with its own proofs and one warning by name, and says what is
// missing wherever its result is read. The program has the name that it has always.
#[test]
fn a_library_with_no_proofs_here_is_a_warning() {
    let p = MacProject::new();
    let (built, ran, said) = on(&p, |e| build(e, &p.dir, &Pick::Here, false).unwrap());
    assert_eq!(said.matches(WARNING).count(), 1, "{said}");
    assert!(said.contains("your own proofs checked, not those of wire"), "{said}");
    assert_eq!(built.not_proved, [NotProved { name: "wire".into(), version: "1.0.0".into(), platforms: vec!["linux-x86_64".into()], tests_alone: false }]);
    assert!(!built.proofs_checked && built.built[0].verdict == Some(false) && built.built[0].reach.is_none(), "{built:?}");
    assert!(built.built[0].artifact_path.ends_with("out/app") && built.built[0].artifact_path.is_file(), "{built:?}");
    let [ran] = &ran[..] else { panic!("{ran:?}") };
    assert_eq!(ran.line, "build --norun_validations //.rack/own:app //:app.unproved");
    let own = ran.own.as_ref().unwrap();
    assert!(own.contains("\"//:app\",\n        \"//:app.tests\",\n    ]") && !own.contains("wire"), "{own}");
    assert!(ran.build.contains("name = \"app.unproved\"") && ran.build.matches("proved = False").count() == 2, "the program beside it, and the tests' harness: {}", ran.build);
    let report: serde_json::Value = serde_json::from_slice(&fs::read(p.mac.dirs.homes().of(&p.dir).unwrap().at("reports").join(REPORT)).unwrap()).unwrap();
    assert_eq!(report["notProved"], serde_json::json!(["wire@1.0.0"]));

    let (tested, ran, said) = on(&p, |e| test(e, &p.dir, &Pick::Here, false, None, false).unwrap());
    assert!(tested.passed && tested.not_proved == built.not_proved && said.matches(WARNING).count() == 1, "{tested:?} {said}");
    assert_eq!(ran[0].line, "test --norun_validations //.rack/own:app //:app.unproved //:app_test");
    // rack run says it before the program starts, of one that is there too.
    let (_, _, said) = on(&p, |e| run(e, &p.dir, &Pick::Here, false, &[], Arc::new(Mutex::new(Vec::<u8>::new())), Arc::new(Mutex::new(Vec::<u8>::new()))));
    assert!(said.contains("uses the program built at") && said.contains("app as a whole is not proved, since wire is not: `rack verify`") && !said.contains("warning:"), "{said}");
    // Where nothing has changed the same program is used, and it is no more proved than it was.
    let (again, ran, said) = on(&p, |e| build(e, &p.dir, &Pick::Here, false).unwrap());
    assert!(ran.is_empty() && !said.contains("warning:"), "{ran:?} {said}");
    assert!(again.built[0].unchanged_since.is_some() && again.built[0].verdict == Some(false) && !again.proofs_checked && again.not_proved == built.not_proved, "{again:?}");
}

// What rack verify proved on this computer is taken in silence, and the program is proved as a whole again.
#[test]
fn what_verify_proved_here_is_taken_in_silence() {
    let p = MacProject::new();
    on(&p, |e| build(e, &p.dir, &Pick::Here, false).unwrap());
    let (_, ran, said) = on(&p, |e| verify(e, &p.dir, &Pick::Here, false, None).unwrap());
    assert!(ran[0].line == "build //:app //:app_test" && ran[0].own.is_none() && !said.contains("warning:"), "verify leaves nothing out: {ran:?} {said}");
    let (built, ran, said) = on(&p, |e| build(e, &p.dir, &Pick::Here, false).unwrap());
    assert!(said.contains("builds again: the proofs of wire are there now"), "{said}");
    assert_whole(&built, &ran, &said);
    let counts = built.results.unwrap();
    assert_eq!((counts.proved, counts.taken, counts.published), (0, 4, 0), "{counts:?}");
    let (tested, _, said) = on(&p, |e| test(e, &p.dir, &Pick::Here, false, None, false).unwrap());
    assert!(tested.not_proved.is_empty() && !said.contains("warning:"), "{said}");
    // Once the results are gone, what they proved is proved still, and what is new is not.
    on(&p, |e| proofs_remove(e, false).unwrap());
    let (built, ran, said) = on(&p, |e| build(e, &p.dir, &Pick::Here, false).unwrap());
    assert!(ran.is_empty() && built.proofs_checked && built.built[0].verdict == Some(true) && !said.contains("warning:"), "{built:?} {said}");
    let main = p.dir.join("src/main.rt");
    fs::write(&main, fs::read_to_string(&main).unwrap() + "\n// Changed.\n").unwrap();
    let (built, _, said) = on(&p, |e| build(e, &p.dir, &Pick::Here, false).unwrap());
    assert!(!built.proofs_checked && said.contains(WARNING), "{said}");
}

// A library whose proofs the registry has for this platform is no warning, and nothing is lost.
#[test]
fn a_library_that_is_proved_here_is_no_warning() {
    let p = MacProject::new();
    let (results, names) = results_with(&p.catalog.files[1].archive.sha256);
    p.prove(&p.report(&results));
    let (built, ran, said) = on(&p, |e| build(e, &p.dir, &Pick::Here, false).unwrap());
    assert_whole(&built, &ran, &said);
    let kept: BTreeSet<String> = fs::read_dir(p.mac.dirs.proofs().join(&p.catalog.files[1].archive.sha256).join("published")).unwrap().map(|e| e.unwrap().file_name().into_string().unwrap()).filter(|n| n.ends_with(".tar")).collect();
    assert_eq!(kept, names, "the registry's results are there for the build");
}

// Linux goes on as it was: the registry has the proofs of every library there.
#[test]
fn linux_is_as_it_was() {
    let p = MacProject::new();
    let played = Played::default();
    let sandbox = || Ok(Box::new(played.clone()) as Box<dyn Confine>);
    let e = Env { sandbox: &sandbox, ..p.f.env() };
    let built = build(&e, &p.dir, &Pick::Here, false).unwrap();
    let ran = played.0.lock().unwrap().clone();
    assert_whole(&built, &ran, &p.f.said());
}

const LINUX_ALONE: &str = "//! A can.\n#![targets(\"x86_64-linux\")]\npub fn f() {}\n";

// Rattle builds no can without its proofs on a platform that the can's source leaves out. Each such can is named at once, with
// those above it, whatever they say themselves, and Bazel does not start.
#[test]
fn a_can_that_names_other_platforms_alone_is_refused_before_the_build() {
    let library = |name: &str, below: &[(&str, &str)], source: &str| rack_registrytest::Library::new(name, "1.0.0", below, source.into(), &["0.1.0"]);
    let p = MacProject::of(LINUX_ALONE, &[library("cog", &[], &format!("\n{LINUX_ALONE}")), library("frame", &[("wire", "1.0.0")], "pub fn f() {}\n"), library("plain", &[], "pub fn f() {}\n")]);
    let refused = |what: &str, (result, ran, said): (Result<()>, Vec<Ran>, String)| {
        let e = result.expect_err(what);
        assert!(ran.is_empty() && !said.contains("warning:"), "{what}: {ran:?} {said}");
        assert_eq!((e.code, e.text("cans").unwrap(), e.text("target").unwrap()), (Code::Resolution, "cog@1.0.0,wire@1.0.0", "aarch64-macos"), "{what}: {e}");
        assert_eq!(
            e.message,
            "your project uses cans that do not support aarch64-macos. cog 1.0.0: line 3 of its src/lib.rt names x86_64-linux alone, in #![targets(…)]; wire 1.0.0, which frame 1.0.0 needs: line 2 of its src/lib.rt names x86_64-linux alone, in #![targets(…)]. The author of each has to add \"aarch64-macos\" to that line, in a new version",
            "{what}"
        );
    };
    refused("a build", on(&p, |e| build(e, &p.dir, &Pick::Here, false).map(|_| ())));
    refused("a test", on(&p, |e| test(e, &p.dir, &Pick::Here, false, None, false).map(|_| ())));
    let sink = || Arc::new(Mutex::new(Vec::<u8>::new()));
    refused("a run", on(&p, |e| run(e, &p.dir, &Pick::Here, false, &[], sink(), sink()).map(|_| ())));
}

// Beside a can with no proofs, one that is proved is compiled unproved all the same.
#[test]
fn a_proved_can_that_names_other_platforms_alone_is_refused_beside_one_without_proofs() {
    let p = MacProject::of(LINUX_ALONE, &[rack_registrytest::Library::new("plain", "1.0.0", &[], "pub fn f() {}\n".into(), &["0.1.0"])]);
    p.prove(&p.report(&results_with(&p.catalog.files[1].archive.sha256).0));
    let (result, ran, _) = on(&p, |e| build(e, &p.dir, &Pick::Here, false));
    want_code("wire is proved here, and plain is not", result, Code::Resolution, "wire 1.0.0: line 2");
    assert!(ran.is_empty(), "{ran:?}");
}

#[test]
fn a_can_that_names_other_platforms_alone_is_built_where_all_is_proved() {
    let p = MacProject::of(LINUX_ALONE, &[]);
    want_code("before it is proved", on(&p, |e| build(e, &p.dir, &Pick::Here, false)).0, Code::Resolution, "a can that does not support aarch64-macos. wire 1.0.0: line 2");
    on(&p, |e| verify(e, &p.dir, &Pick::Here, false, None).expect("verify leaves nothing out"));
    let (built, ran, said) = on(&p, |e| build(e, &p.dir, &Pick::Here, false).unwrap());
    assert_whole(&built, &ran, &said);
}

#[test]
fn a_can_that_names_this_platform_too_is_built_and_warned_of() {
    let p = MacProject::of("#![targets(\"x86_64-linux\", \"aarch64-macos\")]\npub fn f() {}\n", &[]);
    let (built, ran, said) = on(&p, |e| build(e, &p.dir, &Pick::Here, false).unwrap());
    assert!(built.not_proved.len() == 1 && ran.len() == 1 && said.matches(WARNING).count() == 1, "{built:?} {said}");
}

/// The program framed, which uses wire, with this source, among the cans of a Mac's registry.
fn framed(wire: &str, source: &str) -> MacProject {
    MacProject::of(wire, &[rack_registrytest::Library::new("framed", "1.0.0", &[("wire", "1.0.0")], source.into(), &["0.1.0"]).as_program(Default::default())])
}

const MAIN: &str = "fn main() {}\n";

// A program from the registry whose library has no proofs here is installed by the same rule as a project is built: with its own
// proofs and one warning by name. What is there says that it is not proved as a whole, until --verify proves everything.
#[test]
fn a_program_whose_library_has_no_proofs_here_is_installed_with_a_warning() {
    let p = framed("pub fn f() {}\n", MAIN);
    let with = |opts: InstallOptions| on(&p, |e| install(e, "framed", None, opts).unwrap());
    let (r, ran, said) = with(InstallOptions::default());
    assert_eq!(said.matches(WARNING).count(), 1, "{said}");
    assert!(said.contains("your own proofs checked, not those of wire") && r.installed && !r.proved, "{r:?} {said}");
    assert_eq!(r.not_proved, [NotProved { name: "wire".into(), version: "1.0.0".into(), platforms: vec!["linux-x86_64".into()], tests_alone: false }]);
    assert_eq!(ran.iter().map(|r| r.line.as_str()).collect::<Vec<_>>(), ["build --norun_validations //.rack/own:framed //:framed.unproved"]);
    assert!(r.command.ends_with("bin/framed") && r.command.is_file(), "{r:?}");

    let (again, ran, said) = with(InstallOptions::default());
    assert!(!again.installed && ran.is_empty() && !said.contains("warning:") && again.not_proved == r.not_proved, "{again:?} {said}");
    let listed = |p: &MacProject| on(p, |e| programs_list(e, None).unwrap()).0.remove(0);
    assert_eq!(listed(&p).not_proved, ["wire@1.0.0"]);

    let (whole, ran, said) = with(InstallOptions { verify: true, ..Default::default() });
    assert!(whole.installed && whole.proved && whole.not_proved.is_empty() && !said.contains("warning:"), "{whole:?} {said}");
    assert_eq!(ran[0].line, "build //:framed");
    assert!(listed(&p).not_proved.is_empty());
    // What it proved of wire is there for the next build, of any program.
    let (later, _, said) = with(InstallOptions { force: true, ..Default::default() });
    assert!(later.installed && later.not_proved.is_empty() && !said.contains("warning:"), "{later:?} {said}");
}

#[test]
fn a_program_whose_library_is_proved_here_is_installed_whole() {
    let p = framed("pub fn f() {}\n", MAIN);
    p.prove(&p.report(&results_with(&p.catalog.files[1].archive.sha256).0));
    let (r, ran, said) = on(&p, |e| install(e, "framed", None, InstallOptions::default()).unwrap());
    assert!(r.not_proved.is_empty() && ran[0].line == "build //:framed" && !said.contains("warning:"), "{r:?} {said}");
}

// The program's own source, or a library's that would be built without its proofs, leaves this platform out.
#[test]
fn a_program_that_leaves_this_platform_out_is_refused_before_it_is_built() {
    for (what, wire, main, says) in [
        ("its library", LINUX_ALONE.to_string(), MAIN.to_string(), "a can that does not support aarch64-macos. wire 1.0.0: line 2"),
        ("itself", "pub fn f() {}\n".into(), format!("#![targets(\"x86_64-linux\")]\n{MAIN}"), "framed 1.0.0 does not support aarch64-macos: line 1 of its src/main.rt names x86_64-linux alone"),
    ] {
        let p = framed(&wire, &main);
        let (r, ran, said) = on(&p, |e| install(e, "framed", None, InstallOptions::default()));
        want_code(what, r, Code::Resolution, says);
        assert!(ran.is_empty() && !said.contains("warning:"), "{what}: {ran:?} {said}");
    }
}

// A project's own program is installed as it is built.
#[test]
fn a_projects_program_is_installed_by_the_same_rule() {
    let p = MacProject::new();
    let with = |opts: InstallOptions| on(&p, |e| install_project(e, &p.dir, opts).unwrap()).0;
    let r = with(InstallOptions::default());
    assert!(r.installed && !r.proved && r.not_proved.len() == 1, "{r:?}");
    let r = with(InstallOptions { verify: true, ..Default::default() });
    assert!(r.proved && r.not_proved.is_empty(), "{r:?}");
}

// A library with no proofs here that the tests alone use costs the program nothing: it is proved as a whole, and only the harness
// of the tests is not. The warning says so, and what is there is told in the same way.
#[test]
fn a_can_of_the_tests_with_no_proofs_here_costs_the_program_no_verdict() {
    let p = MacProject::of_tests("pub fn f() {}\n", &[]);
    let of_tests = NotProved { name: "wire".into(), version: "1.0.0".into(), platforms: vec!["linux-x86_64".into()], tests_alone: true };
    let warning = format!("{WARNING}. Only your tests use it");
    let (built, ran, said) = on(&p, |e| build(e, &p.dir, &Pick::Here, false).unwrap());
    assert_eq!(said.matches(&warning).count(), 1, "{said}");
    assert!(built.built[0].verdict == Some(true) && built.built[0].reach.is_some() && built.not_proved == [of_tests], "{built:?}");
    let [ran] = &ran[..] else { panic!("{ran:?}") };
    assert_eq!(ran.line, "build --norun_validations //.rack/own:app //:app");
    let own = ran.own.as_ref().unwrap();
    assert!(own.contains("\"//:app\",\n        \"//:app.tests\",\n    ]") && !own.contains("wire"), "{own}");
    assert!(!ran.build.contains("app.unproved") && ran.build.matches("proved = False").count() == 1 && ran.build.contains("test_deps = [\n        \"@wire//:wire\""), "{}", ran.build);

    let (tested, ran, _) = on(&p, |e| test(e, &p.dir, &Pick::Here, false, None, false).unwrap());
    assert!(tested.passed && ran[0].line == "test --norun_validations //.rack/own:app //:app //:app_test", "{ran:?}");
    let (again, ran, _) = on(&p, |e| build(e, &p.dir, &Pick::Here, false).unwrap());
    assert!(ran.is_empty() && again.built[0].verdict == Some(true) && again.not_proved == built.not_proved, "{again:?}");
    let sink = || Arc::new(Mutex::new(Vec::<u8>::new()));
    let (_, _, said) = on(&p, |e| run(e, &p.dir, &Pick::Here, false, &[], sink(), sink()));
    assert!(said.contains("uses the program built at") && !said.contains("is not proved"), "{said}");
    let (installed, _, _) = on(&p, |e| install_project(e, &p.dir, InstallOptions::default()).unwrap());
    assert!(installed.not_proved.is_empty(), "{installed:?}");
}

// Whoever installs a program neither fetches nor proves the cans that only its tests need, and its tests, which need them, are no
// part of its build, whatever the source of those cans says and though they are gone from the registry. So it is offline too, where the
// cache holds none of them.
#[test]
fn an_installed_program_is_spared_the_cans_of_its_tests() {
    let source = format!("{MAIN}\n#[test]\nfn is_wired() {{\n    wire::f();\n}}\n");
    let mut program = rack_registrytest::Library::new("framed", "1.0.0", &[], source, &["0.1.0"]);
    program.test_deps.insert("wire".into(), "1.0.0".into());
    let p = MacProject::of(LINUX_ALONE, &[program.as_program(Default::default())]);
    let wire = &p.catalog.cans.iter().find(|c| c.name == "wire").unwrap().archive;
    p.f.origin.remove(&wire.url);
    for (offline, verify) in [(false, false), (false, true), (true, false), (true, true)] {
        let (r, ran, said) = on(&p, |e| install(e, "framed", None, InstallOptions { verify, force: true, offline, ..Default::default() }).unwrap());
        assert!(r.installed && r.not_proved.is_empty() && !said.contains("wire"), "{r:?} {said}");
        assert_eq!(ran.iter().map(|r| r.line.as_str()).collect::<Vec<_>>(), ["build --norun_validations //.rack/own:framed //:framed"]);
        let own = ran[0].own.as_ref().unwrap();
        assert!(own.contains("\"//:framed\",\n    ]") && !own.contains(".tests") && !ran[0].build.contains("wire"), "{own} {}", ran[0].build);
        assert!(!p.mac.dirs.cas().join("sha256").join(&wire.sha256).exists(), "its archive was fetched");
    }
}
