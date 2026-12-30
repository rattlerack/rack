//! The index of cans (specification sections 8.4 and 8.5): the folder of entries that says which
//! cans and versions the registry should have, and what a run does so that it has them. That
//! decision follows formal/RackFormal/Index.lean, definition by definition; a defect is fixed
//! there first.

use std::collections::BTreeMap;
use std::fmt;
use std::fs;
use std::path::Path;

use rack_failure::{Code, Error, Result};
use rack_schema::version::slot;
use rack_schema::{CanRecord, Entry, EntryVersion, LedgerEvent, MAX_ENTRY_BYTES, MAX_MANIFEST_BYTES, Status, Time};

use crate::ledger::{Ledger, Owner};
use crate::policy::{RULE_INDEX, policy_error};
use crate::publication::{set_owner, set_release};
use crate::recipe::{MAX_SCRIPT_BYTES, RECIPE_SUFFIX, Recipe, SCRIPT_SUFFIX};
use crate::state::State;
use crate::tree::read_regular;

/// The folder of the index that holds its entries, one file for each can.
pub const CANS_DIR: &str = "cans";
/// The folder of the index that holds the recipes, `NAME/VERSION.toml`, each with its build script if it has one, `NAME/VERSION.build.rt`.
pub const RECIPES_DIR: &str = "recipes";
const ENTRY_SUFFIX: &str = ".toml";

// --- The model's decisions ----------------------------------------------------------------

/// What a version is made from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IndexSource {
    /// Its repository, folder, commit and archive digest, as one value.
    pub place: String,
    /// The digest of the recipe that packages it, or none when its author does.
    pub recipe: Option<String>,
}

/// A recipe of the index: the version it is for, and its digest.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RecipeFile {
    pub name: String,
    pub version: String,
    pub digest: String,
}

/// A version of a can: where its source is, and its state.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Release {
    pub name: String,
    pub version: String,
    pub source: IndexSource,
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
    Repackaged { name: String, version: String },
    RecipeMissing { name: String, version: String },
    RecipeOther { name: String, version: String },
    RecipeStray { name: String, version: String },
    Restored { name: String, version: String },
}

impl fmt::Display for Refusal {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Refusal::Repeated { name, version } => write!(f, "the index lists {name}@{version} twice"),
            Refusal::Ownerless { name } => write!(f, "the index names no owner of {name}"),
            Refusal::Dropped { name, version } => write!(f, "{name}@{version} is published, and the index no longer lists it: a published version is yanked or revoked, never removed"),
            Refusal::Changed { name, version } => write!(f, "{name}@{version} is published from another source than the index now gives: a published version's repository, folder, commit and sha256 never change"),
            Refusal::Repackaged { name, version } => write!(f, "{name}@{version} is published, and the index now gives it another recipe, one that it had not, or none: a published version's packaging never changes"),
            Refusal::RecipeMissing { name, version } => write!(f, "{name}@{version} names a recipe, and the index has no {}", recipe_file(name, version)),
            Refusal::RecipeOther { name, version } => write!(f, "the sha256 that {name}@{version} gives as its recipe is not that of {}, with the build script beside it if there is one", recipe_file(name, version)),
            Refusal::RecipeStray { name, version } => write!(f, "the index has {}, and lists no {name}@{version} that names a recipe", recipe_file(name, version)),
            Refusal::Restored { name, version } => write!(f, "{name}@{version} is revoked, and the index no longer says so: a revocation is final"),
        }
    }
}

impl Refusal {
    /// The file of the index the refusal is about.
    pub fn file(&self) -> String {
        match self {
            Refusal::RecipeStray { name, version } => recipe_file(name, version),
            Refusal::Ownerless { name }
            | Refusal::Repeated { name, .. }
            | Refusal::Dropped { name, .. }
            | Refusal::Changed { name, .. }
            | Refusal::Repackaged { name, .. }
            | Refusal::RecipeMissing { name, .. }
            | Refusal::RecipeOther { name, .. }
            | Refusal::Restored { name, .. } => entry_file(name),
        }
    }
}

fn entry_file(name: &str) -> String {
    format!("{CANS_DIR}/{name}{ENTRY_SUFFIX}")
}

fn recipe_file(name: &str, version: &str) -> String {
    format!("{RECIPES_DIR}/{name}/{version}{RECIPE_SUFFIX}")
}

fn find<'a>(l: &'a [Release], name: &str, version: &str) -> Option<&'a Release> {
    l.iter().find(|p| p.name == name && p.version == version)
}

fn owner_of<'a>(owners: &'a [Owner], name: &str) -> Option<&'a str> {
    owners.iter().find(|o| o.name == name).map(|o| o.login.as_str())
}

/// What is wrong with the recipe that a version names.
fn named_problem(recipes: &[RecipeFile], w: &Release) -> Option<Refusal> {
    let digest = w.source.recipe.as_ref()?;
    let (name, version) = (w.name.clone(), w.version.clone());
    match recipes.iter().find(|f| f.name == w.name && f.version == w.version) {
        None => Some(Refusal::RecipeMissing { name, version }),
        Some(f) if &f.digest == digest => None,
        Some(_) => Some(Refusal::RecipeOther { name, version }),
    }
}

/// What is wrong with a recipe that the index has.
fn file_problem(index: &[Release], f: &RecipeFile) -> Option<Refusal> {
    let (name, version) = (f.name.clone(), f.version.clone());
    match find(index, &f.name, &f.version).and_then(|w| w.source.recipe.as_ref()) {
        None => Some(Refusal::RecipeStray { name, version }),
        Some(digest) if digest == &f.digest => None,
        Some(_) => Some(Refusal::RecipeOther { name, version }),
    }
}

/// What is wrong between the index's versions and its recipes.
fn recipe_problem(recipes: &[RecipeFile], index: &[Release]) -> Option<Refusal> {
    index.iter().find_map(|w| named_problem(recipes, w)).or_else(|| recipes.iter().find_map(|f| file_problem(index, f)))
}

/// Why the index cannot be followed, if it cannot.
fn problem(recipes: &[RecipeFile], index: &Listing, registry: &Listing) -> Option<Refusal> {
    let id = |p: &Release| (p.name.clone(), p.version.clone());
    if let Some((_, p)) = index.releases.iter().enumerate().find(|(i, p)| index.releases[i + 1..].iter().any(|q| q.name == p.name && slot(&q.version) == slot(&p.version))) {
        let (name, version) = id(p);
        return Some(Refusal::Repeated { name, version });
    }
    if let Some(w) = index.releases.iter().find(|w| owner_of(&index.owners, &w.name).is_none()) {
        return Some(Refusal::Ownerless { name: w.name.clone() });
    }
    if let Some(r) = recipe_problem(recipes, &index.releases) {
        return Some(r);
    }
    registry.releases.iter().find_map(|p| {
        let (name, version) = id(p);
        match find(&index.releases, &p.name, &p.version) {
            None => Some(Refusal::Dropped { name, version }),
            Some(w) if w.source.place != p.source.place => Some(Refusal::Changed { name, version }),
            Some(w) if w.source.recipe != p.source.recipe => Some(Refusal::Repackaged { name, version }),
            Some(w) if p.state == Status::Revoked && w.state != Status::Revoked => Some(Refusal::Restored { name, version }),
            Some(_) => None,
        }
    })
}

/// What a run does so that the registry has what the index says: owners first, since only a can's
/// owner publishes it, then what is withdrawn or restored, and what is new last.
pub fn plan(recipes: &[RecipeFile], index: &Listing, registry: &Listing) -> std::result::Result<Vec<Step>, Refusal> {
    if let Some(r) = problem(recipes, index, registry) {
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
fn source(repository: &str, folder: &str, commit: &str, sha256: &str, recipe: Option<&String>) -> IndexSource {
    IndexSource { place: [repository, folder, commit, sha256].join("\n"), recipe: recipe.cloned() }
}

/// An entry as it was read, and its file's bytes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Indexed {
    pub entry: Entry,
    pub data: Vec<u8>,
}

/// The index's entries, by can, and its recipes, by can and version.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Index {
    pub entries: BTreeMap<String, Indexed>,
    pub recipes: BTreeMap<(String, String), Recipe>,
}

/// What a folder of the index holds, by name; nothing when there is no such folder and it is `optional`.
fn listed(dir: &Path, shown: &str, optional: bool) -> Result<Vec<(String, fs::Metadata)>> {
    let fail = |e| Error::wrap(Code::Io, e, format!("cannot read the index's folder {shown}"));
    let items = match fs::read_dir(dir) {
        Err(e) if optional && e.kind() == std::io::ErrorKind::NotFound => return Ok(vec![]),
        items => items.map_err(fail)?,
    };
    let mut out = Vec::new();
    for item in items {
        let item = item.map_err(fail)?;
        out.push((item.file_name().to_string_lossy().into_owned(), item.metadata().map_err(fail)?));
    }
    out.sort_by(|a, b| a.0.cmp(&b.0));
    Ok(out)
}

/// Reads the index's recipes: a folder for each can that has some, with a file for each version, and its build script beside it.
fn read_recipes(dir: &Path) -> Result<BTreeMap<(String, String), Recipe>> {
    let (mut recipes, mut scripts) = (BTreeMap::new(), BTreeMap::new());
    let top = dir.join(RECIPES_DIR);
    for (name, meta) in listed(&top, RECIPES_DIR, true)? {
        let shown = format!("{RECIPES_DIR}/{name}");
        if !meta.is_dir() {
            return Err(policy_error(RULE_INDEX, &shown, format!("{shown} is not a can's folder: {RECIPES_DIR}/ holds NAME/VERSION{RECIPE_SUFFIX} and NAME/VERSION{SCRIPT_SUFFIX} alone")));
        }
        for (file, meta) in listed(&top.join(&name), &shown, false)? {
            let shown = format!("{shown}/{file}");
            // The script's suffix is no end of the other, nor the other way round.
            let version = |suffix| file.strip_suffix(suffix).filter(|_| meta.is_file());
            let (version, most, into) = match (version(RECIPE_SUFFIX), version(SCRIPT_SUFFIX)) {
                (Some(version), _) => (version, MAX_MANIFEST_BYTES, &mut recipes),
                (None, Some(version)) => (version, MAX_SCRIPT_BYTES, &mut scripts),
                (None, None) => {
                    return Err(policy_error(
                        RULE_INDEX,
                        &shown,
                        format!("{shown} is not a recipe: a can's folder holds one regular file for each version, VERSION{RECIPE_SUFFIX}, and its build script if it has one, VERSION{SCRIPT_SUFFIX}"),
                    ));
                }
            };
            if meta.len() > most as u64 {
                return Err(policy_error(RULE_INDEX, &shown, format!("{shown} has {} bytes, more than {most}", meta.len())));
            }
            into.insert((name.clone(), version.to_string()), read_regular(&top.join(&name).join(&file), meta.len())?);
        }
    }
    let recipes = recipes.into_iter().map(|(of, manifest)| { let script = scripts.remove(&of); (of, Recipe { manifest, script }) }).collect();
    if let Some((name, version)) = scripts.into_keys().next() {
        let shown = format!("{RECIPES_DIR}/{name}/{version}{SCRIPT_SUFFIX}");
        return Err(policy_error(RULE_INDEX, &shown, format!("{shown} is the build script of no recipe: the index has no {}", recipe_file(&name, &version))));
    }
    Ok(recipes)
}

impl Index {
    /// Reads the index whose root is `dir`: every file of its folder of entries, and of its folder of
    /// recipes if it has one. Neither holds anything else.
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
        Ok(Index { entries, recipes: read_recipes(dir)? })
    }

    /// The version of a can, which the index must list.
    pub fn version(&self, name: &str, version: &str) -> Result<(&Indexed, &EntryVersion)> {
        let file = entry_file(name);
        let indexed = self.entries.get(name).ok_or_else(|| policy_error(RULE_INDEX, &file, format!("the index has no can {name}")))?;
        let v = indexed.entry.version(version).ok_or_else(|| policy_error(RULE_INDEX, &file, format!("the index has no version {version} of {name}")))?;
        Ok((indexed, v))
    }

    /// The recipe that packages a version of a can, and its file; none when its author does.
    pub fn recipe(&self, name: &str, v: &EntryVersion) -> Result<Option<(&Recipe, String)>> {
        let Some(digest) = &v.recipe else { return Ok(None) };
        let (name, version, file) = (name.to_string(), v.version.clone(), recipe_file(name, &v.version));
        let refused = |r: Refusal| policy_error(RULE_INDEX, &r.file(), r.to_string());
        match self.recipes.get(&(name.clone(), version.clone())) {
            None => Err(refused(Refusal::RecipeMissing { name, version })),
            Some(recipe) if &recipe.digest() != digest => Err(refused(Refusal::RecipeOther { name, version })),
            Some(recipe) => Ok(Some((recipe, file))),
        }
    }

    /// The recipes as the plan compares them with the versions.
    pub fn recipe_files(&self) -> Vec<RecipeFile> {
        self.recipes.iter().map(|((name, version), recipe)| RecipeFile { name: name.clone(), version: version.clone(), digest: recipe.digest() }).collect()
    }

    pub fn listing(&self) -> Listing {
        let mut l = Listing::default();
        for Indexed { entry: e, .. } in self.entries.values() {
            l.owners.push(Owner { name: e.name.clone(), login: e.owner.clone() });
            l.releases.extend(e.versions.iter().map(|v| Release {
                name: e.name.clone(),
                version: v.version.clone(),
                source: source(&v.repository, &v.folder, &v.commit, &v.sha256, v.recipe.as_ref()),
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
            source: source(&r.source_repo, &r.source_path, &r.source_commit, &r.archive.sha256, self.recipe(&r.name, &r.version)),
            state: r.state,
        };
        Listing { releases: self.releases.iter().map(release).collect(), owners: self.owners.clone() }
    }

    /// What a run does so that this ledger has what the index says.
    pub fn plan(&self, index: &Index) -> Result<Vec<Step>> {
        plan(&index.recipe_files(), &index.listing(), &self.listing()).map_err(|r| policy_error(RULE_INDEX, &r.file(), r.to_string()))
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
