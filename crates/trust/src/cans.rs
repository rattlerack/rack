//! Which releases the catalog lists and which the list of cans beside it does, and whether a client takes such a list, as
//! the Lean model states them (`formal/RackFormal/Cans.lean`), definition by definition and in the same order of checks:
//! [`split`] and [`decide_cans`] are its `split` and `decide`, whose laws `formal/RackFormal/CansLaws.lean` proves.
//! Its `whole` is [`Payload::join`](rack_schema::Payload::join). `tests/model` checks them against each other. A defect is
//! fixed in the model first.

use std::collections::BTreeMap;
use std::fmt;

use rack_failure::{Code, Error, Result};
use rack_schema::version::{names_release, slot};
use rack_schema::{self as schema, CanRecord, Cans, Envelope, Expr, Need, ReviewPolicy};

use crate::decide::{CanFact, Reason, Snapshot, can_break};
use crate::platforms::{FileFact, ProofFact, proof_fact_of};
use crate::store::{Root, can_fact_of, payload_hash, verify_signature};

/// What the catalog and the list beside it have: the model's `Places`.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Places {
    pub catalog: Vec<CanRecord>,
    /// Each with the oldest rack that can use it.
    pub beside: Vec<(CanRecord, String)>,
}

/// The place of every release, in the order in which they were published. The catalog lists one that a rack that reads
/// the catalog alone can use: it reads each version in the record, which names no kind that came later, the licence is one of the first by itself, and the catalog has each release that it asks for.
/// One in the list needs the newest of the racks that it and the releases that it asks for need.
pub fn split(releases: &[CanRecord]) -> Places {
    let mut p = Places::default();
    for r in releases {
        let first = Expr::parse(&r.license).is_ok_and(|e| e.is_first());
        // A rack from before the list takes three numbers of nine digits at the most, as a toolchain's version is, and refuses a whole
        // catalog for any other.
        let readable = r.kinds.is_empty() && r.dependencies.values().chain([&r.version]).all(|v| schema::check_version_string(v).is_ok());
        let found = |(name, version): (&String, &String)| p.catalog.iter().any(|c| &c.name == name && names_release(version, &c.version));
        if first && readable && r.dependencies.iter().all(found) {
            p.catalog.push(r.clone());
            continue;
        }
        let of = |(name, version): (&String, &String)| p.beside.iter().find(|(c, _)| &c.name == name && names_release(version, &c.version)).map(|(_, rack)| rack.as_str());
        let rack = r.dependencies.iter().filter_map(of).chain([schema::rack_for(r)]).max_by(|a, b| schema::compare_versions(a, b)).expect("its own").to_string();
        p.beside.push((r.clone(), rack));
    }
    p
}

/// The model's `Listing`: the parts of a list of cans that the decision reads.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CansListing {
    pub sequence: i64,
    pub payload_hash: String,
    pub previous_hash: Option<String>,
    pub catalog_hash: String,
    /// Those that this rack reads.
    pub cans: Vec<CanFact>,
    /// What every record says first.
    pub needs: Vec<Need>,
    pub owners: BTreeMap<String, String>,
    pub proofs: Vec<ProofFact>,
}

/// The model's `Candidate`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CansCandidate {
    pub key_matches: bool,
    pub signature_valid: bool,
    pub registry_matches: bool,
    pub review_optional: bool,
    pub listing: CansListing,
}

/// Why a list of cans is refused, as the model's `Reason`, in its order.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum CansReason {
    WrongKey,
    BadSignature,
    WrongRegistry,
    OtherCatalog,
    Unreviewed,
    ListedTwice,
    OtherOwner,
    UnlistedToolchain,
    UnlistedRelease,
    Rollback,
    Equivocation,
    BrokenChain,
    CanBroken(Reason),
    NeedChanged,
    ProofWithdrawn,
}

impl fmt::Display for CansReason {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            CansReason::WrongKey => "it is not signed with the key this rack trusts",
            CansReason::BadSignature => "its signature does not verify",
            CansReason::WrongRegistry => "it is for another registry",
            CansReason::OtherCatalog => "it was made with another catalog than the one served beside it",
            CansReason::Unreviewed => "it has a release that no second person reviewed, which this rack's trust root asks for",
            CansReason::ListedTwice => "it has a release that the catalog lists too",
            CansReason::OtherOwner => "it gives a can another owner than the catalog does",
            CansReason::UnlistedToolchain => "it has a release checked with a toolchain that the catalog does not list",
            CansReason::UnlistedRelease => "it has a proof of a release that it does not list, or with a toolchain's file that the platform list does not have",
            CansReason::Rollback => "its number is lower than the trusted one's (a rollback)",
            CansReason::Equivocation => "it has the trusted one's number with another payload (equivocation)",
            CansReason::BrokenChain => "it does not chain to the trusted one",
            CansReason::CanBroken(why) => return write!(f, "{why}"),
            CansReason::NeedChanged => "it lacks a release that the trusted one has, or says that it needs another rack than it did",
            CansReason::ProofWithdrawn => "it withdraws a proof that the trusted one has",
        })
    }
}

/// The model's `decide`: `None` when the list is taken, beside the catalog and the platform list just accepted and against
/// the newest list taken before, and else the first check that fails. `owners` are the catalog's, `files` the platform list's.
pub fn decide_cans(prior: Option<&CansListing>, catalog: &Snapshot, owners: &BTreeMap<String, String>, files: &[FileFact], c: &CansCandidate) -> Option<CansReason> {
    let l = &c.listing;
    if !c.key_matches {
        return Some(CansReason::WrongKey);
    }
    if !c.signature_valid {
        return Some(CansReason::BadSignature);
    }
    if !c.registry_matches {
        return Some(CansReason::WrongRegistry);
    }
    if l.sequence != catalog.sequence || l.catalog_hash != catalog.payload_hash {
        return Some(CansReason::OtherCatalog);
    }
    if !(c.review_optional || l.cans.iter().all(|r| r.reviewed)) {
        return Some(CansReason::Unreviewed);
    }
    if l.needs.iter().any(|r| catalog.cans.iter().any(|o| r.name == o.name && slot(&r.version) == slot(&o.version))) {
        return Some(CansReason::ListedTwice);
    }
    if l.owners.iter().any(|(name, login)| owners.get(name).is_some_and(|o| o != login)) {
        return Some(CansReason::OtherOwner);
    }
    if !l.cans.iter().all(|r| r.supported.iter().all(|id| catalog.toolchains.iter().any(|t| &t.id == id))) {
        return Some(CansReason::UnlistedToolchain);
    }
    let listed = |p: &ProofFact| l.cans.iter().any(|r| r.name == p.name && r.version == p.version) && files.iter().any(|f| f.toolchain == p.toolchain && f.platform == p.platform);
    if !l.proofs.iter().all(listed) {
        return Some(CansReason::UnlistedRelease);
    }
    let t = prior?;
    if l.sequence < t.sequence {
        return Some(CansReason::Rollback);
    }
    if l.sequence == t.sequence {
        return (l.payload_hash != t.payload_hash).then_some(CansReason::Equivocation);
    }
    if l.sequence == t.sequence + 1 && l.previous_hash.as_deref() != Some(t.payload_hash.as_str()) {
        return Some(CansReason::BrokenChain);
    }
    let broken = t.cans.iter().find_map(|r| can_break(r, &l.cans)).map(CansReason::CanBroken);
    let broken = broken.or_else(|| (!t.needs.iter().all(|n| l.needs.contains(n))).then_some(CansReason::NeedChanged));
    broken.or_else(|| (!t.proofs.iter().all(|p| l.proofs.contains(p))).then_some(CansReason::ProofWithdrawn))
}

/// The decision's facts about a parsed list.
pub fn cans_listing_of(p: &Cans, payload: &[u8]) -> std::result::Result<CansListing, schema::Error> {
    Ok(CansListing {
        sequence: p.sequence,
        payload_hash: payload_hash(payload),
        previous_hash: p.previous_payload_sha256.clone(),
        catalog_hash: p.catalog_payload_sha256.clone(),
        cans: p.cans.iter().map(can_fact_of).collect::<std::result::Result<_, _>>()?,
        needs: p.needs.clone(),
        owners: p.owners.clone(),
        proofs: p.proofs.iter().map(proof_fact_of).collect(),
    })
}

/// Opens a signed list of cans: nothing is read of a payload that the registry's key did not sign.
fn open(root: &Root, envelope: &[u8]) -> Result<(Cans, CansCandidate)> {
    let malformed = |what: &'static str| move |e: schema::Error| Error::wrap(Code::Integrity, e, what);
    let env = Envelope::parse(envelope).map_err(malformed("the envelope of the list of cans is malformed"))?;
    for (holds, reason) in [(env.key_id == root.key_id(), CansReason::WrongKey), (verify_signature(&root.public_key, &env.payload, &env.signature), CansReason::BadSignature)] {
        if !holds {
            return Err(refused(reason));
        }
    }
    let p = Cans::parse(&env.payload).map_err(malformed("the signed list of cans is malformed"))?;
    let listing = cans_listing_of(&p, &env.payload).map_err(|e| Error::wrap(Code::Internal, e, "cannot compute the records of the list of cans"))?;
    let c = CansCandidate { key_matches: true, signature_valid: true, registry_matches: p.registry_id == root.registry_id, review_optional: root.review == ReviewPolicy::Optional, listing };
    Ok((p, c))
}

/// Takes a signed list of cans as a client does: beside `catalog`, whose facts these are, and the platform list, whose
/// `files` these are, both just accepted, and against the newest list taken before.
pub fn accept_cans(root: &Root, envelope: &[u8], catalog: &Snapshot, owners: &BTreeMap<String, String>, files: &[FileFact], prior: Option<&CansListing>) -> Result<(Cans, CansListing)> {
    let (p, c) = open(root, envelope)?;
    match decide_cans(prior, catalog, owners, files, &c) {
        Some(reason) => Err(refused(reason).with("sequence", p.sequence)),
        None => Ok((p, c.listing)),
    }
}

/// Reads the signed list that stood beside an earlier catalog, which a lock names by its payload's digest: it has to be that
/// very catalog's. The states of what it has are the latest list's to say, and its archives are the lock's.
pub(crate) fn cans_beside(root: &Root, envelope: &[u8], sequence: i64, catalog_payload_sha256: &str) -> Result<Cans> {
    let (p, c) = open(root, envelope)?;
    if !c.registry_matches {
        return Err(refused(CansReason::WrongRegistry));
    }
    if p.sequence != sequence || p.catalog_payload_sha256 != catalog_payload_sha256 {
        return Err(refused(CansReason::OtherCatalog).with("sequence", sequence));
    }
    Ok(p)
}

/// The failure of a refusal: authenticity failures are SIGNATURE, and the rest INTEGRITY.
fn refused(reason: CansReason) -> Error {
    let code = match reason {
        CansReason::WrongKey | CansReason::BadSignature | CansReason::WrongRegistry => Code::Signature,
        _ => Code::Integrity,
    };
    Error::new(code, format!("list of cans refused: {reason}"))
}
