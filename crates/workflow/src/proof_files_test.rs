//! What rack verify leaves of the proof files that it is asked to keep, and what it refuses. Bazel is played here: it leaves
//! the folders that Rattle's rules leave, and the list that the stage's own rule writes; tests/e2e has the real one, and Rattle's recheck of it.

use std::fs;
use std::path::Path;
use std::sync::{Arc, Mutex};

use rack_bazel::{Confine, RunResult, Spec};
use rack_failure::{Code, Result};
use rack_transport::Cancel;

use crate::workflow_test::{Fixture, MacProject, lock_by_hand, want_code};
use crate::*;

/// The folders that a run leaves, each with a file in it and one below.
const LEFT: [&str; 6] = [
    "external/rattle+/bazel/checked_linux_logic",
    "external/rattle+/library/std/std.contracts.cache",
    "external/rattle+/library/std/std.theorem.cache",
    "external/rattle+/library/std/std.typing.cache",
    "app.theorem.cache",
    "app.verdict.cache",
];

/// A command, and the bound of its scratch.
type Asked = (Vec<String>, Option<i64>);

#[derive(Clone, Default)]
struct Played {
    /// What it does not leave of them.
    lacks: &'static str,
    /// The status with which the verdict of the program fails: 1 when it refuses, and 128 plus the signal that ended it.
    fails: Option<i32>,
    /// Cancels the command once the run has ended.
    cancels: Option<Cancel>,
    /// The command line of each build, and its scratch.
    ran: Arc<Mutex<Vec<Asked>>>,
}

impl Confine for Played {
    fn run(&self, _: &Cancel, spec: &Spec) -> Result<RunResult> {
        if spec.command.iter().any(|w| w == "mod") {
            let graph = r#"{"key":"<root>","name":"","dependencies":[{"key":"rattle@_","name":"rattle","dependencies":[]}]}"#;
            spec.stdout.as_ref().unwrap().lock().unwrap().write_all(graph.as_bytes()).unwrap();
            return Ok(RunResult::default());
        }
        self.ran.lock().unwrap().push((spec.command.clone(), spec.limits.scratch_bytes));
        let write = |rel: &str, body: &str| {
            let path = spec.export_dir.as_ref().unwrap().join(rel);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, body).unwrap();
        };
        // As Bazel's log has it, which leaves out that the action has no success.
        let failed = self.fails.map(|status| {
            format!(r#"{{"id":{{"actionCompleted":{{"primaryOutput":"bazel-out/k8-fastbuild/bin/app","label":"//:app"}}}},"action":{{"exitCode":1,"label":"//:app","type":"RattleVerdict","failureDetail":{{"message":"bash failed","spawn":{{"code":"NON_ZERO_EXIT","spawnExitCode":{status}}}}}}}}}"#) + "\n"
        });
        let failed = failed.unwrap_or_default();
        spec.logs.iter().for_each(|log| write(&format!("logs/{log}"), &format!("{failed}{{\"id\":{{}},\"finished\":{{}}}}\n")));
        if let Some(gather) = &spec.gather {
            for at in LEFT.iter().filter(|at| **at != self.lacks && gather.suffixes.iter().any(|s| at.ends_with(s.as_str()))) {
                write(&format!("gathered/{at}/A.oantt"), at);
                write(&format!("gathered/{at}/long/B.oantt"), at);
            }
        }
        if self.fails.is_some() {
            return Ok(RunResult { exit_code: 1, ..RunResult::default() });
        }
        for r in &spec.results {
            let list = r.ends_with(".order");
            if list {
                let build = fs::read_to_string(spec.input.as_ref().unwrap().join(".rack/proof-files/BUILD.bazel")).unwrap();
                assert!(build.contains("name = \"app.order\"") && build.contains("of = \"//:app\""), "{build}");
            }
            write(&format!("results/{r}"), if list { "rattle+\tlibrary/std\tstd\n\t\tapp\n" } else { "" });
        }
        self.cancels.iter().for_each(Cancel::cancel);
        Ok(RunResult::default())
    }
}

/// A locked program, app.
fn program(f: &Fixture) -> std::path::PathBuf {
    let dir = f.project("app", "bin");
    lock_by_hand(f, &dir);
    dir
}

fn run(f: &Fixture, played: &Played, dir: &Path, out: Option<&Path>) -> Result<VerifyResult> {
    let sandbox = || Ok(Box::new(played.clone()) as Box<dyn Confine>);
    let cancel = played.cancels.clone().unwrap_or_default();
    verify(&Env { sandbox: &sandbox, cancel: &cancel, ..f.env() }, dir, &Pick::Here, false, out)
}

fn names(dir: &Path) -> Vec<String> {
    let mut names: Vec<String> = fs::read_dir(dir).unwrap().map(|e| e.unwrap().file_name().into_string().unwrap()).collect();
    names.sort();
    names
}

#[test]
fn every_steps_files_are_kept_with_a_list_in_the_order_of_a_recheck() {
    let f = Fixture::new();
    let (dir, at) = (program(&f), f.temp("kept"));
    fs::create_dir(&at).unwrap();
    let played = Played::default();
    let (new, empty) = (at.join("new"), at.join("empty"));
    fs::create_dir(&empty).unwrap();
    for out in [&new, &empty] {
        let r = run(&f, &played, &dir, Some(out)).unwrap();
        assert_eq!(names(out), ["app", "app.order", "rattle"]);
        let want = ["rattle/bazel/checked_linux_logic", "rattle/library/std/std.contracts.cache", "rattle/library/std/std.theorem.cache", "app/app.theorem.cache", "app/app.verdict.cache"];
        let list = fs::read_to_string(out.join("app.order")).unwrap();
        assert_eq!(list.lines().collect::<Vec<_>>(), want);
        for (there, left) in want.into_iter().chain(["rattle/library/std/std.typing.cache"]).zip([LEFT[0], LEFT[1], LEFT[2], LEFT[4], LEFT[5], LEFT[3]]) {
            assert_eq!(fs::read_to_string(out.join(there).join("A.oantt")).unwrap(), left);
            assert_eq!(fs::read_to_string(out.join(there).join("long/B.oantt")).unwrap(), left);
        }
        assert!(fs::read_to_string(r.trust_report_path).unwrap().contains("Its standard library and logic were proved here too."));
    }
    assert_eq!(names(&at), ["empty", "new"], "something is left beside them");
    assert!(played.ran.lock().unwrap().iter().all(|(argv, scratch)| argv.contains(&"--define=checked=off".to_string()) && *scratch > rack_bazel::REGISTRY_LIMITS.scratch_bytes));
}

// A toolchain that can take proof results has its steps leave records beside the proof files, and both are read from what the run left.
#[test]
fn a_toolchain_that_takes_results_leaves_the_same() {
    let f = Fixture::that_takes_results();
    let (dir, at) = (program(&f), f.temp("kept"));
    run(&f, &Played::default(), &dir, Some(&at)).unwrap();
    assert_eq!(names(&at), ["app", "app.order", "rattle"]);
}

// Without the option the library is compiled again but not proved, nothing is gathered, and nothing is left.
#[test]
fn nothing_is_kept_unasked() {
    let f = Fixture::new();
    let dir = program(&f);
    let (played, before) = (Played::default(), names(dir.parent().unwrap()));
    let r = run(&f, &played, &dir, None).unwrap();
    let ran = played.ran.lock().unwrap();
    assert!(ran.len() == 1 && ran[0].1 == rack_bazel::REGISTRY_LIMITS.scratch_bytes && !ran[0].0.contains(&"--define=checked=off".to_string()) && ran[0].0.contains(&"--define=compiled=off".to_string()) && !ran[0].0.iter().any(|w| w.contains("proof-files")), "{ran:?}");
    assert_eq!(names(dir.parent().unwrap()), before);
    let left: Vec<String> = names(r.trust_report_path.parent().unwrap().parent().unwrap()).into_iter().filter(|n| n.starts_with(rack_project::TEMP_PREFIX)).collect();
    assert!(left.is_empty(), "{left:?}");
}

#[test]
fn a_folder_that_cannot_hold_them_is_refused_before_anything_is_proved() {
    let mut f = Fixture::new();
    let (dir, at) = (program(&f), f.temp("kept"));
    fs::create_dir(&at).unwrap();
    fs::write(at.join("mine"), "mine").unwrap();
    let played = Played::default();
    want_code("a folder in use", run(&f, &played, &dir, Some(&at)), Code::InvalidArgument, &format!("{} is not empty", at.display()));
    assert_eq!(fs::read_to_string(at.join("mine")).unwrap(), "mine");
    want_code("a folder in none", run(&f, &played, &dir, Some(&at.join("none/new"))), Code::InvalidArgument, "which is no folder");
    want_code("a file", run(&f, &played, &dir, Some(&at.join("mine"))), Code::Io, "mine");
    f.manager.host.free_bytes = Box::new(|_| Ok(1 << 30));
    want_code("a full disk", run(&f, &played, &dir, Some(&at.join("new"))), Code::Io, "1.0 GiB are free");
    assert!(played.ran.lock().unwrap().is_empty() && names(&at) == ["mine"]);
}

#[test]
fn a_mac_keeps_none() {
    let p = MacProject::new();
    let out = p.f.temp("kept");
    let sandbox = || -> Result<Box<dyn Confine>> { panic!("something was to be proved") };
    let r = verify(&Env { manager: &p.mac, sandbox: &sandbox, ..p.f.env() }, &p.dir, &Pick::Here, false, Some(&out));
    want_code("a Mac", r, Code::InvalidArgument, "on Linux alone");
    assert!(!out.exists());
}

// Refused, ended before it had an answer, cancelled or short of a step, a run leaves the folder as it was, and nothing beside it.
#[test]
fn a_run_that_does_not_end_well_leaves_the_folder_as_it_was() {
    let f = Fixture::new();
    let (dir, at) = (program(&f), f.temp("kept"));
    let empty = at.join("empty");
    fs::create_dir_all(&empty).unwrap();
    let ways = [
        (Played { fails: Some(1), ..Played::default() }, Code::ProofFailed, "a proof does not check: //:app (RattleVerdict)"),
        (Played { fails: Some(143), ..Played::default() }, Code::Unfinished, "//:app (RattleVerdict) was ended by SIGTERM"),
        (Played { cancels: Some(Cancel::default()), ..Played::default() }, Code::Cancelled, "cancelled"),
        (Played { lacks: "external/rattle+/library/std/std.theorem.cache", ..Played::default() }, Code::Internal, "no proof files of the theorem of std"),
        (Played { lacks: "app.verdict.cache", ..Played::default() }, Code::Internal, "app"),
    ];
    for (played, code, says) in ways {
        for out in [&empty, &at.join("new")] {
            // A token stays cancelled, so each run has its own.
            let played = Played { cancels: played.cancels.as_ref().map(|_| Cancel::default()), ..played.clone() };
            want_code(says, run(&f, &played, &dir, Some(out)), code, says);
            assert!(names(&at) == ["empty"] && names(&empty).is_empty(), "{says}: {:?}", names(&at));
        }
    }
}
