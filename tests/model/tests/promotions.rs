//! rack's decisions about promotion lists (`rack_publish::step_promotions` for the registry's `apply`, and `rack_trust::decide_promotions`, `current`, `waits`, `place`, `by_number` and `withdrawn`) against
//! the Lean model they follow (`formal/RackFormal/Promotions.lean`), run through the Rust package lungo generates from it: on 20,000 generated
//! lists, drawn from a random source of fixed seed. The model is given fields that the client does not know, which rack leaves out.

use std::collections::{BTreeMap, BTreeSet, HashSet};

use lungo::{List, Nat};
use rack_model::{catalog, platforms, promotions as formal};
use rack_schema::Version;
use rack_trust::{
    ByNumber, Client, FileFact, Place, PromotionCandidate, PromotionFact, PromotionListing, PromotionReason, Snapshot, Status, ToolchainFact, Use, UseVerdict, by_number, current, decide_promotions, place, waits,
    withdrawn,
};

mod go_rand;
mod versions;
use go_rand::Pcg;
use versions::model_version;

const TOOLCHAINS: [&str; 3] = ["0.1.0", "0.2.0", "0.10.0"];
const PLATFORMS: [&str; 3] = ["linux-x86_64", "macos-arm64", "plan9-riscv64"];
const NEEDS: [&str; 2] = ["feathers", "lift"];
const RACKS: [&str; 3] = ["0.5.0", "0.6.0", "0.10.0"];
const REASONS: [Option<&str>; 4] = [None, None, Some("slow"), Some("wrong")];

fn nat(n: i64) -> Nat {
    Nat::from(u64::try_from(n).expect("the model's numbers are naturals"))
}

fn status(s: Status) -> catalog::Status {
    match s {
        Status::Active => catalog::Status::Active,
        Status::Yanked => catalog::Status::Yanked,
        Status::Revoked => catalog::Status::Revoked,
    }
}

fn entry(e: &PromotionFact) -> formal::Entry {
    formal::Entry {
        platform: e.platform.clone(),
        toolchain: e.toolchain.clone(),
        number: model_version(&e.number),
        rack: model_version(&e.rack),
        promoted_at: nat(e.promoted_at),
        needs: names(&e.needs),
        taken_back: e.taken_back.clone(),
        other: unknown(e.promoted_at),
    }
}

fn names(all: &[String]) -> List<String> {
    all.iter().cloned().collect()
}

/// Fields that the client does not know, which are others in each list.
fn unknown(n: i64) -> List<(String, String)> {
    (0..n % 3).map(|i| (format!("wings{i}"), n.to_string())).collect()
}

/// The entry that rack gives for one of the model's, which has the fields too that the client does not know.
fn plain(e: formal::Entry) -> formal::Entry {
    formal::Entry { other: List(vec![]), ..e }
}

fn client(c: &Client) -> formal::Client {
    formal::Client { platform: c.platform.clone(), rack: model_version(&c.rack), understands: names(&c.understands) }
}

fn verdict(v: UseVerdict) -> catalog::UseVerdict {
    match v {
        UseVerdict::Allow => catalog::UseVerdict::Allow,
        UseVerdict::AllowWithWarning => catalog::UseVerdict::AllowWithWarning,
        UseVerdict::RejectYanked => catalog::UseVerdict::RejectYanked,
        UseVerdict::RejectRevoked => catalog::UseVerdict::RejectRevoked,
        UseVerdict::RejectUnknown => catalog::UseVerdict::RejectUnknown,
    }
}

fn entries(all: &[PromotionFact]) -> List<formal::Entry> {
    all.iter().map(entry).collect()
}

fn listing(l: &PromotionListing) -> formal::Listing {
    formal::Listing {
        number: nat(l.number),
        payload_hash: l.payload_hash.clone(),
        previous_hash: l.previous_hash.clone(),
        catalog_sequence: nat(l.catalog_sequence),
        catalog_hash: l.catalog_hash.clone(),
        needs: names(&l.needs),
        entries: entries(&l.entries),
        other: unknown(l.number),
    }
}

fn snapshot(s: &Snapshot) -> catalog::Snapshot {
    let toolchains = s.toolchains.iter().map(|t| catalog::ToolchainRec { id: t.id.clone(), immutable: t.immutable.clone(), status: status(t.status) }).collect();
    catalog::Snapshot { sequence: nat(s.sequence), payload_hash: s.payload_hash.clone(), previous_hash: None, toolchains, cans: List(vec![]) }
}

fn files(all: &[FileFact]) -> List<platforms::File> {
    all.iter().map(|f| platforms::File { toolchain: f.toolchain.clone(), platform: f.platform.clone(), immutable: f.immutable.clone(), status: status(f.status) }).collect()
}

fn reason(r: &formal::Reason) -> PromotionReason {
    match r {
        formal::Reason::WrongKey => PromotionReason::WrongKey,
        formal::Reason::BadSignature => PromotionReason::BadSignature,
        formal::Reason::NeedsNewerRack => PromotionReason::NeedsNewerRack,
        formal::Reason::WrongRegistry => PromotionReason::WrongRegistry,
        formal::Reason::LaterCatalog => PromotionReason::LaterCatalog,
        formal::Reason::OtherCatalog => PromotionReason::OtherCatalog,
        formal::Reason::UnlistedFile => PromotionReason::UnlistedFile,
        formal::Reason::Rollback => PromotionReason::Rollback,
        formal::Reason::Equivocation => PromotionReason::Equivocation,
        formal::Reason::BrokenChain => PromotionReason::BrokenChain,
        formal::Reason::EntryRemoved => PromotionReason::EntryRemoved,
        formal::Reason::EntryChanged => PromotionReason::EntryChanged,
        formal::Reason::EntryRestored => PromotionReason::EntryRestored,
    }
}

struct Gen(Pcg);

impl Gen {
    /// True `n - 1` times of `n`.
    fn mostly(&mut self, n: usize) -> bool {
        self.0.int_n(n) > 0
    }

    fn status(&mut self) -> Status {
        if self.mostly(4) { Status::Active } else { self.0.pick(&[Status::Yanked, Status::Revoked]) }
    }

    /// One of the names that may be needed, once in `n` times.
    fn needs(&mut self, n: usize) -> Vec<String> {
        if self.mostly(n) { vec![] } else { vec![self.0.pick(&NEEDS).into()] }
    }

    fn client(&mut self) -> Client {
        Client { platform: self.0.pick(&PLATFORMS).into(), rack: Version::of(self.0.pick(&RACKS)), understands: NEEDS[self.0.int_n(3)..].iter().map(|n| n.to_string()).collect() }
    }

    fn entry(&mut self) -> PromotionFact {
        let toolchain = self.0.pick(&TOOLCHAINS);
        PromotionFact {
            platform: self.0.pick(&PLATFORMS).into(),
            toolchain: toolchain.into(),
            number: Version::of(toolchain),
            rack: Version::of(self.0.pick(&RACKS)),
            promoted_at: self.0.int_n(7) as i64,
            needs: self.needs(8),
            taken_back: self.0.pick(&REASONS).map(str::to_string),
        }
    }

    fn listing(&mut self) -> PromotionListing {
        let (number, catalog_sequence) = (1 + self.0.int_n(4) as i64, 1 + self.0.int_n(3) as i64);
        let entries = (0..self.0.int_n(5)).map(|_| self.entry()).collect();
        PromotionListing { number, payload_hash: format!("p{number}"), previous_hash: None, catalog_sequence, catalog_hash: format!("c{catalog_sequence}"), needs: self.needs(8), entries }
    }

    /// A list after `t`, with one thing or another of it changed.
    fn after(&mut self, t: &PromotionListing) -> PromotionListing {
        let mut l = t.clone();
        l.number = 1.max(t.number + self.0.int_n(4) as i64 - 1);
        l.payload_hash = if l.number == t.number && !self.mostly(3) { "another".into() } else { format!("p{}", l.number) };
        l.previous_hash = self.mostly(5).then(|| t.payload_hash.clone());
        if self.mostly(3) {
            l.entries.push(self.entry());
        }
        if !l.entries.is_empty() && !self.mostly(3) {
            let i = self.0.int_n(l.entries.len());
            match self.0.int_n(4) {
                0 => drop(l.entries.remove(i)),
                1 if self.mostly(2) => l.entries[i].promoted_at += 1,
                1 => l.entries[i].needs.push("more".into()),
                2 => l.entries.truncate(i),
                _ => l.entries[i].taken_back = self.0.pick(&REASONS).map(str::to_string),
            }
        }
        l
    }

    /// The catalog at hand when a list comes, and its platform list, which now and then lacks a file.
    fn at_hand(&mut self, l: &PromotionListing) -> (Snapshot, Vec<FileFact>) {
        let sequence = 0.max(l.catalog_sequence + self.0.int_n(5) as i64 - 1);
        let payload_hash = if self.mostly(10) { format!("c{sequence}") } else { "another".into() };
        let toolchains = TOOLCHAINS.iter().map(|id| ToolchainFact { id: id.to_string(), immutable: "t".into(), status: self.status() }).collect();
        let mut files = vec![];
        for id in TOOLCHAINS {
            for platform in PLATFORMS {
                if self.mostly(25) {
                    files.push(FileFact { toolchain: id.into(), platform: platform.into(), immutable: "f".into(), status: self.status() });
                }
            }
        }
        (Snapshot { sequence, payload_hash, previous_hash: None, toolchains, cans: vec![] }, files)
    }
}

#[test]
fn model_agrees_on_generated_lists_and_on_what_they_promote() {
    let mut g = Gen(Pcg::new(2, 1));
    let (mut taken, mut reasons, mut places, mut answers) = (0, BTreeMap::new(), HashSet::new(), BTreeSet::new());
    for i in 0..20_000 {
        let prior = g.mostly(5).then(|| g.listing());
        let l = match &prior {
            Some(t) if g.mostly(6) => g.after(t),
            _ => g.listing(),
        };
        let (at, there) = g.at_hand(&l);
        let who = g.client();
        let c = PromotionCandidate { key_matches: g.mostly(15), signature_valid: g.mostly(15), registry_matches: g.mostly(15), listing: l };
        let model_candidate = formal::Candidate { key_matches: c.key_matches, signature_valid: c.signature_valid, registry_matches: c.registry_matches, listing: listing(&c.listing) };
        let want = match formal::decide(prior.as_ref().map(listing), snapshot(&at), files(&there), client(&who), model_candidate) {
            formal::Verdict::Accept => None,
            formal::Verdict::Reject { reason: r } => Some(reason(&r)),
        };
        let got = decide_promotions(prior.as_ref(), &at, &there, &who, &c);
        assert_eq!(got, want, "case {i}\nclient {who:?}\nprior {prior:?}\ncatalog {at:?}\nfiles {there:?}\ncandidate {c:?}");
        match got {
            None => taken += 1,
            Some(r) => *reasons.entry(format!("{r:?}")).or_insert(0) += 1,
        }

        // What a list promotes is asked whether or not it is taken.
        let all = &c.listing.entries;
        let case = || format!("case {i}: {who:?}, catalog {at:?}, files {there:?}, entries {all:?}");
        let bare = |e: &PromotionFact| plain(entry(e));
        let got = current(&at, &there, &who, all);
        assert_eq!(got.map(bare), formal::current(snapshot(&at), files(&there), client(&who), entries(all)).map(plain), "current, {}", case());
        let got = waits(&at, &there, &who, all);
        assert_eq!(got.map(bare), formal::waits(snapshot(&at), files(&there), client(&who), entries(all)).map(plain), "waits, {}", case());
        for toolchain in TOOLCHAINS.into_iter().chain(["0.3.0"]) {
            let got = place(&at, &there, &who, all, toolchain);
            let model = match &got {
                Place::Never => formal::Place::Never,
                Place::Promoted => formal::Place::Promoted,
                Place::Was => formal::Place::Was,
                Place::Waits => formal::Place::Waits,
                Place::TakenBack(reason) => formal::Place::TakenBack { reason: reason.clone() },
            };
            assert_eq!(model, formal::place(snapshot(&at), files(&there), client(&who), entries(all), toolchain.to_string()), "place of {toolchain}, {}", case());
            places.insert(std::mem::discriminant(&got));
            let want = formal::withdrawn(snapshot(&at), files(&there), client(&who), entries(all), toolchain.to_string());
            assert_eq!(withdrawn(&at, &there, &who, all, toolchain), want, "whether {toolchain} gives way, {}", case());
            for (use_, model_use) in [
                (Use::Fresh, catalog::Use::Fresh),
                (Use::Locked(Status::Active), catalog::Use::Locked { locked_state: catalog::Status::Active }),
                (Use::Locked(Status::Yanked), catalog::Use::Locked { locked_state: catalog::Status::Yanked }),
            ] {
                let want = match formal::by_number(snapshot(&at), files(&there), client(&who), entries(all), toolchain.to_string(), model_use) {
                    formal::ByNumber::NeedsNewerRack { entry } => formal::ByNumber::NeedsNewerRack { entry: plain(entry) },
                    listed => listed,
                };
                let got = by_number(&at, &there, &who, all, toolchain, use_);
                let model = match &got {
                    ByNumber::Listed(v) => formal::ByNumber::Listed { verdict: verdict(*v) },
                    ByNumber::NeedsNewerRack(e) => formal::ByNumber::NeedsNewerRack { entry: bare(e) },
                };
                assert_eq!(model, want, "{toolchain} by its number for {use_:?}, {}", case());
                answers.insert(match got {
                    ByNumber::Listed(v) => format!("{v:?}"),
                    ByNumber::NeedsNewerRack(_) => "a newer rack".into(),
                });
            }
        }
    }
    // The cases must reach every outcome, or they show little.
    assert!(taken > 0 && reasons.len() == 13 && places.len() == 5 && answers.len() == 6, "taken {taken}; refused by reason {reasons:?}; {} places; by number {answers:?}", places.len());
}

/// Sequences of promotions and of toolchains taken back, each from what the one before left: what the registry's step leaves, or why it is refused.
#[test]
fn model_agrees_on_the_registrys_step() {
    use rack_publish::{PromotionEvent, PromotionRefusal, step_promotions};
    let mut g = Gen(Pcg::new(3, 2));
    let (mut done, mut refusals) = (0, HashSet::new());
    for i in 0..4_000 {
        let (at, there) = g.at_hand(&PromotionListing { number: 1, payload_hash: String::new(), previous_hash: None, catalog_sequence: 1, catalog_hash: String::new(), needs: vec![], entries: vec![] });
        let mut all: Vec<PromotionFact> = vec![];
        for _ in 0..6 {
            let event = if g.mostly(3) {
                let fresh = g.mostly(6);
                let e = g.entry();
                PromotionEvent::Promote(PromotionFact { taken_back: if fresh { None } else { Some("slow".into()) }, ..e })
            } else {
                PromotionEvent::TakeBack { platform: g.0.pick(&PLATFORMS).into(), toolchain: g.0.pick(&TOOLCHAINS).into(), reason: "wrong".into() }
            };
            let model = match &event {
                PromotionEvent::Promote(e) => formal::Event::Promote { entry: entry(e) },
                PromotionEvent::TakeBack { platform, toolchain, reason } => formal::Event::TakeBack { platform: platform.clone(), toolchain: toolchain.clone(), reason: reason.clone() },
            };
            let want = match formal::apply(snapshot(&at), files(&there), entries(&all), model) {
                formal::Outcome::Ok { entries } => Ok(entries.0.into_iter().map(plain).collect::<Vec<_>>()),
                formal::Outcome::Refused { reason } => Err(match reason {
                    formal::Refusal::TakenBackAlready => PromotionRefusal::TakenBackAlready,
                    formal::Refusal::FileUnusable => PromotionRefusal::FileUnusable,
                    formal::Refusal::NotNewer => PromotionRefusal::NotNewer,
                    formal::Refusal::NotPromoted => PromotionRefusal::NotPromoted,
                    formal::Refusal::NoneBefore => PromotionRefusal::NoneBefore,
                }),
            };
            let got = step_promotions(&at, &there, &all, &event);
            assert_eq!(got.as_ref().map(|all| all.iter().map(|e| plain(entry(e))).collect::<Vec<_>>()).map_err(|why| *why), want, "case {i}: {event:?} after {all:?}, catalog {at:?}, files {there:?}");
            match got {
                Ok(next) => {
                    all = next;
                    done += 1;
                }
                Err(why) => drop(refusals.insert(why)),
            }
        }
    }
    assert!(done > 1000 && refusals.len() == 5, "{done} steps; refused {refusals:?}");
}
