//! The registry's side of the promotion list (section 7.4): the next list, made of the newest signed one with a toolchain promoted or taken back. Each
//! step follows the Lean model's `Rack.Promotions.apply` ([`step_promotions`]), and what it makes is read as every rack reads it before it is
//! given to be signed, so nothing is signed that racks would refuse. The list is signed offline, as the catalog is.

use std::fmt;
use std::path::Path;

use ed25519_dalek::SigningKey;
use rack_failure::{Code, Error, Result};
use rack_schema::{Platforms, Promotion, Promotions, Time, format_time};
use rack_trust::{Client, FileFact, PromotionCandidate, PromotionFact, PromotionListing, Snapshot as Facts, decide_promotions, listing_of, promotion_fact_of, promotion_listing_of, snapshot_of, standing};

use crate::platforms::known_platforms;
use crate::policy::{RULE_TOOLCHAIN, policy_error};
use crate::snapshot::{beside, check_follows, invalid as invalid_as, opened, signed};
use crate::state::{State, create_file};

/// The model's `Event`: a change the maintainer makes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PromotionEvent {
    Promote(PromotionFact),
    /// Take a toolchain back on a platform, so that the one before it is promoted again.
    TakeBack { platform: String, toolchain: String, reason: String },
}

/// The model's `Refusal`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum PromotionRefusal {
    TakenBackAlready,
    FileUnusable,
    NotNewer,
    NotPromoted,
    NoneBefore,
}

impl fmt::Display for PromotionRefusal {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            PromotionRefusal::TakenBackAlready => "a new promotion cannot say that it was taken back",
            PromotionRefusal::FileUnusable => "the signed catalog and its platform list have no active file of the toolchain there",
            PromotionRefusal::NotNewer => "it is not newer than the one that is promoted there",
            PromotionRefusal::NotPromoted => "it is not promoted there, or was taken back",
            PromotionRefusal::NoneBefore => "no toolchain that was promoted there before could take its place",
        })
    }
}

/// The model's `apply`: the entries after an event, or why it is refused.
pub fn step_promotions(s: &Facts, files: &[FileFact], entries: &[PromotionFact], e: &PromotionEvent) -> std::result::Result<Vec<PromotionFact>, PromotionRefusal> {
    match e {
        PromotionEvent::Promote(e) => {
            if e.taken_back.is_some() {
                return Err(PromotionRefusal::TakenBackAlready);
            }
            if standing(s, files, &e.platform, std::slice::from_ref(e)).is_none() {
                return Err(PromotionRefusal::FileUnusable);
            }
            if standing(s, files, &e.platform, entries).is_some_and(|now| e.number <= now.number) {
                return Err(PromotionRefusal::NotNewer);
            }
            Ok(entries.iter().chain([e]).cloned().collect())
        }
        PromotionEvent::TakeBack { platform, toolchain, reason } => {
            let is = |e: &PromotionFact| e.platform == *platform && e.toolchain == *toolchain && e.taken_back.is_none();
            if !entries.iter().any(is) {
                return Err(PromotionRefusal::NotPromoted);
            }
            let left: Vec<PromotionFact> = entries.iter().map(|e| if is(e) { PromotionFact { taken_back: Some(reason.clone()), ..e.clone() } } else { e.clone() }).collect();
            if standing(s, files, platform, &left).is_none() {
                return Err(PromotionRefusal::NoneBefore);
            }
            Ok(left)
        }
    }
}

/// What the next list is to say.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Change<'a> {
    /// The registry's first list: every active toolchain up to this one, in their order, for each platform that has its file.
    First { last: &'a str, rack: &'a str },
    Promote { toolchain: &'a str, platform: &'a str, rack: &'a str },
    TakeBack { toolchain: &'a str, platform: &'a str, reason: &'a str },
}

/// The next list, to be signed, and what is promoted by it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NextPromotions {
    pub number: i64,
    pub payload: Vec<u8>,
    /// Each platform that has one, with its promoted toolchain, whatever rack that needs.
    pub promoted: Vec<(String, String)>,
}

fn invalid(e: rack_schema::Error) -> Error {
    Error::new(Code::InvalidArgument, e.to_string())
}

/// What a list promotes for each platform that it names, by these facts.
fn promoted(s: &Facts, files: &[FileFact], entries: &[PromotionFact]) -> Vec<(String, String)> {
    let mut platforms: Vec<&str> = entries.iter().map(|e| e.platform.as_str()).collect();
    platforms.sort_unstable();
    platforms.dedup();
    platforms.into_iter().filter_map(|p| Some((p.to_string(), standing(s, files, p, entries)?.toolchain.clone()))).collect()
}

/// Decides on a list as a rack does on each platform that the list names, or that this rack knows, by the facts of the catalog and of the files beside
/// it that the list was made with.
fn taken_by(facts: &Facts, files: &[FileFact], listing: &PromotionListing, prior: Option<&PromotionListing>) -> Result<()> {
    let c = PromotionCandidate { key_matches: true, signature_valid: true, registry_matches: true, listing: listing.clone() };
    for platform in listing.entries.iter().map(|e| e.platform.as_str()).chain(known_platforms()) {
        if let Some(reason) = decide_promotions(prior, facts, files, &Client::this(platform), &c) {
            return Err(Error::new(Code::Integrity, format!("a rack on {platform} would refuse it: {reason}")));
        }
    }
    Ok(())
}

/// The same by the signed catalog here that the list names.
pub(crate) fn taken_everywhere(s: &State, listing: &PromotionListing, prior: Option<&PromotionListing>) -> Result<()> {
    let snapshot = usize::try_from(listing.catalog_sequence).ok().and_then(|n| s.snapshots.get(n.checked_sub(1)?));
    let Some((catalog, (_, files))) = snapshot.and_then(|c| Some((c, c.platforms.as_ref()?))) else {
        return Err(Error::new(Code::Integrity, format!("it was made with catalog {}, which is not signed here with a platform list", listing.catalog_sequence)));
    };
    let facts = snapshot_of(&catalog.parsed, &catalog.payload).map_err(|e| Error::wrap(Code::Internal, e, "cannot compute the catalog's facts"))?;
    taken_by(&facts, &files.files, listing, prior)
}

/// Signs a promotion list with the registry's key, after reading it as racks do: made with `catalog` and `platforms`, the signed snapshot that it names
/// and the platform list beside that, and after `previous`, the signed list before it, which only the registry's first has none of. It returns the
/// envelope's bytes.
pub fn sign_promotions(list: &[u8], key: &SigningKey, (catalog, platforms): (&[u8], &[u8]), previous: Option<&[u8]>) -> Result<Vec<u8>> {
    let public = key.verifying_key().to_bytes();
    let (catalog, facts) = beside(&public, catalog)?;
    let platforms = opened(&public, "the platform list", platforms)?;
    let files = Platforms::parse(&platforms).map_err(invalid_as("the platform list is invalid"))?;
    if files.catalog_payload_sha256 != facts.payload_hash {
        return Err(Error::new(Code::InvalidArgument, "the platform list is not that of the catalog"));
    }
    let files = listing_of(&files, &platforms).map_err(|e| Error::wrap(Code::Internal, e, "cannot compute the platform list's facts"))?;
    let p = Promotions::parse(list).map_err(invalid_as("the promotion list is invalid"))?;
    let prior = previous
        .map(|envelope| {
            let before = opened(&public, "the previous promotion list", envelope)?;
            let parsed = Promotions::parse(&before).map_err(invalid_as("the previous promotion list is invalid"))?;
            Ok(promotion_listing_of(&parsed, &before))
        })
        .transpose()?;
    check_follows("the promotion list", p.previous_payload_sha256.is_some(), prior.is_some())?;
    if p.registry_id != catalog.registry_id {
        return Err(Error::new(Code::InvalidArgument, "the promotion list is of another registry than the catalog"));
    }
    if (p.catalog_sequence, &p.catalog_payload_sha256) != (catalog.sequence, &facts.payload_hash) {
        return Err(Error::new(Code::InvalidArgument, format!("the promotion list was made with catalog {}, and catalog {} is given", p.catalog_sequence, catalog.sequence)));
    }
    if prior.as_ref().map_or(1, |l| l.number + 1) != p.number {
        return Err(Error::new(Code::InvalidArgument, format!("the promotion list has number {}, which is not the next", p.number)));
    }
    taken_by(&facts, &files.files, &promotion_listing_of(&p, list), prior.as_ref())?;
    signed(list, key)
}

/// Makes the payload of the next promotion list, by the newest signed catalog and its platform list, and writes it to `out`.
pub fn make_promotions(s: &State, change: &Change, now: Time, out: &Path) -> Result<NextPromotions> {
    let Some((catalog, (_, listing))) = s.latest().and_then(|c| Some((c, c.platforms.as_ref()?))) else {
        return Err(Error::new(Code::InvalidArgument, "the registry has no signed catalog with a platform list yet"));
    };
    let facts = snapshot_of(&catalog.parsed, &catalog.payload).map_err(|e| Error::wrap(Code::Internal, e, "cannot compute the catalog's facts"))?;
    let (files, prior) = (&listing.files, s.promotions.last());
    let refused = |what: String, why: PromotionRefusal| policy_error(RULE_TOOLCHAIN, "", format!("{what}: {why}"));
    let mut promotions = prior.map(|p| p.parsed.promotions.clone()).unwrap_or_default();
    let mut promote = |toolchain: &str, platform: &str, rack: &str| -> Result<()> {
        let e = Promotion::new(platform, toolchain, rack, now).map_err(invalid)?;
        let entries: Vec<PromotionFact> = promotions.iter().map(promotion_fact_of).collect();
        step_promotions(&facts, files, &entries, &PromotionEvent::Promote(promotion_fact_of(&e))).map_err(|why| {
            let now = standing(&facts, files, platform, &entries).map(|now| format!(", {}", now.toolchain)).filter(|_| why == PromotionRefusal::NotNewer);
            policy_error(RULE_TOOLCHAIN, "", format!("toolchain {toolchain} is not promoted for {platform}: {why}{}", now.unwrap_or_default()))
        })?;
        promotions.push(e);
        Ok(())
    };
    match change {
        Change::First { .. } if prior.is_some() => return Err(policy_error(RULE_TOOLCHAIN, "", "the registry has its first promotion list: promote the next toolchain without --first")),
        Change::Promote { .. } | Change::TakeBack { .. } if prior.is_none() => return Err(policy_error(RULE_TOOLCHAIN, "", "the registry has no promotion list yet: `rack registry promote --first` makes it")),
        Change::First { last, rack } => {
            let mut ids: Vec<&str> = facts.toolchains.iter().filter(|t| t.status == rack_trust::Status::Active).map(|t| t.id.as_str()).collect();
            ids.sort_by(|a, b| rack_schema::compare_versions(a, b));
            let end = ids.iter().position(|id| id == last).ok_or_else(|| policy_error(RULE_TOOLCHAIN, "", format!("the signed catalog has no active toolchain {last}")))?;
            for id in &ids[..=end] {
                for f in files.iter().filter(|f| f.toolchain == **id && f.status == rack_trust::Status::Active) {
                    promote(id, &f.platform, rack)?;
                }
            }
        }
        Change::Promote { toolchain, platform, rack } => promote(toolchain, platform, rack)?,
        Change::TakeBack { toolchain, platform, reason } => {
            let entries: Vec<PromotionFact> = promotions.iter().map(promotion_fact_of).collect();
            let event = PromotionEvent::TakeBack { platform: platform.to_string(), toolchain: toolchain.to_string(), reason: reason.to_string() };
            let left = step_promotions(&facts, files, &entries, &event).map_err(|why| refused(format!("toolchain {toolchain} is not taken back for {platform}"), why))?;
            for (p, left) in promotions.iter_mut().zip(&left) {
                if p.taken_back != left.taken_back {
                    *p = p.take_back(reason).map_err(invalid)?;
                }
            }
        }
    }
    if let Some(before) = prior.map(|p| p.parsed.issued_at)
        && now < before
    {
        return Err(Error::new(Code::InvalidArgument, format!("the clock says {}, before the newest promotion list's issue time {}", format_time(now), format_time(before))));
    }
    let list = Promotions {
        needs: prior.map(|p| p.parsed.needs.clone()).unwrap_or_default(),
        registry_id: s.config.registry_id.clone(),
        number: s.promotions.len() as i64 + 1,
        issued_at: now,
        catalog_sequence: catalog.parsed.sequence,
        catalog_payload_sha256: facts.payload_hash.clone(),
        promotions,
        previous_payload_sha256: prior.map(|p| p.listing.payload_hash.clone()),
        others: prior.map(|p| p.parsed.others.clone()).unwrap_or_default(),
    };
    let payload = rack_schema::canonical(&list.value()).map_err(|e| Error::wrap(Code::Internal, e, "cannot encode the promotion list"))?;
    // As whoever reads it will: what racks would refuse is not given to be signed.
    let read = Promotions::parse(&payload).map_err(|e| Error::wrap(Code::Integrity, e, "racks would refuse this promotion list"))?;
    let listing = promotion_listing_of(&read, &payload);
    taken_everywhere(s, &listing, prior.map(|p| &p.listing)).map_err(|e| Error::wrap(Code::Integrity, e, "racks would refuse this promotion list"))?;
    create_file(out, &payload, 0o644)?;
    Ok(NextPromotions { number: list.number, promoted: promoted(&facts, files, &listing.entries), payload })
}

/// What the newest signed list promotes, by the newest signed catalog: each platform that has one, with its toolchain; none before the first list.
pub fn promoted_now(s: &State) -> Result<Vec<(String, String)>> {
    let Some((list, catalog, (_, files))) = s.promotions.last().zip(s.latest()).and_then(|(l, c)| Some((l, c, c.platforms.as_ref()?))) else { return Ok(vec![]) };
    let facts = snapshot_of(&catalog.parsed, &catalog.payload).map_err(|e| Error::wrap(Code::Internal, e, "cannot compute the catalog's facts"))?;
    Ok(promoted(&facts, &files.files, &list.listing.entries))
}
