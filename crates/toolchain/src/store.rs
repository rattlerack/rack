//! One user's toolchain store (specification section 7.6): installed toolchains under data/toolchains, their
//! install records under data/installs, and the default toolchain in config.json, changed under one
//! transaction lock.

use std::collections::BTreeMap;
use std::fs;
use std::io;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use rack_progress::Progress;
use rack_failure::{Code, Error, Result};
use rack_project::{Lock, TEMP_PREFIX};
use rack_schema::names::ToolchainNames;
use rack_schema::{Config, Install, TOOLCHAIN_FACTS_NAME, ToolchainFacts, ToolchainManifest, ToolchainRecord, Time};
use rack_transport::{Cancel, Cas, Policy};
use rack_trust::{ByNumber, Catalog, Client, Kept, Place, Promoted, Root, Use};

use crate::decide::{DefaultVerdict, InstallVerdict, InstalledToolchain, RemoveVerdict, Store, decide_default, decide_install, decide_remove};
use crate::host::{Dirs, Host};
use crate::inventory::{Inventory, check_extracted, check_manifest, integrity, parse_inventory, verify_tree};
use crate::smoke::smoke;

/// How long an operation waits by default for another's lock.
pub const DEFAULT_LOCK_WAIT: Duration = Duration::from_secs(30 * 60);

/// The step of an operation that installs the toolchain it needs ([`Manager::ensure_installed`]).
pub const TOOLCHAIN_STEP: &str = "toolchain";

/// The folder of a toolchain's skills for an AI agent, and the bounds on what is in it.
const SKILLS_FOLDER: &str = "skills";
const MAX_SKILL_FILES: usize = 64;
const MAX_SKILL_BYTES: usize = 256 << 10;

/// One user's toolchain store.
pub struct Manager {
    pub dirs: Dirs,
    /// The registry trust root this rack embeds.
    pub root: Root,
    /// The policies for fetching the catalog, the cans' files and the toolchain archives: each names the hosts it may ask.
    pub catalog_policy: Policy,
    pub archive_policy: Policy,
    pub toolchain_policy: Policy,
    /// The policy for the addresses that the catalog itself gives of its toolchains, which the registry's
    /// commands check and no toolchain is installed from.
    pub recorded_policy: Policy,
    pub host: Host,
    /// The clock; `None` is the system's.
    pub now: Option<Box<dyn Fn() -> Time + Send + Sync>>,
    /// Bounds how long an operation waits for another's lock; zero means [`DEFAULT_LOCK_WAIT`].
    pub lock_wait: Duration,
    /// Where its operations report what they do.
    pub progress: Progress,
    /// Whether this run has told its user that the catalog is old, which it does once.
    pub told_old: AtomicBool,
}

/// What is known of the promoted toolchains.
#[derive(Debug)]
pub struct Promotions {
    /// The newest list that rack took, if it ever took one that it understands.
    pub list: Option<Box<Promoted>>,
    /// Why no newer one could be had, where rack looked for it, or why there is none.
    pub why: Option<Error>,
    /// The catalog that was fetched for it.
    pub catalog: Option<Catalog>,
}

impl Promotions {
    /// What is said where the newest list could not be had: why, and which one counts.
    pub fn not_had(&self) -> Option<String> {
        let why = self.why.as_ref()?;
        Some(match &self.list {
            Some(list) => format!("the newest promotion list could not be had, so rack goes by list {}, which it took before: {why}", list.listing.number),
            None => format!("rack has no promotion list: {why}"),
        })
    }
}

/// Whether it is that the registry has no promotion list, as before its first: a state like any other, and no failure to fetch one.
fn serves_none(why: &Error) -> bool {
    why.code == Code::Network && why.number("status") == Some(404)
}

/// rack toolchain install's result.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InstallResult {
    pub id: String,
    pub sha256: String,
    pub installed: bool,
}

/// rack toolchain default's result.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DefaultResult {
    pub id: String,
}

/// rack toolchain remove's result.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RemoveResult {
    pub id: String,
    pub removed: bool,
}

/// One toolchain of rack toolchain list.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ListedToolchain {
    pub id: String,
    pub target: String,
    pub status: String,
    pub default: bool,
    pub sha256: String,
    /// What it is among the promoted ones, where rack has a promotion list.
    pub place: Option<Place>,
}

/// One toolchain the catalog lists.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AvailableToolchain {
    pub id: String,
    pub status: String,
    pub place: Option<Place>,
}

/// rack toolchain list's result.
#[derive(Debug)]
pub struct ListResult {
    pub installed: Vec<ListedToolchain>,
    /// The catalog's toolchains that are out for this platform, online only.
    pub available: Option<Vec<AvailableToolchain>>,
    pub catalog_sequence: i64,
    pub promotions: Promotions,
}

/// An installed toolchain that an operation uses: its folder and toolchain.json, verified, held against
/// removal until released or dropped.
#[derive(Debug)]
pub struct Installed {
    pub id: String,
    pub dir: PathBuf,
    pub manifest: ToolchainManifest,
    pub record: Install,
    progress: Progress,
    lock: Lock,
}

impl Installed {
    /// What a crate is held against: the names it takes, and whether its rules can leave a crate's tests out.
    pub fn names(&self) -> Result<ToolchainNames> {
        let inventory = fs::read(self.dir.join(rack_schema::TOOLCHAIN_INVENTORY_NAME)).map_err(|e| Error::wrap(Code::Integrity, e, "the toolchain has no readable files.sha256"))?;
        Ok(ToolchainNames { can_leave_tests_out: self.can_leave_tests_out()?, ..ToolchainNames::read(&inventory, &self.manifest.bazel) })
    }

    /// Whether its rules can leave a crate's tests out.
    pub fn can_leave_tests_out(&self) -> Result<bool> {
        self.rules().map(|rules| rack_schema::names::can_leave_tests_out(&rules))
    }

    /// Whether its rules can run a crate's build script, or take what one left.
    pub fn can_run_build_scripts(&self) -> Result<bool> {
        self.rules().map(|rules| rack_schema::names::can_run_build_scripts(&rules))
    }

    fn rules(&self) -> Result<String> {
        let rules = rack_schema::names::rules_file(&self.manifest.bazel);
        fs::read_to_string(self.dir.join(&rules)).map_err(|e| Error::wrap(Code::Integrity, e, format!("the toolchain has no readable {rules}")))
    }

    /// Its files.sha256.
    pub fn inventory(&self) -> Result<Inventory> {
        read_toolchain(&self.dir).map(|(_, inv)| inv).map_err(|e| broken(&self.id, e))
    }

    /// The skills for an AI agent that the toolchain brings of Rattle and of AnTT, each file by its path below skills/. One from before they were in
    /// the archive has none.
    pub fn skills(&self) -> Result<BTreeMap<String, Vec<u8>>> {
        let inv = self.inventory()?;
        let paths: Vec<&String> = inv.keys().filter(|p| rack_project::BROUGHT_SKILLS.iter().any(|skill| p.starts_with(&format!("{SKILLS_FOLDER}/{skill}/")))).collect();
        if paths.len() > MAX_SKILL_FILES {
            return Err(broken(&self.id, integrity(format!("it has {} files of skills, more than {MAX_SKILL_FILES}", paths.len()))));
        }
        let read = |p: &&String| Ok((p[SKILLS_FOLDER.len() + 1..].to_string(), read_listed(&self.dir, &inv, p, MAX_SKILL_BYTES).map_err(|e| broken(&self.id, e))?));
        paths.iter().map(read).collect()
    }

    /// Whether it brings them.
    pub fn brings_skills(&self) -> bool {
        rack_project::BROUGHT_SKILLS.iter().all(|skill| self.dir.join(SKILLS_FOLDER).join(skill).join("SKILL.md").is_file())
    }

    /// Checks those files of the toolchain that an operation reads which runs nothing of it: its toolchain.json, from which its
    /// record and its names come, and its rules ([`Installed::names`]).
    pub fn verify_what_is_read(&self, cancel: &Cancel) -> Result<()> {
        let files = [rack_schema::TOOLCHAIN_MANIFEST_NAME.to_string(), rack_schema::names::rules_file(&self.manifest.bazel)];
        crate::inventory::verify_files(cancel, &self.inventory()?, &self.dir, &files).map_err(|e| broken(&self.id, e))
    }

    /// Checks every file of the toolchain, as [`Manager::use_toolchain`] does.
    pub fn verify(&self, cancel: &Cancel) -> Result<()> {
        verify_tree(cancel, &self.inventory()?, &self.dir, &self.progress).map_err(|e| broken(&self.id, e))
    }

    /// Lets the toolchain be removed again.
    pub fn release(self) -> Result<()> {
        self.lock.release()
    }
}

/// The failure of whatever finds installed toolchain `id` damaged, `why`. It names the command that puts it right.
pub fn damaged(id: &str, why: impl Into<Box<dyn std::error::Error + Send + Sync + 'static>>) -> Error {
    Error::wrap(Code::Integrity, why, format!("installed toolchain {id} is damaged: run `rack toolchain install {id}`, which installs it anew")).with("toolchain", id)
}

fn broken(id: &str, err: Error) -> Error {
    if err.code == Code::Cancelled { err } else { damaged(id, err) }
}

/// What the store has of a toolchain's installation.
enum Recorded {
    /// No record: it is not installed.
    Not,
    /// A record that does not say what was installed.
    Damaged(Error),
    As(Install),
}

fn in_use(id: &str) -> Error {
    Error::new(Code::Locked, format!("toolchain {id} is in use by another rack operation")).with("toolchain", id)
}

fn check_id(id: &str) -> Result<()> {
    rack_schema::check_version_string(id).map_err(|e| Error::wrap(Code::InvalidArgument, e, format!("{id:?} is not a toolchain id")))
}

/// Checks that this rack understands all that a toolchain says that it needs, in its facts.json. One that has none needs nothing.
fn check_facts(dir: &Path, inv: &Inventory, id: &str) -> Result<()> {
    if !inv.contains_key(TOOLCHAIN_FACTS_NAME) {
        return Ok(());
    }
    let data = read_listed(dir, inv, TOOLCHAIN_FACTS_NAME, rack_schema::MAX_TOOLCHAIN_FACTS_BYTES).map_err(|e| broken(id, e))?;
    match ToolchainFacts::parse(&data) {
        Ok(facts) if facts.toolchain == id => Ok(()),
        Ok(facts) => Err(broken(id, integrity(format!("its {TOOLCHAIN_FACTS_NAME} is of toolchain {}", facts.toolchain)))),
        Err(e @ rack_schema::Error::NeedsNewerRack(_)) => Err(Error::new(Code::ToolchainMissing, format!("toolchain {id} cannot be used by this rack: {e}")).with("toolchain", id)),
        Err(e) => Err(broken(id, Error::wrap(Code::Integrity, e, format!("its {TOOLCHAIN_FACTS_NAME} is invalid")))),
    }
}

/// A file of the toolchain in `dir`, no larger than `limit`, held to its digest in files.sha256.
fn read_listed(dir: &Path, inv: &Inventory, rel: &str, limit: usize) -> Result<Vec<u8>> {
    use std::io::Read;
    let mut data = Vec::new();
    fs::File::open(dir.join(rel)).and_then(|f| f.take(limit as u64 + 1).read_to_end(&mut data)).map_err(|e| Error::wrap(Code::Io, e, format!("cannot read the toolchain's {rel}")))?;
    if data.len() > limit {
        return Err(integrity(format!("the toolchain's {rel} has more than {limit} bytes")).with("file", rel));
    }
    if inv.get(rel).is_none_or(|want| *want != rack_project::sha256(&data)) {
        return Err(integrity(format!("the toolchain's {rel} no longer matches files.sha256")).with("file", rel));
    }
    Ok(data)
}

/// Reads a toolchain folder's toolchain.json and files.sha256.
fn read_toolchain(dir: &Path) -> Result<(ToolchainManifest, Inventory)> {
    let data = fs::read(dir.join(rack_schema::TOOLCHAIN_MANIFEST_NAME)).map_err(|e| integrity(format!("the toolchain has no readable toolchain.json: {e}")))?;
    let manifest = ToolchainManifest::parse(&data).map_err(|e| Error::wrap(Code::Integrity, e, "the toolchain's toolchain.json is invalid"))?;
    let data = fs::read(dir.join(rack_schema::TOOLCHAIN_INVENTORY_NAME)).map_err(|e| integrity(format!("the toolchain has no readable files.sha256: {e}")))?;
    Ok((manifest, parse_inventory(&data)?))
}

/// Makes a tree of files read-only: no process of this user writes into an installed toolchain, and a
/// sandbox sees it read-only anyway.
pub fn make_read_only(root: &Path) -> Result<()> {
    fn walk(dir: &Path, dirs: &mut Vec<PathBuf>) -> io::Result<()> {
        dirs.push(dir.to_path_buf());
        for e in fs::read_dir(dir)? {
            let e = e?;
            let path = e.path();
            if e.file_type()?.is_dir() {
                walk(&path, dirs)?;
            } else {
                let mode = fs::symlink_metadata(&path)?.permissions().mode() & 0o777;
                fs::set_permissions(&path, fs::Permissions::from_mode(mode & !0o222))?;
            }
        }
        Ok(())
    }
    let mut dirs = Vec::new();
    walk(root, &mut dirs).map_err(|e| Error::wrap(Code::Io, e, format!("cannot make {} read-only", root.display())))?;
    // Folders last, deepest first, so the walk could still list them.
    for d in dirs.iter().rev() {
        fs::set_permissions(d, fs::Permissions::from_mode(0o555)).map_err(|e| Error::wrap(Code::Io, e, format!("cannot make {} read-only", d.display())))?;
    }
    Ok(())
}

/// Removes a read-only toolchain tree, if it exists.
fn remove_tree(root: &Path) -> Result<()> {
    rack_project::remove_tree(root).map_err(|e| Error::wrap(Code::Io, e, format!("cannot remove {}", root.display())))
}

impl Manager {
    pub(crate) fn now(&self) -> Time {
        match &self.now {
            Some(f) => f(),
            None => Time::now(),
        }
    }

    fn wait(&self) -> Duration {
        if self.lock_wait.is_zero() { DEFAULT_LOCK_WAIT } else { self.lock_wait }
    }

    pub(crate) fn trust_store(&self) -> rack_trust::Store {
        let mut s = rack_trust::Store::new(self.root.clone(), self.dirs.cache.clone());
        if !self.lock_wait.is_zero() {
            s.lock_wait = self.lock_wait;
        }
        s
    }

    /// The user's content-addressed archive cache (section 7.6).
    pub fn cache(&self) -> Cas {
        Cas { dir: self.dirs.cas(), cap: 0, lock_wait: self.lock_wait, telling: None }
    }

    /// The catalog an operation decides by: online, the latest one, fetched from the registry with the
    /// lists of its number and accepted (S03); offline, the trusted cached one. An old one is used like any other, and the
    /// user is told so once.
    pub fn catalog(&self, cancel: &Cancel, offline: bool) -> Result<Catalog> {
        let cat = if offline { self.trust_store().current()? } else { self.latest_catalog(cancel)? };
        if let Some(warning) = cat.age_warning(self.now())
            && !self.told_old.swap(true, Ordering::Relaxed)
        {
            self.progress.warning(warning);
        }
        Ok(cat)
    }

    fn latest_catalog(&self, cancel: &Cancel) -> Result<Catalog> {
        self.root.validate().map_err(|e| Error::wrap(Code::Signature, io::Error::other(e), "this rack's registry trust root is invalid"))?;
        let url = format!("{}/catalog/latest.json", self.root.origin.trim_end_matches('/'));
        let step = self.progress.begin("catalog");
        self.progress.working_on(format!("refreshing it from {url}"));
        let envelope = rack_transport::fetch_bytes(cancel, &self.catalog_policy, &url, rack_schema::MAX_ENVELOPE_BYTES as u64)?;
        let store = self.trust_store();
        let cat = match store.list_wanted(&envelope)? {
            None => store.accept(&envelope, None, self.now())?,
            Some(number) => {
                let platforms = self.list_beside(cancel, number, "platforms", "platform list")?;
                let cans = self.list_beside(cancel, number, "cans", "list of cans")?;
                store.accept(&envelope, Some(rack_trust::Lists { platforms: &platforms, cans: &cans }), self.now())?
            }
        };
        step.done(format!("number {}, issued {}", cat.parsed.sequence, rack_schema::format_time(cat.parsed.issued_at)));
        Ok(cat)
    }

    /// The signed list that the registry serves in `folder` beside catalog `number`.
    fn list_beside(&self, cancel: &Cancel, number: i64, folder: &str, what: &str) -> Result<Vec<u8>> {
        let url = self.list_url(folder, number);
        self.progress.working_on(format!("fetching its {what} from {url}"));
        rack_transport::fetch_bytes(cancel, &self.catalog_policy, &url, rack_schema::MAX_ENVELOPE_BYTES as u64).map_err(|e| {
            if e.number("status") != Some(404) {
                return e;
            }
            Error::new(Code::Integrity, format!("catalog refused: the registry serves catalog {number} without the {what} that stands beside it, {url}, and rack takes all of them or none")).with("sequence", number)
        })
    }

    /// The promoted toolchains: online by the newest list, held to the newest catalog, and where that cannot be had or is refused, as
    /// offline, by the last one that rack took. Only a cancelled fetch, or a store that is damaged, is a failure.
    pub fn promotions(&self, cancel: &Cancel, offline: bool) -> Result<Promotions> {
        if offline {
            return self.last_promotions(None);
        }
        match self.catalog(cancel, false) {
            Ok(cat) => Ok(Promotions { catalog: Some(cat), ..self.promotions_now(cancel, true)? }),
            Err(e) if cancel.is_cancelled() => Err(e),
            Err(e) => self.last_promotions(Some(e)),
        }
    }

    /// The same, where the newest catalog was just taken. `step` says that it is a step of its own.
    fn promotions_now(&self, cancel: &Cancel, step: bool) -> Result<Promotions> {
        let step = step.then(|| self.progress.begin("promotions"));
        match self.fetch_promotions(cancel) {
            Ok(list) => {
                if let Some(step) = step {
                    step.done(format!("list {}", list.listing.number));
                }
                Ok(Promotions { list: Some(Box::new(list)), why: None, catalog: None })
            }
            Err(e) if cancel.is_cancelled() => Err(e),
            Err(e) => {
                let none = serves_none(&e);
                let last = self.last_promotions(Some(e))?;
                if let Some(step) = step.filter(|_| none) {
                    step.done(match &last.list {
                        Some(list) => format!("the registry has none, and rack goes by list {}", list.listing.number),
                        None => "the registry has none".into(),
                    });
                }
                Ok(last)
            }
        }
    }

    /// By the last list that rack took; `why` is why it is not the newest.
    fn last_promotions(&self, why: Option<Error>) -> Result<Promotions> {
        let (list, why) = match self.kept_promotions()? {
            Kept::Taken(list) => (Some(list), why),
            Kept::NeedsNewerRack(said) => (None, Some(Error::new(Code::Integrity, said))),
            Kept::None => (None, why.or_else(|| Some(Error::new(Code::CacheMiss, "no promotion list is cached: go online once to fetch one")))),
        };
        Ok(Promotions { list, why, catalog: None })
    }

    /// The promotion list that the registry serves now, held to the catalog that was accepted last.
    fn fetch_promotions(&self, cancel: &Cancel) -> Result<Promoted> {
        let url = format!("{}/catalog/promotions/latest.json", self.root.origin.trim_end_matches('/'));
        self.progress.working_on(format!("fetching which toolchains are promoted from {url}"));
        let envelope = rack_transport::fetch_bytes(cancel, &self.catalog_policy, &url, rack_schema::MAX_ENVELOPE_BYTES as u64).map_err(|e| match e.number("status") {
            Some(404) => Error::new(Code::Network, format!("the registry serves no promotion list at {url}")).with("status", 404),
            _ => e,
        })?;
        self.trust_store().accept_promotions(&envelope, &self.client())
    }

    /// Has the promotion list say which rack a toolchain that is asked for by its number needs. That no newer list is had holds nothing back, and
    /// why is said, but for a registry that has none.
    fn refresh_promotions(&self, cancel: &Cancel, step: bool) -> Result<()> {
        let p = self.promotions_now(cancel, step)?;
        if p.why.as_ref().is_some_and(|why| !serves_none(why)) {
            p.not_had().into_iter().for_each(|said| self.progress.note(said));
        }
        Ok(())
    }

    /// The list that rack took last.
    pub fn kept_promotions(&self) -> Result<Kept> {
        self.trust_store().promoted(&self.client())
    }

    fn client(&self) -> Client {
        Client::this(&self.host.platform())
    }

    /// Applies the use policy to a toolchain that is asked for by its number, whoever promoted it or not: that of the catalog and of the
    /// platform list ([`Catalog::use_toolchain`]), and a promotion that says which rack it needs, by the list that rack took last.
    pub fn allows(&self, cat: &Catalog, id: &str, use_: Use) -> Result<Option<String>> {
        let warning = cat.use_toolchain(id, &self.host.platform(), use_)?;
        if let Kept::Taken(list) = self.kept_promotions()?
            && let ByNumber::NeedsNewerRack(e) = list.by_number(id, use_)
        {
            let why = list.client().lacks(e).expect("an entry that this rack cannot use says why");
            return Err(Error::new(Code::ToolchainMissing, format!("toolchain {id} {why}")).with("toolchain", id).with("rack", e.rack.to_string()));
        }
        Ok(warning)
    }

    fn list_url(&self, folder: &str, number: i64) -> String {
        format!("{}/catalog/{folder}/{number}.json", self.root.origin.trim_end_matches('/'))
    }

    /// The signed catalog snapshot of sequence `seq` whose payload has the digest
    /// `payload_sha256`, as a lock names it: from the cache, or, online, from the registry's
    /// /catalog/snapshots/SEQ.json, verified and cached. Offline, a snapshot that is not cached
    /// fails with CACHE_MISS. `needed` are releases that the lock and the project name: where the catalog lacks one, the
    /// list of cans that stood beside it is read too, if there was one.
    pub fn snapshot(&self, cancel: &Cancel, seq: i64, payload_sha256: &str, needed: &[(String, String)], offline: bool) -> Result<Catalog> {
        let mut cat = self.catalog_snapshot(cancel, seq, payload_sha256, offline)?;
        let store = self.trust_store();
        if needed.iter().all(|(name, version)| cat.lists(name, version)) || store.join_snapshot(&mut cat, None)? {
            return Ok(cat);
        }
        if offline {
            return Err(Error::new(Code::CacheMiss, format!("the list of cans of catalog {seq} is not cached: go online to fetch it")).with("sequence", seq));
        }
        let url = self.list_url("cans", seq);
        self.progress.working_on(format!("fetching the list of cans of catalog {seq} from {url}"));
        match rack_transport::fetch_bytes(cancel, &self.catalog_policy, &url, rack_schema::MAX_ENVELOPE_BYTES as u64) {
            Ok(list) => store.join_snapshot(&mut cat, Some(&list)).map(|_| cat),
            // A catalog from before the first list has none, and what it lacks is said where it is looked for.
            Err(e) if e.number("status") == Some(404) => Ok(cat),
            Err(e) => Err(e),
        }
    }

    fn catalog_snapshot(&self, cancel: &Cancel, seq: i64, payload_sha256: &str, offline: bool) -> Result<Catalog> {
        let store = self.trust_store();
        match store.snapshot(seq, payload_sha256) {
            Err(e) if e.code == Code::CacheMiss && !offline => {}
            other => return other,
        }
        let url = format!("{}/catalog/snapshots/{seq}.json", self.root.origin.trim_end_matches('/'));
        self.progress.working_on(format!("fetching catalog {seq} from {url}"));
        let envelope = rack_transport::fetch_bytes(cancel, &self.catalog_policy, &url, rack_schema::MAX_ENVELOPE_BYTES as u64)?;
        store.record_snapshot(&envelope, seq, payload_sha256)
    }

    /// How this manager's operations wait for others, until `cancel` is cancelled.
    fn telling<'a>(&'a self, stop: &'a dyn Fn() -> bool) -> rack_project::Wait<'a> {
        rack_project::Wait { limit: self.wait(), progress: &self.progress, stop }
    }

    fn lock_store(&self, cancel: &Cancel) -> Result<Lock> {
        for dir in [self.dirs.data.clone(), self.dirs.locks(), self.dirs.toolchains(), self.dirs.installs()] {
            rack_project::ensure_private_dir(&dir)?;
        }
        let l = rack_project::acquire_telling(&self.dirs.store_lock(), self.telling(&|| cancel.is_cancelled()))?;
        // What an interrupted install or removal left is never installed state.
        rack_project::clean_temp(&self.dirs.toolchains())?;
        rack_project::clean_temp(&self.dirs.installs())?;
        Ok(l)
    }

    fn recorded(&self, id: &str) -> Result<Recorded> {
        let path = self.dirs.record(id);
        let data = match fs::read(&path) {
            Ok(d) => d,
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(Recorded::Not),
            Err(e) => return Err(Error::wrap(Code::Io, e, format!("cannot read {}", path.display()))),
        };
        Ok(match Install::parse(&data) {
            Err(e) => Recorded::Damaged(Error::wrap(Code::Integrity, e, format!("its record {} is invalid", path.display()))),
            Ok(r) if r.id != id => Recorded::Damaged(integrity(format!("its record {} is of toolchain {}", path.display(), r.id))),
            Ok(r) => Recorded::As(r),
        })
    }

    /// Reads a toolchain's install record; `None` when it has none.
    fn read_record(&self, id: &str) -> Result<Option<Install>> {
        match self.recorded(id)? {
            Recorded::Not => Ok(None),
            Recorded::Damaged(why) => Err(damaged(id, why)),
            Recorded::As(r) => Ok(Some(r)),
        }
    }

    /// The toolchains that have an install record, sorted by version.
    fn recorded_ids(&self) -> Result<Vec<String>> {
        let dir = self.dirs.installs();
        let entries = match fs::read_dir(&dir) {
            Ok(e) => e,
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(vec![]),
            Err(e) => return Err(Error::wrap(Code::Io, e, format!("cannot read {}", dir.display()))),
        };
        let mut names: Vec<String> = Vec::new();
        for e in entries {
            let e = e.map_err(|e| Error::wrap(Code::Io, e, format!("cannot read {}", dir.display())))?;
            names.push(e.file_name().to_string_lossy().into_owned());
        }
        names.sort();
        let mut out = Vec::new();
        for name in names {
            let Some(id) = name.strip_suffix(".json") else { continue };
            if name.starts_with(TEMP_PREFIX) {
                continue;
            }
            if rack_schema::check_version_string(id).is_err() {
                return Err(Error::new(Code::Io, format!("{} holds {name}, which names no toolchain version", dir.display())));
            }
            out.push(id.to_string());
        }
        out.sort_by(|a, b| rack_schema::compare_versions(a, b));
        Ok(out)
    }

    /// Every install record, sorted by version.
    fn records(&self) -> Result<Vec<Install>> {
        self.recorded_ids()?.iter().filter_map(|id| self.read_record(id).transpose()).collect()
    }

    /// The default toolchain from config.json; `None` when none is set.
    pub fn default_toolchain(&self) -> Result<Option<String>> {
        let path = self.dirs.config_file();
        let data = match fs::read(&path) {
            Ok(d) => d,
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
            Err(e) => return Err(Error::wrap(Code::Io, e, format!("cannot read {}", path.display()))),
        };
        let c = Config::parse(&data).map_err(|e| Error::wrap(Code::InvalidArgument, e, format!("{} is invalid", path.display())))?;
        Ok(c.default_toolchain)
    }

    /// The model's view of the toolchain store: its install records, its default, and the toolchains an
    /// operation holds. Whether a toolchain's files are whole takes long to find out, so only an install of it
    /// looks.
    pub fn store(&self) -> Result<Store> {
        let mut s = Store::default();
        for id in self.recorded_ids()? {
            let digest = match self.recorded(&id)? {
                Recorded::Not => continue,
                Recorded::Damaged(_) => None,
                Recorded::As(r) => Some(r.archive_sha256),
            };
            if self.in_use(&id) {
                s.in_use.push(id.clone());
            }
            s.installed.push(InstalledToolchain { id, digest });
        }
        s.default = self.default_toolchain()?;
        Ok(s)
    }

    /// Whether an operation holds the toolchain: its use lock cannot be taken exclusively at once.
    fn in_use(&self, id: &str) -> bool {
        self.hold_alone(id).is_err()
    }

    /// Holds the toolchain so that no operation starts using it, unless one does already.
    fn hold_alone(&self, id: &str) -> Result<Lock> {
        rack_project::acquire(&self.dirs.use_lock(id), Some(Duration::ZERO)).map_err(|_| in_use(id))
    }

    /// Installs toolchain `id` from the latest catalog (section 8.2): it must be listed and active, for
    /// this host's target; its archive is fetched into the cache and checked against the
    /// catalog's digest, extracted safely beside the store, checked against its toolchain.json and
    /// files.sha256 and smoke-checked, and only then renamed into place and recorded. A failure
    /// at any step leaves the store as it was. A toolchain already installed from the same archive is
    /// checked again, and installed anew when it is damaged, the default too, which it stays; one installed
    /// from another archive is refused.
    pub fn install(&self, cancel: &Cancel, id: &str) -> Result<InstallResult> {
        check_id(id)?;
        self.host.check_cpu()?;
        let _lock = self.lock_store(cancel)?;
        let cat = self.catalog(cancel, false)?;
        self.refresh_promotions(cancel, true)?;
        self.install_locked(cancel, id, &cat, false, None)
    }

    /// The same by `cat`, the newest catalog, where the promotion list was fetched with it ([`Manager::promotions`]).
    pub fn install_by(&self, cancel: &Cancel, id: &str, cat: &Catalog) -> Result<InstallResult> {
        check_id(id)?;
        self.host.check_cpu()?;
        let _lock = self.lock_store(cancel)?;
        self.install_locked(cancel, id, cat, false, None)
    }

    /// Checks installed toolchain `id` in full and, when it is damaged, installs it anew, as [`Manager::install`]
    /// does. For one that is whole, nothing is asked of the registry.
    pub fn ensure_whole(&self, cancel: &Cancel, id: &str) -> Result<()> {
        check_id(id)?;
        self.host.check_cpu()?;
        let _lock = self.lock_store(cancel)?;
        if let Some(why) = self.damage(cancel, id, "is whole")? {
            let cat = self.catalog(cancel, false)?;
            self.refresh_promotions(cancel, false)?;
            self.install_locked(cancel, id, &cat, false, Some(why))?;
        }
        Ok(())
    }

    /// Installs toolchain `id` for an operation that needs it, as [`Manager::install`] does. One that is installed is left as it is: whoever
    /// uses it checks it. An operation that finds another installing it waits, and takes what that one installed.
    /// Offline, a toolchain that is not installed fails with TOOLCHAIN_MISSING.
    pub fn ensure_installed(&self, cancel: &Cancel, id: &str, offline: bool) -> Result<()> {
        check_id(id)?;
        if self.read_record(id)?.is_some() {
            return Ok(());
        }
        if offline {
            return Err(Error::new(Code::ToolchainMissing, format!("toolchain {id} is not installed, and --offline keeps rack off the network: go online and run `rack fetch` once")).with("toolchain", id));
        }
        let step = self.progress.begin(TOOLCHAIN_STEP);
        self.host.check_cpu()?;
        let _lock = self.lock_store(cancel)?;
        if self.read_record(id)?.is_none() {
            let cat = self.catalog(cancel, false)?;
            self.refresh_promotions(cancel, false)?;
            self.install_locked(cancel, id, &cat, true, None)?;
        }
        step.done(format!("toolchain {id} is installed"));
        Ok(())
    }

    /// Installs a toolchain while the store's lock is held. When it is `needed`, and nobody asked for the
    /// download, the user is told of it before it begins, as of a damaged toolchain that is put right. `damage` is what
    /// is wrong with the one that is installed, when the caller has found that out.
    fn install_locked(&self, cancel: &Cancel, id: &str, cat: &Catalog, needed: bool, mut damage: Option<String>) -> Result<InstallResult> {
        let platform = self.host.platform();
        self.allows(cat, id, Use::Fresh)?;
        let record = cat.parsed.toolchains.iter().rev().find(|r| r.id == id).expect("the use policy allowed a listed toolchain").clone();
        // The same toolchain, as it is made for this platform.
        let file = cat.toolchain_file(id, &platform)?.clone();
        let target = &rack_schema::platform(&platform).ok_or_else(|| Error::new(Code::UnsupportedHost, format!("this rack installs no toolchain for {platform}")))?.target;
        let record = ToolchainRecord { target: target.clone(), archive: file.archive, compiler_sha256: file.compiler_sha256, proof_report_sha256: file.proof_report_sha256, ..record };
        let mut s = self.store()?;
        // One from another archive is refused, whole or not.
        if damage.is_none() && s.lookup(id).is_some_and(|known| known.is_none_or(|d| d == record.archive.sha256)) {
            damage = self.damage(cancel, id, "was installed from this archive, and is whole")?;
        }
        if damage.is_some() {
            s.damaged.push(id.into());
        }
        // Held until the new one is in place, so that no operation uses what is there of a damaged one.
        let _alone = match decide_install(&s, id, &record.archive.sha256) {
            InstallVerdict::Revalidate => {
                return Ok(InstallResult { id: id.into(), sha256: record.archive.sha256, installed: true });
            }
            InstallVerdict::Mismatch => {
                let installed = s.lookup(id).flatten().unwrap_or_default().to_string();
                return Err(Error::new(Code::Integrity, format!("toolchain {id} is installed from archive {installed}, but the catalog lists archive {} for it", record.archive.sha256))
                    .with("toolchain", id)
                    .with("installed", installed)
                    .with("catalog", &record.archive.sha256));
            }
            InstallVerdict::RefuseInUse => return Err(in_use(id)),
            InstallVerdict::Repair => Some(self.hold_alone(id)?),
            InstallVerdict::Proceed => None,
        };
        // A folder with no record is what an install interrupted between its last two steps
        // left: it was never installed state. One of a damaged toolchain is of no use to anybody, and its room is
        // needed; until the new one is there, its record says that it is damaged still.
        remove_tree(&self.dirs.toolchain(id))?;

        let size = record.archive.size_bytes as u64;
        if needed || damage.is_some() {
            let from = rack_schema::parse_https_url(&record.archive.url).map_err(|e| Error::wrap(Code::Internal, e, "the catalog's toolchain has no address"))?;
            let cached = self.cache().path(&record.archive.sha256).exists();
            let at = format!("{} ({:.1} GB)", from.hostname(), size as f64 / 1e9);
            self.progress.note(match (&damage, cached) {
                (Some(why), true) => format!("toolchain {id} is damaged: installing it anew from the cache, since {why}"),
                (Some(why), false) => format!("toolchain {id} is damaged: installing it anew from {at}, since {why}"),
                (None, true) => format!("toolchain {id} is not installed: installing it from the cache"),
                (None, false) => format!("toolchain {id} is not installed: fetching it from {at}"),
            });
        }
        let step = self.progress.begin("download");
        self.cache().telling(&self.progress, format!("toolchain {id}")).fetch(cancel, &self.toolchain_policy, &record.archive.url, &record.archive.sha256, size)?;
        let f = self.cache().open(&record.archive.sha256, size)?;
        step.done("");
        let step = self.progress.begin("unpack");
        let stage = self.dirs.toolchains().join(format!("{TEMP_PREFIX}{id}"));
        let files = rack_transport::extract(self.progress.reading(f, size, format!("toolchain {id}")), &stage, rack_transport::TOOLCHAIN_LIMITS, &format!("{}{id}", rack_schema::TOOLCHAIN_ARCHIVE_TOP_PREFIX))?;
        let checked = self.check_stage(&stage, &record, &files);
        if checked.is_ok() {
            step.done(format!("{} files, each as the archive lists it", files.len()));
        }
        let mut placing = None;
        let placed = checked.and_then(|manifest| {
            let step = self.progress.begin("try tools");
            smoke(cancel, &stage, &manifest)?;
            step.done("Bazel, the compiler and AnTT run");
            placing = Some(self.progress.begin("install"));
            make_read_only(&stage)
        }).and_then(|()| {
            fs::rename(&stage, self.dirs.toolchain(id)).map_err(|e| Error::wrap(Code::Io, e, format!("cannot install toolchain {id}")))
        });
        if let Err(e) = placed {
            let _ = remove_tree(&stage);
            return Err(e);
        }
        rack_project::sync_dir(&self.dirs.toolchains())?;
        let rec = Install {
            id: id.into(),
            target: record.target.clone(),
            archive_sha256: record.archive.sha256.clone(),
            archive_size_bytes: record.archive.size_bytes,
            catalog_sequence: cat.parsed.sequence,
            catalog_payload_sha256: rack_trust::payload_hash(&cat.payload),
            installed_at: self.now(),
        };
        let data = rack_schema::canonical(&rec.value()).map_err(|e| Error::wrap(Code::Internal, e, "cannot write the install record"))?;
        rack_project::write_file_atomic(&self.dirs.record(id), &data, 0o600)?;
        if let Some(step) = placing {
            step.done(self.dirs.toolchain(id).display().to_string());
        }
        Ok(InstallResult { id: id.into(), sha256: record.archive.sha256, installed: true })
    }

    /// Checks an extracted toolchain before it is installed: its toolchain.json names the catalog's toolchain, its
    /// files are exactly files.sha256's.
    fn check_stage(&self, stage: &Path, record: &ToolchainRecord, files: &[rack_transport::File]) -> Result<ToolchainManifest> {
        let (manifest, inv) = read_toolchain(stage)?;
        manifest.match_record(record).map_err(|e| Error::wrap(Code::Integrity, e, format!("the toolchain archive's toolchain.json does not name the catalog's toolchain {}", record.id)))?;
        check_extracted(&inv, files)?;
        check_manifest(&manifest, &inv)?;
        // Before anything of it runs: a toolchain that needs a newer rack is refused by that.
        check_facts(stage, &inv, &record.id)?;
        Ok(manifest)
    }

    /// Checks an installed toolchain in full: its record, its toolchain.json against the record's id and
    /// target, and every file against files.sha256.
    fn verify_installed(&self, cancel: &Cancel, id: &str) -> Result<ToolchainManifest> {
        let (manifest, inv) = self.read_installed(id)?;
        verify_tree(cancel, &inv, &self.dirs.toolchain(id), &self.progress).map_err(|e| broken(id, e))?;
        Ok(manifest)
    }

    /// What is wrong with an installed toolchain, by a check in full, or `None`. The step says of a whole one what it `is`.
    fn damage(&self, cancel: &Cancel, id: &str, is: &str) -> Result<Option<String>> {
        let step = self.progress.begin("install");
        match self.verify_installed(cancel, id) {
            Ok(_) => {
                step.done(format!("toolchain {id} {is}"));
                Ok(None)
            }
            Err(e) if e.code == Code::Integrity => {
                step.done(format!("toolchain {id} is damaged"));
                Ok(Some(e.source.map_or(e.message, |why| why.to_string())))
            }
            Err(e) => Err(e),
        }
    }

    /// Reads an installed toolchain's manifest and inventory and checks them against each other and its
    /// record, but no other file.
    fn read_installed(&self, id: &str) -> Result<(ToolchainManifest, Inventory)> {
        let Some(rec) = self.read_record(id)? else {
            return Err(Error::new(Code::ToolchainMissing, format!("toolchain {id} is not installed: run `rack toolchain install {id}`")).with("toolchain", id));
        };
        let dir = self.dirs.toolchain(id);
        let (manifest, inv) = read_toolchain(&dir).map_err(|e| broken(id, e))?;
        if manifest.id != id || manifest.target != rec.target {
            return Err(broken(id, integrity(format!("its toolchain.json names toolchain {} for {}", manifest.id, manifest.target))));
        }
        check_manifest(&manifest, &inv).map_err(|e| broken(id, e))?;
        check_facts(&dir, &inv, id)?;
        Ok((manifest, inv))
    }

    /// Verifies an installed toolchain in full and holds it for an operation: while held, it cannot
    /// be removed.
    pub fn use_toolchain(&self, cancel: &Cancel, id: &str) -> Result<Installed> {
        self.hold(id, |id| self.verify_installed(cancel, id))
    }

    /// Holds an installed toolchain as [`Manager::use_toolchain`] does, without checking its files: whoever takes one so
    /// checks each file that it reads, and the whole of it before anything of it runs (S04). Only the trial of rack check runs
    /// what it has checked file by file.
    pub fn hold_toolchain(&self, id: &str) -> Result<Installed> {
        self.hold(id, |id| self.read_installed(id).map(|(manifest, _)| manifest))
    }

    fn hold(&self, id: &str, check: impl FnOnce(&str) -> Result<ToolchainManifest>) -> Result<Installed> {
        rack_project::ensure_private_dir(&self.dirs.locks())?;
        let lock = rack_project::acquire_shared(&self.dirs.use_lock(id), Some(self.wait()))?;
        // Whoever holds it gives it to the sandbox, and the doctor asks here whether that can use it.
        rack_bazel::check_passage(&self.dirs.toolchain(id))?;
        let manifest = check(id)?;
        let record = self.read_record(id)?.ok_or_else(|| Error::new(Code::ToolchainMissing, format!("toolchain {id} is not installed: run `rack toolchain install {id}`")).with("toolchain", id))?;
        Ok(Installed { id: id.into(), dir: self.dirs.toolchain(id), manifest, record, progress: self.progress.clone(), lock })
    }

    /// Makes an installed toolchain the default for new projects, when the latest catalog allows its
    /// new use (active, neither yanked nor revoked). It changes no project's pin.
    pub fn set_default(&self, cancel: &Cancel, id: &str) -> Result<DefaultResult> {
        self.set_default_by(cancel, id, None)
    }

    /// The same by `cat`, the newest catalog, where it was fetched already.
    pub fn set_default_by(&self, cancel: &Cancel, id: &str, cat: Option<&Catalog>) -> Result<DefaultResult> {
        check_id(id)?;
        let _lock = self.lock_store(cancel)?;
        let s = self.store()?;
        if s.lookup(id).is_none() {
            return Err(Error::new(Code::ToolchainMissing, format!("toolchain {id} is not installed: run `rack toolchain install {id}` first")).with("toolchain", id));
        }
        let fetched = if cat.is_none() { Some(self.catalog(cancel, false)?) } else { None };
        let use_result = self.allows(cat.or(fetched.as_ref()).expect("the one given or the one fetched"), id, Use::Fresh);
        match decide_default(&s, id, use_result.is_ok()) {
            DefaultVerdict::NotInstalled => return Err(Error::new(Code::ToolchainMissing, format!("toolchain {id} is not installed")).with("toolchain", id)),
            DefaultVerdict::RefuseCatalog => return Err(use_result.expect_err("the catalog refused the toolchain")),
            DefaultVerdict::Proceed => {}
        }
        let step = self.progress.begin("check");
        self.verify_installed(cancel, id)?;
        step.done(format!("toolchain {id} is whole"));
        rack_project::ensure_private_dir(&self.dirs.config)?;
        let data = rack_schema::canonical(&Config { default_toolchain: Some(id.into()) }.value()).map_err(|e| Error::wrap(Code::Internal, e, "cannot write the configuration"))?;
        rack_project::write_file_atomic(&self.dirs.config_file(), &data, 0o600)?;
        Ok(DefaultResult { id: id.into() })
    }

    /// Removes an installed toolchain that is not the default and that no operation uses. Removing an
    /// toolchain that is not installed does nothing. It never touches a project.
    pub fn remove(&self, cancel: &Cancel, id: &str) -> Result<RemoveResult> {
        check_id(id)?;
        let _lock = self.lock_store(cancel)?;
        let s = self.store()?;
        match decide_remove(&s, id) {
            RemoveVerdict::Absent => {
                // A folder with no record was never installed state.
                remove_tree(&self.dirs.toolchain(id))?;
                return Ok(RemoveResult { id: id.into(), removed: false });
            }
            RemoveVerdict::RefuseDefault => return Err(Error::new(Code::InvalidArgument, format!("toolchain {id} is the default: make another toolchain the default first")).with("toolchain", id)),
            RemoveVerdict::RefuseInUse => return Err(in_use(id)),
            RemoveVerdict::Proceed => {}
        }
        // Hold the toolchain's use lock while removing it, so that no operation starts using it
        // meanwhile.
        let _using = self.hold_alone(id)?;
        // The record goes first: from then on the toolchain is not installed, and a removal
        // interrupted later leaves only a folder that is cleaned up.
        fs::remove_file(self.dirs.record(id)).map_err(|e| Error::wrap(Code::Io, e, format!("cannot remove {}", self.dirs.record(id).display())))?;
        rack_project::sync_dir(&self.dirs.installs())?;
        let trash = self.dirs.toolchains().join(format!("{TEMP_PREFIX}removed-{id}"));
        match fs::rename(self.dirs.toolchain(id), &trash) {
            Ok(()) => {}
            Err(e) if e.kind() == io::ErrorKind::NotFound => {}
            Err(e) => return Err(Error::wrap(Code::Io, e, format!("cannot remove toolchain {id}"))),
        }
        remove_tree(&trash)?;
        Ok(RemoveResult { id: id.into(), removed: true })
    }

    /// Lists the installed toolchains, by version, with their status in the catalog, which toolchain is the
    /// default, and their archives' digests; online, it lists the catalog's toolchains too.
    pub fn list(&self, cancel: &Cancel, offline: bool) -> Result<ListResult> {
        let mut promotions = self.promotions(cancel, offline)?;
        let cat = match promotions.catalog.take() {
            Some(cat) => cat,
            None => self.catalog(cancel, offline)?,
        };
        let place = |id: &str| promotions.list.as_ref().map(|l| l.place(id));
        let records = self.records()?;
        let def = self.default_toolchain()?;
        let platform = self.host.platform();
        let status = |id: &str| cat.toolchain_status(id, &platform).map(|s| s.as_str().to_string());
        let installed = records
            .iter()
            .map(|r| ListedToolchain {
                id: r.id.clone(),
                target: r.target.clone(),
                status: status(&r.id).unwrap_or_else(|| "unlisted".into()),
                default: def.as_deref() == Some(r.id.as_str()),
                sha256: r.archive_sha256.clone(),
                place: place(&r.id),
            })
            .collect();
        let available = (!offline).then(|| {
            let mut a: Vec<AvailableToolchain> = cat.parsed.toolchains.iter().filter(|r| cat.toolchain_file(&r.id, &platform).is_ok()).filter_map(|r| Some(AvailableToolchain { id: r.id.clone(), status: status(&r.id)?, place: place(&r.id) })).collect();
            a.sort_by(|x, y| rack_schema::compare_versions(&x.id, &y.id));
            a
        });
        Ok(ListResult { installed, available, catalog_sequence: cat.parsed.sequence, promotions })
    }

    /// The digests of the archives the installed toolchains came from, which rack cache prune keeps.
    pub fn installed_archives(&self) -> Result<Vec<String>> {
        Ok(self.records()?.into_iter().map(|r| r.archive_sha256).collect())
    }

    pub(crate) fn has_records(&self) -> Result<bool> {
        Ok(!self.records()?.is_empty())
    }
}

/// The digest of an installed toolchain's bundled upstream inputs, the lock's upstreamInputsSha256
/// (section 7.5): the SHA-256 of the lines of its files.sha256 that list its Bazel registry and
/// its archive folder, in byte order.
pub fn upstream_inputs_sha256(dir: &Path, manifest: &ToolchainManifest) -> Result<String> {
    let data = fs::read(dir.join(rack_schema::TOOLCHAIN_INVENTORY_NAME)).map_err(|e| Error::wrap(Code::Integrity, e, "the toolchain has no readable files.sha256"))?;
    parse_inventory(&data)?;
    let lines = rack_schema::upstream_input_lines(std::str::from_utf8(&data).expect("a parsed files.sha256 is UTF-8"), &manifest.bazel);
    if lines.is_empty() {
        return Err(integrity("the toolchain's files.sha256 lists no upstream input"));
    }
    Ok(rack_project::sha256(lines.as_bytes()))
}
