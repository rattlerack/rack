//! Whether a program runs from a folder: what the system tells of the processes there are, and of the files that they execute.

use std::io;
use std::path::{Path, PathBuf};

use crate::decide::Signs;

/// What there is to know of the processes of this computer, before any folder is looked at.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Processes {
    /// The executable of every process that this user may look at.
    pub seen: Vec<PathBuf>,
    /// Whether a process of this user hides which one it has.
    pub hidden: bool,
    /// Whether this system refuses to have a file written that is being executed.
    pub refuses: bool,
}

impl Processes {
    /// The signs of a program that runs from `dir`, the folder of a version of the program `name`.
    ///
    /// It is for a version that no command leads to: the look at its files, for a moment, keeps them from being started.
    pub fn signs(&self, dir: &Path, name: &str) -> io::Result<Signs> {
        let seen = self.seen.iter().any(|exe| exe.starts_with(dir));
        Ok(Signs { seen, busy: !seen && executed(dir, name)?, refuses: self.refuses, hidden: self.hidden })
    }
}

/// Whether Linux refuses to have this file written, since a process executes it; none where it is not this user's to write.
#[cfg(target_os = "linux")]
fn is_busy(file: &Path) -> io::Result<Option<bool>> {
    use std::os::unix::fs::OpenOptionsExt;
    match std::fs::OpenOptions::new().write(true).custom_flags(libc::O_NOFOLLOW).open(file) {
        Ok(_) => Ok(Some(false)),
        Err(e) if e.kind() == io::ErrorKind::ExecutableFileBusy => Ok(Some(true)),
        Err(e) if matches!(e.kind(), io::ErrorKind::PermissionDenied | io::ErrorKind::ReadOnlyFilesystem) => Ok(None),
        Err(e) => Err(e),
    }
}

/// Whether a process executes a file in `dir`, one among them that hides: Linux refuses to have such a file written, whoever asks.
#[cfg(target_os = "linux")]
fn executed(dir: &Path, name: &str) -> io::Result<bool> {
    use std::os::unix::fs::PermissionsExt;
    // The command first: while it runs, no file that it may yet start is touched.
    let mut left = vec![dir.to_path_buf(), dir.join(name)];
    while let Some(at) = left.pop() {
        let meta = match std::fs::symlink_metadata(&at) {
            Err(e) if e.kind() == io::ErrorKind::NotFound => continue,
            meta => meta?,
        };
        if meta.is_dir() {
            for e in std::fs::read_dir(&at)? {
                left.push(e?.path());
            }
        } else if meta.is_file() && meta.permissions().mode() & 0o111 != 0 && is_busy(&at)? == Some(true) {
            return Ok(true);
        }
    }
    Ok(false)
}

/// Whether the Linux of this name refuses to have a file written that is being executed. All do but 6.11 to 6.11.10, 6.12 and 6.12.1: the
/// kernel's commit 2a010c412853 ended it, and 3b832035387f brought it back. A distribution that brought it back in a kernel that it still
/// calls by one of these numbers is not known by this.
#[cfg(any(target_os = "linux", test))]
pub(crate) fn linux_refuses(release: &str) -> bool {
    let mut numbers = release.trim().split(|c: char| !c.is_ascii_digit()).map(|n| n.parse::<u64>().ok());
    let mut next = || numbers.next().flatten();
    match (next(), next(), next()) {
        (Some(6), Some(11), patch) => patch.is_some_and(|p| p >= 11),
        (Some(6), Some(12), patch) => patch.is_some_and(|p| p >= 2),
        (Some(_), Some(_), _) => true,
        _ => false,
    }
}

/// Tries it with the one file that is surely being executed, this program's own; where that is not this user's to write, as after an install
/// by a package manager, the kernel's name has to do.
#[cfg(target_os = "linux")]
fn refuses() -> io::Result<bool> {
    let tried = std::fs::read_link("/proc/self/exe").and_then(|own| is_busy(&own)).unwrap_or_default();
    match tried {
        Some(busy) => Ok(busy),
        None => Ok(linux_refuses(&std::fs::read_to_string("/proc/sys/kernel/osrelease")?)),
    }
}

#[cfg(target_os = "linux")]
pub fn processes() -> io::Result<Processes> {
    // SAFETY: getuid has no preconditions and cannot fail.
    let own = unsafe { libc::getuid() };
    let mut all = Processes { seen: vec![], hidden: false, refuses: refuses()? };
    for e in std::fs::read_dir("/proc")? {
        let e = e?;
        if !e.file_name().to_string_lossy().bytes().all(|b| b.is_ascii_digit()) {
            continue;
        }
        match std::fs::read_link(e.path().join("exe")) {
            Ok(exe) => all.seen.push(exe),
            // Another user's, or one that hides. Whose it is, everybody may read.
            Err(e_) if e_.kind() == io::ErrorKind::PermissionDenied => {
                let status = std::fs::read_to_string(e.path().join("status")).unwrap_or_default();
                let uid = status.lines().find_map(|l| l.strip_prefix("Uid:")).and_then(|l| l.split_whitespace().next()).and_then(|n| n.parse().ok());
                all.hidden |= uid == Some(own);
            }
            // It has ended meanwhile, or is the kernel's own.
            Err(_) => {}
        }
    }
    Ok(all)
}

/// macOS names the file of every process of the user: none hides.
#[cfg(target_os = "macos")]
fn executed(_: &Path, _: &str) -> io::Result<bool> {
    Ok(false)
}

#[cfg(target_os = "macos")]
pub fn processes() -> io::Result<Processes> {
    use std::os::unix::ffi::OsStringExt;
    // SAFETY: with no buffer, the call gives the number of processes.
    let count = unsafe { libc::proc_listallpids(std::ptr::null_mut(), 0) };
    if count < 0 {
        return Err(io::Error::last_os_error());
    }
    // Room for those that start meanwhile.
    let mut pids: Vec<libc::pid_t> = vec![0; count as usize + 256];
    // SAFETY: the buffer has the size given, in bytes.
    let count = unsafe { libc::proc_listallpids(pids.as_mut_ptr().cast(), (pids.len() * size_of::<libc::pid_t>()) as libc::c_int) };
    if count < 0 {
        return Err(io::Error::last_os_error());
    }
    pids.truncate(count as usize);
    let path = |pid: libc::pid_t| {
        let mut buffer = vec![0u8; libc::PROC_PIDPATHINFO_MAXSIZE as usize];
        // SAFETY: the buffer has the size given.
        let len = unsafe { libc::proc_pidpath(pid, buffer.as_mut_ptr().cast(), buffer.len() as u32) };
        buffer.truncate(usize::try_from(len).ok().filter(|n| *n > 0)?);
        Some(PathBuf::from(std::ffi::OsString::from_vec(buffer)))
    };
    Ok(Processes { seen: pids.into_iter().filter_map(path).collect(), hidden: false, refuses: false })
}
