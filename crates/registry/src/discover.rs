//! Discovery: every release that is read to resolve a graph, and of each can the largest version asked for. It follows the Lean model
//! (formal/RackFormal/Selection.lean, `walk`).

use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::fmt;

use rack_failure::{Code, Error, Result};
use rack_schema::version::bare;
use rack_schema::{CanRecord, Payload, Status, Version, compare_versions};
use rack_trust::{Catalog, Use, locked_state};

use crate::{Release, key, major};

/// Names the project's own manifest as a requester.
pub const ROOT_REQUESTER: &str = "rack.toml";

/// The bound on the releases one resolution may read: every release a catalog may hold
/// (section 7.4).
pub const MAX_DISCOVERED: usize = rack_schema::MAX_CAN_RELEASES;

/// One member of a workspace, as a resolution reads it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RootMember {
    /// Its rack.toml, which names it as a requester.
    pub file: String,
    pub version: String,
    /// Its direct minimums, of members and cans alike.
    pub dependencies: BTreeMap<String, String>,
}

/// What a resolution starts from: a project's direct minimums, or a workspace's members, by name.
/// A member stands for its name throughout the graph: whoever asks for it gets its folder.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Roots {
    /// A project by itself, which no can may need.
    Project { name: String, direct: BTreeMap<String, String> },
    Members(BTreeMap<String, RootMember>),
}

impl Roots {
    pub fn project(name: &str, direct: BTreeMap<String, String>) -> Roots {
        Roots::Project { name: name.into(), direct }
    }

    pub fn requests(&self) -> VecDeque<Request> {
        let of = |by: &str, direct: &BTreeMap<String, String>| direct.iter().map(|(n, v)| Request { name: n.clone(), version: v.clone(), by: by.into() }).collect::<Vec<_>>();
        match self {
            Roots::Project { direct, .. } => of(ROOT_REQUESTER, direct).into(),
            Roots::Members(members) => members.values().flat_map(|m| of(&m.file, &m.dependencies)).collect(),
        }
    }

    pub fn member(&self, name: &str) -> Option<&RootMember> {
        match self {
            Roots::Project { .. } => None,
            Roots::Members(members) => members.get(name),
        }
    }
}

/// One minimum version that a manifest or a release asks for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Request {
    pub name: String,
    pub version: String,
    /// Who asks: [`ROOT_REQUESTER`], a member's rack.toml or a release's name@version.
    pub by: String,
}

impl fmt::Display for Request {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{} by {}", key(&self.name, &self.version), self.by)
    }
}

/// Every release that Bzlmod reads while it resolves a graph: each requested minimum, and
/// transitively the minimums each of those asks for. [`crate::select`] takes the cans to lock among
/// them.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Discovery {
    /// The requested releases by name@version.
    pub releases: BTreeMap<String, CanRecord>,
    /// Every request for a can, sorted.
    pub requests: Vec<Request>,
}

/// What a discovery is for, which decides which states a requested release may have.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    /// Every requested release must be active in the latest catalog and checked with the
    /// project's toolchain (sections 8.2 and 8.3).
    ForNewLock,
    /// The releases are read from the locked snapshot, and none may be revoked in the latest
    /// catalog; a yanked one stays usable, as it was active when locked (F15, S03).
    ForFrozenLock,
    /// The releases that a published program is built from: those that its least versions give, as when it was
    /// published. None may be revoked, and one that was yanked since is used, as from a lock.
    ForProgram,
}

/// What a discovery reads: the snapshot the releases come from and the latest catalog whose
/// states apply. For a new lock both are the latest catalog.
#[derive(Debug, Clone, Copy)]
pub struct Catalogs<'a> {
    pub snapshot: &'a Payload,
    pub latest: &'a Catalog,
}

/// Walks the requests from the roots' direct minimums for toolchain `toolchain_id`. It fails with
/// RESOLUTION when a requested release does not exist, was not checked with the toolchain, or asks for
/// another major version of a can than another request does; with YANKED or REVOKED when
/// its state does not allow the use.
pub fn discover(c: Catalogs, toolchain_id: &str, roots: &Roots, mode: Mode) -> Result<Discovery> {
    walk_or(&c.snapshot.cans, roots, Some(&|r: &CanRecord, by: &str| check_use(c, r, toolchain_id, mode, by)), &|req| c.latest.needs_later_rack(&req.name, Some(&req.version)))
}

/// A requested release's check.
pub type Check<'a> = &'a dyn Fn(&CanRecord, &str) -> Result<()>;

/// Walks the requests from the roots' direct minimums over the releases given, as [`discover`] does,
/// applying `check` to each requested release; a release the list lacks, two majors of a
/// can, or a pre-release that the graph has to take and that one of those who ask for the can does not,
/// fail with RESOLUTION. A request is noted in the version of the release that it names, build metadata and all. A caller with releases from elsewhere than a catalog, such as
/// a maintainer's reviewed records, applies its own policy in `check`.
pub fn walk(releases: &[CanRecord], roots: &Roots, check: Option<Check>) -> Result<Discovery> {
    walk_or(releases, roots, check, &|_| None)
}

/// The same, where `lacking` says more of a release that is not among those given.
fn walk_or(releases: &[CanRecord], roots: &Roots, check: Option<Check>, lacking: &dyn Fn(&Request) -> Option<Error>) -> Result<Discovery> {
    let index: BTreeMap<String, &CanRecord> = releases.iter().map(|r| (key(&r.name, bare(&r.version)), r)).collect();
    let mut d = Discovery::default();
    let mut queue = roots.requests();
    let mut majors: BTreeMap<String, Request> = BTreeMap::new();
    while let Some(mut req) = queue.pop_front() {
        let named = index.get(&key(&req.name, bare(&req.version)));
        if let Some(r) = named.filter(|_| roots.member(&req.name).is_none()) {
            req.version = r.version.clone();
        }
        let k = key(&req.name, &req.version);
        if let Some(m) = roots.member(&req.name) {
            if !Version::of(&m.version).gives(&Version::of(&req.version)) {
                return Err(Error::new(Code::Resolution, format!("{} asks for {k}, and {} is {}: a graph has one {}, the workspace's", req.by, m.file, m.version, req.name)).with("can", &k));
            }
            continue;
        }
        if let Roots::Project { name, .. } = roots
            && *name == req.name {
                return Err(Error::new(Code::Resolution, format!("{} asks for {k}, and {name} is the project itself: no can that it uses may need it", req.by)).with("can", &k));
            }
        d.requests.push(req.clone());
        match majors.get(&req.name) {
            None => {
                majors.insert(req.name.clone(), req.clone());
            }
            Some(first) if major(&first.version) != major(&req.version) => {
                return Err(Error::new(
                    Code::Resolution,
                    format!(
                        "{} asks for {} and {} asks for {k}: a graph holds one major version of a can",
                        first.by,
                        key(&first.name, &first.version),
                        req.by
                    ),
                )
                .with("can", &req.name));
            }
            Some(_) => {}
        }
        if d.releases.contains_key(&k) {
            continue;
        }
        let Some(r) = named else {
            return Err(match lacking(&req) {
                Some(e) => Error::new(e.code, format!("{} asks for {k}, and {e}", req.by)).with("can", &k),
                None => Error::new(Code::Resolution, format!("{} asks for {k}, which the catalog does not list", req.by)).with("can", &k),
            });
        };
        if let Some(check) = check {
            check(r, &req.by)?;
        }
        if d.releases.len() == MAX_DISCOVERED {
            return Err(Error::new(Code::Resolution, format!("the graph reads more than {MAX_DISCOVERED} releases")));
        }
        d.releases.insert(k.clone(), (*r).clone());
        for (name, version) in &r.dependencies {
            queue.push_back(Request { name: name.clone(), version: version.clone(), by: k.clone() });
        }
    }
    let mut looked_at = BTreeSet::new();
    for name in d.requests.iter().map(|r| &r.name).filter(|name| looked_at.insert(*name)) {
        if let Some((by, not)) = unmet_of(&d.requests, name) {
            return Err(Error::new(
                Code::Resolution,
                format!(
                    "{} asks for {}, a pre-release, and {} asks for {}, which takes a release: a graph holds one version of a can, and a pre-release is taken only for a request that names one of the same three numbers",
                    by.by,
                    key(name, &by.version),
                    not.by,
                    key(name, &not.version)
                ),
            )
            .with("can", name));
        }
    }
    d.requests.sort_by(|a, b| a.name.cmp(&b.name).then_with(|| compare_versions(&a.version, &b.version)).then_with(|| a.by.cmp(&b.by)));
    Ok(d)
}

/// Go's %v of a list of strings: `[a b c]`.
fn go_list(items: &[String]) -> String {
    format!("[{}]", items.join(" "))
}

/// Applies the use policy to a requested release.
fn check_use(c: Catalogs, r: &CanRecord, toolchain_id: &str, mode: Mode, by: &str) -> Result<()> {
    let k = key(&r.name, &r.version);
    let use_ = match mode {
        Mode::ForNewLock => Use::Fresh,
        Mode::ForFrozenLock => Use::Locked(locked_state(r.state)),
        // Each was active when the program was published: the registry takes none otherwise.
        Mode::ForProgram => Use::Locked(rack_trust::Status::Active),
    };
    c.latest.use_can(&r.name, &r.version, use_).map_err(|e| e.with("requestedBy", by))?;
    if !r.supported_toolchains.iter().any(|id| id == toolchain_id) {
        return Err(Error::new(
            Code::Resolution,
            format!("{by} asks for {k}, which was not checked with toolchain {toolchain_id} (it supports {})", go_list(&r.supported_toolchains)),
        )
        .with("can", &k)
        .with("toolchain", toolchain_id));
    }
    Ok(())
}

impl Discovery {
    /// The releases a resolution's registry holds: every discovered release, with the yanked
    /// state the latest catalog gives it.
    pub fn exposed(&self, latest: &Catalog) -> Vec<Release> {
        let state: BTreeMap<String, Status> = latest.parsed.cans.iter().map(|r| (key(&r.name, &r.version), r.state)).collect();
        self.releases.iter().map(|(k, r)| Release { record: r.clone(), yanked: state.get(k) == Some(&Status::Yanked) }).collect()
    }

    /// For each can, the largest version requested: what MVS selects (section 8.3).
    pub fn wanted(&self) -> BTreeMap<String, String> {
        wanted_of(&self.requests)
    }
}

/// The Lean model's unmet (formal/RackFormal/Project.lean) for a can: the first request that the version selected for it does not
/// give, after a request for the version that is selected.
pub fn unmet_of<'a>(requests: &'a [Request], name: &str) -> Option<(&'a Request, &'a Request)> {
    let of_can = || requests.iter().filter(|r| r.name == name);
    let greatest = of_can().max_by(|a, b| compare_versions(&a.version, &b.version))?;
    let selected = Version::of(&greatest.version);
    of_can().find(|r| !selected.gives(&Version::of(&r.version))).map(|r| (greatest, r))
}

/// The Lean model's wanted (formal/RackFormal/Project.lean) for every can requested: the
/// largest version requested for it.
pub fn wanted_of(requests: &[Request]) -> BTreeMap<String, String> {
    let mut out: BTreeMap<String, String> = BTreeMap::new();
    for r in requests {
        match out.get(&r.name) {
            Some(v) if compare_versions(&r.version, v) != std::cmp::Ordering::Greater => {}
            _ => {
                out.insert(r.name.clone(), r.version.clone());
            }
        }
    }
    out
}
