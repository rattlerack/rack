//! The acceptance decision and the use policy, as the Lean model states them
//! (`formal/RackFormal/Catalog.lean`), definition by definition and in the same order of
//! checks: [`decide`], [`step`] and [`usable`] are its `decide`, `step` and `usable`, whose
//! laws `formal/RackFormal/CatalogLaws.lean` proves. `tests/model` checks the two against each
//! other. A defect is fixed in the model first.

use std::fmt;

/// A record's state in the catalog, as the model's `Status`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Status {
    Active,
    Yanked,
    Revoked,
}

/// The model's `ToolchainRec`: a toolchain's id, the digest of its immutable fields, and its status.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ToolchainFact {
    pub id: String,
    pub immutable: String,
    pub status: Status,
}

/// One proof report of a release: its toolchain, and its digest and URL.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Report {
    pub toolchain: String,
    pub value: String,
}

/// The model's `CanRec`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CanFact {
    pub name: String,
    pub version: String,
    pub immutable: String,
    pub reviewed: bool,
    pub state: Status,
    pub supported: Vec<String>,
    pub reports: Vec<Report>,
}

/// The model's `Snapshot`: the parts of a payload the decision reads.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Snapshot {
    pub sequence: i64,
    pub payload_hash: String,
    pub previous_hash: Option<String>,
    pub toolchains: Vec<ToolchainFact>,
    pub cans: Vec<CanFact>,
}

/// The model's `Candidate`: facts about a fetched envelope. Times are seconds since 1970.
/// `review_optional` is the trust root's word, never the catalog's.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Candidate {
    pub key_matches: bool,
    pub signature_valid: bool,
    pub registry_matches: bool,
    pub review_optional: bool,
    pub issued_at: i64,
    pub snapshot: Snapshot,
}

/// Why a candidate is refused, as the model's `Reason`, in its order.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Reason {
    WrongKey,
    BadSignature,
    WrongRegistry,
    IssuedInFuture,
    Unreviewed,
    Rollback,
    Equivocation,
    BrokenChain,
    ToolchainRemoved,
    ToolchainMutated,
    ToolchainUnrevoked,
    CanRemoved,
    CanMutated,
    CanUnrevoked,
    SupportWithdrawn,
}

impl Reason {
    /// Every reason, in the model's order.
    pub const ALL: [Reason; 15] = [
        Reason::WrongKey,
        Reason::BadSignature,
        Reason::WrongRegistry,
        Reason::IssuedInFuture,
        Reason::Unreviewed,
        Reason::Rollback,
        Reason::Equivocation,
        Reason::BrokenChain,
        Reason::ToolchainRemoved,
        Reason::ToolchainMutated,
        Reason::ToolchainUnrevoked,
        Reason::CanRemoved,
        Reason::CanMutated,
        Reason::CanUnrevoked,
        Reason::SupportWithdrawn,
    ];
}

impl fmt::Display for Reason {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Reason::WrongKey => "the catalog is not signed with the key this rack trusts",
            Reason::BadSignature => "the catalog's signature does not verify",
            Reason::WrongRegistry => "the catalog is for another registry",
            Reason::IssuedInFuture => "the catalog was issued more than five minutes in the future",
            Reason::Unreviewed => "the catalog lists a can release that nobody but its author and the maintainer reviewed, which its registry never does",
            Reason::Rollback => "the catalog's sequence is lower than the trusted one (a rollback)",
            Reason::Equivocation => "the catalog has the trusted sequence with another payload (equivocation)",
            Reason::BrokenChain => "the catalog does not chain to the trusted payload",
            Reason::ToolchainRemoved => "the catalog drops a toolchain record that the trusted one has",
            Reason::ToolchainMutated => "the catalog changes an immutable field of a toolchain record",
            Reason::ToolchainUnrevoked => "the catalog returns a revoked toolchain to use",
            Reason::CanRemoved => "the catalog drops a can release that the trusted one has",
            Reason::CanMutated => "the catalog changes an immutable field of a can release",
            Reason::CanUnrevoked => "the catalog returns a revoked can release to use",
            Reason::SupportWithdrawn => "the catalog withdraws a supported toolchain or proof report of a release",
        })
    }
}

/// The decision on a candidate: accepted, or refused for a reason.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Verdict {
    Accept,
    Reject(Reason),
}

/// How far in the future a catalog's issue time may be: five minutes, in seconds.
pub const FUTURE_SKEW: i64 = 300;

/// How long after its issue a catalog is old: ninety days, in seconds.
pub const OLD_AFTER: i64 = 90 * 24 * 60 * 60;

/// The model's `old`: whether a catalog issued at `issued_at` is old at `now`, which its user is
/// told. It decides nothing.
pub fn old(issued_at: i64, now: i64) -> bool {
    now > issued_at + OLD_AFTER
}

/// The model's `firstReason`.
fn first_reason(reasons: impl IntoIterator<Item = Option<Reason>>) -> Option<Reason> {
    reasons.into_iter().flatten().next()
}

/// The model's `toolchainBreak`.
fn toolchain_break(old: &ToolchainFact, news: &[ToolchainFact]) -> Option<Reason> {
    match news.iter().find(|n| n.id == old.id) {
        None => Some(Reason::ToolchainRemoved),
        Some(n) if n.immutable != old.immutable => Some(Reason::ToolchainMutated),
        Some(n) if old.status == Status::Revoked && n.status != Status::Revoked => Some(Reason::ToolchainUnrevoked),
        Some(_) => None,
    }
}

/// The model's `canBreak`.
pub(crate) fn can_break(old: &CanFact, news: &[CanFact]) -> Option<Reason> {
    let Some(n) = news.iter().find(|n| n.name == old.name && n.version == old.version) else {
        return Some(Reason::CanRemoved);
    };
    if n.immutable != old.immutable {
        return Some(Reason::CanMutated);
    }
    if old.state == Status::Revoked && n.state != Status::Revoked {
        return Some(Reason::CanUnrevoked);
    }
    if !old.supported.iter().all(|s| n.supported.contains(s)) || !old.reports.iter().all(|r| n.reports.contains(r)) {
        return Some(Reason::SupportWithdrawn);
    }
    None
}

/// The model's `preservationBreak`.
pub fn preservation_break(old: &Snapshot, new: &Snapshot) -> Option<Reason> {
    first_reason(old.toolchains.iter().map(|o| toolchain_break(o, &new.toolchains)).chain(old.cans.iter().map(|o| can_break(o, &new.cans))))
}

/// The model's `reviewHolds`.
fn review_holds(c: &Candidate) -> bool {
    c.review_optional || c.snapshot.cans.iter().all(|r| r.reviewed)
}

/// The model's `decide`: acceptance against the highest trusted snapshot, if any. Checks run
/// in this order; the first that fails is the reason.
pub fn decide(prior: Option<&Snapshot>, c: &Candidate, now: i64) -> Verdict {
    if !c.key_matches {
        return Verdict::Reject(Reason::WrongKey);
    }
    if !c.signature_valid {
        return Verdict::Reject(Reason::BadSignature);
    }
    if !c.registry_matches {
        return Verdict::Reject(Reason::WrongRegistry);
    }
    if c.issued_at > now + FUTURE_SKEW {
        return Verdict::Reject(Reason::IssuedInFuture);
    }
    if !review_holds(c) {
        return Verdict::Reject(Reason::Unreviewed);
    }
    let Some(t) = prior else {
        return Verdict::Accept;
    };
    let s = &c.snapshot;
    if s.sequence < t.sequence {
        return Verdict::Reject(Reason::Rollback);
    }
    if s.sequence == t.sequence {
        return if s.payload_hash == t.payload_hash { Verdict::Accept } else { Verdict::Reject(Reason::Equivocation) };
    }
    if s.sequence == t.sequence + 1 && s.previous_hash.as_deref() != Some(t.payload_hash.as_str()) {
        return Verdict::Reject(Reason::BrokenChain);
    }
    match preservation_break(t, s) {
        Some(r) => Verdict::Reject(r),
        None => Verdict::Accept,
    }
}

/// The model's `step`: the trusted snapshot after a decision.
pub fn step(prior: Option<&Snapshot>, c: &Candidate, now: i64) -> Option<Snapshot> {
    match decide(prior, c, now) {
        Verdict::Accept => Some(c.snapshot.clone()),
        Verdict::Reject(_) => prior.cloned(),
    }
}

/// How a record is to be used, as the model's `Use`: for a new lock or install, or from a lock
/// made when the record had a state.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Use {
    Fresh,
    Locked(Status),
}

/// Whether a record may be used, as the model's `UseVerdict`, in its order.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UseVerdict {
    Allow,
    AllowWithWarning,
    RejectYanked,
    RejectRevoked,
    RejectUnknown,
}

/// The model's `usable`: a revoked record is never used; a yanked one only from a lock made
/// while it was active, with a warning; an unknown one never. `current` is the record's state
/// in the latest catalog, `None` when the catalog does not list it.
pub fn usable(current: Option<Status>, use_: Use) -> UseVerdict {
    match (current, use_) {
        (None, _) => UseVerdict::RejectUnknown,
        (Some(Status::Revoked), _) => UseVerdict::RejectRevoked,
        (Some(Status::Active), _) => UseVerdict::Allow,
        (Some(Status::Yanked), Use::Locked(Status::Active)) => UseVerdict::AllowWithWarning,
        (Some(Status::Yanked), _) => UseVerdict::RejectYanked,
    }
}
