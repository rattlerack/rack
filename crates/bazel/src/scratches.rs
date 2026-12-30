//! Where a sandbox's scratch lies on Linux when nothing bounds it: a folder of its own on the disk, under one that rack keeps
//! for them. It is locked for as long as the sandbox is there, and goes with it. A rack that was killed leaves its folder,
//! which the next that makes one removes.

use std::fs::{self, DirBuilder};
use std::io;
use std::os::unix::fs::DirBuilderExt;
use std::path::{Path, PathBuf};
use std::time::Duration;

use rack_failure::{Code, Error, Result};
use rack_project::{Lock, acquire, ensure_private_dir, remove_tree};

/// What ends the name of a folder's lock, which lies beside it.
const LOCK: &str = ".lock";

/// The folder of one sandbox.
#[derive(Debug)]
pub(crate) struct Folder {
    pub dir: PathBuf,
    held: Lock,
}

fn io_err(what: &str, path: &Path) -> impl FnOnce(io::Error) -> Error {
    let what = format!("cannot {what} {}", path.display());
    move |e| Error::wrap(Code::Io, e, what)
}

fn lock_of(dir: &Path) -> PathBuf {
    let mut name = dir.as_os_str().to_os_string();
    name.push(LOCK);
    name.into()
}

/// Removes the folders under `all` that no sandbox has any more.
fn clear(all: &Path) -> Result<()> {
    for e in fs::read_dir(all).map_err(io_err("read", all))? {
        let dir = e.map_err(io_err("read", all))?.path();
        if dir.to_string_lossy().ends_with(LOCK) {
            continue;
        }
        match acquire(&lock_of(&dir), Some(Duration::ZERO)) {
            Ok(held) => Folder { dir, held }.remove()?,
            Err(e) if e.code == Code::Locked => {}
            Err(e) => return Err(e),
        }
    }
    Ok(())
}

impl Folder {
    /// A new, empty one under `all`.
    pub(crate) fn new(all: &Path) -> Result<Folder> {
        use std::hash::{BuildHasher, Hasher};
        ensure_private_dir(all)?;
        clear(all)?;
        loop {
            let dir = all.join(format!("{:016x}", std::hash::RandomState::new().build_hasher().finish()));
            // Locked before it is there, so that no other rack takes it for one that was left.
            let held = acquire(&lock_of(&dir), Some(Duration::ZERO))?;
            match DirBuilder::new().mode(0o700).create(&dir) {
                Ok(()) => return Ok(Folder { dir, held }),
                Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {}
                Err(e) => {
                    let _ = held.remove();
                    return Err(io_err("make", &dir)(e));
                }
            }
        }
    }

    /// Removes it with all that is in it, once the sandbox's processes have ended.
    pub(crate) fn remove(self) -> Result<()> {
        remove_tree(&self.dir).map_err(io_err("remove", &self.dir))?;
        self.held.remove()
    }
}

#[cfg(test)]
mod tests {
    use std::os::unix::fs::PermissionsExt;

    use super::*;

    // What a killed rack left goes, a read-only folder in it too, and what another holds stays.
    #[test]
    fn a_folder_that_was_left_goes_and_one_in_use_stays() {
        let all = std::env::temp_dir().join(format!("rack-scratches-{}", std::process::id()));
        let _ = remove_tree(&all);
        let held = Folder::new(&all).unwrap();
        let left = Folder::new(&all).unwrap();
        fs::create_dir(left.dir.join("closed")).unwrap();
        fs::write(left.dir.join("closed/file"), "x").unwrap();
        fs::set_permissions(left.dir.join("closed"), fs::Permissions::from_mode(0o500)).unwrap();
        // As when its rack was killed: the lock is given up, and its file stays.
        let (dir, lock) = (left.dir.clone(), left.held);
        lock.release().unwrap();
        assert!(dir.exists() && lock_of(&dir).exists());
        let new = Folder::new(&all).unwrap();
        assert!(!dir.exists() && !lock_of(&dir).exists() && held.dir.exists() && new.dir.exists() && new.dir != held.dir);
        assert_eq!(fs::metadata(&new.dir).unwrap().permissions().mode() & 0o777, 0o700);
        new.remove().unwrap();
        held.remove().unwrap();
        assert_eq!(fs::read_dir(&all).unwrap().count(), 0);
        remove_tree(&all).unwrap();
    }
}
