//! The index of cans (specification sections 8.4 and 8.5): the folder of entries that says which
//! cans and versions the registry should have, and what a run does so that it has them. That
//! decision follows formal/RackFormal/Index.lean, definition by definition; a defect is fixed
//! there first.

use std::collections::BTreeMap;
use std::fmt;
use std::fs;
use std::path::Path;

use rack_failure::{Code, Error, Result};
use rack_schema::{CanRecord, Entry, EntryVersion, LedgerEvent, MAX_ENTRY_BYTES, Status, Time};

use crate::ledger::{Ledger, Owner};
use crate::policy::{RULE_INDEX, policy_error};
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
        let fail = |e| Error::wrap(Code::Io, e, format!("--index {} is no index of cans: cannot read its folder {CANS_DIR}", dir.display()));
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
