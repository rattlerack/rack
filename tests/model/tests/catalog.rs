//! rack's catalog decision (`rack_trust`) against the Lean model it follows
//! (`formal/RackFormal/Catalog.lean`), run through the Rust package lungo generates from it: on
//! every T02 case and on 20,000 generated cases, drawn from a
//! random source of fixed seed (Go's math/rand/v2 PCG), and on the whole use policy.
//! The model's laws are proved in Lean, and the generated package must say so.

use lungo::{ClaimStatus, List, Nat};
use rack_model::{__meta, catalog as formal};

mod go_rand;
use go_rand::Pcg;
use rack_trust::{self as trust, Candidate, CanFact, Reason, Report, ToolchainFact, Snapshot, Status, Use, UseVerdict, Verdict};

// --- rack's facts as the model's values -------------------------------------------------

fn nat(n: i64) -> Nat {
    Nat::from(u64::try_from(n).expect("the model's numbers are naturals"))
}

fn model_status(s: Status) -> formal::Status {
    match s {
        Status::Active => formal::Status::Active,
        Status::Yanked => formal::Status::Yanked,
        Status::Revoked => formal::Status::Revoked,
    }
}

fn model_snapshot(s: &Snapshot) -> formal::Snapshot {
    formal::Snapshot {
        sequence: nat(s.sequence),
        payload_hash: s.payload_hash.clone(),
        previous_hash: s.previous_hash.clone(),
        toolchains: s.toolchains.iter().map(|r| formal::ToolchainRec { id: r.id.clone(), immutable: r.immutable.clone(), status: model_status(r.status) }).collect(),
        cans: s
            .cans
            .iter()
            .map(|r| formal::CanRec {
                name: r.name.clone(),
                version: r.version.clone(),
                immutable: r.immutable.clone(),
                reviewed: r.reviewed,
                state: model_status(r.state),
                supported: List(r.supported.clone()),
                reports: r.reports.iter().map(|rep| (rep.toolchain.clone(), rep.value.clone())).collect(),
            })
            .collect(),
    }
}

fn model_candidate(c: &Candidate) -> formal::Candidate {
    formal::Candidate {
        key_matches: c.key_matches,
        signature_valid: c.signature_valid,
        registry_matches: c.registry_matches,
        review_optional: c.review_optional,
        issued_at: nat(c.issued_at),
        snapshot: model_snapshot(&c.snapshot),
    }
}

/// Names the model's reason as rack's.
fn reason_of(r: &formal::Reason) -> Reason {
    match r {
        formal::Reason::WrongKey => Reason::WrongKey,
        formal::Reason::BadSignature => Reason::BadSignature,
        formal::Reason::WrongRegistry => Reason::WrongRegistry,
        formal::Reason::IssuedInFuture => Reason::IssuedInFuture,
        formal::Reason::Unreviewed => Reason::Unreviewed,
        formal::Reason::Rollback => Reason::Rollback,
        formal::Reason::Equivocation => Reason::Equivocation,
        formal::Reason::BrokenChain => Reason::BrokenChain,
        formal::Reason::ToolchainRemoved => Reason::ToolchainRemoved,
        formal::Reason::ToolchainMutated => Reason::ToolchainMutated,
        formal::Reason::ToolchainUnrevoked => Reason::ToolchainUnrevoked,
        formal::Reason::CanRemoved => Reason::CanRemoved,
        formal::Reason::CanMutated => Reason::CanMutated,
        formal::Reason::CanUnrevoked => Reason::CanUnrevoked,
        formal::Reason::SupportWithdrawn => Reason::SupportWithdrawn,
    }
}

fn model_verdict(prior: Option<&Snapshot>, c: &Candidate, now: i64) -> Verdict {
    match formal::decide(prior.map(model_snapshot), model_candidate(c), nat(now)) {
        formal::Verdict::Accept => Verdict::Accept,
        formal::Verdict::Reject { reason } => Verdict::Reject(reason_of(&reason)),
    }
}

/// Checks that rack and the model decide the same, and step to the same trusted snapshot.
fn agree(name: &str, prior: Option<&Snapshot>, c: &Candidate, now: i64) -> Verdict {
    let got = trust::decide(prior, c, now);
    let want = model_verdict(prior, c, now);
    assert_eq!(got, want, "{name}: rack decides {got:?}, the model {want:?}\nprior {prior:?}\ncandidate {c:?}\nnow {now}");
    let model_next = formal::step(prior.map(model_snapshot), model_candidate(c), nat(now));
    let next = trust::step(prior, c, now);
    assert_eq!(next.as_ref().map(model_snapshot), model_next, "{name}: rack and the model step to different snapshots");
    got
}

// --- T02 cases ----------------------------------------------------------------------------

const ISSUED: i64 = 1797638400;
const NOW: i64 = ISSUED + 3600;

fn base() -> Snapshot {
    Snapshot {
        sequence: 1,
        payload_hash: "p1".into(),
        previous_hash: None,
        toolchains: vec![ToolchainFact { id: "0.1.0".into(), immutable: "toolchain".into(), status: Status::Active }],
        cans: vec![CanFact {
            name: "hexbite".into(),
            version: "1.0.0".into(),
            immutable: "hex".into(),
            reviewed: true,
            state: Status::Active,
            supported: vec!["0.1.0".into()],
            reports: vec![Report { toolchain: "0.1.0".into(), value: "r".into() }],
        }],
    }
}

fn good(s: Snapshot) -> Candidate {
    Candidate { key_matches: true, signature_valid: true, registry_matches: true, review_optional: false, issued_at: ISSUED, snapshot: s }
}

/// `s` one sequence ahead, chained to it.
fn next(s: &Snapshot) -> Snapshot {
    Snapshot { sequence: s.sequence + 1, payload_hash: format!("p{}", s.sequence + 1), previous_hash: Some(s.payload_hash.clone()), ..s.clone() }
}

#[test]
fn model_agrees_on_t02_cases() {
    let first = base();
    let trusted = Some(&first);
    let modified = |f: &dyn Fn(&mut Candidate)| {
        let mut c = good(next(&first));
        f(&mut c);
        c
    };
    let ahead = next(&first);
    let mut unreviewed = first.clone();
    unreviewed.cans[0].reviewed = false;
    let revoked_toolchain = Snapshot { toolchains: vec![ToolchainFact { id: "0.1.0".into(), immutable: "toolchain".into(), status: Status::Revoked }], ..first.clone() };
    let revoked_release = {
        let mut s = first.clone();
        s.cans[0].state = Status::Revoked;
        s
    };
    let cases: Vec<(&str, Option<&Snapshot>, Candidate, i64, Verdict)> = vec![
        ("cold accept", None, good(first.clone()), NOW, Verdict::Accept),
        ("same catalog again", trusted, good(first.clone()), NOW, Verdict::Accept),
        ("chained successor", trusted, good(next(&first)), NOW, Verdict::Accept),
        ("forged signature", trusted, modified(&|c| c.signature_valid = false), NOW, Verdict::Reject(Reason::BadSignature)),
        ("wrong key", trusted, modified(&|c| c.key_matches = false), NOW, Verdict::Reject(Reason::WrongKey)),
        ("wrong UUID", trusted, modified(&|c| c.registry_matches = false), NOW, Verdict::Reject(Reason::WrongRegistry)),
        (
            "issued in the future",
            trusted,
            modified(&|c| c.issued_at = NOW + 301),
            NOW,
            Verdict::Reject(Reason::IssuedInFuture),
        ),
        ("an unreviewed release", trusted, modified(&|c| c.snapshot.cans[0].reviewed = false), NOW, Verdict::Reject(Reason::Unreviewed)),
        ("an unreviewed release, on a first run", None, good(unreviewed.clone()), NOW, Verdict::Reject(Reason::Unreviewed)),
        ("an unreviewed release, where review is optional", None, Candidate { review_optional: true, ..good(unreviewed) }, NOW, Verdict::Accept),
        ("ten years old", trusted, good(next(&first)), ISSUED + 10 * 365 * 86400, Verdict::Accept),
        ("ten years old, and lower", Some(&ahead), good(first.clone()), ISSUED + 10 * 365 * 86400, Verdict::Reject(Reason::Rollback)),
        ("lower sequence", Some(&ahead), good(first.clone()), NOW, Verdict::Reject(Reason::Rollback)),
        (
            "same sequence, changed payload",
            trusted,
            good(Snapshot { payload_hash: "other".into(), ..first.clone() }),
            NOW,
            Verdict::Reject(Reason::Equivocation),
        ),
        ("missing chain", trusted, modified(&|c| c.snapshot.previous_hash = None), NOW, Verdict::Reject(Reason::BrokenChain)),
        ("wrong chain", trusted, modified(&|c| c.snapshot.previous_hash = Some("p0".into())), NOW, Verdict::Reject(Reason::BrokenChain)),
        ("toolchain removed", trusted, modified(&|c| c.snapshot.toolchains = vec![]), NOW, Verdict::Reject(Reason::ToolchainRemoved)),
        (
            "toolchain mutated",
            trusted,
            modified(&|c| c.snapshot.toolchains = vec![ToolchainFact { id: "0.1.0".into(), immutable: "x".into(), status: Status::Active }]),
            NOW,
            Verdict::Reject(Reason::ToolchainMutated),
        ),
        ("release removed", trusted, modified(&|c| c.snapshot.cans = vec![]), NOW, Verdict::Reject(Reason::CanRemoved)),
        ("release mutated", trusted, modified(&|c| c.snapshot.cans[0].immutable = "x".into()), NOW, Verdict::Reject(Reason::CanMutated)),
        ("support withdrawn", trusted, modified(&|c| c.snapshot.cans[0].supported = vec![]), NOW, Verdict::Reject(Reason::SupportWithdrawn)),
        (
            "report changed",
            trusted,
            modified(&|c| c.snapshot.cans[0].reports = vec![Report { toolchain: "0.1.0".into(), value: "other".into() }]),
            NOW,
            Verdict::Reject(Reason::SupportWithdrawn),
        ),
        ("revoked toolchain returned", Some(&revoked_toolchain), good(next(&first)), NOW, Verdict::Reject(Reason::ToolchainUnrevoked)),
        ("revoked release returned", Some(&revoked_release), good(next(&first)), NOW, Verdict::Reject(Reason::CanUnrevoked)),
        (
            "skip ahead, records kept",
            trusted,
            good(Snapshot { previous_hash: Some("p2".into()), ..next(&next(&first)) }),
            NOW,
            Verdict::Accept,
        ),
        (
            "skip ahead, record mutated",
            trusted,
            good(Snapshot { toolchains: vec![ToolchainFact { id: "0.1.0".into(), immutable: "x".into(), status: Status::Active }], ..next(&next(&first)) }),
            NOW,
            Verdict::Reject(Reason::ToolchainMutated),
        ),
    ];
    for (name, prior, c, at, want) in cases {
        assert_eq!(agree(name, prior, &c, at), want, "{name}");
    }
}

// --- Generated cases ------------------------------------------------------------------------

// Go's own vectors for NewPCG(1, 2) (src/math/rand/v2/pcg_test.go), so that the cases below
// are rack's, draw for draw.
#[test]
fn pcg_is_gos() {
    let mut p = Pcg::new(1, 2);
    let want: [u64; 20] = [
        0xc4f5a58656eef510,
        0x9dcec3ad077dec6c,
        0xc8d04605312f8088,
        0xcbedc0dcb63ac19a,
        0x3bf98798cae97950,
        0xa8c6d7f8d485abc,
        0x7ffa3780429cd279,
        0x730ad2626b1c2f8e,
        0x21ff2330f4a0ad99,
        0x2f0901a1947094b0,
        0xa9735a3cfbe36cef,
        0x71ddb0a01a12c84a,
        0xf0e53e77a78453bb,
        0x1f173e9663be1e9d,
        0x657651da3ac4115e,
        0xc8987376b65a157b,
        0xbb17008f5fca28e7,
        0x8232bd645f29ed22,
        0x12be8f07ad14c539,
        0x54908a48e8e4736e,
    ];
    for (i, w) in want.iter().enumerate() {
        assert_eq!(p.uint64(), *w, "PCG #{i}");
    }
}

/// Draws facts from small domains, so that ids, hashes and sequences often coincide and every
/// branch of the decision is reached. Every draw is in the order rack's gen makes it.
struct Gen(Pcg);

impl Gen {
    fn pick(&mut self, options: &[&str]) -> String {
        options[self.0.int_n(options.len())].to_string()
    }

    fn status(&mut self) -> Status {
        [Status::Active, Status::Yanked, Status::Revoked][self.0.int_n(3)]
    }

    fn snapshot(&mut self) -> Snapshot {
        let sequence = 1 + self.0.int_n(4) as i64;
        let payload_hash = self.pick(&["a", "b", "c"]);
        let previous_hash = if self.0.int_n(4) > 0 { Some(self.pick(&["a", "b", "c"])) } else { None };
        let mut s = Snapshot { sequence, payload_hash, previous_hash, toolchains: vec![], cans: vec![] };
        for _ in 0..self.0.int_n(3) {
            let id = self.pick(&["0.1.0", "0.2.0"]);
            let immutable = self.pick(&["x", "y"]);
            let status = self.status();
            s.toolchains.push(ToolchainFact { id, immutable, status });
        }
        for _ in 0..self.0.int_n(3) {
            let name = self.pick(&["a", "b"]);
            let version = self.pick(&["1.0.0", "2.0.0"]);
            let immutable = self.pick(&["x", "y"]);
            let state = self.status();
            let mut p = CanFact { name, version, immutable, reviewed: true, state, supported: vec![], reports: vec![] };
            for _ in 0..self.0.int_n(3) {
                p.supported.push(self.pick(&["0.1.0", "0.2.0"]));
            }
            for _ in 0..self.0.int_n(3) {
                let toolchain = self.pick(&["0.1.0", "0.2.0"]);
                let value = self.pick(&["r", "s"]);
                p.reports.push(Report { toolchain, value });
            }
            s.cans.push(p);
        }
        s
    }

    /// A candidate built from `prior` with a few changes, so that most candidates pass the
    /// early checks and reach the record comparison.
    fn derive(&mut self, prior: &Snapshot) -> Snapshot {
        let mut s = prior.clone();
        s.sequence = 0.max(prior.sequence + self.0.int_n(4) as i64 - 1);
        if self.0.int_n(2) == 0 {
            s.previous_hash = Some(prior.payload_hash.clone());
        }
        if self.0.int_n(3) == 0 && !s.toolchains.is_empty() {
            s.toolchains[0].status = self.status();
        }
        if self.0.int_n(3) == 0 && !s.cans.is_empty() {
            s.cans[0].state = self.status();
        }
        if self.0.int_n(4) == 0 {
            s = self.snapshot();
        }
        s
    }

    fn candidate(&mut self, prior: Option<&Snapshot>) -> Candidate {
        let snapshot = match prior {
            Some(p) if self.0.int_n(4) > 0 => self.derive(p),
            _ => self.snapshot(),
        };
        let key_matches = self.0.int_n(12) > 0;
        let signature_valid = self.0.int_n(12) > 0;
        let registry_matches = self.0.int_n(12) > 0;
        let review_optional = self.0.int_n(2) == 0;
        let mut snapshot = snapshot;
        for r in &mut snapshot.cans {
            r.reviewed = self.0.int_n(12) > 0;
        }
        let issued_at = NOW + self.0.int_n(1000) as i64 - 600;
        Candidate { key_matches, signature_valid, registry_matches, review_optional, issued_at, snapshot }
    }
}

#[test]
fn model_agrees_on_generated_cases() {
    let mut g = Gen(Pcg::new(19, 12));
    let mut reasons = std::collections::BTreeMap::new();
    let mut accepted = 0;
    for i in 0..20000 {
        let prior = if g.0.int_n(5) > 0 { Some(g.snapshot()) } else { None };
        let c = g.candidate(prior.as_ref());
        let mut at = NOW;
        if g.0.int_n(15) == 0 {
            at = c.issued_at + trust::OLD_AFTER * g.0.int_n(8) as i64;
        }
        match agree(&format!("generated case {i}"), prior.as_ref(), &c, at) {
            Verdict::Accept => accepted += 1,
            Verdict::Reject(r) => *reasons.entry(r).or_insert(0) += 1,
        }
    }
    // The cases must reach every outcome, or they show little.
    assert!(accepted > 0, "no generated case was accepted");
    for r in Reason::ALL {
        assert!(reasons.contains_key(&r), "no generated case was refused for {r:?}");
    }
    println!("accepted {accepted}; refused by reason {reasons:?}");
}

// Whether a catalog is old, around the ninety days, ahead of the clock and long after.
#[test]
fn model_agrees_on_old() {
    for issued in [0, 1, ISSUED, NOW, NOW + trust::FUTURE_SKEW] {
        for now in [0, ISSUED, NOW, issued, issued + trust::OLD_AFTER - 1, issued + trust::OLD_AFTER, issued + trust::OLD_AFTER + 1, issued + 100 * trust::OLD_AFTER] {
            assert_eq!(formal::old(nat(issued), nat(now)), trust::old(issued, now), "issued {issued}, now {now}");
        }
    }
    assert!(!trust::old(ISSUED, ISSUED + trust::OLD_AFTER) && trust::old(ISSUED, ISSUED + trust::OLD_AFTER + 1));
}

#[test]
fn model_agrees_on_use_policy() {
    let statuses = [None, Some(Status::Active), Some(Status::Yanked), Some(Status::Revoked)];
    let uses = [Use::Fresh, Use::Locked(Status::Active), Use::Locked(Status::Yanked), Use::Locked(Status::Revoked)];
    for current in statuses {
        for use_ in uses {
            let got = trust::usable(current, use_);
            let model_use = match use_ {
                Use::Fresh => formal::Use::Fresh,
                Use::Locked(s) => formal::Use::Locked { locked_state: model_status(s) },
            };
            let want = match formal::usable(current.map(model_status), model_use) {
                formal::UseVerdict::Allow => UseVerdict::Allow,
                formal::UseVerdict::AllowWithWarning => UseVerdict::AllowWithWarning,
                formal::UseVerdict::RejectYanked => UseVerdict::RejectYanked,
                formal::UseVerdict::RejectRevoked => UseVerdict::RejectRevoked,
                formal::UseVerdict::RejectUnknown => UseVerdict::RejectUnknown,
            };
            assert_eq!(got, want, "status {current:?}, use {use_:?}");
        }
    }
}

// The generated package must be the model's own: its assurance records report every law
// proved.
#[test]
fn model_claims_are_proved() {
    let a = __meta::assurance();
    for c in a.claims {
        assert_eq!(c.status, ClaimStatus::Proved, "claim {} is not proved", c.name);
    }
    // Each module's laws stand in a file of their own, one attribute for each.
    let mut laws = 0;
    for file in std::fs::read_dir(concat!(env!("CARGO_MANIFEST_DIR"), "/../../formal/RackFormal")).unwrap() {
        let file = file.unwrap().path();
        let Some(module) = file.file_name().unwrap().to_str().unwrap().strip_suffix("Laws.lean") else { continue };
        let want = std::fs::read_to_string(&file).unwrap().lines().filter(|l| l.starts_with("@[lungo_claim ")).count();
        let got = a.claims.iter().filter(|c| c.name.starts_with(&format!("Rack.{module}."))).count();
        assert!(got == want && want > 0, "{got} claims of Rack.{module}, and {want} laws in {}", file.display());
        laws += want;
    }
    assert!(a.claims.len() == laws && laws > 0, "{} claims, and the model has {laws} laws", a.claims.len());
    for export in [
        "Rack.Catalog.decide",
        "Rack.Catalog.step",
        "Rack.Catalog.usable",
        "Rack.Catalog.old",
        "Rack.Ledger.apply",
        "Rack.Platforms.decide",
        "Rack.Platforms.fileUse",
        "Rack.Platforms.apply",
        "Rack.Project.decideFresh",
        "Rack.Project.decideGenerated",
        "Rack.Project.wanted",
        "Rack.Workspace.decide",
        "Rack.Workspace.unpublished",
        "Rack.ToolchainStore.install",
        "Rack.ToolchainStore.remove",
        "Rack.ToolchainStore.setDefault",
        "Rack.SelfUpdate.start",
        "Rack.SelfUpdate.tell",
        "Rack.SelfUpdate.decideUpdate",
        "Rack.Check.decidePart",
        "Rack.Check.decide",
    ] {
        let d = __meta::declaration(export).unwrap_or_else(|| panic!("the model exports no {export}"));
        assert!(!d.assurance.claims.is_empty(), "{export} has no claim");
        for name in d.assurance.claims {
            assert_eq!(a.claim(name).map(|c| c.status), Some(ClaimStatus::Proved), "{export} rests on {name}, which is not proved");
        }
    }
}
