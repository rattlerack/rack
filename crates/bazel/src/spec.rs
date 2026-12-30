//! What rack confines and within which limits (specification S05, N10), on every platform: a
//! command's specification, the paths it sees and how it ended.

use std::collections::BTreeMap;
use std::ffi::OsStr;
use std::fs;
use std::io::Write;
use std::os::fd::OwnedFd;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use rack_failure::{Code, Error, Result};
use rack_transport::Cancel;
use serde::{Deserialize, Serialize};

/// Bounds one sandboxed operation (S05, N10). `None` is no limit.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Limits {
    /// The sandbox's memory: on Linux memory.max, its tmpfs included; on a Mac what its processes hold
    /// together, which rack watches.
    pub memory_bytes: Option<i64>,
    /// What the memory is bounded by.
    pub memory_by: MemoryBy,
    /// The most processes and threads at once: on Linux pids.max; on a Mac rack watches them.
    pub pids: Option<i64>,
    /// cpu.max's quota, in whole CPUs. On a Mac it is not held.
    pub cpus: Option<i32>,
    /// Bounds what holds every writable path: on Linux a tmpfs, on a Mac a disk image. With no bound it lies on the disk, and has as
    /// much room as that.
    pub scratch_bytes: Option<i64>,
    /// RLIMIT_FSIZE: the largest file a process may write.
    pub file_bytes: Option<i64>,
    /// Bounds what the sandbox writes to stdout and stderr together; past it, the sandbox is
    /// ended.
    pub output_bytes: Option<i64>,
    /// Bounds the operation's wall time.
    pub timeout: Option<Duration>,
    /// Bounds the wall time of one test, which Rattle's runner holds it to.
    pub test_time: Option<Duration>,
}

/// Limits that nobody set, which no sandbox takes: that there is none is said, and never left out.
impl Default for Limits {
    fn default() -> Limits {
        Limits { memory_bytes: Some(0), memory_by: MemoryBy::Rack, pids: Some(0), cpus: Some(0), scratch_bytes: Some(0), file_bytes: Some(0), output_bytes: Some(0), timeout: Some(Duration::ZERO), test_time: None }
    }
}

/// What a sandbox's memory is bounded by, which an error tells.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum MemoryBy {
    /// A number of rack's own.
    #[default]
    Rack,
    /// What the machine has.
    Machine,
    /// The limit of the cgroup that rack runs in, or of one above it.
    Cgroup,
}

/// What a sandbox leaves of the machine's memory to the system and to other programs. It is no guarantee, since they may
/// hold more. A larger share would stop builds that a machine of 12 GiB, the least that rack asks for, has room for.
const LEFT_TO_THE_MACHINE: i64 = 1 << 30;
/// What it leaves of a cgroup's limit to rack itself, which runs in the same cgroup: if a build could fill that, the kernel might end
/// rack in place of the build, and nobody would be told why. rack held 16 MiB at the most in a build and a verify of a small project
/// (2026-12-29), and it keeps what a build says, up to 64 MiB, more than once.
const LEFT_TO_RACK: i64 = 256 << 20;
/// How much less than its memory a sandbox's scratch may hold where it is memory too. A program that writes without
/// end is then refused with no space left, as long as those beside it hold less than this.
const BESIDE_THE_SCRATCH: i64 = 2 << 30;
/// The memory that a build may hold on the smallest Mac.
const MAC_AT_LEAST: i64 = 32 << 30;
/// The processes and threads that a build may have at once for each GiB of its memory, where rack sets no number of its own. A step has
/// about 35, so a computer of 8 GiB has room for the steps of 200 CPUs; and it is a quarter of what Linux lets one user have, by its default.
const PIDS_PER_GIB: i64 = 1024;
/// The most that Linux takes for a limit of processes and threads.
const MOST_PIDS: i64 = 4 << 20;
/// The least memory with which anything is run confined: Bazel and one step need about as much, and a scratch in memory
/// needs some of it.
const LEAST_MEMORY: i64 = BESIDE_THE_SCRATCH + (512 << 20);

fn gib(bytes: i64) -> String {
    let n = format!("{:.1}", bytes as f64 / (1u64 << 30) as f64);
    n.strip_suffix(".0").map(String::from).unwrap_or(n)
}

impl Limits {
    /// These limits on a Linux machine with `machine` bytes of memory, where rack's cgroups let it have `cap` bytes, if they
    /// set a limit. What is free at the moment has no part in it.
    pub fn within(self, machine: u64, cap: Option<u64>) -> Limits {
        let bytes = |n: u64| i64::try_from(n).unwrap_or(i64::MAX);
        let machine = (bytes(machine) - LEFT_TO_THE_MACHINE, MemoryBy::Machine);
        let cap = cap.map(|cap| (bytes(cap) - LEFT_TO_RACK, MemoryBy::Cgroup));
        let own = self.memory_bytes.map(|bytes| (bytes, self.memory_by));
        let least = [own, Some(machine), cap].into_iter().flatten().min_by_key(|(bytes, _)| *bytes).expect("there is the machine's");
        Limits { memory_bytes: Some(least.0), memory_by: least.1, ..self }.with_pids().with_room()
    }

    /// These limits on a Mac with `machine` bytes of memory, which compresses and swaps it. Where they set none, a build is ended once it holds so much
    /// more than there is that it can only be running away, before what is swapped fills the disk.
    pub fn within_mac(self, machine: u64) -> Limits {
        match self.memory_bytes {
            Some(_) => self.with_pids(),
            None => Limits { memory_bytes: Some(i64::try_from(machine).unwrap_or(i64::MAX).saturating_mul(2).max(MAC_AT_LEAST)), memory_by: MemoryBy::Machine, ..self }.with_pids(),
        }
    }

    /// These limits with as many processes and threads as the memory gives, where they set no number.
    fn with_pids(self) -> Limits {
        let by_memory = self.memory_bytes.map(|bytes| (bytes / ((1 << 30) / PIDS_PER_GIB)).clamp(1, MOST_PIDS));
        Limits { pids: self.pids.or(by_memory), ..self }
    }

    /// These limits with `bytes` more of scratch where that is bounded, as far as the memory leaves room for it.
    pub fn with_more_scratch(self, bytes: i64) -> Limits {
        Limits { scratch_bytes: self.scratch_bytes.map(|own| own + bytes), ..self }.with_room()
    }

    /// These limits with a scratch, where that is memory, no larger than the memory leaves room for where the machine bounds that.
    fn with_room(self) -> Limits {
        let room = self.memory_bytes.filter(|_| self.memory_by != MemoryBy::Rack).map(|memory| memory - BESIDE_THE_SCRATCH);
        Limits { scratch_bytes: self.scratch_bytes.map(|own| room.map_or(own, |room| own.min(room))), ..self }
    }

    /// The failure of a sandbox that would have too little memory for anything, by what bounds it.
    pub(crate) fn too_little(&self) -> Option<Error> {
        let (by, leaves) = match self.memory_by {
            MemoryBy::Rack => return None,
            MemoryBy::Machine => ("this machine", LEFT_TO_THE_MACHINE),
            MemoryBy::Cgroup => ("the cgroup that rack runs in", LEFT_TO_RACK),
        };
        let least = gib(LEAST_MEMORY + leaves);
        let has = self.memory_bytes.filter(|bytes| *bytes < LEAST_MEMORY)?;
        Some(Error::new(Code::UnsupportedHost, format!("{by} has {} GiB of memory for rack, and nothing is run confined with less than {least} GiB", gib(has + leaves))).with("check", "memory"))
    }

    /// The limit on the memory, and what set it.
    fn memory_said(&self) -> String {
        let Some(bytes) = self.memory_bytes else { return "It has no limit of its own, and other programs may have left it little".into() };
        format!("Its limit is {} GiB, ", gib(bytes)) + &match self.memory_by {
            MemoryBy::Rack => "the most that the registry gives a build".to_string(),
            MemoryBy::Machine => format!("this machine's memory less the {} GiB that rack leaves to the rest", gib(LEFT_TO_THE_MACHINE)),
            MemoryBy::Cgroup => "what the cgroup that rack runs in may have, less a little for rack itself".to_string(),
        } + ", and other programs may have left it less"
    }
}

/// The limits of a build, a test or a check on a person's own computer: none, as Cargo has none. What the computer has is still one, so that
/// what runs away ends before the computer does ([`Limits::within`], [`Limits::within_mac`]).
pub const NO_LIMITS: Limits = Limits { memory_bytes: None, memory_by: MemoryBy::Rack, pids: None, cpus: None, scratch_bytes: None, file_bytes: None, output_bytes: None, timeout: None, test_time: None };

/// The limits of the registry's builds and tests of a can, whose code nobody there knows: 32 GiB of memory, 1024 processes and threads, 12 CPUs,
/// 16 GiB of scratch and 4 hours (N10). On Linux a smaller machine or cgroup gives less memory ([`Limits::within`]).
///
/// The processes and threads are about twice what 12 jobs can ask for at once, by thread counts sampled
/// on 2026-12-25 with toolchain 0.3.58, which may lie a little below the true peaks: 12 proof
/// steps of 35 (a typing step has up to 34 threads, a contracts or a theorem step 30, and each has a
/// process-wrapper), 101 of Bazel's and 4 of the sandbox's own are 525. A step of a can reserves one CPU,
/// so its memory is what holds back the larger kinds: 8 contracts steps fit, and 3 theorems. A check of
/// nine cans used 267. None of it grows with the machine: there are at most `cpus` jobs, and what
/// sizes itself by the processors it finds is told the jobs instead.
///
/// The memory and the scratch are for a crate that is large by its rack.toml: one took 15.9 GB of memory, 9.6 GB of it scratch, on
/// 2026-12-29 with toolchain 0.27.376, and larger ones are to be expected. A build that needs less takes no more.
///
/// The time is for a large program with every proof checked from nothing: about two hours are expected of
/// one of 40 crates on 4 processors, and its longest single step does not get shorter with more of them.
pub const REGISTRY_LIMITS: Limits = Limits {
    memory_bytes: Some(32 << 30),
    memory_by: MemoryBy::Rack,
    pids: Some(1024),
    cpus: Some(12),
    scratch_bytes: Some(16 << 30),
    file_bytes: Some(10 << 30),
    output_bytes: Some(64 << 20),
    timeout: Some(Duration::from_secs(4 * 60 * 60)),
    test_time: Some(Duration::from_secs(60)),
};

/// The most memory that Bazel plans the steps of the registry's builds for.
pub const REGISTRY_PLANNED_MEMORY: u64 = 12 << 30;

/// The limits of the sandbox the probe makes: a person's build's, for ten seconds, so that a probe
/// establishes exactly the limits a build gets.
pub const PROBE_LIMITS: Limits = Limits { timeout: Some(Duration::from_secs(10)), ..NO_LIMITS };

// Paths inside the sandbox. On Linux they are fixed, so that builds are reproducible wherever the
// toolchain and the project lie on the host (S05). A Mac cannot give a process a file system of its own:
// there each lies under the sandbox's root ([`Confine::root`]). A specification names them as they
// are here, all but what the command reads itself: its arguments, its variables and its files.
pub const TOOLCHAIN_PATH: &str = "/toolchain";
pub const INPUT_PATH: &str = "/input";
pub const CAS_PATH: &str = "/cas";
pub const GIVEN_PATH: &str = "/given";
/// The one file of the host's that a command may write, where it is given one ([`Spec::kept`]).
pub const KEPT_PATH: &str = "/kept/trace";
pub const SCRATCH_PATH: &str = "/scratch";
pub const WORKSPACE_PATH: &str = "/scratch/workspace";
pub const HOME_PATH: &str = "/scratch/home";
pub const TEMP_PATH: &str = "/scratch/tmp";

/// The folders, as PATH names them, where a sandboxed command finds the host's programs.
#[cfg(not(target_os = "macos"))]
pub const PROGRAMS_PATH: &str = "/usr/bin:/bin";
#[cfg(target_os = "macos")]
pub const PROGRAMS_PATH: &str = crate::macos::PATH;

/// Finds a program on a PATH, as Go's exec.LookPath does: the first executable regular file of
/// that name in the PATH's folders.
pub fn look_path(name: &str, path: &OsStr) -> Option<PathBuf> {
    std::env::split_paths(path).filter(|d| !d.as_os_str().is_empty()).map(|d| d.join(name)).find(|p| fs::metadata(p).is_ok_and(|m| m.is_file() && m.permissions().mode() & 0o111 != 0))
}

/// What confines a command: [`Sandbox`](crate::Sandbox), or, in rack's own tests, what stands in for it.
pub trait Confine: Send + Sync {
    /// What the paths inside lie under for the command itself: nothing where they are fixed.
    fn root(&self) -> &str {
        ""
    }

    /// Runs `spec`'s command confined and returns how it ended. An error means that the confinement
    /// itself could not be made or cleaned up, never that the command failed.
    fn run(&self, cancel: &Cancel, spec: &Spec) -> Result<RunResult>;
}

/// Where a sandboxed command's output goes.
pub type Sink = Arc<Mutex<dyn Write + Send>>;

/// What is done once a sandboxed command has started.
pub type Started = Arc<dyn Fn() + Send + Sync>;

/// Lines that a command tells rack while it runs.
#[derive(Clone)]
pub struct Told {
    /// The path under /scratch of the pipe that it writes them to, which the init makes.
    pub at: String,
    /// Is given each. Whatever runs in the sandbox may write there, so a line is cut to what can be shown.
    pub to: Arc<dyn Fn(&str) + Send + Sync>,
}

/// One sandboxed command.
#[derive(Clone, Default)]
pub struct Spec {
    /// Host folders bound read-only at /toolchain, /input and /cas; each may be absent. Input is copied
    /// into /scratch/workspace, where the command starts and may write.
    pub toolchain: Option<PathBuf>,
    pub input: Option<PathBuf>,
    pub cas: Option<PathBuf>,
    /// A host folder bound read-only in place of one of the toolchain's, which has to be there: by its path from the toolchain's folder. On
    /// Linux alone.
    pub over_toolchain: Option<(String, PathBuf)>,
    /// More host folders, by name, each bound read-only at /given/NAME.
    pub given: BTreeMap<String, PathBuf>,
    /// Folders of regular files the init copies into the scratch, where the command may write:
    /// by path under /scratch, the absolute path inside the sandbox that each is copied from.
    pub copies: BTreeMap<String, String>,
    /// A regular file of the host's that the command may write at /kept/trace, so that what it wrote outlasts
    /// it, however it ended. `limits.file_bytes` bounds it. Linux's sandbox alone gives one.
    pub kept: Option<PathBuf>,
    /// The program and its arguments, run with no shell.
    pub command: Vec<String>,
    /// Adds variables to the sandbox's fixed environment.
    pub env: BTreeMap<String, String>,
    /// Files, by path under /scratch, exported to `export_dir` only when the command exits with
    /// status 0. Each must be a regular file once links inside the sandbox are resolved, and must
    /// lie under /scratch.
    pub results: Vec<String>,
    /// Files, by path under /scratch, exported whenever the command ends by itself.
    pub logs: Vec<String>,
    /// Folders exported whole.
    pub trees: Vec<Tree>,
    /// Folders exported wherever they lie.
    pub gather: Option<Gather>,
    /// A folder, by path under /scratch, which may be a link or not be there: when the command fails, the export says how much
    /// each folder in it holds, in [`SIZES`].
    pub sizes: Option<String>,
    /// Receives results under results/, logs under logs/, a folder's files under trees/PATH with its
    /// links in links/PATH.json, and what was gathered under gathered/; it must not exist. `None` when nothing is exported.
    pub export_dir: Option<PathBuf>,
    /// The most that the exported files may hold together, where that is less than the scratch. More than that is refused, with
    /// [`Code::Integrity`] as every export that cannot be taken, and nothing of it is kept.
    pub export_bytes: Option<i64>,
    /// What the command reads as its stdin, while it runs; nothing when `None`.
    pub stdin: Option<Arc<OwnedFd>>,
    /// Receive the command's output, bounded by `limits.output_bytes` together.
    pub stdout: Option<Sink>,
    pub stderr: Option<Sink>,
    pub limits: Limits,
    /// Links the init makes in the workspace after staging the input, by path relative to it, to
    /// absolute paths inside the sandbox, such as the staged project's .rack/toolchain to /toolchain.
    pub links: BTreeMap<String, String>,
    pub told: Option<Told>,
    /// Has the init watch how much room the scratch has left, which [`RunResult::least_room`] gives.
    pub watch_room: bool,
    /// Asks the init to say when the command has started, which [`RunResult::started`] reports, and is
    /// called then, once. By then the input and the copies are in the scratch, so a command that is given no
    /// other folder needs none of the host's any more: `input` may be removed. It cannot be set with `export_dir`.
    pub announce: Option<Started>,
}

impl Spec {
    /// The host file that the command may write, which must be an absolute path and a regular file, and no link to one.
    pub fn kept_file(&self) -> Result<Option<&Path>> {
        match self.kept.as_deref() {
            Some(file) if !file.is_absolute() || !fs::symlink_metadata(file).is_ok_and(|m| m.is_file()) => {
                Err(Error::new(Code::Internal, format!("{} is not an absolute path to a regular file that a sandbox may write", file.display())))
            }
            file => Ok(file),
        }
    }

    /// The host folders it binds, each with the path it has inside. Each must be an absolute folder: whoever
    /// takes a path from a person reads it against the current folder first.
    pub fn folders(&self) -> Result<Vec<(&Path, String)>> {
        let own = [(&self.toolchain, TOOLCHAIN_PATH), (&self.input, INPUT_PATH), (&self.cas, CAS_PATH)];
        let own = own.into_iter().filter_map(|(host, inside)| Some((host.as_deref()?, inside.to_string())));
        // After the toolchain, over which it lies.
        let over = self.over_toolchain.iter().map(|(at, host)| (host.as_path(), format!("{TOOLCHAIN_PATH}/{at}")));
        let given = self.given.iter().map(|(name, host)| (host.as_path(), format!("{GIVEN_PATH}/{name}")));
        let folders: Vec<_> = own.chain(over).chain(given).collect();
        match folders.iter().find(|(host, _)| !host.is_absolute() || !fs::metadata(host).is_ok_and(|m| m.is_dir())) {
            Some((host, _)) => Err(Error::new(Code::Internal, format!("sandbox input {} is not an absolute folder", host.display()))),
            None => Ok(folders),
        }
    }
}

/// A folder under /scratch, exported whole. The export holds a file's bytes, whether the folder
/// has the file or a link to it elsewhere in the scratch; a link into /toolchain or the workspace is
/// what [`read_links`] gives, since the host has those files itself. Any other link is refused.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Tree {
    /// Its path under /scratch.
    pub path: String,
    /// Whether it is exported when the command fails too.
    pub always: bool,
}

/// The folders under one whose paths there end with one of some suffixes, each exported whenever the command ends by
/// itself, by its path there. No link is followed, and such a folder holds only regular files and folders of them.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Gather {
    /// The path under /scratch of the folder to look in, which may be a link or not be there.
    pub under: String,
    pub suffixes: Vec<String>,
    /// The most files and folders that the whole export may then hold.
    pub most: usize,
}

/// Where an export holds what was gathered.
pub const GATHERED: &str = "gathered";

/// A scratch of `bytes` was full when at some look less than this was left of it: of 16 GiB, 16 MiB on Linux and 48 MiB on a Mac.
/// It is not nothing at all, since the init looks from time to time. A Mac's disk besides refuses every write while it still shows
/// room: 1.8 MiB of 64 MiB, 21 MiB of 1 GiB, and 32.1 MiB of 4 GiB and of 16 GiB, as measured on macOS 27.2 with disks like the
/// sandbox's. The curve between those sizes is ours, not a documented one, with room for a refused write of 1 MiB.
/// The init looks again before what was left can have been written, so it sees a scratch that is full for a moment only, unless the
/// computer is so busy that the look itself comes late; of one below 11 GiB, it may miss a moment of less than 100 us. Linux refuses one thing with room left: to reserve (fallocate) more for a file than
/// the whole scratch holds. That ends as the failure that came of it.
pub(crate) fn full_below(bytes: Option<i64>, mac: bool) -> u64 {
    let bytes = bytes.map_or(AS_THE_DISK, |n| n as u64);
    bytes / 1024 + if mac { (bytes / 16).min(32 << 20) } else { 0 }
}

/// The size of the bounded scratch that one without a bound is judged like, however large the disk is.
const AS_THE_DISK: u64 = 16 << 30;

/// A failure tells the room that was left when it was less than one part in this many, so that one near the bound can be judged.
const NEAR: u64 = 10;

/// What the detail `limit` of a failure names when the scratch was full.
pub const SCRATCH: &str = "scratch";

/// The file of an export that says how many bytes each folder of [`Spec::sizes`] holds, by its name.
pub const SIZES: &str = "sizes.json";

/// What the sandbox's init starts each line with that it says of its own failure.
pub const INIT_SAID: &str = "rack sandbox: ";

/// How a sandboxed command ended.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct RunResult {
    /// The command's status, or 128 plus the signal that ended it.
    pub exit_code: i32,
    /// The watchdog ended it: its time ran out, it was cancelled, or it wrote past its output
    /// limit.
    pub timed_out: bool,
    pub cancelled: bool,
    pub output_exceeded: bool,
    /// The limit that it was found over, where rack watches what the system does not limit: the
    /// watchdog ended it.
    pub over: Option<Over>,
    /// The fewest bytes that were free in the scratch at any look of the init's, from before the input was staged until the
    /// command ended, when the spec asked to watch it and the init lived to tell.
    pub least_room: Option<u64>,
    /// What the cgroup's limits refused.
    pub oom_kills: i64,
    pub pids_denied: i64,
    /// The most that the scratch was seen to hold, in bytes, where it is held in memory: on Linux, when it has a bound.
    pub scratch_held: Option<i64>,
    /// The sandbox's init failed, and not the command, whatever that ended with: it could not stage what the command reads, or not export what
    /// it left. The last line of stderr that starts with [`INIT_SAID`] says why. It is known where something was to be exported.
    pub init_failed: bool,
    /// The host's folder on whose disk the scratch lay, when it had no bound.
    pub scratch_disk: Option<PathBuf>,
    /// The command started, when the spec asked to announce it: its exit status is then its own,
    /// not the sandbox's.
    pub started: bool,
    pub duration: Duration,
}

/// A limit that rack watches on a Mac, and Linux holds.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Over {
    Memory,
    Processes,
}

/// Why a command that was ended decides nothing, after what ended it.
const UNDECIDED: &str = "so it did not finish, and that decides nothing about the code or its proofs";

/// How a command ended that gave no answer of its own, by its status: 128 plus the signal that ended it, or what a shell says of
/// one that it could not start. `None` for a status that the command chose.
pub(crate) fn no_answer(status: i32) -> Option<String> {
    match status {
        126 | 127 => Some(format!("could not be started (status {status})")),
        129..=192 => Some(format!("was ended by {}", signal_name(status - 128))),
        _ => None,
    }
}

fn signal_name(signal: i32) -> String {
    let named = [
        (libc::SIGHUP, "SIGHUP"), (libc::SIGINT, "SIGINT"), (libc::SIGQUIT, "SIGQUIT"), (libc::SIGILL, "SIGILL"), (libc::SIGTRAP, "SIGTRAP"),
        (libc::SIGABRT, "SIGABRT"), (libc::SIGBUS, "SIGBUS"), (libc::SIGFPE, "SIGFPE"), (libc::SIGKILL, "SIGKILL"), (libc::SIGSEGV, "SIGSEGV"),
        (libc::SIGPIPE, "SIGPIPE"), (libc::SIGALRM, "SIGALRM"), (libc::SIGTERM, "SIGTERM"), (libc::SIGXCPU, "SIGXCPU"), (libc::SIGXFSZ, "SIGXFSZ"), (libc::SIGSYS, "SIGSYS"),
    ];
    named.iter().find(|(n, _)| *n == signal).map_or_else(|| format!("signal {signal}"), |(_, name)| name.to_string())
}

/// The failure of what ended without an answer, as `how` says. `status` is its own, when it is known.
pub fn unfinished(how: &str, status: Option<i32>) -> Error {
    let e = Error::new(Code::Unfinished, format!("{how}, {UNDECIDED}"));
    let Some(signal) = status.filter(|s| (129..=192).contains(s)).map(|s| s - 128) else { return e.hint("run the command again") };
    let crashed = [libc::SIGILL, libc::SIGTRAP, libc::SIGABRT, libc::SIGBUS, libc::SIGFPE, libc::SIGSEGV, libc::SIGSYS].contains(&signal);
    let hint = if crashed {
        "it crashed: run the command again, and if it ends so each time, report it with the log"
    } else {
        "rack did not end it: something else on this computer did, such as a guard against full memory. Run the command again, with more memory free"
    };
    e.hint(hint).with("signal", signal_name(signal))
}

impl RunResult {
    /// The failure of `what`, when it filled its scratch: whatever a step said then may have come of that, and decides nothing.
    /// The room that was left decides, and no words do: Bazel keeps what a step says in the scratch, so a full one loses
    /// it, and a program may say of itself that a disk is full. A command that passed did not need more room.
    /// A failure that has another cause, in a run that came so near to its bound, is told as this one too: with more room it shows.
    pub fn scratch_filled(&self, what: &str, limits: &Limits, said: &str) -> Option<Error> {
        let full = self.least_room.is_some_and(|room| room < full_below(limits.scratch_bytes, cfg!(target_os = "macos")));
        (self.exit_code != 0 && full).then(|| {
            let (full, hint) = match limits.scratch_bytes {
                Some(bytes) => (
                    format!("filled its scratch space of {} GiB", bytes as f64 / (1u64 << 30) as f64),
                    "prove less at once: with `--member NAME`, first those members of the workspace that others use, whose proofs a later build takes. Look too for a test that writes large files",
                ),
                None => {
                    let at = self.scratch_disk.as_ref().map(|dir| format!(", {},", dir.display())).unwrap_or_default();
                    (format!("had no room left for its files: the disk that holds rack's folder for them{at} is full"), "free some room on that disk, and run the command again. Look too for a test that writes without end")
                }
            };
            let e = Error::new(Code::Unfinished, format!("{what} {full}, {UNDECIDED}. It may have failed for a reason of its own too, which a run with room to spare shows"));
            self.near_full(e, limits)
                .hint(hint)
                .with("limit", SCRATCH)
                .with("diagnostics", crate::report::plain(&crate::bazel::last_lines(said, 20)))
        })
    }

    /// The failure of `what`, when a signal ended it or it could not start, with the end of all that it `said`.
    pub fn without_answer(&self, what: &str, said: &str) -> Option<Error> {
        let how = no_answer(self.exit_code)?;
        Some(unfinished(&format!("{what} {how}"), Some(self.exit_code)).with("diagnostics", crate::report::plain(&crate::bazel::last_lines(said, 20))))
    }

    /// The failure of `what`, which ran within `limits`, when the watchdog ended it.
    pub fn watchdog_ended(&self, what: &str, limits: &Limits) -> Option<Error> {
        let why = self.ended()?;
        let why = limits.timeout.filter(|_| self.timed_out).map_or_else(|| why.to_string(), |most| format!("it ran past rack's limit of {}", in_words(most)));
        Some(Error::new(Code::Unfinished, format!("{what} was ended: {why}, {UNDECIDED}")))
    }

    /// A failure with the bytes that were left in the scratch, when they were few.
    pub(crate) fn near_full(&self, e: Error, limits: &Limits) -> Error {
        match self.least_room.filter(|room| *room < limits.scratch_bytes.map_or(AS_THE_DISK, |n| n as u64) / NEAR) {
            Some(room) => e.with("scratchLeft", room as i64),
            None => e,
        }
    }

    /// The failure of `what`, when its scratch or a limit of its cgroup stopped it: what a compiler or a prover said
    /// then came of that, such as a step that could not start a thread, and decides nothing. A command
    /// that got by with fewer processes than it asked for did not fail. The end of all that it `said`
    /// goes with it, which may show what started too many. `jobs` is how many CPUs it ran on.
    pub fn limit_reached(&self, what: &str, limits: &Limits, jobs: i32, said: &str) -> Option<Error> {
        // First, since a process may be refused in a run that gets by without it.
        if let Some(e) = self.scratch_filled(what, limits, said) {
            return Some(e);
        }
        let said = || crate::report::plain(&crate::bazel::last_lines(said, 20));
        if self.exit_code != 0 && self.pids_denied > 0 {
            let most = limits.pids.map(|most| format!(" of {most}")).unwrap_or_default();
            let e = Error::new(Code::Unfinished, format!("{what} reached rack's limit{most} processes and threads, {UNDECIDED}"));
            let e = match fewer(jobs) {
                Some(cpus) => e.hint(format!("run it on fewer CPUs, which starts fewer at once: put `taskset -c {cpus}` before the command")),
                None => e,
            };
            return Some(e.with("diagnostics", said()));
        }
        if self.oom_kills > 0 {
            // The kernel counts here what it ends for want of the machine's memory too.
            let scratch = self.scratch_held.map(|held| format!(". The files that it wrote are kept in memory until it ends, and took up to {} GiB", gib(held))).unwrap_or_default();
            let e = Error::new(Code::Unfinished, format!("{what} ran out of memory, {UNDECIDED}: the kernel ended one of its processes. {}{scratch}", limits.memory_said()));
            let fewer = fewer(jobs).map(|cpus| format!(", or run it on fewer CPUs, which takes less: put `taskset -c {cpus}` before the command")).unwrap_or_default();
            return Some(e.hint(format!("close what else uses memory, another rack among them{fewer}")).with("diagnostics", said()));
        }
        None
    }

    /// Why the watchdog ended the sandbox, or `None` when it ended itself.
    pub fn ended(&self) -> Option<&'static str> {
        if self.timed_out {
            Some("it ran past its time limit")
        } else if self.cancelled {
            Some("it was cancelled")
        } else if self.output_exceeded {
            Some("it wrote more output than its limit")
        } else {
            self.over.map(|over| match over {
                Over::Memory => "it used more memory than its limit",
                Over::Processes => "it had more processes and threads than its limit",
            })
        }
    }
}

/// A time limit, in whole hours where it is some.
fn in_words(time: Duration) -> String {
    match time.as_secs() {
        3600 => "1 hour".into(),
        s if s >= 3600 && s % 3600 == 0 => format!("{} hours", s / 3600),
        s => format!("{s} seconds"),
    }
}

/// Fewer CPUs than `jobs`, as taskset lists them: four, or half of so few; none when there is only one.
fn fewer(jobs: i32) -> Option<String> {
    match if jobs > 4 { 4 } else { jobs / 2 } {
        ..=0 => None,
        1 => Some("0".into()),
        n => Some(format!("0-{}", n - 1)),
    }
}

/// A path inside the sandbox as a specification names it, from how the command names it: without the
/// root it lies under on a Mac ([`Confine::root`]).
pub fn without_root(path: &str) -> &str {
    #[cfg(target_os = "macos")]
    if let Some(rest) = crate::slot::strip(path) {
        return rest;
    }
    path
}

/// A link at a clean relative path to a clean absolute one.
pub(crate) fn valid_link(rel: &str, target: &str) -> bool {
    let clean = |p: &str| p.split('/').skip(usize::from(p.starts_with('/'))).all(|s| !s.is_empty() && s != "." && s != "..");
    !rel.is_empty() && !rel.starts_with('/') && clean(rel) && !rel.starts_with("..") && target.starts_with('/') && (target == "/" || clean(target))
}

/// The links of an exported [`Tree`], by path in it: where each leads inside the sandbox, a clean
/// path under /toolchain or the workspace.
pub fn read_links(export_dir: &Path, tree: &str) -> Result<BTreeMap<String, String>> {
    let file = export_dir.join("links").join(format!("{tree}.json"));
    let bad = |why: String| Error::new(Code::Integrity, format!("the links the sandbox exported for {tree} are unusable: {why}"));
    let data = fs::read(&file).map_err(|e| Error::wrap(Code::Io, e, format!("cannot read {}", file.display())))?;
    let links: BTreeMap<String, String> = serde_json::from_slice(&data).map_err(|e| bad(e.to_string()))?;
    for (at, to) in &links {
        let known = [TOOLCHAIN_PATH, WORKSPACE_PATH].iter().any(|root| to.starts_with(&format!("{root}/")));
        if !known || !valid_link(at, to) {
            return Err(bad(format!("{at:?} to {to:?}")));
        }
    }
    Ok(links)
}

#[cfg(test)]
mod tests {
    use super::*;

    const REFERENCE: &str = include_str!("../../../docs/reference/cli.md");
    const REGISTRY: &str = include_str!("../../../docs/reference/registry.md");
    const TROUBLE: &str = include_str!("../../../docs/how-to/troubleshoot.md");

    /// The registry's limits are on its own page, as rack holds to them, and no page gives a person's build one of them.
    #[test]
    fn the_documentation_gives_the_registrys_limits() {
        let l = REGISTRY_LIMITS;
        let whole = |bytes: Option<i64>| bytes.unwrap() >> 30;
        let (cpus, pids, output) = (l.cpus.unwrap(), l.pids.unwrap(), l.output_bytes.unwrap() >> 20);
        for says in [
            format!("| Time | {} hours |", l.timeout.unwrap().as_secs() / 3600),
            format!("| Memory | {} GiB |", whole(l.memory_bytes)),
            format!("| Processors | {cpus} |"),
            format!("| Processes and threads | {pids} at once |"),
            format!("| Files that it writes | {} GiB in all, {} GiB in one |", whole(l.scratch_bytes), whole(l.file_bytes)),
            format!("| Output | {output} MiB |"),
            format!("| One test | {} seconds |", l.test_time.unwrap().as_secs()),
        ] {
            assert!(REGISTRY.contains(&says), "{says}");
        }
        for page in [REFERENCE, TROUBLE, include_str!("../../../docs/reference/release.md"), include_str!("../../../docs/how-to/install-rack.md"), include_str!("../../../docs/how-to/use-a-workspace.md")] {
            for gone in [format!("{} GiB of memory", whole(l.memory_bytes)), format!("{pids} processes"), format!("{} hours a build", l.timeout.unwrap().as_secs() / 3600), "seconds a run".into(), format!("{} GiB of scratch", whole(l.scratch_bytes)), "kept in memory until".into()] {
                assert!(!page.contains(&gone), "{gone}");
            }
        }
    }

    /// The reference gives what holds a build on a person's computer: what the computer has.
    #[test]
    fn the_documentation_gives_what_the_computer_bounds() {
        let on = |gib: u64| NO_LIMITS.within(gib << 30, None);
        for says in [
            format!("the computer's memory less {} GiB, or the limit of the cgroup that rack runs in, such as a container's, less {} MiB", gib(LEFT_TO_THE_MACHINE), LEFT_TO_RACK >> 20),
            format!("less than {} GiB for the sandbox, as on a computer with less than {} GiB, nothing is run", gib(LEAST_MEMORY), gib(LEAST_MEMORY + LEFT_TO_THE_MACHINE)),
            format!("1,{:03} for each GiB of that memory", PIDS_PER_GIB - 1000),
            format!("twice the computer's memory, and {} GiB at the least", gib(MAC_AT_LEAST)),
        ] {
            assert!(REFERENCE.contains(&says), "{says}");
        }
        assert_eq!((on(8).pids, on(16).pids, on(8192).pids), (Some(7 << 10), Some(15 << 10), Some(MOST_PIDS)));
        assert_eq!(on(16), Limits { memory_bytes: Some(15 << 30), memory_by: MemoryBy::Machine, pids: Some(15 << 10), ..NO_LIMITS });
    }

    /// A build that ran out of memory says how much of it the scratch took, where that is memory, and names fewer
    /// CPUs than it ran on.
    #[test]
    fn a_build_out_of_memory_names_what_its_scratch_took() {
        let said = |scratch_held, jobs| {
            let ran = RunResult { exit_code: 1, oom_kills: 1, scratch_held, ..RunResult::default() };
            let e = ran.limit_reached("bazel test", &REGISTRY_LIMITS, jobs, "").unwrap();
            (e.to_string(), e.hinted().unwrap().to_string())
        };
        let (message, hint) = said(Some(5681 << 20), 12);
        assert!(message.ends_with("Its limit is 32 GiB, the most that the registry gives a build, and other programs may have left it less. The files that it wrote are kept in memory until it ends, and took up to 5.5 GiB"), "{message}");
        assert!(hint.contains("`taskset -c 0-3`"), "{hint}");
        for (jobs, cpus) in [(5, "0-3"), (4, "0-1"), (3, "0"), (2, "0")] {
            assert!(said(None, jobs).1.contains(&format!("`taskset -c {cpus}`")), "{jobs}");
        }
        let (message, hint) = said(None, 1);
        assert!(!message.contains("kept in memory") && !hint.contains("taskset"), "{message} {hint}");
    }

    /// Where the scratch has no bound, a build that found no room is told that the disk is full, and which, and never that its scratch is: more
    /// room is the remedy, and no larger bound.
    #[test]
    fn a_full_disk_is_named() {
        let none = Limits { scratch_bytes: None, ..REGISTRY_LIMITS };
        let ran = |least| RunResult { exit_code: 1, least_room: Some(least), scratch_disk: Some("/home/u/.cache/rattlerack/scratch".into()), ..RunResult::default() };
        let e = ran(1 << 20).limit_reached("bazel build", &none, 4, "").unwrap();
        assert!(e.code == Code::Unfinished && e.message.starts_with("bazel build had no room left for its files: the disk that holds rack's folder for them, /home/u/.cache/rattlerack/scratch, is full, so it did not finish, and that decides nothing"), "{e}");
        assert!(e.hinted().unwrap().starts_with("free some room on that disk") && e.details["scratchLeft"].to_string() == (1 << 20).to_string(), "{e:?}");
        assert!(ran(1 << 30).limit_reached("bazel build", &none, 4, "").is_none());
    }

    /// A build that ran out of memory is told which bound held, and one that would have next to none is refused, by the
    /// same name, before anything is run.
    #[test]
    fn the_bound_that_held_is_named() {
        const GIB: u64 = 1 << 30;
        let said = |machine, cap| {
            let ran = RunResult { exit_code: 1, oom_kills: 1, ..RunResult::default() };
            ran.limit_reached("bazel build", &REGISTRY_LIMITS.within(machine, cap), 1, "").unwrap().to_string()
        };
        for (machine, cap, says) in [
            (64 * GIB, None, "Its limit is 32 GiB, the most that the registry gives a build,"),
            (12 * GIB, Some(64 * GIB), "Its limit is 11 GiB, this machine's memory less the 1 GiB that rack leaves to the rest,"),
            (64 * GIB, Some(10 * GIB), "Its limit is 9.8 GiB, what the cgroup that rack runs in may have, less a little for rack itself,"),
        ] {
            let message = said(machine, cap);
            assert!(message.contains(says), "{message}");
        }
        for (machine, cap, says) in [
            (3 * GIB, None, "this machine has 3 GiB of memory for rack, and nothing is run confined with less than 3.5 GiB"),
            (64 * GIB, Some(2 * GIB), "the cgroup that rack runs in has 2 GiB of memory for rack, and nothing is run confined with less than 2.8 GiB"),
            (64 * GIB, Some(0), "the cgroup that rack runs in has 0 GiB"),
        ] {
            let e = REGISTRY_LIMITS.within(machine, cap).validate().unwrap_err();
            assert!(e.code == Code::UnsupportedHost && e.to_string().contains(says), "{e}");
        }
        for (machine, cap) in [(7 * GIB / 2, None), (64 * GIB, Some(11 * GIB / 4))] {
            let least = REGISTRY_LIMITS.within(machine, cap);
            assert!(least.validate().is_ok() && least.scratch_bytes == Some(512 << 20), "{least:?}");
        }
    }

    /// The failure says how long the run could take, and one that ended for something else says that.
    #[test]
    fn a_run_past_its_time_names_the_limit() {
        let minute = Limits { timeout: Some(Duration::from_secs(60)), ..NO_LIMITS };
        let ended = |timed_out, limits| RunResult { exit_code: 137, timed_out, output_exceeded: !timed_out, ..Default::default() }.watchdog_ended("bazel test", limits).unwrap().to_string();
        assert!(ended(true, &REGISTRY_LIMITS).contains("bazel test was ended: it ran past rack's limit of 4 hours, "), "{}", ended(true, &REGISTRY_LIMITS));
        assert!(ended(true, &minute).contains("it ran past rack's limit of 60 seconds, "));
        assert!(ended(false, &REGISTRY_LIMITS).contains("bazel test was ended: it wrote more output than its limit, "));
        assert!(RunResult::default().watchdog_ended("bazel test", &REGISTRY_LIMITS).is_none());
    }
}
