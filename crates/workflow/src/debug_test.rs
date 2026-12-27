//! rack debug up to the sandbox: what is compiled for the debugger, what the debugger is given, and that the finished program and its
//! record stay as they are. The sandbox is played: what the compiler and the debugger themselves do is tested where they run.

use std::collections::BTreeMap;
use std::fs;
use std::path::Path;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use rack_bazel::{Confine, RunResult, Size, Spec};
use rack_failure::{Code, Result};
use rack_transport::Cancel;

use crate::members_test::{lock_by_hand as lock_members, workspace};
use crate::untested_test::write_generated;
use crate::workflow_test::{Fixture, lock_by_hand, want_code};
use crate::*;

/// A terminal at which nobody types.
#[derive(Default)]
struct Desk {
    /// Whether the keys come as they are typed now, and how often that began.
    open: Mutex<(bool, usize)>,
    is_gone: bool,
}

impl Screen for Desk {
    fn open(&self) -> std::io::Result<()> {
        let mut open = self.open.lock().unwrap();
        *open = (true, open.1 + 1);
        Ok(())
    }

    fn close(&self) {
        self.open.lock().unwrap().0 = false;
    }

    fn size(&self) -> Size {
        Size { rows: 30, columns: 100 }
    }

    fn read(&self, wait: Duration) -> std::io::Result<Vec<u8>> {
        std::thread::sleep(wait.min(Duration::from_millis(5)));
        if self.is_gone { Err(std::io::ErrorKind::UnexpectedEof.into()) } else { Ok(vec![]) }
    }
}

/// A command that was run, and the files that were staged for it, by path: its input or its program, and the sources that it is given.
type Ran = (Spec, BTreeMap<String, String>, BTreeMap<String, String>);

/// The sandbox, in which the compiler and the debugger are played.
#[derive(Clone, Default)]
struct Machine {
    ran: Arc<Mutex<Vec<Ran>>>,
    /// What the compiler says as it fails.
    refuses: Option<&'static str>,
    /// The debugger goes on until it is cancelled.
    stays: bool,
}

fn files(dir: &Path) -> BTreeMap<String, String> {
    let mut all = BTreeMap::new();
    for entry in fs::read_dir(dir).unwrap().flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        if entry.path().is_dir() {
            all.extend(files(&entry.path()).into_iter().map(|(path, text)| (format!("{name}/{path}"), text)));
        } else {
            all.insert(name, fs::read_to_string(entry.path()).unwrap());
        }
    }
    all
}

impl Confine for Machine {
    fn run(&self, cancel: &Cancel, spec: &Spec) -> Result<RunResult> {
        let given = spec.given.get("sources").map(|dir| files(dir)).unwrap_or_default();
        self.ran.lock().unwrap().push((spec.clone(), files(spec.input.as_ref().unwrap_or_else(|| &spec.given["program"])), given));
        if let Some(announce) = &spec.announce {
            announce();
            while self.stays && !cancel.is_cancelled() {
                std::thread::sleep(Duration::from_millis(5));
            }
            return Ok(RunResult { started: true, cancelled: self.stays, ..RunResult::default() });
        }
        if let Some(said) = self.refuses {
            spec.stderr.as_ref().unwrap().lock().unwrap().write_all(said.as_bytes()).unwrap();
            return Ok(RunResult { exit_code: 1, ..RunResult::default() });
        }
        for file in &spec.results {
            let to = spec.export_dir.as_ref().unwrap().join("results").join(file);
            fs::create_dir_all(to.parent().unwrap()).unwrap();
            fs::write(to, "for a debugger").unwrap();
        }
        Ok(RunResult::default())
    }
}

fn debug_on(f: &Fixture, m: &Machine, desk: &Arc<Desk>, dir: &Path, pick: &Pick, args: &[String]) -> Result<i32> {
    debug_with(f, m, desk, dir, pick, args, None)
}

fn debug_with(f: &Fixture, m: &Machine, desk: &Arc<Desk>, dir: &Path, pick: &Pick, args: &[String], debugger: Option<Debugger>) -> Result<i32> {
    let sandbox = || Ok(Box::new(m.clone()) as Box<dyn Confine>);
    let look = |name: &str| Some(Path::new("/usr/bin").join(name));
    let asked = Asked { args, debugger, look: &look, terminal: "xterm", screen: desk.clone(), limits: rack_bazel::DEBUG_LIMITS };
    debug(&Env { sandbox: &sandbox, ..f.env() }, dir, pick, false, &asked, Arc::new(Mutex::new(Vec::<u8>::new())))
}

/// What the compiler was told to compile: each crate with its root and its dependencies.
fn crates(spec: &Spec) -> Vec<&str> {
    let first = spec.command.iter().position(|w| w.starts_with("core=library/")).unwrap();
    spec.command[first..].iter().map(String::as_str).collect()
}

/// What of rack's own is left in a project's folder while no command runs.
fn state(dir: &Path) -> Vec<String> {
    let mut all: Vec<String> = fs::read_dir(dir.join(".rack")).unwrap().map(|e| e.unwrap().file_name().to_string_lossy().into_owned()).collect();
    all.sort();
    all
}

#[test]
fn the_finished_program_and_its_record_stay() {
    let f = Fixture::new();
    let dir = f.project("app", "bin");
    lock_by_hand(&f, &dir);
    let (out, builds) = (dir.join(".rack/out"), f.manager.dirs.builds());
    fs::create_dir_all(&out).unwrap();
    fs::create_dir_all(&builds).unwrap();
    fs::write(out.join("app"), "finished").unwrap();
    fs::write(builds.join("record.json"), "its record").unwrap();
    let (m, desk) = (Machine::default(), Arc::new(Desk::default()));
    assert_eq!(debug_on(&f, &m, &desk, &dir, &Pick::Here, &["--fast".into(), "a b".into()]).unwrap(), 0);

    assert_eq!(files(&out), BTreeMap::from([("app".into(), "finished".into())]));
    assert_eq!(files(&builds), BTreeMap::from([("record.json".into(), "its record".into())]));
    assert_eq!(state(&dir), ["out", "project.lock"], "a debugger's own build is left behind");
    assert_eq!(*desk.open.lock().unwrap(), (false, 1), "the terminal is given back");
    let said = f.said();
    let line = said.lines().find(|l| l.contains("second build of app")).unwrap_or_else(|| panic!("{said}"));
    assert!(line.contains("without the optimizer") && line.contains("no proof checked") && line.contains("not the program that rack run starts"), "{line}");

    let ran = m.ran.lock().unwrap();
    let [(compiler, sources, _), (debugger, given, _)] = &ran[..] else { panic!("{} runs", ran.len()) };
    assert_eq!(compiler.command[0], "/toolchain/bin/rattle-debug");
    let top = fs::canonicalize(&dir).unwrap().to_string_lossy().into_owned();
    assert!(compiler.command.contains(&format!("app={top}")), "the tables name the project's own folder: {:?}", compiler.command);
    assert_eq!(
        crates(compiler),
        [
            "core=library/core/src/lib.rt",
            "os=library/os/src/lib.rt,core",
            "access=library/access/src/lib.rt,core,os",
            "heap=library/heap/src/lib.rt,core,access",
            "global=library/global/src/lib.rt,core",
            "alloc=library/alloc/src/lib.rt,core,global",
            "std=library/std/src/lib.rt,core,heap",
            "app=project/src/main.rt,std,core",
        ]
    );
    assert_eq!(sources["project/src/main.rt"], fs::read_to_string(dir.join("src/main.rt")).unwrap());
    assert!(!sources.keys().any(|path| path.contains(".rack")), "{:?}", sources.keys());

    // The debugger has its own build alone, and a person's time.
    assert_eq!(given.keys().collect::<Vec<_>>(), ["app", "app.debug"]);
    assert!(given.values().all(|text| text == "for a debugger"));
    assert_eq!(debugger.limits, rack_bazel::DEBUG_LIMITS);
    assert!(debugger.copies.keys().eq(["debug", "program"]), "the program has to be the newer: {:?}", debugger.copies);
    assert!(debugger.stdin.is_some() && debugger.command.contains(&"/usr/bin/gdb".to_string()) && debugger.command.last().unwrap() == "set args '--fast' 'a b'", "{:?}", debugger.command);
}

#[test]
fn a_toolchain_that_tells_no_variables_is_said_to() {
    let f = Fixture::new();
    let dir = f.project("app", "bin");
    lock_by_hand(&f, &dir);
    let desk = Arc::new(Desk::default());
    let none = "toolchain 0.1.0 tells a debugger lines and callers, and no variables";
    // The toolchain has a script for gdb: the debugger is given it, as the toolchain has it.
    let m = Machine::default();
    debug_with(&f, &m, &desk, &dir, &Pick::Here, &[], Some(Debugger::Gdb)).unwrap();
    assert!(!f.said().contains(none), "{}", f.said());
    let ran = m.ran.lock().unwrap();
    assert!(ran[1].0.command.contains(&"source /scratch/debug/debugger/rattle_gdb.py".to_string()), "{:?}", ran[1].0.command);
    assert_eq!(ran[1].2.get("debugger/rattle_gdb.py").map(String::as_str), Some("# shows values\n"));
    // It has none for lldb, which starts all the same.
    let m = Machine::default();
    assert_eq!(debug_with(&f, &m, &desk, &dir, &Pick::Here, &[], Some(Debugger::Lldb)).unwrap(), 0);
    assert!(f.said().contains(none), "{}", f.said());
    let ran = m.ran.lock().unwrap();
    assert!(!ran[1].0.command.iter().any(|w| w.contains(".py")) && !ran[1].2.keys().any(|path| path.contains(".py")), "{:?}", ran[1].0.command);
}

#[test]
fn a_debuggers_limits_are_a_runs_but_for_the_time_and_the_output() {
    let (run, debug) = (rack_bazel::RUN_LIMITS, rack_bazel::DEBUG_LIMITS);
    assert_eq!(rack_bazel::Limits { timeout: run.timeout, output_bytes: run.output_bytes, ..debug }, run);
    assert!(debug.timeout == Duration::MAX && debug.output_bytes == i64::MAX);
}

#[test]
fn members_and_cans_are_compiled_after_what_they_use() {
    let f = Fixture::new();
    let top = workspace(&f.temp("members").parent().unwrap().join("members"));
    lock_members(&f, &top);
    let (m, desk) = (Machine::default(), Arc::new(Desk::default()));
    debug_on(&f, &m, &desk, &top, &Pick::Member("app".into()), &[]).unwrap();
    assert_eq!(crates(&m.ran.lock().unwrap()[0].0)[7..], ["floor=project/crates/a/src/lib.rt,std,core", "mid=project/crates/b/src/lib.rt,std,core,floor", "app=project/app/src/main.rt,std,core,mid"]);

    let dir = f.project("app", "bin");
    add(&f.env(), &dir, &["left@1.0.0".into()]).unwrap();
    write_generated(&dir);
    lock_by_hand(&f, &dir);
    let m = Machine::default();
    debug_on(&f, &m, &desk, &dir, &Pick::Here, &[]).unwrap();
    let ran = m.ran.lock().unwrap();
    let (spec, sources, _) = &ran[0];
    assert_eq!(crates(spec)[7..], ["base=cans/base-1.0.0/src/lib.rt,std,core", "left=cans/left-1.0.0/src/lib.rt,std,core,base", "app=project/src/main.rt,std,core,left"]);
    assert!(sources.contains_key("cans/base-1.0.0/src/lib.rt") && spec.command.contains(&"left=/scratch/debug/cans/left-1.0.0".to_string()), "{:?}", spec.command);
}

#[test]
fn what_does_not_compile_is_refused_on_its_own_lines() {
    let f = Fixture::new();
    let dir = f.project("app", "bin");
    lock_by_hand(&f, &dir);
    let m = Machine { refuses: Some("error: expected `u64`, found `&str`\n  --> project/src/main.rt:3:9\n   |\n 3 |     let x: u64 = \"\";\n   |         ^\n\nfound 1 error\n"), ..Machine::default() };
    let desk = Arc::new(Desk::default());
    let err = debug_on(&f, &m, &desk, &dir, &Pick::Here, &[]).unwrap_err();
    assert_eq!((err.code, err.to_string().contains("app does not compile")), (Code::BuildFailed, true), "{err}");
    let place = err.failures.iter().find_map(|failure| match failure {
        rack_failure::Failure::Compiler { place, .. } => place.clone(),
        _ => None,
    });
    assert_eq!(place.map(|p| (p.file, p.line)), Some(("src/main.rt".into(), 3)));
    assert_eq!((m.ran.lock().unwrap().len(), *desk.open.lock().unwrap()), (1, (false, 0)), "no debugger starts, and the terminal is not touched");
    assert_eq!(state(&dir), ["project.lock"]);
}

#[test]
fn a_session_ends_with_its_terminal() {
    let f = Fixture::new();
    let dir = f.project("app", "bin");
    lock_by_hand(&f, &dir);
    let desk = Arc::new(Desk { is_gone: true, ..Desk::default() });
    let m = Machine { stays: true, ..Machine::default() };
    want_code("the terminal is gone", debug_on(&f, &m, &desk, &dir, &Pick::Here, &[]), Code::Cancelled, "app was ended");
    assert!(!desk.open.lock().unwrap().0);
}

#[test]
fn what_is_missing_is_said_before_anything_is_built() {
    let f = Fixture::new();
    let desk = Arc::new(Desk::default());
    let library = f.project("wire", "lib");
    lock_by_hand(&f, &library);
    want_code("a library", debug_on(&f, &Machine::default(), &desk, &library, &Pick::Here, &[]), Code::InvalidArgument, "wire is a library crate");

    f.manager.install(&f.cancel, "0.9.0").unwrap();
    let parent = f.temp("older");
    fs::create_dir_all(&parent).unwrap();
    let dir = rack_project::init(&parent, "app", "bin", &generation_toolchain("0.9.0")).unwrap().path;
    lock_by_hand(&f, &dir);
    let m = Machine::default();
    let err = debug_on(&f, &m, &desk, &dir, &Pick::Here, &[]).unwrap_err();
    assert!(err.code == Code::ToolchainMissing && err.to_string().contains("toolchain 0.9.0 has no bin/rattle-debug") && err.hinted().is_some_and(|h| h.contains("rack toolchain use")), "{err}");
    assert!(m.ran.lock().unwrap().is_empty());
}
