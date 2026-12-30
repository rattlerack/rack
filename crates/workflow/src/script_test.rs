//! Build scripts, run for real: Bazel is played, and gives for the program of a build.rt that file itself, which here is a shell
//! script. What is told is which scripts ran, where and with what, what a build was then given to read, and what rack said.

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use rack_bazel::{Confine, RunResult, Spec};
use rack_failure::{Code, Result};
use rack_transport::Cancel;

use crate::members_test::{lock_by_hand as lock_members, workspace, write as write_member};
use crate::untested_test::Played;
use crate::workflow_test::{Fixture, lock_by_hand, want_code};
use crate::*;

/// Bazel, which compiles a build.rt to itself.
#[derive(Clone)]
pub(crate) struct Machine {
    pub bazel: Played,
    /// The scripts that each run of Bazel compiled.
    compiled: Arc<Mutex<Vec<String>>>,
    /// The files of the stage that the last build of a crate read, by path.
    read: Arc<Mutex<BTreeMap<String, String>>>,
    /// The names of the files that the last program was started among.
    pub started: Arc<Mutex<Vec<String>>>,
}

pub(crate) fn machine() -> Machine {
    Machine { bazel: Played { theorem: "a theorem", ..Played::default() }, compiled: Default::default(), read: Default::default(), started: Default::default() }
}

fn files(dir: &Path, rel: &str, out: &mut BTreeMap<String, String>) {
    for e in fs::read_dir(dir).unwrap().map(|e| e.unwrap()) {
        let at = format!("{rel}{}", e.file_name().to_str().unwrap());
        if e.file_type().unwrap().is_dir() { files(&e.path(), &format!("{at}/"), out) } else { drop(out.insert(at, fs::read_to_string(e.path()).unwrap_or_default())) }
    }
}

impl Confine for Machine {
    fn run(&self, cancel: &Cancel, spec: &Spec) -> Result<RunResult> {
        let programs: Vec<&String> = spec.results.iter().filter(|r| r.ends_with(".build_script.program")).collect();
        let stage = spec.input.as_ref().unwrap();
        if let Some(announce) = &spec.announce {
            let mut names: Vec<String> = fs::read_dir(stage).unwrap().map(|e| e.unwrap().file_name().into_string().unwrap()).collect();
            names.sort();
            *self.started.lock().unwrap() = names;
            announce();
            return Ok(RunResult { started: true, ..RunResult::default() });
        }
        let module = fs::read_to_string(stage.join("MODULE.bazel")).unwrap_or_default();
        if spec.command.iter().any(|w| w == "mod") && module.contains("bazel_dep(name = \"can.crc\"") {
            // app uses the can crc, whose script uses the can tool, which has one of its own.
            let can = |name: &str, uses: &str| format!(r#"{{"key":"can.{name}@1.0.0","name":"can.{name}","dependencies":[{{"key":"rattle@_","name":"rattle","unexpanded":true}}{uses}]}}"#);
            let crc = can("crc", &format!(",{}", can("tool", "")));
            let graph = format!(r#"{{"key":"<root>","name":"","dependencies":[{{"key":"rattle@_","name":"rattle","dependencies":[]}},{crc}]}}"#);
            spec.stdout.as_ref().unwrap().lock().unwrap().write_all(graph.as_bytes()).unwrap();
            return Ok(RunResult::default());
        }
        if spec.command.iter().any(|w| w == "mod") && stage.join(".rack/members").exists() {
            // The workspace's own graph, as the modules of its members say it, those first that no other uses.
            let mut all: Vec<(String, Vec<String>)> = fs::read_dir(stage.join(".rack/members")).unwrap().map(|e| {
                let e = e.unwrap();
                let module = fs::read_to_string(e.path().join("MODULE.bazel")).unwrap();
                let uses = module.lines().filter_map(|l| Some(l.trim().strip_prefix("bazel_dep(name = \"can.")?.split('"').next()?.to_string())).collect();
                (e.file_name().into_string().unwrap(), uses)
            }).collect();
            all.sort_by_key(|(_, uses)| uses.len());
            let node = |(name, uses): &(String, Vec<String>)| {
                let uses: String = std::iter::once("rattle".to_string()).chain(uses.iter().map(|u| format!("can.{u}"))).map(|u| format!(r#"{{"key":"{u}@_","name":"{u}","dependencies":[],"unexpanded":true}}"#)).collect::<Vec<_>>().join(",");
                format!(r#",{{"key":"can.{name}@_","name":"can.{name}","dependencies":[{uses}]}}"#)
            };
            let members: String = all.iter().map(node).collect();
            let graph = format!(r#"{{"key":"<root>","name":"","dependencies":[{{"key":"rattle@_","name":"rattle","dependencies":[]}}{members}]}}"#);
            spec.stdout.as_ref().unwrap().lock().unwrap().write_all(graph.as_bytes()).unwrap();
            return Ok(RunResult::default());
        }
        if programs.is_empty() {
            if !spec.command.iter().any(|w| w == "mod") {
                let mut read = BTreeMap::new();
                files(stage, "", &mut read);
                *self.read.lock().unwrap() = read;
            }
            return self.bazel.run(cancel, spec);
        }
        let of_can = |name: &str| {
            let archives = spec.cas.iter().flat_map(|cas| fs::read_dir(cas.join("sha256")).unwrap());
            archives.filter_map(|e| rack_transport::read_member(fs::File::open(e.unwrap().path()).unwrap(), &format!("{name}-1.0.0/build.rt"), 1 << 20).ok().flatten()).next()
        };
        assert!(spec.command.iter().any(|w| w == "--norun_validations"), "no proof is asked of a build script: {:?}", spec.command);
        self.compiled.lock().unwrap().push(programs.iter().map(|p| p.rsplit('/').next().unwrap().split('.').next().unwrap()).collect::<Vec<_>>().join(" "));
        let out = spec.export_dir.as_ref().unwrap();
        for result in programs {
            let name = result.rsplit('/').next().unwrap().split('.').next().unwrap();
            if result.contains("/external/") && !stage.join(".rack/members").join(name).exists() {
                assert!(spec.command.contains(&format!("@@can.{name}+//:{name}.build_script.program")), "{:?}", spec.command);
                let to = out.join("results").join(result);
                fs::create_dir_all(to.parent().unwrap()).unwrap();
                fs::write(to, of_can(name).expect("the can has a script")).unwrap();
                continue;
            }
            let folder = [stage.join(".rack/members").join(name), stage.clone()].into_iter().find(|d| d.exists()).unwrap();
            assert!(fs::read_to_string(folder.join("BUILD.bazel")).unwrap().contains(&format!("rattle_build_script(\n    name = \"{name}.build_script\"")));
            let to = out.join("results").join(result);
            fs::create_dir_all(to.parent().unwrap()).unwrap();
            fs::copy(folder.join("build.rt"), to).unwrap();
        }
        // On a Mac, the library beside each program.
        for library in spec.results.iter().filter(|r| r.ends_with(".dylib")) {
            fs::write(out.join("results").join(library), "a library").unwrap();
        }
        fs::create_dir_all(out.join("logs")).unwrap();
        fs::write(out.join("logs").join(rack_bazel::EVENTS_LOG), "{\"id\":{},\"finished\":{}}\n").unwrap();
        Ok(RunResult::default())
    }
}

/// A project with a build script, the machine that it is built on, and a file with a line for each run of the script.
pub(crate) struct Scripted {
    pub f: Fixture,
    pub m: Machine,
    pub dir: PathBuf,
    runs: PathBuf,
}

impl Scripted {
    /// `script` is what it does after it has told that it runs.
    pub fn new(script: &str) -> Scripted {
        let f = Fixture::new();
        let dir = f.project("app", "bin");
        let s = Scripted { m: machine(), runs: dir.join("../runs"), dir, f };
        s.write("data.txt", "one\n");
        s.script(script);
        s
    }

    pub fn write(&self, file: &str, text: &str) {
        fs::create_dir_all(self.dir.join(file).parent().unwrap()).unwrap();
        fs::write(self.dir.join(file), text).unwrap();
    }

    pub fn script(&self, script: &str) {
        self.write("build.rt", &format!("#!/bin/sh\nset -eu\necho run >> '{}'\n{script}\n", self.runs.display()));
        self.lock();
    }

    pub fn lock(&self) {
        let m = rack_project::read_manifest(&self.dir).unwrap();
        self.write("BUILD.bazel", std::str::from_utf8(&rack_project::generate_build(&m, rack_project::project_shows(&self.dir).unwrap()).unwrap()).unwrap());
        lock_by_hand(&self.f, &self.dir);
    }

    /// Runs a command, and gives what it returned and how often the script ran.
    pub fn on<T>(&self, go: impl FnOnce(&Env, &Path) -> Result<T>) -> (Result<T>, usize) {
        let _ = fs::remove_file(&self.runs);
        self.f.progress.lock().unwrap().clear();
        let sandbox = || Ok(Box::new(self.m.clone()) as Box<dyn Confine>);
        // Files that change right before a run count as changed since.
        std::thread::sleep(std::time::Duration::from_millis(40));
        let r = go(&Env { sandbox: &sandbox, ..self.f.env() }, &self.dir);
        (r, fs::read_to_string(&self.runs).unwrap_or_default().lines().count())
    }

    #[track_caller]
    fn build(&self) -> usize {
        let (r, runs) = self.on(|e, dir| build(e, dir, &Pick::Here, false));
        r.unwrap();
        runs
    }

    /// What the last build of the crate read of this file.
    pub fn read(&self, file: &str) -> Option<String> {
        self.m.read.lock().unwrap().get(file).cloned()
    }

    /// The script's folder in the project's home.
    fn kept(&self) -> PathBuf {
        self.f.at(&self.dir, "scripts/app")
    }
}

#[test]
fn a_script_runs_as_cargo_runs_one_and_a_build_reads_what_it_left() {
    let s = Scripted::new("mkdir -p \"$OUT_DIR/a b\"; cat data.txt > \"$OUT_DIR/a b/table.rt\"; ln -s 'a b' \"$OUT_DIR/link\"\necho cargo::rustc-link-search=native=$OUT_DIR; echo cargo::warning=mind the gap; echo plain words; pwd\nenv | sort > \"$OUT_DIR/env.txt\"; env -u PWD true; [ -t 0 ] && exit 9; read line && exit 8 || true");
    assert_eq!(s.build(), 1);
    let folder = fs::canonicalize(&s.dir).unwrap();
    assert_eq!(s.read(".rack/ran/said").unwrap(), format!("cargo::rustc-link-search=native=@OUT_DIR@\ncargo::warning=mind the gap\nplain words\n{}\n", folder.display()));
    assert_eq!((s.read(".rack/ran/out/a b/table.rt").unwrap(), s.read(".rack/ran/out/link/table.rt").unwrap()), ("one\n".into(), "one\n".into()));
    let env = s.read(".rack/ran/out/env.txt").unwrap();
    let version = rack_project::read_manifest(&s.dir).unwrap().version;
    for (name, value) in [("CARGO_PKG_NAME", "app"), ("CARGO_PKG_VERSION", version.as_str()), ("CARGO_PKG_VERSION_MAJOR", version.split('.').next().unwrap()), ("TARGET", "x86_64-unknown-linux-gnu"), ("HOST", "x86_64-unknown-linux-gnu"), ("CARGO_CFG_TARGET_OS", "linux"), ("PROFILE", "release"), ("NUM_JOBS", &s.f.env().jobs.to_string()), ("CARGO_MANIFEST_DIR", folder.to_str().unwrap())] {
        assert!(env.lines().any(|line| line == format!("{name}={value}")), "no {name}={value} in\n{env}");
    }
    // The user's own variables too.
    assert!(env.lines().any(|line| line == format!("PATH={}", std::env::var("PATH").unwrap())), "{env}");
    let build = s.read("BUILD.bazel").unwrap();
    assert!(build.contains("ran_in = \".rack/ran/out\"") && s.read("build.rt").is_none(), "{build}");
    assert!(s.f.said().contains("app: mind the gap"), "{}", s.f.said());
    // Nothing of it is in the project.
    assert!(!s.dir.join(".rack").exists());
}

#[test]
fn a_script_runs_again_only_when_what_it_named_has_changed() {
    let s = Scripted::new("cat data.txt tree/x > \"$OUT_DIR/table.rt\"; echo x >> \"$OUT_DIR/kept.txt\"\necho cargo:rerun-if-changed=data.txt; echo cargo::rerun-if-changed=tree");
    s.write("tree/x", "x\n");
    assert_eq!((s.build(), s.build()), (1, 0));
    assert!(!s.f.said().contains("builds again"), "{}", s.f.said());
    // A date alone changes nothing, nor does a file that it did not name.
    s.write("data.txt", "one\n");
    s.write("other.txt", "new\n");
    assert_eq!(s.build(), 0);
    // It named this one, and what it writes is another: the crate is built again.
    s.write("data.txt", "two\n");
    assert_eq!(s.build(), 1);
    assert!(s.f.said().contains("builds again: build.rt's OUT_DIR/kept.txt has changed, and 1 more"), "{}", s.f.said());
    assert_eq!((s.read(".rack/ran/out/table.rt").unwrap(), s.read(".rack/ran/out/kept.txt").unwrap()), ("two\nx\n".into(), "x\nx\n".into()));
    // A file more in a folder that it named.
    s.write("tree/y", "y\n");
    assert_eq!((s.build(), s.build()), (1, 0));
    // Its own text, for which it is compiled again, and only then.
    assert_eq!(s.m.compiled.lock().unwrap().len(), 1);
    s.script("echo cargo::rerun-if-changed=data.txt");
    assert_eq!((s.build(), s.build()), (1, 0));
    assert_eq!(s.m.compiled.lock().unwrap().len(), 2);
    // What it left was changed by somebody else: it starts from an empty OUT_DIR.
    assert!(s.kept().join("out/kept.txt").exists());
    fs::write(s.kept().join("out/table.rt"), "false").unwrap();
    assert_eq!((s.build(), s.build()), (1, 0));
    assert_eq!(fs::read_dir(s.kept().join("out")).unwrap().count(), 0);
}

#[test]
fn a_script_that_named_nothing_rests_on_every_file_of_the_crate() {
    let s = Scripted::new("cat data.txt");
    assert_eq!((s.build(), s.build()), (1, 0));
    s.write("deep/er/new.txt", "new");
    assert_eq!((s.build(), s.build()), (1, 0));
    s.write(".git/HEAD", "ref");
    s.write("other/rack.toml", "");
    s.write("other/x", "x");
    assert_eq!(s.build(), 0);
}

// A name that is there to have a script run each time, and what changes while it runs.
#[test]
fn a_named_file_that_is_missing_or_that_the_script_writes_has_it_run_each_time() {
    let s = Scripted::new("echo cargo::rerun-if-changed=nothing/here");
    assert_eq!((s.build(), s.build()), (1, 1));
    s.script("echo now > written.txt; echo cargo::rerun-if-changed=written.txt");
    assert_eq!((s.build(), s.build()), (1, 1));
}

#[test]
fn a_named_variable_is_compared_by_its_value_which_is_not_kept() {
    let s = Scripted::new("echo cargo::rerun-if-env-changed=PATH; echo cargo::rerun-if-env-changed=RACK_TEST_NEVER_SET");
    assert_eq!((s.build(), s.build()), (1, 0));
    let record = s.kept().join("record.json");
    let was = fs::read_to_string(&record).unwrap();
    assert!(!was.contains(&std::env::var("PATH").unwrap()), "{was}");
    for value in [std::env::var("PATH").unwrap(), "none".into()] {
        let digest = if value == "none" { value } else { rack_project::sha256(value.as_bytes()) };
        assert_eq!(was.matches(&digest).count(), 1, "{was}");
        fs::write(&record, was.replace(&digest, &rack_project::sha256(b"another"))).unwrap();
        assert_eq!((s.build(), s.build()), (1, 0));
    }
}

#[test]
fn a_script_that_fails_stops_the_build_and_its_words_are_shown() {
    let s = Scripted::new("true");
    for (script, message, words) in [
        ("echo looked for zlib; echo no zlib here >&2; exit 3", "the build script of app failed, with status 3", "looked for zlib\nno zlib here"),
        ("echo cargo::error=install zlib first", "the build script of app says that it cannot go on: install zlib first", "cargo::error=install zlib first"),
        ("echo cargo::rustc-lnk-lib=z", "printed a line that rack does not know: cargo::rustc-lnk-lib=z", "cargo::rustc-lnk-lib=z"),
        ("kill -KILL $$", "the build script of app was ended by signal 9", ""),
        ("ln -s /etc/hostname \"$OUT_DIR/name\"", "left a link in OUT_DIR that leads out of it: name leads to /", ""),
        ("ln -s nowhere \"$OUT_DIR/name\"", "left a link in OUT_DIR that leads nowhere: name", ""),
        ("mkdir \"$OUT_DIR/in\"; ln -s .. \"$OUT_DIR/in/up\"", "left a link in OUT_DIR that leads to a folder that it lies in: in/up", ""),
        ("mkfifo \"$OUT_DIR/pipe\"", "left something in OUT_DIR that is no file: pipe", ""),
        ("touch \"$OUT_DIR/a:b\"", "whose name Bazel cannot read", ""),
    ] {
        s.script(script);
        s.m.bazel.ran.lock().unwrap().clear();
        let (r, runs) = s.on(|e, dir| build(e, dir, &Pick::Here, false));
        let e = r.unwrap_err();
        assert!(e.code == Code::BuildFailed && runs == 1 && e.to_string().contains(message), "{script}: {e}");
        assert_eq!((e.text("file"), e.text("diagnostics").unwrap_or_default().trim_end()), (Some("build.rt"), words), "{script}");
        assert!(s.m.bazel.ran.lock().unwrap().is_empty(), "{script}: the crate was built");
        // A failure leaves nothing to go on from.
        assert_eq!(s.on(|e, dir| build(e, dir, &Pick::Here, false)).1, 1, "{script}");
    }
}

#[test]
fn every_command_that_builds_runs_it_and_verify_always_anew() {
    let s = Scripted::new("ls \"$OUT_DIR\"; touch \"$OUT_DIR/there\"; echo cargo::rerun-if-changed=data.txt");
    let verified = |s: &Scripted| s.on(|e, dir| verify(e, dir, &Pick::Here, false, None).map(drop));
    let tested = |s: &Scripted| s.on(|e, dir| test(e, dir, &Pick::Here, false, None, false).map(drop));
    let ran = |s: &Scripted| s.on(|e, dir| run(e, dir, &Pick::Here, false, &[], Arc::new(Mutex::new(vec![])), Arc::new(Mutex::new(vec![]))).map(drop));
    for (what, command) in [("test", &tested as &dyn Fn(&Scripted) -> (Result<()>, usize)), ("verify", &verified), ("run", &ran)] {
        let _ = fs::remove_dir_all(s.kept());
        let (r, runs) = command(&s);
        assert!(runs == 1 && r.is_ok(), "{what}: {r:?}, {runs}");
        assert!(s.read(".rack/ran/said").is_some(), "{what}");
    }
    assert_eq!((s.build(), tested(&s).1), (0, 0));
    for _ in 0..2 {
        assert_eq!(verified(&s).1, 1);
        assert!(!s.read(".rack/ran/said").unwrap().contains("there"), "OUT_DIR was not empty");
    }
    assert_eq!(s.build(), 0);
}

#[test]
fn a_library_found_elsewhere_is_copied_in() {
    let s = Scripted::new("true");
    let elsewhere = s.f.temp("elsewhere");
    fs::create_dir_all(&elsewhere).unwrap();
    fs::write(elsewhere.join("libz.a"), "an archive").unwrap();
    fs::write(elsewhere.join("libother.a"), "not asked for").unwrap();
    s.write("src/ffi.rt", "unsafe extern \"C\" { fn deflate(); }\n");
    s.script(&format!("echo cargo::rustc-link-search=native={0}; echo cargo::rustc-link-search=/usr/lib; echo cargo::rustc-link-lib=static:+whole-archive=z", elsewhere.display()));
    assert_eq!(s.build(), 1);
    assert_eq!(s.read(".rack/ran/said").unwrap(), "cargo::rustc-link-search=native=@OUT_DIR@/.rack-libraries/0\ncargo::rustc-link-search=/usr/lib\ncargo::rustc-link-lib=static:+whole-archive=z\n");
    assert_eq!(s.read(".rack/ran/out/.rack-libraries/0/libz.a").unwrap(), "an archive");
    assert_eq!(s.m.read.lock().unwrap().keys().filter(|f| f.contains(".rack-libraries")).count(), 1);
}

#[test]
fn a_cancelled_script_is_ended_with_all_that_it_started() {
    let s = Scripted::new("sh -c 'trap \"\" TERM; echo $$ > ../child; while :; do sleep 0.1; done' &\necho started > ../started; wait");
    let started = s.dir.join("../started");
    let cancel = s.f.cancel.clone();
    let waits = std::thread::spawn(move || {
        while !started.exists() || !started.with_file_name("child").exists() {
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        cancel.cancel();
    });
    let (r, _) = s.on(|e, dir| build(e, dir, &Pick::Here, false));
    waits.join().unwrap();
    want_code("a cancelled script", r, Code::Cancelled, "the build script of app was cancelled");
    let child: i32 = fs::read_to_string(s.dir.join("../child")).unwrap().trim().parse().unwrap();
    let gone = (0..200).any(|_| {
        std::thread::sleep(std::time::Duration::from_millis(10));
        // SAFETY: signal 0 is sent to nobody.
        unsafe { libc::kill(child, 0) != 0 }
    });
    assert!(gone, "{child} runs on");
}

#[test]
fn a_toolchain_that_runs_no_scripts_is_refused_by_name() {
    let s = Scripted::new("true");
    let mut m = rack_project::read_manifest(&s.dir).unwrap();
    m.toolchain = "0.9.0".into();
    s.write("rack.toml", &m.text());
    let (r, runs) = s.on(|e, dir| lock(e, dir, &LockOptions::default()));
    want_code("a toolchain without build scripts", r, Code::InvalidManifest, "build.rt needs a toolchain that can run a build script, and 0.9.0 cannot");
    assert_eq!(runs, 0);
}

// The program app uses mid, whose script is compiled with floor, which has one of its own. floor's has to have run before mid's is
// compiled, and app needs both though it has none.
#[test]
fn the_script_of_a_member_runs_after_those_of_what_it_is_compiled_with() {
    let f = Fixture::new();
    let parent = f.temp("projects");
    fs::create_dir_all(&parent).unwrap();
    let top = workspace(&parent);
    let runs = top.join("runs");
    for (folder, name, more) in [("crates/a", "floor", "cat made-from > \"$OUT_DIR/floor.rt\"; echo cargo::rerun-if-changed=made-from"), ("crates/b", "mid", "echo cargo::rerun-if-changed=build.rt")] {
        let dir = top.join(folder);
        fs::write(dir.join("build.rt"), format!("#!/bin/sh\necho {name} >> '{}'\n{more}\n", runs.display())).unwrap();
        fs::write(dir.join("made-from"), "one").unwrap();
        let mut m = rack_project::read_manifest(&dir).unwrap();
        if name == "mid" {
            m.build_dependencies = std::mem::take(&mut m.dependencies);
        }
        write_member(&dir, &m);
    }
    lock_members(&f, &top);
    let m = machine();
    let sandbox = || Ok(Box::new(m.clone()) as Box<dyn Confine>);
    let e = Env { sandbox: &sandbox, ..f.env() };
    let ready = |anew: bool| {
        let _ = fs::remove_file(&runs);
        m.compiled.lock().unwrap().clear();
        std::thread::sleep(std::time::Duration::from_millis(40));
        let pr = crate::frozen::prepare(&e, &top.join("app"), &Pick::Here, false).unwrap();
        let ran = crate::scripts::ready(&e, &pr, anew, &|| Ok(())).unwrap().into_keys().collect::<Vec<_>>();
        pr.close().unwrap();
        assert_eq!(ran, ["floor", "mid"]);
        (m.compiled.lock().unwrap().join(", "), fs::read_to_string(&runs).unwrap_or_default().split_whitespace().collect::<Vec<_>>().join(" "))
    };
    let both = ("floor, mid".to_string(), "floor mid".to_string());
    assert_eq!(ready(false), both);
    assert_eq!(ready(false), (String::new(), String::new()));
    // What floor's script left is another, so mid's is another program too.
    fs::write(top.join("crates/a/made-from"), "two").unwrap();
    assert_eq!(ready(false), ("mid".into(), "floor mid".into()));
    // floor's own source is no part of its script, and is one of mid's.
    fs::write(top.join("crates/a/src/more.rt"), "").unwrap();
    assert_eq!(ready(false), ("mid".into(), "mid".into()));
    assert_eq!(ready(true), both);
}

/// A project that uses the can crc, which has C and a build script. That script is compiled with the can tool, which has one of its own.
fn over_a_can(script: &str) -> Scripted {
    let s = Scripted::new("true");
    fs::remove_file(s.dir.join("build.rt")).unwrap();
    let runs = s.runs.display();
    let mut tool = rack_registrytest::Library::new("tool", "1.0.0", &[], "/// One.\npub fn one() -> u8 { 1 }\n".into(), &["0.1.0"]);
    tool.more.insert("build.rt".into(), format!("#!/bin/sh\necho tool >> '{runs}'\necho cargo::rerun-if-changed=build.rt\n"));
    let mut crc = rack_registrytest::Library::new("crc", "1.0.0", &[], "mod ffi;\n/// Two.\npub fn two() -> u8 { 2 }\n".into(), &["0.1.0"]);
    crc.build_deps.insert("tool".into(), "1.0.0".into());
    for (file, text) in [("build.rt", format!("#!/bin/sh\nset -eu\necho crc >> '{runs}'\n{script}\n")), ("c/crc.c", "int crc;\n".into()), ("src/ffi.rt", "unsafe extern \"C\" { fn crc32(); }\n".into())] {
        crc.more.insert(file.into(), text);
    }
    s.f.publish(&[tool, crc]);
    let mut m = rack_project::read_manifest(&s.dir).unwrap();
    m.dependencies.insert("crc".into(), "1.0.0".into());
    s.write("rack.toml", &m.text());
    s
}

fn ran_in_order(s: &Scripted) -> String {
    fs::read_to_string(&s.runs).unwrap_or_default().split_whitespace().collect::<Vec<_>>().join(" ")
}

const COMPILES: &str = "cat c/crc.c > \"$OUT_DIR/libcrc.a\"; pwd > \"$OUT_DIR/where\"; echo dirty > c/crc.c; echo $CARGO_PKG_VERSION\necho cargo::rustc-link-search=$OUT_DIR; echo cargo::rustc-link-lib=static=crc; echo cargo::warning=nobody here can mend this; echo cargo::rerun-if-changed=build.rt";

#[test]
fn the_script_of_a_can_runs_in_a_copy_and_its_results_reach_the_can() {
    let s = over_a_can(COMPILES);
    s.on(|e, dir| lock(e, dir, &LockOptions::default())).0.unwrap();
    assert_eq!(ran_in_order(&s), "", "rack lock runs no script");
    let written = fs::read_to_string(s.dir.join("BUILD.bazel")).unwrap();
    assert!(written.contains("    cc_deps = [],\n") && written.contains("    axioms = [\n        \"crc\",\n    ],\n"), "{written}");
    let r = s.on(|e, dir| build(e, dir, &Pick::Here, false)).0.unwrap();
    assert_eq!((ran_in_order(&s), r.built[0].verdict), ("tool crc".into(), Some(true)));
    // The can is read from a folder, and no other release of it.
    let source: String = s.read(".rack/registry/modules/can.crc/1.0.0/source.json").unwrap();
    assert!(source.contains("\"type\":\"local_path\"") && source.contains("/.rack/cans/crc\""), "{source}");
    assert_eq!(s.read(".rack/cans/crc/.rack/ran/out/libcrc.a").unwrap(), "int crc;\n");
    assert_eq!(s.read(".rack/cans/crc/c/crc.c").unwrap(), "int crc;\n", "what the script did to its own copy is in the can");
    assert_eq!(s.read(".rack/cans/crc/.rack/ran/said").unwrap().lines().next(), Some("1.0.0"));
    assert!(s.read(".rack/cans/crc/BUILD.bazel").unwrap().contains("ran_in = \".rack/ran/out\""));
    assert!(!s.read(".rack/cans/crc/.rack/ran/out/where").unwrap().contains("/cas/") && !s.f.said().contains("nobody here can mend"), "{}", s.f.said());
    // Nothing changed.
    let r = s.on(|e, dir| build(e, dir, &Pick::Here, false)).0.unwrap();
    assert!(ran_in_order(&s).is_empty() && r.built[0].unchanged_since.is_some(), "{r:?}");
    // From scratch each runs from its archive's own files again.
    let r = s.on(|e, dir| verify(e, dir, &Pick::Here, false, None)).0.unwrap();
    assert_eq!((ran_in_order(&s), r.scripts.join(" ")), ("tool crc".into(), "crc tool".into()));
    assert_eq!(s.read(".rack/cans/crc/.rack/ran/out/libcrc.a").unwrap(), "int crc;\n");
    let report = fs::read_to_string(&r.trust_report_path).unwrap();
    assert!(report.contains("- rack ran the build script of the can crc 1.0.0 for this build outside the sandbox"), "{report}");
}

#[test]
fn a_script_of_a_can_that_fails_names_the_can() {
    let s = over_a_can("echo no zlib; exit 4");
    s.on(|e, dir| lock(e, dir, &LockOptions::default())).0.unwrap();
    let e = s.on(|e, dir| build(e, dir, &Pick::Here, false)).0.unwrap_err();
    assert!(e.code == Code::BuildFailed && e.to_string().contains("the build script of crc failed, with status 4"), "{e}");
    assert_eq!((e.text("file"), e.text("diagnostics").map(str::trim_end)), (Some("build.rt of the can crc"), Some("no zlib")));
}

// Somebody has BUILD.bazel name no foreign code, with the seal and the lock's digest made to fit. What the project's own files show does not
// tell, and the can's source does.
#[test]
fn a_file_that_hides_the_foreign_code_of_a_can_is_never_used() {
    let s = over_a_can(COMPILES);
    s.on(|e, dir| lock(e, dir, &LockOptions::default())).0.unwrap();
    let m = rack_project::read_manifest(&s.dir).unwrap();
    let hidden = rack_project::generate_build(&m, rack_project::project_shows(&s.dir).unwrap()).unwrap();
    let (was, lock) = (fs::read(s.dir.join("BUILD.bazel")).unwrap(), fs::read_to_string(s.dir.join("rack.lock")).unwrap());
    let digest = rack_project::sha256(&was);
    assert!(lock.matches(&digest).count() == 1 && was != hidden);
    s.write("BUILD.bazel", std::str::from_utf8(&hidden).unwrap());
    s.write("rack.lock", &lock.replace(&digest, &rack_project::sha256(&hidden)));
    for (what, r) in [("rack build", s.on(|e, dir| build(e, dir, &Pick::Here, false).map(drop)).0), ("rack verify", s.on(|e, dir| verify(e, dir, &Pick::Here, false, None).map(drop)).0)] {
        want_code(what, r, Code::StaleLock, "BUILD.bazel does not name the crates below it that have foreign code as their sources have it: run `rack lock`");
    }
    assert_eq!(ran_in_order(&s), "");
}

// Its author's own check: the script runs from nothing, and the can has the files that it reads.
#[test]
fn a_crate_with_c_and_a_script_is_prepared_with_its_files() {
    let s = Scripted::new("true");
    let dir = s.f.project("crc", "lib");
    let runs = s.runs.display();
    for (file, text) in [
        ("build.rt", format!("#!/bin/sh\nset -eu\necho crc >> '{runs}'\nls \"$OUT_DIR\"\ncat c/crc.c > \"$OUT_DIR/libcrc.a\"\necho cargo::rustc-link-search=$OUT_DIR; echo cargo::rustc-link-lib=static=crc; echo cargo::rerun-if-changed=c\n")),
        ("c/crc.c", "int crc;\n".into()),
        ("src/ffi.rt", "unsafe extern \"C\" { fn crc32(); }\n".into()),
        (".gitignore", "target\n".into()),
    ] {
        fs::create_dir_all(dir.join(file).parent().unwrap()).unwrap();
        fs::write(dir.join(file), text).unwrap();
    }
    let source = fs::read_to_string(dir.join("src/lib.rt")).unwrap();
    fs::write(dir.join("src/lib.rt"), source + "\nmod ffi;\n").unwrap();
    let m = rack_project::read_manifest(&dir).unwrap();
    fs::write(dir.join("BUILD.bazel"), rack_project::generate_build(&m, rack_project::project_shows(&dir).unwrap()).unwrap()).unwrap();
    lock_by_hand(&s.f, &dir);
    let out = s.f.temp("prepared");
    let made = s.on(|e, _| can_prepare(e, &dir, &out)).0.unwrap();
    assert_eq!(ran_in_order(&s), "crc");
    assert_eq!(s.read(".rack/ran/out/libcrc.a").unwrap(), "int crc;\n");
    let mut names = vec![];
    for e in tar::Archive::new(flate2::read::GzDecoder::new(fs::File::open(&made.archive_path).unwrap())).entries().unwrap() {
        names.push(e.unwrap().path().unwrap().strip_prefix("crc-0.1.0").unwrap().to_string_lossy().into_owned());
    }
    assert!(["build.rt", "c/crc.c", "src/ffi.rt"].iter().all(|f| names.iter().any(|n| n == f)) && !names.iter().any(|n| n.contains(".gitignore") || n.contains("rack.lock")), "{names:?}");
}

// The registry's own check runs the scripts from nothing too, and holds BUILD.bazel against the sources of the cans below.
#[test]
fn the_registry_runs_the_scripts_and_tells_foreign_code_that_is_not_named() {
    let s = over_a_can(COMPILES);
    s.on(|e, dir| lock(e, dir, &LockOptions::default())).0.unwrap();
    let cat = s.f.manager.catalog(&s.f.cancel, false).unwrap();
    let release = |name: &str| rack_registry::Release { record: crate::consumer::record_of(&cat, name, "1.0.0").unwrap().clone(), yanked: false };
    let proved = |s: &Scripted| {
        s.on(|e, dir| {
            let inst = e.manager.use_toolchain(e.cancel, "0.1.0")?;
            let req = rack_publish::CheckRequest { dir: dir.into(), toolchain: inst.manifest.clone(), releases: vec![release("tool"), release("crc")], cas: e.manager.dirs.cas() };
            let r = registry_prove(e, &inst, None, &req);
            inst.release()?;
            r
        })
        .0
    };
    assert_eq!(proved(&s).unwrap().graph.len(), 2);
    assert_eq!((ran_in_order(&s), s.read(".rack/cans/crc/.rack/ran/out/libcrc.a").as_deref()), ("tool crc".into(), Some("int crc;\n")));
    let m = rack_project::read_manifest(&s.dir).unwrap();
    s.write("BUILD.bazel", std::str::from_utf8(&rack_project::generate_build(&m, rack_project::project_shows(&s.dir).unwrap()).unwrap()).unwrap());
    let e = proved(&s).unwrap_err();
    assert_eq!((e.code, e.text("rule"), e.text("cans")), (Code::Policy, Some("generated-file"), Some("crc")));
    // Why, and what each of the two who may read it can do.
    for part in ["the can crc, which app uses, calls C, and the BUILD.bazel of app does not name it", "If you are the crate's author, run `rack lock`", "a recipe does not know what the cans below a crate call. The crate's author can then publish it, with a rack.toml of their own"] {
        assert!(e.to_string().contains(part), "{e}");
    }
}

/// The compiler that a project names: an archive with one program, which says what it is.
fn compiler(says: &str) -> Vec<u8> {
    let mut tar = tar::Builder::new(flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::fast()));
    let text = format!("#!/bin/sh\necho {says}\n");
    let mut h = tar::Header::new_gnu();
    h.set_size(text.len() as u64);
    h.set_mode(0o755);
    tar.append_data(&mut h, "cc/bin/cc", text.as_bytes()).unwrap();
    tar.into_inner().unwrap().finish().unwrap()
}

const COMPILER: &str = "https://github.com/maker/cc.tar.gz";

/// Has the project name the compiler by this digest.
fn names_compiler(s: &Scripted, sha256: &str) {
    let mut m = rack_project::read_manifest(&s.dir).unwrap();
    let cc = rack_schema::Download { url: COMPILER.into(), sha256: sha256.into(), license: "MIT".into(), unpack: true, system: None };
    let elsewhere = rack_schema::Download { url: "https://github.com/maker/none".into(), system: Some("macos".into()), unpack: false, ..cc.clone() };
    m.several.downloads = [("cc".to_string(), cc), ("other".to_string(), elsewhere)].into();
    s.write("rack.toml", &m.text());
    s.lock();
}

// A build script starts the very tool that its project names, from a folder that a variable says. It runs again when the project
// names another; what is for another system is not fetched.
#[test]
fn a_script_is_given_the_tool_that_its_project_names() {
    let s = Scripted::new("\"$RACK_DOWNLOAD_CC/cc/bin/cc\" > \"$OUT_DIR/said.txt\"; [ -z \"${RACK_DOWNLOAD_OTHER:-}\" ]\necho cargo::rerun-if-changed=build.rt");
    let archive = compiler("pinned");
    s.f.origin.put(COMPILER, archive.clone());
    names_compiler(&s, &rack_transport::sha256_hex(&archive));
    let (offline, runs) = s.on(|e, dir| build(e, dir, &Pick::Here, true));
    want_code("a build without the network", offline, Code::CacheMiss, "cc of app is not in the cache, or was changed there: run `rack fetch`");
    assert_eq!(runs, 0);
    let fetched = s.on(fetch).0.unwrap();
    assert_eq!((fetched.downloads, s.f.origin.hits(COMPILER)), (vec!["cc of app".to_string()], 1));
    s.on(|e, dir| build(e, dir, &Pick::Here, true)).0.unwrap();
    assert_eq!(s.read(".rack/ran/out/said.txt").unwrap(), "pinned\n");
    assert_eq!((s.build(), s.f.origin.hits(COMPILER)), (0, 1));
    // Once the tool is cleared, what it made still holds.
    assert!(s.on(|e, _| cache_prune(e)).0.unwrap().removed_bytes > 0);
    assert_eq!((s.build(), s.f.origin.hits(COMPILER)), (0, 1));
    let newer = compiler("newer");
    s.f.origin.put(COMPILER, newer.clone());
    names_compiler(&s, &rack_transport::sha256_hex(&newer));
    assert_eq!((s.build(), s.read(".rack/ran/out/said.txt").unwrap().as_str()), (1, "newer\n"));
}

// The tool is not what its project says: the build stops before anything of it is unpacked or run.
#[test]
fn a_tool_with_another_digest_is_refused_before_anything_of_it_runs() {
    let s = Scripted::new("\"$RACK_DOWNLOAD_CC/cc/bin/cc\" > \"$OUT_DIR/said.txt\"");
    s.f.origin.put(COMPILER, compiler("another"));
    names_compiler(&s, &"a".repeat(64));
    let (r, runs) = s.on(|e, dir| build(e, dir, &Pick::Here, false));
    want_code("a tool with another digest", r, Code::Integrity, "nothing of it was unpacked or started");
    let left: Vec<_> = fs::read_dir(s.f.manager.dirs.downloads()).unwrap().map(|e| e.unwrap().file_name().into_string().unwrap()).filter(|n| !n.ends_with(".lock")).collect();
    assert_eq!((runs, left, s.kept().join("record.json").exists()), (0, vec![], false));
}
