//! The registry's catalog state, under the registry repository (section 6):
//! release/catalog-state/registry.json, the ledger of events in ledger/, one file each, and every
//! signed snapshot ever issued in snapshots/, and the signed platform list and list of cans of each in platforms/
//! and cans/.

use std::fs;
use std::io::Write;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};

use rack_failure::{Code, Error, Result};
use rack_schema::{Cans, Change, Envelope, LedgerEvent, Payload, Platforms, Promotions, RegistryConfig, ReviewPolicy, Time, Value, format_time};
use rack_trust::{Candidate, CansListing, PlatformListing, PromotionListing, Root, accept_cans, accept_platforms, Snapshot as Facts, Verdict, decide, promotion_listing_of, snapshot_of, verify_signature};

use crate::ledger::Ledger;
use crate::policy::{RULE_REVIEW, policy_error};

pub const STATE_DIR: &str = "release/catalog-state";
pub const CONFIG_FILE: &str = "registry.json";
pub const LEDGER_DIR: &str = "ledger";
pub const SNAPSHOTS_DIR: &str = "snapshots";
/// The signed platform lists, each under the number of the snapshot it stands beside. The snapshots before
/// the first list have none; every one after it has.
pub const PLATFORMS_DIR: &str = "platforms";
/// The signed lists of cans, in the same way.
pub const CAN_LISTS_DIR: &str = "cans";

/// The signed promotion lists, which have numbers of their own.
pub const PROMOTIONS_DIR: &str = "promotions";

/// A signed promotion list, and its facts.
#[derive(Debug, Clone)]
pub struct SignedPromotions {
    pub parsed: Promotions,
    pub listing: PromotionListing,
}

/// A signed snapshot of the catalog state: its envelope's bytes, its payload's bytes, and the
/// parsed payload.
#[derive(Debug, Clone)]
pub struct Snapshot {
    pub envelope: Vec<u8>,
    pub payload: Vec<u8>,
    pub parsed: Payload,
    /// The platform list that stands beside it, and its facts, from the first that was signed on.
    pub platforms: Option<(Platforms, PlatformListing)>,
    /// The list of cans that stands beside it, in the same way.
    pub cans: Option<(Cans, CansListing)>,
}

/// A registry repository's catalog state, read and verified: its configuration, its ledger
/// replayed event by event, and its signed snapshots, each verified and accepted after the one
/// before it.
#[derive(Debug, Clone)]
pub struct State {
    pub repo: PathBuf,
    pub config: RegistryConfig,
    pub events: Vec<LedgerEvent>,
    pub ledger: Ledger,
    pub snapshots: Vec<Snapshot>,
    /// The signed promotion lists, each verified and accepted after the one before it, as racks on every platform do.
    pub promotions: Vec<SignedPromotions>,
    last_hash: Option<String>,
    /// The digests of the records of the catalog, the platform list and the list of cans after each prefix of the ledger's
    /// events, from none, which each signed snapshot and its lists must match in turn.
    prefixes: Vec<[String; 3]>,
}

pub(crate) fn integrity(message: impl Into<String>) -> Error {
    Error::new(Code::Integrity, message)
}

/// Whether a name is six digits and ".json": a ledger event's file.
fn event_number(name: &str) -> Option<&str> {
    let n = name.strip_suffix(".json")?;
    (n.len() == 6 && n.bytes().all(|b| b.is_ascii_digit())).then_some(n)
}

/// Whether a name is a positive number without leading zeros and ".json": a snapshot's file.
fn snapshot_number(name: &str) -> Option<&str> {
    let n = name.strip_suffix(".json")?;
    (!n.is_empty() && n.as_bytes()[0] != b'0' && n.bytes().all(|b| b.is_ascii_digit())).then_some(n)
}

/// The files of a folder whose names carry a number, by that number, from 1 without a gap; any other entry fails.
fn numbered(dir: &Path, number: fn(&str) -> Option<&str>) -> Result<Vec<String>> {
    let mut names = Vec::new();
    for (i, (n, name)) in with_numbers(dir, number)?.into_iter().enumerate() {
        if n != i as i64 + 1 {
            return Err(integrity(format!("{} has no file {}: its files must be numbered from 1 without a gap", dir.display(), i + 1)));
        }
        names.push(name);
    }
    Ok(names)
}

/// The files of a folder whose names carry a number, with it and in its order; any other entry fails.
fn with_numbers(dir: &Path, number: fn(&str) -> Option<&str>) -> Result<Vec<(i64, String)>> {
    let entries = match fs::read_dir(dir) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(vec![]),
        Err(e) => return Err(Error::wrap(Code::Io, e, format!("cannot list {}", dir.display()))),
        Ok(entries) => entries,
    };
    let mut entries: Vec<_> = entries.collect::<std::io::Result<_>>().map_err(|e| Error::wrap(Code::Io, e, format!("cannot list {}", dir.display())))?;
    entries.sort_by_key(|e| e.file_name());
    let mut items: Vec<(i64, String)> = Vec::new();
    for e in entries {
        let name = e.file_name().to_string_lossy().into_owned();
        if name.starts_with(rack_project::TEMP_PREFIX) {
            continue; // what an interrupted write left, never state
        }
        let regular = e.file_type().map(|t| t.is_file()).unwrap_or(false);
        let Some(n) = number(&name).filter(|_| regular) else {
            return Err(integrity(format!("{} holds {name}, which is not one of its numbered files", dir.display())));
        };
        let n: i64 = n.parse().map_err(|_| integrity(format!("{} holds {name}, whose number is out of range", dir.display())))?;
        items.push((n, name));
    }
    items.sort_by_key(|(n, _)| *n);
    Ok(items)
}

/// The digest of the records a catalog lists: its toolchains, releases and owners, without its
/// sequence, times or chain.
fn records_digest(p: &Payload) -> Result<String> {
    digest_of(p.value(), &["toolchains", "cans", "owners"])
}

/// The same of a platform list: its files and proofs.
fn platform_records_digest(p: &Platforms) -> Result<String> {
    digest_of(p.value(), &["files", "proofs"])
}

/// The same of a list of cans: its releases, owners and proofs.
fn cans_records_digest(l: &Cans) -> Result<String> {
    digest_of(l.value(), &["cans", "owners", "proofs"])
}

fn digest_of(document: Value, records: &[&str]) -> Result<String> {
    let Value::Object(members) = document else { unreachable!("a signed document is an object") };
    let kept = Value::Object(members.into_iter().filter(|m| records.contains(&m.name.as_str())).collect());
    let data = rack_schema::canonical(&kept).map_err(|e| Error::wrap(Code::Internal, e, "cannot encode the records"))?;
    Ok(rack_project::sha256(&data))
}

impl State {
    fn dir(&self) -> PathBuf {
        self.repo.join(STATE_DIR)
    }

    /// The trust root a client of this registry embeds.
    pub fn root(&self) -> Root {
        Root { origin: self.config.origin.clone(), registry_id: self.config.registry_id.clone(), public_key: self.config.public_key, review: self.config.review }
    }

    /// Reads and verifies the catalog state of the registry repository at `repo`. A ledger whose
    /// files are not numbered from 1 without a gap, whose chain of hashes is broken, or that has
    /// an event the ledger refuses, is damaged; so is a snapshot that does not verify with the
    /// registry's key or that a client would not accept after the one before it.
    pub fn open(repo: &Path) -> Result<State> {
        let path = repo.join(STATE_DIR).join(CONFIG_FILE);
        let data = fs::read(&path).map_err(|e| {
            Error::wrap(Code::InvalidArgument, e, format!("--repo {} has no catalog state: {STATE_DIR}/{CONFIG_FILE} is missing or unreadable", repo.display()))
        })?;
        let config = RegistryConfig::parse(&data).map_err(|e| Error::wrap(Code::Integrity, e, format!("{STATE_DIR}/{CONFIG_FILE} is invalid")))?;
        let ledger = Ledger { review_optional: config.review == ReviewPolicy::Optional, ..Ledger::default() };
        let mut s = State { repo: repo.to_path_buf(), config, events: vec![], ledger, snapshots: vec![], promotions: vec![], last_hash: None, prefixes: vec![] };
        s.read_ledger()?;
        s.read_snapshots()?;
        s.read_promotions()?;
        Ok(s)
    }

    fn note_prefix(&mut self) -> Result<()> {
        let id = &self.config.registry_id;
        let catalog = records_digest(&self.ledger.payload(id, 1, Time::from_unix(0), None))?;
        let platforms = platform_records_digest(&self.ledger.platforms(id, 1, String::new(), None))?;
        let cans = cans_records_digest(&self.ledger.cans(id, 1, String::new(), None))?;
        self.prefixes.push([catalog, platforms, cans]);
        Ok(())
    }

    fn read_ledger(&mut self) -> Result<()> {
        self.note_prefix()?;
        let dir = self.dir().join(LEDGER_DIR);
        for (i, name) in numbered(&dir, event_number)?.into_iter().enumerate() {
            let data = fs::read(dir.join(&name)).map_err(|e| Error::wrap(Code::Io, e, format!("cannot read {LEDGER_DIR}/{name}")))?;
            let e = LedgerEvent::parse(&data).map_err(|err| Error::wrap(Code::Integrity, err, format!("ledger event {name} is invalid")))?;
            if e.index != i as i64 + 1 {
                return Err(integrity(format!("ledger event {name} says it is event {}", e.index)));
            }
            if e.previous_sha256 != self.last_hash {
                return Err(integrity(format!("ledger event {name} does not chain to the event before it")));
            }
            if i > 0 && e.at < self.events[i - 1].at {
                return Err(integrity(format!("ledger event {name} is dated before the event before it")));
            }
            let next = self.ledger.apply(&e.change).map_err(|err| Error::wrap(Code::Integrity, err, format!("ledger event {name} is not a valid step of the ledger")))?;
            self.ledger = next;
            self.events.push(e);
            self.last_hash = Some(rack_project::sha256(&data));
            self.note_prefix()?;
        }
        Ok(())
    }

    fn read_snapshots(&mut self) -> Result<()> {
        let (dir, lists, cans_dir) = (self.dir().join(SNAPSHOTS_DIR), self.dir().join(PLATFORMS_DIR), self.dir().join(CAN_LISTS_DIR));
        let numbers = |dir: &Path| with_numbers(dir, snapshot_number).map(|all| all.into_iter().map(|(_, name)| name).collect::<Vec<_>>());
        let (mut beside, mut cans_beside) = (numbers(&lists)?, numbers(&cans_dir)?);
        let mut prior: Option<Facts> = None;
        let mut prior_list: Option<PlatformListing> = None;
        let mut prior_cans: Option<CansListing> = None;
        let mut at = 0usize; // the ledger prefix the last snapshot matched
        for name in numbered(&dir, snapshot_number)? {
            let data = fs::read(dir.join(&name)).map_err(|e| Error::wrap(Code::Io, e, format!("cannot read {SNAPSHOTS_DIR}/{name}")))?;
            let (mut snap, facts) = self.verify_snapshot(&data, prior.as_ref()).map_err(|e| Error::wrap(Code::Integrity, e, format!("signed snapshot {name} is not valid")))?;
            if snap.parsed.sequence != self.snapshots.len() as i64 + 1 {
                return Err(integrity(format!("signed snapshot {name} holds sequence {}", snap.parsed.sequence)));
            }
            if let Some(i) = beside.iter().position(|n| *n == name) {
                beside.remove(i);
                let data = fs::read(lists.join(&name)).map_err(|e| Error::wrap(Code::Io, e, format!("cannot read {PLATFORMS_DIR}/{name}")))?;
                let (list, listing) = accept_platforms(&self.root(), &data, &facts, prior_list.as_ref()).map_err(|e| Error::wrap(Code::Integrity, e, format!("signed platform list {name} is not valid")))?;
                if prior_list.is_none() && list.previous_payload_sha256.is_some() {
                    return Err(integrity(format!("signed platform list {name} follows one that is not here")));
                }
                prior_list = Some(listing.clone());
                snap.platforms = Some((list, listing));
            } else if prior_list.is_some() {
                return Err(integrity(format!("signed snapshot {name} has no platform list beside it in {PLATFORMS_DIR}, and the one before it has")));
            }
            if let Some(i) = cans_beside.iter().position(|n| *n == name) {
                cans_beside.remove(i);
                let data = fs::read(cans_dir.join(&name)).map_err(|e| Error::wrap(Code::Io, e, format!("cannot read {CAN_LISTS_DIR}/{name}")))?;
                let Some((_, files)) = &snap.platforms else {
                    return Err(integrity(format!("the signed list of cans {name} has no platform list beside it in {PLATFORMS_DIR}")));
                };
                let (list, listing) = accept_cans(&self.root(), &data, &facts, &snap.parsed.owners, &files.files, prior_cans.as_ref())
                    .map_err(|e| Error::wrap(Code::Integrity, e, format!("signed list of cans {name} is not valid")))?;
                if prior_cans.is_none() && list.previous_payload_sha256.is_some() {
                    return Err(integrity(format!("signed list of cans {name} follows one that is not here")));
                }
                prior_cans = Some(listing.clone());
                snap.cans = Some((list, listing));
            } else if prior_cans.is_some() {
                return Err(integrity(format!("signed snapshot {name} has no list of cans beside it in {CAN_LISTS_DIR}, and the one before it has")));
            }
            let d = records_digest(&snap.parsed)?;
            let listed = snap.platforms.as_ref().map(|(list, _)| platform_records_digest(list)).transpose()?;
            let cans = snap.cans.as_ref().map(|(list, _)| cans_records_digest(list)).transpose()?;
            let is = |[catalog, platforms, list]: &[String; 3]| *catalog == d && listed.as_ref().is_none_or(|l| l == platforms) && cans.as_ref().is_none_or(|l| l == list);
            while at < self.prefixes.len() && !is(&self.prefixes[at]) {
                at += 1;
            }
            if at == self.prefixes.len() {
                return Err(integrity(format!("signed snapshot {name} lists records that no prefix of the ledger, after the previous snapshot's, has")));
            }
            self.snapshots.push(snap);
            prior = Some(facts);
        }
        if let Some(name) = beside.first() {
            return Err(integrity(format!("the signed platform list {name} stands beside no signed snapshot")));
        }
        if let Some(name) = cans_beside.first() {
            return Err(integrity(format!("the signed list of cans {name} stands beside no signed snapshot")));
        }
        Ok(())
    }

    fn read_promotions(&mut self) -> Result<()> {
        let (dir, root) = (self.dir().join(PROMOTIONS_DIR), self.root());
        for (i, name) in numbered(&dir, snapshot_number)?.into_iter().enumerate() {
            let invalid = |e: Error| Error::wrap(Code::Integrity, e, format!("signed promotion list {name} is not valid"));
            let data = fs::read(dir.join(&name)).map_err(|e| Error::wrap(Code::Io, e, format!("cannot read {PROMOTIONS_DIR}/{name}")))?;
            let env = Envelope::parse(&data).map_err(|e| invalid(integrity(e.to_string())))?;
            if env.key_id != root.key_id() || !verify_signature(&root.public_key, &env.payload, &env.signature) {
                return Err(invalid(integrity("its signature does not verify with the registry's key")));
            }
            let parsed = Promotions::parse(&env.payload).map_err(|e| invalid(integrity(e.to_string())))?;
            if parsed.registry_id != self.config.registry_id {
                return Err(invalid(integrity(format!("it is of registry {}, and this is {}", parsed.registry_id, self.config.registry_id))));
            }
            if parsed.number != i as i64 + 1 {
                return Err(invalid(integrity(format!("it says that it is list {}, and list {} comes here", parsed.number, i + 1))));
            }
            let listing = promotion_listing_of(&parsed, &env.payload);
            crate::promotions::taken_everywhere(self, &listing, self.promotions.last().map(|p| &p.listing)).map_err(invalid)?;
            self.promotions.push(SignedPromotions { parsed, listing });
        }
        Ok(())
    }

    /// Checks a signed envelope against the registry's key and id, and decides on it as a client
    /// would have when it was issued, after `prior`.
    fn verify_snapshot(&self, envelope: &[u8], prior: Option<&Facts>) -> std::result::Result<(Snapshot, Facts), Box<dyn std::error::Error + Send + Sync>> {
        let env = Envelope::parse(envelope)?;
        let root = self.root();
        if env.key_id != root.key_id() || !verify_signature(&root.public_key, &env.payload, &env.signature) {
            return Err(integrity("its signature does not verify with the registry's key").into());
        }
        let p = Payload::parse(&env.payload)?;
        let facts = snapshot_of(&p, &env.payload)?;
        let c = Candidate {
            key_matches: true,
            signature_valid: true,
            registry_matches: p.registry_id == self.config.registry_id,
            review_optional: root.review == ReviewPolicy::Optional,
            issued_at: p.issued_at.unix(),
            snapshot: facts.clone(),
        };
        if let Some(prior) = prior
            && facts.sequence != prior.sequence + 1
        {
            return Err(integrity(format!("its sequence {} does not follow {}", facts.sequence, prior.sequence)).into());
        }
        if let Verdict::Reject(reason) = decide(prior, &c, c.issued_at) {
            return Err(integrity(format!("a client would refuse it: {reason}")).into());
        }
        Ok((Snapshot { envelope: envelope.to_vec(), payload: env.payload, parsed: p, platforms: None, cans: None }, facts))
    }

    /// The last signed snapshot, or none before the first.
    pub fn latest(&self) -> Option<&Snapshot> {
        self.snapshots.last()
    }

    /// Records a change as the ledger's next event, at time `at`, after the ledger allows it.
    /// The event's file is created, never replaced: a concurrent append of the same index fails.
    pub fn append(&mut self, c: Change, at: Time) -> Result<LedgerEvent> {
        if let Some(last) = self.events.last()
            && at < last.at
        {
            return Err(Error::new(Code::InvalidArgument, format!("the clock says {}, before the ledger's last event ({})", format_time(at), format_time(last.at))));
        }
        let next = self.ledger.apply(&c)?;
        let e = LedgerEvent { index: self.events.len() as i64 + 1, previous_sha256: self.last_hash.clone(), at, change: c };
        let data = rack_schema::canonical(&e.value()).map_err(|err| Error::wrap(Code::Internal, err, format!("cannot encode ledger event {}", e.index)))?;
        LedgerEvent::parse(&data).map_err(|err| Error::wrap(Code::Internal, err, format!("ledger event {} would be invalid", e.index)))?;
        let dir = self.dir().join(LEDGER_DIR);
        fs::create_dir_all(&dir).map_err(|err| Error::wrap(Code::Io, err, format!("cannot create {}", dir.display())))?;
        create_file(&dir.join(format!("{:06}.json", e.index)), &data, 0o644)?;
        self.ledger = next;
        self.events.push(e.clone());
        self.last_hash = Some(rack_project::sha256(&data));
        self.note_prefix()?;
        Ok(e)
    }
}

/// Writes a new file whole: its bytes go to a temporary file, synced, which is then linked to
/// `path`; it fails if `path` exists.
pub fn create_file(path: &Path, data: &[u8], perm: u32) -> Result<()> {
    let dir = path.parent().filter(|p| !p.as_os_str().is_empty()).unwrap_or(Path::new("."));
    let (tmp, name) = temp_file(dir)?;
    let result = (|| {
        let mut f = tmp;
        f.write_all(data).map_err(|e| Error::wrap(Code::Io, e, format!("cannot write {}", name.display())))?;
        f.set_permissions(fs::Permissions::from_mode(perm)).map_err(|e| Error::wrap(Code::Io, e, format!("cannot set {}'s mode", name.display())))?;
        f.sync_all().map_err(|e| Error::wrap(Code::Io, e, format!("cannot sync {}", name.display())))?;
        drop(f);
        match fs::hard_link(&name, path) {
            Ok(()) => Ok(()),
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {
                Err(Error::new(Code::Locked, format!("{} already exists: another operation wrote it", path.display())))
            }
            Err(e) => Err(Error::wrap(Code::Io, e, format!("cannot create {}", path.display()))),
        }
    })();
    let _ = fs::remove_file(&name);
    result?;
    rack_project::sync_dir(dir)
}

/// A new temporary file in `dir`, named with rack's temporary prefix.
fn temp_file(dir: &Path) -> Result<(fs::File, PathBuf)> {
    use std::os::unix::fs::OpenOptionsExt;
    for attempt in 0u32..10_000 {
        let nonce = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.subsec_nanos()).unwrap_or(0) ^ (std::process::id() << 8) ^ attempt;
        let name = dir.join(format!("{}{nonce:08x}", rack_project::TEMP_PREFIX));
        match fs::OpenOptions::new().write(true).create_new(true).mode(0o600).open(&name) {
            Ok(f) => return Ok((f, name)),
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(Error::wrap(Code::Io, e, format!("cannot write in {}", dir.display()))),
        }
    }
    Err(Error::new(Code::Io, format!("cannot write in {}: no free temporary name", dir.display())))
}

/// Refuses a registry that takes a release without a second person's review unless `root`, the
/// trust root of the rack that runs, is that very registry's and says so. A rack built for a
/// registry that asks for the review works on no other kind, whatever registry.json says.
pub fn check_review_policy(c: &RegistryConfig, root: impl FnOnce() -> Result<Root>) -> Result<()> {
    if c.review == ReviewPolicy::Required {
        return Ok(());
    }
    let root = root()?;
    if root.review == ReviewPolicy::Optional && root.registry_id == c.registry_id && root.public_key == c.public_key {
        return Ok(());
    }
    Err(policy_error(
        RULE_REVIEW,
        CONFIG_FILE,
        format!(
            "{CONFIG_FILE} makes review optional for registry {}, but this rack is built for registry {}, whose review is {}: only a rack built for a registry that says so may work on it",
            c.registry_id,
            root.registry_id,
            root.review.as_str()
        ),
    ))
}

/// Creates the catalog state of a new registry in `repo`, with its configuration and no events
/// or snapshots.
pub fn init_state(repo: &Path, c: &RegistryConfig) -> Result<()> {
    let dir = repo.join(STATE_DIR);
    fs::create_dir_all(&dir).map_err(|e| Error::wrap(Code::Io, e, format!("cannot create {STATE_DIR} in --repo {}", repo.display())))?;
    let data = rack_schema::canonical(&c.value()).map_err(|e| Error::wrap(Code::Internal, e, "cannot encode the registry's configuration"))?;
    RegistryConfig::parse(&data).map_err(|e| Error::wrap(Code::InvalidArgument, e, "the registry's configuration is invalid"))?;
    create_file(&dir.join(CONFIG_FILE), &data, 0o644)
}
