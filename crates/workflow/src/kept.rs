//! A part of the state that rack check keeps between runs (section 7.6): a folder of files with a
//! record of them, written last. The record says what the part is for, and of each file its
//! SHA-256 and its stamp: its size, inode, and times of modification and change. A user can set a
//! file's modification time back, but not its change time, so a file with its recorded stamp was
//! not written since, short of damage below the file system.
//!
//! Nothing here waits for the disk: a check runs at every edit, and what it keeps can be made again.
//! A crash of the host may so lose what a file held and keep its stamp, so stamps count only until
//! the host starts again: the record names the boot it was written in, and in another every file is
//! hashed. And a file system marks changes by a clock that moves in ticks of some milliseconds, so a
//! file changed twice within one keeps its stamp: a stamp counts only when it was taken later than
//! that.

use std::collections::BTreeMap;
use std::fs::{self, File};
use std::io;
use std::os::unix::fs::{MetadataExt, symlink};
use std::path::{Path, PathBuf};

use rack_failure::{Code, Error, Result};
use rack_project::{PartFacts, Reason, TEMP_PREFIX};
use serde::{Deserialize, Serialize};

/// The record's name in a part's folder, and the folder of the part's files.
const RECORD: &str = "record.json";
const FILES: &str = "files";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct Stamp {
    size: u64,
    inode: u64,
    modified: (i64, i64),
    changed: (i64, i64),
}

impl Stamp {
    pub(crate) fn of(m: &fs::Metadata) -> Stamp {
        Stamp { size: m.size(), inode: m.ino(), modified: (m.mtime(), m.mtime_nsec()), changed: (m.ctime(), m.ctime_nsec()) }
    }

    /// Whether a change of the file from now on would show in its stamp: its last one was not within
    /// the present tick of the clock that marks them, which is at most 10 ms long.
    pub(crate) fn settled(&self) -> bool {
        let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_nanos() as i128);
        now - (i128::from(self.changed.0) * 1_000_000_000 + i128::from(self.changed.1)) > 20_000_000
    }

    pub(crate) fn size(&self) -> u64 {
        self.size
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
struct Entry {
    sha256: String,
    stamp: Stamp,
}

/// What a part holds and is for.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
struct Record {
    key: String,
    /// The boot of the host in which the stamps were taken, or nothing when they do not count.
    boot: String,
    files: BTreeMap<String, Entry>,
    links: BTreeMap<String, String>,
}

/// One part, at its place.
#[derive(Debug, Clone)]
pub(crate) struct Part {
    pub dir: PathBuf,
    /// What it must have been made for: everything it was made from.
    pub key: String,
}

pub(crate) fn io_err(what: &str, path: &Path) -> impl FnOnce(io::Error) -> Error {
    let what = format!("{what} {}", path.display());
    move |e| Error::wrap(Code::Io, e, what)
}

/// The host's present boot. A stamp is taken for good only with one, so a host that names none has
/// its files hashed each time.
#[cfg(target_os = "linux")]
pub(crate) fn boot() -> String {
    fs::read_to_string("/proc/sys/kernel/random/boot_id").map(|id| id.trim().to_string()).unwrap_or_default()
}

/// The host's present boot, or nothing on a host that names none.
#[cfg(target_os = "macos")]
pub(crate) fn boot() -> String {
    let mut id = [0u8; 64];
    let mut len = id.len();
    // SAFETY: the name is NUL-terminated, and the call writes at most `len` bytes to `id`.
    if unsafe { libc::sysctlbyname(c"kern.bootsessionuuid".as_ptr(), id.as_mut_ptr().cast(), &mut len, std::ptr::null_mut(), 0) } != 0 {
        return String::new();
    }
    id[..len].split(|b| *b == 0).next().and_then(|id| std::str::from_utf8(id).ok()).unwrap_or_default().to_string()
}

pub(crate) fn hash(path: &Path) -> io::Result<String> {
    rack_transport::sha256_of(File::open(path)?)
}

/// Every file and link under `root`, by path in it. Anything else is an error.
fn walk(root: &Path) -> io::Result<(BTreeMap<String, Stamp>, BTreeMap<String, String>)> {
    fn into(dir: &Path, rel: &str, files: &mut BTreeMap<String, Stamp>, links: &mut BTreeMap<String, String>) -> io::Result<()> {
        for e in fs::read_dir(dir)? {
            let e = e?;
            let name = e.file_name().into_string().map_err(|_| io::Error::other("a name that is not UTF-8"))?;
            let at = if rel.is_empty() { name } else { format!("{rel}/{name}") };
            let m = fs::symlink_metadata(e.path())?;
            if m.is_dir() {
                into(&e.path(), &at, files, links)?;
            } else if m.is_symlink() {
                let to = fs::read_link(e.path())?.into_os_string().into_string().map_err(|_| io::Error::other("a link that is not UTF-8"))?;
                links.insert(at, to);
            } else if m.is_file() {
                files.insert(at, Stamp::of(&m));
            } else {
                return Err(io::Error::other(format!("{at} is not a file, a link or a folder")));
            }
        }
        Ok(())
    }
    let (mut files, mut links) = (BTreeMap::new(), BTreeMap::new());
    into(root, "", &mut files, &mut links)?;
    Ok((files, links))
}

impl Part {
    /// Where the part's files are.
    pub fn files(&self) -> PathBuf {
        self.dir.join(FILES)
    }

    /// The part's links, by path in its files. Only for a part that is in place.
    pub fn links(&self) -> Result<BTreeMap<String, String>> {
        Ok(self.record().ok_or_else(|| Error::new(Code::Internal, format!("{} has no record", self.dir.display())))?.links)
    }

    fn record(&self) -> Option<Record> {
        serde_json::from_slice(&fs::read(self.dir.join(RECORD)).ok()?).ok()
    }

    /// What is at the part's place. Files whose stamps are not the recorded ones, as after a copy
    /// or a restore, are all hashed: where every one is what the record says, the part is intact,
    /// and its record is written again with the new stamps.
    pub fn look(&self) -> PartFacts {
        let mut f = PartFacts { present: fs::symlink_metadata(&self.dir).is_ok(), sealed: false, fits: false, intact: false };
        let Some(record) = self.record() else { return f };
        f.sealed = true;
        f.fits = record.key == self.key;
        f.intact = f.fits && self.intact(record);
        f
    }

    fn intact(&self, mut record: Record) -> bool {
        let root = self.files();
        let Ok((files, links)) = walk(&root) else { return false };
        if links != record.links || !files.keys().eq(record.files.keys()) {
            return false;
        }
        let boot = boot();
        // Taken before the files are read, so that a change while they are is one from now on.
        let settled = files.values().all(Stamp::settled);
        if !boot.is_empty() && record.boot == boot && files.values().eq(record.files.values().map(|e| &e.stamp)) {
            return true;
        }
        if !record.files.iter().all(|(rel, e)| hash(&root.join(rel)).is_ok_and(|h| h == e.sha256)) {
            return false;
        }
        for (rel, stamp) in files {
            record.files.get_mut(&rel).expect("the same files").stamp = stamp;
        }
        record.boot = if settled { boot } else { String::new() };
        // Not written, the next check hashes the files again.
        let _ = self.seal(&self.dir, &record);
        true
    }

    fn seal(&self, dir: &Path, record: &Record) -> Result<()> {
        let data = serde_json::to_vec(record).map_err(|e| Error::wrap(Code::Internal, e, "cannot write a record"))?;
        let (new, at) = (dir.join(format!("{RECORD}.new")), dir.join(RECORD));
        fs::write(&new, &data).and_then(|()| fs::rename(&new, &at)).map_err(io_err("cannot write", &at))
    }

    /// Puts the files of the folder `made`, which it takes, with these links in the part's place,
    /// whole: the part is built beside its place, its record last, and then renamed there. Ended
    /// anywhere, it leaves no part, or the whole one. The caller holds the part's lock.
    pub fn put(&self, made: &Path, links: &BTreeMap<String, String>) -> Result<()> {
        let parent = self.dir.parent().expect("a part lies in a folder");
        rack_project::ensure_private_dir(parent)?;
        let temp = crate::archive::temp_dir(parent, &self.temp_stem())?;
        let result = self.put_through(&temp, made, links);
        if result.is_err() {
            let _ = rack_project::remove_tree(&temp);
        }
        result
    }

    fn put_through(&self, temp: &Path, made: &Path, links: &BTreeMap<String, String>) -> Result<()> {
        let root = temp.join(FILES);
        fs::rename(made, &root).map_err(io_err("cannot take", made))?;
        for (at, to) in links {
            let at = root.join(at);
            fs::create_dir_all(at.parent().expect("a link lies in a folder")).map_err(io_err("cannot make the folder of", &at))?;
            symlink(to, &at).map_err(io_err("cannot make the link", &at))?;
        }
        // Until the clock's present tick is over, no stamp would count, and the next check would hash
        // every file again. A clock that was set back would keep it so for long: then they do not.
        let mut walked = walk(&root).map_err(io_err("cannot read", &root))?;
        for _ in 0..10 {
            if walked.0.values().all(Stamp::settled) {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(5));
            walked = walk(&root).map_err(io_err("cannot read", &root))?;
        }
        let (stamps, links) = walked;
        let boot = if stamps.values().all(Stamp::settled) { boot() } else { String::new() };
        let mut files = BTreeMap::new();
        for (rel, stamp) in stamps {
            let path = root.join(&rel);
            let sha256 = hash(&path).map_err(io_err("cannot read", &path))?;
            files.insert(rel, Entry { sha256, stamp });
        }
        self.seal(temp, &Record { key: self.key.clone(), boot, files, links })?;
        rack_project::remove_tree(&self.dir).map_err(io_err("cannot replace", &self.dir))?;
        fs::rename(temp, &self.dir).map_err(io_err("cannot put in place", &self.dir))
    }

    /// A new folder beside the part to make it in. What an ended making or [`Part::put`] left is
    /// removed first. The caller holds the part's lock.
    pub fn workshop(&self) -> Result<PathBuf> {
        let parent = self.dir.parent().expect("a part lies in a folder");
        rack_project::ensure_private_dir(parent)?;
        self.sweep()?;
        crate::archive::temp_dir(parent, &self.temp_stem())
    }

    fn temp_stem(&self) -> String {
        format!("{}-", self.dir.file_name().unwrap_or_default().to_string_lossy())
    }

    fn sweep(&self) -> Result<()> {
        let parent = self.dir.parent().expect("a part lies in a folder");
        let prefix = format!("{TEMP_PREFIX}{}", self.temp_stem());
        let entries = fs::read_dir(parent).map_err(io_err("cannot read", parent))?;
        for e in entries.flatten() {
            if e.file_name().to_string_lossy().starts_with(&prefix) {
                rack_project::remove_tree(&e.path()).map_err(io_err("cannot remove", &e.path()))?;
            }
        }
        Ok(())
    }
}

/// Why a part is made again, for the line rack says.
pub(crate) fn why(r: Reason) -> &'static str {
    match r {
        Reason::Unfinished => "what is there is unfinished",
        Reason::Outdated => "what is there was made for something else",
        Reason::Damaged => "what is there is damaged",
    }
}
