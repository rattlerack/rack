//! The sandbox (specification S05, F17): bubblewrap with user, mount, PID, IPC, UTS, cgroup and
//! network namespaces, a per-operation delegated cgroup v2 with memory, process and CPU limits,
//! a bounded tmpfs for every writable path, no inherited environment, home, secrets or host
//! sockets, and a watchdog that ends the sandbox's every process.

use std::collections::BTreeMap;
use std::ffi::{OsStr, OsString};
use std::fs::{self, File};
use std::io::{self, Read, Seek, SeekFrom, Write};
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd, RawFd};
use std::os::unix::fs::PermissionsExt;
use std::os::unix::process::{CommandExt, ExitStatusExt};
use std::path::{Path, PathBuf};
use std::process::{Command, ExitStatus, Stdio};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use rack_failure::{Code, Error, Result};
use rack_transport::{Cancel, Running};
use serde::{Deserialize, Serialize};

use crate::cgroup::{Cgroups, Op, delegated};

/// Bounds one sandboxed operation (S05, N10).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Limits {
    /// memory.max: the sandbox's memory, its tmpfs included.
    pub memory_bytes: i64,
    /// pids.max: the most processes and threads at once.
    pub pids: i64,
    /// cpu.max's quota, in whole CPUs.
    pub cpus: i32,
    /// Bounds the tmpfs that holds every writable path.
    pub scratch_bytes: i64,
    /// RLIMIT_FSIZE: the largest file a process may write.
    pub file_bytes: i64,
    /// Bounds what the sandbox writes to stdout and stderr together; past it, the sandbox is
    /// ended.
    pub output_bytes: i64,
    /// Bounds the operation's wall time.
    pub timeout: Duration,
}

/// A build's or a test's limits: 24 GiB of memory, 256 processes, 12 CPUs, a 10 GiB scratch
/// tmpfs and 30 minutes (N10).
pub const BUILD_LIMITS: Limits = Limits {
    memory_bytes: 24 << 30,
    pids: 256,
    cpus: 12,
    scratch_bytes: 10 << 30,
    file_bytes: 10 << 30,
    output_bytes: 64 << 20,
    timeout: Duration::from_secs(30 * 60),
};

/// A program run's limits: the same bounds, for 60 seconds (N10).
pub const RUN_LIMITS: Limits = Limits { timeout: Duration::from_secs(60), ..BUILD_LIMITS };

impl Limits {
    fn validate(&self) -> Result<()> {
        if self.memory_bytes <= 0 || self.pids <= 0 || self.cpus <= 0 || self.scratch_bytes <= 0 || self.file_bytes <= 0 || self.output_bytes <= 0 || self.timeout.is_zero() {
            return Err(Error::new(Code::Internal, format!("sandbox limits must all be positive: {self:?}")));
        }
        Ok(())
    }
}

// Paths inside the sandbox. They are fixed, so that builds are reproducible wherever the toolchain
// and the project lie on the host (S05).
pub const TOOLCHAIN_PATH: &str = "/toolchain";
pub const INPUT_PATH: &str = "/input";
pub const CAS_PATH: &str = "/cas";
pub const GIVEN_PATH: &str = "/given";
pub const SCRATCH_PATH: &str = "/scratch";
pub const WORKSPACE_PATH: &str = "/scratch/workspace";
pub const HOME_PATH: &str = "/scratch/home";
pub const TEMP_PATH: &str = "/scratch/tmp";
pub(crate) const INIT_PATH: &str = "/rack/init";

/// The argument with which rack's executable runs as the sandbox's init. It is not a command for
/// people.
pub const INIT_COMMAND: &str = "__rack-sandbox-init";

/// The folders, as PATH names them, where a sandboxed command finds the host's programs.
pub const PROGRAMS_PATH: &str = "/usr/bin:/bin";

/// The host name inside the sandbox.
pub(crate) const SANDBOX_HOSTNAME: &str = "rack-sandbox";

/// What the init writes on the export descriptor, when asked to announce, once the command has
/// started.
pub(crate) const STARTED_BYTE: u8 = b'S';

/// Runs commands confined.
#[derive(Debug, Clone)]
pub struct Sandbox {
    /// The bubblewrap executable.
    pub bwrap: PathBuf,
    /// rack's own executable, which runs inside as the init.
    pub self_exe: PathBuf,
    /// The delegated subtree that holds each operation's cgroup.
    pub cgroups: Arc<Cgroups>,
}

/// Finds a program on a PATH, as Go's exec.LookPath does: the first executable regular file of
/// that name in the PATH's folders.
pub fn look_path(name: &str, path: &OsStr) -> Option<PathBuf> {
    std::env::split_paths(path).filter(|d| !d.as_os_str().is_empty()).map(|d| d.join(name)).find(|p| fs::metadata(p).is_ok_and(|m| m.is_file() && m.permissions().mode() & 0o111 != 0))
}

/// Finds bubblewrap on `path`, failing closed with UNSUPPORTED_HOST when it is missing.
pub fn find_bwrap(path: &OsStr) -> Result<PathBuf> {
    look_path("bwrap", path).ok_or_else(|| Error::new(Code::UnsupportedHost, "bubblewrap (bwrap) is not installed: install the bubblewrap package").with("check", "bubblewrap"))
}

impl Sandbox {
    /// Finds bubblewrap on PATH and rack's delegated cgroups, and fails closed with
    /// UNSUPPORTED_HOST when either is missing.
    pub fn new() -> Result<Sandbox> {
        let bwrap = find_bwrap(&std::env::var_os("PATH").unwrap_or_default())?;
        let self_exe = std::env::current_exe().map_err(|e| Error::wrap(Code::Internal, e, "cannot find rack's own executable"))?;
        let cgroups = delegated()?;
        Ok(Sandbox { bwrap, self_exe, cgroups })
    }
}

/// What confines a command: [`Sandbox`], or, in rack's own tests, what stands in for it.
pub trait Confine: Send + Sync {
    /// Runs `spec`'s command confined and returns how it ended. An error means that the confinement
    /// itself could not be made or cleaned up, never that the command failed.
    fn run(&self, cancel: &Cancel, spec: &Spec) -> Result<RunResult>;
}

impl Confine for Sandbox {
    fn run(&self, cancel: &Cancel, spec: &Spec) -> Result<RunResult> {
        self.run_as(cancel, spec, false)
    }
}

/// A sandbox under way, as signals of the terminal reach it.
struct Under {
    /// The operation's cgroup.
    dir: PathBuf,
    /// bubblewrap, which ends the sandbox when it ends.
    bwrap: libc::pid_t,
    /// Whether its command is the user's own program, and has started.
    program: bool,
    started: Arc<AtomicBool>,
    /// Since when it is frozen, and how long it was before that.
    frozen: Mutex<(Option<Instant>, Duration)>,
}

impl Under {
    fn frozen(&self) -> std::sync::MutexGuard<'_, (Option<Instant>, Duration)> {
        self.frozen.lock().expect("a freeze never panics")
    }
}

impl Running for Under {
    /// A terminal interrupts every process of the job in its foreground, and the program's are not
    /// of rack's job: rack passes it on to each. The init and bubblewrap's own ignore it.
    fn interrupt(&self) -> bool {
        if !self.program || !self.started.load(Ordering::SeqCst) {
            return false;
        }
        let procs = fs::read_to_string(self.dir.join("cgroup.procs")).unwrap_or_default();
        for pid in procs.lines().filter_map(|l| l.parse::<libc::pid_t>().ok()).filter(|p| *p > 0 && *p != self.bwrap) {
            // SAFETY: sending a signal has no memory effects here; the process is of this sandbox's cgroup.
            unsafe { libc::kill(pid, libc::SIGINT) };
        }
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
            let _ = fs::write(self.dir.join("cgroup.freeze"), if frozen { "1" } else { "0" });
        }
    }
}

/// Where a sandboxed command's output goes.
pub type Sink = Arc<Mutex<dyn Write + Send>>;

/// One sandboxed command.
#[derive(Clone, Default)]
pub struct Spec {
    /// Host folders bound read-only at /toolchain, /input and /cas; each may be absent. Input is copied
    /// into /scratch/workspace, where the command starts and may write.
    pub toolchain: Option<PathBuf>,
    pub input: Option<PathBuf>,
    pub cas: Option<PathBuf>,
    /// More host folders, by name, each bound read-only at /given/NAME.
    pub given: BTreeMap<String, PathBuf>,
    /// Folders of regular files the init copies into the scratch, where the command may write:
    /// by path under /scratch, the absolute path inside the sandbox that each is copied from.
    pub copies: BTreeMap<String, String>,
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
    /// Receives results under results/, logs under logs/, a folder's files under trees/PATH with its
    /// links in links/PATH.json, and what was gathered under gathered/; it must not exist. `None` when nothing is exported.
    pub export_dir: Option<PathBuf>,
    /// Receive the command's output, bounded by `limits.output_bytes` together.
    pub stdout: Option<Sink>,
    pub stderr: Option<Sink>,
    pub limits: Limits,
    /// Links the init makes in the workspace after staging the input, by path relative to it, to
    /// absolute paths inside the sandbox, such as the project's .rack/toolchain to /toolchain.
    pub links: BTreeMap<String, String>,
    /// Asks the init to say when the command has started, which [`RunResult::started`] reports;
    /// it cannot be set with `export_dir`.
    pub announce: bool,
}

impl Spec {
    /// The host folders it binds, each with the path it has inside. Each must be an absolute folder: whoever
    /// takes a path from a person reads it against the current folder first.
    pub fn folders(&self) -> Result<Vec<(&Path, String)>> {
        let own = [(&self.toolchain, TOOLCHAIN_PATH), (&self.input, INPUT_PATH), (&self.cas, CAS_PATH)];
        let own = own.into_iter().filter_map(|(host, inside)| Some((host.as_deref()?, inside.to_string())));
        let given = self.given.iter().map(|(name, host)| (host.as_path(), format!("{GIVEN_PATH}/{name}")));
        let folders: Vec<_> = own.chain(given).collect();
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

/// The folders under one whose names end with a suffix, each exported whenever the command ends by
/// itself, by its path there. No link is followed, and such a folder holds only regular files.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Gather {
    /// The path under /scratch of the folder to look in, which may be a link or not be there.
    pub under: String,
    pub suffix: String,
}

/// Where an export holds what was gathered.
pub const GATHERED: &str = "gathered";

/// The most files and folders one export may hold.
pub(crate) const MAX_EXPORTED: usize = 16384;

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
    /// What the cgroup's limits refused.
    pub oom_kills: i64,
    pub pids_denied: i64,
    /// The command started, when the spec asked to announce it: its exit status is then its own,
    /// not the sandbox's.
    pub started: bool,
    pub duration: Duration,
}

impl RunResult {
    /// Why the watchdog ended the sandbox, or `None` when it ended itself.
    pub fn ended(&self) -> Option<&'static str> {
        if self.timed_out {
            Some("it ran past its time limit")
        } else if self.cancelled {
            Some("it was cancelled")
        } else if self.output_exceeded {
            Some("it wrote more output than its limit")
        } else {
            None
        }
    }
}

/// `^[A-Z_][A-Z0-9_]{0,63}$`.
fn env_name(s: &str) -> bool {
    let b = s.as_bytes();
    !b.is_empty() && b.len() <= 64 && (b[0].is_ascii_uppercase() || b[0] == b'_') && b[1..].iter().all(|c| c.is_ascii_uppercase() || c.is_ascii_digit() || *c == b'_')
}

/// The whole environment of a sandbox: nothing is inherited.
fn base_env() -> BTreeMap<String, String> {
    [
        ("PATH", PROGRAMS_PATH),
        ("HOME", HOME_PATH),
        ("TMPDIR", TEMP_PATH),
        ("USER", "rack"),
        ("LOGNAME", "rack"),
        ("SHELL", "/bin/sh"),
        ("LANG", "C.UTF-8"),
        ("LC_ALL", "C.UTF-8"),
        ("TERM", "dumb"),
        ("DBUS_SESSION_BUS_ADDRESS", "disabled:"),
    ]
    .into_iter()
    .map(|(k, v)| (k.to_string(), v.to_string()))
    .collect()
}

/// What the init reads from its argument.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub(crate) struct InitConfig {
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
    #[serde(rename = "fileBytes", default)]
    pub file_bytes: i64,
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
}

/// The host's read-only system folders the sandbox sees: the C toolchain and system libraries
/// (S05), with the merged-/usr links.
const HOST_ROOTS: [&str; 7] = ["/usr", "/bin", "/sbin", "/lib", "/lib32", "/lib64", "/libx32"];

/// The host files under /etc that the toolchain reads.
const HOST_ETC: [&str; 4] = ["/etc/ld.so.cache", "/etc/ld.so.conf", "/etc/ld.so.conf.d", "/etc/alternatives"];

/// The descriptors bubblewrap and the init are given: the export stream, then the data of
/// /etc/passwd, /etc/group and the seccomp filter.
const EXPORT_FD: RawFd = 3;
const PASSWD_FD: RawFd = 4;
const GROUP_FD: RawFd = 5;
const SECCOMP_FD: RawFd = 6;

/// A clean path relative to /scratch, without '..'.
pub(crate) fn check_scratch_path(p: &str) -> std::result::Result<(), String> {
    let clean = !p.is_empty() && !p.starts_with('/') && p != "." && p != ".." && !p.starts_with("../") && p.split('/').all(|s| !s.is_empty() && s != "." && s != "..");
    if clean { Ok(()) } else { Err(format!("{p:?} is not a clean path under {SCRATCH_PATH}")) }
}

/// A link at a clean relative path to a clean absolute one.
pub(crate) fn valid_link(rel: &str, target: &str) -> bool {
    let clean = |p: &str| p.split('/').skip(usize::from(p.starts_with('/'))).all(|s| !s.is_empty() && s != "." && s != "..");
    !rel.is_empty() && !rel.starts_with('/') && clean(rel) && !rel.starts_with("..") && target.starts_with('/') && (target == "/" || clean(target))
}

impl Sandbox {
    fn args(&self, spec: &Spec, limits: &Limits, cfg: &str) -> Result<Vec<OsString>> {
        let mut a: Vec<OsString> = [
            "--unshare-user",
            "--unshare-ipc",
            "--unshare-pid",
            "--unshare-net",
            "--unshare-uts",
            "--unshare-cgroup",
            "--die-with-parent",
            "--new-session",
            // Run by root, bubblewrap keeps every capability unless told to drop them.
            "--cap-drop",
            "ALL",
            "--hostname",
            SANDBOX_HOSTNAME,
        ]
        .iter()
        .map(OsString::from)
        .collect();
        let mut push = |items: &[&OsStr]| a.extend(items.iter().map(|s| s.to_os_string()));
        for root in HOST_ROOTS {
            match fs::symlink_metadata(root) {
                Err(e) if e.kind() == io::ErrorKind::NotFound => continue,
                Err(e) => return Err(Error::wrap(Code::Io, e, format!("cannot inspect {root}"))),
                Ok(info) if info.file_type().is_symlink() => {
                    let target = fs::read_link(root).map_err(|e| Error::wrap(Code::Io, e, format!("cannot read {root}")))?;
                    push(&["--symlink".as_ref(), target.as_os_str(), root.as_ref()]);
                }
                Ok(info) if info.is_dir() => push(&["--ro-bind".as_ref(), root.as_ref(), root.as_ref()]),
                Ok(_) => {}
            }
        }
        for path in HOST_ETC {
            if fs::symlink_metadata(path).is_ok() {
                push(&["--ro-bind".as_ref(), path.as_ref(), path.as_ref()]);
            }
        }
        let scratch = limits.scratch_bytes.to_string();
        let (passwd, group, seccomp) = (PASSWD_FD.to_string(), GROUP_FD.to_string(), SECCOMP_FD.to_string());
        for s in [
            &["--ro-bind-data", passwd.as_str(), "/etc/passwd"][..],
            &["--ro-bind-data", group.as_str(), "/etc/group"],
            // The command may make no user namespace of its own (seccomp.rs).
            &["--seccomp", seccomp.as_str()],
            &["--proc", "/proc"],
            &["--dev", "/dev"],
            &["--size", scratch.as_str(), "--tmpfs", SCRATCH_PATH],
            &["--dir", TEMP_PATH],
            &["--symlink", TEMP_PATH, "/tmp"],
            &["--symlink", WORKSPACE_PATH, "/workspace"],
        ] {
            push(&s.iter().map(|x| OsStr::new(*x)).collect::<Vec<_>>());
        }
        for (host, inside) in spec.folders()? {
            push(&["--ro-bind".as_ref(), host.as_os_str(), OsStr::new(&inside)]);
        }
        // Only the scratch tmpfs is writable: bubblewrap's own root is made read-only.
        push(&[
            "--ro-bind".as_ref(),
            self.self_exe.as_os_str(),
            INIT_PATH.as_ref(),
            "--remount-ro".as_ref(),
            "/".as_ref(),
            "--chdir".as_ref(),
            "/".as_ref(),
            "--".as_ref(),
            INIT_PATH.as_ref(),
            INIT_COMMAND.as_ref(),
            cfg.as_ref(),
        ]);
        Ok(a)
    }

    pub(crate) fn run_as(&self, cancel: &Cancel, spec: &Spec, probe: bool) -> Result<RunResult> {
        let limits = spec.limits;
        limits.validate()?;
        if spec.command.is_empty() && !probe {
            return Err(Error::new(Code::Internal, "a sandboxed command needs a program"));
        }
        let mut env = base_env();
        for (k, v) in &spec.env {
            if !env_name(k) {
                return Err(Error::new(Code::Internal, format!("{k:?} is not a sandbox variable name")));
            }
            if env.contains_key(k) {
                return Err(Error::new(Code::Internal, format!("the sandbox fixes {k}")));
            }
            env.insert(k.clone(), v.clone());
        }
        if spec.announce && spec.export_dir.is_some() {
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
        for p in spec.results.iter().chain(&spec.logs).chain(spec.trees.iter().map(|t| &t.path)).chain(spec.gather.iter().map(|g| &g.under)) {
            check_scratch_path(p).map_err(|e| Error::wrap(Code::Internal, io::Error::other(e), "bad export path"))?;
        }
        if let Some(dir) = &spec.export_dir
            && fs::symlink_metadata(dir).is_ok() {
                return Err(Error::new(Code::Io, format!("{} already exists", dir.display())));
            }
        let cfg = serde_json::to_string(&InitConfig {
            command: spec.command.clone(),
            env: env.clone(),
            results: spec.results.clone(),
            logs: spec.logs.clone(),
            trees: spec.trees.clone(),
            gather: spec.gather.clone(),
            file_bytes: limits.file_bytes,
            export: spec.export_dir.is_some(),
            probe,
            links: spec.links.clone(),
            copies: spec.copies.clone(),
            announce: spec.announce,
        })
        .map_err(|e| Error::wrap(Code::Internal, e, "cannot encode the sandbox's configuration"))?;
        let mut op = self.cgroups.new_op(&limits)?;
        let mut result = self.run_in(cancel, &op, spec, &limits, &cfg, &env);
        if let Ok(r) = &mut result {
            r.oom_kills = op.oom_kills();
            r.pids_denied = op.pids_denied();
        }
        op.remove()?;
        result
    }

    fn run_in(&self, cancel: &Cancel, op: &Op, spec: &Spec, limits: &Limits, cfg: &str, env: &BTreeMap<String, String>) -> Result<RunResult> {
        let pipe_err = |e: io::Error| Error::wrap(Code::Io, e, "cannot make a pipe");
        let (passwd, group) = passwd_for();
        let passwd_r = data_pipe(passwd.into_bytes()).map_err(pipe_err)?;
        let group_r = data_pipe(group.into_bytes()).map_err(pipe_err)?;
        let seccomp_r = data_pipe(crate::seccomp::user_namespace_filter()).map_err(pipe_err)?;
        let (export_r, export_w) = pipe().map_err(pipe_err)?;
        let args = self.args(spec, limits, cfg)?;

        // Each descriptor the child keeps is first raised above the ones it is moved to, so that
        // moving one never closes another.
        let high = |fd: &OwnedFd| -> io::Result<OwnedFd> {
            // SAFETY: fd is open; F_DUPFD_CLOEXEC returns a new descriptor or -1.
            let n = unsafe { libc::fcntl(fd.as_raw_fd(), libc::F_DUPFD_CLOEXEC, 10) };
            if n < 0 {
                return Err(io::Error::last_os_error());
            }
            // SAFETY: n is a descriptor this process now owns alone.
            Ok(unsafe { OwnedFd::from_raw_fd(n) })
        };
        let moves = [(high(&export_w), EXPORT_FD), (high(&passwd_r), PASSWD_FD), (high(&group_r), GROUP_FD), (high(&seccomp_r), SECCOMP_FD)];
        let mut kept = Vec::new();
        for (fd, to) in moves {
            kept.push((fd.map_err(pipe_err)?, to));
        }
        let raw: Vec<(RawFd, RawFd)> = kept.iter().map(|(fd, to)| (fd.as_raw_fd(), *to)).collect();
        let procs = op.procs.as_ref().map(|f| f.as_raw_fd()).ok_or_else(|| Error::new(Code::Internal, "the operation's cgroup is not open"))?;

        let mut cmd = Command::new(&self.bwrap);
        cmd.args(&args).env_clear().envs(env).current_dir("/").stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped());
        // SAFETY: the closure runs in the child between fork and exec, and calls only
        // async-signal-safe functions on memory the child owns.
        unsafe {
            cmd.pre_exec(move || {
                if libc::setpgid(0, 0) != 0 || libc::prctl(libc::PR_SET_PDEATHSIG, libc::SIGKILL as libc::c_ulong, 0, 0, 0) != 0 {
                    return Err(io::Error::last_os_error());
                }
                // Into the operation's cgroup before bubblewrap runs, so that its namespace's
                // root is that cgroup and every process it makes is bounded by it.
                let mut digits = [0u8; 20];
                let mut n = libc::getpid() as u64;
                let mut i = digits.len();
                loop {
                    i -= 1;
                    digits[i] = b'0' + (n % 10) as u8;
                    n /= 10;
                    if n == 0 {
                        break;
                    }
                }
                if libc::write(procs, digits[i..].as_ptr().cast(), digits.len() - i) < 0 {
                    return Err(io::Error::last_os_error());
                }
                for (from, to) in &raw {
                    if libc::dup2(*from, *to) < 0 {
                        return Err(io::Error::last_os_error());
                    }
                }
                Ok(())
            });
        }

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
        let scratch_limit = limits.scratch_bytes as u64;
        let mut export_reader = File::from(export_r);
        let export_thread = {
            let sink = export_file.as_ref().map(|(f, _)| f.try_clone()).transpose().map_err(|e| Error::wrap(Code::Io, e, "cannot write the sandbox's exported files"))?;
            let (announced, announce) = (announced.clone(), spec.announce);
            std::thread::spawn(move || -> io::Result<()> {
                match sink {
                    Some(mut f) => {
                        let n = io::copy(&mut (&mut export_reader).take(scratch_limit + 1), &mut f);
                        let _ = io::copy(&mut export_reader, &mut io::sink());
                        match n {
                            Ok(n) if n > scratch_limit => Err(io::Error::other(format!("the sandbox exported more than {scratch_limit} bytes"))),
                            Ok(_) => Ok(()),
                            Err(e) => Err(e),
                        }
                    }
                    None => {
                        let mut first = [0u8; 1];
                        if export_reader.read(&mut first).ok() == Some(1) && first[0] == STARTED_BYTE && announce {
                            announced.store(true, Ordering::SeqCst);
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
        drop(kept);
        drop(export_w);
        drop((passwd_r, group_r, seccomp_r));
        let mut child = match spawned {
            Ok(c) => c,
            Err(e) => {
                let _ = export_thread.join();
                return Err(Error::wrap(Code::UnsupportedHost, e, "cannot start bubblewrap").with("check", "sandbox"));
            }
        };
        let out = Arc::new(Bounded { limit: limits.output_bytes as u64, written: AtomicU64::new(0), exceeded: AtomicBool::new(false) });
        let pumps = [
            pump(child.stdout.take().expect("stdout is piped"), spec.stdout.clone(), out.clone()),
            pump(child.stderr.take().expect("stderr is piped"), spec.stderr.clone(), out.clone()),
        ];

        let mut result = RunResult::default();
        let pgid = child.id() as libc::pid_t;
        let kill = || {
            // SAFETY: killing a process group by its id has no memory-safety preconditions.
            unsafe { libc::kill(-pgid, libc::SIGKILL) };
            let _ = op.kill();
        };
        let under = Arc::new(Under { dir: op.dir.clone(), bwrap: pgid, program: spec.announce, started: announced.clone(), frozen: Mutex::default() });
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
                    kill();
                    let _ = child.wait();
                    return Err(Error::wrap(Code::Io, e, "cannot wait for the sandbox"));
                }
            }
            if !result.timed_out && ran().is_some_and(|t| t >= limits.timeout) {
                result.timed_out = true;
                kill();
            }
            if !cancel_seen && cancel.is_cancelled() {
                cancel_seen = true;
                if !result.timed_out {
                    result.cancelled = true;
                }
                kill();
            }
            if !exceeded_seen && out.exceeded.load(Ordering::SeqCst) {
                exceeded_seen = true;
                result.output_exceeded = true;
                kill();
            }
            std::thread::sleep(Duration::from_millis(10));
        };
        drop(known);
        result.duration = started.elapsed().saturating_sub(under.frozen().1);
        // Whatever the command left behind ends with it.
        let _ = op.kill();
        for p in pumps {
            let _ = p.join();
        }
        let export_result = export_thread.join().unwrap_or_else(|_| Err(io::Error::other("the export reader failed")));

        result.exit_code = match status.signal() {
            Some(sig) => 128 + sig,
            None => status.code().unwrap_or(128 + libc::SIGKILL),
        };
        result.started = announced.load(Ordering::SeqCst);
        if let (Some(dir), Some((mut f, _path))) = (&spec.export_dir, export_file)
            && result.ended().is_none() && status.signal().is_none() {
                export_result.map_err(|e| Error::wrap(Code::Io, e, "cannot read the sandbox's exported files"))?;
                f.seek(SeekFrom::Start(0)).map_err(|e| Error::wrap(Code::Io, e, "cannot read the sandbox's exported files"))?;
                let size = f.metadata().map_err(|e| Error::wrap(Code::Io, e, "cannot read the sandbox's exported files"))?.len();
                if size > 0 {
                    let limits = rack_transport::Limits { files: MAX_EXPORTED, bytes: scratch_limit, file_bytes: scratch_limit };
                    // What a command keeps of its exports it writes, and syncs, itself.
                    match rack_transport::extract_unsynced(&mut f, dir, limits, "") {
                        // The init could not export everything, and said why: nothing is taken.
                        Err(e) if e.code == Code::Integrity && result.exit_code == crate::init::FAILED => {}
                        other => {
                            other?;
                        }
                    }
                }
            }
        Ok(result)
    }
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

/// The sandbox's /etc/passwd and /etc/group: one user, rack, with this process's ids, whose home
/// is the scratch home.
fn passwd_for() -> (String, String) {
    // SAFETY: getuid and getgid have no preconditions and cannot fail.
    let (uid, gid) = unsafe { (libc::getuid(), libc::getgid()) };
    (format!("rack:x:{uid}:{gid}:rack:{HOME_PATH}:/bin/sh\n"), format!("rack:x:{gid}:\n"))
}

fn pipe() -> io::Result<(OwnedFd, OwnedFd)> {
    let mut fds = [0; 2];
    // SAFETY: fds is an array of two descriptors for the call to fill.
    if unsafe { libc::pipe2(fds.as_mut_ptr(), libc::O_CLOEXEC) } != 0 {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: both descriptors were just made and belong to this process alone.
    Ok(unsafe { (OwnedFd::from_raw_fd(fds[0]), OwnedFd::from_raw_fd(fds[1])) })
}

/// A pipe whose reader receives `content`, written by a thread of its own.
fn data_pipe(content: Vec<u8>) -> io::Result<OwnedFd> {
    let (r, w) = pipe()?;
    std::thread::spawn(move || {
        let mut w = File::from(w);
        let _ = w.write_all(&content);
    });
    Ok(r)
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
