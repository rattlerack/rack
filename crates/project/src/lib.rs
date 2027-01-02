//! rack's projects and on-disk transactions (specification sections 7.5, 7.6, 8.2 and 8.3, and
//! S04): OS advisory locks that serialize installs and updates, atomic replacement of files,
//! private state directories; a project's rack.toml and rack.lock, its generated MODULE.bazel
//! and BUILD.bazel with their seals, the decisions whether its lock is fresh and what rack lock
//! does with its generated files, rack init, and the project's transactions.
//!
//! The flock loops of [`Lock`] are adapted from QuickRust's `ExclusiveLock::try_acquire` and
//! `SharedLock::try_acquire` (`src/util.rs`, github.com/machinefabric/quickrust at 651ee2f,
//! Apache-2.0), and [`ensure_private_dir`] makes its directories as QuickRust's
//! `create_private_dir` does; NOTICE records the copy.

use std::fs::{self, File, OpenOptions};
use std::hash::{BuildHasher, Hasher};
use std::io::{self, Write};
use std::os::unix::fs::{DirBuilderExt, MetadataExt, OpenOptionsExt, PermissionsExt};
use std::os::unix::io::AsRawFd;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use rack_progress::Progress;
use rack_failure::{Code, Error, Result};
use sha2::{Digest, Sha256};

pub mod ask;
mod attributes;
mod authored;
mod bins;
mod builds;
mod built;
mod scripts;
mod check;
mod clear;
mod clearing;
pub mod folders;
mod dependencies;
mod fresh;
mod generate;
mod given;
mod home;
mod init;
mod links;
mod manifest;
mod members;
mod old;
mod proofs;
mod said;
mod skills;
mod source;
pub(crate) mod txn;
mod workspace;

pub use ask::{Asked, ask};
pub use attributes::{ATTRIBUTES, Attribute, Rule, Unsaid};
pub use authored::{BUILD_FILES, NotTaken, Unsettled, not_taken, settled, unreadable};
pub use bins::{BINS, Bin, BinsRefusal, chosen, decide_bins, started};
pub use built::{BuiltAction, BuiltFacts, Ended, Need, RecordKind, RecordPlace, RecordStep, Tests, Work, WorkWhy, after, decide_built};
pub use clear::{Cleared, ClearedWith, Kept, Unfinished, bytes_under};
pub use clearing::{Asker, Change, Checks, Clear, ClearAction, GRACE, HomeFacts, StaysWhy, checks_kept, decide_clear};
pub use check::{Answer, CheckFacts, CheckPlan, Of, PartAction, PartFacts, Reason, Said, decide_check, decide_part, goes_on, say};
pub use dependencies::{Label, label};
pub use fresh::{Generated, GeneratedVerdict, LockFacts, LockVerdict, MemberFacts, decide_fresh, decide_generated, modified_files};
pub use generate::{
    BUILD_FILE, GENERATED_FILES, GeneratedState, HEADER, MODULE_FILE, TOOLCHAIN_LINK, LINUX_LOGIC_LABEL, STD_LABEL, classify_generated, NoVerdict, UNPROVED_SUFFIX, PROCESS, library_label, RAN_OUT, RAN_SAID, SCRIPT_FILE, SCRIPT_PROGRAM, Foreign, Linked, Staging, crate_target, script_target, generate_build, generate_build_of_script, generate_build_over, generate_build_staged, generate_module, generate_root_module, member_target, can_label, root_target, sealed,
    test_target,
};
pub use home::{EDITOR, HELD, Home, Homes, OUT, PROJECT_NAME, REPORTS};
pub use init::{INITIAL_VERSION, InitResult, TEMPLATES, check_new, init, init_with_skills, left_as_made, rename_no_replace};
pub use links::{Owner, Speaker, Told, clash, links_without_script, told};
pub use manifest::{LOCK_FILE, MANIFEST_FILE, edit_manifest, encode_lock, manifest_sha256, read_bounded, read_lock, read_manifest, read_manifest_file, sha256, sha256_of};
pub use members::{MemberInfo, Refusal, Turn, below, decide_workspace, turn, unpublished};
pub use said::{Fate, Verdict, verdict};
pub use scripts::{ScriptAction, ScriptFacts, ScriptWhy, decide_script};
pub use builds::{Build, PlannedMember, builds, built};
pub use proofs::{Fault, Harm, ImportFacts, ImportVerdict, Library, Purpose, RecordAction, RecordFacts, Reuse, budget, decide_import, decide_record, kept, library, reuse};
pub use skills::{Action, At, BROUGHT_SKILLS, Found, SKILLS, SKILLS_RECORD, Skills, SkillsPlan, SkillsWritten, decide_file, decide_skills, skills_toolchain};
pub use given::Given;
pub use source::{Files, Shown, project_asks_for_feature, project_calls_rust, project_has_script, project_shows, project_shows_tests};
pub use workspace::{CanCode, CrateCode, Member, Part, Place, SOURCE_FOLDERS, Source, WORKSPACE_FILE, Workspace, init_member, lists_none, locate, member_path, workspace_above};
pub use txn::{DEFAULT_PROJECT_WAIT, Project, STATE_DIR, TRANSACTED};

/// The start of the name of every temporary file or directory rack makes. Whatever carries it
/// is never installed state: [`clean_temp`] removes it.
pub const TEMP_PREFIX: &str = ".rack-tmp-";

/// Makes `dir` (and its parents) if needed, mode 0700, and refuses one that is a symbolic
/// link, is not a directory, belongs to another user, or can be written by group or others.
pub fn ensure_private_dir(dir: &Path) -> Result<()> {
    let shown = dir.display();
    if !dir.is_absolute() {
        return Err(Error::new(Code::Io, format!("state directory {shown} is not an absolute path")));
    }
    fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(dir)
        .map_err(|e| Error::wrap(Code::Io, e, format!("cannot make state directory {shown}")))?;
    let info = fs::symlink_metadata(dir).map_err(|e| Error::wrap(Code::Io, e, format!("cannot read state directory {shown}")))?;
    if info.file_type().is_symlink() {
        return Err(Error::new(Code::Io, format!("state directory {shown} is a symbolic link")));
    }
    if !info.is_dir() {
        return Err(Error::new(Code::Io, format!("state directory {shown} is not a directory")));
    }
    // SAFETY: getuid has no preconditions and cannot fail.
    let uid = unsafe { libc::getuid() };
    if info.uid() != uid {
        return Err(Error::new(Code::Io, format!("state directory {shown} belongs to user {}, not to this user", info.uid())));
    }
    let perm = info.permissions().mode() & 0o777;
    if perm & 0o022 != 0 {
        return Err(Error::new(Code::Io, format!("state directory {shown} can be written by group or others (mode {perm:o})")));
    }
    Ok(())
}

/// Makes `dir` and those above it that are not there, mode 0755 whatever the umask is.
pub fn make_shared_dir(dir: &Path) -> Result<()> {
    let failed = |e| Error::wrap(Code::Io, e, format!("cannot make {}", dir.display()));
    if dir.is_dir() {
        return Ok(());
    }
    if let Some(parent) = dir.parent() {
        make_shared_dir(parent)?;
    }
    match fs::DirBuilder::new().mode(0o755).create(dir) {
        Err(e) if e.kind() == io::ErrorKind::AlreadyExists => Ok(()),
        made => made.and_then(|()| fs::set_permissions(dir, fs::Permissions::from_mode(0o755))).map_err(failed),
    }
}

/// [`make_shared_dir`], for a folder of which nobody but its user may change anything: it refuses it where it, or one above it, is a link, or
/// can be written by another than this user and root.
pub fn ensure_shared_dir(dir: &Path) -> Result<()> {
    make_shared_dir(dir)?;
    match written_by_others(dir)? {
        Some(open) => Err(Error::new(Code::Io, format!("{} is not this user's alone to change: {open}", dir.display()))),
        None => Ok(()),
    }
}

/// Why another than this user and root could change what lies at `path`, by it or a folder above it; none where nobody could.
pub fn written_by_others(path: &Path) -> Result<Option<String>> {
    // SAFETY: getuid has no preconditions and cannot fail.
    written_by_others_than(unsafe { libc::getuid() }, path)
}

/// Why another than the user `own` and root could change what lies at `path`, by it or a folder above it; none where nobody could.
pub fn written_by_others_than(own: u32, path: &Path) -> Result<Option<String>> {
    for at in path.ancestors() {
        let info = fs::symlink_metadata(at).map_err(|e| Error::wrap(Code::Io, e, format!("cannot read {}", at.display())))?;
        let shown = at.display();
        if info.file_type().is_symlink() {
            return Ok(Some(format!("{shown} is a link")));
        }
        if info.uid() != own && info.uid() != 0 {
            return Ok(Some(format!("{shown} belongs to {}", user_name(info.uid()))));
        }
        // In a folder with the sticky bit, such as /tmp, nobody replaces what is another's.
        let mode = info.permissions().mode();
        if mode & 0o022 != 0 && !(info.is_dir() && mode & 0o1000 != 0) {
            return Ok(Some(format!("{shown} can be written by others (mode {:o})", mode & 0o777)));
        }
    }
    Ok(None)
}

/// A user as a person is told of them: by the name that /etc/passwd has for the id, where it has one.
pub fn user_name(uid: u32) -> String {
    let users = fs::read_to_string("/etc/passwd").unwrap_or_default();
    let name = users.lines().find_map(|l| {
        let mut fields = l.split(':');
        let name = fields.next()?;
        (fields.nth(1)?.parse() == Ok(uid)).then_some(name)
    });
    match name {
        Some(name) if uid == 0 => name.into(),
        Some(name) => format!("user {name}"),
        None if uid == 0 => "root".into(),
        None => format!("user {uid}"),
    }
}

/// A name no other file in the directory is likely to have: a temporary file is created
/// exclusively under it, and a clash is retried.
fn random_suffix() -> u64 {
    std::collections::hash_map::RandomState::new().build_hasher().finish()
}

/// Replaces `path` with `data`: written to a temporary file in the same directory, synced,
/// renamed over `path`, and the directory synced, so that `path` holds either its old bytes or
/// all of the new ones.
pub fn write_file_atomic(path: &Path, data: &[u8], perm: u32) -> Result<()> {
    write_atomic(path, perm, |file| file.write_all(data).map_err(|e| Error::wrap(Code::Io, e, format!("cannot write {}", path.display()))))
}

/// [`write_file_atomic`] with all that `from` gives, of which only a part is in memory at a time. It returns how many bytes that were, and their
/// SHA-256.
pub fn copy_file_atomic(path: &Path, from: &mut dyn io::Read, perm: u32) -> Result<(u64, String)> {
    let (mut hash, mut size) = (Sha256::new(), 0);
    write_atomic(path, perm, |file| {
        let mut part = vec![0; 1 << 18];
        loop {
            let n = match from.read(&mut part) {
                Ok(0) => return Ok(()),
                Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
                read => read.map_err(|e| Error::wrap(Code::Io, e, format!("cannot read what goes to {}", path.display())))?,
            };
            hash.update(&part[..n]);
            size += n as u64;
            file.write_all(&part[..n]).map_err(|e| Error::wrap(Code::Io, e, format!("cannot write {}", path.display())))?;
        }
    })?;
    Ok((size, manifest::hex(hash.finalize().as_slice())))
}

fn write_atomic(path: &Path, perm: u32, write: impl FnOnce(&mut File) -> Result<()>) -> Result<()> {
    let shown = path.display();
    let dir = path.parent().filter(|p| !p.as_os_str().is_empty()).unwrap_or(Path::new("."));
    let base = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    let (mut file, temp) = loop {
        let temp = dir.join(format!("{TEMP_PREFIX}{base}-{}", random_suffix()));
        match OpenOptions::new().write(true).create_new(true).mode(0o600).open(&temp) {
            Ok(f) => break (f, temp),
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(Error::wrap(Code::Io, e, format!("cannot write {shown}"))),
        }
    };
    let written = (|| -> Result<()> {
        file.set_permissions(fs::Permissions::from_mode(perm)).map_err(|e| Error::wrap(Code::Io, e, format!("cannot write {shown}")))?;
        write(&mut file)?;
        file.sync_all().map_err(|e| Error::wrap(Code::Io, e, format!("cannot sync {shown}")))?;
        drop(file);
        fs::rename(&temp, path).map_err(|e| Error::wrap(Code::Io, e, format!("cannot replace {shown}")))
    })();
    if let Err(e) = written {
        let _ = fs::remove_file(&temp);
        return Err(e);
    }
    sync_dir(dir)
}

/// Flushes a directory's entries to disk.
pub fn sync_dir(dir: &Path) -> Result<()> {
    let shown = dir.display();
    let d = File::open(dir).map_err(|e| Error::wrap(Code::Io, e, format!("cannot sync {shown}")))?;
    d.sync_all().map_err(|e| Error::wrap(Code::Io, e, format!("cannot sync {shown}")))?;
    #[cfg(test)]
    crash::tell(crash::Event::Synced(dir));
    Ok(())
}

/// Removes every temporary file and directory rack left directly in `dir`, as an interrupted
/// operation would. Call it holding `dir`'s lock.
pub fn clean_temp(dir: &Path) -> Result<()> {
    let entries = match fs::read_dir(dir) {
        Ok(entries) => entries,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(()),
        Err(e) => return Err(Error::wrap(Code::Io, e, format!("cannot read {}", dir.display()))),
    };
    for entry in entries {
        let entry = entry.map_err(|e| Error::wrap(Code::Io, e, format!("cannot read {}", dir.display())))?;
        if entry.file_name().to_string_lossy().starts_with(TEMP_PREFIX) {
            let path = entry.path();
            remove_tree(&path).map_err(|e| Error::wrap(Code::Io, e, format!("cannot remove temporary {}", path.display())))?;
        }
    }
    Ok(())
}

/// Makes every folder under `path` writable by its owner, each before it is read, never
/// following a link. What cannot be changed fails in the removal that follows.
fn make_owner_writable(path: &Path) {
    let Ok(info) = fs::symlink_metadata(path) else { return };
    if !info.is_dir() {
        return;
    }
    let _ = fs::set_permissions(path, fs::Permissions::from_mode(0o700));
    if let Ok(entries) = fs::read_dir(path) {
        for entry in entries.flatten() {
            make_owner_writable(&entry.path());
        }
    }
}

/// Removes `path` and everything under it, if it exists. It first makes every folder in it
/// writable by its owner: a toolchain tree, and a staged one an interrupted install left, is
/// read-only, and only root can remove a read-only tree as it is. Links are removed, never
/// followed.
pub fn remove_tree(path: &Path) -> io::Result<()> {
    match fs::symlink_metadata(path) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(()),
        Err(e) => return Err(e),
        Ok(info) if !info.is_dir() => return fs::remove_file(path),
        Ok(_) => {}
    }
    make_owner_writable(path);
    fs::remove_dir_all(path)
}

/// A held transaction lock: an OS advisory lock (flock) on a lock file. It serializes every
/// operation on the state it guards, between threads and between processes, and the OS
/// releases it if its holder dies. Dropping it releases it.
#[derive(Debug)]
pub struct Lock {
    file: File,
    path: PathBuf,
}

/// How often [`acquire`] retries a lock another holder has.
const POLL_INTERVAL: Duration = Duration::from_millis(20);

/// How an operation waits for another that holds what it needs.
#[derive(Clone, Copy)]
pub struct Wait<'a> {
    /// How long at most; zero means the default of what is waited for.
    pub limit: Duration,
    /// Where it is told that the operation waits.
    pub progress: &'a Progress,
    /// Whether to give up now.
    pub stop: &'a (dyn Fn() -> bool + 'a),
}

impl Wait<'_> {
    /// The wait, with `default` for a limit of zero.
    pub fn or(self, default: Duration) -> Self {
        if self.limit.is_zero() { Wait { limit: default, ..self } } else { self }
    }
}

/// [`acquire`], telling that it waits, and giving up when asked to.
pub fn acquire_telling(path: &Path, wait: Wait) -> Result<Lock> {
    telling(path, libc::LOCK_EX, wait)
}

/// [`acquire_shared`], telling that it waits, and giving up when asked to.
pub fn acquire_shared_telling(path: &Path, wait: Wait) -> Result<Lock> {
    telling(path, libc::LOCK_SH, wait)
}

fn telling(path: &Path, how: libc::c_int, wait: Wait) -> Result<Lock> {
    match acquire_how(path, how, Some(Duration::ZERO), &|| false) {
        Err(e) if e.code == Code::Locked => {}
        taken => return taken,
    }
    let _waiting = wait.progress.waiting(format!("another rack, which holds {}", path.display()));
    acquire_how(path, how, Some(wait.limit), wait.stop)
}

/// Takes the exclusive lock on `path`, creating the lock file if needed, and waits for
/// another holder for at most `wait` (without bound if `None`): then it fails with LOCKED.
pub fn acquire(path: &Path, wait: Option<Duration>) -> Result<Lock> {
    acquire_how(path, libc::LOCK_EX, wait, &|| false)
}

/// Takes a shared lock on `path`, which any number of holders may have at once and which keeps
/// [`acquire`] waiting: an operation that uses a thing holds it shared, and one that removes
/// the thing exclusive.
pub fn acquire_shared(path: &Path, wait: Option<Duration>) -> Result<Lock> {
    acquire_how(path, libc::LOCK_SH, wait, &|| false)
}

fn acquire_how(path: &Path, how: libc::c_int, wait: Option<Duration>, stop: &dyn Fn() -> bool) -> Result<Lock> {
    let deadline = wait.map(|w| Instant::now() + w);
    loop {
        let lock = acquire_file(path, how, deadline, stop)?;
        // Its last holder may have cleared the lock with what it guards, and another may have made it anew: the one to have
        // is the one that is there.
        if lock.is_there() {
            return Ok(lock);
        }
    }
}

fn acquire_file(path: &Path, how: libc::c_int, deadline: Option<Instant>, stop: &dyn Fn() -> bool) -> Result<Lock> {
    let shown = path.display();
    let file = OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .mode(0o600)
        .open(path)
        .map_err(|e| Error::wrap(Code::Io, e, format!("cannot open lock {shown}")))?;
    loop {
        // SAFETY: the descriptor is the open file's own, alive for the call.
        if unsafe { libc::flock(file.as_raw_fd(), how | libc::LOCK_NB) } == 0 {
            return Ok(Lock { file, path: path.to_path_buf() });
        }
        let e = io::Error::last_os_error();
        match e.kind() {
            io::ErrorKind::Interrupted | io::ErrorKind::WouldBlock => {}
            _ => return Err(Error::wrap(Code::Io, e, format!("cannot lock {shown}"))),
        }
        if stop() || deadline.is_some_and(|d| Instant::now() >= d) {
            return Err(Error::new(Code::Locked, format!("another rack operation holds {shown}")).with("lock", shown.to_string()));
        }
        std::thread::sleep(POLL_INTERVAL);
    }
}

impl Lock {
    /// Whether the file that is locked is the one at the lock's path.
    fn is_there(&self) -> bool {
        let of = |m: fs::Metadata| (m.dev(), m.ino());
        match (self.file.metadata(), fs::metadata(&self.path)) {
            (Ok(held), Ok(there)) => of(held) == of(there),
            _ => false,
        }
    }

    /// Removes the lock's file, once what it guards is gone, and gives the lock up. Whoever waits for it makes a new one.
    pub fn remove(self) -> Result<()> {
        fs::remove_file(&self.path).map_err(|e| Error::wrap(Code::Io, e, format!("cannot remove {}", self.path.display())))
    }

    /// Gives the lock up.
    pub fn release(self) -> Result<()> {
        self.unlock().map_err(|e| Error::wrap(Code::Io, e, format!("cannot unlock {}", self.path.display())))
    }

    fn unlock(&self) -> io::Result<()> {
        // SAFETY: the descriptor is the open file's own, alive for the call.
        if unsafe { libc::flock(self.file.as_raw_fd(), libc::LOCK_UN) } == 0 { Ok(()) } else { Err(io::Error::last_os_error()) }
    }
}

impl Drop for Lock {
    /// Closing the file is not enough: a program that another thread is starting has the same open file
    /// until it becomes that program, and would hold the lock as long.
    fn drop(&mut self) {
        let _ = self.unlock();
    }
}

/// What a transaction has done, told to a test that asks what a crash or a power cut at that moment
/// would leave.
#[cfg(test)]
pub(crate) mod crash {
    use std::cell::RefCell;
    use std::path::Path;

    pub enum Event<'a> {
        /// A change of the files on disk.
        Changed,
        /// The folder's entries are on disk.
        Synced(&'a Path),
    }

    type Listener = Box<dyn FnMut(Event)>;
    thread_local!(static LISTENER: RefCell<Option<Listener>> = const { RefCell::new(None) });

    pub fn listen(to: Option<Listener>) {
        LISTENER.with(|l| *l.borrow_mut() = to);
    }

    pub fn tell(event: Event) {
        // Out of its place while it runs, so that what it does itself is not told.
        if let Some(mut listener) = LISTENER.with(|l| l.borrow_mut().take()) {
            listener(event);
            LISTENER.with(|l| *l.borrow_mut() = Some(listener));
        }
    }
}

#[cfg(test)]
mod race_test;
#[cfg(test)]
mod generate_test;
#[cfg(test)]
mod init_test;
#[cfg(test)]
mod skills_test;
#[cfg(test)]
mod txn_test;
