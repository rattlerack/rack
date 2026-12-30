//! Which programs run on this computer, by the files they were started from.

use std::io;
use std::path::{Path, PathBuf};

/// Whether a program runs from `dir`, the folder of a version of the program `name`. `running` is what [`executables`] gave.
///
/// It is for a version that no command leads to: the look at its files, for a moment, keeps them from being started.
pub fn runs_from(dir: &Path, name: &str, running: &[PathBuf]) -> io::Result<bool> {
    Ok(running.iter().any(|exe| exe.starts_with(dir)) || executed(dir, name)?)
}

/// Whether a process executes a file in `dir`, one among them that hides from the other processes of its user, as a program
/// may that holds secrets: Linux opens no file for writing that is being executed, whoever asks.
#[cfg(target_os = "linux")]
fn executed(dir: &Path, name: &str) -> io::Result<bool> {
    use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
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
        } else if meta.is_file() && meta.permissions().mode() & 0o111 != 0 {
            match std::fs::OpenOptions::new().write(true).custom_flags(libc::O_NOFOLLOW).open(&at) {
                Err(e) if e.kind() == io::ErrorKind::ExecutableFileBusy => return Ok(true),
                // Somebody took the right to write it: then only its process can tell.
                Err(e) if e.kind() != io::ErrorKind::PermissionDenied => return Err(e),
                _ => {}
            }
        }
    }
    Ok(false)
}

/// macOS names the file of every process of the user, hidden or not.
#[cfg(target_os = "macos")]
fn executed(_: &Path, _: &str) -> io::Result<bool> {
    Ok(false)
}

/// The executable of every process that this user may look at.
#[cfg(target_os = "linux")]
pub fn executables() -> io::Result<Vec<PathBuf>> {
    let mut found = vec![];
    for e in std::fs::read_dir("/proc")? {
        let e = e?;
        if e.file_name().to_string_lossy().bytes().all(|b| b.is_ascii_digit())
            // A process may end meanwhile, be another user's, or hide.
            && let Ok(exe) = std::fs::read_link(e.path().join("exe"))
        {
            found.push(exe);
        }
    }
    Ok(found)
}

/// The executable of every process that this user may look at.
#[cfg(target_os = "macos")]
pub fn executables() -> io::Result<Vec<PathBuf>> {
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
    Ok(pids.into_iter().filter_map(path).collect())
}
