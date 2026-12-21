//! rack's catalog decision (`rack_trust`) against the Lean model it follows
//! (`formal/RackFormal/Catalog.lean`), run through the Rust package lungo generates from it: on
//! every T02 case and on 20,000 generated cases, drawn from a
//! random source of fixed seed (Go's math/rand/v2 PCG), and on the whole use policy.
//! The model's laws are proved in Lean, and the generated package must say so.

use lungo::{ClaimStatus, List, Nat};
use rack_model::{__meta, catalog as formal};
use rack_trust::{self as trust, Candidate, PackageFact, Reason, Report, SdkFact, Snapshot, Status, Use, UseVerdict, Verdict};

// --- rack's facts as the model's values ----------------------------------------------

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
        sdks: s.sdks.iter().map(|r| formal::SdkRec { id: r.id.clone(), immutable: r.immutable.clone(), status: model_status(r.status) }).collect(),
        packages: s
            .packages
            .iter()
            .map(|r| formal::PkgRec {
                name: r.name.clone(),
                version: r.version.clone(),
                immutable: r.immutable.clone(),
                state: model_status(r.state),
                supported: List(r.supported.clone()),
                reports: r.reports.iter().map(|rep| (rep.sdk.clone(), rep.value.clone())).collect(),
            })
            .collect(),
    }
}

fn model_candidate(c: &Candidate) -> formal::Candidate {
    formal::Candidate {
        key_matches: c.key_matches,
        signature_valid: c.signature_valid,
        registry_matches: c.registry_matches,
        issued_at: nat(c.issued_at),
        expires_at: nat(c.expires_at),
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
        formal::Reason::BadLifetime => Reason::BadLifetime,
        formal::Reason::Expired => Reason::Expired,
        formal::Reason::Rollback => Reason::Rollback,
        formal::Reason::Equivocation => Reason::Equivocation,
        formal::Reason::BrokenChain => Reason::BrokenChain,
        formal::Reason::SdkRemoved => Reason::SdkRemoved,
        formal::Reason::SdkMutated => Reason::SdkMutated,
        formal::Reason::SdkUnrevoked => Reason::SdkUnrevoked,
        formal::Reason::PackageRemoved => Reason::PackageRemoved,
        formal::Reason::PackageMutated => Reason::PackageMutated,
        formal::Reason::PackageUnrevoked => Reason::PackageUnrevoked,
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
        sdks: vec![SdkFact { id: "0.1.0".into(), immutable: "sdk".into(), status: Status::Active }],
        packages: vec![PackageFact {
            name: "rt_hex".into(),
            version: "1.0.0".into(),
            immutable: "hex".into(),
            state: Status::Active,
            supported: vec!["0.1.0".into()],
            reports: vec![Report { sdk: "0.1.0".into(), value: "r".into() }],
        }],
    }
}

fn good(s: Snapshot) -> Candidate {
    Candidate { key_matches: true, signature_valid: true, registry_matches: true, issued_at: ISSUED, expires_at: ISSUED + trust::LIFETIME, snapshot: s }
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
    let revoked_sdk = Snapshot { sdks: vec![SdkFact { id: "0.1.0".into(), immutable: "sdk".into(), status: Status::Revoked }], ..first.clone() };
    let revoked_release = {
        let mut s = first.clone();
        s.packages[0].state = Status::Revoked;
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
            modified(&|c| {
                c.issued_at = NOW + 301;
                c.expires_at = c.issued_at + trust::LIFETIME;
            }),
            NOW,
            Verdict::Reject(Reason::IssuedInFuture),
        ),
        ("bad lifetime", trusted, modified(&|c| c.expires_at += 1), NOW, Verdict::Reject(Reason::BadLifetime)),
        ("expired latest", trusted, good(next(&first)), ISSUED + trust::LIFETIME, Verdict::Reject(Reason::Expired)),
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
        ("sdk removed", trusted, modified(&|c| c.snapshot.sdks = vec![]), NOW, Verdict::Reject(Reason::SdkRemoved)),
        (
            "sdk mutated",
            trusted,
            modified(&|c| c.snapshot.sdks = vec![SdkFact { id: "0.1.0".into(), immutable: "x".into(), status: Status::Active }]),
            NOW,
            Verdict::Reject(Reason::SdkMutated),
        ),
        ("release removed", trusted, modified(&|c| c.snapshot.packages = vec![]), NOW, Verdict::Reject(Reason::PackageRemoved)),
        ("release mutated", trusted, modified(&|c| c.snapshot.packages[0].immutable = "x".into()), NOW, Verdict::Reject(Reason::PackageMutated)),
        ("support withdrawn", trusted, modified(&|c| c.snapshot.packages[0].supported = vec![]), NOW, Verdict::Reject(Reason::SupportWithdrawn)),
        (
            "report changed",
            trusted,
            modified(&|c| c.snapshot.packages[0].reports = vec![Report { sdk: "0.1.0".into(), value: "other".into() }]),
            NOW,
            Verdict::Reject(Reason::SupportWithdrawn),
        ),
        ("revoked sdk returned", Some(&revoked_sdk), good(next(&first)), NOW, Verdict::Reject(Reason::SdkUnrevoked)),
        ("revoked release returned", Some(&revoked_release), good(next(&first)), NOW, Verdict::Reject(Reason::PackageUnrevoked)),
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
            good(Snapshot { sdks: vec![SdkFact { id: "0.1.0".into(), immutable: "x".into(), status: Status::Active }], ..next(&next(&first)) }),
            NOW,
            Verdict::Reject(Reason::SdkMutated),
        ),
    ];
    for (name, prior, c, at, want) in cases {
        assert_eq!(agree(name, prior, &c, at), want, "{name}");
    }
}

// --- Generated cases ------------------------------------------------------------------------

/// Go's math/rand/v2 `PCG` (go1.26.12, src/math/rand/v2/pcg.go), with `Rand.IntN` on a 64-bit
/// system (rand.go's `uint64n`).
struct Pcg {
    hi: u64,
    lo: u64,
}

impl Pcg {
    fn new(seed1: u64, seed2: u64) -> Pcg {
        Pcg { hi: seed1, lo: seed2 }
    }

    fn next(&mut self) -> (u64, u64) {
        const MUL_HI: u64 = 2549297995355413924;
        const MUL_LO: u64 = 4865540595714422341;
        const INC_HI: u64 = 6364136223846793005;
        const INC_LO: u64 = 1442695040888963407;
        let wide = self.lo as u128 * MUL_LO as u128;
        let mut hi = (wide >> 64) as u64;
        let lo = wide as u64;
        hi = hi.wrapping_add(self.hi.wrapping_mul(MUL_LO)).wrapping_add(self.lo.wrapping_mul(MUL_HI));
        let (lo, carry) = lo.overflowing_add(INC_LO);
        let hi = hi.wrapping_add(INC_HI).wrapping_add(carry as u64);
        self.hi = hi;
        self.lo = lo;
        (hi, lo)
    }

    fn uint64(&mut self) -> u64 {
        let (mut hi, lo) = self.next();
        const CHEAP_MUL: u64 = 0xda942042e4dd58b5;
        hi ^= hi >> 32;
        hi = hi.wrapping_mul(CHEAP_MUL);
        hi ^= hi >> 48;
        hi.wrapping_mul(lo | 1)
    }

    fn int_n(&mut self, n: usize) -> usize {
        let n = n as u64;
        if n & (n - 1) == 0 {
            return (self.uint64() & (n - 1)) as usize;
        }
        let mul = |x: u64| -> (u64, u64) {
            let w = x as u128 * n as u128;
            ((w >> 64) as u64, w as u64)
        };
        let (mut hi, mut lo) = mul(self.uint64());
        if lo < n {
            let thresh = n.wrapping_neg() % n;
            while lo < thresh {
                (hi, lo) = mul(self.uint64());
            }
        }
        hi as usize
    }
}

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
        let mut s = Snapshot { sequence, payload_hash, previous_hash, sdks: vec![], packages: vec![] };
        for _ in 0..self.0.int_n(3) {
            let id = self.pick(&["0.1.0", "0.2.0"]);
            let immutable = self.pick(&["x", "y"]);
            let status = self.status();
            s.sdks.push(SdkFact { id, immutable, status });
        }
        for _ in 0..self.0.int_n(3) {
            let name = self.pick(&["rt_a", "rt_b"]);
            let version = self.pick(&["1.0.0", "2.0.0"]);
            let immutable = self.pick(&["x", "y"]);
            let state = self.status();
            let mut p = PackageFact { name, version, immutable, state, supported: vec![], reports: vec![] };
            for _ in 0..self.0.int_n(3) {
                p.supported.push(self.pick(&["0.1.0", "0.2.0"]));
            }
            for _ in 0..self.0.int_n(3) {
                let sdk = self.pick(&["0.1.0", "0.2.0"]);
                let value = self.pick(&["r", "s"]);
                p.reports.push(Report { sdk, value });
            }
            s.packages.push(p);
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
        if self.0.int_n(3) == 0 && !s.sdks.is_empty() {
            s.sdks[0].status = self.status();
        }
        if self.0.int_n(3) == 0 && !s.packages.is_empty() {
            s.packages[0].state = self.status();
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
        let issued_at = NOW + self.0.int_n(1000) as i64 - 600;
        let mut expires_at = issued_at + trust::LIFETIME;
        if self.0.int_n(12) == 0 {
            expires_at += self.0.int_n(3) as i64 - 1;
        }
        Candidate { key_matches, signature_valid, registry_matches, issued_at, expires_at, snapshot }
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
            at = c.expires_at + g.0.int_n(3) as i64 - 1;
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
    for (prefix, want) in [("Rack.Catalog.", 10), ("Rack.Ledger.", 4), ("Rack.Project.", 6), ("Rack.SdkStore.", 9)] {
        let got = a.claims.iter().filter(|c| c.name.starts_with(prefix)).count();
        assert_eq!(got, want, "claims under {prefix}, want the model's {want} laws");
    }
    assert_eq!(a.claims.len(), 29, "claims, want the model's 29 laws");
    for export in [
        "Rack.Catalog.decide",
        "Rack.Catalog.step",
        "Rack.Catalog.usable",
        "Rack.Ledger.apply",
        "Rack.Project.decideFresh",
        "Rack.Project.decideGenerated",
        "Rack.Project.wanted",
        "Rack.SdkStore.install",
        "Rack.SdkStore.remove",
        "Rack.SdkStore.setDefault",
    ] {
        let d = __meta::declaration(export).unwrap_or_else(|| panic!("the model exports no {export}"));
        assert!(!d.assurance.claims.is_empty(), "{export} has no claim");
        for name in d.assurance.claims {
            assert_eq!(a.claim(name).map(|c| c.status), Some(ClaimStatus::Proved), "{export} rests on {name}, which is not proved");
        }
    }
}
