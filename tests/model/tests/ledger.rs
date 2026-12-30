//! rack's registry ledger decisions (`rack_publish::step`) against the Lean model they follow
//! (`formal/RackFormal/Ledger.lean`), run through the Rust package lungo generates from it: on
//! every refusal, at the 500-release capacity, and on 2,000 random sequences of 40 events drawn
//! from a random source of fixed seed.

use lungo::List;
use rack_model::{catalog, ledger as formal};
use rack_publish::{Dep, Event, Facts, MAX_RELEASES, Owner, Refusal, step};
use rack_trust::{CanFact, Report, ToolchainFact, Status};

mod go_rand;
use go_rand::Pcg;

fn model_status(s: Status) -> catalog::Status {
    match s {
        Status::Active => catalog::Status::Active,
        Status::Yanked => catalog::Status::Yanked,
        Status::Revoked => catalog::Status::Revoked,
    }
}

fn rack_status(s: &catalog::Status) -> Status {
    match s {
        catalog::Status::Active => Status::Active,
        catalog::Status::Yanked => Status::Yanked,
        catalog::Status::Revoked => Status::Revoked,
    }
}

fn pairs(deps: &[Dep]) -> List<(String, String)> {
    deps.iter().map(|d| (d.name.clone(), d.version.clone())).collect()
}

fn model_ledger(f: &Facts) -> formal::Ledger {
    formal::Ledger {
        review_optional: f.review_optional,
        toolchains: f.toolchains.iter().map(|s| catalog::ToolchainRec { id: s.id.clone(), immutable: s.immutable.clone(), status: model_status(s.status) }).collect(),
        cans: f
            .cans
            .iter()
            .map(|p| catalog::CanRec {
                name: p.name.clone(),
                version: p.version.clone(),
                immutable: p.immutable.clone(),
                reviewed: p.reviewed,
                state: model_status(p.state),
                supported: List(p.supported.clone()),
                reports: p.reports.iter().map(|r| (r.toolchain.clone(), r.value.clone())).collect(),
            })
            .collect(),
        owners: f.owners.iter().map(|o| (o.name.clone(), o.login.clone())).collect(),
    }
}

fn rack_facts(l: &formal::Ledger) -> Facts {
    Facts {
        review_optional: l.review_optional,
        toolchains: l.toolchains.0.iter().map(|s| ToolchainFact { id: s.id.clone(), immutable: s.immutable.clone(), status: rack_status(&s.status) }).collect(),
        cans: l
            .cans
            .0
            .iter()
            .map(|p| CanFact {
                name: p.name.clone(),
                version: p.version.clone(),
                immutable: p.immutable.clone(),
                reviewed: p.reviewed,
                state: rack_status(&p.state),
                supported: p.supported.0.clone(),
                reports: p.reports.0.iter().map(|(toolchain, value)| Report { toolchain: toolchain.clone(), value: value.clone() }).collect(),
            })
            .collect(),
        owners: l.owners.0.iter().map(|(name, login)| Owner { name: name.clone(), login: login.clone() }).collect(),
    }
}

fn model_event(e: &Event) -> formal::Event {
    match e.clone() {
        Event::AddToolchain(s) => formal::Event::AddToolchain { toolchain: catalog::ToolchainRec { id: s.id, immutable: s.immutable, status: model_status(s.status) } },
        Event::SetToolchain { id, status } => formal::Event::SetToolchain { id, status: model_status(status) },
        Event::Publish { name, version, immutable, reviewed, toolchain, report, submitter, deps } => {
            formal::Event::Publish { name, version, immutable, reviewed, toolchain, report, submitter, deps: pairs(&deps) }
        }
        Event::Attest { name, version, immutable, toolchain, report, deps } => formal::Event::Attest { name, version, immutable, toolchain, report, deps: pairs(&deps) },
        Event::SetRelease { name, version, status } => formal::Event::SetRelease { name, version, state: model_status(status) },
        Event::SetOwner { name, owner } => formal::Event::SetOwner { name, owner },
    }
}

fn refusal_of(r: &formal::Refusal) -> Refusal {
    match r {
        formal::Refusal::ToolchainExists => Refusal::ToolchainExists,
        formal::Refusal::ToolchainNotActive => Refusal::ToolchainNotActive,
        formal::Refusal::ToolchainUnknown => Refusal::ToolchainUnknown,
        formal::Refusal::RevokedIsFinal => Refusal::RevokedIsFinal,
        formal::Refusal::Unchanged => Refusal::Unchanged,
        formal::Refusal::DuplicateVersion => Refusal::DuplicateVersion,
        formal::Refusal::Unauthorized => Refusal::Unauthorized,
        formal::Refusal::ToolchainUnusable => Refusal::ToolchainUnusable,
        formal::Refusal::DependencyUnusable => Refusal::DependencyUnusable,
        formal::Refusal::Capacity => Refusal::Capacity,
        formal::Refusal::ReleaseUnknown => Refusal::ReleaseUnknown,
        formal::Refusal::RecordMismatch => Refusal::RecordMismatch,
        formal::Refusal::AlreadySupported => Refusal::AlreadySupported,
        formal::Refusal::OwnerUnknown => Refusal::OwnerUnknown,
        formal::Refusal::Unreviewed => Refusal::Unreviewed,
    }
}

/// Runs one event through rack and the model and fails unless they give the same outcome;
/// it returns rack's.
fn agree_step(name: &str, f: &Facts, e: &Event) -> Result<Facts, Refusal> {
    let got = step(f, e);
    match formal::apply(model_ledger(f), model_event(e)) {
        formal::Outcome::Ok { ledger } => match &got {
            Ok(facts) => assert_eq!(facts, &rack_facts(&ledger), "{name}: after {e:?}"),
            Err(r) => panic!("{name}: rack refuses ({r}) what the model accepts: {e:?}"),
        },
        formal::Outcome::Refused { reason } => {
            assert_eq!(got.as_ref().err(), Some(&refusal_of(&reason)), "{name}: the model refuses {e:?}");
        }
    }
    got
}

const TOOLCHAINS: [&str; 3] = ["0.1.0", "0.2.0", "0.3.0"];
const NAMES: [&str; 3] = ["a", "b", "c"];
/// The last two take the places of the two before them.
const VERSIONS: [&str; 5] = ["1.0.0", "1.1.0", "1.1.0-rc.1", "1.1.0+a", "1.1.0-RC.1+b"];
const LOGINS: [&str; 2] = ["alice", "bob"];
const STATUSES: [Status; 3] = [Status::Active, Status::Yanked, Status::Revoked];

fn pick(r: &mut Pcg, from: &[&str]) -> String {
    r.pick(from).to_string()
}

fn random_deps(r: &mut Pcg) -> Vec<Dep> {
    let mut deps = Vec::new();
    for n in NAMES {
        if r.int_n(4) == 0 {
            deps.push(Dep { name: n.into(), version: pick(r, &VERSIONS) });
        }
    }
    deps
}

/// A random event, its fields drawn in a fixed order.
fn random_event(r: &mut Pcg) -> Event {
    match r.int_n(6) {
        0 => {
            let id = pick(r, &TOOLCHAINS);
            let immutable = pick(r, &["s1", "s2"]);
            let status = r.pick(&STATUSES);
            Event::AddToolchain(ToolchainFact { id, immutable, status })
        }
        1 => {
            let id = pick(r, &TOOLCHAINS);
            let status = r.pick(&STATUSES);
            Event::SetToolchain { id, status }
        }
        2 => {
            let name = pick(r, &NAMES);
            let version = pick(r, &VERSIONS);
            let immutable = pick(r, &["i1", "i2"]);
            let toolchain = pick(r, &TOOLCHAINS);
            let report = pick(r, &["r1", "r2"]);
            let submitter = pick(r, &LOGINS);
            let deps = random_deps(r);
            let reviewed = r.int_n(4) > 0;
            Event::Publish { name, version, immutable, reviewed, toolchain, report, submitter, deps }
        }
        3 => {
            let name = pick(r, &NAMES);
            let version = pick(r, &VERSIONS);
            let immutable = pick(r, &["i1", "i2"]);
            let toolchain = pick(r, &TOOLCHAINS);
            let report = pick(r, &["r1", "r2"]);
            let deps = random_deps(r);
            Event::Attest { name, version, immutable, toolchain, report, deps }
        }
        4 => {
            let name = pick(r, &NAMES);
            let version = pick(r, &VERSIONS);
            let status = r.pick(&STATUSES);
            Event::SetRelease { name, version, status }
        }
        _ => {
            let name = pick(r, &NAMES);
            let owner = pick(r, &LOGINS);
            Event::SetOwner { name, owner }
        }
    }
}

// rack's ledger step and the model agree on 2,000 random sequences of 40 events each, from an
// empty ledger: every outcome, refusal and ledger after.
#[test]
fn ledger_agrees_with_model_on_random_sequences() {
    let mut r = Pcg::new(11, 17);
    let mut accepted = std::collections::BTreeMap::new();
    for seq in 0..2000 {
        let mut f = Facts { review_optional: seq % 2 == 1, ..Facts::default() };
        for i in 0..40 {
            let e = random_event(&mut r);
            if let Ok(next) = agree_step(&format!("sequence {seq} step {i}"), &f, &e) {
                f = next;
                *accepted.entry(e.kind()).or_insert(0) += 1;
            }
        }
    }
    for kind in ["addToolchain", "setToolchain", "publish", "attest", "setRelease", "setOwner"] {
        assert!(accepted.get(kind).copied().unwrap_or(0) > 0, "no {kind} event was accepted: the sequences do not exercise it");
    }
}

fn publish_event(name: &str, version: &str, submitter: &str, deps: Vec<Dep>) -> Event {
    Event::Publish {
        name: name.into(),
        version: version.into(),
        immutable: "i".into(),
        reviewed: true,
        toolchain: "0.1.0".into(),
        report: "r".into(),
        submitter: submitter.into(),
        deps,
    }
}

// The two agree at the catalog's capacity: the 500th release is taken and the 501st refused.
#[test]
fn ledger_agrees_with_model_at_capacity() {
    let mut f = Facts { toolchains: vec![ToolchainFact { id: "0.1.0".into(), immutable: "s".into(), status: Status::Active }], ..Facts::default() };
    for i in 0..MAX_RELEASES - 1 {
        f.cans.push(CanFact {
            name: "bulk".into(),
            version: format!("1.0.{i}"),
            immutable: "i".into(),
            reviewed: true,
            state: Status::Active,
            supported: vec!["0.1.0".into()],
            reports: vec![Report { toolchain: "0.1.0".into(), value: "r".into() }],
        });
    }
    f.owners = vec![Owner { name: "bulk".into(), login: "alice".into() }];
    let full = agree_step("publish 2.0.0", &f, &publish_event("bulk", "2.0.0", "alice", vec![])).expect("the 500th release is refused");
    assert_eq!(agree_step("publish 2.0.1", &full, &publish_event("bulk", "2.0.1", "alice", vec![])).err(), Some(Refusal::Capacity), "the 501st release");
}

// Each refusal, reached on purpose, is the model's.
#[test]
fn ledger_agrees_with_model_on_each_refusal() {
    let active = ToolchainFact { id: "0.1.0".into(), immutable: "s".into(), status: Status::Active };
    let base = step(&Facts::default(), &Event::AddToolchain(active.clone())).unwrap();
    let with_hex = step(&base, &publish_event("hexbite", "1.0.0", "alice", vec![])).unwrap();
    let revoked = step(&with_hex, &Event::SetRelease { name: "hexbite".into(), version: "1.0.0".into(), status: Status::Revoked }).unwrap();
    let unreviewed = || match publish_event("hexbite", "1.0.0", "alice", vec![]) {
        Event::Publish { name, version, immutable, toolchain, report, submitter, deps, .. } => Event::Publish { name, version, immutable, reviewed: false, toolchain, report, submitter, deps },
        e => e,
    };
    let attest = |immutable: &str| Event::Attest { name: "hexbite".into(), version: "1.0.0".into(), immutable: immutable.into(), toolchain: "0.1.0".into(), report: String::new(), deps: vec![] };
    let cases: Vec<(&str, &Facts, Event, Refusal)> = vec![
        ("toolchain exists", &base, Event::AddToolchain(active.clone()), Refusal::ToolchainExists),
        ("toolchain not active", &base, Event::AddToolchain(ToolchainFact { id: "0.2.0".into(), immutable: String::new(), status: Status::Yanked }), Refusal::ToolchainNotActive),
        ("toolchain unknown", &base, Event::SetToolchain { id: "9.9.9".into(), status: Status::Yanked }, Refusal::ToolchainUnknown),
        ("toolchain unchanged", &base, Event::SetToolchain { id: "0.1.0".into(), status: Status::Active }, Refusal::Unchanged),
        ("duplicate version", &with_hex, publish_event("hexbite", "1.0.0", "alice", vec![]), Refusal::DuplicateVersion),
        ("unreviewed", &base, unreviewed(), Refusal::Unreviewed),
        ("unauthorized", &with_hex, publish_event("hexbite", "1.1.0", "mallory", vec![]), Refusal::Unauthorized),
        (
            "toolchain unusable",
            &with_hex,
            Event::Publish {
                name: "newcomer".into(),
                version: "1.0.0".into(),
                immutable: String::new(),
                reviewed: true,
                toolchain: "0.2.0".into(),
                report: String::new(),
                submitter: "bob".into(),
                deps: vec![],
            },
            Refusal::ToolchainUnusable,
        ),
        (
            "dependency unusable",
            &revoked,
            publish_event("tincan", "1.0.0", "bob", vec![Dep { name: "hexbite".into(), version: "1.0.0".into() }]),
            Refusal::DependencyUnusable,
        ),
        ("release unknown", &base, Event::SetRelease { name: "x".into(), version: "1.0.0".into(), status: Status::Yanked }, Refusal::ReleaseUnknown),
        ("revoked is final", &revoked, Event::SetRelease { name: "hexbite".into(), version: "1.0.0".into(), status: Status::Active }, Refusal::RevokedIsFinal),
        ("record mismatch", &with_hex, attest("other"), Refusal::RecordMismatch),
        ("already supported", &with_hex, attest("i"), Refusal::AlreadySupported),
        ("owner unknown", &base, Event::SetOwner { name: "x".into(), owner: "bob".into() }, Refusal::OwnerUnknown),
        ("owner unchanged", &with_hex, Event::SetOwner { name: "hexbite".into(), owner: "alice".into() }, Refusal::Unchanged),
    ];
    for (name, f, e, want) in cases {
        assert_eq!(agree_step(name, f, &e).err(), Some(want), "{name}");
    }
    // A registry whose review is optional takes what another refuses, and the release says so.
    let optional = Facts { review_optional: true, ..base.clone() };
    let taken = agree_step("unreviewed, where review is optional", &optional, &unreviewed()).expect("refused");
    assert!(taken.review_optional && !taken.cans[0].reviewed, "{taken:?}");
}
