//! Whether a client takes a platform list, and whether a platform's file may be used, as the Lean model
//! states them (`formal/RackFormal/Platforms.lean`), definition by definition and in the same order of
//! checks: [`decide_platforms`] and [`file_use`] are its `decide` and `fileUse`, whose laws
//! `formal/RackFormal/PlatformsLaws.lean` proves. `tests/model` checks the two against each other. A
//! defect is fixed in the model first.

use std::fmt;

use rack_failure::{Code, Error, Result};
use rack_schema::{self as schema, Envelope, PlatformFile, PlatformProof, Platforms};

use crate::decide::{Snapshot, Status, Use, UseVerdict, usable};
use crate::store::{Root, immutable_digest, locked_state, payload_hash, verify_signature};

/// The model's `File`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileFact {
    pub toolchain: String,
    pub platform: String,
    pub immutable: String,
    pub status: Status,
}

/// The model's `Proof`. `report` is the report's digest and URL.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProofFact {
    pub name: String,
    pub version: String,
    pub toolchain: String,
    pub platform: String,
    pub report: String,
}

/// The model's `Listing`: the parts of a platform list the decision reads.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PlatformListing {
    pub sequence: i64,
    pub payload_hash: String,
    pub previous_hash: Option<String>,
    pub catalog_hash: String,
    pub files: Vec<FileFact>,
    pub proofs: Vec<ProofFact>,
}

/// The model's `Candidate`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PlatformCandidate {
    pub key_matches: bool,
    pub signature_valid: bool,
    pub registry_matches: bool,
    pub listing: PlatformListing,
}

/// Why a platform list is refused, as the model's `Reason`, in its order.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum PlatformReason {
    WrongKey,
    BadSignature,
    WrongRegistry,
    OtherCatalog,
    UnlistedToolchain,
    UnlistedRelease,
    Rollback,
    Equivocation,
    BrokenChain,
    FileRemoved,
    FileMutated,
    FileUnrevoked,
    ProofWithdrawn,
}

impl fmt::Display for PlatformReason {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            PlatformReason::WrongKey => "it is not signed with the key this rack trusts",
            PlatformReason::BadSignature => "its signature does not verify",
            PlatformReason::WrongRegistry => "it is for another registry",
            PlatformReason::OtherCatalog => "it was made with another catalog than the one served beside it",
            PlatformReason::UnlistedToolchain => "it has a file of a toolchain that the catalog does not list",
            PlatformReason::UnlistedRelease => "it has a proof of a release that the catalog does not list, or with a file it does not have",
            PlatformReason::Rollback => "its number is lower than the trusted one's (a rollback)",
            PlatformReason::Equivocation => "it has the trusted one's number with another payload (equivocation)",
            PlatformReason::BrokenChain => "it does not chain to the trusted one",
            PlatformReason::FileRemoved => "it drops a toolchain's file that the trusted one has",
            PlatformReason::FileMutated => "it changes an immutable field of a toolchain's file",
            PlatformReason::FileUnrevoked => "it returns a revoked file to use",
            PlatformReason::ProofWithdrawn => "it withdraws a proof that the trusted one has",
        })
    }
}

/// The model's `fileBreak`.
fn file_break(old: &FileFact, news: &[FileFact]) -> Option<PlatformReason> {
    match news.iter().find(|n| n.toolchain == old.toolchain && n.platform == old.platform) {
        None => Some(PlatformReason::FileRemoved),
        Some(n) if n.immutable != old.immutable => Some(PlatformReason::FileMutated),
        Some(n) if old.status == Status::Revoked && n.status != Status::Revoked => Some(PlatformReason::FileUnrevoked),
        Some(_) => None,
    }
}

/// The model's `preservationBreak`.
fn listing_break(old: &PlatformListing, new: &PlatformListing) -> Option<PlatformReason> {
    old.files
        .iter()
        .find_map(|f| file_break(f, &new.files))
        .or_else(|| (!old.proofs.iter().all(|p| new.proofs.contains(p))).then_some(PlatformReason::ProofWithdrawn))
}

/// The model's `decide`: `None` when the list is taken, beside the catalog just accepted and against the
/// newest list taken before, and else the first check that fails.
pub fn decide_platforms(prior: Option<&PlatformListing>, catalog: &Snapshot, c: &PlatformCandidate) -> Option<PlatformReason> {
    let l = &c.listing;
    if !c.key_matches {
        return Some(PlatformReason::WrongKey);
    }
    if !c.signature_valid {
        return Some(PlatformReason::BadSignature);
    }
    if !c.registry_matches {
        return Some(PlatformReason::WrongRegistry);
    }
    if l.sequence != catalog.sequence || l.catalog_hash != catalog.payload_hash {
        return Some(PlatformReason::OtherCatalog);
    }
    if !l.files.iter().all(|f| catalog.toolchains.iter().any(|t| t.id == f.toolchain)) {
        return Some(PlatformReason::UnlistedToolchain);
    }
    let listed = |p: &ProofFact| {
        catalog.cans.iter().any(|r| r.name == p.name && r.version == p.version) && l.files.iter().any(|f| f.toolchain == p.toolchain && f.platform == p.platform)
    };
    if !l.proofs.iter().all(listed) {
        return Some(PlatformReason::UnlistedRelease);
    }
    let t = prior?;
    if l.sequence < t.sequence {
        return Some(PlatformReason::Rollback);
    }
    if l.sequence == t.sequence {
        return (l.payload_hash != t.payload_hash).then_some(PlatformReason::Equivocation);
    }
    if l.sequence == t.sequence + 1 && l.previous_hash.as_deref() != Some(t.payload_hash.as_str()) {
        return Some(PlatformReason::BrokenChain);
    }
    listing_break(t, l)
}

/// The model's `worse`: withdrawn as far as the toolchain is, or the file alone.
pub(crate) fn worse(a: Status, b: Status) -> Status {
    match (a, b) {
        (Status::Revoked, _) | (_, Status::Revoked) => Status::Revoked,
        (Status::Yanked, _) | (_, Status::Yanked) => Status::Yanked,
        (Status::Active, Status::Active) => Status::Active,
    }
}

/// The model's `fileUse`: whether a platform's file of a toolchain may be used, by the catalog's state of
/// the toolchain and the list's of the file.
pub fn file_use(toolchain: Option<Status>, file: Option<Status>, use_: Use) -> UseVerdict {
    match (toolchain, file) {
        (Some(t), Some(f)) => usable(Some(worse(t, f)), use_),
        _ => UseVerdict::RejectUnknown,
    }
}

/// The decision's facts about a file. Its status and notes may change; every other field is immutable.
pub fn file_fact_of(f: &PlatformFile) -> std::result::Result<FileFact, schema::Error> {
    Ok(FileFact { toolchain: f.toolchain.clone(), platform: f.platform.clone(), immutable: immutable_digest(f.value(), &["status", "notes"])?, status: locked_state(f.status) })
}

/// The decision's facts about a proof.
pub fn proof_fact_of(p: &PlatformProof) -> ProofFact {
    ProofFact { name: p.name.clone(), version: p.version.clone(), toolchain: p.toolchain.clone(), platform: p.platform.clone(), report: format!("{} {}", p.report_sha256, p.report_url) }
}

/// The decision's facts about a parsed list.
pub fn listing_of(p: &Platforms, payload: &[u8]) -> std::result::Result<PlatformListing, schema::Error> {
    Ok(PlatformListing {
        sequence: p.sequence,
        payload_hash: payload_hash(payload),
        previous_hash: p.previous_payload_sha256.clone(),
        catalog_hash: p.catalog_payload_sha256.clone(),
        files: p.files.iter().map(file_fact_of).collect::<std::result::Result<_, _>>()?,
        proofs: p.proofs.iter().map(proof_fact_of).collect(),
    })
}

/// Takes a signed platform list as a client does: beside `catalog`, whose facts these are and which was just
/// accepted, and against the newest list taken before.
pub fn accept_platforms(root: &Root, envelope: &[u8], catalog: &Snapshot, prior: Option<&PlatformListing>) -> Result<(Platforms, PlatformListing)> {
    let malformed = |what: &'static str| move |e: schema::Error| Error::wrap(Code::Integrity, e, what);
    let env = Envelope::parse(envelope).map_err(malformed("the platform list's envelope is malformed"))?;
    // Nothing is read of a payload that the registry's key did not sign.
    for (holds, reason) in [(env.key_id == root.key_id(), PlatformReason::WrongKey), (verify_signature(&root.public_key, &env.payload, &env.signature), PlatformReason::BadSignature)] {
        if !holds {
            return Err(refused(reason));
        }
    }
    let p = Platforms::parse(&env.payload).map_err(malformed("the signed platform list is malformed"))?;
    let listing = listing_of(&p, &env.payload).map_err(|e| Error::wrap(Code::Internal, e, "cannot compute the platform list's records"))?;
    let c = PlatformCandidate { key_matches: true, signature_valid: true, registry_matches: p.registry_id == root.registry_id, listing };
    match decide_platforms(prior, catalog, &c) {
        Some(reason) => Err(refused(reason).with("sequence", p.sequence.to_string())),
        None => Ok((p, c.listing)),
    }
}

/// The failure of a refusal: authenticity failures are SIGNATURE, and the rest INTEGRITY.
fn refused(reason: PlatformReason) -> Error {
    let code = match reason {
        PlatformReason::WrongKey | PlatformReason::BadSignature | PlatformReason::WrongRegistry => Code::Signature,
        _ => Code::Integrity,
    };
    Error::new(code, format!("platform list refused: {reason}"))
}
