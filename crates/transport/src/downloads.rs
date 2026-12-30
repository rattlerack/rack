//! What projects download, each named with its digest (specification sections 7.1 and 7.6): `downloads/KEY/` in the cache has the files of
//! one, and `KEY.json` beside it says what they are. A download is compared with its digest before anything of it is unpacked, and
//! its files with what was unpacked each time that they are to be used.

use std::fs::{self, File};
use std::io::{self, Read, Seek};
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use rack_failure::{Code, Error, Result};
use rack_progress::Progress;
use rack_project::{Lock, TEMP_PREFIX};
use sha2::{Digest, Sha256};

use crate::cas::{DEFAULT_LOCK_WAIT, free_bytes, hex, is_digest, make_temp_dir, receive};
use crate::extract::write_entry;
use crate::fetch::{Cancel, Ctx, Policy};
use crate::unpack::{DOWNLOAD_LIMITS, close_folders, unpack};

/// The most bytes that one download may have.
pub const MAX_DOWNLOAD: u64 = 4 << 30;

/// Something to fetch.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Download<'a> {
    pub url: &'a str,
    pub sha256: &'a str,
    /// The name of the file, by which it is kept, or whose ending says how it is unpacked.
    pub file: &'a str,
    pub unpack: bool,
}

/// The downloads of all of a user's projects.
#[derive(Debug, Clone)]
pub struct Downloads {
    dir: PathBuf,
    lock_wait: Duration,
}

/// A download that is there, as it was unpacked. No prune takes it until this is dropped.
#[derive(Debug)]
pub struct InUse {
    pub folder: PathBuf,
    _lock: Lock,
}

fn io_err(what: &str, path: &Path) -> impl FnOnce(io::Error) -> Error {
    let what = format!("{what} {}", path.display());
    move |e| Error::wrap(Code::Io, e, what)
}

/// A digest of a folder's files: the path of each, whether it can be started, and what it holds; and of its links, where each leads.
fn digest(dir: &Path) -> io::Result<String> {
    fn walk(dir: &Path, rel: &str, h: &mut Sha256) -> io::Result<()> {
        let mut entries = fs::read_dir(dir)?.collect::<io::Result<Vec<_>>>()?;
        entries.sort_by_key(|e| e.file_name());
        for e in entries {
            let at = format!("{rel}/{}", hex(e.file_name().as_bytes()));
            let meta = e.metadata()?;
            let held = if meta.is_dir() {
                h.update(format!("{at} folder\n"));
                walk(&e.path(), &at, h)?;
                continue;
            } else if meta.is_symlink() {
                format!("link {}", hex(fs::read_link(e.path())?.as_os_str().as_bytes()))
            } else if meta.is_file() {
                let mut file = Sha256::new();
                io::copy(&mut File::open(e.path())?, &mut file)?;
                format!("{} {}", if meta.permissions().mode() & 0o111 != 0 { "program" } else { "file" }, hex(&file.finalize()))
            } else {
                "other".into()
            };
            h.update(format!("{at} {held}\n"));
        }
        Ok(())
    }
    let mut h = Sha256::new();
    walk(dir, "", &mut h)?;
    Ok(hex(&h.finalize()))
}

impl Downloads {
    pub fn new(dir: impl Into<PathBuf>, lock_wait: Duration) -> Downloads {
        Downloads { dir: dir.into(), lock_wait: if lock_wait.is_zero() { DEFAULT_LOCK_WAIT } else { lock_wait } }
    }

    fn key(d: Download) -> String {
        if d.unpack { d.sha256.into() } else { format!("{}-{}", d.sha256, d.file) }
    }

    /// The folder that has the files of a download, or will have them: always the same for the same download.
    pub fn folder(&self, d: Download) -> PathBuf {
        self.dir.join(Downloads::key(d))
    }

    fn beside(&self, key: &str, ending: &str) -> PathBuf {
        self.dir.join(format!("{key}.{ending}"))
    }

    /// Whether what is there is what was unpacked.
    fn is_whole(&self, key: &str) -> bool {
        let noted = fs::read_to_string(self.beside(key, "sha256"));
        noted.is_ok_and(|noted| digest(&self.dir.join(key)).is_ok_and(|now| now == noted))
    }

    /// The download as it is there, or none where it is not, or is not whole.
    pub fn at_hand(&self, d: Download) -> Result<Option<InUse>> {
        rack_project::ensure_private_dir(&self.dir)?;
        let key = Downloads::key(d);
        let lock = rack_project::acquire_shared(&self.beside(&key, "lock"), Some(self.lock_wait))?;
        Ok(self.is_whole(&key).then(|| InUse { folder: self.folder(d), _lock: lock }))
    }

    /// The download, fetched where it is not there. `what` is what is told of it.
    pub fn get(&self, cancel: &Cancel, policy: &Policy, progress: &Progress, what: &str, d: Download) -> Result<InUse> {
        if !is_digest(d.sha256) {
            return Err(Error::new(Code::Internal, format!("{:?} is not a SHA-256 digest", d.sha256)));
        }
        if let Some(there) = self.at_hand(d)? {
            return Ok(there);
        }
        let key = Downloads::key(d);
        let alone = rack_project::acquire(&self.beside(&key, "lock"), Some(self.lock_wait))?;
        // Another rack may have fetched it meanwhile.
        if !self.is_whole(&key) {
            self.clear(&key)?;
            self.fetch(cancel, policy, progress, what, d, &key)?;
        }
        alone.release()?;
        self.at_hand(d)?.ok_or_else(|| Error::new(Code::Io, format!("{what} was fetched, and is gone or changed: something else than rack works in {}", self.dir.display())))
    }

    /// Removes what is there of a download, and what a fetch that was cut off left. It is held alone.
    fn clear(&self, key: &str) -> Result<()> {
        let names = fs::read_dir(&self.dir).map_err(io_err("cannot read", &self.dir))?;
        let temp = format!("{TEMP_PREFIX}{key}-");
        let left = names.flatten().filter(|e| e.file_name().to_string_lossy().starts_with(&temp)).map(|e| e.path());
        for at in left.chain([self.beside(key, "sha256"), self.dir.join(key)]) {
            rack_project::remove_tree(&at).map_err(io_err("cannot remove", &at))?;
        }
        Ok(())
    }

    fn fetch(&self, cancel: &Cancel, policy: &Policy, progress: &Progress, what: &str, d: Download, key: &str) -> Result<()> {
        let ctx = Ctx { cancel, deadline: Instant::now() + policy.deadline, fresh: false };
        let resp = policy.get(&ctx, d.url)?;
        let large = || Error::new(Code::Integrity, format!("{} has more than {MAX_DOWNLOAD} bytes, the most that rack downloads for a project", d.url)).with("url", d.url);
        if resp.length.is_some_and(|n| n > MAX_DOWNLOAD) {
            return Err(large());
        }
        let free = free_bytes(&self.dir).map_err(io_err("cannot measure the free space at", &self.dir))?;
        if let Some(n) = resp.length.filter(|n| *n > free) {
            return Err(Error::new(Code::Io, format!("{} has {free} bytes free, less than the {n} of {what}", self.dir.display())));
        }
        let temp = make_temp_dir(&self.dir, &format!("{TEMP_PREFIX}{key}-")).map_err(io_err("cannot write to", &self.dir))?;
        let done = (|| {
            let (archive, files) = (temp.join("archive"), temp.join("files"));
            let mut to = File::options().read(true).write(true).create_new(true).open(&archive).map_err(io_err("cannot write", &archive))?;
            let body = progress.reading(resp.body.take(MAX_DOWNLOAD + 1), resp.length.unwrap_or_default(), format!("fetching {what}"));
            let (n, got) = receive(&ctx, body, d.url, &mut to, &self.dir)?;
            if n > MAX_DOWNLOAD {
                return Err(large());
            }
            if let Some(length) = resp.length.filter(|length| *length != n) {
                return Err(Error::new(Code::Network, format!("{} announced {length} bytes and sent {n}", d.url)).with("url", d.url));
            }
            if got != d.sha256 {
                return Err(Error::new(Code::Integrity, format!("{} has SHA-256 {got}, and not {}, which the project names for {what}: nothing of it was unpacked or started", d.url, d.sha256)).with("url", d.url));
            }
            to.rewind().map_err(io_err("cannot read", &archive))?;
            fs::create_dir(&files).map_err(io_err("cannot make", &files))?;
            if d.unpack {
                unpack(&to, d.file, &files, DOWNLOAD_LIMITS).map_err(|e| {
                    let code = e.code;
                    Error::wrap(code, e, format!("cannot unpack {what}")).with("url", d.url)
                })?;
            } else {
                write_entry(&files.join(d.file), &mut to, n, 0o444)?;
            }
            let noted = digest(&files).map_err(io_err("cannot read", &files))?;
            let at = self.dir.join(key);
            fs::rename(&files, &at).map_err(io_err("cannot put in place", &at))?;
            close_folders(&at).map_err(io_err("cannot close", &at))?;
            // Last, since it says that the files are there whole.
            rack_project::write_file_atomic(&self.beside(key, "sha256"), noted.as_bytes(), 0o600)
        })();
        let _ = rack_project::remove_tree(&temp);
        done
    }

    /// Removes every download that no rack uses, and returns how many bytes went and how many stay.
    pub fn prune(&self) -> Result<(u64, u64)> {
        let (mut gone, mut stay) = (0, 0);
        let entries = match fs::read_dir(&self.dir) {
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok((0, 0)),
            entries => entries.map_err(io_err("cannot read", &self.dir))?,
        };
        for lock in entries.flatten().map(|e| e.path()).filter(|p| p.extension().is_some_and(|e| e == "lock")) {
            let key = lock.file_stem().unwrap_or_default().to_string_lossy().into_owned();
            let at = self.dir.join(&key);
            let bytes = if at.exists() { rack_project::bytes_under(&at).map_err(io_err("cannot read", &at))? } else { 0 };
            match rack_project::acquire(&lock, Some(Duration::ZERO)) {
                Err(e) if e.code == Code::Locked => stay += bytes,
                Err(e) => return Err(e),
                Ok(alone) => {
                    self.clear(&key)?;
                    gone += bytes;
                    alone.release()?;
                }
            }
        }
        Ok((gone, stay))
    }
}
