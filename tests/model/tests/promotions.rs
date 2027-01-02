//! rack's decisions about promotion lists (`rack_trust::decide_promotions`, `current`, `waits` and `needs`) against the Lean model they
//! follow (`formal/RackFormal/Promotions.lean`), run through the Rust package lungo generates from it: on 20,000 generated lists, drawn from
//! a random source of fixed seed.

use std::collections::BTreeMap;

use lungo::{List, Nat};
use rack_model::{catalog, platforms, promotions as formal};
use rack_schema::Version;
use rack_trust::{FileFact, PromotionCandidate, PromotionFact, PromotionListing, PromotionReason, Snapshot, Status, ToolchainFact, current, decide_promotions, needs, waits};

mod go_rand;
mod versions;
use go_rand::Pcg;
use versions::model_version;

const TOOLCHAINS: [&str; 3] = ["0.1.0", "0.2.0", "0.10.0"];
const PLATFORMS: [&str; 2] = ["linux-x86_64", "macos-arm64"];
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
        immutable: e.immutable.clone(),
        taken_back: e.taken_back.clone(),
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
        entries: entries(&l.entries),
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

    fn entry(&mut self) -> PromotionFact {
        let toolchain = self.0.pick(&TOOLCHAINS);
        PromotionFact {
            platform: self.0.pick(&PLATFORMS).into(),
            toolchain: toolchain.into(),
            number: Version::of(toolchain),
            rack: Version::of(self.0.pick(&RACKS)),
            immutable: "i".into(),
            taken_back: self.0.pick(&REASONS).map(str::to_string),
        }
    }

    fn listing(&mut self) -> PromotionListing {
        let (number, catalog_sequence) = (1 + self.0.int_n(4) as i64, 1 + self.0.int_n(3) as i64);
        let entries = (0..self.0.int_n(5)).map(|_| self.entry()).collect();
        PromotionListing { number, payload_hash: format!("p{number}"), previous_hash: None, catalog_sequence, catalog_hash: format!("c{catalog_sequence}"), entries }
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
                1 => l.entries[i].immutable = "j".into(),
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
    let (mut taken, mut given, mut waiting, mut reasons) = (0, 0, 0, BTreeMap::new());
    for i in 0..20_000 {
        let prior = g.mostly(5).then(|| g.listing());
        let l = match &prior {
            Some(t) if g.mostly(6) => g.after(t),
            _ => g.listing(),
        };
        let (at, there) = g.at_hand(&l);
        let c = PromotionCandidate { key_matches: g.mostly(15), signature_valid: g.mostly(15), registry_matches: g.mostly(15), listing: l };
        let model_candidate = formal::Candidate { key_matches: c.key_matches, signature_valid: c.signature_valid, registry_matches: c.registry_matches, listing: listing(&c.listing) };
        let want = match formal::decide(prior.as_ref().map(listing), snapshot(&at), files(&there), model_candidate) {
            formal::Verdict::Accept => None,
            formal::Verdict::Reject { reason: r } => Some(reason(&r)),
        };
        let got = decide_promotions(prior.as_ref(), &at, &there, &c);
        assert_eq!(got, want, "case {i}\nprior {prior:?}\ncatalog {at:?}\nfiles {there:?}\ncandidate {c:?}");
        match got {
            None => taken += 1,
            Some(r) => *reasons.entry(format!("{r:?}")).or_insert(0) += 1,
        }

        // What a list promotes is asked whether or not it is taken.
        let all = &c.listing.entries;
        for platform in PLATFORMS {
            for rack in RACKS.map(Version::of) {
                let asked = || (snapshot(&at), files(&there), platform.to_string(), model_version(&rack), entries(all));
                let (s, f, p, r, e) = asked();
                let got = current(&at, &there, platform, &rack, all);
                assert_eq!(got.map(entry), formal::current(s, f, p, r, e), "case {i}: current for {platform} and rack {rack}, catalog {at:?}, files {there:?}, entries {all:?}");
                given += usize::from(got.is_some());
                let (s, f, p, r, e) = asked();
                let got = waits(&at, &there, platform, &rack, all);
                assert_eq!(got.map(entry), formal::waits(s, f, p, r, e), "case {i}: waits for {platform} and rack {rack}, catalog {at:?}, files {there:?}, entries {all:?}");
                waiting += usize::from(got.is_some());
            }
            for toolchain in TOOLCHAINS {
                let want = formal::needs(platform.to_string(), toolchain.to_string(), entries(all));
                assert_eq!(needs(platform, toolchain, all).map(model_version), want, "case {i}: needs of {toolchain} for {platform}, entries {all:?}");
            }
        }
    }
    // The cases must reach every outcome, or they show little.
    assert!(taken > 0 && given > 0 && waiting > 0 && reasons.len() == 12, "taken {taken}, promoted {given}, waiting {waiting}; refused by reason {reasons:?}");
}
