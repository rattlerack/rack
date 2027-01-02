//! Whether a client takes a promotion list, which toolchain is promoted for a computer, and what any other is there, as the Lean model
//! states them (`formal/RackFormal/Promotions.lean`), definition by definition and in the same order of checks: [`decide_promotions`],
//! [`current`], [`waits`], [`place`], [`by_number`] and [`withdrawn`] are its `decide`, `current`, `waits`, `place`, `byNumber` and
//! `withdrawn`, whose laws `formal/RackFormal/PromotionsLaws.lean` proves. A defect is fixed in the model first. The model also has the
//! fields that a client does not know, and proves that they change no answer; here they are left out.

use std::fmt;

use rack_failure::{Code, Error, Result};
use rack_schema::growing::{UNDERSTANDS, not_understood};
use rack_schema::version::Version;
use rack_schema::{self as schema, Envelope, Promotion, Promotions, THIS_RACK};

use crate::decide::{Snapshot, Status, Use, UseVerdict};
use crate::platforms::{FileFact, file_use};
use crate::store::{Root, payload_hash, verify_signature};

/// The model's `Entry`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PromotionFact {
    pub platform: String,
    pub toolchain: String,
    pub number: Version,
    /// The oldest rack that can use it.
    pub rack: Version,
    /// Seconds.
    pub promoted_at: i64,
    /// What a rack has to understand to use it, by name.
    pub needs: Vec<String>,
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
    pub needs: Vec<String>,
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

/// The model's `Client`: who reads a list, a rack on a computer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Client {
    pub platform: String,
    pub rack: Version,
    /// The names that it understands where a list or an entry needs them.
    pub understands: Vec<String>,
}

impl Client {
    /// This rack, on a computer of `platform`.
    pub fn this(platform: &str) -> Client {
        Client { platform: platform.into(), rack: Version::of(THIS_RACK), understands: UNDERSTANDS.iter().map(|n| n.to_string()).collect() }
    }

    /// Why this rack cannot use the toolchain of an entry, if it cannot: what comes after the toolchain's name.
    pub fn lacks(&self, e: &PromotionFact) -> Option<String> {
        let unknown = not_understood(&e.needs, &self.understands);
        let rack = (e.rack > self.rack).then(|| format!("needs rack {} or newer, and this is {}", e.rack, self.rack));
        let names = (!unknown.is_empty()).then(|| format!("needs what this rack does not understand ({})", unknown.join(", ")));
        let why: Vec<String> = [rack, names].into_iter().flatten().collect();
        (!why.is_empty()).then(|| format!("{}: run `rack self update`", why.join(", and ")))
    }

    /// The model's `usableBy`: whether it can use the toolchain of an entry.
    fn can_use(&self, e: &PromotionFact) -> bool {
        e.rack <= self.rack && not_understood(&e.needs, &self.understands).is_empty()
    }
}

/// Why a promotion list is refused, as the model's `Reason`, in its order.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum PromotionReason {
    WrongKey,
    BadSignature,
    NeedsNewerRack,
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
            PromotionReason::NeedsNewerRack => "it needs what this rack does not understand: run `rack self update`",
            PromotionReason::WrongRegistry => "it is for another registry",
            PromotionReason::LaterCatalog => "it was made with a later catalog than the one this rack has",
            PromotionReason::OtherCatalog => "it was made with another catalog of the number that this rack has",
            PromotionReason::UnlistedFile => "it names a toolchain for this computer that the platform list has no file of",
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
pub fn decide_promotions(prior: Option<&PromotionListing>, catalog: &Snapshot, files: &[FileFact], client: &Client, c: &PromotionCandidate) -> Option<PromotionReason> {
    let l = &c.listing;
    if !c.key_matches {
        return Some(PromotionReason::WrongKey);
    }
    if !c.signature_valid {
        return Some(PromotionReason::BadSignature);
    }
    if !not_understood(&l.needs, &client.understands).is_empty() {
        return Some(PromotionReason::NeedsNewerRack);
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
    if !l.entries.iter().all(|e| e.platform != client.platform || file_of(files, &e.toolchain, &e.platform).is_some()) {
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

/// A toolchain's file in the platform list.
fn file_of<'a>(files: &'a [FileFact], toolchain: &str, platform: &str) -> Option<&'a FileFact> {
    files.iter().find(|f| f.toolchain == toolchain && f.platform == platform)
}

/// The model's `fileUse` of its `statusOf` and `fileStatus`: whether a toolchain may be used on a platform.
fn listed(catalog: &Snapshot, files: &[FileFact], toolchain: &str, platform: &str, use_: Use) -> UseVerdict {
    let status: Option<Status> = catalog.toolchains.iter().find(|t| t.id == toolchain).map(|t| t.status);
    file_use(status, file_of(files, toolchain, platform).map(|f| f.status), use_)
}

/// The model's `stands`: whether an entry counts for a platform. It was not taken back, and its toolchain may be used afresh there.
fn stands(catalog: &Snapshot, files: &[FileFact], platform: &str, e: &PromotionFact) -> bool {
    e.platform == platform && e.taken_back.is_none() && listed(catalog, files, &e.toolchain, &e.platform, Use::Fresh) == UseVerdict::Allow
}

/// The model's `standing`: the toolchain that is promoted for a platform, whatever rack it asks for.
pub fn standing<'a>(catalog: &Snapshot, files: &[FileFact], platform: &str, entries: &'a [PromotionFact]) -> Option<&'a PromotionFact> {
    entries.iter().rev().find(|e| stands(catalog, files, platform, e))
}

/// The model's `current`: the toolchain that is promoted for a computer with this rack, the last that the rack can use.
pub fn current<'a>(catalog: &Snapshot, files: &[FileFact], client: &Client, entries: &'a [PromotionFact]) -> Option<&'a PromotionFact> {
    entries.iter().rev().find(|e| stands(catalog, files, &client.platform, e) && client.can_use(e))
}

/// The model's `waits`: the promoted toolchain that this rack cannot use, if it cannot.
pub fn waits<'a>(catalog: &Snapshot, files: &[FileFact], client: &Client, entries: &'a [PromotionFact]) -> Option<&'a PromotionFact> {
    standing(catalog, files, &client.platform, entries).filter(|e| !client.can_use(e))
}

/// The model's `entryOf`: the last promotion of a toolchain on a platform, which alone counts for it.
fn entry_of<'a>(platform: &str, toolchain: &str, entries: &'a [PromotionFact]) -> Option<&'a PromotionFact> {
    entries.iter().rev().find(|e| e.platform == platform && e.toolchain == toolchain)
}

/// The model's `Place`: what a toolchain is for a computer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Place {
    Never,
    /// The one that is promoted.
    Promoted,
    /// It was promoted, and another has its place.
    Was,
    /// It is the one that is promoted, and this rack cannot use it.
    Waits,
    /// It was taken back, for this reason.
    TakenBack(String),
}

/// The model's `place`.
pub fn place(catalog: &Snapshot, files: &[FileFact], client: &Client, entries: &[PromotionFact], toolchain: &str) -> Place {
    let Some(e) = entry_of(&client.platform, toolchain, entries) else { return Place::Never };
    if let Some(reason) = &e.taken_back {
        return Place::TakenBack(reason.clone());
    }
    let is = |e: Option<&PromotionFact>| e.is_some_and(|e| e.toolchain == toolchain);
    if is(current(catalog, files, client, entries)) {
        Place::Promoted
    } else if is(waits(catalog, files, client, entries)) {
        Place::Waits
    } else {
        Place::Was
    }
}

/// The model's `ByNumber`: whether a toolchain that is asked for by its number may be used.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ByNumber<'a> {
    /// As far as the catalog and the platform list let it.
    Listed(UseVerdict),
    /// This rack cannot use it, as its promotion says.
    NeedsNewerRack(&'a PromotionFact),
}

/// The model's `byNumber`. Any toolchain that is published may be asked for, promoted or not; only a promotion says which rack one needs.
pub fn by_number<'a>(catalog: &Snapshot, files: &[FileFact], client: &Client, entries: &'a [PromotionFact], toolchain: &str, use_: Use) -> ByNumber<'a> {
    let verdict = listed(catalog, files, toolchain, &client.platform, use_);
    if matches!(verdict, UseVerdict::Allow | UseVerdict::AllowWithWarning)
        && let Some(e) = entry_of(&client.platform, toolchain, entries).filter(|e| !client.can_use(e))
    {
        return ByNumber::NeedsNewerRack(e);
    }
    ByNumber::Listed(verdict)
}

/// The model's `withdrawn`: whether a toolchain that somebody has as the default gives way to the one that is promoted, be that older.
pub fn withdrawn(catalog: &Snapshot, files: &[FileFact], client: &Client, entries: &[PromotionFact], toolchain: &str) -> bool {
    entry_of(&client.platform, toolchain, entries).is_some_and(|e| e.taken_back.is_some())
        || by_number(catalog, files, client, entries, toolchain, Use::Fresh) != ByNumber::Listed(UseVerdict::Allow)
}

/// The decision's facts about an entry.
pub fn promotion_fact_of(p: &Promotion) -> PromotionFact {
    PromotionFact {
        platform: p.platform.clone(),
        toolchain: p.toolchain.clone(),
        number: Version::of(&p.toolchain),
        rack: Version::of(&p.rack),
        promoted_at: p.promoted_at.unix(),
        needs: p.needs.clone(),
        taken_back: p.taken_back.clone(),
    }
}

/// The decision's facts about a parsed list.
pub fn promotion_listing_of(p: &Promotions, payload: &[u8]) -> PromotionListing {
    PromotionListing {
        number: p.number,
        payload_hash: payload_hash(payload),
        previous_hash: p.previous_payload_sha256.clone(),
        catalog_sequence: p.catalog_sequence,
        catalog_hash: p.catalog_payload_sha256.clone(),
        needs: p.needs.clone(),
        entries: p.promotions.iter().map(promotion_fact_of).collect(),
    }
}

/// A promotion list that this rack trusts, with the facts of the catalog and of the platform list that it was held to, and who reads it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Promoted {
    pub listing: PromotionListing,
    client: Client,
    catalog: Snapshot,
    files: Vec<FileFact>,
}

impl Promoted {
    /// Who reads the list.
    pub fn client(&self) -> &Client {
        &self.client
    }

    /// The toolchain that is promoted for this computer and that this rack can use.
    pub fn current(&self) -> Option<&PromotionFact> {
        current(&self.catalog, &self.files, &self.client, &self.listing.entries)
    }

    /// The promoted toolchain that this rack cannot use.
    pub fn waits(&self) -> Option<&PromotionFact> {
        waits(&self.catalog, &self.files, &self.client, &self.listing.entries)
    }

    /// What a toolchain is for this computer.
    pub fn place(&self, toolchain: &str) -> Place {
        place(&self.catalog, &self.files, &self.client, &self.listing.entries, toolchain)
    }

    /// Whether a toolchain that is asked for by its number may be used.
    pub fn by_number(&self, toolchain: &str, use_: Use) -> ByNumber<'_> {
        by_number(&self.catalog, &self.files, &self.client, &self.listing.entries, toolchain, use_)
    }

    /// Whether a toolchain that somebody has as the default gives way to the one that is promoted.
    pub fn withdrawn(&self, toolchain: &str) -> bool {
        withdrawn(&self.catalog, &self.files, &self.client, &self.listing.entries, toolchain)
    }
}

/// Takes a signed promotion list as `client` does: with the facts of the catalog and platform list that it has accepted, and against the
/// newest list taken before.
pub fn accept_promotions(root: &Root, envelope: &[u8], catalog: &Snapshot, files: &[FileFact], client: &Client, prior: Option<&PromotionListing>) -> Result<Promoted> {
    take_promotions(root, envelope, catalog, files, client, prior).map_err(|r| r.error)
}

/// A refused list: why, where the decision has a name for it, and what to say. One that is malformed has none.
pub(crate) struct Refused {
    pub reason: Option<PromotionReason>,
    pub error: Error,
}

impl Refused {
    fn malformed(what: &'static str) -> impl Fn(schema::Error) -> Refused {
        move |e| Refused { reason: None, error: Error::wrap(Code::Integrity, e, what) }
    }

    /// Authenticity failures are SIGNATURE, and the rest INTEGRITY.
    fn of(reason: PromotionReason, why: impl fmt::Display) -> Refused {
        let code = match reason {
            PromotionReason::WrongKey | PromotionReason::BadSignature | PromotionReason::WrongRegistry => Code::Signature,
            _ => Code::Integrity,
        };
        Refused { reason: Some(reason), error: Error::new(code, format!("promotion list refused: {why}")) }
    }
}

pub(crate) fn take_promotions(root: &Root, envelope: &[u8], catalog: &Snapshot, files: &[FileFact], client: &Client, prior: Option<&PromotionListing>) -> std::result::Result<Promoted, Refused> {
    let env = Envelope::parse(envelope).map_err(Refused::malformed("the promotion list's envelope is malformed"))?;
    // Nothing is read of a payload that the registry's key did not sign.
    for (holds, reason) in [(env.key_id == root.key_id(), PromotionReason::WrongKey), (verify_signature(&root.public_key, &env.payload, &env.signature), PromotionReason::BadSignature)] {
        if !holds {
            return Err(Refused::of(reason, reason));
        }
    }
    let understands: Vec<&str> = client.understands.iter().map(String::as_str).collect();
    let p = Promotions::read(&env.payload, &understands).map_err(|e| match e {
        schema::Error::NeedsNewerRack(_) => Refused::of(PromotionReason::NeedsNewerRack, e),
        e => Refused::malformed("the signed promotion list is malformed")(e),
    })?;
    let c = PromotionCandidate { key_matches: true, signature_valid: true, registry_matches: p.registry_id == root.registry_id, listing: promotion_listing_of(&p, &env.payload) };
    match decide_promotions(prior, catalog, files, client, &c) {
        Some(reason) => {
            let refused = Refused::of(reason, reason);
            Err(Refused { error: refused.error.with("number", p.number), ..refused })
        }
        None => Ok(Promoted { listing: c.listing, client: client.clone(), catalog: catalog.clone(), files: files.to_vec() }),
    }
}
