//! The proof results that one user keeps for reuse (sections 7.6 and 12, S05, F24). A result is a
//! record that Rattle's rules write: a tar of what one proof step gave, named by its key, the
//! digest of the compiler, the step's arguments and all that it read, with the key again inside.
//!
//! The store has a folder for each toolchain, by its archive's digest, since the key leaves out the rules
//! that a toolchain brings. In it, `own` holds what was proved here, `imported` what the user took from a
//! file, and `published` what the registry publishes with the cans a project locks. Beside each record a seal, written last, says what was put there; rack checks every
//! record against its seal before a run may read any, so the run only looks a key up.
//!
//! A record whose bytes changed is dropped and its step proved again. A whole record under another
//! key is no accident, and is an error.

use std::collections::{BTreeMap, BTreeSet};
use std::fs::{self, File};
use std::io;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use rack_failure::{Code, Error, Result};
use rack_project::{Fault, Harm, ImportFacts, ImportVerdict, Lock, Purpose, RecordAction, RecordFacts, TEMP_PREFIX, decide_import, decide_record, reuse};
use rack_bazel::KeptResults;
use rack_schema::{CanRecord, LockedCan, ProofReport, ToolchainManifest};
use rack_progress::{Progress, Unit};
use rack_transport::{Cancel, PruneResult};
use rack_trust::PublishedReport;
use serde::{Deserialize, Serialize};

use crate::consumer::Env;
use crate::kept::{Stamp, boot, hash, io_err};

/// How many bytes of results rack keeps at most, of all toolchains together.
pub const CAP: u64 = 10 << 30;

/// The member of a record that holds its key.
const KEY_MEMBER: &str = "key";
/// The member of an exported file that lists its records.
const INDEX: &str = "index.json";
const MAX_INDEX_BYTES: u64 = 16 << 20;
const RECORD: &str = "tar";
const SEAL: &str = "json";
/// In a toolchain's folder: the user was told that it cannot take results.
const TOLD: &str = "told";
/// In a toolchain's folder: of each release whose published results were taken, by its proof report's
/// digest, the keys that they have.
const RELEASES: &str = "releases";
/// The folder of what this computer proved of cans, each a file that lists its results.
const PROVED: &str = "proved";

/// Where a result came from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Origin {
    Own,
    Imported,
    /// The registry's checked build of a can made it.
    Published,
    /// An earlier build of the same command made it ([`crate::rounds::SoFar`]): no folder of the store, and in no report.
    Now,
}

impl Origin {
    /// Those of the store, in the order that a step looks in them.
    const ALL: [Origin; 3] = [Origin::Own, Origin::Imported, Origin::Published];

    pub(crate) fn folder(self) -> &'static str {
        match self {
            Origin::Own => "own",
            Origin::Imported => "imported",
            Origin::Published => "published",
            Origin::Now => "now",
        }
    }
}

/// What was put in the store under a key.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Seal {
    key: String,
    sha256: String,
    /// The file's stamp, and the boot of the host that it counts in: none until the record was read
    /// whole at its place.
    stamp: Stamp,
    boot: String,
}

/// The room rack has for results: what it asks of a host in all, what is free, and what it holds
/// besides them.
#[derive(Debug, Clone, Copy)]
pub struct Room {
    pub cap: u64,
    pub need: u64,
    pub free: u64,
    pub held: u64,
}

/// A finished record of the store.
struct Stored {
    /// The path without an extension: a folder of the store and the key.
    stem: PathBuf,
    size: u64,
    used: SystemTime,
}

/// The user's store.
#[derive(Clone)]
pub struct Store {
    dir: PathBuf,
    lock_wait: Duration,
    /// Where it is told that another rack is waited for, and what ends the wait.
    telling: Option<(Progress, Cancel)>,
}

/// Keeps every record in the store while a run may read it.
#[derive(Debug)]
pub struct Using {
    _lock: Lock,
    /// The records' folders that the run is given, own first.
    pub folders: Vec<PathBuf>,
    /// How many records they hold.
    pub records: usize,
}

fn record_at(stem: &Path) -> PathBuf {
    stem.with_extension(RECORD)
}

fn seal_at(stem: &Path) -> PathBuf {
    stem.with_extension(SEAL)
}

fn name_of(stem: &Path) -> String {
    stem.file_name().unwrap_or_default().to_string_lossy().into_owned()
}

/// Removes a file that may be gone.
fn remove(path: &Path) -> Result<()> {
    match fs::remove_file(path) {
        Err(e) if e.kind() != io::ErrorKind::NotFound => Err(io_err("cannot remove", path)(e)),
        _ => Ok(()),
    }
}

/// Whether the record at `path` holds the key `name`, and whether it may be unpacked.
fn read_record(path: &Path, name: &str) -> Result<(bool, bool)> {
    let file = File::open(path).map_err(io_err("cannot read", path))?;
    match rack_transport::read_plain_tar(io::BufReader::new(file), KEY_MEMBER, 128) {
        Ok((held, _)) => Ok((held.is_some_and(|k| k.strip_suffix(b"\n").unwrap_or(&k) == name.as_bytes()), true)),
        // What it holds cannot be told, so only that it is not plain is.
        Err(e) if e.code == Code::Integrity => Ok((true, false)),
        Err(e) => Err(e),
    }
}

fn fault(why: Fault) -> &'static str {
    match why {
        Fault::Changed => "its bytes are not those its index lists",
        Fault::Misnamed => "it holds another key than its name",
        Fault::NotPlain => "it is no archive of plain files that stay below their folder",
    }
}

impl Store {
    pub fn new(dir: PathBuf, lock_wait: Duration) -> Store {
        Store { dir, lock_wait, telling: None }
    }

    /// The store, telling when it waits for another rack, until `cancel` is.
    pub fn telling(mut self, progress: &Progress, cancel: &Cancel) -> Store {
        self.telling = Some((progress.clone(), cancel.clone()));
        self
    }

    /// Takes a lock of the store, shared or alone, waiting for another rack.
    fn lock(&self, path: &Path, shared: bool) -> Result<Lock> {
        let Some((progress, cancel)) = &self.telling else {
            return if shared { rack_project::acquire_shared(path, Some(self.lock_wait)) } else { rack_project::acquire(path, Some(self.lock_wait)) };
        };
        let stop = || cancel.is_cancelled();
        let wait = rack_project::Wait { limit: self.lock_wait, progress, stop: &stop }.or(rack_project::DEFAULT_PROJECT_WAIT);
        if shared { rack_project::acquire_shared_telling(path, wait) } else { rack_project::acquire_telling(path, wait) }
    }

    fn folder(&self, toolchain: &str, origin: Origin) -> PathBuf {
        self.dir.join(toolchain).join(origin.folder())
    }

    fn prepare(&self) -> Result<()> {
        rack_project::ensure_private_dir(&self.dir)
    }

    /// Held by whatever changes the store.
    fn change(&self) -> Result<Lock> {
        self.prepare()?;
        self.lock(&self.dir.join("change.lock"), false)
    }

    fn use_lock(&self) -> PathBuf {
        self.dir.join("use.lock")
    }

    /// Where releases' results are downloaded, each in a folder of its own.
    fn fetching(&self) -> PathBuf {
        self.dir.join("fetching")
    }

    /// Held shared by each download into the store, and alone by what removes the downloads that
    /// ended racks left. No other lock is held through a download, which can take long; one that
    /// removes only tries for this lock, so it never waits for a download.
    fn fetch_lock(&self) -> PathBuf {
        self.dir.join("fetch.lock")
    }

    /// Whether the user was not told yet that a toolchain cannot take results; it is noted that now they are.
    pub(crate) fn first_told(&self, toolchain: &str) -> Result<bool> {
        let change = self.change()?;
        let folder = self.dir.join(toolchain);
        rack_project::ensure_private_dir(&folder)?;
        let first = match File::options().write(true).create_new(true).open(folder.join(TOLD)) {
            Ok(_) => true,
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => false,
            Err(e) => return Err(io_err("cannot write to", &folder)(e)),
        };
        change.release()?;
        Ok(first)
    }

    /// Checks every record of a toolchain (its archive's digest) and gives them to a run. A harmed one is
    /// removed, and `say` told; one with a fault is an error, and nothing runs.
    pub fn give(&self, toolchain: &str, progress: &Progress) -> Result<Using> {
        let change = self.change()?;
        let folders: Vec<PathBuf> = Origin::ALL.iter().map(|o| self.folder(toolchain, *o)).collect();
        let (mut done, mut total) = (0, 0);
        for folder in &folders {
            rack_project::ensure_private_dir(folder)?;
            for stem in stems(folder)? {
                total += fs::metadata(record_at(&stem)).map_or(0, |m| m.len());
            }
        }
        for folder in &folders {
            self.check(folder, progress, (&mut done, total))?;
        }
        // Taken before the store may change again, so that no record goes that was just checked.
        let using = self.lock(&self.use_lock(), true)?;
        change.release()?;
        let records = folders.iter().map(|f| stems(f).map(|s| s.len())).sum::<Result<usize>>()?;
        Ok(Using { _lock: using, folders, records })
    }

    /// Checks each record of a folder. The caller holds the change lock.
    fn check(&self, folder: &Path, progress: &Progress, (done, total): (&mut u64, u64)) -> Result<()> {
        let boot = boot();
        for stem in stems(folder)? {
            let (record, seal) = (record_at(&stem), seal_at(&stem));
            // Most are known by their stamps at once; after a restart of the host each is read whole.
            progress.count(*done, total, Unit::Bytes, "checking the kept proof results");
            *done += fs::metadata(&record).map_or(0, |m| m.len());
            let facts = self.look(&stem, &boot)?;
            match decide_record(facts) {
                RecordAction::Offer => {}
                RecordAction::Drop(why) => {
                    progress.warning(format!(
                        "a kept proof result, {}, is {}: it is removed, and its step is proved again",
                        record.display(),
                        match why {
                            Harm::Unfinished => "unfinished",
                            Harm::Damaged => "damaged",
                        }
                    ));
                    remove(&record)?;
                    remove(&seal)?;
                }
                RecordAction::Refuse(why) => {
                    return Err(Error::new(Code::Integrity, format!("the kept proof result {} is not used: {}. No damage does that; `rack proofs remove --all` empties the store", record.display(), fault(why)))
                        .with("key", name_of(&stem)));
                }
            }
        }
        Ok(())
    }

    /// What is at a record's place. One whose stamp is its seal's was not written since it was put
    /// or last read whole; any other is read again, and sealed again if it is as it was.
    fn look(&self, stem: &Path, boot: &str) -> Result<RecordFacts> {
        let (record, name) = (record_at(stem), name_of(stem));
        let mut f = RecordFacts { sealed: false, intact: false, named: false, plain: false };
        let Some(seal) = fs::read(seal_at(stem)).ok().and_then(|d| serde_json::from_slice::<Seal>(&d).ok()) else { return Ok(f) };
        let Ok(meta) = fs::symlink_metadata(&record) else { return Ok(f) };
        f.sealed = true;
        if !meta.is_file() {
            return Ok(f);
        }
        f.named = seal.key == name;
        // Taken before the file is read, so that a change while it is shows the next time.
        let stamp = Stamp::of(&meta);
        let settled = stamp.settled();
        if !boot.is_empty() && seal.boot == boot && seal.stamp == stamp {
            (f.intact, f.plain) = (true, true);
            return Ok(f);
        }
        f.intact = hash(&record).map_err(io_err("cannot read", &record))? == seal.sha256;
        if f.intact {
            let (named, plain) = read_record(&record, &name)?;
            (f.named, f.plain) = (f.named && named, plain);
            if decide_record(f) == RecordAction::Offer {
                let used = fs::metadata(seal_at(stem)).and_then(|m| m.modified()).map_err(io_err("cannot read", &seal_at(stem)))?;
                self.seal(stem, seal.sha256, stamp, if settled { boot } else { "" })?;
                touch(stem, used)?;
            }
        }
        Ok(f)
    }

    /// The digest of the imported result that is kept under this key, if one is.
    fn imported(&self, toolchain: &str, key: &str) -> Option<String> {
        let stem = self.folder(toolchain, Origin::Imported).join(key);
        let seal: Seal = serde_json::from_slice(&fs::read(seal_at(&stem)).ok()?).ok()?;
        (seal.key == key && record_at(&stem).is_file()).then_some(seal.sha256)
    }

    fn seal(&self, stem: &Path, sha256: String, stamp: Stamp, boot: &str) -> Result<()> {
        let seal = Seal { key: name_of(stem), sha256, stamp, boot: boot.into() };
        let data = serde_json::to_vec(&seal).map_err(|e| Error::wrap(Code::Internal, e, "cannot write a seal"))?;
        // Nothing here waits for the disk, as for what rack check keeps: a result can be made again,
        // and after a restart of the host every one is read whole.
        let (new, at) = (stem.with_file_name(format!("{TEMP_PREFIX}{}.seal", name_of(stem))), seal_at(stem));
        fs::write(&new, data).and_then(|()| fs::rename(&new, &at)).map_err(io_err("cannot write", &at))
    }

    /// Seals a record just put in its place, whose stamp cannot count yet.
    fn seal_new(&self, stem: &Path, sha256: String) -> Result<()> {
        let record = record_at(stem);
        let meta = fs::symlink_metadata(&record).map_err(io_err("cannot read", &record))?;
        self.seal(stem, sha256, Stamp::of(&meta), "")
    }

    /// Notes that a run took these results of a toolchain, so that they are the last to give way.
    pub fn took(&self, toolchain: &str, keys: &[(Origin, String)]) -> Result<()> {
        let change = self.change()?;
        for (origin, key) in keys {
            let stem = self.folder(toolchain, *origin).join(key);
            if seal_at(&stem).exists() {
                touch(&stem, SystemTime::now())?;
            }
        }
        change.release()
    }

    /// Adds records, each a file named KEY.tar that a run wrote, to a toolchain's own. When there is no
    /// room for all, those least recently used go first, but none while another run uses the store;
    /// what still finds no room is left out, and `say` told: that costs the next build a proof and
    /// fails none. It returns how many were added.
    pub fn add(&self, toolchain: &str, made: &[PathBuf], room: &dyn Fn() -> Result<Room>, progress: &Progress) -> Result<usize> {
        let change = self.change()?;
        let folder = self.folder(toolchain, Origin::Own);
        rack_project::ensure_private_dir(&folder)?;
        let mut new = Vec::new();
        for from in made {
            let key = from.file_stem().unwrap_or_default().to_string_lossy().into_owned();
            let (named, plain) = if rack_transport::is_digest(&key) { read_record(from, &key)? } else { (false, true) };
            if !named || !plain {
                let why = if named { Fault::NotPlain } else { Fault::Misnamed };
                return Err(Error::new(Code::Integrity, format!("a proof step left the result {} and it is not kept: {}", from.display(), fault(why))).with("key", key));
            }
            if !seal_at(&folder.join(&key)).exists() {
                new.push((from.clone(), folder.join(&key), fs::metadata(from).map_err(io_err("cannot read", from))?.len()));
            }
        }
        if new.is_empty() {
            change.release()?;
            return Ok(0);
        }
        // The small ones first: more of them find room.
        new.sort_by_key(|(_, _, size)| *size);
        let sizes: Vec<u64> = new.iter().map(|(_, _, size)| *size).collect();
        let mut fit = self.make_room(&sizes, &room()?)?;
        let mut added = 0;
        for (from, stem, _) in new.iter().take(fit) {
            match self.put(from, stem) {
                Ok(()) => added += 1,
                // Something else took the room meanwhile.
                Err(e) if full(&e) => {
                    fit = added;
                    break;
                }
                Err(e) => return Err(e),
            }
        }
        if fit < new.len() {
            progress.warning(format!("no room to keep {} of {} new proof results: they are proved again when next needed (`rack cache prune` frees room)", new.len() - fit, new.len()));
        }
        change.release()?;
        Ok(added)
    }

    /// Copies a record to its place and seals it.
    fn put(&self, from: &Path, stem: &Path) -> Result<()> {
        let temp = stem.with_file_name(format!("{TEMP_PREFIX}{}", name_of(stem)));
        let to = record_at(stem);
        let placed = fs::copy(from, &temp).map_err(io_err("cannot keep", from)).and_then(|_| {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(&temp, fs::Permissions::from_mode(0o600)).map_err(io_err("cannot keep", from))?;
            let sha256 = hash(&temp).map_err(io_err("cannot read", &temp))?;
            // The seal of what was there goes first: never one record under another's seal.
            remove(&seal_at(stem))?;
            fs::rename(&temp, &to).map_err(io_err("cannot put in place", &to))?;
            self.seal_new(stem, sha256)
        });
        if placed.is_err() {
            let _ = fs::remove_file(&temp);
        }
        placed
    }

    /// Makes room for new records of these sizes, by removing those least recently used, unless a
    /// run is using the store. It returns how many of the new, from the first, find room.
    fn make_room(&self, new: &[u64], room: &Room) -> Result<usize> {
        let mut old = self.stored()?;
        old.sort_by(|a, b| b.used.cmp(&a.used).then_with(|| a.stem.cmp(&b.stem)));
        let budget = rack_project::budget(room.cap, room.need, room.free, old.iter().map(|r| r.size).sum(), room.held);
        let sizes = |first: &[u64], then: &[Stored]| first.iter().copied().chain(then.iter().map(|r| r.size)).collect::<Vec<u64>>();
        let kept = rack_project::kept(budget, &sizes(new, &old));
        if kept == new.len() + old.len() {
            return Ok(new.len());
        }
        match rack_project::acquire(&self.use_lock(), Some(Duration::ZERO)) {
            Ok(alone) => {
                for r in &old[kept.saturating_sub(new.len())..] {
                    remove(&seal_at(&r.stem))?;
                    remove(&record_at(&r.stem))?;
                }
                alone.release()?;
                Ok(kept.min(new.len()))
            }
            // Everything that is there stays, and the new take what is left.
            Err(e) if e.code == Code::Locked => {
                let there: u64 = old.iter().map(|r| r.size).sum();
                Ok(rack_project::kept(budget.saturating_sub(there), new))
            }
            Err(e) => Err(e),
        }
    }

    /// Why there is no room for so many bytes of new results, which `what` holds, if there is none.
    fn no_room(&self, bytes: u64, room: &Room, what: &str) -> Result<Option<Error>> {
        let used = self.stored()?.iter().map(|r| r.size).sum();
        let most = rack_project::budget(room.cap, room.need, room.free, used, room.held).min(room.free);
        Ok((bytes > most).then(|| Error::new(Code::Io, format!("{what} take at least {bytes} bytes, and there is room for {most}: free disk space, or run `rack cache prune`"))))
    }

    /// The archives' digests of the toolchains that have results.
    fn toolchains(&self) -> Result<Vec<PathBuf>> {
        let entries = match fs::read_dir(&self.dir) {
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(vec![]),
            entries => entries.map_err(io_err("cannot read", &self.dir))?,
        };
        let mut out = Vec::new();
        for e in entries {
            let e = e.map_err(io_err("cannot read", &self.dir))?;
            if rack_transport::is_digest(&e.file_name().to_string_lossy()) {
                out.push(e.path());
            }
        }
        out.sort();
        Ok(out)
    }

    /// Every finished record of every toolchain.
    fn stored(&self) -> Result<Vec<Stored>> {
        let mut out = Vec::new();
        for toolchain in self.toolchains()? {
            for origin in Origin::ALL {
                for stem in stems(&toolchain.join(origin.folder()))? {
                    if let (Ok(record), Ok(seal)) = (fs::metadata(record_at(&stem)), fs::metadata(seal_at(&stem))) {
                        let used = seal.modified().map_err(io_err("cannot read", &seal_at(&stem)))?;
                        out.push(Stored { stem, size: record.len(), used });
                    }
                }
            }
        }
        Ok(out)
    }

    /// Removes the results of every toolchain but those with these archives, and what an ended change
    /// left (rack cache prune). While a run uses the store, all of it stays.
    pub fn prune(&self, installed: &BTreeSet<String>) -> Result<PruneResult> {
        self.clear(Duration::ZERO, |toolchain, _| !installed.contains(toolchain))
    }

    /// Removes the results of every toolchain, or only those imported (rack proofs remove). It fails while
    /// a run uses the store.
    pub fn remove(&self, imported_only: bool) -> Result<PruneResult> {
        let result = self.clear(self.lock_wait, |_, origin| !imported_only || origin == Origin::Imported)?;
        if !imported_only && result.retained_bytes > 0 {
            return Err(Error::new(Code::Locked, "another rack is using the kept proof results: try again when it has ended"));
        }
        Ok(result)
    }

    fn clear(&self, wait: Duration, goes: impl Fn(&str, Origin) -> bool) -> Result<PruneResult> {
        let mut result = PruneResult::default();
        if !self.dir.exists() {
            return Ok(result);
        }
        let change = self.change()?;
        let alone = match rack_project::acquire(&self.use_lock(), Some(wait)) {
            Ok(alone) => Some(alone),
            Err(e) if e.code == Code::Locked => None,
            Err(e) => return Err(e),
        };
        for r in self.stored()? {
            let (origin, toolchain) = (r.stem.parent().unwrap_or(&self.dir), r.stem.ancestors().nth(2).map(name_of).unwrap_or_default());
            let origin = Origin::ALL.into_iter().find(|o| origin.ends_with(o.folder())).unwrap_or(Origin::Own);
            if alone.is_some() && goes(&toolchain, origin) {
                result.removed_bytes += r.size;
            } else {
                result.retained_bytes += r.size;
            }
        }
        if alone.is_some() {
            for toolchain in self.toolchains()? {
                for origin in Origin::ALL {
                    let folder = toolchain.join(origin.folder());
                    if goes(&name_of(&toolchain), origin) {
                        rack_project::remove_tree(&folder).map_err(io_err("cannot remove", &folder))?;
                    } else {
                        sweep(&folder)?;
                    }
                }
                if Origin::ALL.iter().all(|o| goes(&name_of(&toolchain), *o)) {
                    rack_project::remove_tree(&toolchain).map_err(io_err("cannot remove", &toolchain))?;
                }
            }
            sweep(&self.dir)?;
            match rack_project::acquire(&self.fetch_lock(), Some(Duration::ZERO)) {
                Ok(none_fetches) => {
                    sweep(&self.fetching())?;
                    none_fetches.release()?;
                }
                // Another rack downloads: all stays until a later prune.
                Err(e) if e.code == Code::Locked => {}
                Err(e) => return Err(e),
            }
        }
        change.release()?;
        Ok(result)
    }

    /// Writes the results with these keys, of a toolchain, to the new file `out` (rack proofs export).
    pub fn export(&self, toolchain: &str, keys: &BTreeSet<String>, out: &Path, progress: &Progress) -> Result<Moved> {
        if keys.is_empty() {
            return Err(Error::new(Code::CacheMiss, "the last build left no proof result to export, as one that fails before its proofs does: run `rack build`, then export again"));
        }
        let using = self.give(toolchain, progress)?;
        let mut found = Vec::new();
        for key in keys {
            let stem = using.folders.iter().map(|f| f.join(key)).find(|stem| record_at(stem).exists());
            let Some(stem) = stem else {
                return Err(Error::new(Code::CacheMiss, format!("the store no longer holds the proof result {key} that the last build used: run `rack build`, then export again")).with("key", key.clone()));
            };
            let seal = fs::read(seal_at(&stem)).map_err(io_err("cannot read", &seal_at(&stem)))?;
            let seal: Seal = serde_json::from_slice(&seal).map_err(|e| Error::wrap(Code::Integrity, e, format!("the seal of {key} does not parse")))?;
            found.push((stem, Listed { key: key.clone(), sha256: seal.sha256, size: seal.stamp.size() }));
        }
        let sha256 = write_records(toolchain, &found.iter().map(|(stem, l)| (record_at(stem), l.clone())).collect::<Vec<_>>(), out).map_err(|e| Error::wrap(e.code, e, format!("cannot write --out {}", out.display())))?;
        Ok(Moved { sha256, toolchain_archive_sha256: toolchain.into(), records: found.len(), bytes: found.iter().map(|(_, l)| l.size).sum() })
    }

    /// Takes the results in `file`, all or none (rack proofs import). `installed` says which toolchains
    /// this user has, by their archives' digests, and `asked` the digest the file must have.
    pub fn import(&self, file: &Path, asked: Option<&str>, installed: &BTreeSet<String>, room: &dyn Fn() -> Result<Room>) -> Result<Moved> {
        match self.receive(file, asked, installed, room, Origin::Imported)? {
            Received::All(moved, _) => Ok(moved),
            Received::NoRoom(why) => Err(why),
        }
    }

    fn receive(&self, file: &Path, asked: Option<&str>, installed: &BTreeSet<String>, room: &dyn Fn() -> Result<Room>, origin: Origin) -> Result<Received> {
        let refused = |m: String| Error::new(Code::Integrity, format!("{} is not imported: {m}", file.display()));
        // One descriptor is hashed and read, so that what is checked is what is taken.
        let what = if origin == Origin::Imported { "cannot read FILE" } else { "cannot read" };
        let mut source = File::open(file).map_err(io_err(what, file))?;
        let sha256 = rack_transport::sha256_of(&mut source).map_err(io_err(what, file))?;
        let again = |source: &mut File| io::Seek::seek(source, io::SeekFrom::Start(0)).map(|_| ()).map_err(io_err("cannot read", file));
        let mut facts = ImportFacts { asked: asked.is_none_or(|d| d == sha256), whole: false, installed: false, records: vec![] };
        let mut index = Index { schema: 1, toolchain_archive_sha256: String::new(), records: vec![] };
        let mut why = String::new();
        if facts.asked {
            again(&mut source)?;
            match Index::read(&source) {
                Ok(read) => (index, facts.whole) = (read, true),
                Err(e) if e.code == Code::Integrity => why = e.to_string(),
                Err(e) => return Err(e),
            }
            facts.installed = installed.contains(&index.toolchain_archive_sha256);
        }
        let mut change = None;
        let mut staging = None;
        if facts.whole && facts.installed {
            change = Some(self.change()?);
            let bytes = index.records.iter().fold(0u64, |sum, r| sum.saturating_add(r.size));
            let room = room()?;
            // Beside what is there, until this takes the place of the least recently used.
            if let Some(why) = self.no_room(bytes, &room, &format!("the proof results in {}", file.display()))? {
                return Ok(Received::NoRoom(why));
            }
            let dir = Staging(crate::archive::temp_path(&self.dir, "import-")?);
            again(&mut source)?;
            // Room for one file too many, so that it can be named.
            let limits = rack_transport::Limits { files: index.records.len() + 2, bytes: bytes.saturating_add(MAX_INDEX_BYTES), file_bytes: bytes.max(MAX_INDEX_BYTES) };
            match rack_transport::extract_unsynced(&source, &dir.0, limits, "") {
                Ok(files) => {
                    let files: BTreeMap<String, String> = files.into_iter().map(|f| (f.path, f.sha256)).collect();
                    let listed = |path: &str| path == INDEX || index.records.iter().any(|r| r.file() == path);
                    if let Some(extra) = files.keys().find(|p| !listed(p)) {
                        (facts.whole, why) = (false, format!("it holds {extra}, which its index does not list"));
                    }
                    for r in &index.records {
                        let intact = files.get(&r.file()) == Some(&r.sha256);
                        let (named, plain) = if intact { read_record(&dir.0.join(r.file()), &r.key)? } else { (false, false) };
                        facts.records.push(RecordFacts { sealed: files.contains_key(&r.file()), intact, named, plain });
                    }
                }
                Err(e) if e.code == Code::Integrity => (facts.whole, why) = (false, e.to_string()),
                Err(e) => return Err(e),
            }
            staging = Some((dir, room));
        }
        match decide_import(&facts) {
            ImportVerdict::Accept => {}
            ImportVerdict::OtherFile => return Err(refused(format!("its SHA-256 is {sha256}, not {}", asked.unwrap_or_default())).with("sha256", sha256)),
            ImportVerdict::Malformed => return Err(refused(format!("it is no file that `rack proofs export` wrote: {why}"))),
            ImportVerdict::OtherToolchain => {
                let have = if installed.is_empty() { "none is installed".to_string() } else { format!("those installed came from {}", installed.iter().cloned().collect::<Vec<_>>().join(", ")) };
                return Err(refused(format!("its results are for the toolchain whose archive is {}, and {have}", index.toolchain_archive_sha256)).with("toolchainArchiveSha256", index.toolchain_archive_sha256));
            }
            ImportVerdict::BadRecord { index: at, why } => {
                let key = &index.records[at].key;
                return Err(refused(format!("the record {key} has a fault: {}. Nothing of the file is taken", fault(why))).with("key", key.clone()));
            }
        }
        let ((dir, room), change) = (staging.expect("an accepted file was read"), change.expect("and the store held"));
        let folder = self.folder(&index.toolchain_archive_sha256, origin);
        rack_project::ensure_private_dir(&folder)?;
        let new: Vec<&Listed> = index.records.iter().filter(|r| !seal_at(&folder.join(&r.key)).exists()).collect();
        let sizes: Vec<u64> = new.iter().map(|r| r.size).collect();
        if self.make_room(&sizes, &room)? < new.len() {
            return Ok(Received::NoRoom(Error::new(Code::Locked, "another rack is using the kept proof results, and there is no room for these beside them: try again when it has ended")));
        }
        for r in &new {
            let stem = folder.join(&r.key);
            let (from, to) = (dir.0.join(r.file()), record_at(&stem));
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(&from, fs::Permissions::from_mode(0o600)).and_then(|()| fs::rename(&from, &to)).map_err(io_err("cannot put in place", &to))?;
            self.seal_new(&stem, r.sha256.clone())?;
        }
        drop(dir);
        change.release()?;
        let moved = Moved { sha256, toolchain_archive_sha256: index.toolchain_archive_sha256, records: index.records.len(), bytes: index.records.iter().map(|r| r.size).sum() };
        Ok(Received::All(moved, index.records.into_iter().map(|r| r.key).collect()))
    }

    /// Takes the results in `file`, whose digest is `asked`, which the proof report with the digest
    /// `report` names. It returns why they were not kept, when there is no room.
    fn take_published(&self, toolchain: &str, report: &str, file: &Path, asked: &str, room: &dyn Fn() -> Result<Room>) -> Result<Option<Error>> {
        match self.receive(file, Some(asked), &[toolchain.to_string()].into(), room, Origin::Published)? {
            Received::All(_, keys) => self.note_release(toolchain, report, keys).map(|()| None),
            Received::NoRoom(why) => Ok(Some(why)),
        }
    }

    fn release_at(&self, toolchain: &str, digest: &str) -> PathBuf {
        self.dir.join(toolchain).join(RELEASES).join(digest).with_extension(SEAL)
    }

    /// Notes which records came with a release, by its proof report's digest: none, when it names none.
    fn note_release(&self, toolchain: &str, digest: &str, keys: BTreeSet<String>) -> Result<()> {
        let change = self.change()?;
        let at = self.release_at(toolchain, digest);
        for dir in [&self.dir.join(toolchain), &self.dir.join(toolchain).join(RELEASES)] {
            rack_project::ensure_private_dir(dir)?;
        }
        let data = serde_json::to_vec(&keys).map_err(|e| Error::wrap(Code::Internal, e, "cannot note a release's proof results"))?;
        rack_project::write_file_atomic(&at, &data, 0o600)?;
        change.release()
    }

    /// Notes which records hold the proofs of a can that this computer proved, `of` standing for them
    /// ([`crate::without::proofs_of`]).
    fn note_proved(&self, toolchain: &str, of: &str, keys: &BTreeSet<String>) -> Result<()> {
        let change = self.change()?;
        let folder = self.dir.join(toolchain).join(PROVED);
        for dir in [&self.dir.join(toolchain), &folder] {
            rack_project::ensure_private_dir(dir)?;
        }
        let data = serde_json::to_vec(keys).map_err(|e| Error::wrap(Code::Internal, e, "cannot note a can's proof results"))?;
        rack_project::write_file_atomic(&folder.join(of).with_extension(SEAL), &data, 0o600)?;
        change.release()
    }

    /// Whether this computer proved a can, and has every result of that still.
    pub(crate) fn has_proved(&self, toolchain: &str, of: &str) -> bool {
        let noted = fs::read(self.dir.join(toolchain).join(PROVED).join(of).with_extension(SEAL)).ok().and_then(|d| serde_json::from_slice::<BTreeSet<String>>(&d).ok());
        noted.is_some_and(|keys| !keys.is_empty() && keys.iter().all(|k| Origin::ALL.iter().any(|o| seal_at(&self.folder(toolchain, *o).join(k)).exists())))
    }

    /// Whether all the records that were noted are here still.
    fn has_release(&self, toolchain: &str, digest: &str) -> bool {
        let noted = fs::read(self.release_at(toolchain, digest)).ok().and_then(|d| serde_json::from_slice::<BTreeSet<String>>(&d).ok());
        noted.is_some_and(|keys| keys.iter().all(|k| seal_at(&self.folder(toolchain, Origin::Published).join(k)).exists()))
    }
}

/// Writes records of a toolchain, in the order given, to the new file `out`, and returns its digest. The
/// same records give the same bytes.
fn write_records(toolchain: &str, records: &[(PathBuf, Listed)], out: &Path) -> Result<String> {
    let index = Index { schema: 1, toolchain_archive_sha256: toolchain.into(), records: records.iter().map(|(_, l)| l.clone()).collect() };
    let index = serde_json::to_vec(&index).map_err(|e| Error::wrap(Code::Internal, e, "cannot write an index"))?;
    // Made only if nothing is there, and written in place: a file system for sticks and cards may have
    // no links. A file that a stopped rack leaves unfinished is one that no import takes.
    let file = File::options().write(true).create_new(true).open(out).map_err(|e| match e.kind() {
        io::ErrorKind::AlreadyExists => Error::new(Code::InvalidArgument, format!("{} is there already: name a new file", out.display())),
        _ => io_err("cannot make", out)(e),
    })?;
    let written = (|| {
        let mut tar = tar::Builder::new(flate2::write::GzEncoder::new(file, flate2::Compression::fast()));
        let mut append = |name: &str, size: u64, data: &mut dyn io::Read| {
            let mut h = tar::Header::new_gnu();
            h.set_size(size);
            h.set_mode(0o644);
            h.set_mtime(0);
            tar.append_data(&mut h, name, data)
        };
        append(INDEX, index.len() as u64, &mut index.as_slice())?;
        for (path, listed) in records {
            append(&listed.file(), listed.size, &mut File::open(path)?)?;
        }
        tar.into_inner()?.finish()?.sync_all()?;
        hash(out)
    })();
    written.map_err(|e| {
        let _ = fs::remove_file(out);
        io_err("cannot write", out)(e)
    })
}

/// What became of a file of records.
enum Received {
    /// All were taken, with these keys.
    All(Moved, BTreeSet<String>),
    /// There is no room for them, and why.
    NoRoom(Error),
}

/// A folder that goes when it is let go of.
struct Staging(PathBuf);

impl Drop for Staging {
    fn drop(&mut self) {
        let _ = rack_project::remove_tree(&self.0);
    }
}

/// What an export wrote, or an import took.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Moved {
    /// The file's own digest.
    pub sha256: String,
    pub toolchain_archive_sha256: String,
    pub records: usize,
    pub bytes: u64,
}

/// One record of an exported file.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Listed {
    key: String,
    sha256: String,
    size: u64,
}

impl Listed {
    fn file(&self) -> String {
        format!("{}.{RECORD}", self.key)
    }
}

/// What an exported file holds: its first member.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
struct Index {
    schema: u32,
    toolchain_archive_sha256: String,
    records: Vec<Listed>,
}

impl Index {
    /// The index of an exported file. It fails with INTEGRITY when the file has none that is one.
    fn read(file: &File) -> Result<Index> {
        let bad = |m: String| Error::new(Code::Integrity, m);
        let data = rack_transport::read_member(file, INDEX, MAX_INDEX_BYTES)?.ok_or_else(|| bad(format!("it has no {INDEX}")))?;
        let index: Index = serde_json::from_slice(&data).map_err(|e| bad(format!("its {INDEX} does not parse: {e}")))?;
        if index.schema != 1 {
            return Err(bad(format!("its {INDEX} has schema {}, not 1", index.schema)));
        }
        if !rack_transport::is_digest(&index.toolchain_archive_sha256) {
            return Err(bad(format!("its {INDEX} names no toolchain archive's digest in toolchainArchiveSha256")));
        }
        let mut seen = BTreeSet::new();
        for r in &index.records {
            if !rack_transport::is_digest(&r.key) || !rack_transport::is_digest(&r.sha256) {
                return Err(bad(format!("its {INDEX} lists the record {:?}, whose key or sha256 is no digest", r.key)));
            }
            if !seen.insert(&r.key) {
                return Err(bad(format!("its {INDEX} lists the record {} twice", r.key)));
            }
        }
        if index.records.is_empty() {
            return Err(bad(format!("its {INDEX} lists no record")));
        }
        Ok(index)
    }
}

/// Whether an error is that the disk, or the user's part of it, is full.
fn full(e: &Error) -> bool {
    let mut cause: Option<&(dyn std::error::Error + 'static)> = Some(e);
    while let Some(c) = cause {
        if c.downcast_ref::<io::Error>().is_some_and(|e| matches!(e.kind(), io::ErrorKind::StorageFull | io::ErrorKind::QuotaExceeded)) {
            return true;
        }
        cause = c.source();
    }
    false
}

/// Sets when a record was last used: its seal's modification time.
fn touch(stem: &Path, when: SystemTime) -> Result<()> {
    let seal = seal_at(stem);
    File::options().write(true).open(&seal).and_then(|f| f.set_modified(when)).map_err(io_err("cannot mark", &seal))
}

/// What a folder holds of records, finished or not, by path without extension.
fn stems(folder: &Path) -> Result<Vec<PathBuf>> {
    let entries = match fs::read_dir(folder) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(vec![]),
        entries => entries.map_err(io_err("cannot read", folder))?,
    };
    let mut out = BTreeSet::new();
    for e in entries {
        let e = e.map_err(io_err("cannot read", folder))?;
        let name = e.file_name().to_string_lossy().into_owned();
        if !name.starts_with(TEMP_PREFIX) && (name.ends_with(".tar") || name.ends_with(".json")) {
            out.insert(e.path().with_extension(""));
        }
    }
    Ok(out.into_iter().collect())
}

/// Removes the temporary files that an ended change left in a folder.
fn sweep(folder: &Path) -> Result<()> {
    let entries = match fs::read_dir(folder) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(()),
        entries => entries.map_err(io_err("cannot read", folder))?,
    };
    for e in entries {
        let e = e.map_err(io_err("cannot read", folder))?;
        if e.file_name().to_string_lossy().starts_with(TEMP_PREFIX) {
            rack_project::remove_tree(&e.path()).map_err(io_err("cannot remove", &e.path()))?;
        }
    }
    Ok(())
}

/// The report that a build leaves of the proof results it used and made.
pub const REPORT: &str = "proof-results.json";

/// What that report says: the toolchain, by its archive's digest, and of each proof step its result.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub struct Report {
    pub schema: u32,
    pub toolchain_archive_sha256: String,
    pub steps: Vec<Step>,
    /// The cans whose proofs were not part of the build, each NAME@VERSION; left out when there is none.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub not_proved: Vec<String>,
    /// The members below those built whose tests were not, by name; left out when there is none.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub tests_not_proved: Vec<String>,
}

/// One proof step of a build: what it proved, its key, and where its result came from when it was
/// taken and not proved.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Step {
    pub step: String,
    pub key: String,
    pub taken: Option<Origin>,
}

/// How many proof steps a build proved, and how many results it took.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Counts {
    pub proved: usize,
    /// All that were taken, those imported and those published among them.
    pub taken: usize,
    pub imported: usize,
    pub published: usize,
}

impl Report {
    pub fn counts(&self) -> Counts {
        counts_of(&self.steps)
    }
}

pub(crate) fn counts_of(steps: &[Step]) -> Counts {
    let of = |f: fn(&Step) -> bool| steps.iter().filter(|s| f(s)).count();
    Counts { proved: of(|s| s.taken.is_none()), taken: of(|s| s.taken.is_some()), imported: of(|s| s.taken == Some(Origin::Imported)), published: of(|s| s.taken == Some(Origin::Published)) }
}

/// Whether a toolchain's rules can take kept results: then its build flags have the option, turned off.
pub(crate) fn takes_results(toolchain: &ToolchainManifest) -> bool {
    toolchain.bazel.build_flags.iter().any(|f| f == "--define=reuse=off")
}

/// A run that is given the user's kept proof results. While it lasts, none of them goes.
pub struct Reusing<'a> {
    e: &'a Env<'a>,
    toolchain: String,
    adds: bool,
    /// None once the run is done with the store.
    using: std::cell::RefCell<Option<Using>>,
    /// The records' folders that the run is given, own first, and how many records they hold.
    folders: Vec<PathBuf>,
    records: usize,
}

impl<'a> Reusing<'a> {
    /// Gives a run with a toolchain, whose archive has this digest, the results it may take, each checked;
    /// or none, where the run or the toolchain takes none. Of a toolchain that cannot, the user is told once.
    pub fn start(e: &'a Env<'a>, toolchain: &ToolchainManifest, archive_sha256: &str, purpose: Purpose) -> Result<Option<Reusing<'a>>> {
        let (able, store) = (takes_results(toolchain), store(e));
        let r = reuse(able, purpose);
        if !able && reuse(true, purpose).takes && store.first_told(archive_sha256)? {
            e.progress.note(format!("toolchain {} cannot take proof results from earlier builds, so each build proves everything again; a later toolchain can", toolchain.id));
        }
        if !r.takes {
            return Ok(None);
        }
        let using = store.give(archive_sha256, &e.progress)?;
        Ok(Some(Reusing { e, toolchain: archive_sha256.into(), adds: r.adds, folders: using.folders.clone(), records: using.records, using: std::cell::RefCell::new(Some(using)) }))
    }

    /// How many results the run may take.
    pub fn at_hand(&self) -> usize {
        self.records
    }

    /// The imported results that the run may take, each by its key with the digest that [`imported_now`] gives.
    pub fn imported_at_hand(&self) -> Result<BTreeMap<String, String>> {
        let store = store(self.e);
        let keys = stems(&store.folder(&self.toolchain, Origin::Imported))?;
        Ok(keys.iter().map(|stem| name_of(stem)).filter_map(|key| store.imported(&self.toolchain, &key).map(|sha256| (key, sha256))).collect())
    }

    /// What the run's sandbox is given.
    pub fn given(&self) -> KeptResults {
        let folders = Origin::ALL.iter().zip(&self.folders).map(|(o, folder)| (o.folder().to_string(), folder.clone())).collect();
        KeptResults { folders, gather: self.adds }
    }

    /// Adds what a run left under its export folder to the user's results, and says of each step what
    /// it did; nothing of a run that may add none. `passed` says that the run did. With the report come the imported results that it took, as
    /// [`imported_now`] gives them.
    pub fn finish(self, export_dir: &Path, passed: bool) -> Result<Option<(Report, BTreeMap<String, String>)>> {
        if !self.adds {
            return Ok(None);
        }
        let (steps, made) = left_by_steps(&export_dir.join(rack_bazel::GATHERED), passed)?;
        let imported = self.keep(&steps, &made)?;
        Ok(Some((Report { schema: 1, toolchain_archive_sha256: self.toolchain.clone(), steps, not_proved: vec![], tests_not_proved: vec![] }, imported)))
    }

    /// Adds these results of a run's steps to the user's, and returns the imported ones that it took, as [`imported_now`] gives them.
    pub fn keep(&self, steps: &[Step], made: &[PathBuf]) -> Result<BTreeMap<String, String>> {
        let store = store(self.e);
        // While none of them can go.
        let imported = steps.iter().filter(|s| s.taken == Some(Origin::Imported)).map(|s| {
            let gone = || Error::new(Code::Internal, format!("the imported proof result {} went while a build used it", s.key));
            Ok((s.key.clone(), store.imported(&self.toolchain, &s.key).ok_or_else(gone)?))
        });
        let imported = imported.collect::<Result<_>>()?;
        // Others may use the store on; this run is done with it.
        self.using.borrow_mut().take();
        let took: Vec<(Origin, String)> = steps.iter().filter_map(|s| Some((s.taken.filter(|o| *o != Origin::Now)?, s.key.clone()))).collect();
        store.took(&self.toolchain, &took)?;
        store.add(&self.toolchain, made, &|| room(self.e), &self.e.progress)?;
        Ok(imported)
    }
}

/// Keeps what a run proved that took nothing, whose export folder is `export_dir`.
pub(crate) fn keep_all(e: &Env, toolchain: &str, export_dir: &Path) -> Result<Vec<Step>> {
    let (steps, made) = left_by_steps(&export_dir.join(rack_bazel::GATHERED), true)?;
    keep_made(e, toolchain, &made)?;
    Ok(steps)
}

/// Adds these records, which a run that took nothing of the user's made, to their results.
pub(crate) fn keep_made(e: &Env, toolchain: &str, made: &[PathBuf]) -> Result<()> {
    store(e).add(toolchain, made, &|| room(e), &e.progress).map(|_| ())
}

/// Notes that this computer proved a member of a workspace, by what its own proofs are made from ([`crate::staged::StagedRun::made_from`]),
/// where `steps` have every result of them. Its tests' are not among them: nothing above it rests on those.
pub(crate) fn note_member(e: &Env, toolchain: &str, name: &str, made_from: &str, steps: &[Step]) -> Result<()> {
    let own = [".contracts", ".theorem", ".typing"].map(|step| rack_project::member_target(name, &format!("{name}{step}")));
    let keys: BTreeSet<String> = steps.iter().filter(|s| own.contains(&s.step)).map(|s| s.key.clone()).collect();
    let store = store(e);
    if keys.len() == own.len() && !store.has_proved(toolchain, made_from) {
        store.note_proved(toolchain, made_from, &keys)?;
    }
    Ok(())
}

/// Whether this computer proved a member that is made from this, and has the results.
pub(crate) fn member_proved_here(e: &Env, toolchain: &str, made_from: &str) -> bool {
    store(e).has_proved(toolchain, made_from)
}

/// Notes the cans that a run proved, all of whose proofs were part of it, so that a later build takes them in silence.
pub(crate) fn note_proved(e: &Env, toolchain: &str, steps: &[Step], graph: &[LockedCan]) -> Result<()> {
    let store = store(e);
    for can in graph {
        let own = format!("@{}//", can.name);
        let keys: BTreeSet<String> = steps.iter().filter(|s| s.step.starts_with(&own)).map(|s| s.key.clone()).collect();
        let of = crate::without::proofs_of(&can.name, graph);
        if !keys.is_empty() && !store.has_proved(toolchain, &of) {
            store.note_proved(toolchain, &of, &keys)?;
        }
    }
    Ok(())
}

/// Whether this computer proved a can of this graph with a toolchain, and has the results.
pub(crate) fn proved_here(e: &Env, toolchain: &str, name: &str, graph: &[LockedCan]) -> bool {
    store(e).has_proved(toolchain, &crate::without::proofs_of(name, graph))
}

/// What a release's checked build is given: an empty folder in `state`, so that every step runs, and
/// each step's record taken out; or nothing, when the toolchain's rules make none.
pub(crate) fn recording(toolchain: &ToolchainManifest, state: &Path) -> Result<Option<KeptResults>> {
    if !takes_results(toolchain) {
        return Ok(None);
    }
    let none = crate::archive::temp_dir(state, "no-results-")?;
    Ok(Some(KeptResults { folders: vec![(Origin::Own.folder().into(), none)], gather: true }))
}

/// Packs what the proof steps of a release's own crates gave in its checked build, whose export folder
/// is `export_dir`, into the new file `out`, for the registry to publish: not those of the cans
/// below them, which have their own. `own` says whether a step is of one of the crates. It returns whether there is anything to publish.
pub(crate) fn pack_release(toolchain_archive_sha256: &str, own: &dyn Fn(&str) -> bool, export_dir: &Path, out: &Path, progress: &Progress) -> Result<bool> {
    let (steps, made) = left_by_steps(&export_dir.join(rack_bazel::GATHERED), true)?;
    if let Some(s) = steps.iter().find(|s| s.taken.is_some()) {
        return Err(Error::new(Code::Internal, format!("the checked build took the result of {} and did not prove it", s.step)));
    }
    let own: BTreeSet<&str> = steps.iter().filter(|s| own(&s.step)).map(|s| s.key.as_str()).collect();
    let mut records = BTreeMap::new();
    for path in made {
        let key = path.file_stem().unwrap_or_default().to_string_lossy().into_owned();
        if own.contains(key.as_str()) {
            let size = fs::metadata(&path).map_err(io_err("cannot read", &path))?.len();
            let sha256 = hash(&path).map_err(io_err("cannot read", &path))?;
            records.insert(key.clone(), (path, Listed { key, sha256, size }));
        }
    }
    if records.is_empty() {
        return Err(Error::new(Code::Internal, "the checked build left no proof result of the crate"));
    }
    write_records(toolchain_archive_sha256, &records.into_values().collect::<Vec<_>>(), out)?;
    let size = fs::metadata(out).map_err(io_err("cannot read", out))?.len();
    if size > rack_schema::MAX_PROOF_RESULTS_BYTES as u64 {
        progress.warning(format!("the proof results take {size} bytes, more than the {} that a release may have: none are published, and each user's first build proves this can", rack_schema::MAX_PROOF_RESULTS_BYTES));
        return Ok(false);
    }
    Ok(true)
}

/// Fetches the proof results that the registry publishes with these cans for a toolchain, those not here
/// yet: each can comes with the proof report that the registry signed for this platform, which names its results.
/// What does not match is an error that names the can. Where results cannot be reached, or there is
/// no room for them, `rack` says so, and the can is proved here. A host that does not answer is
/// asked no more: each question can take as long as a fetch may.
pub(crate) fn fetch_published<'c>(e: &Env, toolchain: &ToolchainManifest, toolchain_archive_sha256: &str, cans: impl Iterator<Item = (&'c CanRecord, PublishedReport<'c>)>) -> Result<()> {
    if !takes_results(toolchain) {
        return Ok(());
    }
    let store = store(e);
    let mut wanted = Vec::new();
    for (can, report) in cans {
        if !store.has_release(toolchain_archive_sha256, report.sha256) {
            wanted.push((rack_registry::key(&can.name, &can.version), can, report));
        }
    }
    for (i, (key, can, report)) in wanted.iter().enumerate() {
        let left_out = |cans: &[(String, &CanRecord, PublishedReport)], why: &str, err: &Error| {
            let cans: Vec<&str> = cans.iter().map(|(key, ..)| key.as_str()).collect();
            e.progress.note(format!("the published proof results of {} {why}, and the proofs are checked here: {err}", cans.join(", ")));
        };
        match fetch_release(e, &store, toolchain_archive_sha256, can, report.sha256, &e.manager.root.can_url(report.url)) {
            Ok(None) => {}
            Ok(Some(why)) => left_out(&wanted[i..=i], "are not kept", &why),
            // The disk filled on the way.
            Err(err) if full(&err) => left_out(&wanted[i..=i], "are not kept", &err),
            Err(err) if err.code == Code::Network && !e.cancel.is_cancelled() => {
                if refused(&err) {
                    left_out(&wanted[i..=i], "cannot be fetched", &err);
                    continue;
                }
                left_out(&wanted[i..], "cannot be fetched", &err);
                return Ok(());
            }
            Err(err) => return Err(Error::wrap(err.code, err, format!("{key}'s published proof results are not used")).with("can", key.clone())),
        }
    }
    Ok(())
}

/// Whether a failed fetch is a host's answer about that file alone, such as that there is none. Any
/// other is of the host: it did not answer, or says that it cannot now.
fn refused(err: &Error) -> bool {
    err.number("status").is_some_and(|s| s < 500 && s != 408 && s != 429)
}

/// Fetches one release's results. It returns why they were not kept, when there is no room.
fn fetch_release(e: &Env, store: &Store, toolchain: &str, can: &CanRecord, digest: &str, url: &str) -> Result<Option<Error>> {
    let policy = &e.manager.archive_policy;
    let report = rack_transport::fetch_bytes(e.cancel, policy, url, rack_schema::MAX_PROOF_REPORT_BYTES as u64)?;
    let got = rack_project::sha256(&report);
    if got != digest {
        return Err(Error::new(Code::Integrity, format!("the proof report at {url} has the SHA-256 {got}, not the {digest} that the registry signed")));
    }
    let report = ProofReport::parse(&report).map_err(|err| Error::wrap(Code::Integrity, err, format!("the proof report at {url} is invalid")))?;
    if (&report.name, &report.version, report.toolchain.archive_sha256.as_str()) != (&can.name, &can.version, toolchain) {
        return Err(Error::new(Code::Integrity, format!("the proof report at {url} is of {}@{} with another toolchain or of another release", report.name, report.version)));
    }
    let Some(results) = report.results else {
        store.note_release(toolchain, digest, BTreeSet::new())?;
        return Ok(None);
    };
    store.prepare()?;
    // As many bytes at the least, before any is fetched; unpacked, they are measured again.
    if let Some(why) = store.no_room(results.size_bytes as u64, &room(e)?, "they")? {
        return Ok(Some(why));
    }
    // Held until the results are taken, and their folder gone: a prune beside this leaves it alone.
    let _fetching = store.lock(&store.fetch_lock(), true)?;
    rack_project::ensure_private_dir(&store.fetching())?;
    let scratch = Staging(crate::archive::temp_dir(&store.fetching(), "fetch-")?);
    let cas = rack_transport::Cas::new(&scratch.0).telling(&e.progress, format!("the proof results of {}", rack_registry::key(&can.name, &can.version)));
    let file = cas.fetch(e.cancel, policy, &e.manager.root.can_url(&results.url), &results.sha256, results.size_bytes as u64)?;
    store.take_published(toolchain, digest, &file, &results.sha256, &|| room(e))
}

/// Reads what a build's proof steps left: OUTPUT.record beside each step's OUTPUT, with either the
/// record KEY.tar that it made or KEY.taken, which holds the folder that it took one from. It
/// returns the steps and the records.
///
/// A step makes its record in a folder that Bazel lets no other step declare, and a record must
/// hold that step's outputs, OUTPUT and names that go on from it: one with another step's is an
/// error, and nothing of the build is kept. A record ends with its own key: where the build did not pass, one that was cut short, as
/// by a full scratch, is of a step that did not end, and counts as none.
pub(crate) fn left_by_steps(gathered: &Path, passed: bool) -> Result<(Vec<Step>, Vec<PathBuf>)> {
    fn records(dir: &Path, rel: &str, out: &mut Vec<(String, PathBuf)>) -> io::Result<()> {
        for e in fs::read_dir(dir)? {
            let e = e?;
            let name = e.file_name().to_string_lossy().into_owned();
            let at = if rel.is_empty() { name } else { format!("{rel}/{name}") };
            match at.strip_suffix(rack_bazel::RECORD_SUFFIX) {
                Some(output) => out.push((output.to_string(), e.path())),
                // The proof files that a run may keep lie beside the records.
                None if e.file_type()?.is_dir() => records(&e.path(), &at, out)?,
                None => {}
            }
        }
        Ok(())
    }
    let mut found = Vec::new();
    if gathered.exists() {
        records(gathered, "", &mut found).map_err(io_err("cannot read", gathered))?;
    }
    found.sort();
    let (mut steps, mut made) = (Vec::new(), Vec::new());
    for (output, folder) in found {
        // A module's outputs lie under external/, by its folder's name.
        let (repo, own) = output.strip_prefix("external/").and_then(|rest| rest.split_once('/')).map_or(("", output.as_str()), |(repo, own)| (repo, own));
        let step = rack_bazel::step_name(repo, own);
        let bad = |why: String| Error::new(Code::Integrity, format!("the proof step {step} left no result that can be kept: {why}")).with("step", step.clone());
        let files: Vec<PathBuf> = fs::read_dir(&folder).and_then(|entries| entries.map(|e| e.map(|e| e.path())).collect()).map_err(io_err("cannot read", &folder))?;
        // A step that failed leaves an empty folder.
        let file = match &files[..] {
            [] => continue,
            [file] => file,
            _ => return Err(bad(format!("it left {} files", files.len()))),
        };
        let key = file.file_stem().unwrap_or_default().to_string_lossy().into_owned();
        if !rack_transport::is_digest(&key) {
            return Err(bad(format!("{key:?} is no key")));
        }
        let taken = match file.extension().and_then(|e| e.to_str()) {
            Some("taken") => {
                let from = fs::read_to_string(file).map_err(io_err("cannot read", file))?;
                let origin = Origin::ALL.into_iter().chain([Origin::Now]).find(|o| KeptResults::inside(o.folder()) == rack_bazel::without_root(from.trim_end()));
                Some(origin.ok_or_else(|| bad(format!("it took one from {:?}, which it was not given", from.trim_end())))?)
            }
            Some(RECORD) => {
                let data = File::open(file).map_err(io_err("cannot read", file))?;
                let names = match rack_transport::read_plain_tar(io::BufReader::new(data), KEY_MEMBER, 128) {
                    Err(e) if e.code == Code::Integrity && !passed => continue,
                    Ok((held, _)) if !passed && held.as_deref() != Some(format!("{key}\n").as_bytes()) => continue,
                    read => read?.1,
                };
                let outputs: Vec<&String> = names.iter().filter(|n| *n != KEY_MEMBER).collect();
                let its = |name: &str| name.strip_prefix(own).is_some_and(|rest| rest.is_empty() || rest.starts_with('.'));
                if let Some(other) = outputs.iter().find(|n| !its(n)) {
                    return Err(bad(format!("its record holds {other}, another step's")));
                }
                if !outputs.iter().any(|n| *n == own) {
                    return Err(bad(format!("its record does not hold {own}")));
                }
                made.push(file.clone());
                None
            }
            _ => return Err(bad(format!("it left {}", file.display()))),
        };
        steps.push(Step { step, key, taken });
    }
    Ok((steps, made))
}

/// The digest of the imported result of a toolchain that is kept now under this key, if one is.
pub(crate) fn imported_now(e: &Env, toolchain: &str, key: &str) -> Option<String> {
    store(e).imported(toolchain, key)
}

fn store(e: &Env) -> Store {
    Store::new(e.manager.dirs.proofs(), e.lock_wait).telling(&e.progress, e.cancel)
}

/// The room rack has for results on this host.
fn room(e: &Env) -> Result<Room> {
    let dir = e.manager.dirs.proofs();
    let cannot = |err: io::Error| Error::wrap(Code::Io, err, "cannot measure the room for proof results");
    Ok(Room { cap: CAP, need: rack_toolchain::MIN_FREE_BYTES, free: (e.manager.host.free_bytes)(&dir).map_err(cannot)?, held: e.manager.dirs.held_bytes().map_err(cannot)? })
}

/// Writes the proof results that the last build of the project or workspace used and made, and those of the last build of
/// each member that it left as it was, to the new file `out` (rack proofs export). Where one is no longer kept, the builds
/// that rest on it are taken back, so that the next one is made.
pub fn proofs_export(e: &Env, dir: &Path, out: &Path) -> Result<Moved> {
    let o = e.open(dir)?;
    let exported = (|| {
        let path = o.p.reports(REPORT);
        let data = match fs::read(&path) {
            Err(err) if err.kind() == io::ErrorKind::NotFound => {
                return Err(Error::new(Code::CacheMiss, format!("there is no {}: run `rack build` first, with a toolchain whose rules reuse proof results", path.display())));
            }
            data => data.map_err(io_err("cannot read", &path))?,
        };
        let report: Report = serde_json::from_slice(&data).map_err(|err| Error::wrap(Code::Integrity, err, format!("{} does not parse", path.display())))?;
        let (records, toolchain) = (crate::built::folder(&o.p), &report.toolchain_archive_sha256);
        let others = crate::built::proofs_of(&records)?.into_iter().filter(|p| p.toolchain_archive_sha256 == *toolchain);
        let keys = others.flat_map(|p| p.steps).chain(report.steps.iter().cloned()).map(|s| s.key).collect();
        store(e).export(toolchain, &keys, out, &e.progress).inspect_err(|err| {
            if let (Code::CacheMiss, Some(key)) = (err.code, err.text("key"))
                && let Err(why) = crate::built::forget_resting_on(&records, key)
            {
                e.progress.warning(format!("the next `rack build` may use what is built, which leaves no result: {why}"));
            }
        })
    })();
    o.p.close()?;
    exported
}

/// Takes the proof results in a file that `rack proofs export` wrote (rack proofs import).
pub fn proofs_import(e: &Env, file: &Path, asked: Option<&str>) -> Result<Moved> {
    let installed = e.manager.installed_archives()?.into_iter().collect();
    store(e).import(file, asked, &installed, &|| room(e))
}

/// Forgets the proof results kept for reuse, or only those imported (rack proofs remove).
pub fn proofs_remove(e: &Env, imported_only: bool) -> Result<PruneResult> {
    store(e).remove(imported_only)
}

/// Forgets the results of toolchains that are not installed, for rack cache prune.
pub(crate) fn prune(e: &Env, installed: &BTreeSet<String>) -> Result<PruneResult> {
    store(e).prune(installed)
}
