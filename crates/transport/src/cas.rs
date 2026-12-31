//! The content-addressed archive cache (specification section 7.6, N10):
//! `$XDG_CACHE_HOME/rattlerack/cas/sha256/<digest>` holds complete archives whose SHA-256 is
//! their name, and nothing else ever does.

use std::ffi::CString;
use std::fs::{self, File, OpenOptions};
use std::io::{self, Read, Seek, SeekFrom, Write};
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use rack_progress::Progress;
use rack_failure::{Code, Error, Result};
use rack_project::TEMP_PREFIX;
use sha2::{Digest, Sha256};

use crate::fetch::{Cancel, Ctx, Policy};

/// The most the cache may hold by default: 12 GiB (N10).
pub const DEFAULT_CACHE_CAP: u64 = 12 << 30;

/// How long a fetch waits by default for another fetch of its digest.
pub const DEFAULT_LOCK_WAIT: Duration = Duration::from_secs(30 * 60);

/// The content-addressed archive cache.
#[derive(Clone, Debug)]
pub struct Cas {
    pub dir: PathBuf,
    /// Bounds the bytes the cache holds; zero means [`DEFAULT_CACHE_CAP`].
    pub cap: u64,
    /// Bounds how long a fetch waits for another fetch of its digest; zero means
    /// [`DEFAULT_LOCK_WAIT`].
    pub lock_wait: Duration,
    /// Where a download is reported, and as what.
    pub telling: Option<(Progress, String)>,
}

/// Whether `s` is a lowercase hex SHA-256, the only name an entry has.
pub fn is_digest(s: &str) -> bool {
    s.len() == 64 && s.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

/// The lowercase hex SHA-256 of `data`.
pub fn sha256_hex(data: &[u8]) -> String {
    hex(&Sha256::digest(data))
}

/// [`rack_project::sha256_of`], or none once `cancel` is cancelled, for what can take long to read: a toolchain has files of close to a
/// gigabyte.
pub fn sha256_unless(cancel: &Cancel, mut r: impl io::Read) -> io::Result<Option<String>> {
    let (mut h, mut part) = (Sha256::new(), vec![0; 1 << 20]);
    loop {
        if cancel.is_cancelled() {
            return Ok(None);
        }
        match r.read(&mut part) {
            Ok(0) => return Ok(Some(hex(&h.finalize()))),
            Ok(n) => h.update(&part[..n]),
            Err(e) if e.kind() == io::ErrorKind::Interrupted => {}
            Err(e) => return Err(e),
        }
    }
}

pub(crate) fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// A name no other file in a folder is likely to have; a clash is retried.
pub(crate) fn random_suffix() -> u64 {
    use std::hash::{BuildHasher, Hasher};
    std::collections::hash_map::RandomState::new().build_hasher().finish()
}

/// Creates a new file `dir/<prefix><random>`, mode 0600, as Go's os.CreateTemp does.
pub(crate) fn create_temp(dir: &Path, prefix: &str) -> io::Result<(File, PathBuf)> {
    loop {
        let path = dir.join(format!("{prefix}{}", random_suffix()));
        match OpenOptions::new().read(true).write(true).create_new(true).mode(0o600).open(&path) {
            Ok(f) => return Ok((f, path)),
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(e),
        }
    }
}

/// Makes a new folder `dir/<prefix><random>`, mode 0700, as Go's os.MkdirTemp does.
pub(crate) fn make_temp_dir(dir: &Path, prefix: &str) -> io::Result<PathBuf> {
    use std::os::unix::fs::DirBuilderExt;
    loop {
        let path = dir.join(format!("{prefix}{}", random_suffix()));
        match fs::DirBuilder::new().mode(0o700).create(&path) {
            Ok(()) => return Ok(path),
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(e),
        }
    }
}

/// The bytes free for this user on the file system that holds `path`.
pub fn free_bytes(path: &Path) -> io::Result<u64> {
    let c = CString::new(path.as_os_str().as_bytes()).map_err(io::Error::other)?;
    // macOS's statvfs counts blocks in 32 bits, and its f_bsize is not their size: statfs has both right.
    #[cfg(target_os = "macos")]
    use libc::statfs as stat;
    #[cfg(target_os = "linux")]
    use libc::statvfs as stat;
    // SAFETY: an all-zero value of the structure is valid for the call to fill.
    let mut st: stat = unsafe { std::mem::zeroed() };
    // SAFETY: c is a NUL-terminated path and st a valid structure, both alive for the call.
    if unsafe { stat(c.as_ptr(), &mut st) } != 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(st.f_bavail as u64 * st.f_bsize as u64)
}

/// What a test runs in the window [`Cas::open`] leaves.
#[cfg(test)]
pub(crate) type Hook = Box<dyn Fn(&Path)>;

#[cfg(test)]
thread_local! {
    /// Runs between `open`'s check of a cached file and its return; tests change the file in
    /// that window.
    pub(crate) static AFTER_CHECK: std::cell::RefCell<Option<Hook>> = const { std::cell::RefCell::new(None) };
}

impl Cas {
    /// The cache in `dir`, with the default cap and lock wait.
    pub fn new(dir: impl Into<PathBuf>) -> Cas {
        Cas { dir: dir.into(), cap: 0, lock_wait: Duration::ZERO, telling: None }
    }

    /// The cache, reporting how far each download is, as work on `what`.
    pub fn telling(mut self, progress: &Progress, what: impl Into<String>) -> Cas {
        self.telling = Some((progress.clone(), what.into()));
        self
    }

    /// The folder of the entries.
    pub fn entries(&self) -> PathBuf {
        self.dir.join("sha256")
    }

    /// Where the archive with this digest lies when it is cached.
    pub fn path(&self, digest: &str) -> PathBuf {
        self.entries().join(digest)
    }

    pub(crate) fn locks(&self) -> PathBuf {
        self.dir.join("locks")
    }

    pub(crate) fn fetch_lock(&self, digest: &str) -> PathBuf {
        self.locks().join(format!("{digest}.lock"))
    }

    /// Makes the cache's private folders.
    pub fn prepare(&self) -> Result<()> {
        rack_project::ensure_private_dir(&self.dir)?;
        rack_project::ensure_private_dir(&self.entries())?;
        rack_project::ensure_private_dir(&self.locks())
    }

    fn lock(&self, digest: &str) -> Result<rack_project::Lock> {
        let wait = if self.lock_wait.is_zero() { DEFAULT_LOCK_WAIT } else { self.lock_wait };
        rack_project::acquire(&self.fetch_lock(digest), Some(wait))
    }

    /// The cached archive with this digest, rechecked against its digest and size first (S04):
    /// a cached file is never trusted by its name alone. It fails with CACHE_MISS when the
    /// archive is absent, and INTEGRITY when the file no longer matches (it is then removed, so
    /// a fetch can replace it).
    pub fn open(&self, digest: &str, size: u64) -> Result<File> {
        if !is_digest(digest) {
            return Err(Error::new(Code::Internal, format!("{digest:?} is not a SHA-256 digest")));
        }
        let path = self.path(digest);
        // One descriptor is checked and returned: the bytes the caller reads are the bytes
        // whose digest was checked, whatever happens to the path.
        let mut f = match File::open(&path) {
            Ok(f) => f,
            Err(e) if e.kind() == io::ErrorKind::NotFound => {
                return Err(Error::new(Code::CacheMiss, format!("the cache holds no archive {digest}")).with("sha256", digest));
            }
            Err(e) => return Err(Error::wrap(Code::Io, e, format!("cannot read cached archive {}", path.display()))),
        };
        let mut h = Sha256::new();
        let n = io::copy(&mut f, &mut h).and_then(|n| f.seek(SeekFrom::Start(0)).map(|_| n));
        let n = n.map_err(|e| Error::wrap(Code::Io, e, format!("cannot read cached archive {}", path.display())))?;
        if hex(&h.finalize()) != digest || n != size {
            drop(f);
            let _ = fs::remove_file(&path);
            return Err(Error::new(Code::Integrity, format!("cached archive {} no longer matches its digest and size; removed it", path.display())).with("sha256", digest));
        }
        #[cfg(test)]
        AFTER_CHECK.with(|hook| {
            if let Some(hook) = hook.borrow().as_ref() {
                hook(&path)
            }
        });
        Ok(f)
    }

    /// The bytes the cache's entries take.
    fn used(&self) -> io::Result<u64> {
        let mut total = 0;
        for e in fs::read_dir(self.entries())? {
            let e = e?;
            if is_digest(&e.file_name().to_string_lossy())
                && let Ok(info) = e.metadata() {
                    total += info.len();
                }
        }
        Ok(total)
    }

    /// Checks, before a download starts, that the cache's cap and the disk leave space for
    /// `size` more bytes (N10).
    fn room(&self, size: u64) -> Result<()> {
        let limit = if self.cap == 0 { DEFAULT_CACHE_CAP } else { self.cap };
        let shown = self.dir.display();
        let used = self.used().map_err(|e| Error::wrap(Code::Io, e, format!("cannot measure the cache {shown}")))?;
        if used + size > limit {
            return Err(Error::new(Code::CacheMiss, format!("the cache holds {used} bytes and {size} more would pass its cap of {limit}: run `rack cache prune`"))
                .with("cache", shown.to_string()));
        }
        let free = free_bytes(&self.entries()).map_err(|e| Error::wrap(Code::Io, e, format!("cannot measure free space at {shown}")))?;
        if free < size {
            return Err(Error::new(Code::CacheMiss, format!("{shown} has {free} bytes free, less than the {size} to fetch: free disk space or run `rack cache prune`"))
                .with("cache", shown.to_string()));
        }
        Ok(())
    }

    /// Makes sure the archive with this digest and size is cached, fetching it from `url` when
    /// it is not, and returns its path. The bytes go to a temporary file and become the entry
    /// only once their size and SHA-256 match; a cancelled, failed or corrupt download leaves
    /// no entry and no temporary file. Fetches of one digest are serialized by a lock; an entry
    /// is never overwritten.
    pub fn fetch(&self, cancel: &Cancel, p: &Policy, url: &str, digest: &str, size: u64) -> Result<PathBuf> {
        if !is_digest(digest) || size == 0 {
            return Err(Error::new(Code::Internal, format!("invalid archive descriptor {digest:?}, {size} bytes")));
        }
        self.prepare()?;
        let lock = self.lock(digest)?;
        // What an interrupted fetch of this digest left is never state.
        self.clean_temp(digest)?;
        match self.open(digest, size) {
            Ok(_) => {
                lock.release()?;
                return Ok(self.path(digest));
            }
            Err(e) if e.code == Code::CacheMiss || e.code == Code::Integrity => {}
            Err(e) => return Err(e),
        }
        self.room(size)?;
        self.download(cancel, p, url, digest, size)?;
        lock.release()?;
        Ok(self.path(digest))
    }

    /// Caches an archive that was made here, as [`Cas::fetch`] does one that it downloads, and returns its digest.
    pub fn put(&self, data: &[u8]) -> Result<String> {
        let digest = sha256_hex(data);
        self.prepare()?;
        let lock = self.lock(&digest)?;
        self.clean_temp(&digest)?;
        match self.open(&digest, data.len() as u64) {
            Ok(_) => {}
            Err(e) if e.code == Code::CacheMiss || e.code == Code::Integrity => {
                self.room(data.len() as u64)?;
                let failed = |e| Error::wrap(Code::Io, e, format!("cannot write to the cache {}", self.dir.display()));
                let (mut temp, name) = create_temp(&self.entries(), &Cas::temp_prefix(&digest)).map_err(failed)?;
                let written = temp.write_all(data).and_then(|()| temp.sync_all()).and_then(|()| fs::rename(&name, self.path(&digest)));
                if written.is_err() {
                    let _ = fs::remove_file(&name);
                }
                written.map_err(failed)?;
            }
            Err(e) => return Err(e),
        }
        lock.release()?;
        Ok(digest)
    }

    fn temp_prefix(digest: &str) -> String {
        format!("{TEMP_PREFIX}{digest}-")
    }

    fn clean_temp(&self, digest: &str) -> Result<()> {
        let prefix = Cas::temp_prefix(digest);
        let entries = fs::read_dir(self.entries()).map_err(|e| Error::wrap(Code::Io, e, format!("cannot read {}", self.entries().display())))?;
        for e in entries {
            let e = e.map_err(|e| Error::wrap(Code::Io, e, format!("cannot read {}", self.entries().display())))?;
            if e.file_name().to_string_lossy().starts_with(&prefix) {
                match fs::remove_file(e.path()) {
                    Ok(()) => {}
                    Err(err) if err.kind() == io::ErrorKind::NotFound => {}
                    Err(err) => return Err(Error::wrap(Code::Io, err, format!("cannot remove {}", e.path().display()))),
                }
            }
        }
        Ok(())
    }

    fn download(&self, cancel: &Cancel, p: &Policy, url: &str, digest: &str, size: u64) -> Result<()> {
        let ctx = Ctx { cancel, deadline: Instant::now() + p.deadline, fresh: false };
        let resp = p.get(&ctx, url)?;
        if let Some(n) = resp.length.filter(|n| *n != size) {
            return Err(Error::new(Code::Integrity, format!("{url} announces {n} bytes, not the {size} its record says")).with("url", url));
        }
        let (mut temp, name) = create_temp(&self.entries(), &Cas::temp_prefix(digest))
            .map_err(|e| Error::wrap(Code::Io, e, format!("cannot write to the cache {}", self.dir.display())))?;
        // The entry, once made, is a separate link: the temporary name always goes.
        let result = (|| -> Result<()> {
            let mut h = Sha256::new();
            let (progress, what) = self.telling.clone().unwrap_or_default();
            let mut body = progress.reading(resp.body.take(size + 1), size, what);
            let mut buf = vec![0u8; 256 << 10];
            let mut n: u64 = 0;
            loop {
                let got = match body.read(&mut buf) {
                    Ok(0) => break,
                    Ok(got) => got,
                    Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
                    Err(e) => {
                        if let Some(why) = ctx.err() {
                            return Err(Error::wrap(Code::Network, io::Error::other(why), format!("fetching {url} was cancelled or timed out")));
                        }
                        return Err(Error::wrap(Code::Network, e, format!("cannot read {url}")));
                    }
                };
                temp.write_all(&buf[..got]).map_err(|e| Error::wrap(Code::Io, e, format!("cannot write to the cache {}", self.dir.display())))?;
                h.update(&buf[..got]);
                n += got as u64;
            }
            if let Some(why) = ctx.err().filter(|_| n != size) {
                return Err(Error::wrap(Code::Network, io::Error::other(why), format!("fetching {url} was cancelled or timed out")));
            }
            if n != size {
                let sent = if n > size { format!("more than {size}") } else { n.to_string() };
                return Err(Error::new(Code::Integrity, format!("{url} sent {sent} bytes, not the {size} its record says")).with("url", url));
            }
            let got = hex(&h.finalize());
            if got != digest {
                return Err(Error::new(Code::Integrity, format!("{url} has SHA-256 {got}, not the {digest} its record says")).with("url", url));
            }
            temp.set_permissions(fs::Permissions::from_mode(0o444)).map_err(|e| Error::wrap(Code::Io, e, "cannot write to the cache"))?;
            temp.sync_all().map_err(|e| Error::wrap(Code::Io, e, "cannot sync to the cache"))?;
            // A link, unlike a rename, never replaces an entry that exists.
            fs::hard_link(&name, self.path(digest)).map_err(|e| Error::wrap(Code::Io, e, format!("cannot add {digest} to the cache")))?;
            rack_project::sync_dir(&self.entries())
        })();
        drop(temp);
        let _ = fs::remove_file(&name);
        result
    }
}
