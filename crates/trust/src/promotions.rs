//! Whether a client takes a promotion list, and which toolchain is promoted for a computer, as the Lean model states them
//! (`formal/RackFormal/Promotions.lean`), definition by definition and in the same order of checks: [`decide_promotions`],
//! [`current`], [`waits`] and [`needs`] are its `decide`, `current`, `waits` and `needs`, whose laws
//! `formal/RackFormal/PromotionsLaws.lean` proves. A defect is fixed in the model first.

use std::fmt;

use rack_failure::{Code, Error, Result};
use rack_schema::version::Version;
use rack_schema::{self as schema, Envelope, Promotion, Promotions};

use crate::decide::{Snapshot, Status, Use, UseVerdict};
use crate::platforms::{FileFact, file_use};
use crate::store::{Root, immutable_digest, payload_hash, verify_signature};

/// The model's `Entry`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PromotionFact {
    pub platform: String,
    pub toolchain: String,
    pub number: Version,
    pub rack: Version,
    pub immutable: String,
    pub taken_back: Option<String>,
}

/// The model's `Listing`: the parts of a promotion list the decision reads.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PromotionListing {
    pub number: i64,
    pub payload_hash: String,
    pub previous_hash: Option<String>,
    pub catalog_sequence: i64,
    pub catalog_hash: String,
    pub entries: Vec<PromotionFact>,
}

/// The model's `Candidate`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PromotionCandidate {
    pub key_matches: bool,
    pub signature_valid: bool,
    pub registry_matches: bool,
    pub listing: PromotionListing,
}

/// Why a promotion list is refused, as the model's `Reason`, in its order.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum PromotionReason {
    WrongKey,
    BadSignature,
    WrongRegistry,
    LaterCatalog,
    OtherCatalog,
    UnlistedFile,
    Rollback,
    Equivocation,
    BrokenChain,
    EntryRemoved,
    EntryChanged,
    EntryRestored,
}

impl fmt::Display for PromotionReason {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            PromotionReason::WrongKey => "it is not signed with the key this rack trusts",
            PromotionReason::BadSignature => "its signature does not verify",
            PromotionReason::WrongRegistry => "it is for another registry",
            PromotionReason::LaterCatalog => "it was made with a later catalog than the one this rack has",
            PromotionReason::OtherCatalog => "it was made with another catalog of the number that this rack has",
            PromotionReason::UnlistedFile => "it names a toolchain that the platform list has no file of for that platform",
            PromotionReason::Rollback => "its number is lower than the trusted one's (a rollback)",
            PromotionReason::Equivocation => "it has the trusted one's number with another payload (equivocation)",
            PromotionReason::BrokenChain => "it does not chain to the trusted one",
            PromotionReason::EntryRemoved => "it drops a promotion that the trusted one has",
            PromotionReason::EntryChanged => "it changes a promotion, or its place, in the trusted one",
            PromotionReason::EntryRestored => "it promotes again what the trusted one took back, or changes the reason",
        })
    }
}

/// The model's `entryBreak`.
fn entry_break(old: &PromotionFact, new: &PromotionFact) -> Option<PromotionReason> {
    if (PromotionFact { taken_back: old.taken_back.clone(), ..new.clone() }) != *old {
        return Some(PromotionReason::EntryChanged);
    }
    (old.taken_back.is_some() && new.taken_back != old.taken_back).then_some(PromotionReason::EntryRestored)
}

/// The model's `keeps`: the first thing that `new` breaks of `old`, whose entries keep their places.
fn keeps(old: &[PromotionFact], new: &[PromotionFact]) -> Option<PromotionReason> {
    old.iter().enumerate().find_map(|(i, o)| match new.get(i) {
        None => Some(PromotionReason::EntryRemoved),
        Some(n) => entry_break(o, n),
    })
}

/// The model's `decide`: `None` when the list is taken, with the catalog and the files of the platform list that were accepted
/// and against the newest list taken before, and else the first check that fails.
pub fn decide_promotions(prior: Option<&PromotionListing>, catalog: &Snapshot, files: &[FileFact], c: &PromotionCandidate) -> Option<PromotionReason> {
    let l = &c.listing;
    if !c.key_matches {
        return Some(PromotionReason::WrongKey);
    }
    if !c.signature_valid {
        return Some(PromotionReason::BadSignature);
    }
    if !c.registry_matches {
        return Some(PromotionReason::WrongRegistry);
    }
    if catalog.sequence < l.catalog_sequence {
        return Some(PromotionReason::LaterCatalog);
    }
    if l.catalog_sequence == catalog.sequence && l.catalog_hash != catalog.payload_hash {
        return Some(PromotionReason::OtherCatalog);
    }
    if !l.entries.iter().all(|e| file_of(files, e).is_some()) {
        return Some(PromotionReason::UnlistedFile);
    }
    let t = prior?;
    if l.number < t.number {
        return Some(PromotionReason::Rollback);
    }
    if l.number == t.number {
        return (l.payload_hash != t.payload_hash).then_some(PromotionReason::Equivocation);
    }
    if l.number == t.number + 1 && l.previous_hash.as_deref() != Some(t.payload_hash.as_str()) {
        return Some(PromotionReason::BrokenChain);
    }
    keeps(&t.entries, &l.entries)
}

/// The file of the platform list that an entry names.
fn file_of<'a>(files: &'a [FileFact], e: &PromotionFact) -> Option<&'a FileFact> {
    files.iter().find(|f| f.toolchain == e.toolchain && f.platform == e.platform)
}

/// The model's `stands`: whether an entry counts for a platform. It was not taken back, and its toolchain may be used afresh there.
pub fn stands(catalog: &Snapshot, files: &[FileFact], platform: &str, e: &PromotionFact) -> bool {
    let toolchain: Option<Status> = catalog.toolchains.iter().find(|t| t.id == e.toolchain).map(|t| t.status);
    e.platform == platform && e.taken_back.is_none() && file_use(toolchain, file_of(files, e).map(|f| f.status), Use::Fresh) == UseVerdict::Allow
}

/// The model's `standing`: the toolchain that is promoted for a platform, whatever rack it asks for.
pub fn standing<'a>(catalog: &Snapshot, files: &[FileFact], platform: &str, entries: &'a [PromotionFact]) -> Option<&'a PromotionFact> {
    entries.iter().rev().find(|e| stands(catalog, files, platform, e))
}

/// The model's `current`: the toolchain that is promoted for a computer with this rack, the last that the rack can use.
pub fn current<'a>(catalog: &Snapshot, files: &[FileFact], platform: &str, rack: &Version, entries: &'a [PromotionFact]) -> Option<&'a PromotionFact> {
    entries.iter().rev().find(|e| stands(catalog, files, platform, e) && e.rack <= *rack)
}

/// The model's `waits`: the promoted toolchain that this rack is too old for, if it is.
pub fn waits<'a>(catalog: &Snapshot, files: &[FileFact], platform: &str, rack: &Version, entries: &'a [PromotionFact]) -> Option<&'a PromotionFact> {
    standing(catalog, files, platform, entries).filter(|e| e.rack > *rack)
}

/// The model's `needs`: the oldest rack that can use a toolchain on a platform, if it was ever promoted there.
pub fn needs<'a>(platform: &str, toolchain: &str, entries: &'a [PromotionFact]) -> Option<&'a Version> {
    entries.iter().rev().find(|e| e.platform == platform && e.toolchain == toolchain).map(|e| &e.rack)
}

/// The decision's facts about an entry. Whether it was taken back may change; every other field is immutable, those too that this rack does
/// not know.
pub fn promotion_fact_of(p: &Promotion) -> std::result::Result<PromotionFact, schema::Error> {
    Ok(PromotionFact {
        platform: p.platform.clone(),
        toolchain: p.toolchain.clone(),
        number: Version::of(&p.toolchain),
        rack: Version::of(&p.rack),
        immutable: immutable_digest(p.value(), &[schema::TAKEN_BACK])?,
        taken_back: p.taken_back.clone(),
    })
}

/// The decision's facts about a parsed list.
pub fn promotion_listing_of(p: &Promotions, payload: &[u8]) -> std::result::Result<PromotionListing, schema::Error> {
    Ok(PromotionListing {
        number: p.number,
        payload_hash: payload_hash(payload),
        previous_hash: p.previous_payload_sha256.clone(),
        catalog_sequence: p.catalog_sequence,
        catalog_hash: p.catalog_payload_sha256.clone(),
        entries: p.promotions.iter().map(promotion_fact_of).collect::<std::result::Result<_, _>>()?,
    })
}

/// A promotion list that this rack trusts, with the facts of the catalog and of the platform list that it was held to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Promoted {
    pub listing: PromotionListing,
    pub(crate) catalog: Snapshot,
    pub(crate) files: Vec<FileFact>,
}

impl Promoted {
    /// The toolchain that is promoted for `platform` and that the rack of version `rack` can use.
    pub fn current(&self, platform: &str, rack: &Version) -> Option<&PromotionFact> {
        current(&self.catalog, &self.files, platform, rack, &self.listing.entries)
    }

    /// The promoted toolchain that the rack of version `rack` is too old for.
    pub fn waits(&self, platform: &str, rack: &Version) -> Option<&PromotionFact> {
        waits(&self.catalog, &self.files, platform, rack, &self.listing.entries)
    }

    /// The oldest rack that can use a toolchain on `platform`, if it was ever promoted there.
    pub fn needs(&self, platform: &str, toolchain: &str) -> Option<&Version> {
        needs(platform, toolchain, &self.listing.entries)
    }

    /// Why a toolchain was taken back on `platform`, where it is promoted there no more.
    pub fn taken_back(&self, platform: &str, toolchain: &str) -> Option<&str> {
        self.listing.entries.iter().rev().find(|e| e.platform == platform && e.toolchain == toolchain)?.taken_back.as_deref()
    }
}

/// Takes a signed promotion list as a client does: with the facts of the catalog and platform list that it has accepted, and against the
/// newest list taken before.
pub fn accept_promotions(root: &Root, envelope: &[u8], catalog: &Snapshot, files: &[FileFact], prior: Option<&PromotionListing>) -> Result<Promoted> {
    let malformed = |what: &'static str| move |e: schema::Error| Error::wrap(Code::Integrity, e, what);
    let env = Envelope::parse(envelope).map_err(malformed("the promotion list's envelope is malformed"))?;
    // Nothing is read of a payload that the registry's key did not sign.
    for (holds, reason) in [(env.key_id == root.key_id(), PromotionReason::WrongKey), (verify_signature(&root.public_key, &env.payload, &env.signature), PromotionReason::BadSignature)] {
        if !holds {
            return Err(refused(reason));
        }
    }
    let p = Promotions::parse(&env.payload).map_err(malformed("the signed promotion list is malformed"))?;
    let listing = promotion_listing_of(&p, &env.payload).map_err(|e| Error::wrap(Code::Internal, e, "cannot compute the promotion list's records"))?;
    let c = PromotionCandidate { key_matches: true, signature_valid: true, registry_matches: p.registry_id == root.registry_id, listing };
    match decide_promotions(prior, catalog, files, &c) {
        Some(reason) => Err(refused(reason).with("number", p.number)),
        None => Ok(Promoted { listing: c.listing, catalog: catalog.clone(), files: files.to_vec() }),
    }
}

/// The failure of a refusal: authenticity failures are SIGNATURE, and the rest INTEGRITY.
fn refused(reason: PromotionReason) -> Error {
    let code = match reason {
        PromotionReason::WrongKey | PromotionReason::BadSignature | PromotionReason::WrongRegistry => Code::Signature,
        _ => Code::Integrity,
    };
    Error::new(code, format!("promotion list refused: {reason}"))
}
