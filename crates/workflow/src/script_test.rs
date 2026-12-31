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
    /// What each script was given that ran confined.
    pub confined: Arc<Mutex<Vec<Spec>>>,
}

pub(crate) fn machine() -> Machine {
    Machine { bazel: Played { theorem: "a theorem", ..Played::default() }, compiled: Default::default(), read: Default::default(), started: Default::default(), confined: Default::default() }
}

fn files(dir: &Path, rel: &str, out: &mut BTreeMap<String, String>) {
    for e in fs::read_dir(dir).unwrap().map(|e| e.unwrap()) {
        let at = format!("{rel}{}", e.file_name().to_str().unwrap());
        if e.file_type().unwrap().is_dir() { files(&e.path(), &format!("{at}/"), out) } else { drop(out.insert(at, fs::read_to_string(e.path()).unwrap_or_default())) }
    }
}

/// Runs a confined script as a process of this computer, in a folder that stands for the sandbox's root: what it is given and what is taken of it are
/// as in the sandbox, and nothing keeps it in. tests/staged.rs has what does.
fn play_confined(spec: &Spec) -> Result<RunResult> {
    fn copy(from: &Path, to: &Path) {
        fs::create_dir_all(to).unwrap();
        for e in fs::read_dir(from).unwrap().map(|e| e.unwrap()) {
            let to = to.join(e.file_name());
            if e.file_type().unwrap().is_dir() { copy(&e.path(), &to) } else { let _ = fs::copy(e.path(), to).unwrap(); }
        }
    }
    let export = spec.export_dir.as_ref().unwrap();
    let root = export.with_file_name("root");
    copy(spec.input.as_ref().unwrap(), &root.join("scratch/workspace"));
    for (name, host) in &spec.given {
        copy(host, &root.join("given").join(name));
    }
    for (to, from) in &spec.copies {
        copy(&root.join(from.trim_start_matches('/')), &root.join("scratch").join(to));
    }
    let here = |text: &str| text.replace("/scratch/", &format!("{}/scratch/", root.display())).replace("/given/", &format!("{}/given/", root.display()));
    let out = std::process::Command::new(here(&spec.command[0])).current_dir(root.join("scratch/workspace")).env_clear().env("PATH", "/usr/bin:/bin").envs(spec.env.iter().map(|(k, v)| (k, here(v)))).output().unwrap();
    for (sink, said) in [(&spec.stdout, &out.stdout), (&spec.stderr, &out.stderr)] {
        let said = String::from_utf8_lossy(said).replace(root.to_str().unwrap(), "");
        sink.as_ref().unwrap().lock().unwrap().write_all(said.as_bytes()).unwrap();
    }
    if out.status.success() && fs::read_dir(root.join("scratch/script-out")).unwrap().any(|e| e.unwrap().file_type().unwrap().is_symlink()) {
        // As the init says it of a link that leads out.
        spec.stderr.as_ref().unwrap().lock().unwrap().write_all(b"rack sandbox: cannot export: trees/script-out/x resolves to /etc/passwd, outside /scratch\n").unwrap();
        return Ok(RunResult { exit_code: 125, init_failed: true, ..RunResult::default() });
    }
    if out.status.success() {
        fs::create_dir_all(export.join("links")).unwrap();
        for tree in &spec.trees {
            copy(&root.join("scratch").join(&tree.path), &export.join("trees").join(&tree.path));
            fs::write(export.join("links").join(format!("{}.json", tree.path)), "{}").unwrap();
        }
    }
    Ok(RunResult { exit_code: out.status.code().unwrap(), ..RunResult::default() })
}

impl Confine for Machine {
    fn run(&self, cancel: &Cancel, spec: &Spec) -> Result<RunResult> {
        if spec.command[0].starts_with("/scratch/script/") {
            self.confined.lock().unwrap().push(spec.clone());
            return play_confined(spec);
        }
        let programs: Vec<&String> = spec.results.iter().filter(|r| r.ends_with(".build_script.program")).collect();
        // The toolchain's tracer, which this machine has not.
        let Some(stage) = &spec.input else { return Ok(RunResult { exit_code: 1, ..RunResult::default() }) };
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
        if spec.command.iter().any(|w| w == "mod") && stage.join(".rack/members/helper").exists() {
            // A package of several programs, which use nothing of each other's.
            let mut names: Vec<String> = fs::read_dir(stage.join(".rack/members")).unwrap().map(|e| e.unwrap().file_name().into_string().unwrap()).collect();
            names.sort();
            let programs: String = names.iter().map(|name| format!(r#",{{"key":"can.{name}@_","name":"can.{name}","dependencies":[{{"key":"rattle@_","name":"rattle","unexpanded":true}}]}}"#)).collect();
            let graph = format!(r#"{{"key":"<root>","name":"","dependencies":[{{"key":"rattle@_","name":"rattle","dependencies":[]}}{programs}]}}"#);
            spec.stdout.as_ref().unwrap().lock().unwrap().write_all(graph.as_bytes()).unwrap();
            return Ok(RunResult::default());
        }
        if spec.command.iter().any(|w| w == "mod") && stage.join(".rack/members").exists() {
            // The workspace's own graph: app uses mid, and mid uses floor.
            let node = |name: &str, uses: Option<&str>| {
                let uses: String = ["rattle"].into_iter().map(String::from).chain(uses.map(|u| format!("can.{u}"))).map(|u| format!(r#"{{"key":"{u}@_","name":"{u}","dependencies":[],"unexpanded":true}}"#)).collect::<Vec<_>>().join(",");
                format!(r#",{{"key":"can.{name}@_","name":"can.{name}","dependencies":[{uses}]}}"#)
            };
            let members: String = [node("floor", None), node("mid", Some("floor")), node("app", Some("mid"))].concat();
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
        Scripted::over(Fixture::new(), script)
    }

    pub fn over(f: Fixture, script: &str) -> Scripted {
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
        let p = self.f.open(&self.dir);
        let build = p.read_generated(&rack_project::Workspace::alone(m.clone(), vec![]).unwrap(), &generation_toolchain(&m.toolchain), None).unwrap().remove(0).want_build;
        p.close().unwrap();
        self.write("BUILD.bazel", std::str::from_utf8(&build).unwrap());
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

    /// The scripts that ran confined since this was last asked, by their crates' names.
    fn confined(&self) -> String {
        std::mem::take(&mut *self.m.confined.lock().unwrap()).iter().map(|spec| spec.env["CARGO_PKG_NAME"].clone()).collect::<Vec<_>>().join(" ")
    }

    /// The registry's check of the project over these cans, by `check`.
    fn registry<T>(&self, cans: &[&str], check: impl Fn(&Env, &rack_toolchain::Installed, &rack_publish::CheckRequest) -> Result<T>) -> Result<T> {
        let cat = self.f.manager.catalog(&self.f.cancel, false).unwrap();
        let releases: Vec<_> = cans.iter().map(|name| rack_registry::Release { record: crate::consumer::record_of(&cat, name, "1.0.0").unwrap().clone(), yanked: false }).collect();
        self.on(|e, dir| {
            let inst = e.manager.use_toolchain(e.cancel, "0.1.0")?;
            let r = check(e, &inst, &rack_publish::CheckRequest { dir: dir.into(), toolchain: inst.manifest.clone(), releases, cas: e.manager.dirs.cas() });
            inst.release()?;
            r
        })
        .0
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

// Each word of Cargo's for the linker has its effect, in both spellings, or is an error or a warning: what is dropped without a word is found
// only as a program does not link, or worse. A toolchain's rules know the plainest words alone, so these are what a build reads.
#[test]
fn each_of_cargos_words_for_the_linker_counts() {
    for (said, read) in [
        ("cargo::rustc-flags=-L native=/usr/lib/x -lz -l static=sum", "cargo::rustc-link-search=native=/usr/lib/x\ncargo::rustc-link-lib=z\ncargo::rustc-link-lib=static=sum\n"),
        ("cargo:rustc-flags=-L/usr/lib/x  -l z", "cargo::rustc-link-search=/usr/lib/x\ncargo::rustc-link-lib=z\n"),
        ("cargo::rustc-link-arg-bin=app=-Wl,-z,now", "cargo::rustc-link-arg-bins=-Wl,-z,now\n"),
        ("cargo:rustc-link-arg-bin=app=--defsym=a=0", "cargo::rustc-link-arg-bins=--defsym=a=0\n"),
        // The script's own word, for the scripts above it.
        ("cargo:root=/usr", "cargo:root=/usr\n"),
    ] {
        let s = over_c(&format!("echo '{said}'"));
        s.build();
        assert_eq!(s.read(".rack/ran/said").unwrap(), read, "{said}");
    }
    for (said, why) in [
        ("cargo::rustc-flags=-L /usr/lib -C opt-level=3", "gives an option in `rustc-flags` that is neither -l nor -L: -C"),
        ("cargo:rustc-flags=-L", "gives -L in `rustc-flags` and nothing after it"),
        ("cargo::rustc-link-arg-bin=other=-s", "gives an option to the program `other` (cargo::rustc-link-arg-bin=other=-s), and its crate is the program `app`"),
        ("cargo::rustc-link-arg-bin=-s", "printed a line that rack does not know: cargo::rustc-link-arg-bin=-s"),
    ] {
        let (r, _) = over_c(&format!("echo '{said}'")).on(|e, dir| build(e, dir, &Pick::Here, false));
        want_code(said, r, Code::BuildFailed, why);
    }
    // rack makes no shared library, so what is for one alone changes nothing, and that is said.
    for word in ["cargo::rustc-link-arg-cdylib", "cargo::rustc-cdylib-link-arg", "cargo:rustc-cdylib-link-arg"] {
        let s = over_c(&format!("echo {word}=-s"));
        s.build();
        assert!(s.f.said().contains(&format!("app: rack makes no shared library, so this changes nothing: {word}=-s")), "{}", s.f.said());
    }
    let s = over_c("echo cargo::rustc-link-arg-tests=-s");
    s.build();
    assert!(s.f.said().contains("app: rack cannot give the tests alone an option for the linker, so this changes nothing: cargo::rustc-link-arg-tests=-s."), "{}", s.f.said());
}

/// A program that calls C, with this build script.
fn over_c(script: &str) -> Scripted {
    let s = Scripted::new("true");
    s.write("src/ffi.rt", "unsafe extern \"C\" { fn f(); }\n");
    s.script(script);
    s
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
        ("echo no openssl; kill -ILL $$", "the build script of app panicked", "no openssl"),
        ("kill -TRAP $$", "the build script of app ran out of room", ""),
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

// On a Mac the sandbox shows of /usr and /Library what Apple put there, and no library that a person did.
#[test]
fn what_a_mac_has_from_elsewhere_is_copied_in() {
    use crate::script::lies_in_the_system;
    for (folder, linux, mac) in [("/usr/lib", true, true), ("/usr/local/lib", true, false), ("/opt/homebrew/lib", false, false), ("/usr/library", true, false), ("/System/Library/Frameworks", false, true), ("/Library/Frameworks", false, false), ("/Library/Developer/CommandLineTools/SDKs/MacOSX.sdk/usr/lib", false, true)] {
        let of = |target| lies_in_the_system(Path::new(folder), target);
        assert_eq!((of("x86_64-linux"), of(rack_schema::MACOS_ARM64)), (linux, mac), "{folder}");
    }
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
    let made = s.on(|e, _| can_prepare(e, &dir, &[], &out)).0.unwrap();
    assert_eq!((ran_in_order(&s), s.confined()), ("crc".into(), "crc".into()));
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
    let proved = |s: &Scripted| s.registry(&["tool", "crc"], |e, inst, req| registry_prove(e, inst, None, None, req));
    assert_eq!(proved(&s).unwrap().graph.len(), 2);
    assert_eq!((ran_in_order(&s), s.read(".rack/cans/crc/.rack/ran/out/libcrc.a").as_deref()), ("tool crc".into(), Some("int crc;\n")));
    let m = rack_project::read_manifest(&s.dir).unwrap();
    s.write("BUILD.bazel", std::str::from_utf8(&rack_project::generate_build(&m, rack_project::project_shows(&s.dir).unwrap()).unwrap()).unwrap());
    let e = proved(&s).unwrap_err();
    assert_eq!((e.code, e.text("rule"), e.text("cans")), (Code::Policy, Some("generated-file"), Some("crc")));
    // Why, and what each of the two who may read it can do.
    for part in ["the can crc, which app uses, calls C, and the BUILD.bazel of app does not name it", "If you are the crate's author, run `rack lock`", "If a recipe packages it, `foreign` in the version's table is not what these cans call: run `rack can prepare --recipe` again"] {
        assert!(e.to_string().contains(part), "{e}");
    }
}

/// [`over_a_can`], where the can crc brings a library and says this of it, and the project's own script writes down the variables that it finds.
fn over_a_library(says: &str, links: [&str; 2]) -> Scripted {
    let s = Scripted::new("env | grep -E '^(DEP|CARGO_MANIFEST_LINKS)' | sort > \"$OUT_DIR/told\" || true; echo cargo::rerun-if-changed=build.rt");
    let runs = s.runs.display();
    let mut tool = rack_registrytest::Library::new("tool", "1.0.0", &[], "/// One.\npub fn one() -> u8 { 1 }\n".into(), &["0.1.0"]);
    tool.links = Some(links[1].into());
    tool.more.insert("build.rt".into(), format!("#!/bin/sh\necho tool >> '{runs}'\necho cargo::metadata=of=tool\necho cargo::rerun-if-changed=build.rt\n"));
    let mut crc = rack_registrytest::Library::new("crc", "1.0.0", &[], "mod ffi;\n/// Two.\npub fn two() -> u8 { 2 }\n".into(), &["0.1.0"]);
    crc.links = Some(links[0].into());
    crc.build_deps.insert("tool".into(), "1.0.0".into());
    for (file, text) in [("build.rt", format!("#!/bin/sh\nset -eu\necho crc >> '{runs}'\nenv | grep ^DEP > \"$OUT_DIR/told\" || true\n{says}\necho cargo::rerun-if-changed=build.rt\n")), ("src/ffi.rt", "unsafe extern \"C\" { fn crc32(); }\n".into())] {
        crc.more.insert(file.into(), text);
    }
    s.f.publish(&[tool, crc]);
    let mut m = rack_project::read_manifest(&s.dir).unwrap();
    m.dependencies.insert("crc".into(), "1.0.0".into());
    s.write("rack.toml", &m.text());
    s
}

#[test]
fn a_script_is_told_what_those_that_its_crate_uses_said_of_their_library() {
    let s = over_a_library("echo cargo::metadata=include=$OUT_DIR/include; echo cargo:lib-dir=/opt/a=b; echo cargo:warning=not a word of it; echo cargo::metadata=include=$OUT_DIR/inc", ["crc-32", "tool"]);
    s.on(|e, dir| lock(e, dir, &LockOptions::default())).0.unwrap();
    s.build();
    let out = fs::canonicalize(s.f.at(&s.dir, "scripts/crc").join("out")).unwrap();
    // Of a key that is said twice, the last. Not what tool said: the project does not use it, and crc's script alone does.
    assert_eq!(s.read(".rack/ran/out/told").unwrap(), format!("DEP_CRC_32_INCLUDE={}/inc\nDEP_CRC_32_LIB_DIR=/opt/a=b\n", out.display()));
    assert_eq!(s.read(".rack/cans/crc/.rack/ran/out/told").unwrap(), "");
    assert_eq!(ran_in_order(&s), "tool crc run");
    // The script of a crate that brings a library finds its name.
    let mut m = rack_project::read_manifest(&s.dir).unwrap();
    m.links = Some("app".into());
    s.write("rack.toml", &m.text());
    s.on(|e, dir| lock(e, dir, &LockOptions::default())).0.unwrap();
    s.build();
    assert!(s.read(".rack/ran/out/told").unwrap().starts_with("CARGO_MANIFEST_LINKS=app\nDEP_CRC_32_INCLUDE="));
}

#[test]
fn a_word_for_other_scripts_needs_links() {
    let s = Scripted::new("echo cargo::metadata=root=/usr; echo cargo::rerun-if-changed=build.rt");
    s.build();
    assert!(s.f.said().contains("app: no other script is told of this, since rack.toml has no `links` with the library that the crate brings: cargo::metadata=root=/usr"), "{}", s.f.said());
}

// The two names are one in a variable, and one library. Whoever reads the refusal has to know where each comes from.
#[test]
fn two_crates_that_bring_one_library_are_refused_as_rack_locks() {
    let s = over_a_library("true", ["z-1", "Z_1"]);
    let before = fs::read(s.dir.join("rack.lock")).unwrap();
    let (r, runs) = s.on(|e, dir| lock(e, dir, &LockOptions::default()));
    want_code("two owners", r, Code::Resolution, "two crates bring the C library \"z-1\", and only one may: crc@1.0.0, which app uses; and tool@1.0.0, which crc uses");
    assert_eq!((runs, fs::read(s.dir.join("rack.lock")).unwrap()), (0, before), "nothing is written, and no script runs");
    // The project itself may be one of the two.
    let s = over_a_library("true", ["z", "tool"]);
    let mut m = rack_project::read_manifest(&s.dir).unwrap();
    m.links = Some("z".into());
    s.write("rack.toml", &m.text());
    want_code("the project's own", s.on(|e, dir| lock(e, dir, &LockOptions::default())).0, Code::Resolution, "only one may: app here, which no other crate here uses; and crc@1.0.0, which app uses");
}

#[test]
fn links_without_a_build_script_is_refused() {
    let s = Scripted::new("true");
    fs::remove_file(s.dir.join("build.rt")).unwrap();
    let mut m = rack_project::read_manifest(&s.dir).unwrap();
    m.links = Some("z".into());
    s.write("rack.toml", &m.text());
    want_code("no script", s.on(|e, dir| lock(e, dir, &LockOptions::default())).0, Code::InvalidManifest, "rack.toml: links: says that app brings the library \"z\", and it has no build.rt that would link it");
}

// Nobody declared anything here: the linker would take the first of the two and be quiet.
#[test]
fn two_static_libraries_of_one_name_are_refused_unless_they_are_one_file() {
    let links = |text: &str| format!("printf '{text}' > \"$OUT_DIR/libsum.a\"; echo cargo::rustc-link-search=native=$OUT_DIR; echo cargo::rustc-link-lib=static=sum");
    for (own, refused) in [("another", true), ("the same", false)] {
        let s = over_a_can(&links("the same"));
        s.write("src/ffi.rt", "unsafe extern \"C\" { fn sum(); }\n");
        s.write("build.rt", &format!("#!/bin/sh\nset -eu\n{}\necho cargo::rerun-if-changed=build.rt\n", links(own)));
        s.on(|e, dir| lock(e, dir, &LockOptions::default())).0.unwrap();
        let (r, _) = s.on(|e, dir| build(e, dir, &Pick::Here, false));
        match refused {
            true => want_code(own, r, Code::BuildFailed, "app is linked with two static libraries called \"sum\" that are not the same: the build script of app links one, and that of crc the other"),
            false => drop(r.unwrap()),
        }
    }
}

// mid's script names nothing but itself. What it is told of floor's library is a path, and the files there are others now.
#[test]
fn a_script_runs_again_when_one_that_it_is_told_by_left_something_else() {
    let f = Fixture::new();
    let parent = f.temp("projects");
    fs::create_dir_all(&parent).unwrap();
    let top = workspace(&parent);
    let runs = top.join("runs");
    for (folder, name, more) in [("crates/a", "floor", "cat made-from > \"$OUT_DIR/floor.h\"; echo cargo::metadata=include=$OUT_DIR; echo cargo::rerun-if-changed=made-from"), ("crates/b", "mid", "cat \"$DEP_FLOOR_INCLUDE/floor.h\" > \"$OUT_DIR/seen\"; echo cargo::rerun-if-changed=build.rt")] {
        let dir = top.join(folder);
        fs::write(dir.join("build.rt"), format!("#!/bin/sh\nset -eu\necho {name} >> '{}'\n{more}\n", runs.display())).unwrap();
        fs::write(dir.join("made-from"), "one").unwrap();
        let mut m = rack_project::read_manifest(&dir).unwrap();
        m.links = (name == "floor").then(|| "floor".into());
        write_member(&dir, &m);
    }
    lock_members(&f, &top);
    let machine = machine();
    let sandbox = || Ok(Box::new(machine.clone()) as Box<dyn Confine>);
    let e = Env { sandbox: &sandbox, ..f.env() };
    let ran = || {
        let _ = fs::remove_file(&runs);
        std::thread::sleep(std::time::Duration::from_millis(40));
        let pr = crate::frozen::prepare(&e, &top.join("app"), &Pick::Here, false).unwrap();
        crate::scripts::ready(&e, &pr, false, &|| Ok(())).unwrap();
        pr.close().unwrap();
        fs::read_to_string(&runs).unwrap_or_default().split_whitespace().collect::<Vec<_>>().join(" ")
    };
    assert_eq!((ran(), ran()), ("floor mid".into(), "".into()));
    fs::write(top.join("crates/a/made-from"), "two").unwrap();
    assert_eq!(ran(), "floor mid");
    let seen = f.at(&top, "scripts/mid").join("out/seen");
    assert_eq!(fs::read_to_string(seen).unwrap(), "two");
}

// A recipe is a rack.toml, and the author's source shows no C: only the cans below tell. rack writes their names in the version's table, and the
// can's BUILD.bazel is the one that `rack lock` writes for its author.
#[test]
fn a_recipe_over_a_can_with_c_names_it_in_the_versions_table() {
    let s = over_a_can(COMPILES);
    let mut m = rack_project::read_manifest(&s.dir).unwrap();
    (m.description, m.homepage, m.license) = (Some("A program over C".into()), Some("https://cans.test/app".into()), Some("Apache-2.0".into()));
    s.write("rack.toml", &m.text());
    fs::copy(Path::new(env!("CARGO_MANIFEST_DIR")).join("../../LICENSE"), s.dir.join("LICENSE")).unwrap();
    s.on(|e, dir| lock(e, dir, &LockOptions::default())).0.unwrap();
    let written = fs::read(s.dir.join("BUILD.bazel")).unwrap();
    let (clone, recipe) = (s.f.temp("clone"), s.f.temp("recipe"));
    fs::create_dir_all(clone.join("app")).unwrap();
    for name in ["src", "specs", "proofs", "README.md", "LICENSE"] {
        if s.dir.join(name).exists() {
            fs::rename(s.dir.join(name), clone.join("app").join(name)).unwrap();
        }
    }
    fs::rename(s.dir.join("rack.toml"), &recipe).unwrap();
    for args in [&["init", "-q", "-b", "main"][..], &["add", "-A"], &["commit", "-q", "-m", "app"], &["remote", "add", "origin", "https://github.com/alice/app.git"]] {
        crate::recipe_test::git(&clone, args);
    }
    let made = s.on(|e, _| can_prepare_by_recipe(e, &clone.join("app"), &recipe, &[], &s.f.temp("prepared"))).0.unwrap();
    let (_, table) = made.version.unwrap();
    assert!(table.contains("\nforeign = [\"crc\"]\n"), "{table}");
    let packed = rack_transport::read_member(fs::File::open(&made.archive_path).unwrap(), "app-0.1.0/BUILD.bazel", 1 << 20).unwrap().unwrap();
    assert_eq!(String::from_utf8(packed).unwrap(), String::from_utf8(written).unwrap());
    assert!(s.f.said().contains("the version's table names crc, below app, for calling C"), "{}", s.f.said());
}

// Cargo gives a script the numbers of a version and what makes it a pre-release, each apart.
#[test]
fn a_script_is_told_what_makes_its_version_a_pre_release() {
    let s = Scripted::new("env | sort > \"$OUT_DIR/env.txt\"");
    let manifest = fs::read_to_string(s.dir.join("rack.toml")).unwrap();
    let version = rack_project::read_manifest(&s.dir).unwrap().version;
    fs::write(s.dir.join("rack.toml"), manifest.replace(&format!("version = \"{version}\""), "version = \"3.2.1-rc.4+a.5\"")).unwrap();
    assert_eq!(s.build(), 1);
    let env = s.read(".rack/ran/out/env.txt").unwrap();
    for line in ["CARGO_PKG_VERSION=3.2.1-rc.4+a.5", "CARGO_PKG_VERSION_MAJOR=3", "CARGO_PKG_VERSION_MINOR=2", "CARGO_PKG_VERSION_PATCH=1", "CARGO_PKG_VERSION_PRE=rc.4"] {
        assert!(env.lines().any(|l| l == line), "no {line} in\n{env}");
    }
}

// The programs of a package share its build script, which runs once: each is told what is for it, and one without foreign code nothing of what the
// others are linked with, which Rattle would refuse there.
#[test]
fn the_programs_of_a_package_share_its_script() {
    let s = Scripted::new("true");
    s.write("src/ffi.rt", "unsafe extern \"C\" { fn f(); }\n");
    s.write("src/bin/helper/main.rt", "fn main() {}\n#[test] fn t() {}\n");
    s.write("src/bin/helper/specs/Lib.antt", "");
    s.script("echo made > \"$OUT_DIR/table.rt\"; echo cargo::rustc-link-lib=z; echo cargo::rustc-link-arg-bin=app=-s; echo cargo::rustc-link-arg-bin=helper=-x; echo cargo::rustc-cfg=fast");
    let (r, runs) = s.on(|e, dir| build(e, dir, &Pick::Here, false));
    let r = r.unwrap();
    assert_eq!((r.built.iter().map(|b| b.name.as_str()).collect::<Vec<_>>(), r.workspace, runs), (vec!["app", "helper"], true, 1));
    let read = |member: &str, file: &str| s.read(&format!(".rack/members/{member}/{file}"));
    assert_eq!(read("app", ".rack/ran/said").unwrap(), "cargo::rustc-link-lib=z\ncargo::rustc-link-arg-bins=-s\ncargo::rustc-cfg=fast\n");
    assert_eq!(read("helper", ".rack/ran/said").unwrap(), "cargo::rustc-cfg=fast\n");
    assert_eq!((read("app", ".rack/ran/out/table.rt"), read("helper", ".rack/ran/out/table.rt")), (Some("made\n".into()), Some("made\n".into())));
    // Each lies as a package of one program does, with nothing of the other's.
    assert!(read("helper", "src/main.rt").is_some() && read("helper", "specs/Lib.antt").is_some() && read("helper", "src/ffi.rt").is_none() && read("app", "src/bin/helper/main.rt").is_none());
    assert!(read("helper", "BUILD.bazel").unwrap().contains("name = \"helper\"") && !read("helper", "BUILD.bazel").unwrap().contains("cc_deps"), "{:?}", read("helper", "BUILD.bazel"));

    // Nothing changed: nothing is built. A change of one is a build of that one.
    let again = |file: &str, text: &str| {
        s.write(file, text);
        s.lock();
        let (r, _) = s.on(|e, dir| build(e, dir, &Pick::Here, false));
        r.unwrap().built.into_iter().filter(|b| b.unchanged_since.is_none()).map(|b| b.name).collect::<Vec<_>>()
    };
    s.script("echo cargo::rustc-link-lib=z; echo cargo::rerun-if-changed=data.txt");
    s.on(|e, dir| build(e, dir, &Pick::Here, false)).0.unwrap();
    assert_eq!(again("src/bin/helper/main.rt", "fn main() {}\n#[test] fn t() {}\n"), Vec::<String>::new());
    assert_eq!(again("src/bin/helper/main.rt", "fn main() { }\n#[test] fn t() {}\n"), ["helper"]);
    assert_eq!(again("src/ffi.rt", "unsafe extern \"C\" { fn f(); fn g(); }\n"), ["app"]);

    // One alone, from nothing: the package's script is compiled for it all the same.
    rack_project::remove_tree(&s.kept()).unwrap();
    let (r, runs) = s.on(|e, dir| build(e, dir, &Pick::Bin(Box::new(Pick::Here), "helper".into()), false));
    assert_eq!((r.unwrap().built.len(), runs), (1, 1));

    // By name, or by a refusal that names them.
    let one = |name: &str| s.on(|e, dir| build(e, dir, &Pick::Bin(Box::new(Pick::Here), name.into()), false)).0;
    assert_eq!(one("helper").unwrap().built.len(), 1);
    want_code("no such program", one("ffi"), Code::InvalidArgument, "app has no program ffi: there are app, helper");
    let run = |pick: &Pick| s.on(|e, dir| run(e, dir, pick, false, &[], Arc::new(Mutex::new(std::io::sink())), Arc::new(Mutex::new(std::io::sink())))).0;
    want_code("which to run is not said", run(&Pick::Here), Code::InvalidArgument, "app has several programs, app, helper: name the one to run with --bin NAME");
    run(&Pick::Bin(Box::new(Pick::Here), "helper".into())).unwrap();
    assert_eq!(*s.m.started.lock().unwrap(), ["helper"]);
    let (r, _) = s.on(|e, dir| {
        fs::write(dir.join("build.rt"), "#!/bin/sh\necho cargo::rustc-link-arg-bin=other=-s\n").unwrap();
        build(e, dir, &Pick::Here, false)
    });
    want_code("an option for none of them", r, Code::BuildFailed, "gives an option to the program `other`");
}

// Every way by which something is checked for the registry: build and test, which prove is made of, and prepare. A script that ran with the user's
// rights would be in none of these lists.
#[test]
fn what_is_checked_for_the_registry_has_every_script_run_confined() {
    let s = over_a_can(COMPILES);
    s.on(|e, dir| lock(e, dir, &LockOptions::default())).0.unwrap();
    s.registry(&["tool", "crc"], |e, inst, req| registry_prove(e, inst, None, None, req)).unwrap();
    assert_eq!((ran_in_order(&s), s.confined()), ("tool crc".into(), "tool crc".into()));
    s.registry(&["tool", "crc"], |e, inst, req| registry_test(e, inst, None, None, req)).unwrap();
    assert_eq!((ran_in_order(&s), s.confined()), ("tool crc".into(), "tool crc".into()));
    // Whoever builds a project of theirs has them run as Cargo does.
    s.build();
    assert_eq!((ran_in_order(&s), s.confined()), ("tool crc".into(), "".into()));
}

#[test]
fn a_confined_script_is_given_its_cans_files_and_what_was_downloaded_and_nothing_of_the_users() {
    let s = Scripted::new("env | sort > \"$OUT_DIR/env\"; pwd; ls \"$FETCH_DIR\" > \"$OUT_DIR/downloads\"; ls -A > \"$OUT_DIR/files\"; echo font > \"$RACK_INSTALL_DIR/a.font\"");
    s.write(".hidden", "mine");
    s.write("inner/rack.toml", "another crate's");
    let downloads = s.f.temp("downloads");
    fs::create_dir_all(downloads.join("0a1b")).unwrap();
    s.registry(&[], |e, inst, req| registry_prove(&Env { downloads: Some(&downloads), progress: e.progress.clone(), ..*e }, inst, None, None, req)).unwrap();
    let env = s.read(".rack/ran/out/env").unwrap();
    let names: Vec<&str> = env.lines().map(|line| line.split('=').next().unwrap()).filter(|name| !name.starts_with("CARGO_") && !["PWD", "SHLVL", "_", "OLDPWD"].contains(name)).collect();
    assert_eq!(names, ["DEBUG", "FETCH_DIR", "FETCH_OFFLINE", "HOST", "NUM_JOBS", "OPT_LEVEL", "OUT_DIR", "PATH", "PROFILE", "RACK_INSTALL_DIR", "TARGET"]);
    assert_eq!((s.read(".rack/ran/said").as_deref(), s.read(".rack/ran/out/downloads").as_deref()), (Some("/scratch/workspace\n"), Some("0a1b\n")));
    let files = s.read(".rack/ran/out/files").unwrap();
    assert!(files.contains("data.txt\n") && !files.contains(".hidden") && !files.contains("inner"), "{files}");
    let spec = s.m.confined.lock().unwrap().pop().unwrap();
    assert_eq!(spec.given.keys().collect::<Vec<_>>(), ["downloads", "empty", "program"]);
    assert!(spec.toolchain.is_none() && spec.cas.is_none() && spec.export_bytes.is_some(), "{:?}", spec.given);
}

// A path that one script tells another is one of its own sandbox, which is gone: it has to lead to the same files in the other's.
#[test]
fn a_confined_script_finds_what_those_below_it_tell_of() {
    let s = over_a_library("echo head > \"$OUT_DIR/crc.h\"; echo cargo::metadata=include=$OUT_DIR; echo cargo::metadata=source=$CARGO_MANIFEST_DIR/src", ["crc", "tool"]);
    s.script("cat \"$DEP_CRC_INCLUDE/crc.h\" \"$DEP_CRC_SOURCE/ffi.rt\" > \"$OUT_DIR/seen\"; echo cargo::rustc-env=AT=$DEP_CRC_INCLUDE");
    s.on(|e, dir| lock(e, dir, &LockOptions::default())).0.unwrap();
    s.registry(&["tool", "crc"], |e, inst, req| registry_prove(e, inst, None, None, req)).unwrap();
    assert_eq!(s.confined(), "tool crc app");
    assert_eq!(s.read(".rack/ran/out/seen").unwrap(), "head\nunsafe extern \"C\" { fn crc32(); }\n");
    assert_eq!(s.read(".rack/ran/said").unwrap(), "cargo::rustc-env=AT=/given/left-crc\n");
}

// rack copies a library with the user's rights, so a script that names a folder could have it read what the script itself cannot.
#[test]
fn a_confined_script_has_rack_copy_nothing_that_it_could_not_read() {
    let s = over_c("true");
    let secret = s.f.temp("secret");
    fs::create_dir_all(&secret).unwrap();
    fs::write(secret.join("login"), "a secret").unwrap();
    let up = format!("/scratch/workspace/../../../..{}", secret.display());
    for folder in [secret.to_str().unwrap(), "/usr/../root", "../..", "/scratch/tmp", &up] {
        s.script(&format!("echo cargo::rustc-link-search={folder}; echo cargo::rustc-link-lib=login"));
        let e = s.registry(&[], |e, inst, req| registry_prove(e, inst, None, None, req)).unwrap_err();
        assert!(e.code == Code::BuildFailed && e.to_string().contains(&format!("has libraries looked for in {folder}, which is no folder of its crate")), "{folder}: {e}");
    }
    // Those of its own and of the system are found.
    s.write("lib/libsum.a", "sum");
    s.script("echo cargo::rustc-link-search=native=lib; echo cargo::rustc-link-search=/usr/lib; echo cargo::rustc-link-lib=static=sum");
    s.registry(&[], |e, inst, req| registry_prove(e, inst, None, None, req)).unwrap();
    assert_eq!(s.read(".rack/ran/out/.rack-libraries/0/libsum.a").as_deref(), Some("sum"));
    assert!(s.read(".rack/ran/said").unwrap().contains("cargo::rustc-link-search=/usr/lib\n"));
}

#[test]
fn a_confined_script_that_fails_says_where_it_ran() {
    let s = Scripted::new("echo cargo::error=https://a.test/z.tar.gz is not kept here; exit 1");
    let e = s.registry(&[], |e, inst, req| registry_prove(e, inst, None, None, req)).unwrap_err();
    assert_eq!((e.code, e.message.as_str()), (Code::BuildFailed, "the build script of app failed, with status 1: https://a.test/z.tar.gz is not kept here. It ran in rack's sandbox, without a network and without your files, as it does at the registry"));
    // Whose own words are a sentence.
    s.script("echo cargo::error=Install zlib.");
    let e = s.registry(&[], |e, inst, req| registry_prove(e, inst, None, None, req)).unwrap_err();
    assert_eq!(e.message, "the build script of app says that it cannot go on: Install zlib. It ran in rack's sandbox, without a network and without your files, as it does at the registry");
}

// The sandbox ends with 125 too, where it cannot take what a script left that itself ended well.
#[test]
fn what_the_sandbox_refuses_of_a_script_is_told_apart_from_a_failure_of_its_own() {
    for (script, says) in [
        ("ln -s /etc/passwd \"$OUT_DIR/x\"", "left files that rack does not take: trees/script-out/x resolves to /etc/passwd, outside /scratch. It ran in"),
        ("echo 'rack sandbox: cannot export: x' >&2; exit 125", "failed, with status 125. It ran in"),
    ] {
        let e = Scripted::new(script).registry(&[], |e, inst, req| registry_prove(e, inst, None, None, req)).unwrap_err();
        assert!(e.code == Code::BuildFailed && e.message.starts_with(&format!("the build script of app {says}")), "{e}");
    }
}

// Outside the sandbox the script may do something else, such as find a library that it did not see there.
#[test]
fn what_a_confined_script_left_is_taken_by_no_build_of_the_users() {
    let s = Scripted::new("echo cargo::rerun-if-changed=build.rt");
    let script = crate::script::of(&s.f.at(&s.dir, ""), "app");
    assert_eq!((s.build(), s.build()), (1, 0));
    let record = script_record(&s.f.manager.dirs.homes().of(&s.dir).unwrap(), "app");
    let said = fs::read_to_string(&record).unwrap();
    fs::write(&record, said.replace("\"confined\":false", "\"confined\":true")).unwrap();
    assert!(script.has_run());
    assert_eq!(s.build(), 1);
}
