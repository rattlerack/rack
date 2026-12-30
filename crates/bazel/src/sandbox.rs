//! The sandbox on Linux (specification S05, F17): bubblewrap with user, mount, PID, IPC, UTS, cgroup and
//! network namespaces, a per-operation delegated cgroup v2 with memory, process and CPU limits,
//! a bounded tmpfs or a folder of its own on the disk for every writable path, no inherited environment, home, secrets or host
//! sockets, and a watchdog that ends the sandbox's every process.

use std::collections::BTreeMap;
use std::ffi::{OsStr, OsString};
use std::fs;
use std::io::{self, Write};
use std::os::fd::{AsRawFd, OwnedFd, RawFd};
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use rack_failure::{Code, Error, Result};
use rack_transport::Cancel;

use crate::cgroup::{Cgroups, Op, delegated, oom_kills, scratch_held};
use crate::confine::{Given, Hold, INIT_COMMAND, ROOM_FD, Reads, TOLD_FD, configure, drive, pipe, stdin, take};
use crate::passage::check_passage;
use crate::scratches::Folder;
use crate::spec::{Confine, HOME_PATH, KEPT_PATH, Limits, Over, RunResult, SCRATCH_PATH, Spec, TEMP_PATH, WORKSPACE_PATH, look_path};

pub(crate) const INIT_PATH: &str = "/rack/init";

/// The host name inside the sandbox.
pub(crate) const SANDBOX_HOSTNAME: &str = "rack-sandbox";

/// Runs commands confined.
#[derive(Debug, Clone)]
pub struct Sandbox {
    /// The bubblewrap executable.
    pub bwrap: PathBuf,
    /// rack's own executable, which runs inside as the init.
    pub self_exe: PathBuf,
    /// The delegated subtree that holds each operation's cgroup.
    pub cgroups: Arc<Cgroups>,
    /// The folder on the disk under which each scratch without a bound has its own.
    pub scratches: PathBuf,
}

/// Finds bubblewrap on `path`, failing closed with UNSUPPORTED_HOST when it is missing.
pub fn find_bwrap(path: &OsStr) -> Result<PathBuf> {
    look_path("bwrap", path).ok_or_else(|| Error::new(Code::UnsupportedHost, "bubblewrap (bwrap) is not installed: install the bubblewrap package").with("check", "bubblewrap"))
}

impl Sandbox {
    /// Finds bubblewrap on PATH and rack's delegated cgroups, and fails closed with
    /// UNSUPPORTED_HOST when either is missing. `scratches` is made when it is needed.
    pub fn new(scratches: &Path) -> Result<Sandbox> {
        let bwrap = find_bwrap(&std::env::var_os("PATH").unwrap_or_default())?;
        let self_exe = std::env::current_exe().map_err(|e| Error::wrap(Code::Internal, e, "cannot find rack's own executable"))?;
        let cgroups = delegated()?;
        Ok(Sandbox { bwrap, self_exe, cgroups, scratches: scratches.into() })
    }
}

impl Confine for Sandbox {
    fn run(&self, cancel: &Cancel, spec: &Spec) -> Result<RunResult> {
        self.run_as(cancel, spec, false)
    }
}

/// The host's read-only system folders the sandbox sees: the C toolchain and system libraries
/// (S05), with the merged-/usr links.
const HOST_ROOTS: [&str; 7] = ["/usr", "/bin", "/sbin", "/lib", "/lib32", "/lib64", "/libx32"];

/// The host files under /etc that the toolchain reads.
const HOST_ETC: [&str; 4] = ["/etc/ld.so.cache", "/etc/ld.so.conf", "/etc/ld.so.conf.d", "/etc/alternatives"];

/// The descriptors bubblewrap and the init are given: the export stream, then the data of
/// /etc/passwd, /etc/group and the seccomp filter. [`ROOM_FD`] and [`TOLD_FD`] follow them.
const EXPORT_FD: RawFd = 3;
const PASSWD_FD: RawFd = 4;
const GROUP_FD: RawFd = 5;
const SECCOMP_FD: RawFd = 6;

impl Sandbox {
    fn args(&self, spec: &Spec, disk: Option<&Path>, cfg: &str) -> Result<Vec<OsString>> {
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
        let (passwd, group, seccomp) = (PASSWD_FD.to_string(), GROUP_FD.to_string(), SECCOMP_FD.to_string());
        for s in [
            &["--ro-bind-data", passwd.as_str(), "/etc/passwd"][..],
            &["--ro-bind-data", group.as_str(), "/etc/group"],
            // The command may make no user namespace of its own (seccomp.rs).
            &["--seccomp", seccomp.as_str()],
            &["--proc", "/proc"],
            &["--dev", "/dev"],
        ] {
            push(&s.iter().map(|x| OsStr::new(*x)).collect::<Vec<_>>());
        }
        match (disk, spec.limits.scratch_bytes) {
            (Some(dir), _) => push(&["--bind".as_ref(), dir.as_os_str(), SCRATCH_PATH.as_ref()]),
            (None, Some(bytes)) => push(&["--size".as_ref(), bytes.to_string().as_ref(), "--tmpfs".as_ref(), SCRATCH_PATH.as_ref()]),
            (None, None) => return Err(Error::new(Code::Internal, "a scratch without a bound needs a folder on the disk")),
        }
        for s in [
            &["--dir", TEMP_PATH][..],
            &["--symlink", TEMP_PATH, "/tmp"],
            &["--symlink", WORKSPACE_PATH, "/workspace"],
        ] {
            push(&s.iter().map(|x| OsStr::new(*x)).collect::<Vec<_>>());
        }
        for (host, inside) in spec.folders()? {
            push(&["--ro-bind".as_ref(), host.as_os_str(), OsStr::new(&inside)]);
        }
        if let Some(file) = spec.kept_file()? {
            push(&["--bind".as_ref(), file.as_os_str(), KEPT_PATH.as_ref()]);
        }
        // Only the scratch is writable, and the one file given: bubblewrap's own root is made read-only.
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
        let (cfg, env) = configure(self.root(), spec, probe)?;
        // What bubblewrap would say of a folder closed to it tells nobody what to do.
        check_passage(&self.self_exe)?;
        for (host, _) in spec.folders()? {
            check_passage(host)?;
        }
        if let Some(folder) = spec.kept_file()?.and_then(std::path::Path::parent) {
            check_passage(folder)?;
        }
        let disk = spec.limits.scratch_bytes.is_none().then(|| Folder::new(&self.scratches)).transpose()?;
        if let Some(disk) = &disk {
            check_passage(&disk.dir)?;
        }
        let mut op = self.cgroups.new_op(&spec.limits)?;
        let mut result = self.run_in(cancel, &op, spec, disk.as_ref().map(|d| d.dir.as_path()), &cfg, &env);
        if let Ok(r) = &mut result {
            r.oom_kills = op.oom_kills();
            r.pids_denied = op.pids_denied();
            r.scratch_disk = disk.as_ref().map(|_| self.scratches.clone());
        }
        // With a process left that may write there, the disk's folder stays, and a later rack removes it.
        op.remove()?;
        if let Some(disk) = disk {
            disk.remove()?;
        }
        result
    }

    fn run_in(&self, cancel: &Cancel, op: &Op, spec: &Spec, disk: Option<&Path>, cfg: &str, env: &BTreeMap<String, String>) -> Result<RunResult> {
        let pipe_err = |e: io::Error| Error::wrap(Code::Io, e, "cannot make a pipe");
        let (passwd, group) = passwd_for();
        let (export_r, export_w) = pipe()?;
        let (room_r, room_w) = pipe()?;
        let (told_r, told_w) = pipe()?;
        let given = Given::new(vec![
            (export_w.into(), EXPORT_FD),
            (data_pipe(passwd.into_bytes())?, PASSWD_FD),
            (data_pipe(group.into_bytes())?, GROUP_FD),
            (data_pipe(crate::seccomp::user_namespace_filter())?, SECCOMP_FD),
            (room_w.into(), ROOM_FD),
            (told_w.into(), TOLD_FD),
        ])
        .map_err(pipe_err)?;
        let args = self.args(spec, disk, cfg)?;
        let moves = given.moves();
        let procs = op.procs.as_ref().map(|f| f.as_raw_fd()).ok_or_else(|| Error::new(Code::Internal, "the operation's cgroup is not open"))?;

        let mut cmd = Command::new(&self.bwrap);
        cmd.args(&args).env_clear().envs(env).current_dir("/").stdin(stdin(spec)?).stdout(Stdio::piped()).stderr(Stdio::piped());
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
                take(&moves)
            });
        }

        let hold = Arc::new(Cgroup { dir: op.dir.clone(), scratch: disk.is_none().then(Mutex::default) });
        let mut result = drive(cancel, spec, cmd, given, Reads { export: export_r, room: room_r, told: told_r }, hold.clone(), "bubblewrap")?;
        result.scratch_held = hold.scratch().map(|seen| seen.most);
        Ok(result)
    }
}

/// The hold on a sandbox by its cgroup, which holds its every process and, by itself, its limits.
struct Cgroup {
    dir: PathBuf,
    /// Where it is held in memory.
    scratch: Option<Mutex<Scratch>>,
}

/// How often the scratch is measured, but for the moment when the kernel ends a process for want of memory.
const EVERY: Duration = Duration::from_millis(100);

/// What was seen of the scratch, which goes with the sandbox's mounts when it ends.
#[derive(Default)]
struct Scratch {
    /// The most that it held, in bytes.
    most: i64,
    measured: Option<Instant>,
    oom_kills: i64,
}

impl Cgroup {
    fn scratch(&self) -> Option<std::sync::MutexGuard<'_, Scratch>> {
        self.scratch.as_ref().map(|s| s.lock().expect("a measure never panics"))
    }
}

impl Hold for Cgroup {
    /// [`Op::remove`] checks that none is left.
    fn kill(&self, first: Option<libc::pid_t>) -> Result<()> {
        if let Some(bwrap) = first {
            // SAFETY: killing a process group by its id has no memory-safety preconditions.
            unsafe { libc::kill(-bwrap, libc::SIGKILL) };
        }
        let _ = fs::write(self.dir.join("cgroup.kill"), "1");
        Ok(())
    }

    fn interrupt(&self, bwrap: libc::pid_t) {
        let procs = fs::read_to_string(self.dir.join("cgroup.procs")).unwrap_or_default();
        for pid in procs.lines().filter_map(|l| l.parse::<libc::pid_t>().ok()).filter(|p| *p > 0 && *p != bwrap) {
            // SAFETY: sending a signal has no memory effects here; the process is of this sandbox's cgroup.
            unsafe { libc::kill(pid, libc::SIGINT) };
        }
    }

    fn freeze(&self, _: libc::pid_t, frozen: bool) {
        let _ = fs::write(self.dir.join("cgroup.freeze"), if frozen { "1" } else { "0" });
    }

    fn over(&self, _: libc::pid_t, _: &Limits) -> Result<Option<Over>> {
        Ok(None)
    }

    fn look(&self) {
        let Some(mut seen) = self.scratch() else { return };
        let kills = oom_kills(&self.dir);
        if kills > seen.oom_kills || seen.measured.is_none_or(|at| at.elapsed() >= EVERY) {
            (seen.most, seen.measured, seen.oom_kills) = (seen.most.max(scratch_held(&self.dir)), Some(Instant::now()), kills);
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

/// A pipe whose reader receives `content`, written by a thread of its own.
fn data_pipe(content: Vec<u8>) -> Result<OwnedFd> {
    let (r, mut w) = pipe()?;
    std::thread::spawn(move || {
        let _ = w.write_all(&content);
    });
    Ok(r.into())
}

