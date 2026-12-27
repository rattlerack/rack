//! rack's cache is `$XDG_CACHE_HOME/rack`. A rack before it kept the cache in `$XDG_CACHE_HOME/rattlerack`, and may still be
//! installed or running beside this one. The first command that needs the cache moves the old one to its place.
//!
//! The old cache is moved by one rename, so that it is always whole at one place or the other, and never while a command of
//! an older rack uses it. Where the cache already has its place, an old one is what an older rack has made again since: it is
//! left to that rack while it is in use, and removed once nothing has changed in it for 7 days, or by rack cache prune.

use std::fs;
use std::io;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant, SystemTime};

use rack_failure::{Code, Error, Result};
use rack_project::{Lock, Wait};

use crate::host::{Dirs, bytes_under};

/// The name of the folder of an older rack's cache, beside this one's.
const OLD: &str = "rattlerack";

/// The lock that a command of any rack takes to read the catalog, before it uses anything else of the cache.
const GATE: &str = "trust.lock";

/// All that rack has ever put at the top of its cache.
pub(crate) const PARTS: [&str; 10] = ["trust-state.json", GATE, "catalog", "platforms", "cas", "prepared", "proofs", "builds", "self-update.json", "self-update.log"];

/// The folders of the cache whose locks say that a command uses it.
const LOCKED: [&str; 4] = ["cas/locks", "prepared", "proofs", "builds"];

/// How long an old cache beside this one stays unchanged before it goes.
const UNUSED: Duration = Duration::from_secs(7 * 24 * 60 * 60);

const POLL_INTERVAL: Duration = Duration::from_millis(20);

/// One rename of the move, or one removal.
struct Part {
    from: PathBuf,
    to: PathBuf,
}

fn failed(what: String) -> impl FnOnce(io::Error) -> Error {
    move |e| Error::wrap(Code::Io, e, what)
}

/// Whether both are there and are one folder.
fn same(a: &Path, b: &Path) -> bool {
    matches!((fs::metadata(a), fs::metadata(b)), (Ok(a), Ok(b)) if (a.dev(), a.ino()) == (b.dev(), b.ino()))
}

impl Dirs {
    /// Where an older rack keeps its cache.
    pub fn old_cache(&self) -> PathBuf {
        self.cache.with_file_name(OLD)
    }

    /// The parts of an older rack's cache: the folder itself, or, where XDG_CACHE_HOME names the folder of rack's data or
    /// settings too, what in it is the cache's. A link or a file is none of rack's, which refuses both.
    fn old_parts(&self) -> Vec<Part> {
        let old = self.old_cache();
        if !fs::symlink_metadata(&old).is_ok_and(|m| m.is_dir()) {
            return vec![];
        }
        if ![&self.data, &self.config].into_iter().any(|dir| same(dir, &old)) {
            return vec![Part { from: old, to: self.cache.clone() }];
        }
        PARTS.iter().map(|name| Part { from: old.join(name), to: self.cache.join(name) }).filter(|p| fs::symlink_metadata(&p.from).is_ok()).collect()
    }

    /// This rack's cache, and an older one's that is beside it, for what removes both.
    pub fn caches(&self) -> Vec<PathBuf> {
        let mut all = vec![self.cache.clone()];
        if !self.old_parts().is_empty() {
            all.push(self.old_cache());
        }
        all
    }

    /// Whether an older rack's cache is still to be moved, so that nothing may be written to this one's.
    pub fn cache_to_move(&self) -> bool {
        self.old_parts().iter().any(|p| !taken(&p.to))
    }

    /// Moves an older rack's cache to its place, or removes one that such a rack made again and that nobody has used for 7
    /// days, and says so. It waits for a command of an older rack that uses it.
    pub fn settle_cache(&self, wait: Wait) -> Result<()> {
        let parts = self.old_parts();
        if parts.is_empty() {
            return Ok(());
        }
        let (old, new) = (self.old_cache(), &self.cache);
        if !parts.iter().any(|p| !taken(&p.to)) {
            // Both are there.
            if !PARTS.iter().any(|name| fs::symlink_metadata(new.join(name)).is_ok()) {
                return Err(Error::new(
                    Code::Io,
                    format!("rack keeps its cache in {}, but what is there is not rack's: move that away, or set XDG_CACHE_HOME to another folder", new.display()),
                )
                .with("folder", new.display().to_string()));
            }
            if unused_for(&parts, SystemTime::now()) >= UNUSED
                && let Some(bytes) = self.remove_old_cache()?
            {
                wait.progress.note(format!("removed {}, the cache of an older rack ({:.1} MB), which nothing has used for 7 days", old.display(), bytes as f64 / 1e6));
            }
            return Ok(());
        }
        rack_project::ensure_private_dir(&old)?;
        let Some(held) = still_to_move(&old, wait)? else { return self.settle_cache(wait) };
        // Another command may have moved it before the lock was this one's.
        for p in self.old_parts().iter().filter(|p| !taken(&p.to)) {
            if p.to != *new {
                rack_project::ensure_private_dir(new)?;
            }
            fs::rename(&p.from, &p.to).map_err(failed(format!("cannot move rack's cache from {} to {}: move it there yourself, as when it is a disk of its own", p.from.display(), p.to.display())))?;
        }
        remove_gate(&old)?;
        rack_project::sync_dir(new.parent().expect("the cache lies in a folder"))?;
        held.release()?;
        wait.progress.note(format!("moved rack's cache from {} to {}", old.display(), new.display()));
        Ok(())
    }

    /// Removes the cache that an older rack made again beside this one's, unless a command uses it, and returns its size.
    pub fn remove_old_cache(&self) -> Result<Option<u64>> {
        let (old, parts) = (self.old_cache(), self.old_parts());
        if parts.is_empty() || self.cache_to_move() {
            return Ok(None);
        }
        let Ok(held) = rack_project::acquire(&old.join(GATE), Some(Duration::ZERO)) else { return Ok(None) };
        if in_use(&old)?.is_some() {
            return Ok(None);
        }
        let mut bytes = 0;
        for p in &parts {
            bytes += bytes_under(&p.from).or_else(|_| fs::symlink_metadata(&p.from).map(|m| m.len())).map_err(failed(format!("cannot read {}", p.from.display())))?;
            rack_project::remove_tree(&p.from).map_err(failed(format!("cannot remove {}", p.from.display())))?;
        }
        remove_gate(&old)?;
        drop(held);
        Ok(Some(bytes))
    }
}

/// Removes the gate that was made to be held, where the folder that it is in stays.
fn remove_gate(old: &Path) -> Result<()> {
    match fs::remove_file(old.join(GATE)) {
        Err(e) if e.kind() != io::ErrorKind::NotFound => Err(failed(format!("cannot remove {}", old.join(GATE).display()))(e)),
        _ => Ok(()),
    }
}

/// Whether something is at this place that a rename must not replace: an empty folder is nothing.
fn taken(path: &Path) -> bool {
    match fs::symlink_metadata(path) {
        Err(_) => false,
        Ok(m) if m.is_dir() => fs::read_dir(path).map_or(true, |mut entries| entries.next().is_some()),
        Ok(_) => true,
    }
}

/// How long ago the newest of the parts, and of what lies at their tops, was changed.
fn unused_for(parts: &[Part], now: SystemTime) -> Duration {
    fn newest(path: &Path, depth: u32) -> Option<SystemTime> {
        let m = fs::symlink_metadata(path).ok()?;
        let below = (depth > 0 && m.is_dir()).then(|| fs::read_dir(path).ok()).flatten();
        let below = below.into_iter().flatten().flatten().filter_map(|e| newest(&e.path(), depth - 1)).max();
        m.modified().ok().max(below)
    }
    parts.iter().filter_map(|p| newest(&p.from, 2)).max().and_then(|t| now.duration_since(t).ok()).unwrap_or_default()
}

/// A lock in this cache that a command holds, beside the gate.
fn in_use(cache: &Path) -> Result<Option<PathBuf>> {
    for folder in LOCKED {
        let folder = cache.join(folder);
        let entries = match fs::read_dir(&folder) {
            Err(e) if e.kind() == io::ErrorKind::NotFound => continue,
            entries => entries.map_err(failed(format!("cannot read {}", folder.display())))?,
        };
        for e in entries {
            let path = e.map_err(failed(format!("cannot read {}", folder.display())))?.path();
            if !path.extension().is_some_and(|e| e == "lock" || e == "use" || e == "view") {
                continue;
            }
            match rack_project::acquire(&path, Some(Duration::ZERO)) {
                Ok(free) => free.release()?,
                Err(e) if e.code == Code::Locked => return Ok(Some(path)),
                Err(e) => return Err(e),
            }
        }
    }
    Ok(None)
}

/// Waits until no command uses the old cache, and holds its gate, at which every new one waits. Nothing when the cache was
/// moved meanwhile.
fn still_to_move(old: &Path, wait: Wait) -> Result<Option<Lock>> {
    let gate = old.join(GATE);
    let deadline = Instant::now() + wait.limit;
    let mut telling = None;
    loop {
        let holder = match rack_project::acquire(&gate, Some(Duration::ZERO)) {
            Ok(held) => match in_use(old)? {
                None => return Ok(Some(held)),
                // The gate is let go of, since what is waited for may need it.
                Some(path) => path,
            },
            Err(e) if e.code == Code::Locked => gate.clone(),
            Err(_) if !old.exists() => return Ok(None),
            Err(e) => return Err(e),
        };
        if telling.is_none() {
            telling = Some(wait.progress.waiting(format!("another rack, which holds {}", holder.display())));
        }
        if (wait.stop)() || Instant::now() >= deadline {
            return Err(Error::new(Code::Locked, format!("a command of an older rack uses {}, which this rack moves to its new place: try again when it has ended", old.display())).with("lock", holder.display().to_string()));
        }
        std::thread::sleep(POLL_INTERVAL);
    }
}
