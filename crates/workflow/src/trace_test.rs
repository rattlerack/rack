//! rack trace: what it builds, what each of its runs is given, and what is left. Bazel, the tracer and the program are played
//! here; the release's gates have the real ones.

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use rack_bazel::{Confine, KEPT_PATH, RunResult, Spec};
use rack_failure::{Code, Result};
use rack_transport::Cancel;

use crate::workflow_test::{Fixture, lock_by_hand, want_code};
use crate::*;

const PROGRAM: &str = "//! Seven.\n\nfn seven() -> u8 { 7 }\n\nfn main() -> u8 { seven() }\n";
const MARKED: &str = "//! Seven.\n\n#[inline(never)] fn seven() -> u8 { 7 }\n\n#[inline(never)] fn main() -> u8 { seven() }\n";

/// What a run was: a build with what it is of and its source, or a command with the file it may write.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Ran {
    Build { proved: bool, source: String },
    Tracer(Vec<String>),
    Program { args: Vec<String>, copy: String, file_bytes: i64, seconds: u64 },
}

#[derive(Clone, Default)]
struct Played {
    ran: Arc<Mutex<Vec<Ran>>>,
    /// The compiler refuses a source that holds this.
    refuses: Option<&'static str>,
    /// The tracer refuses the list of probes.
    no_probes: bool,
    /// How the program's sandbox ends.
    ended: RunResult,
}

impl Confine for Played {
    fn run(&self, _: &Cancel, spec: &Spec) -> Result<RunResult> {
        let has = |word: &str| spec.command.iter().any(|w| w == word);
        let say = |to: &Option<rack_bazel::Sink>, text: &str| to.as_ref().unwrap().lock().unwrap().write_all(text.as_bytes()).unwrap();
        let export = |rel: &str, body: &str| {
            let path = spec.export_dir.as_ref().unwrap().join(rel);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, body).unwrap();
        };
        let ran = |r: Ran| self.ran.lock().unwrap().push(r);
        if has("mod") {
            say(&spec.stdout, r#"{"key":"<root>","name":"","dependencies":[{"key":"rattle@_","name":"rattle","dependencies":[]}]}"#);
            return Ok(RunResult::default());
        }
        if spec.command[0].ends_with("/rattle-trace") {
            assert!(spec.kept.is_none(), "only the program writes the trace");
            ran(Ran::Tracer(spec.command[1..].to_vec()));
            match spec.command[1].as_str() {
                "instrument" if self.no_probes => {
                    say(&spec.stderr, "error: this probe has an unknown kind: zon x\n");
                    return Ok(RunResult { exit_code: 1, ..RunResult::default() });
                }
                "instrument" => {
                    let from = &spec.given["from"];
                    let read = |name: &str| std::fs::read_to_string(from.join(name)).unwrap();
                    say(&spec.stderr, "note: x::tiny has no probe, since it starts with an unknown instruction\n");
                    export(&format!("results/{}", spec.results[0]), &format!("{} with {}", read("seven"), read("probes.txt")));
                }
                command => {
                    let trace = std::fs::read_to_string(spec.given["written"].join("trace")).unwrap();
                    say(&spec.stdout, &format!("{command} of {trace}\n"));
                }
            }
            return Ok(RunResult::default());
        }
        if let Some(kept) = &spec.kept {
            std::fs::write(kept, "events").unwrap();
            say(&spec.stdout, "out");
            let copy = std::fs::read_to_string(spec.input.as_ref().unwrap().join("seven")).unwrap();
            assert_eq!(spec.command[0], "/scratch/workspace/seven");
            ran(Ran::Program { args: spec.command[1..].to_vec(), copy, file_bytes: spec.limits.file_bytes.unwrap(), seconds: spec.limits.timeout.unwrap().as_secs() });
            return Ok(RunResult { started: true, ..self.ended.clone() });
        }
        let stage = spec.input.as_ref().unwrap();
        let (build, source) = (std::fs::read_to_string(stage.join("BUILD.bazel")).unwrap(), std::fs::read_to_string(stage.join("src/main.rt")).unwrap());
        let proved = !spec.results.iter().any(|r| r.ends_with("seven.unproved"));
        if !proved {
            let (_, unproved) = build.split_once("name = \"seven.unproved\"").unwrap();
            assert!(unproved.contains("o3 = True") && unproved.contains("proved = False"), "{build}");
            let after: Vec<&str> = spec.command.iter().skip_while(|w| *w != "--").skip(1).map(String::as_str).collect();
            assert_eq!((after, spec.results.len(), spec.given.len()), (vec!["//:seven.unproved"], 1, 0), "the program alone is built, and no proof result is given");
            assert!(has("--norun_validations"), "{:?}", spec.command);
        }
        ran(Ran::Build { proved, source: source.clone() });
        for log in &spec.logs {
            export(&format!("logs/{log}"), "{\"id\":{},\"finished\":{}}\n");
        }
        if self.refuses.is_some_and(|w| source.contains(w)) {
            return Ok(RunResult { exit_code: 1, ..RunResult::default() });
        }
        for r in &spec.results {
            export(&format!("results/{r}"), match r.ends_with(".theorem") {
                true => "",
                false if proved => "finished",
                false => "apart",
            });
        }
        Ok(RunResult::default())
    }
}

fn program(f: &Fixture) -> PathBuf {
    let dir = f.project("seven", "bin");
    std::fs::write(dir.join("src/main.rt"), PROGRAM).unwrap();
    lock_by_hand(f, &dir);
    let g = rack_project::generate_build(&rack_project::read_manifest(&dir).unwrap(), Default::default()).unwrap();
    std::fs::write(dir.join(rack_project::BUILD_FILE), g).unwrap();
    dir
}

/// Traces the program in `dir`, and gives what came of it, what ran and what the program wrote.
fn traced(f: &Fixture, dir: &Path, played: Played, asked: &Asked) -> (Result<Traced>, Vec<Ran>, String) {
    let sandbox = || Ok(Box::new(played.clone()) as Box<dyn Confine>);
    let out: Arc<Mutex<Vec<u8>>> = Default::default();
    let asked = Asked { args: vec!["-x".into()], ..asked.clone() };
    let result = trace(&Env { sandbox: &sandbox, ..f.env() }, dir, &Pick::Here, false, &asked, out.clone(), out.clone());
    // Whatever came of it, the project has no more than before.
    let left: Vec<_> = std::fs::read_dir(f.at(dir, "")).unwrap().map(|e| e.unwrap().file_name().into_string().unwrap()).filter(|n| n.starts_with(rack_project::TEMP_PREFIX)).collect();
    assert!(left.is_empty(), "{left:?}");
    let ran = played.ran.lock().unwrap().clone();
    let written = String::from_utf8(out.lock().unwrap().clone()).unwrap();
    (result, ran, written)
}

fn instrument() -> Ran {
    Ran::Tracer(["instrument", "/given/from/seven", "seven", KEPT_PATH, "/given/from/probes.txt"].map(String::from).to_vec())
}

fn reads(words: &[&str]) -> Ran {
    Ran::Tracer([&[words[0], "/given/written/trace"], &words[1..]].concat().into_iter().map(String::from).collect())
}

fn runs(copy: &str) -> Ran {
    Ran::Program { args: vec!["-x".into()], copy: copy.into(), file_bytes: 1 << 30, seconds: 60 }
}

#[test]
fn a_trace_runs_a_build_of_its_own_and_leaves_the_finished_program() {
    let f = Fixture::that_traces();
    let dir = program(&f);
    let finished = f.at(&dir, "out/seven");
    std::fs::create_dir_all(finished.parent().unwrap()).unwrap();
    std::fs::write(&finished, "as it was").unwrap();
    let viewer = f.temp("viewer");
    let asked = Asked { viewer: Some(viewer.clone()), rows: Some(5), ..Asked::default() };
    let (t, ran, written) = traced(&f, &dir, Played { ended: RunResult { exit_code: 3, ..RunResult::default() }, ..Played::default() }, &asked);
    assert_eq!(ran, [Ran::Build { proved: false, source: MARKED.into() }, instrument(), runs("apart with zone seven::*\n"), reads(&["report", "5"]), reads(&["json"])]);
    let notes = vec!["x::tiny has no probe, since it starts with an unknown instruction".to_string()];
    assert_eq!(t.unwrap(), Traced { program: "seven".into(), status: 3, stopped: None, as_built: false, notes, report: "report of events\n".into(), viewer: Some(viewer.clone()) });
    assert_eq!((written.as_str(), std::fs::read_to_string(viewer).unwrap().as_str()), ("out", "json of events\n"));
    assert_eq!(std::fs::read_to_string(finished).unwrap(), "as it was");
    assert_eq!(std::fs::read_to_string(dir.join("src/main.rt")).unwrap(), PROGRAM);
}

#[test]
fn the_finished_program_and_a_list_of_ones_own_are_traced_when_asked_for() {
    let f = Fixture::that_traces();
    let dir = program(&f);
    let list = f.temp("list");
    std::fs::write(&list, "count std::*\n").unwrap();
    let asked = Asked { as_built: true, probes: Some(list), ..Asked::default() };
    let (t, ran, _) = traced(&f, &dir, Played::default(), &asked);
    assert!(t.unwrap().as_built);
    assert_eq!(ran, [Ran::Build { proved: true, source: PROGRAM.into() }, instrument(), runs("finished with count std::*\n"), reads(&["report"])]);
    assert_eq!(std::fs::read_to_string(f.at(&dir, "out/seven")).unwrap(), "finished");
}

// The trace outlasts the program, however that ended.
#[test]
fn a_program_that_is_ended_is_reported() {
    let f = Fixture::that_traces();
    let dir = program(&f);
    let (t, _, _) = traced(&f, &dir, Played { ended: RunResult { exit_code: 137, timed_out: true, ..RunResult::default() }, ..Played::default() }, &Asked::default());
    let t = t.unwrap();
    assert_eq!((t.status, t.stopped.as_deref(), t.report.as_str()), (137, Some("it ran past its time limit"), "report of events\n"));
    let (t, ran, _) = traced(&f, &dir, Played { ended: RunResult { exit_code: 137, cancelled: true, ..RunResult::default() }, ..Played::default() }, &Asked::default());
    want_code("a cancelled trace", t, Code::Cancelled, "rack was cancelled");
    assert_eq!(ran.len(), 3, "nothing reads the trace: {ran:?}");
}

// An error of the compiler is of the sources as they are written, and never of rack's marks.
#[test]
fn what_does_not_compile_is_built_as_it_is_written() {
    let f = Fixture::that_traces();
    let dir = program(&f);
    let both = [Ran::Build { proved: false, source: MARKED.into() }, Ran::Build { proved: false, source: PROGRAM.into() }];
    let (t, ran, _) = traced(&f, &dir, Played { refuses: Some("fn seven"), ..Played::default() }, &Asked::default());
    want_code("a program that does not compile", t, Code::BuildFailed, "bazel build failed");
    assert_eq!(ran, both);
    let (t, ran, _) = traced(&f, &dir, Played { refuses: Some("inline(never)"), ..Played::default() }, &Asked::default());
    want_code("a mark that does not compile", t, Code::Internal, "the program compiles, and not with its functions kept apart");
    assert_eq!(ran, both);

    // What rack cannot read, it cannot mark: the compiler says why, or else rack does.
    let odd = "fn seven() -> u8 { 7 }\nfn main() -> u8 { seven() ";
    std::fs::write(dir.join("src/main.rt"), odd).unwrap();
    let written = [Ran::Build { proved: false, source: odd.into() }];
    let (t, ran, _) = traced(&f, &dir, Played { refuses: Some("fn seven"), ..Played::default() }, &Asked::default());
    want_code("a source that nobody reads", t, Code::BuildFailed, "bazel build failed");
    assert_eq!(ran, written);
    let (t, ran, _) = traced(&f, &dir, Played::default(), &Asked::default());
    want_code("a source that rack does not read", t, Code::BuildFailed, "cannot read the items of seven");
    assert_eq!(ran, written);
}

#[test]
fn what_a_trace_cannot_use_is_refused() {
    let f = Fixture::that_traces();
    let dir = program(&f);
    let missing = f.temp("missing");
    let (t, ran, _) = traced(&f, &dir, Played::default(), &Asked { probes: Some(missing.clone()), ..Asked::default() });
    want_code("a list that is not there", t, Code::InvalidArgument, "cannot be read");
    assert!(ran.is_empty(), "{ran:?}");
    let (t, ran, _) = traced(&f, &dir, Played::default(), &Asked { viewer: Some(missing.join("x")), ..Asked::default() });
    want_code("a viewer's file in no folder", t, Code::InvalidArgument, "cannot be written");
    assert!(ran.is_empty(), "{ran:?}");
    let list = f.temp("list");
    std::fs::write(&list, "zon x\n").unwrap();
    let (t, _, _) = traced(&f, &dir, Played { no_probes: true, ..Played::default() }, &Asked { probes: Some(list), ..Asked::default() });
    want_code("a list that the tracer refuses", t, Code::InvalidArgument, "this probe has an unknown kind: zon x");

    let parent = f.temp("projects");
    std::fs::create_dir_all(&parent).unwrap();
    let old = rack_project::init(&parent, "seven", "bin", &generation_toolchain("0.9.0")).unwrap().path;
    f.manager.install(&f.cancel, "0.9.0").unwrap();
    lock_by_hand(&f, &old);
    let (t, ran, _) = traced(&f, &old, Played::default(), &Asked::default());
    want_code("a toolchain without a tracer", t, Code::ToolchainMissing, "has no tracer, bin/rattle-trace");
    assert!(ran.is_empty(), "{ran:?}");
    let lib = f.project("lib", "lib");
    lock_by_hand(&f, &lib);
    let (t, _, _) = traced(&f, &lib, Played::default(), &Asked::default());
    want_code("a library", t, Code::InvalidArgument, "only a program runs");
}

// A program of src/bin is one file of its package, which is staged where a crate has its root, and its package's build script runs first.
#[test]
fn a_program_of_src_bin_is_marked_where_it_is_staged() {
    let s = crate::script_test::Scripted::over(Fixture::that_traces(), "echo made > \"$OUT_DIR/table.rt\"");
    s.write("src/bin/helper.rt", "fn seven() -> u8 { 7 }\nfn main() -> u8 { seven() }\n");
    s.lock();
    let sink = || -> rack_bazel::Sink { Arc::new(Mutex::new(Vec::<u8>::new())) };
    let pick = Pick::Bin(Box::new(Pick::Here), "helper".into());
    let (traced, runs) = s.on(|e, dir| trace(e, dir, &pick, false, &Asked::default(), sink(), sink()));
    let read = |file: &str| s.read(&format!(".rack/members/helper/{file}"));
    assert_eq!(read("src/main.rt").as_deref(), Some("#[inline(never)] fn seven() -> u8 { 7 }\n#[inline(never)] fn main() -> u8 { seven() }\n"), "{traced:?}");
    want_code("a machine with no tracer", traced, Code::Internal, "the tracer made no copy of helper");
    assert!(read("BUILD.bazel").unwrap().contains("name = \"helper.unproved\""));
    assert_eq!((runs, read(".rack/ran/out/table.rt").as_deref()), (1, Some("made\n")));
}
