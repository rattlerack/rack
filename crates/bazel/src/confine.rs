//! What every platform's sandbox shares (specification S05, F17): the checks of a command's
//! specification, the environment it gets, the bound on its output, what it exports, and the
//! watchdog that ends it. How a platform confines a command, and finds every process of it, is
//! its own: [`Hold`].

use std::collections::BTreeMap;
use std::fs::{self, File};
use std::io::{self, BufRead, PipeReader, PipeWriter, Read, Seek, SeekFrom};
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd, RawFd};
use std::os::unix::process::ExitStatusExt;
use std::path::{Path, PathBuf};
use std::process::{Command, ExitStatus, Stdio};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use rack_failure::{Code, Error, Result};
use rack_transport::{Cancel, Running};
use serde::{Deserialize, Serialize};

use crate::spec::{Gather, HOME_PATH, Limits, Over, PROGRAMS_PATH, RunResult, SCRATCH_PATH, Sink, Spec, TEMP_PATH, Told, Tree, valid_link};

impl Limits {
    pub(crate) fn validate(&self) -> Result<()> {
        if let Some(e) = self.too_little() {
            return Err(e);
        }
        let numbers = [self.memory_bytes, self.pids, self.cpus.map(i64::from), self.scratch_bytes, self.file_bytes, self.output_bytes];
        if numbers.into_iter().flatten().any(|n| n <= 0) || self.timeout.is_some_and(|t| t.is_zero()) {
            return Err(Error::new(Code::Internal, format!("sandbox limits must all be positive: {self:?}")));
        }
        Ok(())
    }
}

/// The argument with which rack's executable runs as the sandbox's init. It is not a command for
/// people.
pub const INIT_COMMAND: &str = "__rack-sandbox-init";

/// What the init writes on the export descriptor, when asked to announce, once the command has
/// started.
pub(crate) const STARTED_BYTE: u8 = b'S';

/// The descriptor on which the init says, in digits, what [`RunResult::least_room`] gives. The command has none of the init's
/// descriptors, so what it says there is its own.
pub(crate) const ROOM_FD: RawFd = 7;

/// The descriptor on which the init passes on what the command tells ([`Told`]).
pub(crate) const TOLD_FD: RawFd = 8;

/// What rack reads of a sandbox's init: what it exports, the least room of the scratch, and what the command tells.
pub(crate) struct Reads {
    pub export: PipeReader,
    pub room: PipeReader,
    pub told: PipeReader,
}

/// The most bytes of a line that is told, and the most lines.
const MOST_TOLD: (u64, usize) = (1024, 10_000);

/// Passes on each line that the command tells, without what would move a terminal's cursor or colour it.
fn pass_on(from: PipeReader, told: Option<Told>) -> std::thread::JoinHandle<()> {
    std::thread::spawn(move || {
        let mut from = io::BufReader::new(from);
        for n in 0.. {
            let mut line = Vec::new();
            if !(&mut from).take(MOST_TOLD.0).read_until(b'\n', &mut line).is_ok_and(|read| read > 0) {
                return;
            }
            let line: String = String::from_utf8_lossy(&line).chars().filter(|c| !c.is_control()).collect();
            if let Some(told) = &told && n < MOST_TOLD.1 && !line.is_empty() {
                (told.to)(&line);
            }
        }
    })
}

/// A platform's hold on the processes of one running sandbox. `first` is the process that rack
/// started, while rack has not yet seen it end; after that its number may be another's.
pub(crate) trait Hold: Send + Sync {
    /// Ends every process of the sandbox. An error means that some may be left.
    fn kill(&self, first: Option<libc::pid_t>) -> Result<()>;
    /// Interrupts every process of the sandbox but those that confine it.
    fn interrupt(&self, first: libc::pid_t);
    /// Stops every process of the sandbox, or lets them go on.
    fn freeze(&self, first: libc::pid_t, frozen: bool);
    /// The limit that the sandbox is found over, where rack watches limits that the system does not hold.
    fn over(&self, first: libc::pid_t, limits: &Limits) -> Result<Option<Over>>;
    /// Looks at what can be seen only while the sandbox is there. It is called again and again until it has ended.
    fn look(&self) {}
}

/// A sandbox under way, as signals of the terminal reach it.
struct Under<H> {
    hold: Arc<H>,
    first: libc::pid_t,
    /// Whether its command is the user's own program, and has started.
    program: bool,
    started: Arc<AtomicBool>,
    /// Since when it is frozen, and how long it was before that.
    frozen: Mutex<(Option<Instant>, Duration)>,
}

impl<H> Under<H> {
    fn frozen(&self) -> std::sync::MutexGuard<'_, (Option<Instant>, Duration)> {
        self.frozen.lock().expect("a freeze never panics")
    }
}

impl<H: Hold> Running for Under<H> {
    /// A terminal interrupts every process of the job in its foreground, and the program's are not
    /// of rack's job: rack passes it on to each. What confines the program ignores it.
    fn interrupt(&self) -> bool {
        if !self.program || !self.started.load(Ordering::SeqCst) {
            return false;
        }
        self.hold.interrupt(self.first);
        true
    }

    fn freeze(&self, frozen: bool) {
        let mut f = self.frozen();
        if frozen != f.0.is_some() {
            if let Some(since) = f.0.take() {
                f.1 += since.elapsed();
            } else {
                f.0 = Some(Instant::now());
            }
            self.hold.freeze(self.first, frozen);
        }
    }
}

/// The most files and folders one export may hold, unless what it gathers is allowed more ([`Gather::most`]).
pub(crate) const MAX_EXPORTED: usize = 16384;

/// The most that the export's stream has for one file beside what it holds: its header, its padding, and a name of the longest that is taken, with a header of its own.
const BESIDE_A_FILE: u64 = 8 << 10;

/// Whether a sandboxed command can be given a variable of this name: `^[A-Z_][A-Z0-9_]{0,63}$`.
pub fn env_name(s: &str) -> bool {
    let b = s.as_bytes();
    !b.is_empty() && b.len() <= 64 && (b[0].is_ascii_uppercase() || b[0] == b'_') && b[1..].iter().all(|c| c.is_ascii_uppercase() || c.is_ascii_digit() || *c == b'_')
}

/// The whole environment of a sandbox whose paths lie under `root`: nothing is inherited.
fn base_env(root: &str) -> BTreeMap<String, String> {
    [
        ("PATH", PROGRAMS_PATH),
        ("HOME", &format!("{root}{HOME_PATH}")),
        ("TMPDIR", &format!("{root}{TEMP_PATH}")),
        ("USER", "rack"),
        ("LOGNAME", "rack"),
        ("SHELL", "/bin/sh"),
        ("LANG", "C.UTF-8"),
        ("LC_ALL", "C.UTF-8"),
        ("TERM", "dumb"),
        #[cfg(target_os = "linux")]
        ("DBUS_SESSION_BUS_ADDRESS", "disabled:"),
        // What Bazel's C toolchain links with every program, needed or not. By itself it names C++'s library too, which a computer with a C
        // compiler alone has not: a build script asks for that where it is used.
        #[cfg(target_os = "linux")]
        ("BAZEL_LINKLIBS", "-lm"),
        #[cfg(target_os = "macos")]
        ("CC", crate::macos::CC),
        #[cfg(target_os = "macos")]
        ("SDKROOT", crate::macos::SDK),
    ]
    .into_iter()
    .map(|(k, v)| (k.to_string(), v.to_string()))
    .collect()
}

/// What the init reads from its argument.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub(crate) struct InitConfig {
    /// What the sandbox's paths lie under ([`Confine::root`](crate::Confine::root)).
    #[serde(default)]
    pub root: String,
    #[serde(default)]
    pub command: Vec<String>,
    #[serde(default)]
    pub env: BTreeMap<String, String>,
    #[serde(default)]
    pub results: Vec<String>,
    #[serde(default)]
    pub logs: Vec<String>,
    #[serde(default)]
    pub trees: Vec<Tree>,
    #[serde(default)]
    pub gather: Option<Gather>,
    #[serde(default)]
    pub sizes: Option<String>,
    #[serde(rename = "fileBytes", default)]
    pub file_bytes: Option<i64>,
    #[serde(default)]
    pub export: bool,
    #[serde(default)]
    pub probe: bool,
    #[serde(default)]
    pub links: BTreeMap<String, String>,
    #[serde(default)]
    pub copies: BTreeMap<String, String>,
    #[serde(default)]
    pub announce: bool,
    pub told: Option<String>,
    #[serde(rename = "watchRoom", default)]
    pub watch_room: bool,
}

/// A clean path relative to /scratch, without '..'.
pub(crate) fn check_scratch_path(p: &str) -> std::result::Result<(), String> {
    let clean = !p.is_empty() && !p.starts_with('/') && p != "." && p != ".." && !p.starts_with("../") && p.split('/').all(|s| !s.is_empty() && s != "." && s != "..");
    if clean { Ok(()) } else { Err(format!("{p:?} is not a clean path under {SCRATCH_PATH}")) }
}

/// Checks a command's specification, and gives the init's configuration and the environment.
pub(crate) fn configure(root: &str, spec: &Spec, probe: bool) -> Result<(String, BTreeMap<String, String>)> {
    spec.limits.validate()?;
    if spec.command.is_empty() && !probe {
        return Err(Error::new(Code::Internal, "a sandboxed command needs a program"));
    }
    let mut env = base_env(root);
    for (k, v) in &spec.env {
        if !env_name(k) {
            return Err(Error::new(Code::Internal, format!("{k:?} is not a sandbox variable name")));
        }
        if env.contains_key(k) {
            return Err(Error::new(Code::Internal, format!("the sandbox fixes {k}")));
        }
        env.insert(k.clone(), v.clone());
    }
    if spec.announce.is_some() && spec.export_dir.is_some() {
        return Err(Error::new(Code::Internal, "a sandboxed command cannot both announce and export"));
    }
    for (rel, target) in &spec.links {
        if !valid_link(rel, target) {
            return Err(Error::new(Code::Internal, format!("{rel:?} to {target:?} is not a workspace link")));
        }
    }
    for name in spec.given.keys() {
        if check_scratch_path(name).is_err() || name.contains('/') {
            return Err(Error::new(Code::Internal, format!("{name:?} cannot name a folder given to the sandbox")));
        }
    }
    for (to, from) in &spec.copies {
        if !valid_link(to, from) {
            return Err(Error::new(Code::Internal, format!("{from:?} to {to:?} is not a copy into the scratch")));
        }
    }
    for p in spec.results.iter().chain(&spec.logs).chain(spec.trees.iter().map(|t| &t.path)).chain(spec.gather.iter().map(|g| &g.under)).chain(&spec.sizes).chain(spec.told.iter().map(|t| &t.at)) {
        check_scratch_path(p).map_err(|e| Error::wrap(Code::Internal, io::Error::other(e), "bad export path"))?;
    }
    if let Some(dir) = &spec.export_dir
        && fs::symlink_metadata(dir).is_ok() {
            return Err(Error::new(Code::Io, format!("{} already exists", dir.display())));
        }
    let cfg = serde_json::to_string(&InitConfig {
        root: root.into(),
        command: spec.command.clone(),
        env: env.clone(),
        results: spec.results.clone(),
        logs: spec.logs.clone(),
        trees: spec.trees.clone(),
        gather: spec.gather.clone(),
        sizes: spec.sizes.clone(),
        file_bytes: spec.limits.file_bytes,
        export: spec.export_dir.is_some(),
        probe,
        links: spec.links.clone(),
        copies: spec.copies.clone(),
        announce: spec.announce.is_some(),
        told: spec.told.as_ref().map(|t| t.at.clone()),
        watch_room: spec.watch_room,
    })
    .map_err(|e| Error::wrap(Code::Internal, e, "cannot encode the sandbox's configuration"))?;
    Ok((cfg, env))
}

/// The descriptors a sandbox's first process is given, each raised above the numbers they are moved
/// to, so that moving one never closes another.
pub(crate) struct Given(Vec<(OwnedFd, RawFd)>);

impl Given {
    pub(crate) fn new(moves: Vec<(OwnedFd, RawFd)>) -> io::Result<Given> {
        let high = |fd: OwnedFd| -> io::Result<OwnedFd> {
            // SAFETY: fd is open; F_DUPFD_CLOEXEC returns a new descriptor or -1.
            let n = unsafe { libc::fcntl(fd.as_raw_fd(), libc::F_DUPFD_CLOEXEC, 10) };
            if n < 0 {
                return Err(io::Error::last_os_error());
            }
            // SAFETY: n is a descriptor this process now owns alone.
            Ok(unsafe { OwnedFd::from_raw_fd(n) })
        };
        moves.into_iter().map(|(fd, to)| Ok((high(fd)?, to))).collect::<io::Result<_>>().map(Given)
    }

    /// Each descriptor, and the number to move it to in the child.
    pub(crate) fn moves(&self) -> Vec<(RawFd, RawFd)> {
        self.0.iter().map(|(fd, to)| (fd.as_raw_fd(), *to)).collect()
    }
}

/// Moves the descriptors in the child, between fork and exec.
///
/// # Safety
/// Only the child of a fork may call it: it replaces descriptors by their numbers.
pub(crate) unsafe fn take(moves: &[(RawFd, RawFd)]) -> io::Result<()> {
    for (from, to) in moves {
        // SAFETY: dup2 takes plain integers, and the caller owns the numbers.
        if unsafe { libc::dup2(*from, *to) } < 0 {
            return Err(io::Error::last_os_error());
        }
    }
    Ok(())
}

pub(crate) fn pipe() -> Result<(PipeReader, PipeWriter)> {
    io::pipe().map_err(|e| Error::wrap(Code::Io, e, "cannot make a pipe"))
}

/// What a sandbox's first process has as its stdin, which each process below it takes on, to the command.
pub(crate) fn stdin(spec: &Spec) -> Result<Stdio> {
    match &spec.stdin {
        Some(fd) => fd.try_clone().map(Stdio::from).map_err(|e| Error::wrap(Code::Io, e, "cannot give the sandbox its stdin")),
        None => Ok(Stdio::null()),
    }
}

/// Runs a sandbox to its end: `cmd` starts it, with the descriptors `given`, and `reads` is what
/// its init sends. The watchdog ends it at its limits or when `cancel` says so, and whatever is left
/// of it when it has ended. `by` names what confines it.
pub(crate) fn drive<H: Hold + 'static>(cancel: &Cancel, spec: &Spec, mut cmd: Command, given: Given, reads: Reads, hold: Arc<H>, by: &str) -> Result<RunResult> {
    let limits = &spec.limits;
    // The export stream is read while the sandbox runs, into a bounded file.
    let export_file = match &spec.export_dir {
        Some(dir) => {
            let parent = dir.parent().filter(|p| !p.as_os_str().is_empty()).unwrap_or(Path::new("."));
            let (f, path) = temp_file(parent, &format!("{}export-", rack_project::TEMP_PREFIX)).map_err(|e| Error::wrap(Code::Io, e, format!("cannot write beside {}", dir.display())))?;
            Some((f, TempPath(path)))
        }
        None => None,
    };
    let announced = Arc::new(AtomicBool::new(false));
    let files = spec.gather.as_ref().map_or(MAX_EXPORTED, |g| g.most);
    let scratch_limit = limits.scratch_bytes.map_or(u64::MAX, |n| n as u64);
    let bytes = spec.export_bytes.map_or(scratch_limit, |most| (most as u64).min(scratch_limit));
    // The stream has a header for each file beside what the file holds, and its long name.
    let stream_limit = if spec.export_bytes.is_some() { bytes + files as u64 * BESIDE_A_FILE } else { scratch_limit };
    let Reads { export: mut export_reader, room: mut room_reader, told } = reads;
    let telling = pass_on(told, spec.told.clone());
    let export_thread = {
        let sink = export_file.as_ref().map(|(f, _)| f.try_clone()).transpose().map_err(|e| Error::wrap(Code::Io, e, "cannot write the sandbox's exported files"))?;
        let (announced, announce) = (announced.clone(), spec.announce.clone());
        std::thread::spawn(move || -> io::Result<()> {
            match sink {
                Some(mut f) => {
                    let n = io::copy(&mut (&mut export_reader).take(stream_limit.saturating_add(1)), &mut f);
                    let _ = io::copy(&mut export_reader, &mut io::sink());
                    match n {
                        Ok(n) if n > stream_limit => Err(io::Error::new(io::ErrorKind::FileTooLarge, format!("the sandbox exported more than {bytes} bytes"))),
                        Ok(_) => Ok(()),
                        Err(e) => Err(e),
                    }
                }
                None => {
                    let mut first = [0u8; 1];
                    if export_reader.read(&mut first).ok() == Some(1) && first[0] == STARTED_BYTE && let Some(told) = announce {
                        announced.store(true, Ordering::SeqCst);
                        told();
                    }
                    let _ = io::copy(&mut export_reader, &mut io::sink());
                    Ok(())
                }
            }
        })
    };

    let started = Instant::now();
    let spawned = cmd.spawn();
    // The child has its copies; the write end must close here for the stream to end.
    drop(given);
    let mut child = match spawned {
        Ok(c) => c,
        Err(e) => {
            let _ = export_thread.join();
            let _ = telling.join();
            return Err(Error::wrap(Code::UnsupportedHost, e, format!("cannot start {by}")).with("check", "sandbox"));
        }
    };
    let out = Arc::new(Bounded { limit: limits.output_bytes.map_or(u64::MAX, |n| n as u64), written: AtomicU64::new(0), exceeded: AtomicBool::new(false) });
    let pumps = [
        pump(child.stdout.take().expect("stdout is piped"), spec.stdout.clone(), out.clone()),
        pump(child.stderr.take().expect("stderr is piped"), spec.stderr.clone(), out.clone()),
    ];

    let mut result = RunResult::default();
    let first = child.id() as libc::pid_t;
    let under = Arc::new(Under { hold: hold.clone(), first, program: spec.announce.is_some(), started: announced.clone(), frozen: Mutex::default() });
    let known = cancel.runs(under.clone());
    // How long it ran, or None while it is frozen.
    let ran = || {
        let f = under.frozen();
        f.0.is_none().then(|| started.elapsed().saturating_sub(f.1))
    };
    let (mut cancel_seen, mut exceeded_seen) = (false, false);
    let status: ExitStatus = loop {
        match child.try_wait() {
            Ok(Some(status)) => break status,
            Ok(None) => {}
            Err(e) => {
                let _ = hold.kill(Some(first));
                let _ = child.wait();
                return Err(Error::wrap(Code::Io, e, "cannot wait for the sandbox"));
            }
        }
        hold.look();
        if !result.timed_out && limits.timeout.is_some_and(|most| ran().is_some_and(|t| t >= most)) {
            result.timed_out = true;
            hold.kill(Some(first))?;
        }
        if !cancel_seen && cancel.is_cancelled() {
            cancel_seen = true;
            if !result.timed_out {
                result.cancelled = true;
            }
            hold.kill(Some(first))?;
        }
        if !exceeded_seen && out.exceeded.load(Ordering::SeqCst) {
            exceeded_seen = true;
            result.output_exceeded = true;
            hold.kill(Some(first))?;
        }
        if result.ended().is_none() {
            result.over = match hold.over(first, limits) {
                Ok(over) => over,
                // What cannot be watched is not left running.
                Err(e) => {
                    let _ = hold.kill(Some(first));
                    let _ = child.wait();
                    return Err(e);
                }
            };
            if result.over.is_some() {
                hold.kill(Some(first))?;
            }
        }
        std::thread::sleep(Duration::from_millis(10));
    };
    drop(known);
    result.duration = started.elapsed().saturating_sub(under.frozen().1);
    // Whatever the command left behind ends with it.
    hold.kill(None)?;
    for p in pumps {
        let _ = p.join();
    }
    let _ = telling.join();
    let export_result = export_thread.join().unwrap_or_else(|_| Err(io::Error::other("the export reader failed")));

    result.exit_code = match status.signal() {
        Some(sig) => 128 + sig,
        None => status.code().unwrap_or(128 + libc::SIGKILL),
    };
    result.started = announced.load(Ordering::SeqCst);
    // Every process that could write to it has ended.
    let mut room = String::new();
    room_reader.read_to_string(&mut room).map_err(|e| Error::wrap(Code::Io, e, "cannot read what the sandbox says of its scratch"))?;
    if !room.is_empty() {
        result.least_room = Some(room.parse().map_err(|e| Error::wrap(Code::Internal, e, format!("the sandbox said {room:?} of the room in its scratch")))?);
    }
    if let (Some(dir), Some((mut f, _path))) = (&spec.export_dir, export_file)
        && result.ended().is_none() && status.signal().is_none() {
            export_result.map_err(|e| {
                let code = if spec.export_bytes.is_some() && e.kind() == io::ErrorKind::FileTooLarge { Code::Integrity } else { Code::Io };
                Error::wrap(code, e, "cannot read the sandbox's exported files")
            })?;
            f.seek(SeekFrom::Start(0)).map_err(|e| Error::wrap(Code::Io, e, "cannot read the sandbox's exported files"))?;
            let size = f.metadata().map_err(|e| Error::wrap(Code::Io, e, "cannot read the sandbox's exported files"))?.len();
            // Of a command that ends with this status itself the export is whole.
            result.init_failed = size == 0 && result.exit_code == crate::init::FAILED;
            if size > 0 {
                let limits = rack_transport::Limits { files, bytes, file_bytes: bytes };
                // What a command keeps of its exports it writes, and syncs, itself.
                match rack_transport::extract_unsynced(&mut f, dir, limits, "") {
                    // The init could not export everything, and said why: nothing is taken.
                    Err(e) if e.code == Code::Integrity && result.exit_code == crate::init::FAILED => result.init_failed = true,
                    other => {
                        other?;
                    }
                }
            }
        }
    Ok(result)
}

/// A temporary file removed when dropped.
struct TempPath(PathBuf);

impl Drop for TempPath {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.0);
    }
}

fn temp_file(dir: &Path, prefix: &str) -> io::Result<(File, PathBuf)> {
    use std::hash::{BuildHasher, Hasher};
    use std::os::unix::fs::OpenOptionsExt;
    loop {
        let n = std::collections::hash_map::RandomState::new().build_hasher().finish();
        let path = dir.join(format!("{prefix}{n}"));
        match fs::OpenOptions::new().read(true).write(true).create_new(true).mode(0o600).open(&path) {
            Ok(f) => return Ok((f, path)),
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(e),
        }
    }
}

/// The sandbox's output, bounded: passed on until the two streams together pass the limit, then
/// dropped, and the watchdog told.
struct Bounded {
    limit: u64,
    written: AtomicU64,
    exceeded: AtomicBool,
}

fn pump(mut from: impl Read + Send + 'static, to: Option<Sink>, b: Arc<Bounded>) -> std::thread::JoinHandle<()> {
    std::thread::spawn(move || {
        let mut buf = [0u8; 16 << 10];
        loop {
            let n = match from.read(&mut buf) {
                Ok(0) => return,
                Ok(n) => n as u64,
                Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
                Err(_) => return,
            };
            let before = b.written.fetch_add(n, Ordering::SeqCst);
            let room = b.limit.saturating_sub(before).min(n) as usize;
            if room > 0
                && let Some(to) = &to {
                    let _ = to.lock().expect("an output sink's lock is never poisoned").write_all(&buf[..room]);
                }
            if before + n > b.limit {
                b.exceeded.store(true, Ordering::SeqCst);
            }
        }
    })
}
