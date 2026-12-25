//! rack's decisions about platform lists (`rack_trust::decide_platforms` and `file_use`, `rack_publish::step_platforms`)
//! against the Lean model they follow (`formal/RackFormal/Platforms.lean`), run through the Rust package lungo
//! generates from it: on 20,000 generated lists, on every state of a toolchain and its file, and on 2,000 random
//! sequences of 30 events, drawn from a random source of fixed seed.

use std::collections::BTreeMap;

use lungo::{List, Nat};
use rack_model::{catalog, ledger, platforms as formal};
use rack_publish::{Facts, PlatformEvent, PlatformFacts, PlatformRefusal, step_platforms};
use rack_trust::{CanFact, FileFact, PlatformCandidate, PlatformListing, PlatformReason, ProofFact, Snapshot, Status, ToolchainFact, Use, UseVerdict, decide_platforms, file_use};

mod go_rand;
use go_rand::Pcg;

const TOOLCHAINS: [&str; 3] = ["0.1.0", "0.2.0", "9.9.9"];
const PLATFORMS: [&str; 3] = ["linux-x86_64", "macos-arm64", "plan9-riscv64"];
const NAMES: [&str; 3] = ["left", "base", "gone"];
const STATUSES: [Status; 3] = [Status::Active, Status::Yanked, Status::Revoked];
/// The platforms that the registry of these tests publishes for: not the last.
const KNOWN: [&str; 2] = ["linux-x86_64", "macos-arm64"];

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

fn file(f: &FileFact) -> formal::File {
    formal::File { toolchain: f.toolchain.clone(), platform: f.platform.clone(), immutable: f.immutable.clone(), status: status(f.status) }
}

fn proof(p: &ProofFact) -> formal::Proof {
    formal::Proof { name: p.name.clone(), version: p.version.clone(), toolchain: p.toolchain.clone(), platform: p.platform.clone(), report: p.report.clone() }
}

fn listing(l: &PlatformListing) -> formal::Listing {
    formal::Listing {
        sequence: nat(l.sequence),
        payload_hash: l.payload_hash.clone(),
        previous_hash: l.previous_hash.clone(),
        catalog_hash: l.catalog_hash.clone(),
        files: l.files.iter().map(file).collect(),
        proofs: l.proofs.iter().map(proof).collect(),
    }
}

fn toolchains(all: &[ToolchainFact]) -> List<catalog::ToolchainRec> {
    all.iter().map(|t| catalog::ToolchainRec { id: t.id.clone(), immutable: t.immutable.clone(), status: status(t.status) }).collect()
}

fn cans(all: &[CanFact]) -> List<catalog::CanRec> {
    all.iter()
        .map(|c| catalog::CanRec {
            name: c.name.clone(),
            version: c.version.clone(),
            immutable: c.immutable.clone(),
            reviewed: c.reviewed,
            state: status(c.state),
            supported: List(c.supported.clone()),
            reports: List(vec![]),
        })
        .collect()
}

fn reason(r: &formal::Reason) -> PlatformReason {
    match r {
        formal::Reason::WrongKey => PlatformReason::WrongKey,
        formal::Reason::BadSignature => PlatformReason::BadSignature,
        formal::Reason::WrongRegistry => PlatformReason::WrongRegistry,
        formal::Reason::OtherCatalog => PlatformReason::OtherCatalog,
        formal::Reason::UnlistedToolchain => PlatformReason::UnlistedToolchain,
        formal::Reason::UnlistedRelease => PlatformReason::UnlistedRelease,
        formal::Reason::Rollback => PlatformReason::Rollback,
        formal::Reason::Equivocation => PlatformReason::Equivocation,
        formal::Reason::BrokenChain => PlatformReason::BrokenChain,
        formal::Reason::FileRemoved => PlatformReason::FileRemoved,
        formal::Reason::FileMutated => PlatformReason::FileMutated,
        formal::Reason::FileUnrevoked => PlatformReason::FileUnrevoked,
        formal::Reason::ProofWithdrawn => PlatformReason::ProofWithdrawn,
    }
}

fn refusal(r: &formal::Refusal) -> PlatformRefusal {
    match r {
        formal::Refusal::PlatformUnknown => PlatformRefusal::PlatformUnknown,
        formal::Refusal::ToolchainUnknown => PlatformRefusal::ToolchainUnknown,
        formal::Refusal::FileExists => PlatformRefusal::FileExists,
        formal::Refusal::FileNotActive => PlatformRefusal::FileNotActive,
        formal::Refusal::FileUnknown => PlatformRefusal::FileUnknown,
        formal::Refusal::RevokedIsFinal => PlatformRefusal::RevokedIsFinal,
        formal::Refusal::Unchanged => PlatformRefusal::Unchanged,
        formal::Refusal::ReleaseUnknown => PlatformRefusal::ReleaseUnknown,
        formal::Refusal::ReleaseRevoked => PlatformRefusal::ReleaseRevoked,
        formal::Refusal::FileUnusable => PlatformRefusal::FileUnusable,
        formal::Refusal::AlreadyProved => PlatformRefusal::AlreadyProved,
    }
}

struct Gen(Pcg);

impl Gen {
    /// True `n - 1` times of `n`.
    fn mostly(&mut self, n: usize) -> bool {
        self.0.int_n(n) > 0
    }

    fn pick(&mut self, from: &[&str]) -> String {
        self.0.pick(from).to_string()
    }

    fn status(&mut self) -> Status {
        if self.mostly(3) { Status::Active } else { self.0.pick(&STATUSES) }
    }

    fn file(&mut self) -> FileFact {
        // The last toolchain is in no catalog, and few files are its.
        let toolchain = if self.mostly(20) { self.pick(&TOOLCHAINS[..2]) } else { TOOLCHAINS[2].into() };
        FileFact { toolchain, platform: self.pick(&PLATFORMS), immutable: "i".into(), status: self.status() }
    }

    fn proof(&mut self) -> ProofFact {
        let name = if self.mostly(20) { self.pick(&NAMES[..2]) } else { NAMES[2].into() };
        ProofFact { name, version: "1.0.0".into(), toolchain: self.pick(&TOOLCHAINS[..2]), platform: self.pick(&PLATFORMS), report: self.pick(&["r", "s"]) }
    }

    fn listing(&mut self, sequence: i64) -> PlatformListing {
        let files: Vec<FileFact> = (0..self.0.int_n(4)).map(|_| self.file()).collect();
        // Most proofs are of a file that is there.
        let proofs = (0..self.0.int_n(3))
            .map(|_| {
                let mut p = self.proof();
                if self.mostly(8) && !files.is_empty() {
                    let f = &files[self.0.int_n(files.len())];
                    (p.toolchain, p.platform) = (f.toolchain.clone(), f.platform.clone());
                }
                p
            })
            .collect();
        PlatformListing { sequence, payload_hash: format!("l{sequence}"), previous_hash: None, catalog_hash: format!("c{sequence}"), files, proofs }
    }

    /// A list after `t`, with one thing or another of it changed.
    fn after(&mut self, t: &PlatformListing) -> PlatformListing {
        let mut l = t.clone();
        l.sequence = 0.max(t.sequence + self.0.int_n(4) as i64 - 1);
        (l.payload_hash, l.catalog_hash) = (format!("l{}", l.sequence), format!("c{}", l.sequence));
        if l.sequence == t.sequence && !self.mostly(3) {
            l.payload_hash = "another".into();
        }
        l.previous_hash = self.mostly(5).then(|| t.payload_hash.clone());
        if !self.mostly(3) {
            l.files.push(self.file());
        }
        if !l.files.is_empty() && !self.mostly(3) {
            let i = self.0.int_n(l.files.len());
            match self.0.int_n(3) {
                0 => drop(l.files.remove(i)),
                1 => l.files[i].immutable = "j".into(),
                _ => l.files[i].status = self.status(),
            }
        }
        if !l.proofs.is_empty() && !self.mostly(6) {
            l.proofs.remove(0);
        }
        l
    }
}

fn catalog_of(sequence: i64) -> Snapshot {
    let toolchain = |id: &str| ToolchainFact { id: id.into(), immutable: "t".into(), status: Status::Active };
    let can = |name: &str| CanFact { name: name.into(), version: "1.0.0".into(), immutable: "c".into(), reviewed: true, state: Status::Active, supported: vec!["0.1.0".into()], reports: vec![] };
    Snapshot { sequence, payload_hash: format!("c{sequence}"), previous_hash: None, toolchains: TOOLCHAINS[..2].iter().map(|t| toolchain(t)).collect(), cans: NAMES[..2].iter().map(|n| can(n)).collect() }
}

#[test]
fn model_agrees_on_generated_lists() {
    let mut g = Gen(Pcg::new(25, 12));
    let (mut taken, mut reasons) = (0, BTreeMap::new());
    for i in 0..20_000 {
        let prior = g.mostly(5).then(|| g.listing(5));
        let l = match &prior {
            Some(t) if g.mostly(6) => g.after(t),
            _ => g.listing(5),
        };
        let beside = catalog_of(if g.mostly(12) { l.sequence } else { l.sequence + 1 });
        let c = PlatformCandidate { key_matches: g.mostly(15), signature_valid: g.mostly(15), registry_matches: g.mostly(15), listing: l };
        let got = decide_platforms(prior.as_ref(), &beside, &c);
        let model_catalog = catalog::Snapshot {
            sequence: nat(beside.sequence),
            payload_hash: beside.payload_hash.clone(),
            previous_hash: None,
            toolchains: toolchains(&beside.toolchains),
            cans: cans(&beside.cans),
        };
        let model_candidate = formal::Candidate { key_matches: c.key_matches, signature_valid: c.signature_valid, registry_matches: c.registry_matches, listing: listing(&c.listing) };
        let want = match formal::decide(prior.as_ref().map(listing), model_catalog, model_candidate) {
            formal::Verdict::Accept => None,
            formal::Verdict::Reject { reason: r } => Some(reason(&r)),
        };
        assert_eq!(got, want, "case {i}\nprior {prior:?}\ncandidate {c:?}");
        match got {
            None => taken += 1,
            Some(r) => *reasons.entry(format!("{r:?}")).or_insert(0) += 1,
        }
    }
    // The cases must reach every outcome, or they show little.
    assert!(taken > 0 && reasons.len() == 13, "taken {taken}; refused by reason {reasons:?}");
}

#[test]
fn model_agrees_on_the_use_of_a_file() {
    let states = [None, Some(Status::Active), Some(Status::Yanked), Some(Status::Revoked)];
    for t in states {
        for f in states {
            for use_ in [Use::Fresh, Use::Locked(Status::Active), Use::Locked(Status::Yanked), Use::Locked(Status::Revoked)] {
                let model_use = match use_ {
                    Use::Fresh => catalog::Use::Fresh,
                    Use::Locked(s) => catalog::Use::Locked { locked_state: status(s) },
                };
                let want = match formal::file_use(t.map(status), f.map(status), model_use) {
                    catalog::UseVerdict::Allow => UseVerdict::Allow,
                    catalog::UseVerdict::AllowWithWarning => UseVerdict::AllowWithWarning,
                    catalog::UseVerdict::RejectYanked => UseVerdict::RejectYanked,
                    catalog::UseVerdict::RejectRevoked => UseVerdict::RejectRevoked,
                    catalog::UseVerdict::RejectUnknown => UseVerdict::RejectUnknown,
                };
                assert_eq!(file_use(t, f, use_), want, "toolchain {t:?}, file {f:?}, use {use_:?}");
            }
        }
    }
}

#[test]
fn model_agrees_on_random_sequences_of_events() {
    let mut g = Gen(Pcg::new(12, 25));
    let mut refusals = BTreeMap::new();
    for i in 0..2_000 {
        let mut c = catalog_of(1);
        for t in &mut c.toolchains {
            t.status = g.status();
        }
        for can in &mut c.cans {
            can.state = g.status();
        }
        let l = Facts { toolchains: c.toolchains, cans: c.cans, ..Facts::default() };
        let model_ledger = ledger::Ledger { review_optional: false, toolchains: toolchains(&l.toolchains), cans: cans(&l.cans), owners: List(vec![]) };
        let mut r = PlatformFacts::default();
        for _ in 0..30 {
            let e = match g.0.int_n(3) {
                0 => PlatformEvent::AddFile(g.file()),
                1 => { let f = g.file(); PlatformEvent::SetFile { toolchain: f.toolchain, platform: f.platform, status: g.0.pick(&STATUSES) } }
                _ => PlatformEvent::Prove(g.proof()),
            };
            let model_event = match &e {
                PlatformEvent::AddFile(f) => formal::Event::AddFile { file: file(f) },
                PlatformEvent::SetFile { toolchain, platform, status: s } => formal::Event::SetFile { toolchain: toolchain.clone(), platform: platform.clone(), status: status(*s) },
                PlatformEvent::Prove(p) => formal::Event::Prove { proof: proof(p) },
            };
            let records = |r: &PlatformFacts| formal::Records { files: r.files.iter().map(file).collect(), proofs: r.proofs.iter().map(proof).collect() };
            let known = List(KNOWN.iter().map(|k| k.to_string()).collect());
            match (step_platforms(&KNOWN, &l, &r, &e), formal::apply(known, model_ledger.clone(), records(&r), model_event)) {
                (Ok(after), formal::Outcome::Ok { records: want }) => {
                    assert_eq!(records(&after), want, "sequence {i}: after {e:?}");
                    r = after;
                }
                (Err(got), formal::Outcome::Refused { reason: want }) => {
                    assert_eq!(got, refusal(&want), "sequence {i}: {e:?}");
                    *refusals.entry(format!("{got:?}")).or_insert(0) += 1;
                }
                (got, want) => panic!("sequence {i}: {e:?}: rack gives {got:?}, the model {want:?}"),
            }
        }
    }
    assert_eq!(refusals.len(), 11, "the events must reach every refusal: {refusals:?}");
}
