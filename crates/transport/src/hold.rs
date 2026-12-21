//! Holding cached archives, and pruning what nothing holds.
//!
//! An operation that uses cached archives holds them: a shared lock on each entry's use lock,
//! which keeps [`Cas::prune`] from removing it, and a view, a folder of links to exactly those
//! entries that the sandbox binds at /cas (S05: only approved archives). The view's own lock
//! marks it alive.

use std::collections::BTreeMap;
use std::fs;
use std::io;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::time::Duration;

use rack_failure::{Code, Error, Result};
use rack_project::{Lock, TEMP_PREFIX};

use crate::cas::{Cas, is_digest, make_temp_dir};

/// The start of a view's name.
pub const VIEW_PREFIX: &str = ".rack-tmp-view-";

const _: () = assert!(VIEW_PREFIX.len() > TEMP_PREFIX.len());

/// A set of entries an operation uses. Dropping it releases them, as [`Held::release`] does.
#[derive(Debug)]
pub struct Held {
    /// The view: `dir/sha256/DIGEST` for each held entry.
    pub dir: PathBuf,
    pub(crate) locks: Vec<Lock>,
}

/// rack cache prune's result.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct PruneResult {
    pub removed_bytes: u64,
    pub retained_bytes: u64,
}

impl Cas {
    fn use_lock(&self, digest: &str) -> PathBuf {
        self.locks().join(format!("{digest}.use"))
    }

    fn view_lock(&self, view: &Path) -> PathBuf {
        let name = view.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        self.locks().join(format!("{name}.view"))
    }

    /// Holds the entries with these digests and sizes, each checked against its digest first
    /// ([`Cas::open`]), and makes their view. An absent entry fails with CACHE_MISS.
    pub fn hold(&self, sizes: &BTreeMap<String, u64>) -> Result<Held> {
        self.prepare()?;
        let view_err = |e: io::Error| Error::wrap(Code::Io, e, "cannot make a view of the cache");
        let view = make_temp_dir(&self.dir, VIEW_PREFIX).map_err(view_err)?;
        let view_lock = match rack_project::acquire(&self.view_lock(&view), None) {
            Ok(l) => l,
            Err(e) => {
                let _ = rack_project::remove_tree(&view);
                return Err(e);
            }
        };
        let mut h = Held { dir: view, locks: vec![view_lock] };
        fs::create_dir(h.dir.join("sha256")).map_err(view_err)?;
        for (digest, size) in sizes {
            h.locks.push(rack_project::acquire_shared(&self.use_lock(digest), None)?);
            self.open(digest, *size)?;
            fs::hard_link(self.path(digest), h.dir.join("sha256").join(digest)).map_err(view_err)?;
        }
        fs::set_permissions(&h.dir, fs::Permissions::from_mode(0o755)).map_err(view_err)?;
        Ok(h)
    }

    /// Removes every entry that no operation holds and `keep` does not keep, and every view no
    /// operation holds (section 11: rack cache prune). An entry is removed only under its fetch
    /// lock and its use lock, both taken exclusively at once: an entry being fetched or used
    /// stays. The catalog and trust state are not in the cache's folder and are never touched.
    pub fn prune(&self, keep: impl Fn(&str) -> bool) -> Result<PruneResult> {
        self.prepare()?;
        let try_lock = |path: &Path| rack_project::acquire(path, Some(Duration::ZERO)).ok();
        let read_err = |e: io::Error| Error::wrap(Code::Io, e, format!("cannot read the cache {}", self.dir.display()));
        let mut res = PruneResult::default();
        let mut names: Vec<(String, u64)> = Vec::new();
        for e in fs::read_dir(self.entries()).map_err(read_err)? {
            let e = e.map_err(read_err)?;
            let name = e.file_name().to_string_lossy().into_owned();
            if is_digest(&name) {
                names.push((name, e.metadata().map_err(read_err)?.len()));
            }
        }
        names.sort();
        for (name, size) in names {
            if keep(&name) {
                res.retained_bytes += size;
                continue;
            }
            let Some(fetch) = try_lock(&self.fetch_lock(&name)) else {
                res.retained_bytes += size;
                continue;
            };
            let Some(using) = try_lock(&self.use_lock(&name)) else {
                drop(fetch);
                res.retained_bytes += size;
                continue;
            };
            let removed = fs::remove_file(self.path(&name));
            drop(using);
            drop(fetch);
            match removed {
                Ok(()) => {}
                Err(e) if e.kind() == io::ErrorKind::NotFound => {}
                Err(e) => return Err(Error::wrap(Code::Io, e, format!("cannot remove {}", self.path(&name).display()))),
            }
            res.removed_bytes += size;
        }
        for v in fs::read_dir(&self.dir).map_err(read_err)? {
            let v = v.map_err(read_err)?;
            if !v.file_name().to_string_lossy().starts_with(VIEW_PREFIX) {
                continue;
            }
            let view = v.path();
            if let Some(l) = try_lock(&self.view_lock(&view)) {
                let _ = rack_project::remove_tree(&view);
                let _ = fs::remove_file(self.view_lock(&view));
                drop(l);
            }
        }
        rack_project::sync_dir(&self.entries())?;
        Ok(res)
    }
}

impl Held {
    /// Removes the view and lets the entries go.
    pub fn release(mut self) {
        self.let_go();
    }

    fn let_go(&mut self) {
        if !self.dir.as_os_str().is_empty() {
            let _ = rack_project::remove_tree(&self.dir);
            self.dir = PathBuf::new();
        }
        while let Some(l) = self.locks.pop() {
            drop(l);
        }
    }
}

impl Drop for Held {
    fn drop(&mut self) {
        self.let_go();
    }
}
