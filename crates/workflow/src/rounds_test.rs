//! The builds that a command takes a workspace's members in, one after another. Bazel is played here: it leaves the proof results
//! that Rattle's rules leave, by what the stage asks for, and takes those that it is given; crates/workflow/tests/staged.rs and
//! tests/e2e have the real one.

use std::collections::BTreeMap;
use std::fs;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use rack_bazel::{Confine, KeptResults, RunResult, Spec};
use rack_failure::{Code, Result};
use rack_registrytest::digest;
use rack_transport::Cancel;

use crate::members_test::{lock_by_hand, write};
use crate::proofs_test::record_of;
use crate::workflow_test::Fixture;
use crate::*;

/// Each member with whether it is large and what it uses, in the order that has dependencies first.
const MEMBERS: [(&str, bool, &[&str]); 5] = [("base", false, &[]), ("floor", true, &["base"]), ("mid", false, &["floor"]), ("top", true, &["mid"]), ("app", false, &["top"])];

fn workspace(f: &Fixture) -> PathBuf {
    let parent = f.temp("ws");
    let top = parent.join("ws");
    fs::create_dir_all(&top).unwrap();
    for (name, large, uses) in MEMBERS {
        let kind = if name == "app" { "bin" } else { "lib" };
        let dir = top.join(name);
        fs::rename(rack_project::init(&parent, name, kind, &generation_toolchain("0.1.0")).unwrap().path, &dir).unwrap();
        let mut m = rack_project::read_manifest(&dir).unwrap();
        m.dependencies = uses.iter().map(|d| (d.to_string(), "0.1.0".to_string())).collect();
        m.large = large;
        write(&dir, &m);
    }
    fs::write(top.join(rack_project::WORKSPACE_FILE), format!("schema = 1\nmembers = [{}]\n", MEMBERS.map(|(name, ..)| format!("{name:?}")).join(", "))).unwrap();
    lock_by_hand(f, &top);
    top
}

fn below(name: &str) -> Vec<&'static str> {
    let (own, _, uses) = MEMBERS.iter().find(|(n, ..)| *n == name).unwrap();
    uses.iter().flat_map(|u| below(u)).chain([*own]).collect()
}

/// One run of Bazel: its command and targets, the names of the folders that it was given, and each proof step with whether it ran.
#[derive(Clone, Debug, Default)]
struct Ran {
    line: String,
    given: Vec<String>,
    steps: BTreeMap<String, bool>,
}

impl Ran {
    fn proved(&self) -> Vec<&str> {
        self.steps.iter().filter(|(_, ran)| **ran).map(|(step, _)| step.as_str()).collect()
    }
}

#[derive(Clone, Default)]
struct Played {
    ran: Arc<Mutex<Vec<Ran>>>,
    /// The member whose theorem is false, and those whose tests fail.
    false_proof: Option<&'static str>,
    failing_tests: Vec<&'static str>,
    /// It says of the first step that it took it from the command's own folder, whatever that has.
    lies: bool,
    /// How many steps' results the scratch has room for, if it is small: the run ends with none left. mid's take the most of it.
    room: Option<usize>,
    /// The name that a run of the tests is for: the one test of each member is NAME::t.
    only: Option<&'static str>,
}

/// The key that a step's result has here: the step's own name.
fn key(step: &str) -> String {
    digest(step.as_bytes())
}

impl Confine for Played {
    fn run(&self, _: &Cancel, spec: &Spec) -> Result<RunResult> {
        let has = |word: &str| spec.command.iter().any(|w| w == word);
        if has("mod") {
            let node = |name: &str, uses: &[&str]| {
                let uses: String = uses.iter().map(|u| format!(r#",{{"key":"can.{u}@_","name":"can.{u}","dependencies":[],"unexpanded":true}}"#)).collect();
                format!(r#",{{"key":"can.{name}@_","name":"can.{name}","dependencies":[{{"key":"rattle@_","name":"rattle","dependencies":[],"unexpanded":true}}{uses}]}}"#)
            };
            let members: String = MEMBERS.iter().map(|(name, _, uses)| node(name, uses)).collect();
            let graph = format!(r#"{{"key":"<root>","name":"","dependencies":[{{"key":"rattle@_","name":"rattle","dependencies":[]}}{members}]}}"#);
            spec.stdout.as_ref().unwrap().lock().unwrap().write_all(graph.as_bytes()).unwrap();
            return Ok(RunResult::default());
        }
        let (input, out) = (spec.input.as_ref().unwrap(), spec.export_dir.as_ref().unwrap());
        let write = |rel: &str, body: &[u8]| {
            fs::create_dir_all(out.join(rel).parent().unwrap()).unwrap();
            fs::write(out.join(rel), body).unwrap();
        };
        let words: Vec<&String> = spec.command.iter().skip_while(|w| !["build", "test"].contains(&w.as_str())).filter(|w| !w.starts_with("--")).collect();
        let mut ran = Ran { line: words.iter().map(|w| w.as_str()).collect::<Vec<_>>().join(" "), given: spec.given.keys().cloned().collect(), steps: BTreeMap::new() };
        let (mut events, mut code, mut full) = (String::new(), 0, false);
        for (name, ..) in MEMBERS.iter().filter(|(name, ..)| words[1..].iter().any(|t| below(t[1..].split("//").next().unwrap()).contains(name))) {
            let build = fs::read_to_string(input.join(format!(".rack/members/{name}/BUILD.bazel"))).unwrap();
            let own = ["contracts", "theorem", "typing"].into_iter().filter(|step| *name != "app" || *step == "theorem").chain(if build.contains("has_tests = False") { None } else { Some("tests.theorem") });
            for step in own {
                let (output, folder) = (format!("{name}.{step}"), format!("gathered/external/can.{name}+"));
                let taken = spec.given.iter().find(|(_, dir)| dir.join(format!("{}.tar", key(&output))).exists()).map(|(given, _)| given.clone());
                let taken = if self.lies && ran.steps.is_empty() { Some("now".to_string()) } else { taken };
                ran.steps.insert(output.clone(), taken.is_none());
                if self.room.is_some_and(|room| ran.steps.len() > room) {
                    write(rack_bazel::SIZES, format!(r#"{{"rattle+":{},"can.base+":{},"can.mid+":{}}}"#, 3u64 << 30, 2u64 << 30, 6u64 << 30).as_bytes());
                    (code, full) = (1, true);
                    break;
                }
                if taken.is_none() && step == "theorem" && self.false_proof == Some(name) {
                    events.push_str(&format!("{{\"id\":{{\"actionCompleted\":{{}}}},\"action\":{{\"success\":false,\"label\":\"@@can.{name}+//:{name}\",\"type\":\"RattleTheorem\",\"exitCode\":1,\"failureDetail\":{{\"message\":\"no\",\"spawn\":{{\"code\":\"NON_ZERO_EXIT\",\"spawnExitCode\":1}}}}}}}}\n"));
                    code = 1;
                    break;
                }
                if spec.gather.is_some() {
                    match taken {
                        Some(given) => write(&format!("{folder}/{output}{}/{}.taken", rack_bazel::RECORD_SUFFIX, key(&output)), KeptResults::inside(&given).as_bytes()),
                        None => write(&format!("{folder}/{output}{}/{}.tar", rack_bazel::RECORD_SUFFIX, key(&output)), &record_of(&key(&output), &[&output])),
                    }
                }
            }
            if code != 0 {
                break;
            }
        }
        if has("test") && code == 0 {
            for target in words[1..].iter().filter(|t| t.ends_with("_test")) {
                let name = target[1..].split("//").next().unwrap();
                write(&format!("logs/workspace/bazel-bin/external/can.{name}+/{name}.tests.test-list"), format!("0 {name}::t \n").as_bytes());
                let fails = self.failing_tests.contains(&name);
                let runs = self.only.is_none_or(|only| format!("{name}::t").contains(only));
                let status = if fails { "FAILED" } else { "PASSED" };
                events.push_str(&format!("{{\"id\":{{\"testSummary\":{{\"label\":\"@@can.{name}+//:{name}_test\"}}}},\"testSummary\":{{\"overallStatus\":\"{status}\"}}}}\n"));
                let log = if !runs { "no test here has the name\n0 passed, 0 failed\n".to_string() } else if fails { format!("FAILED  {name}::t: panicked\n0 passed, 1 failed\n") } else { format!("ok      {name}::t\n1 passed, 0 failed\n") };
                write(&format!("logs/workspace/bazel-testlogs/external/can.{name}+/{name}_test/test.log"), log.as_bytes());
                code = if fails { 3 } else { code };
            }
        }
        events.push_str("{\"id\":{},\"finished\":{}}\n");
        write(&format!("logs/{}", rack_bazel::EVENTS_LOG), events.as_bytes());
        for r in spec.results.iter().filter(|_| code == 0) {
            write(&format!("results/{r}"), r.as_bytes());
        }
        self.ran.lock().unwrap().push(ran);
        Ok(RunResult { exit_code: code, least_room: full.then_some(0), ..RunResult::default() })
    }
}

/// What a command gives with Bazel played so, and the runs of Bazel.
fn on<T>(f: &Fixture, played: Played, run: impl Fn(&Env) -> T) -> (T, Vec<Ran>) {
    let sandbox = || Ok(Box::new(played.clone()) as Box<dyn Confine>);
    let result = run(&Env { sandbox: &sandbox, ..f.env() });
    let ran = played.ran.lock().unwrap().clone();
    (result, ran)
}

fn lines(ran: &[Ran]) -> Vec<&str> {
    ran.iter().map(|r| r.line.as_str()).collect()
}

/// Every step that any of the runs proved, each as often as it was.
fn proved(ran: &[Ran]) -> Vec<&str> {
    let mut all: Vec<&str> = ran.iter().flat_map(Ran::proved).collect();
    all.sort();
    all
}

const EVERY: [&str; 18] = [
    "app.tests.theorem", "app.theorem", "base.contracts", "base.tests.theorem", "base.theorem", "base.typing", "floor.contracts", "floor.tests.theorem", "floor.theorem", "floor.typing", "mid.contracts",
    "mid.tests.theorem", "mid.theorem", "mid.typing", "top.contracts", "top.tests.theorem", "top.theorem", "top.typing",
];

// Each large member has a build of its own, after what it uses; what a build proved is given to those after it, so nothing is proved
// twice, whatever the user's store holds.
#[test]
fn a_large_member_has_a_build_of_its_own() {
    let f = Fixture::that_takes_results();
    let top = workspace(&f);
    let (built, ran) = on(&f, Played::default(), |e| build(e, &top, &Pick::All, false).unwrap());
    assert_eq!(lines(&ran), ["build @base//:base", "build @floor//:floor", "build @mid//:mid", "build @top//:top", "build @app//:app"]);
    assert_eq!(proved(&ran), EVERY);
    assert_eq!(built.built.iter().map(|b| b.name.as_str()).collect::<Vec<_>>(), ["base", "floor", "mid", "top", "app"]);
    assert_eq!(built.results.unwrap(), Counts { proved: EVERY.len(), ..Counts::default() }, "a result of an earlier build of the command is no taken one");
    assert!(ran.iter().all(|r| r.given == ["imported", "now", "own", "published"]), "{ran:?}");
    assert!(f.said().contains("build 2 of 5: floor"), "{}", f.said());
    let report: serde_json::Value = serde_json::from_slice(&fs::read(f.at(&top, "reports").join(REPORT)).unwrap()).unwrap();
    assert_eq!(report["steps"].as_array().unwrap().len(), EVERY.len());

    // With none of it on record as built, but the results kept: the large members below are known to be proved.
    let source = top.join("app/src/main.rt");
    fs::write(&source, fs::read_to_string(&source).unwrap() + "// more\n").unwrap();
    let (_, ran) = on(&f, Played::default(), |e| build(e, &top, &Pick::Member("app".into()), false).unwrap());
    assert_eq!(lines(&ran), ["build @app//:app"]);
}

// The five of them have 18 steps, and none has more than 14 with those of what it uses: they do not fit a scratch for 15 together, and
// one after another they do, whichever command takes them.
#[test]
fn a_workspace_larger_than_one_scratch_is_proved() {
    let small = || Played { room: Some(15), ..Played::default() };
    let passes = |f: &Fixture, top: &std::path::Path| {
        let ran = [on(f, small(), |e| build(e, top, &Pick::All, false).map(drop)), on(f, small(), |e| verify(e, top, &Pick::All, false, None).map(drop)), on(f, small(), |e| test(e, top, &Pick::All, false, None, false).map(drop))];
        ran.map(|(result, ran)| (result, ran.iter().map(|r| r.steps.len()).max().unwrap()))
    };
    let f = Fixture::that_takes_results();
    for (result, most) in passes(&f, &workspace(&f)) {
        result.unwrap();
        assert!(most <= 14, "{most} steps in one scratch");
    }
    // With no member large they share one, which they fill.
    let f = Fixture::that_takes_results();
    let top = workspace(&f);
    none_large(&f, &top);
    for (result, _) in passes(&f, &top) {
        let e = result.unwrap_err();
        assert_eq!((e.code, e.text("limit")), (Code::Unfinished, Some(rack_bazel::SCRATCH)), "{e}");
        assert_eq!(e.hinted(), Some("of your members, mid takes most of it, 6.0 GiB. Put `large = true` in mid/rack.toml, above [dependencies], and run `rack lock`: it then has a build of its own"));
    }
}

/// Takes the key `large` from every member.
fn none_large(f: &Fixture, top: &std::path::Path) {
    for (name, ..) in MEMBERS {
        let mut m = rack_project::read_manifest(&top.join(name)).unwrap();
        m.large = false;
        write(&top.join(name), &m);
    }
    lock_by_hand(f, top);
}

// One member alone, nothing of those below it kept: the large ones are proved first, each in a build of its own and without its tests.
#[test]
fn a_member_has_the_large_ones_below_it_proved_first() {
    let f = Fixture::that_takes_results();
    let top = workspace(&f);
    let (built, ran) = on(&f, Played::default(), |e| build(e, &top, &Pick::Member("app".into()), false).unwrap());
    assert_eq!(lines(&ran), ["build @floor//:floor", "build @top//:top", "build @app//:app"]);
    let without_tests: Vec<&str> = EVERY.into_iter().filter(|s| !s.contains(".tests.") || s.starts_with("app.")).collect();
    assert_eq!(proved(&ran), without_tests);
    assert_eq!((built.built.len(), built.tests_not_proved.len()), (1, 4));
    assert!(f.said().contains("build 1 of 3: floor, without its tests"), "{}", f.said());
    // A change of floor's own files has it proved again, and what is above it, in as many builds.
    let source = top.join("floor/src/lib.rt");
    fs::write(&source, fs::read_to_string(&source).unwrap() + "// more\n").unwrap();
    let (_, ran) = on(&f, Played::default(), |e| build(e, &top, &Pick::Member("app".into()), false).unwrap());
    assert_eq!(lines(&ran), ["build @floor//:floor", "build @top//:top", "build @app//:app"]);
}

// rack verify proves every member itself, once, and is given nothing of the user's store, not even a false result under its right key.
#[test]
fn a_check_from_scratch_takes_only_what_the_same_command_proved() {
    let f = Fixture::that_takes_results();
    let top = workspace(&f);
    on(&f, Played::default(), |e| build(e, &top, &Pick::All, false).unwrap());
    let (verified, ran) = on(&f, Played::default(), |e| verify(e, &top, &Pick::All, false, None).unwrap());
    assert_eq!(ran.len(), 5);
    assert!(ran.iter().all(|r| r.given == ["now"]), "{ran:?}");
    assert_eq!(proved(&ran), EVERY);
    let report = fs::read_to_string(&verified.trust_report_path).unwrap();
    assert!(report.contains("It was proved in 5 builds, one after another. A build took from those before it what they had proved, and no result of an earlier command, imported or published."), "{report}");
    let (_, ran) = on(&f, Played::default(), |e| verify(e, &top, &Pick::Member("base".into()), false, None).unwrap());
    assert_eq!(ran.len(), 1);
    let report = fs::read_to_string(&verified.trust_report_path).unwrap();
    assert!(!report.contains("builds, one after another"), "{report}");
    // One that a build says it took, and that this command did not prove.
    let (e, ran) = on(&f, Played { lies: true, ..Played::default() }, |e| verify(e, &top, &Pick::All, false, None).unwrap_err());
    assert!(e.code == Code::Integrity && e.to_string().contains("took a result that this command did not prove") && ran.len() == 1, "{e}");
}

// The third of five fails: those before it are built and on record, it and those above it are not, and the error names the rest.
#[test]
fn a_build_that_fails_leaves_those_before_it() {
    let f = Fixture::that_takes_results();
    let top = workspace(&f);
    let (e, ran) = on(&f, Played { false_proof: Some("mid"), ..Played::default() }, |e| build(e, &top, &Pick::All, false).unwrap_err());
    assert!(e.code == Code::ProofFailed && e.to_string().contains("@mid//:mid") && ran.len() == 3, "{e}");
    assert_eq!(e.text(NOT_BUILT), Some("top,app"));
    let (built, ran) = on(&f, Played::default(), |e| build(e, &top, &Pick::All, false).unwrap());
    assert_eq!(lines(&ran), ["build @mid//:mid", "build @top//:top", "build @app//:app"]);
    assert_eq!(built.built.iter().map(|b| b.unchanged_since.is_some()).collect::<Vec<_>>(), [true, true, false, false, false]);
    assert!(proved(&ran).iter().all(|s| !s.starts_with("base.") && !s.starts_with("floor.")), "{ran:?}");
    let e = on(&f, Played { false_proof: Some("floor"), ..Played::default() }, |e| verify(e, &top, &Pick::All, false, None).unwrap_err()).0;
    assert_eq!((e.code, e.text(NOT_BUILT)), (Code::ProofFailed, Some("mid,top,app")));
}

// rack test proves what others need of the large members first, where none of the project's code runs, and keeps that; then it runs
// the tests, and one that fails does not keep the others from running.
#[test]
fn tests_run_after_what_others_need_is_proved() {
    let f = Fixture::that_takes_results();
    let top = workspace(&f);
    let (tested, ran) = on(&f, Played::default(), |e| test(e, &top, &Pick::All, false, None, false).unwrap());
    assert_eq!(
        lines(&ran),
        [
            "build @floor//:floor", "build @top//:top", "test @base//:base @base//:base_test", "test @floor//:floor @floor//:floor_test", "test @mid//:mid @mid//:mid_test", "test @top//:top @top//:top_test",
            "test @app//:app @app//:app_test",
        ]
    );
    assert_eq!(proved(&ran), EVERY);
    assert_eq!(tested.tested.iter().map(|t| (t.name.as_str(), t.tests.len())).collect::<Vec<_>>(), [("base", 1), ("floor", 1), ("mid", 1), ("top", 1), ("app", 1)]);
    let logs = |name: &str| f.at(&top, "reports").join(format!("test.{name}.log")).exists();
    assert!(["base", "floor", "mid", "top", "app"].into_iter().all(logs), "each build's logs stay");

    let (e, ran) = on(&f, Played { failing_tests: vec!["base", "top"], ..Played::default() }, |e| test(e, &top, &Pick::All, false, None, true).unwrap_err());
    assert!(e.code == Code::TestFailed && e.to_string().contains("tests failed: @base//:base_test failed, @top//:top_test failed"), "{e}");
    assert_eq!((e.failures.len(), ran.len()), (2, 5), "{e:?}");
}

// What is said of the tests by a name does not depend on how many builds there were: a member none of whose tests has it is told
// with those that did not run, and a name that no test has at all is refused with every test there is.
#[test]
fn a_name_is_matched_against_the_tests_of_every_build() {
    let answers = |large: bool| {
        let f = Fixture::that_takes_results();
        let top = workspace(&f);
        if !large {
            none_large(&f, &top);
        }
        let by = |name: &'static str| on(&f, Played { only: Some(name), ..Played::default() }, |e| test(e, &top, &Pick::All, false, Some(name), false)).0;
        let found = by("mid::t").unwrap().tested.into_iter().map(|t| (t.name, t.target.is_some(), t.tests, t.left_out)).collect::<Vec<_>>();
        let refused = by("nowhere").unwrap_err();
        (found, refused.code, refused.to_string())
    };
    let (found, code, refused) = answers(true);
    assert_eq!(found.iter().map(|(name, _, tests, left_out)| (name.as_str(), tests.len(), *left_out)).collect::<Vec<_>>(), [("base", 0, 1), ("floor", 0, 1), ("mid", 1, 0), ("top", 0, 1), ("app", 0, 1)]);
    assert!(code == Code::InvalidArgument && refused.contains("no test of base, floor, mid, top, app has nowhere in its name; there are: ") && refused.contains("app::t"), "{refused}");
    assert_eq!((found, code, refused), answers(false), "in one build");
}

// Tests that failed in an earlier build are told with the proof that is false in a later one, whose failure it is.
#[test]
fn a_false_proof_does_not_hide_the_tests_that_failed_before_it() {
    let f = Fixture::that_takes_results();
    let top = workspace(&f);
    // app's own proofs are first needed by its own build, after the tests of the others.
    let (e, _) = on(&f, Played { failing_tests: vec!["base"], false_proof: Some("app"), ..Played::default() }, |e| test(e, &top, &Pick::All, false, None, false).unwrap_err());
    assert!(e.code == Code::ProofFailed && e.to_string().contains("@app//:app") && e.to_string().contains("@base//:base_test failed"), "{e}");
    assert!(e.failures.iter().any(|f| matches!(f, rack_failure::Failure::Test { name, .. } if name == "base::t")), "{e:?}");
}

// Where no member is large, or the toolchain cannot take results, one build takes them all, as ever.
#[test]
fn a_workspace_with_no_large_member_is_built_at_once() {
    let at_once = |f: &Fixture, large: bool| {
        let top = workspace(f);
        if !large {
            none_large(f, &top);
        }
        let ran = [on(f, Played::default(), |e| build(e, &top, &Pick::All, false).map(|_| ())), on(f, Played::default(), |e| verify(e, &top, &Pick::All, false, None).map(|_| ())), on(f, Played::default(), |e| test(e, &top, &Pick::All, false, None, false).map(|_| ()))];
        for (result, ran) in ran {
            result.unwrap();
            assert_eq!(ran.len(), 1, "{ran:?}");
        }
        assert!(!f.said().contains("build 1 of"), "{}", f.said());
    };
    at_once(&Fixture::that_takes_results(), false);
    at_once(&Fixture::new(), true);
}
