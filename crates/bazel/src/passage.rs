//! Whether the sandbox can use a file of the host. Root's bubblewrap has given up its capabilities, so a folder that
//! another user keeps closed, which root itself passes, stops it.

use std::path::Path;

use rack_failure::Result;

/// Refuses a folder or a program of the host that the sandbox cannot use, and names what is closed to it. What is not
/// there is no concern of this check: whoever uses it says so.
#[cfg(target_os = "linux")]
pub fn check_passage(path: &Path) -> Result<()> {
    match linux::closed(path)? {
        Some(at) => Err(linux::refusal(path, &at)),
        None => Ok(()),
    }
}

/// On a Mac root keeps its rights in the sandbox, and no folder that rack passes stops it.
#[cfg(target_os = "macos")]
pub fn check_passage(_: &Path) -> Result<()> {
    Ok(())
}

#[cfg(target_os = "linux")]
mod linux {
    use std::ffi::CString;
    use std::fs;
    use std::io;
    use std::os::unix::ffi::OsStrExt;
    use std::os::unix::fs::MetadataExt;
    use std::path::{Path, PathBuf};

    use rack_failure::{Code, Error, Result};

    /// The third version of capset's interface, whose sets are of 64 bits, each in two halves.
    const CAPABILITY_VERSION: u32 = 0x2008_0522;

    #[repr(C)]
    struct Header {
        version: u32,
        pid: libc::c_int,
    }

    /// Gives up every capability of this thread, and of no other: a thread's are its own.
    fn give_up_capabilities() -> io::Result<()> {
        let header = Header { version: CAPABILITY_VERSION, pid: 0 };
        let none = [0u32; 6];
        // SAFETY: the header and the two times three words are what this version of the call reads, and live for it.
        match unsafe { libc::syscall(libc::SYS_capset, &raw const header, none.as_ptr()) } {
            0 => Ok(()),
            _ => Err(io::Error::last_os_error()),
        }
    }

    /// The first of the path's folders, from the top, and then the path itself, that this thread may not use.
    fn first_closed(path: &Path) -> io::Result<Option<PathBuf>> {
        let mut all: Vec<&Path> = path.ancestors().collect();
        all.reverse();
        for at in all {
            // The sandbox lists the folder that it is given, and passes those above.
            let how = if at == path && at.is_dir() { libc::R_OK | libc::X_OK } else { libc::X_OK };
            let name = CString::new(at.as_os_str().as_bytes())?;
            // SAFETY: the name is a NUL-terminated string that lives for the call.
            if unsafe { libc::access(name.as_ptr(), how) } != 0 && io::Error::last_os_error().raw_os_error() == Some(libc::EACCES) {
                return Ok(Some(at.to_path_buf()));
            }
        }
        Ok(None)
    }

    /// [`first_closed`] for a thread without capabilities, as the sandbox is: the kernel itself answers, access lists included.
    fn closed_without_capabilities(path: &Path) -> Result<Option<PathBuf>> {
        std::thread::scope(|s| s.spawn(|| give_up_capabilities().and_then(|()| first_closed(path))).join())
            .expect("the check does not panic")
            .map_err(|e| Error::wrap(Code::Io, e, format!("cannot find out whether the sandbox can use {}", path.display())))
    }

    /// What is closed to the sandbox on the way to `path`, or `path` itself. For a link it is what is closed on the way
    /// to where that leads, where this process can see it.
    pub(super) fn closed(path: &Path) -> Result<Option<PathBuf>> {
        let Some(at) = closed_without_capabilities(path)? else { return Ok(None) };
        match fs::canonicalize(&at) {
            Ok(real) if real != at => Ok(Some(closed_without_capabilities(&real)?.unwrap_or(at))),
            _ => Ok(Some(at)),
        }
    }

    pub(super) fn refusal(path: &Path, at: &Path) -> Error {
        // SAFETY: getuid has no preconditions and cannot fail.
        let me = unsafe { libc::getuid() };
        let owner = fs::metadata(at).ok().map(|m| (m.uid(), m.mode() & 0o777));
        Error::new(Code::UnsupportedHost, text(path, at, owner, me)).with("check", "sandbox").with("closed", at.display().to_string())
    }

    /// The refusal of `path` for `at`, whose owner and mode are given where they can be read, to the user `me`.
    fn text(path: &Path, at: &Path, owner: Option<(u32, u32)>, me: u32) -> String {
        let what = if path == at { format!("{}, which is closed to it", path.display()) } else { format!("{}, as {} is closed to it", path.display(), at.display()) };
        let (whose, to_do) = match owner {
            Some((uid, mode)) if uid == me => (format!(" (yours, mode {mode:o})"), format!("open it to yourself with `chmod u+rx {}`", at.display())),
            Some((uid, mode)) => {
                let owner = rack_project::user_name(uid);
                (format!(" (of {owner}, mode {mode:o})"), format!("run rack as {owner}, or keep {} where other users may pass", path.display()))
            }
            None => (String::new(), format!("run rack as its owner, or keep {} where other users may pass", path.display())),
        };
        let root = if me == 0 { ". Root passes such a folder, and its sandbox, which has none of root's rights, does not" } else { "" };
        format!("the sandbox cannot use {what}{whose}{root}: {to_do}")
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        #[test]
        fn a_refusal_names_the_folder_its_owner_and_what_to_do() {
            let (rack, home) = (Path::new("/home/apt/bin/rack"), Path::new("/home/apt"));
            assert_eq!(
                text(rack, home, Some((123_456, 0o750)), 0),
                "the sandbox cannot use /home/apt/bin/rack, as /home/apt is closed to it (of user 123456, mode 750). Root passes such a folder, and its sandbox, which has none of root's rights, does not: run rack as user 123456, or keep /home/apt/bin/rack where other users may pass"
            );
            assert_eq!(text(home, home, Some((7, 0o600)), 7), "the sandbox cannot use /home/apt, which is closed to it (yours, mode 600): open it to yourself with `chmod u+rx /home/apt`");
        }
    }
}
