//! Which programs run on this computer, by the files they were started from.

use std::io;
use std::path::PathBuf;

/// The executable of every process that this user may look at.
#[cfg(target_os = "linux")]
pub fn executables() -> io::Result<Vec<PathBuf>> {
    let mut found = vec![];
    for e in std::fs::read_dir("/proc")? {
        let e = e?;
        if e.file_name().to_string_lossy().bytes().all(|b| b.is_ascii_digit())
            // A process may end meanwhile, or be another user's.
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
