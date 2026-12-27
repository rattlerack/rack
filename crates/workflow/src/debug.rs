//! rack debug: a program under the user's own gdb or lldb, stepped through by the lines of its sources.
//!
//! What it runs is a build of its own: without the optimizer, whose code no longer follows the lines, and with no proof checked. The
//! toolchain's rattle-debug makes it from the sources that a build reads, with tables beside it that tell a debugger its lines and
//! calls. The finished program, and the record by which rack run starts it, are neither read nor changed.
//!
//! The debugger runs in the sandbox with the program, on a terminal made there. A project may be a stranger's, so nothing that it holds
//! is run for being debugged: no start-up file of a debugger is read, neither the project's nor the user's.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use rack_bazel::{Confine, GIVEN_PATH, Keyboard, Limits, PROGRAMS_PATH, RunResult, SCRATCH_PATH, Sink, Size, Spec, TOOLCHAIN_PATH, on_terminal};
use rack_failure::{Code, Error, Result};
use rack_project::{Member, member_path};

use crate::archive::temp_dir;
use crate::consumer::{Env, record_of};
use crate::frozen::{Prepared, frozen_staged, prepare_program, run_staged};
use crate::pick::Pick;
use crate::staged::copy_regular;

/// What compiles a program for a debugger, in a toolchain that has it.
pub const COMPILER: &str = "bin/rattle-debug";

/// The toolchain's folder of what each debugger reads to show the library's types. A toolchain that has it writes tables of variables too.
const SHOWS: &str = "debugger";

/// The crates of the toolchain's standard library, as the compiler is told of them, and the one that every crate uses.
const LIBRARY: [&str; 7] = ["core", "os", "access", "heap", "global", "alloc", "std"];

/// The folders that the sources are staged in: the project's or workspace's, by its members' own folders; the cans'; and the library's.
pub(crate) const PROJECT: &str = "project";
pub(crate) const CANS: &str = "cans";
pub(crate) const STD: &str = "library";

/// Where the staged folder has the sources, and what the debugger is given; and where the debugger finds both, under /scratch.
pub(crate) const SOURCES: &str = "sources";
const PROGRAM: &str = "program";
const DEBUG: &str = "debug";

/// The newest version of LLVM whose lldb is looked for by a name with its version.
pub(crate) const NEWEST: u32 = 30;

/// A debugger that rack starts.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Debugger {
    Gdb,
    Lldb,
}

impl Debugger {
    pub const ALL: [Debugger; 2] = [Debugger::Gdb, Debugger::Lldb];

    pub fn name(self) -> &'static str {
        match self {
            Debugger::Gdb => "gdb",
            Debugger::Lldb => "lldb",
        }
    }

    /// The file that it reads to show the library's types, in a toolchain that has one.
    pub fn script(self) -> String {
        format!("{SHOWS}/rattle_{}.py", self.name())
    }
}

/// The user's terminal, for as long as a debugger has it.
pub trait Screen: Send + Sync {
    /// Has each key come as it is typed, Ctrl-C among them, until [`Screen::close`].
    fn open(&self) -> io::Result<()>;
    fn close(&self);
    fn size(&self) -> Size;
    /// What is typed within `wait`. An error means that the terminal is gone.
    fn read(&self, wait: Duration) -> io::Result<Vec<u8>>;
}

/// What a debugging session is asked for.
pub struct Asked<'a> {
    /// The program's arguments.
    pub args: &'a [String],
    /// The debugger to use; by default gdb, or else lldb.
    pub debugger: Option<Debugger>,
    /// Finds a program of the system's by its name: [`of_the_system`] but in a test.
    pub look: &'a dyn Fn(&str) -> Option<PathBuf>,
    /// The kind of the user's terminal, its TERM.
    pub terminal: &'a str,
    pub screen: Arc<dyn Screen>,
    pub limits: Limits,
}

/// Finds a program where the sandbox does, which has the system's own alone.
pub fn of_the_system(name: &str) -> Option<PathBuf> {
    rack_bazel::look_path(name, PROGRAMS_PATH.as_ref())
}

fn io_err(what: impl Into<String>) -> impl FnOnce(io::Error) -> Error {
    let what = what.into();
    move |e| Error::wrap(Code::Io, e, what)
}

/// Compiles the program frozen from its lock for a debugger, and runs that on the user's terminal, confined (rack debug). It returns the
/// debugger's status. Once the debugger has started, the project is free for other commands.
pub fn debug(e: &Env, dir: &Path, pick: &Pick, offline: bool, asked: &Asked, stdout: Sink) -> Result<i32> {
    let (debugger, program) = find(asked.debugger, asked.look)?;
    let made = make(e, dir, pick, offline, debugger)?;
    start(e, made, debugger, &program, asked, stdout)
}

/// A program that was built for a debugger, before that starts.
pub(crate) struct Made {
    pub pr: Prepared,
    pub sandbox: Box<dyn Confine>,
    /// Where SOURCES and PROGRAM are staged.
    pub folder: PathBuf,
    /// Whether the debugger has a script that shows the library's types.
    pub shows: bool,
    pub name: String,
}

/// Compiles the program frozen from its lock for `debugger`.
pub(crate) fn make(e: &Env, dir: &Path, pick: &Pick, offline: bool, debugger: Debugger) -> Result<Made> {
    let pr = prepare_program(e, dir, pick, offline, "a debugger")?;
    let name = pr.picked[0].clone();
    let ready = (|| {
        let id = &pr.inst().manifest.id;
        if !pr.inst().inventory()?.contains_key(COMPILER) {
            return Err(Error::new(Code::ToolchainMissing, format!("toolchain {id} has no {COMPILER}, so rack cannot build a program for a debugger with it")).with("toolchain", id.clone()).hint("a later toolchain for Linux has one: `rack toolchain list` shows them, and `rack toolchain use` selects one"));
        }
        let shows = pr.inst().inventory()?.contains_key(&debugger.script());
        let s = (e.sandbox)()?;
        let folder = temp_dir(&pr.p.state(""), "debug-")?;
        let made = compile(e, &pr, &*s, &folder).and_then(|()| match shows {
            true => copy_regular(&pr.inst().dir.join(debugger.script()), &folder.join(SOURCES).join(debugger.script()), true),
            false => Ok(()),
        });
        match made {
            Ok(()) => Ok((s, folder, shows)),
            Err(err) => {
                let _ = rack_project::remove_tree(&folder);
                Err(err)
            }
        }
    })();
    let (sandbox, folder, shows) = match ready {
        Ok(ready) => ready,
        Err(err) => {
            pr.close()?;
            return Err(err);
        }
    };
    if !shows {
        e.progress.note(format!("toolchain {} tells a debugger lines and callers, and no variables: their values are not shown. A later one may have them.", pr.inst().manifest.id));
    }
    e.progress.note(format!("{} runs a second build of {name}, made without the optimizer and with no proof checked. It is not the program that rack run starts.", debugger.name()));
    Ok(Made { pr, sandbox, folder, shows, name })
}

/// What starts `command`, a debugger's, with the program and the sources beside it.
pub(crate) fn beside(folder: &Path, command: Vec<String>, typed: io::PipeReader, limits: Limits) -> Spec {
    Spec {
        given: [SOURCES, PROGRAM].map(|name| (name.to_string(), folder.join(name))).into(),
        // They are copied in the order of their names. A program that is older than its sources would have gdb warn.
        copies: [(DEBUG, SOURCES), (PROGRAM, PROGRAM)].map(|(to, from)| (to.to_string(), format!("{GIVEN_PATH}/{from}"))).into(),
        command,
        stdin: Some(Arc::new(typed.into())),
        limits,
        ..Spec::default()
    }
}

/// The debuggers that this machine may have, by each name to look for. Some systems name lldb by its version alone.
fn programs() -> Vec<(Debugger, String)> {
    let mut all: Vec<(Debugger, String)> = Debugger::ALL.map(|d| (d, d.name().to_string())).into();
    all.extend((14..=NEWEST).rev().map(|version| (Debugger::Lldb, format!("lldb-{version}"))));
    all
}

/// The debugger asked for, or the first that there is, with its path.
fn find(asked: Option<Debugger>, look: &dyn Fn(&str) -> Option<PathBuf>) -> Result<(Debugger, String)> {
    let found = programs().into_iter().filter(|(d, _)| asked.is_none_or(|a| a == *d)).find_map(|(d, name)| Some((d, look(&name)?)));
    found.map(|(d, path)| (d, path.to_string_lossy().into_owned())).ok_or_else(|| {
        let which = asked.map_or("neither gdb nor lldb".to_string(), |a| format!("no {}", a.name()));
        Error::new(Code::UnsupportedHost, format!("this machine has {which} in {PROGRAMS_PATH}, where the sandbox finds its programs")).hint("install one with the system's packages, such as `sudo apt install gdb`")
    })
}

/// A crate, as the compiler is given it.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Crate {
    name: String,
    /// Its folder among the staged sources, and as a debugger names it.
    folder: String,
    shown: String,
    /// Its root's file in src.
    root: String,
    dependencies: Vec<String>,
}

/// Stages the sources and compiles the program: in `folder`, SOURCES has the first and PROGRAM the second, with its tables.
fn compile(e: &Env, pr: &Prepared, s: &dyn Confine, folder: &Path) -> Result<()> {
    let step = e.progress.begin("build");
    let name = &pr.picked[0];
    e.progress.working_on(name.clone());
    let sources = folder.join(SOURCES);
    let crates = stage(e, pr, &sources)?;
    let out = folder.join("out");
    let results = [name.clone(), tables(name)].map(|file| format!("{PROGRAM}/{file}"));
    let work = "work";
    let said = Arc::new(Mutex::new(Vec::<u8>::new()));
    let in_scratch = |path: &str| format!("{}{SCRATCH_PATH}/{path}", s.root());
    let mut command: Vec<String> = [format!("{}{TOOLCHAIN_PATH}/{COMPILER}", s.root()), "--program".into(), name.clone(), "--work".into(), in_scratch(work), "--output".into(), in_scratch(&results[0]), "--tables".into(), in_scratch(&results[1])].into();
    command.extend(["--threads".into(), e.jobs.to_string(), "--library-crates".into(), LIBRARY.join(",")]);
    for c in &crates {
        command.extend(["--shown".into(), format!("{}={}", c.name, c.shown)]);
    }
    command.extend(crates.iter().map(|c| [&[format!("{}={}/src/{}", c.name, c.folder, c.root)], &c.dependencies[..]].concat().join(",")));
    // Folders for the program and for what is compiled of each crate: the compiler makes none.
    let empty = folder.join("empty");
    fs::create_dir(&empty).map_err(io_err("cannot stage the program"))?;
    let spec = Spec {
        toolchain: Some(pr.inst().dir.clone()),
        input: Some(sources),
        given: BTreeMap::from([("empty".to_string(), empty)]),
        copies: [PROGRAM, work].map(|to| (to.to_string(), format!("{GIVEN_PATH}/empty"))).into(),
        command,
        results: results.to_vec(),
        export_dir: Some(out.clone()),
        stdout: Some(said.clone()),
        stderr: Some(said.clone()),
        limits: e.limits,
        ..Spec::default()
    };
    let res = s.run(e.cancel, &spec)?;
    let said = String::from_utf8_lossy(&std::mem::take(&mut *said.lock().expect("nothing panics that holds it"))).into_owned();
    ended(&res, name, &said, &e.limits)?;
    fs::rename(out.join("results").join(PROGRAM), folder.join(PROGRAM)).map_err(io_err("cannot stage the program"))?;
    use std::os::unix::fs::PermissionsExt;
    fs::set_permissions(folder.join(PROGRAM).join(name), fs::Permissions::from_mode(0o755)).map_err(io_err("cannot stage the program"))?;
    step.done("for the debugger alone, with no proof checked");
    Ok(())
}

/// Whether the compiler passed; if not, what it says of the project's files, by their own paths.
fn ended(res: &RunResult, name: &str, said: &str, limits: &Limits) -> Result<()> {
    if res.cancelled {
        return Err(Error::new(Code::Cancelled, "rack was cancelled"));
    }
    if let Some(err) = res.limit_reached(Code::BuildFailed, "the build for the debugger", limits, said) {
        return Err(err);
    }
    if let Some(why) = res.ended() {
        return Err(Error::new(Code::BuildFailed, format!("the build for the debugger was ended: {why}")));
    }
    if res.exit_code == 0 {
        return Ok(());
    }
    Err(rack_bazel::compiler_error(Error::new(Code::BuildFailed, format!("{name} does not compile")), &by_own_paths(said)))
}

/// A report of the compiler's with the project's files as the project has them. It names a file after an arrow, or at the end of a note.
fn by_own_paths(said: &str) -> String {
    let staged = format!("{PROJECT}/");
    let own = |line: &str| match line.trim_start() {
        l if l.starts_with("-->") => line.replacen(&format!("--> {staged}"), "--> ", 1),
        l if l.starts_with("note:") => line.replacen(&format!(" at {staged}"), " at ", 1),
        _ => line.to_string(),
    };
    said.split('\n').map(own).collect::<Vec<_>>().join("\n")
}

fn tables(name: &str) -> String {
    format!("{name}.debug")
}

/// Copies the sources of all that the program is made of to `to`, and gives its crates, each after its dependencies.
fn stage(e: &Env, pr: &Prepared, to: &Path) -> Result<Vec<Crate>> {
    let mut crates = library(&pr.inst().dir.join("rattle/library"), &to.join(STD))?;
    let (st, held) = (frozen_staged(e, pr), pr.held.as_ref().expect("prepared inputs hold their cans"));
    let (snapshot, top) = (pr.snapshot.as_ref().expect("prepared inputs have their catalog"), fs::canonicalize(&pr.p.dir).map_err(io_err("cannot find the project"))?);
    let locked: BTreeMap<&str, &rack_schema::LockedCan> = pr.l.cans.iter().map(|c| (c.name.as_str(), c)).collect();
    let mut seen = BTreeSet::new();
    // Each is looked at twice: before its dependencies, and once they are all there.
    let mut open = vec![(pr.picked[0].clone(), false)];
    while let Some((name, is_ready)) = open.pop() {
        let member: Option<&Member> = pr.w.by_name(&name);
        let dependencies: Vec<String> = match (member, locked.get(name.as_str())) {
            (Some(m), _) => m.manifest.dependencies.keys().cloned().collect(),
            (None, Some(can)) => can.dependencies.keys().cloned().collect(),
            (None, None) => return Err(Error::new(Code::Internal, format!("rack.lock has no can {name}, which the program uses"))),
        };
        if !is_ready {
            if seen.insert(name.clone()) {
                open.push((name, true));
                open.extend(dependencies.into_iter().map(|d| (d, false)));
            }
            continue;
        }
        let (folder, shown) = match member {
            Some(m) => {
                let own = member_path(PROJECT, &m.folder);
                let own = own.trim_end_matches("/.").to_string();
                fs::create_dir_all(to.join(&own)).map_err(io_err("cannot stage the sources"))?;
                st.copy_sources(m, &to.join(&own))?;
                let shown = if m.folder == "." { top.clone() } else { top.join(&m.folder) };
                (own, shown.to_string_lossy().into_owned())
            }
            None => {
                let can = locked[name.as_str()];
                let r = record_of(snapshot, &can.name, &can.version).ok_or_else(|| Error::new(Code::Internal, format!("the catalog has no can {name}, which the program uses")))?;
                let own = format!("{CANS}/{}-{}", can.name, can.version);
                fs::create_dir_all(to.join(CANS)).map_err(io_err("cannot stage the sources"))?;
                let archive = fs::File::open(held.dir.join("sha256").join(&r.archive.sha256)).map_err(io_err(format!("cannot open the archive of {name}")))?;
                rack_transport::extract_unsynced(archive, &to.join(&own), rack_transport::CAN_LIMITS, &format!("{}-{}", can.name, can.version))?;
                let shown = inside(&own);
                (own, shown)
            }
        };
        let kind = if member.is_some_and(|m| m.manifest.kind == "bin") { "main" } else { "lib" };
        let root = root_of(&to.join(&folder), kind);
        let used = ["std", "core"].map(String::from).into_iter().chain(dependencies).collect();
        crates.push(Crate { name, folder, shown, root, dependencies: used });
    }
    Ok(crates)
}

/// Where the debugger has the program and its tables.
pub(crate) fn placed(name: &str) -> (String, String) {
    (format!("{SCRATCH_PATH}/{PROGRAM}/{name}"), format!("{SCRATCH_PATH}/{PROGRAM}/{}", tables(name)))
}

/// Where the debugger has a folder of the staged sources.
pub(crate) fn inside(folder: &str) -> String {
    format!("{SCRATCH_PATH}/{DEBUG}/{folder}")
}

/// The file in a crate's src that is its root, as Rattle's rules choose it.
fn root_of(folder: &Path, base: &str) -> String {
    let is = |ending: &str| folder.join("src").join(format!("{base}.{ending}")).exists();
    format!("{base}.{}", if !is("rt") && is("rs") { "rs" } else { "rt" })
}

/// Copies the sources of the standard library's crates, and gives them, each after its dependencies, as the build file of each says.
fn library(from: &Path, to: &Path) -> Result<Vec<Crate>> {
    let mut left: Vec<Crate> = Vec::new();
    for name in LIBRARY {
        let file = from.join(name).join("BUILD.bazel");
        let text = fs::read_to_string(&file).map_err(io_err(format!("cannot read {}", file.display())))?;
        copy_folder(&from.join(name).join("src"), &to.join(name).join("src"))?;
        let folder = format!("{STD}/{name}");
        left.push(Crate { name: name.into(), shown: inside(&folder), folder, root: "lib.rt".into(), dependencies: uses(name, &text) });
    }
    let mut crates: Vec<Crate> = Vec::new();
    while !left.is_empty() {
        let is_ready = |c: &Crate| c.dependencies.iter().all(|d| crates.iter().any(|c| c.name == *d));
        let Some(next) = left.iter().position(is_ready) else {
            return Err(Error::new(Code::Internal, format!("the toolchain's library has no order to compile {} in", left.iter().map(|c| c.name.as_str()).collect::<Vec<_>>().join(", "))));
        };
        let next = left.remove(next);
        crates.push(next);
    }
    Ok(crates)
}

/// The crates of the library that one of them names in its build file, and `core`, which every crate uses.
fn uses(name: &str, text: &str) -> Vec<String> {
    let mut all: Vec<String> = if name == "core" { vec![] } else { vec!["core".into()] };
    for line in text.lines() {
        let line = line.trim_start();
        let named = line.strip_prefix("deps = [").unwrap_or(line).strip_prefix("\"//library/").and_then(|rest| rest.split_once('"')).map(|(name, _)| name.to_string());
        all.extend(named.filter(|n| LIBRARY.contains(&n.as_str()) && n != name && n != "core"));
    }
    all
}

fn copy_folder(from: &Path, to: &Path) -> Result<()> {
    let shown = from.display().to_string();
    for entry in fs::read_dir(from).map_err(io_err(format!("cannot read {shown}")))? {
        let entry = entry.map_err(io_err(format!("cannot read {shown}")))?;
        let to = to.join(entry.file_name());
        if entry.file_type().map_err(io_err(format!("cannot read {shown}")))?.is_dir() {
            copy_folder(&entry.path(), &to)?;
        } else {
            copy_regular(&entry.path(), &to, true)?;
        }
    }
    Ok(())
}

/// What a terminal shows, each part passed on at once: a prompt ends no line.
struct AtOnce(Sink);

impl io::Write for AtOnce {
    fn write(&mut self, data: &[u8]) -> io::Result<usize> {
        let mut to = self.0.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        to.write_all(data)?;
        to.flush()?;
        Ok(data.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

/// Starts the debugger on a terminal inside, with the user's own passed on to it, and returns its status.
fn start(e: &Env, made: Made, debugger: Debugger, program: &str, asked: &Asked, stdout: Sink) -> Result<i32> {
    let Made { pr, sandbox, folder, shows, name } = made;
    let top = fs::canonicalize(&pr.p.dir).map_err(io_err("cannot find the project")).map(|top| top.to_string_lossy().into_owned());
    let ready = top.and_then(|top| {
        let command = command_of(debugger, program, &name, &top, shows, asked.args);
        let command = on_terminal(kind_of(asked.terminal), asked.screen.size(), command)?;
        let (typed, keyboard) = io::pipe().map_err(io_err("cannot make a pipe"))?;
        asked.screen.open().map_err(io_err("cannot use the terminal"))?;
        Ok((command, typed, keyboard))
    });
    let (command, typed, keyboard) = match ready {
        Ok(ready) => ready,
        Err(err) => {
            let _ = rack_project::remove_tree(&folder);
            pr.close()?;
            return Err(err);
        }
    };
    let stdout: Sink = Arc::new(Mutex::new(AtOnce(stdout)));
    let spec = Spec { stdout: Some(stdout.clone()), stderr: Some(stdout), ..beside(&folder, command, typed, asked.limits) };
    let is_over = Arc::new(AtomicBool::new(false));
    let (screen, over, cancel) = (asked.screen.clone(), is_over.clone(), e.cancel.clone());
    let typing = std::thread::spawn(move || {
        if pass_on(&*screen, Keyboard::new(keyboard), &over).is_err() && !over.load(Ordering::SeqCst) {
            // The terminal is gone, and nobody can end the debugger any more.
            cancel.cancel();
        }
    });
    let ran = run_staged(e, pr, folder, &*sandbox, spec, &name);
    is_over.store(true, Ordering::SeqCst);
    let _ = typing.join();
    asked.screen.close();
    ran
}

/// Passes on what is typed, and the terminal's size when it changes, until the session is over.
fn pass_on(screen: &dyn Screen, mut to: Keyboard, over: &AtomicBool) -> io::Result<()> {
    let mut size = screen.size();
    while !over.load(Ordering::SeqCst) {
        let typed = screen.read(Duration::from_millis(100))?;
        let now = screen.size();
        // What was typed before the sandbox takes keys waits in the pipe.
        let sent = (if now == size { Ok(()) } else { to.size(now) }).and_then(|()| to.keys(&typed));
        if sent.is_err() {
            // The debugger has ended, and its end is on the way.
            return Ok(());
        }
        size = now;
    }
    Ok(())
}

/// The terminal's kind if a debugger inside can be told of it, and else one that has nothing but lines.
fn kind_of(terminal: &str) -> &str {
    let is_plain = !terminal.is_empty() && terminal.len() <= 64 && terminal.bytes().all(|b| b.is_ascii_alphanumeric() || b"+-._".contains(&b)) && !terminal.starts_with(['-', '.']);
    if is_plain { terminal } else { "dumb" }
}

/// The debugger's own words: to read no start-up file and no script that a file brings, to ask no server for anything, and where the
/// program, its tables and its sources are. The tables name the project's files as the user has them, in `top`. If it `shows` the library's
/// types, it reads the toolchain's own script for that.
fn command_of(debugger: Debugger, path: &str, name: &str, top: &str, shows: bool, args: &[String]) -> Vec<String> {
    let (program, tables) = placed(name);
    let (sources, script) = (inside(PROJECT), inside(&debugger.script()));
    let words = |all: &[&str]| all.iter().map(|w| w.to_string()).collect::<Vec<_>>();
    match debugger {
        Debugger::Gdb => {
            let mut all = words(&[path, "-q", "-nx", "-iex", "set auto-load off", "-iex", "set debuginfod enabled off", "-iex"]);
            all.push(format!("set substitute-path {} {}", in_quotes(top), in_quotes(&sources)));
            // With --args, gdb would take the program's own symbols in place of the tables.
            all.extend(words(&["-s", &tables, "-e", &program]));
            if shows {
                all.extend(["-ex".into(), format!("source {script}")]);
            }
            if !args.is_empty() {
                let args: Vec<String> = args.iter().map(|a| for_a_shell(a)).collect();
                all.extend(["-ex".into(), format!("set args {}", args.join(" "))]);
            }
            all
        }
        Debugger::Lldb => {
            let mut all = words(&[path, "--no-lldbinit", "-O", "settings set target.load-script-from-symbol-file false", "-O"]);
            all.push(format!("settings set target.source-map {} {}", in_quotes(top), in_quotes(&sources)));
            if shows {
                all.extend(["-O".into(), format!("command script import {script}")]);
            }
            all.extend(["-o".into(), format!("target create --symfile {tables} {program}")]);
            if !args.is_empty() {
                let args: Vec<String> = args.iter().map(|a| in_quotes(a)).collect();
                all.extend(["-o".into(), format!("settings set -- target.run-args {}", args.join(" "))]);
            }
            all
        }
    }
}

/// A word as a shell reads it whole: gdb has one start the program.
fn for_a_shell(word: &str) -> String {
    format!("'{}'", word.replace('\'', "'\\''"))
}

/// A word as both debuggers read it whole.
fn in_quotes(word: &str) -> String {
    format!("\"{}\"", word.replace('\\', "\\\\").replace('"', "\\\""))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_debugger_is_the_one_asked_for_or_the_first_there_is() {
        let has = |all: &'static [&'static str]| move |name: &str| all.contains(&name).then(|| PathBuf::from("/usr/bin").join(name));
        let found = |asked, all| find(asked, &has(all)).map_err(|e| (e.code, e.to_string()));
        assert_eq!(found(None, &["gdb", "lldb"]), Ok((Debugger::Gdb, "/usr/bin/gdb".into())));
        assert_eq!(found(Some(Debugger::Lldb), &["gdb", "lldb"]), Ok((Debugger::Lldb, "/usr/bin/lldb".into())));
        assert_eq!(found(None, &["lldb-18", "lldb-19"]), Ok((Debugger::Lldb, "/usr/bin/lldb-19".into())), "the newest that is there");
        let none = |asked, all, what: &str| {
            let (code, said) = found(asked, all).unwrap_err();
            assert!(code == Code::UnsupportedHost && said.contains(what), "{said}");
        };
        none(None, &[], "neither gdb nor lldb");
        none(Some(Debugger::Gdb), &["lldb"], "no gdb");
    }

    #[test]
    fn a_debugger_reads_no_start_up_file_and_gets_the_arguments_whole() {
        let args = ["a b".to_string(), "it's \"so\"".into(), "$HOME".into()];
        let gdb = command_of(Debugger::Gdb, "/usr/bin/gdb", "app", "/home/you/my \"app\"", true, &args);
        assert_eq!(&gdb[..3], ["/usr/bin/gdb", "-q", "-nx"]);
        assert!(gdb.contains(&"set auto-load off".to_string()) && gdb.contains(&"set debuginfod enabled off".to_string()), "{gdb:?}");
        assert!(gdb.contains(&"source /scratch/debug/debugger/rattle_gdb.py".to_string()), "{gdb:?}");
        assert_eq!(gdb.last().unwrap(), r#"set args 'a b' 'it'\''s "so"' '$HOME'"#);
        assert!(gdb.contains(&r#"set substitute-path "/home/you/my \"app\"" "/scratch/debug/project""#.to_string()), "{gdb:?}");
        let lldb = command_of(Debugger::Lldb, "/usr/bin/lldb-19", "app", "/home/you/app", true, &args);
        assert_eq!(&lldb[..2], ["/usr/bin/lldb-19", "--no-lldbinit"]);
        assert!(lldb.contains(&"settings set target.load-script-from-symbol-file false".to_string()), "{lldb:?}");
        assert!(lldb.contains(&"command script import /scratch/debug/debugger/rattle_lldb.py".to_string()), "{lldb:?}");
        assert_eq!(lldb.last().unwrap(), r#"settings set -- target.run-args "a b" "it's \"so\"" "$HOME""#);
        for (debugger, word) in [(Debugger::Gdb, "set args"), (Debugger::Lldb, "run-args")] {
            assert!(!command_of(debugger, "x", "app", "/a", false, &[]).iter().any(|w| w.contains(word) || w.contains(".py")), "a program with no arguments is given none, and a toolchain without a script none");
        }
    }

    #[test]
    fn the_compilers_report_names_the_projects_own_files() {
        let said = "error: expected `u64`, found `&str`\n   --> project/src/main.rt:2:9\n    |\n  2 | use project/src at project/x;\nnote: the value is at project/libs/wire/src/lib.rt:7:1\n";
        assert_eq!(by_own_paths(said), "error: expected `u64`, found `&str`\n   --> src/main.rt:2:9\n    |\n  2 | use project/src at project/x;\nnote: the value is at libs/wire/src/lib.rt:7:1\n");
    }

    #[test]
    fn a_library_crate_uses_what_its_build_file_names() {
        let text = "load(\"//bazel:rules.bzl\", \"rattle_library\")\n\nrattle_library(\n    name = \"heap\",\n    logic = \"//library/x\",\n    deps = [\n        \"//library/access\",\n        \"//library/core\",\n        \"//library/os\",\n    ],\n)\n";
        assert_eq!(uses("heap", text), ["core", "access", "os"]);
        assert_eq!(uses("os", "    deps = [\"//library/core\"],\n"), ["core"]);
        assert_eq!(uses("core", ""), Vec::<String>::new());
    }

    #[test]
    fn only_a_plain_kind_of_terminal_goes_inside() {
        assert_eq!(kind_of("xterm-256color"), "xterm-256color");
        for odd in ["", "../x", "-x", "a b", "a\nb"] {
            assert_eq!(kind_of(odd), "dumb", "{odd:?}");
        }
    }
}
