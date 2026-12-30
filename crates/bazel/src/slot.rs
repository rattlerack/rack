//! Where a sandbox lies on a Mac: a folder of this user's own, `N` under one base, which one sandbox
//! holds at a time. The lowest free one is taken, so that a build finds the same paths as the one
//! before it. It holds links to the host folders that the command reads, the disk image that holds
//! what it writes, and the two marks by which rack finds the sandbox's processes. What a rack that was
//! killed left in it, processes and disk, is ended and removed by the next that takes it.

use std::ffi::{CStr, OsStr};
use std::fs::{self, DirBuilder, File, OpenOptions, TryLockError};
use std::io;
use std::os::unix::fs::{DirBuilderExt, MetadataExt, OpenOptionsExt, symlink};
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::OnceLock;
use std::time::Duration;

use rack_failure::{Code, Error, Result};

use crate::spec::SCRATCH_PATH;

/// The base folder's name, in the folder for temporary files that macOS keeps for each user.
const BASE: &str = "rack-sandbox";

/// The most sandboxes one user has at once.
const SLOTS: usize = 64;

/// The program that makes, attaches and detaches disk images.
const HDIUTIL: &str = "/usr/bin/hdiutil";

/// The base folder, not from the environment: whoever sets TMPDIR does not choose it.
fn base() -> Option<&'static str> {
    static FOUND: OnceLock<Option<String>> = OnceLock::new();
    let find = || {
        let mut buf = [0 as libc::c_char; libc::PATH_MAX as usize];
        // SAFETY: buf is a buffer of the length given, which confstr ends with a NUL when it fits.
        let n = unsafe { libc::confstr(libc::_CS_DARWIN_USER_TEMP_DIR, buf.as_mut_ptr(), buf.len()) };
        if n == 0 || n > buf.len() {
            return None;
        }
        // SAFETY: confstr wrote a NUL-terminated string that fits.
        let dir = unsafe { CStr::from_ptr(buf.as_ptr()) }.to_str().ok()?;
        fs::canonicalize(dir).ok()?.join(BASE).to_str().map(String::from)
    };
    FOUND.get_or_init(find).as_deref()
}

/// A path in a slot without the slot's folder; `None` for a path elsewhere.
pub(crate) fn strip(path: &str) -> Option<&str> {
    let rest = path.strip_prefix(base()?)?.strip_prefix('/')?;
    let inside = rest.trim_start_matches(|c: char| c.is_ascii_digit());
    (inside.len() < rest.len() && inside.starts_with('/')).then_some(inside)
}

fn unsupported(why: String) -> Error {
    Error::new(Code::UnsupportedHost, why).with("check", "sandbox")
}

/// One slot, held until it is dropped.
#[derive(Debug)]
pub(crate) struct Slot {
    pub root: String,
    /// Locked for as long as it is open.
    _lock: File,
}

impl Slot {
    /// Takes the lowest free slot. Whoever takes it clears it before use.
    pub(crate) fn take() -> Result<Slot> {
        let base = Path::new(base().ok_or_else(|| unsupported("macOS names no folder for this user's temporary files".into()))?);
        let made = |e: io::Error| Error::wrap(Code::Io, e, format!("cannot make {}", base.display()));
        DirBuilder::new().recursive(true).mode(0o700).create(base).map_err(made)?;
        let info = fs::symlink_metadata(base).map_err(made)?;
        // SAFETY: getuid has no preconditions and cannot fail.
        if !info.is_dir() || info.uid() != unsafe { libc::getuid() } || info.mode() & 0o077 != 0 {
            return Err(unsupported(format!("{} is not a folder of this user's alone", base.display())));
        }
        for n in 0..SLOTS {
            let at = base.join(format!("{n}.lock"));
            let failed = |e: io::Error| Error::wrap(Code::Io, e, format!("cannot lock {}", at.display()));
            let lock = OpenOptions::new().create(true).truncate(false).write(true).mode(0o600).open(&at).map_err(failed)?;
            match lock.try_lock() {
                Ok(()) => {}
                Err(TryLockError::WouldBlock) => continue,
                Err(TryLockError::Error(e)) => return Err(failed(e)),
            }
            let dir = base.join(n.to_string());
            DirBuilder::new().recursive(true).mode(0o700).create(&dir).map_err(made)?;
            let slot = Slot { root: format!("{}/{n}", base.display()), _lock: lock };
            for mark in [slot.inside(), slot.outside()] {
                File::create(&mark).map_err(made)?;
            }
            return Ok(slot);
        }
        Err(Error::new(Code::Internal, format!("{SLOTS} sandboxes of this user's run already")))
    }

    fn at(&self, name: &str) -> PathBuf {
        Path::new(&self.root).join(name)
    }

    /// The file that the sandbox's processes may read, and no other sandbox's.
    pub(crate) fn inside(&self) -> PathBuf {
        self.at("inside")
    }

    /// The file beside it that the sandbox's processes may not read.
    pub(crate) fn outside(&self) -> PathBuf {
        self.at("outside")
    }

    pub(crate) fn scratch(&self) -> PathBuf {
        PathBuf::from(format!("{}{SCRATCH_PATH}", self.root))
    }

    fn image(&self) -> PathBuf {
        self.at("disk.sparseimage")
    }

    /// Whether a disk is attached at the scratch.
    pub(crate) fn attached(&self) -> bool {
        let device = |p: &Path| fs::symlink_metadata(p).map(|m| m.dev()).ok();
        let scratch = device(&self.scratch());
        scratch.is_some() && scratch != device(Path::new(&self.root))
    }

    /// Links the host folders to their paths inside, and attaches an empty disk at the scratch: of `bytes`, or as large as the disk
    /// that holds its image, which takes from that only what is written.
    pub(crate) fn fill(&self, folders: &[(&Path, String)], bytes: Option<i64>) -> Result<()> {
        let failed = |e: io::Error| Error::wrap(Code::Io, e, format!("cannot prepare {}", self.root));
        let bytes = match bytes {
            Some(bytes) => bytes,
            None => crate::init::disk_bytes(Path::new(&self.root)).map_err(failed)? as i64,
        };
        for (host, inside) in folders {
            let link = PathBuf::from(format!("{}{inside}", self.root));
            DirBuilder::new().recursive(true).mode(0o700).create(link.parent().expect("a path inside lies in a folder")).map_err(failed)?;
            symlink(host, link).map_err(failed)?;
        }
        DirBuilder::new().recursive(true).mode(0o700).create(self.scratch()).map_err(failed)?;
        // Formatting a disk takes longer than all the rest, so an empty one is kept, and copied: on
        // the user's disk a copy shares its blocks.
        let blank = self.at(&format!("blank-{bytes}.sparseimage"));
        if !blank.exists() {
            for e in fs::read_dir(&self.root).map_err(failed)?.flatten() {
                if e.file_name().to_string_lossy().starts_with("blank-") {
                    fs::remove_file(e.path()).map_err(failed)?;
                }
            }
            let new = self.at("new.sparseimage");
            let _ = fs::remove_file(&new);
            let sectors = (bytes / 512).to_string();
            hdiutil(&["create".as_ref(), "-sectors".as_ref(), sectors.as_ref(), "-type".as_ref(), "SPARSE".as_ref(), "-fs".as_ref(), "Case-sensitive APFS".as_ref(), "-volname".as_ref(), BASE.as_ref(), new.as_os_str()])?;
            fs::rename(&new, &blank).map_err(failed)?;
        }
        fs::copy(&blank, self.image()).map_err(failed)?;
        let flags = ["attach", "-nobrowse", "-noverify", "-noautofsck", "-noautoopen", "-owners", "on", "-mountpoint"];
        let (scratch, image) = (self.scratch(), self.image());
        let args: Vec<&OsStr> = flags.iter().map(OsStr::new).chain([scratch.as_os_str(), image.as_os_str()]).collect();
        hdiutil(&args)?;
        if !self.attached() {
            return Err(unsupported(format!("macOS attached no disk at {}", scratch.display())));
        }
        Ok(())
    }

    /// Detaches the disk, and removes it and the links, once the sandbox's processes have `ended`. With one
    /// left the disk stays: the folder below it is the user's disk, without a bound, and the process may
    /// write at that path.
    pub(crate) fn empty(&self, ended: Result<()>) -> Result<()> {
        if let Err(e) = ended {
            let left = if self.attached() { format!("the disk that they may write stays attached at {}, and nothing else is run there. The next rack tries again to end them", self.scratch().display()) } else { "no disk is attached for them to write".into() };
            return Err(Error::new(e.code, format!("{e}; {left}")).with("sandbox", self.root.as_str()));
        }
        let failed = |e: io::Error| Error::wrap(Code::Io, e, format!("cannot clear {}", self.root));
        // The system itself may hold a new disk for a moment, to look at it.
        for left in (0..20).rev() {
            if !self.attached() {
                break;
            }
            match hdiutil(&["detach".as_ref(), "-force".as_ref(), self.scratch().as_os_str()]) {
                Err(e) if left == 0 => return Err(e),
                Err(_) => std::thread::sleep(Duration::from_millis(250)),
                Ok(()) => {}
            }
        }
        for e in fs::read_dir(&self.root).map_err(failed)? {
            let e = e.map_err(failed)?;
            let name = e.file_name().to_string_lossy().into_owned();
            if name.starts_with("blank-") || ["inside", "outside"].contains(&name.as_str()) {
                continue;
            }
            // The scratch is an empty folder without its disk, and `given` holds links alone.
            match e.file_type().map_err(failed)?.is_dir() {
                true if name == "given" => fs::remove_dir_all(e.path()),
                true => fs::remove_dir(e.path()),
                false => fs::remove_file(e.path()),
            }
            .map_err(failed)?;
        }
        Ok(())
    }
}

/// Runs hdiutil, out of the terminal's foreground, whose Ctrl-C is not meant for it.
fn hdiutil(args: &[&OsStr]) -> Result<()> {
    let ran = Command::new(HDIUTIL).args(args).env_clear().env("PATH", "/usr/bin:/bin:/usr/sbin:/sbin").current_dir("/").stdin(Stdio::null()).process_group(0).output();
    let what = args[0].to_string_lossy();
    match ran {
        Err(e) => Err(unsupported(format!("cannot run {HDIUTIL}: {e}"))),
        Ok(out) if !out.status.success() => Err(Error::new(Code::Io, format!("macOS cannot {what} the disk image that holds a sandbox's files: {}", String::from_utf8_lossy(&out.stderr).trim()))),
        Ok(_) => Ok(()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_path_in_a_slot_is_named_without_it() {
        let base = base().unwrap();
        assert!(!base.contains("//") && base.ends_with("/rack-sandbox"), "{base}");
        for (path, want) in [("0/scratch/x", Some("/scratch/x")), ("12/given/own", Some("/given/own")), ("0", None), ("0.lock", None), ("/scratch", None), ("x/scratch", None)] {
            assert_eq!(strip(&format!("{base}/{path}")), want, "{path}");
        }
        assert_eq!(strip("/elsewhere/rack-sandbox/0/scratch/x"), None);
        // A message names the project's files as the user knows them.
        let said = format!("error: x\n --> {base}/0/scratch/workspace/src/lib.rt:2:1, file://{base}/3/toolchain/lib/std");
        assert_eq!(crate::report::plain(&said), "error: x\n --> src/lib.rt:2:1, TOOLCHAIN/lib/std");
    }

    // A process that could not be ended has the disk to write to, and not the folder that it is attached at.
    #[test]
    fn a_disk_stays_while_a_process_may_write_it() {
        let slot = Slot::take().unwrap();
        slot.empty(Ok(())).unwrap();
        slot.fill(&[], Some(64 << 20)).unwrap();
        let e = slot.empty(Err(Error::new(Code::Internal, "1 processes outlived it"))).unwrap_err();
        assert!(slot.attached() && e.to_string().contains("1 processes outlived it") && e.to_string().contains("stays attached at"), "{e}");
        slot.empty(Ok(())).unwrap();
        assert!(!slot.attached() && !slot.scratch().exists());
    }

    // The lowest free one is taken, and never one that is held.
    #[test]
    fn a_slot_is_one_sandboxs_at_a_time() {
        let (first, second) = (Slot::take().unwrap(), Slot::take().unwrap());
        assert_ne!(first.root, second.root);
        let freed = first.root.clone();
        drop(first);
        assert_ne!(Slot::take().unwrap().root, second.root, "{freed} is free");
    }
}
