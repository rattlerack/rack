//! rack's delegated cgroup v2 subtree, and one cgroup per sandboxed operation (S05, N10).

use std::collections::BTreeMap;
use std::ffi::CString;
use std::fs::{self, File, OpenOptions};
use std::io;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::MetadataExt;
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicI64, Ordering};
use std::sync::{Arc, OnceLock};
use std::time::{Duration, Instant};

use rack_failure::{Code, Detail, Error, Result};

use crate::spec::Limits;

/// The filesystem magic of a cgroup v2 mount (statfs(2)).
const CGROUP2_MAGIC: i64 = 0x6367_7270;

/// The cgroup v2 controllers a sandboxed operation's limits need (S05): memory.max, pids.max and
/// cpu.max.
pub const CONTROLLERS: [&str; 3] = ["memory", "pids", "cpu"];

/// The leaf rack moves itself into, so that its own cgroup can hand controllers down to the
/// operations' cgroups.
const SELF_GROUP: &str = "rack.self";

/// cpu.max's period in microseconds; the quota is CPUs periods.
const CPU_PERIOD: i64 = 100_000;

/// rack's delegated cgroup v2 subtree: the cgroup rack runs in, whose children are one leaf
/// holding rack itself and one cgroup per sandboxed operation.
#[derive(Debug)]
pub struct Cgroups {
    /// The delegated cgroup's path in the filesystem.
    pub base: PathBuf,
    next: AtomicI64,
}

/// What rack needs to start its own scope, and how a user gets it.
const A_SCOPE_TAKES: &str = "that takes systemd-run and a systemd user session with its bus. A login on the console, over SSH or in a desktop session has such a session; a shell of su, sudo or cron may have none. In such a login, install the dbus-user-session package if this host lacks it, then run `systemctl --user start dbus.socket`";

fn unsupported(msg: String) -> Error {
    Error::new(Code::UnsupportedHost, msg).with("check", "cgroups")
}

/// A failure kept to be given again: rack prepares its cgroups once per process.
type Kept = (Code, String, BTreeMap<String, Detail>);

impl Cgroups {
    /// A subtree at `base`, as [`delegated`] prepares it.
    pub fn at(base: PathBuf) -> Cgroups {
        Cgroups { base, next: AtomicI64::new(0) }
    }
}

/// rack's delegated cgroup subtree, prepared on first use. rack's own cgroup must be on cgroup
/// v2, belong to this user, offer the memory, pids and cpu controllers, and hold no process but
/// rack: that is what [`enter_scope`] gives it. rack then moves itself into a leaf of
/// that cgroup and enables the controllers for the operations' cgroups. Anything else fails
/// closed with UNSUPPORTED_HOST, naming what is missing.
pub fn delegated() -> Result<Arc<Cgroups>> {
    static DELEGATED: OnceLock<std::result::Result<Arc<Cgroups>, Kept>> = OnceLock::new();
    DELEGATED
        .get_or_init(|| prepare(Path::new("/sys/fs/cgroup"), Path::new("/proc/self/cgroup"), std::process::id()).map(Arc::new).map_err(|e| (e.code, e.to_string(), e.details)))
        .clone()
        .map_err(|(code, message, details)| {
            let mut e = Error::new(code, message);
            e.details = details;
            e
        })
}

fn statfs_type(path: &Path) -> io::Result<i64> {
    let c = CString::new(path.as_os_str().as_bytes()).map_err(io::Error::other)?;
    // SAFETY: an all-zero statfs is a valid value for the call to fill.
    let mut st: libc::statfs = unsafe { std::mem::zeroed() };
    // SAFETY: c is a NUL-terminated path and st a valid statfs, both alive for the call.
    if unsafe { libc::statfs(c.as_ptr(), &mut st) } != 0 {
        return Err(io::Error::last_os_error());
    }
    // f_type is signed in glibc and unsigned in musl.
    #[allow(clippy::unnecessary_cast)]
    Ok(st.f_type as i64)
}

fn writable(path: &Path) -> bool {
    let Ok(c) = CString::new(path.as_os_str().as_bytes()) else { return false };
    // SAFETY: c is a NUL-terminated path alive for the call.
    unsafe { libc::access(c.as_ptr(), libc::W_OK) == 0 }
}

fn read_lines(path: &Path) -> io::Result<Vec<String>> {
    Ok(fs::read_to_string(path)?.lines().map(str::trim).filter(|l| !l.is_empty()).map(String::from).collect())
}

fn read_words(path: &Path) -> io::Result<Vec<String>> {
    Ok(fs::read_to_string(path)?.split_whitespace().map(String::from).collect())
}

/// The cgroup that `self_file` names, on the hierarchy mounted at `mount`.
fn own_cgroup(mount: &Path, self_file: &Path) -> Result<PathBuf> {
    if statfs_type(mount).ok() != Some(CGROUP2_MAGIC) {
        return Err(unsupported(format!("no cgroup v2 hierarchy is mounted at {}: rack needs a unified (v2) cgroup hierarchy", mount.display())));
    }
    let data = fs::read_to_string(self_file).map_err(|e| Error::wrap(Code::Io, e, format!("cannot read {}", self_file.display())))?;
    let lines: Vec<&str> = data.strip_suffix('\n').unwrap_or(&data).split('\n').collect();
    if lines.len() != 1 || !lines[0].starts_with("0::/") {
        return Err(unsupported(format!(
            "rack's process is not in a unified cgroup v2 hierarchy ({} says {:?})",
            self_file.display(),
            lines.join("; ")
        )));
    }
    let own = mount.join(lines[0].trim_start_matches("0::/"));
    Ok(if lines[0] == "0::/" { mount.to_path_buf() } else { own })
}

/// The most memory that rack's own cgroup and those above it let it have, or `None` where none of them sets a limit.
pub fn memory_cap() -> Result<Option<u64>> {
    let mount = Path::new("/sys/fs/cgroup");
    match own_cgroup(mount, Path::new("/proc/self/cgroup")) {
        Ok(own) => cap_from(mount, &own),
        // Without cgroups v2 there is no such limit, and no build either: [`delegated`] refuses one, and says why.
        Err(e) if e.code == Code::UnsupportedHost => Ok(None),
        Err(e) => Err(e),
    }
}

/// The least memory.max of `own` and of each cgroup above it, up to the hierarchy's root at `mount`.
pub(crate) fn cap_from(mount: &Path, own: &Path) -> Result<Option<u64>> {
    let mut least = None;
    for dir in own.ancestors().take_while(|dir| dir.starts_with(mount)) {
        let file = dir.join("memory.max");
        let says = match fs::read_to_string(&file) {
            Ok(says) => says,
            // The root has none, and neither has a cgroup that is not given the controller.
            Err(e) if e.kind() == io::ErrorKind::NotFound => continue,
            Err(e) => return Err(Error::wrap(Code::Io, e, format!("cannot read {}", file.display()))),
        };
        if says.trim() != "max" {
            let bytes: u64 = says.trim().parse().map_err(|e| Error::wrap(Code::Io, io::Error::other(e), format!("{} holds no limit", file.display())))?;
            least = Some(least.map_or(bytes, |l: u64| l.min(bytes)));
        }
    }
    Ok(least)
}

/// Whether the process `pid` has a delegated cgroup to itself, which is what [`prepare`] asks. It
/// changes nothing.
pub(crate) fn has_scope(mount: &Path, self_file: &Path, pid: u32) -> bool {
    own_cgroup(mount, self_file)
        .and_then(|own| check_delegated(&own).map(|()| own))
        .is_ok_and(|own| read_lines(&own.join("cgroup.procs")).is_ok_and(|p| p == [pid.to_string()]))
}

/// Set for the rack that [`enter_scope`] starts, which starts no other.
pub(crate) const SCOPED: &str = "RACK_IN_SCOPE";

/// Puts this process in a delegated scope of its own when it has none, by becoming `systemd-run`,
/// which becomes rack again with the same arguments, terminal and process id. Call it before
/// anything is written or started. It returns when there is nothing to do or it cannot be done:
/// [`delegated`] then says what the host lacks.
pub fn enter_scope(args: &[String]) {
    let bus = std::env::var_os("XDG_RUNTIME_DIR").is_some_and(|dir| Path::new(&dir).join("bus").exists());
    let tried = std::env::var_os(SCOPED).is_some();
    let alone = has_scope(Path::new("/sys/fs/cgroup"), Path::new("/proc/self/cgroup"), std::process::id());
    if needs_scope(alone, tried, bus)
        && let Ok(rack) = std::env::current_exe()
    {
        // exec returns only when systemd-run cannot be started.
        let _ = scoped(&rack, args).exec();
    }
}

/// Whether to start a scope: rack has none (`alone`), has not `tried`, and the user's systemd
/// answers on its `bus`.
pub(crate) fn needs_scope(alone: bool, tried: bool, bus: bool) -> bool {
    !alone && !tried && bus
}

/// The command that starts `rack` with `args` in a delegated scope.
pub(crate) fn scoped(rack: &Path, args: &[String]) -> Command {
    let mut c = Command::new("systemd-run");
    c.args(["--user", "--scope", "--quiet", "-p", "Delegate=yes", "--"]).arg(rack).args(args).env(SCOPED, "1");
    c
}

/// Prepares the subtree of the process `pid`, whose cgroup `self_file` names, on the hierarchy
/// mounted at `mount`.
pub fn prepare(mount: &Path, self_file: &Path, pid: u32) -> Result<Cgroups> {
    let own = own_cgroup(mount, self_file)?;
    let base = if own.file_name().is_some_and(|n| n == SELF_GROUP) {
        // rack has already moved itself (another delegated() in this process).
        own.parent().expect("a cgroup leaf has a parent").to_path_buf()
    } else {
        own.clone()
    };
    check_delegated(&base)?;
    if base == own {
        let procs = read_lines(&base.join("cgroup.procs")).map_err(|e| Error::wrap(Code::Io, e, format!("cannot read {}", base.display())))?;
        if procs.len() != 1 || procs[0] != pid.to_string() {
            return Err(unsupported(format!(
                "rack's cgroup {} holds other processes ({}), and rack could not start a scope of its own: {A_SCOPE_TAKES}",
                base.display(),
                procs.join(", ")
            )));
        }
        let leaf = base.join(SELF_GROUP);
        match fs::create_dir(&leaf) {
            Ok(()) => {}
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {}
            Err(e) => return Err(unsupported(format!("cannot make cgroup {}: {e}", leaf.display()))),
        }
        fs::write(leaf.join("cgroup.procs"), pid.to_string()).map_err(|e| unsupported(format!("cannot move rack into cgroup {}: {e}", leaf.display())))?;
    }
    let control = base.join("cgroup.subtree_control");
    let enabled = read_words(&control).map_err(|e| Error::wrap(Code::Io, e, format!("cannot read {}", control.display())))?;
    let add: Vec<String> = CONTROLLERS.iter().filter(|c| !enabled.iter().any(|e| e == *c)).map(|c| format!("+{c}")).collect();
    if !add.is_empty() {
        fs::write(&control, add.join(" ")).map_err(|e| unsupported(format!("cannot enable the {} controllers in {}: {e}", add.join(" "), base.display())))?;
    }
    Ok(Cgroups::at(base))
}

/// Checks that `dir` is a cgroup this user may manage, with the controllers rack needs.
pub(crate) fn check_delegated(dir: &Path) -> Result<()> {
    let info = fs::metadata(dir).map_err(|e| unsupported(format!("cannot inspect rack's cgroup {}: {e}", dir.display())))?;
    // SAFETY: getuid has no preconditions and cannot fail.
    if info.uid() != unsafe { libc::getuid() } {
        return Err(unsupported(format!(
            "rack's cgroup {} is not delegated to this user, and rack could not start a scope of its own: {A_SCOPE_TAKES}",
            dir.display()
        )));
    }
    for name in ["cgroup.procs", "cgroup.subtree_control"] {
        if !writable(&dir.join(name)) {
            return Err(unsupported(format!(
                "this user cannot write {}, and rack could not start a scope of its own: {A_SCOPE_TAKES}",
                dir.join(name).display()
            )));
        }
    }
    let available = read_words(&dir.join("cgroup.controllers")).map_err(|e| unsupported(format!("cannot read the controllers of {}: {e}", dir.display())))?;
    let missing: Vec<&str> = CONTROLLERS.iter().copied().filter(|c| !available.iter().any(|a| a == c)).collect();
    if !missing.is_empty() {
        return Err(unsupported(format!("rack's cgroup {} lacks the {} controllers: delegate memory, pids and cpu to it", dir.display(), missing.join(", "))));
    }
    Ok(())
}

/// One sandboxed operation's cgroup.
#[derive(Debug)]
pub struct Op {
    pub dir: PathBuf,
    /// cgroup.procs, open for writing: the sandbox's first process writes itself into it before
    /// it runs bubblewrap.
    pub(crate) procs: Option<File>,
}

impl Cgroups {
    /// Makes a cgroup for one operation and sets its limits, reading each back: a limit that
    /// does not hold is an unsupported host, never ignored.
    pub fn new_op(&self, l: &Limits) -> Result<Op> {
        let n = self.next.fetch_add(1, Ordering::SeqCst) + 1;
        let dir = self.base.join(format!("rack.op-{}-{n}", std::process::id()));
        fs::create_dir(&dir).map_err(|e| unsupported(format!("cannot make cgroup {}: {e}", dir.display())))?;
        let mut op = Op { dir, procs: None };
        let made = (|| {
            let settings = [
                ("memory.max", l.memory_bytes.map_or(NONE.into(), |n| n.to_string())),
                ("pids.max", l.pids.map_or(NONE.into(), |n| n.to_string())),
                ("cpu.max", format!("{} {CPU_PERIOD}", l.cpus.map_or(NONE.into(), |n| (i64::from(n) * CPU_PERIOD).to_string()))),
            ];
            for (file, value) in settings {
                set(&op.dir.join(file), &value)?;
            }
            // Swap too, or memory.max would bound only memory in RAM (N10). A host that does
            // not account swap has no file, and no swap to bound.
            let swap = op.dir.join("memory.swap.max");
            match fs::metadata(&swap) {
                Ok(_) => set(&swap, if l.memory_bytes.is_some() { "0" } else { NONE })?,
                Err(e) if e.kind() == io::ErrorKind::NotFound => {}
                Err(e) => return Err(Error::wrap(Code::Io, e, format!("cannot inspect {}", swap.display()))),
            }
            if fs::metadata(op.dir.join("cgroup.kill")).is_err() {
                return Err(unsupported(format!("{} has no cgroup.kill (Linux 5.14 or later is needed to end a sandbox's every process)", op.dir.display())));
            }
            let procs = OpenOptions::new().write(true).open(op.dir.join("cgroup.procs")).map_err(|e| Error::wrap(Code::Io, e, format!("cannot open cgroup {}", op.dir.display())))?;
            Ok(procs)
        })();
        match made {
            Ok(procs) => {
                op.procs = Some(procs);
                Ok(op)
            }
            Err(e) => {
                let _ = op.remove();
                Err(e)
            }
        }
    }
}

/// What a cgroup's file holds where there is no limit.
const NONE: &str = "max";

/// Writes a cgroup limit and reads it back.
fn set(path: &Path, value: &str) -> Result<()> {
    fs::write(path, value).map_err(|e| unsupported(format!("cannot set {} to {value}: {e}", path.display())))?;
    match fs::read_to_string(path) {
        Ok(got) if got.trim() == value => Ok(()),
        _ => Err(unsupported(format!("{} does not hold the limit {value}", path.display()))),
    }
}

/// The number of processes that the memory limit of the cgroup at `dir` killed.
pub(crate) fn oom_kills(dir: &Path) -> i64 {
    event_count(&dir.join("memory.events"), "oom_kill")
}

/// What the scratch of the operation at `dir` holds, in bytes. The kernel counts it with the memory that the sandbox's processes
/// share between them, which is little.
pub(crate) fn scratch_held(dir: &Path) -> i64 {
    event_count(&dir.join("memory.stat"), "shmem")
}

fn event_count(path: &Path, name: &str) -> i64 {
    let Ok(data) = fs::read_to_string(path) else { return 0 };
    data.lines().find_map(|l| l.strip_prefix(&format!("{name} ")).map(|v| v.trim().parse().unwrap_or(0))).unwrap_or(0)
}

impl Op {
    /// Ends every process in the operation's cgroup at once.
    pub fn kill(&self) -> io::Result<()> {
        fs::write(self.dir.join("cgroup.kill"), "1")
    }

    /// Whether any process is left in the cgroup.
    pub fn populated(&self) -> io::Result<bool> {
        let data = fs::read_to_string(self.dir.join("cgroup.events"))?;
        data.lines()
            .find_map(|l| l.strip_prefix("populated ").map(|v| v.trim() != "0"))
            .ok_or_else(|| io::Error::other(format!("{}/cgroup.events has no populated line", self.dir.display())))
    }

    /// The number of processes the memory limit killed.
    pub fn oom_kills(&self) -> i64 {
        oom_kills(&self.dir)
    }

    /// The number of forks the pids limit refused.
    pub fn pids_denied(&self) -> i64 {
        event_count(&self.dir.join("pids.events"), "max")
    }

    /// Kills whatever is left in the cgroup, waits up to five seconds for it to empty (N08), and
    /// removes it. It fails if a process outlives that.
    pub fn remove(&mut self) -> Result<()> {
        self.procs = None;
        if fs::metadata(&self.dir).is_err_and(|e| e.kind() == io::ErrorKind::NotFound) {
            return Ok(());
        }
        let deadline = Instant::now() + Duration::from_secs(5);
        loop {
            let populated = self.populated().map_err(|e| Error::wrap(Code::Io, e, format!("cannot read cgroup {}", self.dir.display())))?;
            if !populated {
                break;
            }
            let _ = self.kill();
            if Instant::now() > deadline {
                return Err(Error::new(Code::Internal, format!("processes in {} outlived the sandbox by five seconds", self.dir.display())));
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        fs::remove_dir(&self.dir).map_err(|e| Error::wrap(Code::Io, e, format!("cannot remove cgroup {}", self.dir.display())))
    }
}
