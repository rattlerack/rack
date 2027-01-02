//! rack install --system and rack uninstall --system: a program for the whole computer. root puts it in place and runs nothing of it; the
//! person who typed sudo builds it, in a rack of their own that has none of root's rights.

use std::ffi::{CStr, CString, OsString};
use std::io::Read;
use std::os::unix::ffi::OsStringExt;
use std::os::unix::fs::MetadataExt;
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::Duration;

use rack_failure::{Code, Error, Result};
use rack_programs::{Builder, Caller, builder};
use rack_workflow::{InstallOptions, InstallResult, NotTakenOver, UninstallResult, hand_over, hand_over_failure, install_for_all, take_over, uninstall_for_all, LeaveGiven};
use rack_transport::Cancel;

use crate::programs::{Given, of_project};
use crate::project::workflow_env;
use crate::speak::Session;

/// The option by which whoever installs a program lets it make user namespaces.
pub(crate) const NAMESPACES: &str = "allow-user-namespaces";

/// The person behind sudo.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Person {
    name: CString,
    uid: u32,
    gid: u32,
    home: PathBuf,
}

/// The variables that the person's rack is given of root's. The rest are root's own affair.
const PASSED: [&str; 16] = ["SSL_CERT_FILE", "SSL_CERT_DIR", "PATH", "TERM", "COLORTERM", "NO_COLOR", "LANG", "LC_ALL", "LC_CTYPE", "CI", "http_proxy", "https_proxy", "HTTPS_PROXY", "no_proxy", "NO_PROXY", "ALL_PROXY"];

fn euid() -> u32 {
    // SAFETY: geteuid has no preconditions and cannot fail.
    unsafe { libc::geteuid() }
}

/// The user of this number, as the system knows them.
fn person(uid: u32) -> Result<Person> {
    let mut buffer = vec![0u8; 64 << 10];
    // SAFETY: an all-zero passwd is a valid one to fill.
    let mut entry: libc::passwd = unsafe { std::mem::zeroed() };
    let mut found = std::ptr::null_mut();
    // SAFETY: every pointer is to a live value, and the buffer has the size given.
    let failed = unsafe { libc::getpwuid_r(uid, &mut entry, buffer.as_mut_ptr().cast(), buffer.len(), &mut found) };
    if failed != 0 || found.is_null() {
        return Err(Error::new(Code::InvalidArgument, format!("sudo names user {uid}, whom this system does not know")));
    }
    // SAFETY: the call filled the entry, whose strings lie in the buffer.
    let (name, home) = unsafe { (CStr::from_ptr(entry.pw_name).to_owned(), CStr::from_ptr(entry.pw_dir).to_bytes().to_vec()) };
    Ok(Person { name, uid, gid: entry.pw_gid, home: OsString::from_vec(home).into() })
}

/// Who builds, or why nobody can: `command` is what to type then.
fn who_builds(s: &Session, command: &str) -> Result<Option<Person>> {
    if cfg!(not(target_os = "linux")) {
        return Err(Error::new(Code::InvalidArgument, "--system is for Linux: on a Mac, every user installs a program for themselves"));
    }
    let behind = (s.ctx.getenv)("SUDO_UID").and_then(|u| u.to_str()?.parse().ok()).filter(|uid: &u32| *uid != 0);
    match builder(Caller { root: euid() == 0, behind: behind.is_some() }) {
        Builder::Nobody => Err(Error::new(Code::InvalidArgument, "only root can change what is installed for the whole computer").hint(format!("`{command}`"))),
        Builder::Root => Ok(None),
        Builder::Person => person(behind.expect("a person behind sudo")).map(Some),
    }
}

/// The command that gives root a copy of this rack that nobody else can change.
fn copies(rack: &Path) -> String {
    format!("sudo install -m 755 {} /usr/local/bin/rack", rack.display())
}

/// [`copies`] for the person who runs this rack, where root would refuse it.
pub(crate) fn copy_for_root(program: &std::result::Result<PathBuf, String>) -> Result<Option<String>> {
    let at = found(program)?;
    Ok(rack_project::written_by_others_than(0, &at)?.map(|_| copies(&at)))
}

/// Where a rack really lies.
fn found(program: &std::result::Result<PathBuf, String>) -> Result<PathBuf> {
    let at = program.clone().map_err(|e| Error::new(Code::Io, format!("rack cannot tell where it lies: {e}")))?;
    std::fs::canonicalize(&at).map_err(|e| Error::wrap(Code::Io, e, format!("cannot find {}", at.display())))
}

/// Refuses a rack that somebody else than root could have changed: root runs it.
fn check_own(program: &std::result::Result<PathBuf, String>) -> Result<PathBuf> {
    let at = found(program)?;
    match rack_project::written_by_others(&at)? {
        None => Ok(at),
        Some(open) => Err(Error::new(Code::InvalidArgument, format!("root runs this rack, and others could change it: {open}"))
            .hint(format!("give root a copy of its own, `{}`, and use that: `sudo /usr/local/bin/rack install --system ...`", copies(&at)))),
    }
}

/// The command by which root has the person's own rack build: with their rights, home and session, and nothing of root's.
fn as_person(rack: &Path, p: &Person, getenv: &dyn Fn(&str) -> Option<OsString>, args: &[String]) -> Command {
    let mut c = Command::new(rack);
    c.args(args).env_clear().env("HOME", &p.home).env("USER", p.name.to_string_lossy().as_ref()).env("LOGNAME", p.name.to_string_lossy().as_ref());
    for name in PASSED {
        if let Some(value) = getenv(name) {
            c.env(name, value);
        }
    }
    // By this it finds the person's systemd, which gives the build a scope of its own.
    let session = PathBuf::from(format!("/run/user/{}", p.uid));
    if std::fs::metadata(&session).is_ok_and(|m| m.uid() == p.uid) {
        c.env("XDG_RUNTIME_DIR", session);
    }
    let (name, uid, gid) = (p.name.clone(), p.uid, p.gid);
    // SAFETY: between fork and exec only calls to the system are made, on values that were made before.
    unsafe {
        c.pre_exec(move || {
            // The groups first: without root's rights they cannot be changed. All three forms of each number go with these calls.
            if libc::initgroups(name.as_ptr(), gid as _) != 0 || libc::setgid(gid) != 0 || libc::setuid(uid) != 0 {
                return Err(std::io::Error::last_os_error());
            }
            // Nobody gets root back.
            if uid != 0 && libc::setuid(0) == 0 {
                return Err(std::io::Error::from_raw_os_error(libc::EPERM));
            }
            Ok(())
        });
    }
    c
}

/// What `take` makes of all that the person's rack writes of what it built, and the status that this ended with. It has said on the terminal what it
/// did, but where root's answers in records alone, which then has why it failed too.
fn built_by<T>(cancel: &Cancel, json: bool, mut c: Command, take: impl FnOnce(&mut dyn Read) -> T) -> Result<(T, i32)> {
    let failed = |e| Error::wrap(Code::Io, e, "cannot start the build as the person behind sudo");
    let mut child = c.stdin(Stdio::inherit()).stdout(Stdio::piped()).stderr(if json { Stdio::null() } else { Stdio::inherit() }).spawn().map_err(failed)?;
    let mut out = child.stdout.take().expect("its output is a pipe");
    std::thread::scope(|threads| {
        let ends = threads.spawn(move || {
            let mut told = false;
            loop {
                if let Some(status) = child.try_wait()? {
                    return Ok(status);
                }
                if cancel.is_cancelled() && !told {
                    told = true;
                    // SAFETY: kill reads no memory, and the child is not waited for yet, so that its number is nobody else's.
                    unsafe { libc::kill(child.id() as i32, libc::SIGTERM) };
                }
                std::thread::sleep(Duration::from_millis(20));
            }
        });
        let taken = take(&mut out);
        // It waits for no reader that is gone.
        drop(out);
        let status = ends.join().map_err(|_| Error::new(Code::Internal, "the end of the build could not be told"))?.map_err(failed)?;
        Ok((taken, status.code().unwrap_or(1)))
    })
}

/// What came of an install for the whole computer.
pub(crate) enum Installed {
    Done(Box<InstallResult>, LeaveGiven),
    /// It failed, as the person's rack has said, which ended with this status.
    Told(i32),
}

/// Installs the program `given`, or that of the project `path`, for the whole computer.
pub(crate) fn install(s: &Session, given: Option<&str>, path: Option<&Path>, opts: InstallOptions) -> Result<Installed> {
    let namespaces = s.line.on(NAMESPACES);
    let of = path.map_or_else(|| given.unwrap_or("NAME").to_string(), |p| of_project(&p.to_string_lossy(), s.line.one("bin")));
    let who = who_builds(s, &Given::to(s.line).command(&of))?;
    let rack = check_own(&s.ctx.program)?;
    let e = workflow_env(s.ctx, s.manager()?)?;
    let built = match who {
        // root is alone here: the build runs with its rights, as any other of root's does.
        None => crate::programs::built(s, given, path, InstallOptions { hand_over: true, ..opts })?,
        Some(person) => {
            let mut args = vec!["install".to_string(), "--hand-over".into()];
            args.extend(path.map(|p| vec!["--path".into(), p.to_string_lossy().into_owned()]).unwrap_or_default());
            args.extend(s.line.one("bin").map(|bin| vec!["--bin".into(), bin.into()]).unwrap_or_default());
            args.extend(s.line.one("toolchain").map(|id| vec!["--toolchain".into(), id.into()]).unwrap_or_default());
            args.extend(given.map(String::from));
            for (flag, on) in [("--verify", opts.verify), ("--force", opts.force), ("--offline", opts.offline), ("-q", s.global.asked.json)] {
                args.extend(on.then(|| flag.to_string()));
            }
            s.progress.note(format!("{} builds it, without root's rights", person.name.to_string_lossy()));
            match built_by(s.ctx.cancel, s.global.asked.json, as_person(&rack, &person, s.ctx.getenv, &args), |out| take_over(&e, out))? {
                (Ok(built), _) => built,
                (Err(NotTakenOver::Sent(_)), status) if status != 0 && !s.global.asked.json => return Ok(Installed::Told(status)),
                (Err(NotTakenOver::Sent(why) | NotTakenOver::Here(why)), _) => return Err(why),
            }
        }
    };
    let (r, leave) = install_for_all(&e, built, namespaces)?;
    Ok(Installed::Done(Box::new(r), leave))
}

pub(crate) fn uninstall(s: &Session, name: &str) -> Result<UninstallResult> {
    who_builds(s, &format!("sudo rack uninstall --system {name}"))?;
    uninstall_for_all(&workflow_env(s.ctx, s.manager()?)?, name)
}

/// Builds as the rack that root started for it, and writes what was built, or why it was not, to standard output. Its status is what it returns.
pub(crate) fn build_and_hand_over(s: &Session, given: Option<&str>, path: Option<&Path>, opts: InstallOptions) -> Result<i32> {
    let out = |write: &dyn Fn(&mut dyn std::io::Write) -> Result<()>| write(&mut *s.ctx.stdout.lock().unwrap_or_else(|e| e.into_inner()));
    match crate::programs::built(s, given, path, InstallOptions { hand_over: true, ..opts }) {
        Ok(r) => out(&|to| hand_over(to, &r)).map(|()| 0),
        Err(e) => {
            // root's rack may be gone: the failure is told all the same.
            let _ = out(&|to| hand_over_failure(to, &e));
            Err(e)
        }
    }
}

#[cfg(test)]
#[path = "system_test.rs"]
mod system_test;
