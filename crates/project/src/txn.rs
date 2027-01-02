//! A project's transactions (specification section 8.3's journal): the project's declaration,
//! its lock and its generated files are replaced all or none, under the project's lock.

use std::collections::BTreeMap;
use std::fs::{self, OpenOptions};
use std::io::{self, Write};
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt};
use std::path::{Path, PathBuf};
use std::time::Duration;

use rack_failure::{Code, Error, Result};
use rack_schema::{Member, Mode, Value};

use crate::generate::{BUILD_FILE, MODULE_FILE};
use crate::home::{Home, Homes, REPORTS};
use crate::manifest::{LOCK_FILE, MANIFEST_FILE, read_bounded, sha256};
use crate::workspace::WORKSPACE_FILE;
use crate::{Lock, TEMP_PREFIX, folders, skills, Wait, acquire_telling, clean_temp, ensure_private_dir, random_suffix, sync_dir, write_file_atomic};

/// The folder in the copy of a project that Bazel is given, where rack puts the toolchain's link and the registry that
/// MODULE.bazel names. A project itself has none, but one that an earlier rack left ([`Project::end_old_state`]).
pub const STATE_DIR: &str = ".rack";
pub(crate) const TXN_NAME: &str = "txn";
pub(crate) const JOURNAL_NAME: &str = "journal.json";
/// Where the files that rack writes of a project lie in the home of a command with another toolchain.
const FILES_NAME: &str = "files";

/// The files a project transaction may replace: the project's declaration, its lock and the
/// generated files.
pub const TRANSACTED: [&str; 4] = [MANIFEST_FILE, LOCK_FILE, MODULE_FILE, BUILD_FILE];

/// Whether a transaction may write the file at `path`, from the folder it is of: the lock and the
/// list of a workspace's members there, the manifest and generated files of any member, and the files of an agent's skills.
fn transacted(path: &str) -> bool {
    if skills::is_skills_own(path) {
        return true;
    }
    match path.rsplit_once('/') {
        None => TRANSACTED.contains(&path) || path == WORKSPACE_FILE,
        Some((folder, name)) => name != LOCK_FILE && TRANSACTED.contains(&name) && folder.split('/').all(|s| !matches!(s, "" | "." | "..")),
    }
}

/// How long an operation waits by default for another that holds the project.
pub const DEFAULT_PROJECT_WAIT: Duration = Duration::from_secs(30 * 60);

/// The bound on a project file rack reads.
const PROJECT_FILE_LIMIT: u64 = 4 << 20;

/// The folder of a project or a workspace, held by one rack operation. Dropping it releases it.
#[derive(Debug)]
pub struct Project {
    pub dir: PathBuf,
    /// Where the files are that rack writes of it: in its folder, or, where a command has another toolchain than the project's, in the home.
    files: PathBuf,
    home: Home,
    lock: Lock,
}

/// Writes a new file, mode 0644, and its folders, mode 0755.
pub(crate) fn write_new(file: &Path, data: &[u8]) -> Result<()> {
    let parent = file.parent().expect("a file to write lies in a folder");
    fs::DirBuilder::new().recursive(true).mode(0o755).create(parent).map_err(|e| Error::wrap(Code::Io, e, format!("cannot make {}", parent.display())))?;
    let shown = file.display();
    let mut f = OpenOptions::new().write(true).create_new(true).mode(0o644).open(file).map_err(|e| Error::wrap(Code::Io, e, format!("cannot write {shown}")))?;
    f.write_all(data).map_err(|e| Error::wrap(Code::Io, e, format!("cannot write {shown}")))?;
    f.sync_all().map_err(|e| Error::wrap(Code::Io, e, format!("cannot sync {shown}")))
}

/// Makes a new folder `dir/<prefix><random>`, mode 0700, as Go's os.MkdirTemp does.
pub(crate) fn make_temp_dir(dir: &Path, prefix: &str) -> io::Result<PathBuf> {
    loop {
        let path = dir.join(format!("{prefix}{}", random_suffix()));
        match fs::DirBuilder::new().mode(0o700).create(&path) {
            Ok(()) => return Ok(path),
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(e),
        }
    }
}

/// A file that a transaction replaces: its path, and the SHA-256 of the bytes that it had before, if it was there, and of
/// its new ones.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Entry {
    name: String,
    before: Option<String>,
    after: String,
}

/// The journal of a committed transaction: its files, sorted by name.
fn journal(entries: &[Entry]) -> Vec<u8> {
    let of = |e: &Entry| Value::obj(vec![rack_schema::m("after", Value::str(&e.after)), rack_schema::m("before", e.before.as_ref().map_or(Value::Null, Value::str)), rack_schema::m("name", Value::str(&e.name))]);
    rack_schema::canonical(&Value::arr(entries.iter().map(of).collect())).expect("a journal of names and digests encodes")
}

/// Reads a journal, which has just what [`journal`] writes.
fn read_journal(data: &[u8]) -> std::result::Result<Vec<Entry>, String> {
    let v = rack_schema::parse(data, Mode::IJson, 0).map_err(|e| e.to_string())?;
    let Value::Array(items) = v else { return Err("it is not a list".into()) };
    let digest = |v: &Value| match v {
        Value::String(s) if s.len() == 64 && s.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b)) => Ok(s.clone()),
        _ => Err("an entry has something else than a digest".to_string()),
    };
    let entry = |item: &Value| {
        let Value::Object(members) = item else { return Err(format!("an entry is a {}", item.kind())) };
        let of = |name: &str| members.iter().find(|m: &&Member| m.name == name).map(|m| &m.value).ok_or_else(|| format!("an entry has no {name}"));
        let before = match of("before")? {
            Value::Null => None,
            v => Some(digest(v)?),
        };
        let Value::String(name) = of("name")? else { return Err("an entry's name is no text".into()) };
        Ok(Entry { name: name.clone(), before, after: digest(of("after")?)? })
    };
    items.iter().map(entry).collect()
}

/// Where a file's new bytes lie before they are renamed over it: beside it, so that the rename stays on one disk. The name
/// is always the same, so that what a crash leaves there is written over, or removed, by the operation that goes on.
fn beside(target: &Path) -> PathBuf {
    target.with_file_name(format!("{TEMP_PREFIX}{TXN_NAME}-{}", target.file_name().unwrap_or_default().to_string_lossy()))
}

/// Puts the entries of a staging folder and of every folder below it that holds one of these files
/// on disk, the deepest first: the rename that commits them must lead to all of them after a power
/// cut too.
fn sync_staged(staging: &Path, entries: &[Entry]) -> Result<()> {
    let mut folders: Vec<&Path> = entries.iter().flat_map(|e| Path::new(&e.name).ancestors().skip(1)).collect();
    folders.sort_by_key(|f| (std::cmp::Reverse(f.components().count()), *f));
    folders.dedup();
    folders.into_iter().try_for_each(|f| if f.as_os_str().is_empty() { Ok(()) } else { sync_dir(&staging.join(f)) })?;
    sync_dir(staging)
}

/// Marks a change of the files on disk, for the tests of what a crash after it leaves.
fn changed() {
    #[cfg(test)]
    crate::crash::tell(crate::crash::Event::Changed);
}

impl Project {
    /// Takes the project's transaction lock, waiting up to `wait` for another operation that
    /// holds it (then failing with LOCKED), and finishes or discards what an interrupted
    /// transaction left. A zero wait means [`DEFAULT_PROJECT_WAIT`]. What rack makes for the project goes to its home, one of
    /// `homes`, and what an earlier rack kept in the project itself is ended.
    pub fn open(dir: &Path, homes: &Homes, wait: Wait) -> Result<Project> {
        let wait = wait.or(DEFAULT_PROJECT_WAIT);
        let p = Project::hold(dir, homes.of(dir)?, wait)?;
        p.end_old_state(&p.dir, wait)?;
        Ok(p)
    }

    /// Opens a project that rack made for itself for a while, in a folder that it removes: what it makes for the project is
    /// kept in that folder too.
    pub fn open_within(dir: &Path, wait: Wait) -> Result<Project> {
        Project::hold(dir, Home::within(dir), wait.or(DEFAULT_PROJECT_WAIT))
    }

    fn hold(dir: &Path, home: Home, wait: Wait) -> Result<Project> {
        let dir = std::path::absolute(dir).map_err(|e| Error::wrap(Code::Io, e, "cannot resolve the project folder"))?;
        ensure_private_dir(home.lock.parent().expect("a lock lies in a folder"))?;
        let lock = acquire_telling(&home.lock, wait)?;
        home.make()?;
        let p = Project { files: dir.clone(), dir, home, lock };
        p.recover()?;
        clean_temp(&p.home.dir)?;
        Ok(p)
    }

    /// The project of a home that is being cleared, whose `lock` is held. What was cut off in it is not finished.
    pub(crate) fn of_home(home: Home, lock: Lock) -> Project {
        Project { dir: home.project().to_path_buf(), files: home.project().to_path_buf(), home, lock }
    }

    pub(crate) fn into_lock(self) -> Lock {
        self.lock
    }

    /// The project for a command with another toolchain than its own: its sources are read where they are, and its rack.toml, its lock, its build
    /// files and all that is made of it lie in a folder of the home for that toolchain. Nothing in the project's folder is written.
    pub fn with(self, toolchain: &str) -> Result<Project> {
        let home = self.home.with(toolchain);
        home.make()?;
        let p = Project { files: home.at(FILES_NAME), home, ..self };
        ensure_private_dir(&p.files)?;
        p.recover()?;
        clean_temp(&p.home.dir)?;
        Ok(p)
    }

    /// Whether it is one of [`Project::with`].
    pub fn is_with_another(&self) -> bool {
        self.files != self.dir
    }

    /// Reads rack.lock; `None` when there is none.
    pub fn read_lock(&self) -> Result<Option<(rack_schema::Lock, Vec<u8>)>> {
        crate::read_lock(&self.files)
    }

    /// Releases the project.
    pub fn close(self) -> Result<()> {
        self.lock.release()
    }

    /// Where rack keeps what it makes for the project.
    pub fn home(&self) -> &Home {
        &self.home
    }

    /// A path in the project's home.
    pub fn state(&self, rel: &str) -> PathBuf {
        self.home.at(rel)
    }

    /// A path in the folder of the project's logs and reports.
    pub fn reports(&self, rel: &str) -> PathBuf {
        let reports = self.home.at(REPORTS);
        if rel.is_empty() { reports } else { reports.join(rel) }
    }

    /// Replaces the given files of the project, all or none: each new file is written and
    /// synced in a temporary folder with a journal of the set; the folder is renamed to
    /// txn, which commits the transaction; then each file is copied beside the one it replaces and renamed over it,
    /// and the folder removed. A crash before the commit leaves the project as it was; one after it is
    /// finished when the project is next opened. The project may be on another disk than rack's folder.
    pub fn commit(&self, files: &BTreeMap<String, Vec<u8>>) -> Result<()> {
        if files.is_empty() {
            return Ok(());
        }
        let mut entries = Vec::new();
        for (name, data) in files {
            if !transacted(name) {
                return Err(Error::new(Code::Internal, format!("a project transaction cannot write {name}")));
            }
            entries.push(Entry { name: name.clone(), before: self.digest_of(name)?, after: sha256(data) });
        }
        let state = self.state("");
        let staging = make_temp_dir(&state, &format!("{TEMP_PREFIX}{TXN_NAME}-")).map_err(|e| Error::wrap(Code::Io, e, "cannot stage the project's files"))?;
        let committed = (|| {
            for e in &entries {
                write_new(&staging.join(&e.name), &files[&e.name])?;
                changed();
            }
            write_new(&staging.join(JOURNAL_NAME), &journal(&entries))?;
            changed();
            sync_staged(&staging, &entries)?;
            fs::rename(&staging, self.state(TXN_NAME)).map_err(|e| Error::wrap(Code::Io, e, "cannot commit the project's files"))?;
            changed();
            Ok(())
        })();
        if let Err(e) = committed {
            let _ = crate::remove_tree(&staging);
            return Err(e);
        }
        sync_dir(&state)?;
        self.finish()
    }

    /// The digest of one of the project's files as it is now, if it is there.
    fn digest_of(&self, name: &str) -> Result<Option<String>> {
        if skills::is_skills_own(name) {
            let mut above: Vec<&str> = name.split('/').collect();
            above.pop();
            match folders::find(&self.dir, &above) {
                folders::Found::Folder(_) => {}
                folders::Found::None => return Ok(None),
                folders::Found::Refused(at) => return Err(Error::new(Code::Io, folders::refused(&at))),
            }
        }
        Ok(read_bounded(&self.files.join(name), PROJECT_FILE_LIMIT)?.map(|data| sha256(&data)))
    }

    /// Finishes a committed transaction, if one is left.
    fn recover(&self) -> Result<()> {
        match fs::symlink_metadata(self.state(TXN_NAME)) {
            Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(()),
            _ => self.finish(),
        }
    }

    /// Puts a committed transaction's files in place. A file that has its new bytes is done, and one that has the bytes from
    /// before is replaced. Any other was edited since the transaction was cut off: then nothing is written over.
    pub(crate) fn finish(&self) -> Result<()> {
        let txn = self.state(TXN_NAME);
        for (name, data) in self.to_replace()? {
            if skills::is_skills_own(&name) {
                self.make_folders_of(&name)?;
            }
            let target = self.files.join(&name);
            let new = beside(&target);
            write_new(&new, &data)?;
            changed();
            fs::rename(&new, &target).map_err(|e| {
                let _ = fs::remove_file(&new);
                Error::wrap(Code::Io, e, format!("cannot replace {}", target.display()))
            })?;
            changed();
            sync_dir(target.parent().expect("a project's file lies in a folder"))?;
        }
        sync_dir(&self.files)?;
        // The transaction ends whole, its journal and the members' folders at once: what a
        // crash leaves of it from here on is a temporary folder, which the next operation clears.
        let state = self.state("");
        let done = state.join(format!("{TEMP_PREFIX}{TXN_NAME}-{}", random_suffix()));
        fs::rename(&txn, &done).map_err(|e| Error::wrap(Code::Io, e, "cannot finish the transaction"))?;
        changed();
        sync_dir(&state)?;
        crate::remove_tree(&done).map_err(|e| Error::wrap(Code::Io, e, "cannot clear the finished transaction"))
    }

    /// Whether [`Project::finish`] can put every file of a committed transaction in place.
    pub(crate) fn can_finish(&self) -> Result<()> {
        for (name, _) in self.to_replace()? {
            // The nearest folder that is there: a skill's may have to be made.
            let folder = self.dir.join(&name).ancestors().skip(1).find(|d| d.is_dir()).map(Path::to_path_buf).unwrap_or_else(|| self.dir.clone());
            let path = std::ffi::CString::new(std::os::unix::ffi::OsStrExt::as_bytes(folder.as_os_str())).map_err(|e| Error::wrap(Code::Io, e, "a path has a zero byte"))?;
            // SAFETY: the path is a string that ends in a zero byte and outlives the call.
            if unsafe { libc::access(path.as_ptr(), libc::W_OK) } != 0 {
                return Err(Error::wrap(Code::Io, io::Error::last_os_error(), format!("cannot write to {}", folder.display())));
            }
        }
        Ok(())
    }

    /// The files of a committed transaction that are not in place yet, with their new bytes. A file that somebody edited since is
    /// an error, and so is a damaged transaction.
    fn to_replace(&self) -> Result<Vec<(String, Vec<u8>)>> {
        let txn = self.state(TXN_NAME);
        let shown = txn.display();
        let data = fs::read(txn.join(JOURNAL_NAME)).map_err(|e| Error::wrap(Code::Io, e, format!("{shown} is damaged: it has no journal")))?;
        let entries = read_journal(&data).map_err(|e| Error::wrap(Code::Io, io::Error::other(e), format!("{shown} is damaged: its journal does not parse")))?;
        let mut replace = Vec::new();
        for e in &entries {
            let name = &e.name;
            if !transacted(name) {
                return Err(Error::new(Code::Io, format!("{shown} is damaged: its journal names {name}")));
            }
            let now = self.digest_of(name)?;
            // What a crash left there is no file of the project's, whatever becomes of the transaction.
            let left = beside(&self.files.join(name));
            match fs::remove_file(&left) {
                Err(e) if !matches!(e.kind(), io::ErrorKind::NotFound | io::ErrorKind::NotADirectory) => return Err(Error::wrap(Code::Io, e, format!("cannot remove {}", left.display()))),
                _ => {}
            }
            if now.as_ref() == Some(&e.after) {
                continue;
            }
            if now != e.before {
                return Err(Error::new(Code::Io, format!("rack was cut off while it changed {name}, which was edited since: nothing is written over"))
                    .hint(format!("what rack would have written is {}: put what you want into {name}, then remove {shown}", txn.join(name).display()))
                    .with("file", name.clone())
                    .with("folder", shown.to_string()));
            }
            let new = read_bounded(&txn.join(name), PROJECT_FILE_LIMIT)?.filter(|data| sha256(data) == e.after);
            replace.push((name.clone(), new.ok_or_else(|| Error::new(Code::Io, format!("{shown} is damaged: it has not the new {name}")))?));
        }
        Ok(replace)
    }

    /// Makes the folders that a skill's file lies in, those that are not there, and puts them on disk. None is made behind a link.
    fn make_folders_of(&self, name: &str) -> Result<()> {
        let mut above: Vec<&str> = name.split('/').collect();
        above.pop();
        if let folders::Found::Folder(_) = folders::find(&self.dir, &above) {
            return Ok(());
        }
        folders::make(&self.dir, &above).map_err(|at| Error::new(Code::Io, folders::refused(&at)))?;
        changed();
        (0..above.len()).rev().try_for_each(|n| sync_dir(&above[..n].iter().fold(self.dir.clone(), |p, name| p.join(name))))
    }

    /// Reads one of the files that rack writes of the project; `None` when it does not exist.
    pub fn read_file(&self, name: &str) -> Result<Option<Vec<u8>>> {
        read_bounded(&self.files.join(name), PROJECT_FILE_LIMIT)
    }

    /// Keeps a copy of a file rack is about to replace, `name` its path from the folder, outside the cache, since nobody can
    /// make it again, and returns its path.
    pub fn backup(&self, name: &str, data: &[u8]) -> Result<PathBuf> {
        ensure_private_dir(&self.home.replaced)?;
        let path = self.home.replaced.join(format!("{}.hand-edited-{}", name.replace('/', "-"), &sha256(data)[..16]));
        if fs::read(&path).is_ok_and(|existing| existing == data) {
            return Ok(path);
        }
        write_file_atomic(&path, data, 0o600)?;
        Ok(path)
    }
}
