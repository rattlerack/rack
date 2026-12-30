//! The sandbox on a Mac (specification S05, F17): the system's own, by sandbox-exec, with a profile that
//! denies whatever it does not name; a disk image for all that the command writes;
//! and rack's watch over its processes, for what macOS does not hold or limit.

use std::ffi::OsString;
use std::fs;
use std::io;
use std::net::TcpListener;
use std::os::fd::RawFd;
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::{Arc, Mutex};

use rack_failure::{Code, Error, Result};
use rack_transport::Cancel;

use crate::confine::{Given, Hold, INIT_COMMAND, ROOM_FD, Reads, TOLD_FD, configure, drive, pipe, stdin, take};
use crate::init::Room;
use crate::inside::Facts;
use crate::slot::Slot;
use crate::spec::{Confine, Limits, RunResult, Sink, Spec};
use crate::watch::{Watch, users_processes};

/// Apple's Command Line Tools: the C toolchain, at the one place where they are installed.
const DEVELOPER_TOOLS: &str = "/Library/Developer/CommandLineTools";

/// What the environment has of a Mac's own. Most of the tools are found themselves, and not the programs of
/// the same names in /usr/bin, which look for the Xcode that the user selected and write a cache of
/// their own. macOS has some that a build needs in its folders for administration, such as /sbin/sha256sum.
pub(crate) const PATH: &str = "/Library/Developer/CommandLineTools/usr/bin:/usr/bin:/bin:/usr/sbin:/sbin";
/// The C compiler, for Bazel, which looks for gcc otherwise. The Command Line Tools' gcc is a program like those in
/// /usr/bin: it asks for the selected Xcode, which a build cannot read.
pub(crate) const CC: &str = "/Library/Developer/CommandLineTools/usr/bin/clang";
/// Where that compiler finds the system's headers and libraries: started by itself, it knows none.
pub(crate) const SDK: &str = "/Library/Developer/CommandLineTools/SDKs/MacOSX.sdk";

const SANDBOX_EXEC: &str = "/usr/bin/sandbox-exec";

/// The descriptors the init is given: the export stream, and what it waits on to be let go.
const EXPORT_FD: RawFd = 3;
pub(crate) const GATE_FD: RawFd = 4;

/// The profile. Apple's system.sb gives what every program needs to start. It also lets a process
/// reach some services and read more of the system than a build needs, which is taken back below it: the
/// last rule that matches counts. `FOLDERS` stands for the host folders that a command is given.
const PROFILE: &str = r#"(version 1)
(deny default)
(import "system.sb")

; Services: name lookups of users, notifications and the log's own, and no other. So no clipboard,
; keychain, settings, launching of programs or jobs, windows, disks or name resolution.
; A rule without a filter does not take back one that has a filter, so these name everything.
(deny mach-lookup (global-name-prefix "") (local-name-prefix "") (xpc-service-name-prefix ""))
(deny mach-register (global-name-prefix "") (local-name-prefix ""))
(allow mach-lookup
  (global-name "com.apple.bsd.dirhelper")
  (global-name "com.apple.logd")
  (global-name "com.apple.system.notification_center")
  (global-name "com.apple.system.opendirectoryd.libinfo"))
(deny user-preference*)
(deny network*)
(deny network-outbound (subpath "/"))
(deny iokit*)

; Memory shared by name would outlive the sandbox, or join it to another. A rule on ipc-sysv* refuses
; to remove a segment, and not to make one: the calls themselves are refused.
(deny ipc-posix*)
(deny syscall-unix (syscall-number SYS_shmget SYS_semget SYS_msgget))

; Other processes: their numbers and names can be listed, which Bazel does, but not their arguments,
; variables or files, and none can be signalled.
(deny process-info*)
(allow process-info* (target same-sandbox))
(deny signal)
(allow signal (target same-sandbox))
(deny sysctl-write)
(deny sysctl-read (sysctl-name-prefix "kern.procargs"))

; Files.
(define (given path)
  (allow file-read* file-map-executable process-exec (subpath path))
  (allow file-read-metadata (path-ancestors path)))
(given "/bin")
(given "/sbin")
(given "/usr/bin")
(given "/usr/lib")
(given "/usr/libexec")
(given "/usr/sbin")
(given "/usr/share")
(given (param "DEVELOPER_TOOLS"))
(given (param "SELF"))
(given (param "SCRATCH"))
FOLDERS
(allow file-read* (literal "/private/var/select/sh"))
(allow file-read* (literal (param "SLOT")) (literal (string-append (param "SLOT") "/given")) (literal (string-append (param "SLOT") "/inside")))
(allow file-read* (require-all (subpath (param "SLOT")) (vnode-type SYMLINK)))
(deny file-write-create (prefix "/cores/"))
(allow file-write* (subpath (param "SCRATCH")))
(allow process-fork)
(deny file-read* file-write* (literal (string-append (param "SLOT") "/outside")))
"#;

/// Runs commands confined, one at a time: a clone shares its place.
#[derive(Debug, Clone)]
pub struct Sandbox {
    /// rack's own executable, which runs inside as the init.
    self_exe: PathBuf,
    slot: Arc<Slot>,
    running: Arc<Mutex<()>>,
}

/// Ends the slot's processes, whoever started them, and then empties it.
fn clear(slot: &Slot) -> Result<()> {
    slot.empty(Watch::new(&slot.inside(), &slot.outside(), None)?.kill(None))
}

impl Sandbox {
    /// Takes a place for the sandbox, ends what a rack that was killed left there, and fails closed
    /// with UNSUPPORTED_HOST when the system lacks what confines a command.
    /// Its place is in the folder that macOS keeps for the user's temporary files, on the disk, and not under the one given.
    pub fn new(_: &Path) -> Result<Sandbox> {
        if !Path::new(SANDBOX_EXEC).exists() {
            return Err(Error::new(Code::UnsupportedHost, format!("this macOS has no {SANDBOX_EXEC}, which confines a build, and rack runs none unconfined")).with("check", "sandbox"));
        }
        let self_exe = std::env::current_exe().and_then(fs::canonicalize).map_err(|e| Error::wrap(Code::Internal, e, "cannot find rack's own executable"))?;
        let slot = Slot::take()?;
        clear(&slot)?;
        Ok(Sandbox { self_exe, slot: Arc::new(slot), running: Arc::default() })
    }

    fn args(&self, folders: &[(&Path, String)], cfg: &str) -> Result<Vec<OsString>> {
        let mut params: Vec<(String, PathBuf)> = vec![
            ("DEVELOPER_TOOLS".into(), DEVELOPER_TOOLS.into()),
            ("SELF".into(), self.self_exe.clone()),
            ("SLOT".into(), self.slot.root.clone().into()),
            ("SCRATCH".into(), self.slot.scratch()),
        ];
        let mut rules = String::new();
        for (n, (host, _)) in folders.iter().enumerate() {
            // The system checks a path without links.
            let real = fs::canonicalize(host).map_err(|e| Error::wrap(Code::Io, e, format!("cannot read {}", host.display())))?;
            rules.push_str(&format!("(given (param \"FOLDER{n}\"))\n"));
            params.push((format!("FOLDER{n}"), real));
        }
        let mut args: Vec<OsString> = Vec::new();
        for (name, value) in params {
            let mut set = OsString::from(format!("{name}="));
            set.push(value);
            args.extend(["-D".into(), set]);
        }
        args.extend(["-p".into(), PROFILE.replace("FOLDERS\n", &rules).into(), "--".into(), self.self_exe.clone().into(), INIT_COMMAND.into(), cfg.into()]);
        Ok(args)
    }

    fn run_as(&self, cancel: &Cancel, spec: &Spec, probe: bool) -> Result<RunResult> {
        if spec.kept.is_some() {
            return Err(Error::new(Code::Internal, "a Mac's sandbox gives a command no file of the host's to write"));
        }
        let (cfg, env) = configure(self.root(), spec, probe)?;
        // A Mac links to each folder, and a link in the toolchain's would lie in the installed toolchain itself.
        if spec.over_toolchain.is_some() {
            return Err(Error::new(Code::Internal, "no folder can lie over the toolchain's on a Mac"));
        }
        let folders = spec.folders()?;
        let args = self.args(&folders, &cfg)?;
        let _one = self.running.lock().unwrap_or_else(|e| e.into_inner());
        // What an earlier run could not end is ended first, or nothing is run.
        if self.slot.attached() {
            clear(&self.slot)?;
        }
        let result = self.slot.fill(&folders, spec.limits.scratch_bytes).and_then(|()| self.run_in(cancel, spec, &args, &env));
        // What is left behind outlasts this run, so it is told before the run's own failure.
        clear(&self.slot)?;
        result
    }

    fn run_in(&self, cancel: &Cancel, spec: &Spec, args: &[OsString], env: &std::collections::BTreeMap<String, String>) -> Result<RunResult> {
        let (export_r, export_w) = pipe()?;
        let (gate_r, gate_w) = pipe()?;
        let (room_r, room_w) = pipe()?;
        let (told_r, told_w) = pipe()?;
        let given = Given::new(vec![(export_w.into(), EXPORT_FD), (gate_r.into(), GATE_FD), (room_w.into(), ROOM_FD), (told_w.into(), TOLD_FD)]).map_err(|e| Error::wrap(Code::Io, e, "cannot make a pipe"))?;
        let moves = given.moves();
        // The watch ends a sandbox at its limit. One that starts processes faster than it is ended
        // meets this one, which macOS holds, but counts for the user as a whole.
        let most = spec.limits.pids.map(|pids| Ok::<_, Error>((users_processes()? as i64).saturating_add(pids.saturating_mul(2)) as libc::rlim_t)).transpose()?;
        let mut cmd = Command::new(SANDBOX_EXEC);
        cmd.args(args).env_clear().envs(env).current_dir("/").stdin(stdin(spec)?).stdout(Stdio::piped()).stderr(Stdio::piped());
        // SAFETY: the closure runs in the child between fork and exec, and calls only
        // async-signal-safe functions on memory the child owns.
        unsafe {
            cmd.pre_exec(move || {
                let mut processes = libc::rlimit { rlim_cur: 0, rlim_max: 0 };
                if libc::setpgid(0, 0) != 0 || libc::getrlimit(libc::RLIMIT_NPROC, &mut processes) != 0 {
                    return Err(io::Error::last_os_error());
                }
                let most = most.map_or(processes.rlim_cur, |most| most.min(processes.rlim_max));
                if libc::setrlimit(libc::RLIMIT_NPROC, &libc::rlimit { rlim_cur: most, rlim_max: most }) != 0 {
                    return Err(io::Error::last_os_error());
                }
                take(&moves)
            });
        }
        let watch = Arc::new(Watch::new(&self.slot.inside(), &self.slot.outside(), Some(gate_w))?);
        // An image as large as the disk has room by its own account when the disk has none left.
        let below = (spec.watch_room && spec.limits.scratch_bytes.is_none()).then(|| Room::watch(self.slot.root.clone().into())).transpose().map_err(|e| Error::wrap(Code::Io, e, "cannot tell the room on the disk"))?;
        let mut result = drive(cancel, spec, cmd, given, Reads { export: export_r, room: room_r, told: told_r }, watch.clone(), SANDBOX_EXEC)?;
        if spec.limits.scratch_bytes.is_none() {
            result.scratch_disk = Some(self.slot.root.clone().into());
        }
        if let (Some(below), Some(least)) = (below, &mut result.least_room) {
            *least = (*least).min(below.least().map_err(|e| Error::wrap(Code::Io, e, "cannot tell the room on the disk"))?);
        }
        if !watch.began() && result.ended().is_none() {
            return Err(Error::new(Code::UnsupportedHost, format!("macOS did not confine the command: sandbox-exec ended with status {}", result.exit_code)).with("check", "sandbox"));
        }
        Ok(result)
    }

    /// Runs the sandbox with nothing in it and checks from inside that its confinement holds (S05):
    /// no file or folder of the user's, no network, no process or service of the system's in reach, and a
    /// writable scratch no larger than asked for. Any of these failing is an unsupported host, named
    /// in the failure.
    pub fn probe(&self, cancel: &Cancel, limits: Limits) -> Result<Facts> {
        let fail = |msg: String| Error::new(Code::UnsupportedHost, format!("the sandbox does not hold: {msg}")).with("check", "sandbox");
        let listener = TcpListener::bind("127.0.0.1:0").map_err(|e| Error::wrap(Code::Io, e, "cannot listen for the sandbox's probe"))?;
        let port = listener.local_addr().map_err(|e| Error::wrap(Code::Io, e, "cannot listen for the sandbox's probe"))?.port();
        let home = std::env::home_dir().unwrap_or_else(|| "/Users".into());
        let command = vec![port.to_string(), std::process::id().to_string(), self.slot.outside().display().to_string(), home.display().to_string()];
        let (stdout, stderr) = (Arc::new(Mutex::new(Vec::<u8>::new())), Arc::new(Mutex::new(Vec::<u8>::new())));
        let spec = Spec { command, limits, stdout: Some(stdout.clone() as Sink), stderr: Some(stderr.clone() as Sink), ..Spec::default() };
        let res = self.run_as(cancel, &spec, true)?;
        let said = String::from_utf8_lossy(&stderr.lock().expect("the probe's output is never poisoned")).trim().to_string();
        if let Some(why) = res.ended() {
            return Err(fail(format!("its probe was ended: {why}")));
        }
        if res.exit_code != 0 {
            return Err(fail(format!("its probe exited with {} ({said})", res.exit_code)));
        }
        let f: Facts = serde_json::from_slice(&stdout.lock().expect("the probe's output is never poisoned")).map_err(|e| fail(format!("its probe's report does not parse: {e}")))?;
        if !f.reached.is_empty() {
            return Err(fail(format!("it reaches {}", f.reached.join(", "))));
        }
        if !f.scratch_writable {
            return Err(fail("its scratch is not writable".into()));
        }
        if let Some(most) = limits.scratch_bytes && !(1..=most).contains(&f.scratch_bytes) {
            return Err(fail(format!("its scratch holds {} bytes, and at most {most} were asked for", f.scratch_bytes)));
        }
        Ok(f)
    }
}

impl Confine for Sandbox {
    fn root(&self) -> &str {
        &self.slot.root
    }

    fn run(&self, cancel: &Cancel, spec: &Spec) -> Result<RunResult> {
        self.run_as(cancel, spec, false)
    }
}
