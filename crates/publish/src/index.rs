//! The index of cans (specification sections 8.4 and 8.5): the folder of entries that says which
//! cans and versions the registry should have, what a run does so that it has them, and who may
//! change an entry. The two decisions follow formal/RackFormal/Index.lean, definition by
//! definition; a defect is fixed there first.

use std::collections::BTreeMap;
use std::fmt;
use std::fs;
use std::path::Path;

use rack_failure::{Code, Error, Result};
use rack_schema::{CanRecord, Entry, EntryVersion, LedgerEvent, MAX_ENTRY_BYTES, Status, Time};

use crate::ledger::{Ledger, Owner};
use crate::policy::{RULE_INDEX, RULE_OWNER, policy_error};
use crate::publication::{set_owner, set_release};
use crate::state::State;
use crate::tree::read_regular;

/// The folder of the index that holds its entries, one file for each can.
pub const CANS_DIR: &str = "cans";
const ENTRY_SUFFIX: &str = ".toml";

// --- The model's decisions ----------------------------------------------------------------

/// A version of a can: where its source is, and its state.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Release {
    pub name: String,
    pub version: String,
    /// Its repository, folder, commit and archive digest, as one value.
    pub source: String,
    pub state: Status,
}

/// What the index asks for, or what the registry has.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Listing {
    pub releases: Vec<Release>,
    pub owners: Vec<Owner>,
}

/// One thing to do to the registry.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Step {
    SetOwner { name: String, owner: String },
    SetState { name: String, version: String, state: Status },
    Publish { release: Release, owner: String },
}

/// Why the index cannot be followed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Refusal {
    Repeated { name: String, version: String },
    Ownerless { name: String },
    Dropped { name: String, version: String },
    Changed { name: String, version: String },
    Restored { name: String, version: String },
}

impl fmt::Display for Refusal {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Refusal::Repeated { name, version } => write!(f, "the index lists {name}@{version} twice"),
            Refusal::Ownerless { name } => write!(f, "the index names no owner of {name}"),
            Refusal::Dropped { name, version } => write!(f, "{name}@{version} is published, and the index no longer lists it: a published version is yanked or revoked, never removed"),
            Refusal::Changed { name, version } => write!(f, "{name}@{version} is published from another source than the index now gives: a published version's repository, folder, commit and sha256 never change"),
            Refusal::Restored { name, version } => write!(f, "{name}@{version} is revoked, and the index no longer says so: a revocation is final"),
        }
    }
}

impl Refusal {
    /// The can the refusal is about.
    pub fn name(&self) -> &str {
        match self {
            Refusal::Ownerless { name } | Refusal::Repeated { name, .. } | Refusal::Dropped { name, .. } | Refusal::Changed { name, .. } | Refusal::Restored { name, .. } => name,
        }
    }
}

fn find<'a>(l: &'a [Release], name: &str, version: &str) -> Option<&'a Release> {
    l.iter().find(|p| p.name == name && p.version == version)
}

fn owner_of<'a>(owners: &'a [Owner], name: &str) -> Option<&'a str> {
    owners.iter().find(|o| o.name == name).map(|o| o.login.as_str())
}

/// Why the index cannot be followed, if it cannot.
fn problem(index: &Listing, registry: &Listing) -> Option<Refusal> {
    let id = |p: &Release| (p.name.clone(), p.version.clone());
    if let Some((_, p)) = index.releases.iter().enumerate().find(|(i, p)| find(&index.releases[i + 1..], &p.name, &p.version).is_some()) {
        let (name, version) = id(p);
        return Some(Refusal::Repeated { name, version });
    }
    if let Some(w) = index.releases.iter().find(|w| owner_of(&index.owners, &w.name).is_none()) {
        return Some(Refusal::Ownerless { name: w.name.clone() });
    }
    registry.releases.iter().find_map(|p| {
        let (name, version) = id(p);
        match find(&index.releases, &p.name, &p.version) {
            None => Some(Refusal::Dropped { name, version }),
            Some(w) if w.source != p.source => Some(Refusal::Changed { name, version }),
            Some(w) if p.state == Status::Revoked && w.state != Status::Revoked => Some(Refusal::Restored { name, version }),
            Some(_) => None,
        }
    })
}

/// What a run does so that the registry has what the index says: owners first, since only a can's
/// owner publishes it, then what is withdrawn or restored, and what is new last.
pub fn plan(index: &Listing, registry: &Listing) -> std::result::Result<Vec<Step>, Refusal> {
    if let Some(r) = problem(index, registry) {
        return Err(r);
    }
    let owners = registry.owners.iter().filter_map(|o| {
        let owner = owner_of(&index.owners, &o.name).filter(|n| *n != o.login)?;
        Some(Step::SetOwner { name: o.name.clone(), owner: owner.to_string() })
    });
    let states = registry.releases.iter().filter_map(|p| {
        let w = find(&index.releases, &p.name, &p.version).filter(|w| w.state != p.state)?;
        Some(Step::SetState { name: p.name.clone(), version: p.version.clone(), state: w.state })
    });
    let publications = index.releases.iter().filter_map(|w| {
        if w.state != Status::Active || find(&registry.releases, &w.name, &w.version).is_some() {
            return None;
        }
        Some(Step::Publish { release: w.clone(), owner: owner_of(&index.owners, &w.name)?.to_string() })
    });
    Ok(owners.chain(states).chain(publications).collect())
}

/// What is known of a pull request that changes one can's entry. People are GitHub's numeric ids.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Change {
    /// The owner the entry names now, if the can has one.
    pub before: Option<u64>,
    /// The owner it would name, if the entry stays.
    pub after: Option<u64>,
    /// Who opened the pull request, and who approved the very commit it now stands at.
    pub agreed: Vec<u64>,
    /// One of them is a maintainer of the registry.
    pub maintainer: bool,
    /// All it does is yank or revoke versions.
    pub only_withdraws: bool,
    /// A version of the can is published.
    pub published: bool,
}

/// Whether a pull request may change the entry.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Permission {
    Allowed,
    /// The entry is neither there nor added.
    Nothing,
    /// A published can's entry stays.
    Removed,
    /// This owner neither opened the pull request nor approved it.
    Silent(u64),
}

pub fn permit(c: &Change) -> Permission {
    match (c.before, c.after) {
        (None, None) => Permission::Nothing,
        (None, Some(n)) if c.agreed.contains(&n) => Permission::Allowed,
        (None, Some(n)) => Permission::Silent(n),
        (Some(_), None) if c.published => Permission::Removed,
        (Some(o), None) if c.agreed.contains(&o) => Permission::Allowed,
        (Some(o), None) => Permission::Silent(o),
        (Some(o), Some(n)) if o == n && c.maintainer && c.only_withdraws => Permission::Allowed,
        (Some(o), Some(_)) if !c.agreed.contains(&o) => Permission::Silent(o),
        (Some(_), Some(n)) if !c.agreed.contains(&n) => Permission::Silent(n),
        (Some(_), Some(_)) => Permission::Allowed,
    }
}

/// A run on a guest about one exact entry, as it stands. A run about another entry, such as the
/// one before a push, is no run about this one.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Run {
    None,
    Going,
    Passed,
    Failed,
}

impl Run {
    /// The run a name gives: `none`, `going`, `passed` or `failed`.
    pub fn of(s: &str) -> Option<Run> {
        match s {
            "none" => Some(Run::None),
            "going" => Some(Run::Going),
            "passed" => Some(Run::Passed),
            "failed" => Some(Run::Failed),
            _ => None,
        }
    }
}

/// What is known of a pull request that [`permit`] allows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Progress {
    /// The check of the entry, which runs nothing of the can's.
    pub entry: Run,
    /// A maintainer opened the pull request, or approved the very commit it stands at.
    pub approved: bool,
    /// It adds or changes a version to publish.
    pub publishes: bool,
    /// The build, with every proof checked and every test run.
    pub build: Run,
}

/// What is done next about a pull request.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Next {
    CheckEntry,
    Wait,
    AwaitApproval,
    Build,
    Ready,
    Refused,
}

impl Next {
    pub fn as_str(self) -> &'static str {
        match self {
            Next::CheckEntry => "check-entry",
            Next::Wait => "wait",
            Next::AwaitApproval => "await-approval",
            Next::Build => "build",
            Next::Ready => "ready",
            Next::Refused => "refused",
        }
    }
}

pub fn next(p: Progress) -> Next {
    if !p.publishes {
        return Next::Ready;
    }
    match (p.entry, p.build) {
        (Run::None, _) => Next::CheckEntry,
        (Run::Going, _) => Next::Wait,
        (Run::Failed, _) => Next::Refused,
        (Run::Passed, Run::Going) => Next::Wait,
        (Run::Passed, Run::Passed) => Next::Ready,
        (Run::Passed, Run::Failed) => Next::Refused,
        (Run::Passed, Run::None) if p.approved => Next::Build,
        (Run::Passed, Run::None) => Next::AwaitApproval,
    }
}

// --- The index's files --------------------------------------------------------------------

/// A version's source as the plan compares it.
fn source(repository: &str, folder: &str, commit: &str, sha256: &str) -> String {
    [repository, folder, commit, sha256].join("\n")
}

/// An entry as it was read, and its file's bytes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Indexed {
    pub entry: Entry,
    pub data: Vec<u8>,
}

/// The index's entries, by can.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Index {
    pub entries: BTreeMap<String, Indexed>,
}

impl Index {
    /// Reads the index whose root is `dir`: every file of its folder of entries, which holds
    /// nothing else.
    pub fn read(dir: &Path) -> Result<Index> {
        let folder = dir.join(CANS_DIR);
        let fail = |e| Error::wrap(Code::Io, e, format!("cannot read {}", folder.display()));
        let mut entries = BTreeMap::new();
        for item in fs::read_dir(&folder).map_err(fail)? {
            let item = item.map_err(fail)?;
            let file = item.file_name().to_string_lossy().into_owned();
            let shown = format!("{CANS_DIR}/{file}");
            let meta = item.metadata().map_err(fail)?;
            let Some(name) = file.strip_suffix(ENTRY_SUFFIX).filter(|_| meta.is_file()) else {
                return Err(policy_error(RULE_INDEX, &shown, format!("{shown} is not an entry: {CANS_DIR}/ holds one regular file for each can, NAME{ENTRY_SUFFIX}")));
            };
            if meta.len() > MAX_ENTRY_BYTES as u64 {
                return Err(policy_error(RULE_INDEX, &shown, format!("{shown} has {} bytes, more than {MAX_ENTRY_BYTES}", meta.len())));
            }
            let data = read_regular(&item.path(), meta.len())?;
            let entry = Entry::parse(name, &data).map_err(|e| Error::wrap(Code::Policy, e, format!("{shown} is invalid")).with("rule", RULE_INDEX).with("file", shown.clone()))?;
            entries.insert(name.to_string(), Indexed { entry, data });
        }
        Ok(Index { entries })
    }

    /// The version of a can, which the index must list.
    pub fn version(&self, name: &str, version: &str) -> Result<(&Indexed, &EntryVersion)> {
        let file = format!("{CANS_DIR}/{name}{ENTRY_SUFFIX}");
        let indexed = self.entries.get(name).ok_or_else(|| policy_error(RULE_INDEX, &file, format!("the index has no can {name}")))?;
        let v = indexed.entry.version(version).ok_or_else(|| policy_error(RULE_INDEX, &file, format!("the index has no version {version} of {name}")))?;
        Ok((indexed, v))
    }

    pub fn listing(&self) -> Listing {
        let mut l = Listing::default();
        for Indexed { entry: e, .. } in self.entries.values() {
            l.owners.push(Owner { name: e.name.clone(), login: e.owner.clone() });
            l.releases.extend(e.versions.iter().map(|v| Release {
                name: e.name.clone(),
                version: v.version.clone(),
                source: source(&v.repository, &v.folder, &v.commit, &v.sha256),
                state: v.state,
            }));
        }
        l
    }
}

impl Ledger {
    /// The ledger as the plan compares it with the index.
    pub fn listing(&self) -> Listing {
        let release = |r: &CanRecord| Release {
            name: r.name.clone(),
            version: r.version.clone(),
            source: source(&r.source_repo, &r.source_path, &r.source_commit, &r.archive.sha256),
            state: r.state,
        };
        Listing { releases: self.releases.iter().map(release).collect(), owners: self.owners.clone() }
    }

    /// What a run does so that this ledger has what the index says.
    pub fn plan(&self, index: &Index) -> Result<Vec<Step>> {
        plan(&index.listing(), &self.listing()).map_err(|r| policy_error(RULE_INDEX, &format!("{CANS_DIR}/{}{ENTRY_SUFFIX}", r.name()), r.to_string()))
    }
}

/// What a pull request that passed [`check_change`] would do.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Proposed {
    /// The can whose entry it changes.
    pub name: String,
    /// The versions it adds, or changes before they are published, that a run would publish.
    pub versions: Vec<String>,
    /// A maintainer opened it, or approved the commit it stands at.
    pub approved: bool,
}

/// Whether the change from one entry to another does nothing but yank or revoke versions.
fn only_withdraws(before: &Entry, after: &Entry) -> bool {
    let kept = |b: &EntryVersion, a: &EntryVersion| {
        let source = |v: &EntryVersion| (v.version.clone(), source(&v.repository, &v.folder, &v.commit, &v.sha256));
        let withdrawn = matches!((b.state, a.state), (Status::Active, Status::Yanked) | (Status::Active | Status::Yanked, Status::Revoked));
        source(b) == source(a) && ((b.state, &b.reason) == (a.state, &a.reason) || withdrawn)
    };
    (&before.owner, before.owner_id, before.versions.len()) == (&after.owner, after.owner_id, after.versions.len())
        && before.versions.iter().zip(&after.versions).all(|(b, a)| kept(b, a))
}

/// Checks a pull request on the index, from the index it would change to the one it would make:
/// that it changes one can's entry, that the registry can follow the index it makes, and that
/// those who must agree do. `agreed` are the GitHub ids of who opened it and who approved the
/// very commit it stands at, and `maintainers` those of the registry's maintainers.
pub fn check_change(ledger: &Ledger, before: &Index, after: &Index, agreed: &[u64], maintainers: &[u64]) -> Result<Proposed> {
    let mut names: Vec<&String> = before.entries.keys().chain(after.entries.keys()).filter(|n| before.entries.get(*n) != after.entries.get(*n)).collect();
    names.sort();
    names.dedup();
    let name = match names.as_slice() {
        [name] => name.to_string(),
        [] => return Err(policy_error(RULE_INDEX, "", "the pull request changes no can's entry")),
        names => {
            let names: Vec<&str> = names.iter().map(|n| n.as_str()).collect();
            return Err(policy_error(RULE_INDEX, "", format!("the pull request changes the entries of {}: change one can's in each pull request", names.join(", "))));
        }
    };
    let steps = ledger.plan(after)?;
    let file = format!("{CANS_DIR}/{name}{ENTRY_SUFFIX}");
    let of = |i: &Index| i.entries.get(&name).map(|e| e.entry.clone());
    let (old, new) = (of(before), of(after));
    let change = Change {
        before: old.as_ref().map(|e| e.owner_id),
        after: new.as_ref().map(|e| e.owner_id),
        agreed: agreed.to_vec(),
        maintainer: agreed.iter().any(|a| maintainers.contains(a)),
        only_withdraws: matches!((&old, &new), (Some(b), Some(a)) if only_withdraws(b, a)),
        published: ledger.releases.iter().any(|r| r.name == name),
    };
    match permit(&change) {
        Permission::Allowed => {}
        Permission::Nothing => return Err(Error::new(Code::Internal, format!("{name} is in neither index"))),
        Permission::Removed => return Err(policy_error(RULE_INDEX, &file, format!("{name} is published: its entry stays, and its versions are yanked or revoked"))),
        Permission::Silent(id) => {
            let login = [&old, &new].into_iter().flatten().find(|e| e.owner_id == id).map(|e| e.owner.clone()).unwrap_or_default();
            return Err(policy_error(RULE_OWNER, &file, format!("{login} (GitHub id {id}) must open this pull request or approve it as it now stands: {name} is, or would be, theirs")));
        }
    }
    let was = |version: &str| old.as_ref().and_then(|e| e.version(version).cloned());
    let versions = steps
        .into_iter()
        .filter_map(|s| match s {
            Step::Publish { release, .. } if release.name == name => Some(release.version),
            _ => None,
        })
        .filter(|v| was(v).as_ref() != new.as_ref().and_then(|e| e.version(v)))
        .collect();
    Ok(Proposed { name, versions, approved: change.maintainer })
}

/// Does what the plan asks beside publication: gives cans the owners the index names, and yanks,
/// restores and revokes the versions it says, with its reasons. It returns the events added, none
/// when the ledger has it all.
pub fn follow(s: &mut State, index: &Index, now: Time) -> Result<Vec<LedgerEvent>> {
    let mut events = Vec::new();
    for step in s.ledger.plan(index)? {
        match step {
            Step::SetOwner { name, owner } => events.push(set_owner(s, &name, &owner, "the index names another owner", now)?),
            Step::SetState { name, version, state } => {
                let reason = index.version(&name, &version)?.1.reason.clone();
                events.push(set_release(s, &name, &version, state, reason.as_deref().unwrap_or("the index lists it as active again"), now)?);
            }
            Step::Publish { .. } => {}
        }
    }
    Ok(events)
}
