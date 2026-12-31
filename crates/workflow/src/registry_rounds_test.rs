//! The registry's check of a can that uses large ones: each of those is proved in a build of its own, before the can. Bazel is played here: it leaves
//! the proof results that Rattle's rules leave, by what is asked for, and takes those that it is given.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use rack_bazel::{Confine, KeptResults, RunResult, Spec};
use rack_failure::{Code, Result};
use rack_registrytest::{Library, digest};
use rack_transport::Cancel;

use crate::proofs_test::record_of;
use crate::workflow_test::{Fixture, lock_by_hand, want_code};
use crate::*;

/// The cans, with whether each is large and what it uses. high uses low through mid, which is small. The tests of app, the crate that is checked, use
/// probe, which uses low too.
const CANS: [(&str, bool, &[&str]); 4] = [("low", true, &[]), ("mid", false, &["low"]), ("high", true, &["mid"]), ("probe", true, &["low"])];

/// One run of Bazel: its command and targets, and each proof step with the folder that its result was taken from, if it did not run.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Ran {
    pub line: String,
    pub steps: BTreeMap<String, Option<String>>,
}

impl Ran {
    pub fn proved(&self) -> Vec<&str> {
        self.steps.iter().filter(|(_, taken)| taken.is_none()).map(|(step, _)| step.as_str()).collect()
    }
}

/// Bazel, which reads what each crate uses from the stage.
#[derive(Clone, Default)]
pub(crate) struct Played {
    pub ran: Arc<Mutex<Vec<Ran>>>,
    /// The first step says that it took its result from the command's own folder, whatever that has.
    pub lies: bool,
    /// The crates whose theorem is false.
    pub false_proofs: Vec<&'static str>,
}

/// The cans that a MODULE.bazel names, each with its version and whether the tests alone use it, by the crate's BUILD.bazel.
fn uses(module: &str, build: &str) -> Vec<(String, String, bool)> {
    let of_tests = build.split_once("test_deps = [").and_then(|(_, rest)| rest.split_once(']')).map_or("", |(list, _)| list);
    let field = |call: &str, name: &str| Some(call.split_once(&format!("{name} = \""))?.1.split_once('"')?.0.to_string());
    let calls = module.split("bazel_dep(").skip(1).filter_map(|call| call.split_once(')')).map(|(call, _)| call);
    let named = |call| Some((field(call, "name")?.strip_prefix("can.")?.to_string(), field(call, "version")?));
    calls.filter_map(named).map(|(name, version)| (of_tests.contains(&format!("\"@{name}//:")), name, version)).map(|(tests, name, version)| (name, version, tests)).collect()
}

/// What Bazel reads: the crate in the stage and the cans of the registry there.
struct Read<'a>(&'a Path);

impl Read<'_> {
    fn root(&self) -> (String, Vec<(String, String, bool)>) {
        let module = fs::read_to_string(self.0.join("MODULE.bazel")).unwrap();
        (module.split_once("can.").unwrap().1.split_once('"').unwrap().0.to_string(), uses(&module, &fs::read_to_string(self.0.join("BUILD.bazel")).unwrap()))
    }

    fn of(&self, name: &str) -> Vec<(String, String, bool)> {
        let versions = self.0.join(format!(".rack/registry/modules/can.{name}"));
        let mut all: Vec<PathBuf> = fs::read_dir(&versions).unwrap().map(|e| e.unwrap().path().join("MODULE.bazel")).filter(|p| p.exists()).collect();
        all.sort();
        uses(&fs::read_to_string(all.last().unwrap()).unwrap(), "")
    }

    fn below(&self, name: &str) -> BTreeSet<String> {
        self.of(name).iter().flat_map(|(n, ..)| self.below(n)).chain([name.to_string()]).collect()
    }

    /// The module graph: each can in full where it is first met.
    fn graph(&self) -> String {
        fn node(read: &Read, (name, version, _): &(String, String, bool), met: &mut BTreeSet<String>) -> String {
            if !met.insert(name.clone()) {
                return format!(r#",{{"key":"can.{name}@{version}","name":"can.{name}","dependencies":[],"unexpanded":true}}"#);
            }
            let below: String = read.of(name).iter().map(|d| node(read, d, met)).collect();
            format!(r#",{{"key":"can.{name}@{version}","name":"can.{name}","dependencies":[{{"key":"rattle@_","name":"rattle","dependencies":[],"unexpanded":true}}{below}]}}"#)
        }
        let mut met = BTreeSet::new();
        let cans: String = self.root().1.iter().map(|d| node(self, d, &mut met)).collect();
        format!(r#"{{"key":"<root>","name":"","dependencies":[{{"key":"rattle@_","name":"rattle","dependencies":[]}}{cans}]}}"#)
    }
}

impl Confine for Played {
    fn run(&self, _: &Cancel, spec: &Spec) -> Result<RunResult> {
        let has = |word: &str| spec.command.iter().any(|w| w == word);
        let read = Read(spec.input.as_ref().unwrap());
        if has("mod") {
            spec.stdout.as_ref().unwrap().lock().unwrap().write_all(read.graph().as_bytes()).unwrap();
            return Ok(RunResult::default());
        }
        let out = spec.export_dir.as_ref().unwrap();
        let write = |rel: &str, body: &[u8]| {
            fs::create_dir_all(out.join(rel).parent().unwrap()).unwrap();
            fs::write(out.join(rel), body).unwrap();
        };
        let targets: Vec<&str> = spec.command.iter().skip_while(|w| *w != "--").skip(1).map(String::as_str).collect();
        let (root, direct) = read.root();
        let (mut wanted, mut steps) = (BTreeSet::new(), vec![]);
        for t in &targets {
            let tests = t.ends_with("_test");
            match t.strip_prefix("@@can.") {
                Some(can) => wanted.extend(read.below(can.split_once('+').unwrap().0)),
                None => {
                    wanted.extend(direct.iter().filter(|(.., of_tests)| tests || !of_tests).flat_map(|(n, ..)| read.below(n)));
                    steps.push(format!("{root}.{}theorem", if tests { "tests." } else { "" }));
                }
            }
        }
        steps.splice(0..0, wanted.iter().map(|can| format!("{can}.theorem")));
        let mut ran = Ran { line: format!("{} {}", if has("test") { "test" } else { "build" }, targets.join(" ")), steps: BTreeMap::new() };
        let (mut events, mut code) = (String::new(), 0);
        for step in steps {
            let key = digest(step.as_bytes());
            let taken = spec.given.iter().find(|(_, dir)| dir.join(format!("{key}.tar")).exists()).map(|(given, _)| given.clone());
            let taken = if self.lies && ran.steps.is_empty() { Some("now".into()) } else { taken };
            let crate_ = step.split('.').next().unwrap();
            let own = crate_ == root;
            let proves = taken.is_none();
            if spec.gather.is_some() {
                let folder = if own { "gathered".to_string() } else { format!("gathered/external/can.{crate_}+") };
                match &taken {
                    Some(given) => write(&format!("{folder}/{step}{}/{key}.taken", rack_bazel::RECORD_SUFFIX), KeptResults::inside(given).as_bytes()),
                    None => write(&format!("{folder}/{step}{}/{key}.tar", rack_bazel::RECORD_SUFFIX), &record_of(&key, &[&step])),
                }
            }
            if proves && self.false_proofs.contains(&crate_) {
                let label = if own { format!("//:{crate_}") } else { format!("can.{crate_}+//:{crate_}") };
                events.push_str(&format!("{{\"id\":{{\"actionCompleted\":{{}}}},\"action\":{{\"success\":false,\"label\":\"@@{label}\",\"type\":\"RattleTheorem\",\"exitCode\":1,\"failureDetail\":{{\"message\":\"no\",\"spawn\":{{\"code\":\"NON_ZERO_EXIT\",\"spawnExitCode\":1}}}}}}}}\n"));
                code = 1;
            }
            ran.steps.insert(step, taken);
        }
        for t in targets.iter().filter(|t| t.ends_with("_test")) {
            events.push_str(&format!("{{\"id\":{{\"testSummary\":{{\"label\":\"{t}\"}}}},\"testSummary\":{{\"overallStatus\":\"PASSED\"}}}}\n"));
        }
        events.push_str("{\"id\":{},\"finished\":{}}\n");
        for log in &spec.logs {
            write(&format!("logs/{log}"), if log == rack_bazel::EVENTS_LOG { events.as_bytes() } else { b"ok      it::t\n1 passed, 0 failed\n" });
        }
        for r in spec.results.iter().filter(|_| code == 0) {
            write(&format!("results/{r}"), b"built");
        }
        self.ran.lock().unwrap().push(ran);
        Ok(RunResult { exit_code: code, ..RunResult::default() })
    }
}

/// The library app, which uses high, and whose tests use probe, in a registry that has the cans, `large` as [`CANS`] says or none.
fn app(f: &Fixture, large: bool) -> PathBuf {
    let cans = CANS.map(|(name, is, uses)| {
        let uses: Vec<(&str, &str)> = uses.iter().map(|u| (*u, "1.0.0")).collect();
        Library { large: is && large, ..Library::new(name, "1.0.0", &uses, "/// One.\npub fn one() -> u8 { 1 }\n".into(), &["0.1.0"]) }
    });
    f.publish(&cans);
    let dir = f.project("app", "lib");
    let mut m = rack_project::read_manifest(&dir).unwrap();
    m.dependencies.insert("high".into(), "1.0.0".into());
    m.test_dependencies.insert("probe".into(), "1.0.0".into());
    crate::members_test::write(&dir, &m);
    lock_by_hand(f, &dir);
    dir
}

/// What the registry's build and the run of the tests gave, and each run of Bazel.
type Checked = (rack_publish::Proved, Vec<u8>, rack_publish::Tested, Vec<Ran>, Vec<Ran>);

fn checked(f: &Fixture, dir: &Path, results: Option<&Path>) -> Checked {
    let played = Played::default();
    let took = || std::mem::take(&mut *played.ran.lock().unwrap());
    on(f, &played, |e, inst, req| {
        let proved = registry_prove(e, inst, None, results, req).unwrap();
        let (packed, built) = (fs::read(proved.results.as_ref().unwrap()).unwrap(), took());
        // The registry lays a can out anew for each of its commands.
        fs::remove_file(proved.results.as_ref().unwrap()).unwrap();
        let tested = registry_test(e, inst, None, results, req).unwrap().unwrap();
        (proved, packed, tested, built, took())
    }, dir)
}

fn on<T>(f: &Fixture, played: &Played, run: impl FnOnce(&Env, &rack_toolchain::Installed, &rack_publish::CheckRequest) -> T, dir: &Path) -> T {
    let sandbox = || Ok(Box::new(played.clone()) as Box<dyn Confine>);
    let e = Env { sandbox: &sandbox, ..f.env() };
    let inst = e.manager.use_toolchain(e.cancel, "0.1.0").unwrap();
    let cat = e.manager.catalog(e.cancel, false).unwrap();
    let cas = e.manager.cache();
    let releases = CANS.map(|(name, ..)| {
        let record = crate::consumer::record_of(&cat, name, "1.0.0").unwrap().clone();
        cas.fetch(e.cancel, &e.manager.archive_policy, &record.archive.url, &record.archive.sha256, record.archive.size_bytes as u64).unwrap();
        rack_registry::Release { record, yanked: false }
    });
    let req = rack_publish::CheckRequest { dir: dir.into(), toolchain: inst.manifest.clone(), releases: releases.into(), cas: e.manager.dirs.cas() };
    let r = run(&e, &inst, &req);
    inst.release().unwrap();
    r
}

fn lines(ran: &[Ran]) -> Vec<&str> {
    ran.iter().map(|r| r.line.as_str()).collect()
}

const APP: &str = "build //:app";
const TEST: &str = "test //:app //:app_test";

// Each large can has its own build, after what it uses; mid is proved in the first that needs it, and each proof once. What is published is what one build
// of everything gives: the same results, byte for byte, the same graph and the same targets.
#[test]
fn large_cans_are_proved_in_builds_of_their_own_and_what_is_published_is_the_same() {
    let f = Fixture::that_takes_results();
    let (one, packed, _, built, _) = checked(&f, &app(&f, false), None);
    assert_eq!((lines(&built), built[0].proved()), (vec![APP], vec!["app.theorem", "high.theorem", "low.theorem", "mid.theorem"]));

    let g = Fixture::that_takes_results();
    let (several, same, _, built, _) = checked(&g, &app(&g, true), None);
    assert_eq!(lines(&built), ["build @@can.low+//:low", "build @@can.high+//:high", APP]);
    assert_eq!(built.iter().map(Ran::proved).collect::<Vec<_>>(), [vec!["low.theorem"], vec!["high.theorem", "mid.theorem"], vec!["app.theorem"]]);
    assert!(built.iter().flat_map(|r| r.steps.values().flatten()).all(|from| from == "now"), "a result of another command was taken: {built:?}");
    assert!(same == packed, "the proof results are others");
    let graph = |p: &rack_publish::Proved| p.graph.iter().map(|c| format!("{}@{}", c.name, c.version)).collect::<Vec<_>>();
    assert_eq!((graph(&several), &several.build.targets, several.build.exit_code), (graph(&one), &one.build.targets, one.build.exit_code));
    // The evidence has the events of each build.
    assert_eq!(fs::read_to_string(&several.events).unwrap().matches("finished").count(), 3);
}

// The run of the tests takes what the build of the same can left, and proves what is new to it: the crate with its tests, and what these alone use.
// Without that it proves everything itself. It leaves the build's results as they are.
#[test]
fn the_tests_take_what_the_build_left() {
    let f = Fixture::that_takes_results();
    let (dir, left) = (app(&f, true), f.temp("left"));
    let names = || {
        let mut all: Vec<_> = fs::read_dir(left.join("now")).unwrap().map(|e| e.unwrap().file_name()).collect();
        all.sort();
        all.len()
    };
    let (_, _, tested, built, ran) = checked(&f, &dir, Some(&left));
    assert_eq!(built.len(), 3);
    assert_eq!((lines(&ran), ran.iter().map(Ran::proved).collect::<Vec<_>>()), (vec!["build @@can.probe+//:probe", TEST], vec![vec!["probe.theorem"], vec!["app.tests.theorem"]]));
    assert_eq!((tested.test.targets, names()), (vec!["//:app_test".to_string()], 5));

    let (_, _, _, _, ran) = checked(&f, &dir, None);
    assert_eq!(lines(&ran), ["build @@can.low+//:low", "build @@can.probe+//:probe", "build @@can.high+//:high", TEST]);
    assert_eq!(ran[3].proved(), ["app.tests.theorem", "app.theorem"]);

    // Where nothing is large there is one run, which takes nothing unless it is given something.
    let g = Fixture::that_takes_results();
    let (_, _, _, _, ran) = checked(&g, &app(&g, false), None);
    assert_eq!((lines(&ran), ran[0].proved().len()), (vec![TEST], 6));
}

#[test]
fn a_result_that_the_command_did_not_prove_is_refused() {
    let f = Fixture::that_takes_results();
    let dir = app(&f, true);
    let r = on(&f, &Played { lies: true, ..Played::default() }, |e, inst, req| registry_prove(e, inst, None, None, req), &dir);
    want_code("a step that took a result of nobody's", r, Code::Integrity, "took a result that this command did not prove");
}

// A toolchain that cannot take results has no use for several builds: each would prove everything again.
#[test]
fn a_toolchain_that_takes_no_results_checks_in_one_build() {
    let f = Fixture::new();
    let played = Played::default();
    on(&f, &played, |e, inst, req| (registry_prove(e, inst, None, None, req).unwrap(), registry_test(e, inst, None, None, req).unwrap()), &app(&f, true));
    assert_eq!(lines(&played.ran.lock().unwrap()), [APP, TEST]);
}
