//! The registry ledger's decision. It follows the Lean model in `formal/RackFormal/Ledger.lean`
//! definition by definition, in the same order of checks: [`step`] is its `apply`, on the same
//! facts the catalog decision reads ([`ToolchainFact`] and [`CanFact`]), and
//! `formal/RackFormal/LedgerLaws.lean` proves its laws. `tests/model` checks the two against each
//! other. A defect is fixed in the model first.

use std::collections::BTreeMap;
use std::fmt;

use rack_failure::{Code, Error, Result};
use rack_schema::version::{names_release, slot};
use rack_schema::{Cans, Change, CanRecord, Need, Payload, PlatformFile, PlatformProof, Platforms, ToolchainRecord, Status as RecordStatus, Time, compare_versions};
use rack_trust::{CanFact, Places, Report, ToolchainFact, Status, file_fact_of, locked_state, can_fact_of, proof_fact_of, split, toolchain_fact_of};

use crate::platforms::{known_platforms, PlatformEvent, PlatformFacts, platform_event_of, step_platforms};
use crate::policy::{policy_error, RULE_CAPACITY, RULE_DEPENDENCY, RULE_DUPLICATE, RULE_NAME, RULE_OWNER, RULE_REVIEW, RULE_TOOLCHAIN, RULE_STATUS};

/// The most can releases a catalog may list (section 7.4).
pub const MAX_RELEASES: usize = rack_schema::MAX_CAN_RELEASES;

/// Why the ledger refuses an event, as the model's `Refusal`, in its order.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Refusal {
    ToolchainExists,
    ToolchainNotActive,
    ToolchainUnknown,
    RevokedIsFinal,
    Unchanged,
    DuplicateVersion,
    Unauthorized,
    ToolchainUnusable,
    DependencyUnusable,
    Capacity,
    ReleaseUnknown,
    RecordMismatch,
    AlreadySupported,
    OwnerUnknown,
    Unreviewed,
}

impl Refusal {
    /// The policy rule a refusal breaks.
    pub fn rule(self) -> &'static str {
        match self {
            Refusal::DuplicateVersion | Refusal::RecordMismatch | Refusal::AlreadySupported => RULE_DUPLICATE,
            Refusal::Unauthorized => RULE_NAME,
            Refusal::ToolchainUnusable | Refusal::ToolchainExists | Refusal::ToolchainNotActive | Refusal::ToolchainUnknown => RULE_TOOLCHAIN,
            Refusal::DependencyUnusable => RULE_DEPENDENCY,
            Refusal::Capacity => RULE_CAPACITY,
            Refusal::Unreviewed => RULE_REVIEW,
            _ => RULE_STATUS,
        }
    }
}

impl fmt::Display for Refusal {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Refusal::ToolchainExists => "the ledger already has a toolchain with this id",
            Refusal::ToolchainNotActive => "a new toolchain record must be active",
            Refusal::ToolchainUnknown => "the ledger has no toolchain with this id",
            Refusal::RevokedIsFinal => "the record is revoked, and a revoked record never changes",
            Refusal::Unchanged => "the record already has this status or owner",
            Refusal::DuplicateVersion => "this version is already published, or one that differs from it only after a + or in the case of letters, and a published version is never replaced",
            Refusal::Unauthorized => "the can belongs to another owner",
            Refusal::ToolchainUnusable => "the toolchain is not an active toolchain of the ledger",
            Refusal::DependencyUnusable => "a dependency's minimum version is not an active release checked against the toolchain",
            Refusal::Capacity => "the catalog would list more than 500 can releases",
            Refusal::ReleaseUnknown => "the ledger has no such release",
            Refusal::RecordMismatch => "the release's immutable fields differ from the published record's",
            Refusal::AlreadySupported => "the release is already checked against this toolchain",
            Refusal::OwnerUnknown => "the ledger has no release of this can, so it has no owner",
            Refusal::Unreviewed => "nobody but its author and the maintainer reviewed it, and this registry asks for a second person's review",
        })
    }
}

/// A refusal is the cause of the policy failure that reports it.
impl std::error::Error for Refusal {}

/// The refusal in an error's chain, if the ledger refused.
pub fn refusal_of(err: &(dyn std::error::Error + 'static)) -> Option<Refusal> {
    let mut next = Some(err);
    while let Some(e) = next {
        if let Some(r) = e.downcast_ref::<Refusal>() {
            return Some(*r);
        }
        next = e.source();
    }
    None
}

/// A can's owner, as the model's (can, login).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Owner {
    pub name: String,
    pub login: String,
}

/// A dependency's minimum version, as the model's (can, version).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Dep {
    pub name: String,
    pub version: String,
}

/// The model's `Ledger`: the facts of each record, and the owners.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Facts {
    /// Whether the registry takes a release that no second person reviewed.
    pub review_optional: bool,
    pub toolchains: Vec<ToolchainFact>,
    pub cans: Vec<CanFact>,
    pub owners: Vec<Owner>,
}

/// The model's `Event`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Event {
    AddToolchain(ToolchainFact),
    SetToolchain { id: String, status: Status },
    Publish { name: String, version: String, immutable: String, reviewed: bool, toolchain: String, report: String, submitter: String, deps: Vec<Dep> },
    Attest { name: String, version: String, immutable: String, toolchain: String, report: String, deps: Vec<Dep> },
    SetRelease { name: String, version: String, status: Status },
    SetOwner { name: String, owner: String },
}

impl Event {
    /// The event's kind, as the model names it.
    pub fn kind(&self) -> &'static str {
        match self {
            Event::AddToolchain(_) => "addToolchain",
            Event::SetToolchain { .. } => "setToolchain",
            Event::Publish { .. } => "publish",
            Event::Attest { .. } => "attest",
            Event::SetRelease { .. } => "setRelease",
            Event::SetOwner { .. } => "setOwner",
        }
    }
}

pub(crate) fn find_toolchain<'a>(f: &'a Facts, id: &str) -> Option<&'a ToolchainFact> {
    f.toolchains.iter().find(|s| s.id == id)
}

pub(crate) fn find_release<'a>(f: &'a Facts, name: &str, version: &str) -> Option<&'a CanFact> {
    f.cans.iter().find(|p| p.name == name && p.version == version)
}

/// The model's taken: whether a can has a release in the place that a version takes.
fn taken(f: &Facts, name: &str, version: &str) -> bool {
    f.cans.iter().any(|p| p.name == name && slot(&p.version) == slot(version))
}

fn owner_of<'a>(f: &'a Facts, name: &str) -> Option<&'a str> {
    f.owners.iter().find(|o| o.name == name).map(|o| o.login.as_str())
}

/// The model's `transition`.
fn transition(old: Status, new: Status) -> Option<Refusal> {
    if old == Status::Revoked {
        Some(Refusal::RevokedIsFinal)
    } else if old == new {
        Some(Refusal::Unchanged)
    } else {
        None
    }
}

fn toolchain_usable(f: &Facts, id: &str) -> bool {
    find_toolchain(f, id).is_some_and(|s| s.status == Status::Active)
}

fn dep_usable(f: &Facts, toolchain: &str, d: &Dep) -> bool {
    let asked = f.cans.iter().find(|p| p.name == d.name && names_release(&d.version, &p.version));
    asked.is_some_and(|r| r.state == Status::Active && r.supported.iter().any(|s| s == toolchain))
}

fn owned_by_other(f: &Facts, name: &str, submitter: &str) -> bool {
    owner_of(f, name).is_some_and(|o| o != submitter)
}

/// The model's `apply`: the facts after an event, or why it is refused.
pub fn step(f: &Facts, e: &Event) -> std::result::Result<Facts, Refusal> {
    match e {
        Event::AddToolchain(toolchain) => {
            if find_toolchain(f, &toolchain.id).is_some() {
                return Err(Refusal::ToolchainExists);
            }
            if toolchain.status != Status::Active {
                return Err(Refusal::ToolchainNotActive);
            }
            let mut n = f.clone();
            n.toolchains.push(toolchain.clone());
            Ok(n)
        }
        Event::SetToolchain { id, status } => {
            let s = find_toolchain(f, id).ok_or(Refusal::ToolchainUnknown)?;
            if let Some(r) = transition(s.status, *status) {
                return Err(r);
            }
            let mut n = f.clone();
            for s in n.toolchains.iter_mut().filter(|s| &s.id == id) {
                s.status = *status;
            }
            Ok(n)
        }
        Event::Publish { name, version, immutable, reviewed, toolchain, report, submitter, deps } => {
            if taken(f, name, version) {
                return Err(Refusal::DuplicateVersion);
            }
            if !(f.review_optional || *reviewed) {
                return Err(Refusal::Unreviewed);
            }
            if owned_by_other(f, name, submitter) {
                return Err(Refusal::Unauthorized);
            }
            if !toolchain_usable(f, toolchain) {
                return Err(Refusal::ToolchainUnusable);
            }
            if !deps.iter().all(|d| dep_usable(f, toolchain, d)) {
                return Err(Refusal::DependencyUnusable);
            }
            if f.cans.len() >= MAX_RELEASES {
                return Err(Refusal::Capacity);
            }
            let mut n = f.clone();
            n.cans.push(CanFact {
                name: name.clone(),
                version: version.clone(),
                immutable: immutable.clone(),
                reviewed: *reviewed,
                state: Status::Active,
                supported: vec![toolchain.clone()],
                reports: vec![Report { toolchain: toolchain.clone(), value: report.clone() }],
            });
            if owner_of(f, name).is_none() {
                n.owners.push(Owner { name: name.clone(), login: submitter.clone() });
            }
            Ok(n)
        }
        Event::Attest { name, version, immutable, toolchain, report, deps } => {
            let r = find_release(f, name, version).ok_or(Refusal::ReleaseUnknown)?;
            if &r.immutable != immutable {
                return Err(Refusal::RecordMismatch);
            }
            if r.state == Status::Revoked {
                return Err(Refusal::RevokedIsFinal);
            }
            if r.supported.iter().any(|s| s == toolchain) {
                return Err(Refusal::AlreadySupported);
            }
            if !toolchain_usable(f, toolchain) {
                return Err(Refusal::ToolchainUnusable);
            }
            if !deps.iter().all(|d| dep_usable(f, toolchain, d)) {
                return Err(Refusal::DependencyUnusable);
            }
            let mut n = f.clone();
            for p in n.cans.iter_mut().filter(|p| &p.name == name && &p.version == version) {
                p.supported.push(toolchain.clone());
                p.reports.push(Report { toolchain: toolchain.clone(), value: report.clone() });
            }
            Ok(n)
        }
        Event::SetRelease { name, version, status } => {
            let r = find_release(f, name, version).ok_or(Refusal::ReleaseUnknown)?;
            if let Some(why) = transition(r.state, *status) {
                return Err(why);
            }
            let mut n = f.clone();
            for p in n.cans.iter_mut().filter(|p| &p.name == name && &p.version == version) {
                p.state = *status;
            }
            Ok(n)
        }
        Event::SetOwner { name, owner } => {
            let o = owner_of(f, name).ok_or(Refusal::OwnerUnknown)?;
            if o == owner {
                return Err(Refusal::Unchanged);
            }
            let mut n = f.clone();
            for o in n.owners.iter_mut().filter(|o| &o.name == name) {
                o.login = owner.clone();
            }
            Ok(n)
        }
    }
}

/// The registry's records, as its events made them, in the order they were added.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Ledger {
    /// Whether the registry takes a release that no second person reviewed, as its configuration
    /// says.
    pub review_optional: bool,
    pub toolchains: Vec<ToolchainRecord>,
    pub releases: Vec<CanRecord>,
    pub owners: Vec<Owner>,
    /// The digest of the recipe of each release, by can and version, that the registry packages. The
    /// catalog's payload does not have it.
    pub recipes: BTreeMap<(String, String), String>,
    /// What the platform list has, which the catalog's payload does not.
    pub files: Vec<PlatformFile>,
    pub proofs: Vec<PlatformProof>,
}

impl Ledger {
    /// The ledger's facts, as the model reads them.
    pub fn facts(&self) -> Result<Facts> {
        let mut f = Facts { review_optional: self.review_optional, owners: self.owners.clone(), ..Facts::default() };
        for r in &self.toolchains {
            f.toolchains.push(toolchain_fact_of(r).map_err(|e| Error::wrap(Code::Internal, e, format!("cannot compute toolchain {}'s facts", r.id)))?);
        }
        for r in &self.releases {
            f.cans.push(can_fact_of(r).map_err(|e| Error::wrap(Code::Internal, e, format!("cannot compute {}@{}'s facts", r.name, r.version)))?);
        }
        Ok(f)
    }

    /// What the platform list's step reads of the ledger.
    pub fn platform_facts(&self) -> Result<PlatformFacts> {
        let files = self.files.iter().map(|f| file_fact_of(f).map_err(|e| Error::wrap(Code::Internal, e, format!("cannot compute the facts of toolchain {} for {}", f.toolchain, f.platform))));
        Ok(PlatformFacts { files: files.collect::<Result<_>>()?, proofs: self.proofs.iter().map(proof_fact_of).collect() })
    }

    /// The ledger after a change of the platform list, which leaves the catalog's records as they are.
    fn apply_platform(&self, facts: &Facts, c: &Change, e: &PlatformEvent) -> Result<Ledger> {
        let after = step_platforms(&known_platforms(), facts, &self.platform_facts()?, e).map_err(|r| Error::wrap(Code::Policy, r, format!("{} refused", describe(c))).with("rule", r.rule()))?;
        let mut n = self.clone();
        match c {
            Change::AddFile(f) => n.files.push(f.clone()),
            Change::SetFile { toolchain, platform, status, reason } => {
                for f in n.files.iter_mut().filter(|f| &f.toolchain == toolchain && &f.platform == platform) {
                    f.status = *status;
                    f.notes = reason.clone();
                }
            }
            Change::Prove(p) => n.proofs.push(p.clone()),
            _ => return Err(Error::new(Code::Internal, format!("{} is no change of the platform list", describe(c)))),
        }
        if n.platform_facts()? != after {
            return Err(Error::new(Code::Internal, format!("the ledger after {} does not have the facts the model gives", describe(c))));
        }
        Ok(n)
    }

    /// The platform list of the ledger, beside the catalog of `sequence` whose payload has the digest
    /// `catalog`: its files by toolchain and platform, and its proofs by release, toolchain and platform.
    pub fn platforms(&self, registry_id: &str, sequence: i64, catalog: String, previous: Option<String>) -> Platforms {
        let mut files = self.files.clone();
        files.sort_by(|a, b| compare_versions(&a.toolchain, &b.toolchain).then_with(|| a.platform.cmp(&b.platform)));
        // It names only releases that the catalog lists: an older rack refuses it otherwise.
        let proofs = self.proofs_of(&self.places().catalog);
        Platforms { registry_id: registry_id.to_string(), sequence, catalog_payload_sha256: catalog, files, proofs, previous_payload_sha256: previous }
    }

    /// Which releases the catalog lists, and which the list of cans beside it.
    pub fn places(&self) -> Places {
        split(&self.releases)
    }

    /// The proofs on platforms of these releases, by release, toolchain and platform.
    fn proofs_of(&self, releases: &[CanRecord]) -> Vec<PlatformProof> {
        let of = |p: &&PlatformProof| releases.iter().any(|r| r.name == p.name && r.version == p.version);
        let mut proofs: Vec<PlatformProof> = self.proofs.iter().filter(of).cloned().collect();
        proofs.sort_by(|a, b| {
            a.name.cmp(&b.name).then_with(|| compare_versions(&a.version, &b.version)).then_with(|| compare_versions(&a.toolchain, &b.toolchain)).then_with(|| a.platform.cmp(&b.platform))
        });
        proofs
    }

    /// The owners of the cans that these releases are of.
    fn owners_of(&self, releases: &[CanRecord]) -> BTreeMap<String, String> {
        self.owners.iter().filter(|o| releases.iter().any(|r| r.name == o.name)).map(|o| (o.name.clone(), o.login.clone())).collect()
    }

    /// The list of cans of the ledger, beside the catalog of `sequence` whose payload has the digest `catalog`.
    pub fn cans(&self, registry_id: &str, sequence: i64, catalog: String, previous: Option<String>) -> Cans {
        let placed = self.places().beside;
        let rack = |r: &CanRecord| placed.iter().find(|(c, _)| c.name == r.name && c.version == r.version).expect("a release of the list").1.clone();
        let cans = in_order(placed.iter().map(|(r, _)| r.clone()).collect());
        Cans {
            needs: cans.iter().map(|r| Need { name: r.name.clone(), version: r.version.clone(), rack: rack(r) }).collect(),
            registry_id: registry_id.to_string(),
            sequence,
            catalog_payload_sha256: catalog,
            owners: self.owners_of(&cans),
            proofs: self.proofs_of(&cans),
            cans,
            previous_payload_sha256: previous,
        }
    }

    /// The catalog with every release, as a client reads it with the list of cans beside it.
    pub fn whole(&self, registry_id: &str, sequence: i64, issued: Time) -> Payload {
        let mut p = self.payload(registry_id, sequence, issued, None);
        p.join(&self.cans(registry_id, sequence, String::new(), None));
        p
    }

    /// The ledger's record of a toolchain.
    pub fn toolchain(&self, id: &str) -> Option<&ToolchainRecord> {
        self.toolchains.iter().find(|r| r.id == id)
    }

    /// The ledger's record of a release.
    pub fn release(&self, name: &str, version: &str) -> Option<&CanRecord> {
        self.releases.iter().find(|r| r.name == name && r.version == version)
    }

    /// The digest of the recipe that a release was packaged by, or none when its author did.
    pub fn recipe(&self, name: &str, version: &str) -> Option<&String> {
        self.recipes.get(&(name.to_string(), version.to_string()))
    }

    /// A can's owner.
    pub fn owner(&self, name: &str) -> Option<&str> {
        self.owners.iter().find(|o| o.name == name).map(|o| o.login.as_str())
    }

    /// Makes a change: asks [`step`] whether the ledger allows it, and if so returns the ledger
    /// after it, which must have exactly the facts [`step`] gave. A refusal is a policy failure
    /// naming its rule, caused by the [`Refusal`].
    pub fn apply(&self, c: &Change) -> Result<Ledger> {
        let facts = self.facts()?;
        if let Some(e) = platform_event_of(c)? {
            return self.apply_platform(&facts, c, &e);
        }
        let e = event_of(c)?;
        let after_facts = match step(&facts, &e) {
            Ok(f) => f,
            Err(r) => return Err(Error::wrap(Code::Policy, r, format!("{} refused", describe(c))).with("rule", r.rule())),
        };
        let mut n = self.clone();
        match c {
            Change::AddToolchain(r) => n.toolchains.push(r.clone()),
            Change::SetToolchain { id, status, reason } => {
                for r in n.toolchains.iter_mut().filter(|r| &r.id == id) {
                    r.status = *status;
                    r.notes = reason.clone();
                }
            }
            Change::Publish { release, review } => {
                n.releases.push(release.clone());
                if let Some(recipe) = &review.recipe {
                    n.recipes.insert((release.name.clone(), release.version.clone()), recipe.clone());
                }
                if n.owner(&release.name).is_none() {
                    n.owners.push(Owner { name: release.name.clone(), login: review.submitter.clone() });
                }
            }
            Change::Attest { release, review } => {
                if review.recipe.as_ref() != self.recipe(&release.name, &release.version) {
                    return Err(policy_error(RULE_REVIEW, "", format!("the review of {}@{} does not name the recipe that it was published by", release.name, release.version)));
                }
                let toolchain = &release.supported_toolchains[0];
                for r in n.releases.iter_mut().filter(|r| r.name == release.name && r.version == release.version) {
                    r.supported_toolchains.push(toolchain.clone());
                    r.proof_report_sha256_by_toolchain.insert(toolchain.clone(), release.proof_report_sha256_by_toolchain.get(toolchain).cloned().unwrap_or_default());
                    r.proof_report_url_by_toolchain.insert(toolchain.clone(), release.proof_report_url_by_toolchain.get(toolchain).cloned().unwrap_or_default());
                }
            }
            Change::SetRelease { name, version, status, reason } => {
                for r in n.releases.iter_mut().filter(|r| &r.name == name && &r.version == version) {
                    r.state = *status;
                    r.reason = if *status == RecordStatus::Active { None } else { Some(reason.clone()) };
                }
            }
            Change::SetOwner { name, owner, .. } => {
                for o in n.owners.iter_mut().filter(|o| &o.name == name) {
                    o.login = owner.clone();
                }
            }
            Change::AddFile(_) | Change::SetFile { .. } | Change::Prove(_) => unreachable!("the platform list's changes have a step of their own"),
        }
        if !facts_equal(&n.facts()?, &after_facts) {
            return Err(Error::new(Code::Internal, format!("the ledger after {} does not have the facts the model gives", describe(c))));
        }
        Ok(n)
    }

    /// The catalog payload of the ledger (section 7.4): its toolchains by numeric id, its releases by
    /// name and numeric version, and its owners.
    pub fn payload(&self, registry_id: &str, sequence: i64, issued: Time, previous: Option<String>) -> Payload {
        let mut toolchains = self.toolchains.clone();
        toolchains.sort_by(|a, b| compare_versions(&a.id, &b.id));
        let releases = in_order(self.places().catalog);
        let owners = self.owners_of(&releases);
        Payload {
            registry_id: registry_id.to_string(),
            sequence,
            issued_at: issued,
            toolchains,
            cans: releases,
            owners,
            previous_payload_sha256: previous,
        }
    }
}

/// Releases by can and version.
fn in_order(mut releases: Vec<CanRecord>) -> Vec<CanRecord> {
    releases.sort_by(|a, b| a.name.cmp(&b.name).then_with(|| compare_versions(&a.version, &b.version)));
    releases
}

fn facts_equal(a: &Facts, b: &Facts) -> bool {
    let norm = |f: &Facts| {
        let mut f = f.clone();
        for p in &mut f.cans {
            p.reports.sort_by(|x, y| x.toolchain.cmp(&y.toolchain));
        }
        f
    };
    norm(a) == norm(b)
}

fn deps_of(m: &BTreeMap<String, String>) -> Vec<Dep> {
    m.iter().map(|(name, version)| Dep { name: name.clone(), version: version.clone() }).collect()
}

/// Checks what the model takes as given of a publication or attestation: a release record that
/// is active, checked against exactly one toolchain with its proof report, and published by the
/// submitter its review names.
fn check_release_change(kind: &str, r: &CanRecord, v: &rack_schema::Review) -> Result<()> {
    if r.state != RecordStatus::Active || r.reason.is_some() {
        return Err(policy_error(RULE_STATUS, "", format!("{}@{} must be {kind} as active, with no reason", r.name, r.version)));
    }
    if r.supported_toolchains.len() != 1 {
        return Err(policy_error(RULE_TOOLCHAIN, "", format!("{}@{} must be {kind} with the one toolchain it was checked against", r.name, r.version)));
    }
    if v.name != r.name || v.version != r.version {
        return Err(policy_error(RULE_REVIEW, "", format!("the review is of {}@{}, not {}@{}", v.name, v.version, r.name, r.version)));
    }
    if r.reviewed != v.reviewer.is_some() {
        let says = |reviewed: bool| if reviewed { "reviewed by a second person" } else { "not reviewed" };
        return Err(policy_error(RULE_REVIEW, "", format!("{}@{}'s record says it is {}, but its review says it is {}", r.name, r.version, says(r.reviewed), says(v.reviewer.is_some()))));
    }
    if r.owner != v.submitter {
        return Err(policy_error(RULE_OWNER, "", format!("{}@{}'s owner is {}, but its submitter is {}", r.name, r.version, r.owner, v.submitter)));
    }
    Ok(())
}

/// The model's event for a change of the catalog.
pub fn event_of(c: &Change) -> Result<Event> {
    Ok(match c {
        Change::AddToolchain(r) => Event::AddToolchain(toolchain_fact_of(r).map_err(|e| Error::wrap(Code::Internal, e, format!("cannot compute toolchain {}'s facts", r.id)))?),
        Change::SetToolchain { id, status, .. } => Event::SetToolchain { id: id.clone(), status: locked_state(*status) },
        Change::Publish { release, review } | Change::Attest { release, review } => {
            check_release_change(c.kind(), release, review)?;
            let f = can_fact_of(release).map_err(|e| Error::wrap(Code::Internal, e, format!("cannot compute {}@{}'s facts", release.name, release.version)))?;
            let toolchain = release.supported_toolchains[0].clone();
            let report = f.reports.iter().find(|r| r.toolchain == toolchain).map(|r| r.value.clone()).unwrap_or_default();
            let (name, version, immutable, deps) = (release.name.clone(), release.version.clone(), f.immutable, deps_of(&release.dependencies));
            if matches!(c, Change::Attest { .. }) {
                Event::Attest { name, version, immutable, toolchain, report, deps }
            } else {
                Event::Publish { name, version, immutable, reviewed: f.reviewed, toolchain, report, submitter: review.submitter.clone(), deps }
            }
        }
        Change::SetRelease { name, version, status, .. } => Event::SetRelease { name: name.clone(), version: version.clone(), status: locked_state(*status) },
        Change::SetOwner { name, owner, .. } => Event::SetOwner { name: name.clone(), owner: owner.clone() },
        Change::AddFile(_) | Change::SetFile { .. } | Change::Prove(_) => return Err(Error::new(Code::Internal, format!("{} is no change of the catalog", describe(c)))),
    })
}

/// Names a change for messages.
pub fn describe(c: &Change) -> String {
    match c {
        Change::AddToolchain(r) => format!("adding toolchain {}", r.id),
        Change::SetToolchain { id, status, .. } => format!("making toolchain {id} {status}"),
        Change::Publish { release, .. } => format!("publishing {}@{}", release.name, release.version),
        Change::Attest { release, .. } => format!("adding toolchain {} to {}@{}", release.supported_toolchains[0], release.name, release.version),
        Change::SetRelease { name, version, status, .. } => format!("making {name}@{version} {status}"),
        Change::SetOwner { name, owner, .. } => format!("giving {name} to {owner}"),
        Change::AddFile(f) => format!("adding toolchain {} for {}", f.toolchain, f.platform),
        Change::SetFile { toolchain, platform, status, .. } => format!("making toolchain {toolchain} for {platform} {status}"),
        Change::Prove(p) => format!("saying that {}@{} is proved with toolchain {} on {}", p.name, p.version, p.toolchain, p.platform),
    }
}
