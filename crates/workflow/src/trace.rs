//! rack trace: where a program spends its time, and what its threads wait for. The toolchain's own tracer adds probes to a
//! copy of an executable, which then runs as rack run runs a program, and reads what the copy wrote.
//!
//! What it traces is a build of its own, unless the finished program is asked for: every pass inlines most of a small
//! program's functions, and what was inlined has no probe. No proof covers either.

use std::collections::BTreeMap;
use std::fs;
use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use rack_bazel::{Confine, GIVEN_PATH, KEPT_PATH, Limits, RunResult, Sink, Spec, WORKSPACE_PATH};
use rack_failure::{Code, Error, Result};
use rack_project::Member;
use rack_source::{Source, keep_apart};

use crate::archive::temp_dir;
use crate::consumer::{Env, count_of};
use crate::frozen::{Prepared, TRACE_REPORTS, export_dir, frozen_staged, prepare_program, program_to_run, run_scripts};
use crate::pick::Pick;
use crate::staged::Staged;

/// The tracer, in a toolchain that has one.
pub const TRACER: &str = "bin/rattle-trace";

/// The largest trace, some 67 million timed calls: its report takes about as much memory, and ten seconds.
const TRACE_BYTES: i64 = 1 << 30;
/// How long a program runs with probes: a trace grows with each call, and a minute of a busy program fills one.
const LONGEST: Duration = Duration::from_secs(60);
/// The largest file for a viewer.
const VIEWER_BYTES: i64 = 256 << 20;

/// The folders that the tracer's runs are given: the toolchain's programs, what a copy is made from, and the trace.
const TOOLS: &str = "tools";
const FROM: &str = "from";
const WRITTEN: &str = "written";
/// The names there of the list of probes and of the trace.
const PROBES: &str = "probes.txt";
const TRACE: &str = "trace";

/// How the tracer's own code in a copy starts what it says when it ends the program.
const TRACER_SAYS: &str = "error: the tracer ";

/// What a trace is asked for.
#[derive(Debug, Clone, Default)]
pub struct Asked {
    /// The program's arguments.
    pub args: Vec<String>,
    /// Traces a copy of the finished program, in place of a build for the trace.
    pub as_built: bool,
    /// The file of a list of probes, in place of the program's own functions.
    pub probes: Option<PathBuf>,
    /// The file to write for a viewer of traces.
    pub viewer: Option<PathBuf>,
    /// The most rows of each table.
    pub rows: Option<u64>,
}

/// What a trace gave.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Traced {
    pub program: String,
    /// The program's exit status, or 128 plus the signal that ended it.
    pub status: i32,
    /// Why the program was ended before it ended itself: the report covers what ran until then.
    pub stopped: Option<String>,
    pub as_built: bool,
    /// What the trace leaves out.
    pub notes: Vec<String>,
    /// The tracer's report.
    pub report: String,
    pub viewer: Option<PathBuf>,
}

fn io_err(what: impl Into<String>) -> impl FnOnce(std::io::Error) -> Error {
    let what = what.into();
    move |e| Error::wrap(Code::Io, e, what)
}

/// Builds the program frozen from its lock, runs a copy with probes in the sandbox, its output on `stdout` and
/// `stderr`, and reports what it did (rack trace). The program of the last build is not changed.
pub fn trace(e: &Env, dir: &Path, pick: &Pick, offline: bool, asked: &Asked, stdout: Sink, stderr: Sink) -> Result<Traced> {
    // What the user named is looked at before anything is built.
    let list = asked.probes.as_deref().map(|p| fs::read_to_string(p).map_err(|err| Error::wrap(Code::InvalidArgument, err, format!("the list of probes {} cannot be read", p.display())))).transpose()?;
    if let Some(viewer) = &asked.viewer
        && (viewer.is_dir() || !viewer.parent().is_some_and(|p| p.as_os_str().is_empty() || p.is_dir()))
    {
        return Err(Error::new(Code::InvalidArgument, format!("{} cannot be written: it is a folder, or its folder is not there", viewer.display())));
    }
    let mut pr = prepare_program(e, dir, pick, offline)?;
    let traced = (|| {
        let inst = pr.inst();
        if !inst.inventory()?.contains_key(TRACER) {
            let (id, platform) = (&inst.manifest.id, e.manager.host.platform());
            return Err(Error::new(Code::ToolchainMissing, format!("toolchain {id} for {platform} has no tracer, {TRACER}, so it cannot trace a program")).with("toolchain", id.clone()).hint("only toolchains for Linux have one: `rack toolchain list` shows them, and `rack toolchain use` selects one"));
        }
        run_scripts(e, &mut pr)?;
        let work = temp_dir(&pr.p.state(""), "trace-")?;
        let traced = trace_in(e, &pr, asked, list, stdout, stderr, &work);
        let removed = rack_project::remove_tree(&work).map_err(io_err(format!("cannot remove {}", work.display())));
        let traced = traced?;
        removed?;
        Ok(traced)
    })();
    pr.close()?;
    traced
}

fn trace_in(e: &Env, pr: &Prepared, asked: &Asked, list: Option<String>, stdout: Sink, stderr: Sink, work: &Path) -> Result<Traced> {
    let picked = &pr.picked[0];
    let name = pr.w.by_name(picked).expect("a picked member").program().to_string();
    let from = work.join(FROM);
    fs::create_dir(&from).map_err(io_err("cannot stage the program"))?;
    let mut notes = Vec::new();
    if asked.as_built {
        // On Linux, where alone there is a tracer, a program is one file.
        let program = program_to_run(e, pr, picked)?;
        fs::write(from.join(&name), &program[&name]).map_err(io_err("cannot stage the program"))?;
    } else {
        notes.extend(build_apart(e, pr, &from.join(&name))?);
    }
    let of_own = list.is_some();
    let list = list.unwrap_or_else(|| pr.w.closure_without_tests(&pr.picked).iter().map(|m| format!("zone {}::*\n", m.manifest.name)).collect());
    fs::write(from.join(PROBES), list).map_err(io_err("cannot stage the list of probes"))?;

    let s = (e.sandbox)()?;
    let tracer = Tracer { e, s: &*s, tools: pr.inst().dir.join("bin") };
    let step = e.progress.begin("copy");
    let (copy, said) = tracer.copy(&name, &from, work, of_own)?;
    notes.extend(said);
    step.done("probes added to a copy of the program");

    let written = work.join(WRITTEN);
    fs::create_dir(&written).map_err(io_err("cannot make the trace"))?;
    let file = written.join(TRACE);
    fs::OpenOptions::new().write(true).create_new(true).mode(0o600).open(&file).map_err(io_err("cannot make the trace"))?;
    let (status, stopped) = run_copy(e, &*s, &name, copy, &file, &asked.args, stdout, stderr)?;

    let step = e.progress.begin("report");
    let rows = asked.rows.map(|n| n.to_string());
    let report = tracer.read("report", rows.as_deref(), &written, e.limits.output_bytes)?;
    let report = String::from_utf8(report).map_err(|err| Error::wrap(Code::Internal, err, "the tracer's report is not text"))?;
    if let Some(viewer) = &asked.viewer {
        rack_project::write_file_atomic(viewer, &tracer.read("json", None, &written, Some(VIEWER_BYTES))?, 0o644)?;
    }
    step.done(count_of(report.lines().count(), "line"));
    Ok(Traced { program: name, status, stopped, as_built: asked.as_built, notes, report, viewer: asked.viewer.clone() })
}

/// The files of a member's crate that change as its functions are marked, by path from the top, and how many calls of macros may write others.
fn marked(pr: &Prepared, m: &Member) -> Result<(BTreeMap<String, Vec<u8>>, usize)> {
    let name = &m.manifest.name;
    let files = crate::doc::member_texts(&pr.p.dir, m)?;
    let apart = keep_apart(Source { name, files: &files, program: m.manifest.kind == "bin", tests: true })
        .map_err(|unread| crate::doc::unread(&rack_doc::Unshown { name: name.clone(), version: m.manifest.version.clone(), unread }, Some(m)))?;
    let changed = apart.files.into_iter().filter(|(path, text)| files[path] != *text);
    Ok((changed.map(|(path, text)| (m.authors_path(&path), text.into_bytes())).collect(), apart.calls))
}

/// Builds the program with the functions of the project's own crates kept apart, to `to`, and gives what that leaves out.
fn build_apart(e: &Env, pr: &Prepared, to: &Path) -> Result<Option<String>> {
    let step = e.progress.begin("build");
    e.progress.working_on(pr.picked[0].clone());
    let (mut files, mut calls) = (BTreeMap::new(), 0);
    let read = pr.w.closure_without_tests(&pr.picked).into_iter().try_for_each(|m| {
        let (more, of_macros) = marked(pr, m)?;
        files.extend(more);
        calls += of_macros;
        Ok::<(), Error>(())
    });
    // What the compiler says of the sources as they are written, where they do not compile.
    let own = |otherwise: Error| build_one(e, pr, BTreeMap::new(), to, false).err().unwrap_or(otherwise);
    read.map_err(&own)?;
    match build_one(e, pr, files, to, true) {
        Err(err) if err.code == Code::BuildFailed => {
            let message = "the program compiles, and not with its functions kept apart for a trace";
            return Err(own(Error::wrap(Code::Internal, err, message).hint("`rack trace --as-built` traces the finished program")));
        }
        built => built?,
    }
    step.done("for the trace alone, with no proof checked");
    Ok((calls > 0).then(|| format!("{} of macros may write functions that are not shown", count_of(calls, "call"))))
}

/// Builds the program from these files in place of the project's. `marked` says whether they are, and then the log is kept in any case; of the
/// sources as they are written, only that of a build that failed is.
fn build_one(e: &Env, pr: &Prepared, files: BTreeMap<String, Vec<u8>>, to: &Path, marked: bool) -> Result<()> {
    let s = (e.sandbox)()?;
    let (out, parent) = export_dir(&pr.p)?;
    let st = Staged { traced: Some(files), ..frozen_staged(e, pr) };
    let (run, built) = st.build_traced(e.cancel, &*s, &pr.picked[0], &out);
    let (program, built) = match built {
        Ok(program) => (Some(program), Ok(())),
        Err(err) => (None, Err(err)),
    };
    let built = if marked || built.is_err() { TRACE_REPORTS.keep(&pr.p, run.as_ref(), built) } else { built };
    let copied = built.and_then(|()| fs::copy(program.expect("a build that passed has its program"), to).map(drop).map_err(io_err("cannot stage the program")));
    let _ = rack_project::remove_tree(&parent);
    copied
}

/// The toolchain's tracer, confined.
struct Tracer<'a> {
    e: &'a Env<'a>,
    s: &'a dyn Confine,
    tools: PathBuf,
}

impl Tracer<'_> {
    fn run(&self, words: &[&str], folder: (&str, &Path), limits: Limits, more: Spec) -> Result<(RunResult, Vec<u8>, String)> {
        let (stdout, stderr) = (Arc::new(Mutex::new(Vec::<u8>::new())), Arc::new(Mutex::new(Vec::<u8>::new())));
        let mut command = vec![format!("{}{GIVEN_PATH}/{TOOLS}/{}", self.s.root(), TRACER.trim_start_matches("bin/"))];
        command.extend(words.iter().map(|w| w.to_string()));
        let given = BTreeMap::from([(TOOLS.to_string(), self.tools.clone()), (folder.0.to_string(), folder.1.to_path_buf())]);
        let spec = Spec { given, command, stdout: Some(stdout.clone()), stderr: Some(stderr.clone()), limits, ..more };
        let res = self.s.run(self.e.cancel, &spec)?;
        if res.cancelled {
            return Err(Error::new(Code::Cancelled, "rack was cancelled"));
        }
        if let Some(why) = res.ended().or((res.oom_kills > 0).then_some("it ran out of memory")) {
            return Err(Error::new(Code::Internal, format!("the tracer was ended: {why}")));
        }
        let taken = |all: &Mutex<Vec<u8>>| std::mem::take(&mut *all.lock().expect("nothing panics that holds it"));
        let said = String::from_utf8_lossy(&taken(&stderr)).into_owned();
        Ok((res, taken(&stdout), said))
    }

    /// Makes the copy with probes, and gives it with what the tracer notes. `of_own` says that the list is the user's.
    fn copy(&self, name: &str, from: &Path, work: &Path, of_own: bool) -> Result<(PathBuf, Vec<String>)> {
        let given = |file: &str| format!("{GIVEN_PATH}/{FROM}/{file}");
        let export = work.join("copied");
        let result = format!("workspace/{name}");
        let more = Spec { results: vec![result.clone()], export_dir: Some(export.clone()), ..Spec::default() };
        let (res, _, said) = self.run(&["instrument", &given(name), name, KEPT_PATH, &given(PROBES)], (FROM, from), self.e.limits, more)?;
        if res.exit_code != 0 {
            let why = said.lines().filter_map(|l| l.strip_prefix("error: ")).collect::<Vec<_>>().join("; ");
            let why = if why.is_empty() { format!("it ended with status {}", res.exit_code) } else { why };
            return Err(match of_own {
                true => Error::new(Code::InvalidArgument, format!("the tracer refused the list of probes: {why}")),
                false => Error::new(Code::Internal, format!("the tracer made no copy of {name}: {why}")),
            });
        }
        let notes = said.lines().filter_map(|l| l.strip_prefix("note: ")).map(str::to_string).collect();
        let copy = export.join("results").join(result);
        fs::set_permissions(&copy, fs::Permissions::from_mode(0o755)).map_err(io_err("cannot stage the copy"))?;
        Ok((copy.parent().expect("a result has a folder").to_path_buf(), notes))
    }

    /// What the tracer says of the trace in a folder.
    fn read(&self, command: &str, number: Option<&str>, written: &Path, output_bytes: Option<i64>) -> Result<Vec<u8>> {
        let trace = format!("{GIVEN_PATH}/{WRITTEN}/{TRACE}");
        let words: Vec<&str> = [command, &trace].into_iter().chain(number).collect();
        let (res, out, said) = self.run(&words, (WRITTEN, written), Limits { output_bytes, ..self.e.limits }, Spec::default())?;
        if res.exit_code != 0 {
            return Err(Error::new(Code::Internal, format!("the tracer cannot read its trace (status {}): {}", res.exit_code, said.trim())));
        }
        Ok(out)
    }
}

/// Passes on what the program writes, and keeps the end of it.
struct Tail {
    to: Sink,
    end: Vec<u8>,
}

/// More than the tracer says at once.
const TAIL: usize = 4096;

impl std::io::Write for Tail {
    fn write(&mut self, data: &[u8]) -> std::io::Result<usize> {
        self.end.extend(data);
        let extra = self.end.len().saturating_sub(TAIL);
        self.end.drain(..extra);
        self.to.lock().unwrap_or_else(std::sync::PoisonError::into_inner).write_all(data)?;
        Ok(data.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        self.to.lock().unwrap_or_else(std::sync::PoisonError::into_inner).flush()
    }
}

/// Runs the copy as rack run runs a program, and gives its status and why it was ended, if it was.
#[allow(clippy::too_many_arguments)]
fn run_copy(e: &Env, s: &dyn Confine, name: &str, input: PathBuf, trace: &Path, args: &[String], stdout: Sink, stderr: Sink) -> Result<(i32, Option<String>)> {
    e.progress.hand_over();
    let mut command = vec![format!("{}{WORKSPACE_PATH}/{name}", s.root())];
    command.extend(args.iter().cloned());
    let tail = Arc::new(Mutex::new(Tail { to: stderr, end: vec![] }));
    let limits = Limits { file_bytes: Some(TRACE_BYTES), timeout: Some(LONGEST), ..e.limits };
    let spec = Spec { input: Some(input), kept: Some(trace.to_path_buf()), command, stdout: Some(stdout), stderr: Some(tail.clone()), limits, announce: Some(Arc::new(|| ())), ..Spec::default() };
    let res = s.run(e.cancel, &spec)?;
    if res.cancelled {
        return Err(Error::new(Code::Cancelled, format!("{name} was ended: rack was cancelled")));
    }
    let end = String::from_utf8_lossy(&tail.lock().expect("nothing panics that holds it").end).into_owned();
    let stopped = stopped(&res, e.cancel.passed_interrupt(), &end);
    if !res.started && stopped.is_none() {
        return Err(Error::new(Code::Internal, format!("the sandbox could not start {name} (status {})", res.exit_code)));
    }
    Ok((if res.ended().is_some() { 128 + libc::SIGKILL } else { res.exit_code }, stopped))
}

/// Why the program did not end by itself, from how its sandbox ended, whether an interrupt was passed on to it, and the end of what it wrote.
fn stopped(res: &RunResult, interrupted: bool, end: &str) -> Option<String> {
    const FULL: &str = "the trace was full";
    if let Some(why) = res.ended() {
        return Some(why.into());
    }
    if res.oom_kills > 0 {
        return Some("it ran out of memory".into());
    }
    // A thread that writes past the limit of a file is ended by the signal for that.
    if res.exit_code == 128 + libc::SIGXFSZ {
        return Some(FULL.into());
    }
    let Some(why) = end.lines().find_map(|l| l.strip_prefix(TRACER_SAYS)).filter(|_| res.exit_code == 1) else {
        return interrupted.then(|| "it was interrupted".into());
    };
    Some(if why.starts_with("can't add to ") || why.starts_with("has written all ") { FULL.into() } else { format!("the tracer {why}") })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_program_that_was_ended_says_why() {
        let of = |exit_code: i32| RunResult { exit_code, started: true, ..RunResult::default() };
        let full = Some("the trace was full".to_string());
        assert_eq!(stopped(&of(0), false, "error: the tracer can't add to /kept/trace\n"), None, "the program printed that, and ended well");
        assert_eq!(stopped(&of(1), false, "error: mine\n"), None);
        assert_eq!(stopped(&of(1), false, "half a lineerror: x\nerror: the tracer can't add to /kept/trace\n"), full);
        assert_eq!(stopped(&of(1), false, "error: the tracer has written all that a trace can hold\n"), full);
        assert_eq!(stopped(&of(153), false, ""), full);
        assert_eq!(stopped(&of(1), false, "error: the tracer has seen too many threads\n").as_deref(), Some("the tracer has seen too many threads"));
        assert_eq!(stopped(&RunResult { timed_out: true, ..of(137) }, false, "").as_deref(), Some("it ran past its time limit"));
        assert_eq!(stopped(&of(130), false, ""), None, "its own status, with no interrupt");
        assert_eq!(stopped(&of(130), true, "").as_deref(), Some("it was interrupted"));
        assert_eq!(stopped(&of(1), true, "error: the tracer can't add to /kept/trace\n"), full);
        assert_eq!(stopped(&RunResult { oom_kills: 1, ..of(137) }, false, "").as_deref(), Some("it ran out of memory"));
    }
}
