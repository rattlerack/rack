//! Which cans rack locks, fetches and proves for whom, and what it calls each, against the Lean model it follows
//! (`formal/RackFormal/Dependencies.lean`), run through the Rust package lungo generates from it: what a manifest asks for by where it
//! is read (`rack_schema::Manifest::asks`), the requests that a resolution meets (`rack_registry::walk`), and the label of a locked can
//! (`rack_project::label`), on 5,000 random sets of releases and crates at hand.

use std::collections::{BTreeMap, BTreeSet};

use lungo::Nat;
use rack_model::dependencies as formal;
use rack_model::project::{Request as ModelRequest, Version};
use rack_project::Label;
use rack_registry::{RootMember, Roots, walk};
use rack_schema::{Archive, CanRecord, LockedCan, Manifest, ReadFrom, Status, Time};

mod go_rand;
use go_rand::Pcg;

type Cans = BTreeMap<String, String>;

fn model_version(s: &str) -> Version {
    let mut parts = s.split('.').map(|p| Nat::from(p.parse::<u64>().unwrap()));
    let mut part = || parts.next().unwrap();
    Version { major: part(), minor: part(), patch: part() }
}

fn model_request(name: &str, version: &str) -> ModelRequest {
    ModelRequest { name: name.into(), version: model_version(version) }
}

fn model_requests(cans: &Cans) -> lungo::List<ModelRequest> {
    cans.iter().map(|(n, v)| model_request(n, v)).collect()
}

fn model_crate(m: &Manifest) -> formal::Crate {
    formal::Crate { name: m.name.clone(), version: model_version(&m.version), dependencies: model_requests(&m.dependencies), build_dependencies: model_requests(&m.build_dependencies), test_dependencies: model_requests(&m.test_dependencies) }
}

/// The signed record of a release of the crate, which rack makes of what it asks for in the registry.
fn record(m: &Manifest) -> CanRecord {
    CanRecord {
        name: m.name.clone(),
        version: m.version.clone(),
        owner: "alice".into(),
        description: String::new(),
        homepage: String::new(),
        license: String::new(),
        dependencies: m.asks(ReadFrom::Registry),
        archive: Archive { url: String::new(), sha256: String::new(), size_bytes: 1 },
        source_repo: String::new(),
        source_commit: String::new(),
        source_path: ".".into(),
        reviewed: true,
        supported_toolchains: vec![],
        proof_report_sha256_by_toolchain: BTreeMap::new(),
        proof_report_url_by_toolchain: BTreeMap::new(),
        state: Status::Active,
        reason: None,
        published_at: Time::now(),
    }
}

/// A crate that names some of `names`, never itself: each in one table at most, or in those of the crate and of its script in one
/// version, since of two only the greater is asked for.
fn random_crate(r: &mut Pcg, name: &str, version: &str, names: &[&str], versions: &[&str]) -> Manifest {
    let mut m = Manifest::new(name, "lib", version, "0.1.0");
    for n in names.iter().filter(|n| **n != name) {
        let v = r.pick(versions).to_string();
        match r.int_n(12) {
            3 => drop(m.build_dependencies.insert(n.to_string(), v)),
            4 => {
                m.build_dependencies.insert(n.to_string(), v.clone());
                m.dependencies.insert(n.to_string(), v);
            }
            0 | 1 => drop(m.dependencies.insert(n.to_string(), v)),
            2 | 5 | 6 => drop(m.test_dependencies.insert(n.to_string(), v)),
            _ => {}
        }
    }
    m
}

#[test]
fn dependencies_model_agrees() {
    // Every release is of one major version, and every version that is asked for is there, so that no resolution is refused.
    const CANS: [&str; 5] = ["a", "b", "c", "d", "e"];
    const MEMBERS: [&str; 2] = ["x", "y"];
    const VERSIONS: [&str; 2] = ["1.0.0", "1.10.0"];
    let mut r = Pcg::new(23, 9);
    let mut seen: BTreeMap<Label, u32> = BTreeMap::new();
    let mut spared = 0;
    for _ in 0..5_000 {
        let releases: Vec<Manifest> = CANS.iter().flat_map(|n| VERSIONS.map(|v| (*n, v))).map(|(n, v)| random_crate(&mut r, n, v, &CANS, &VERSIONS)).collect();
        let listed = r.int_n(2) == 0;
        let near: Vec<&str> = CANS.iter().chain(&MEMBERS).copied().collect();
        let own: Vec<Manifest> = MEMBERS[..if listed { 2 } else { 1 }].iter().map(|n| random_crate(&mut r, n, "1.10.0", if listed { &near } else { &CANS }, &VERSIONS)).collect();
        let model = |ms: &[Manifest]| ms.iter().map(model_crate).collect::<lungo::List<_>>();
        for m in releases.iter().chain(&own) {
            for (rust, lean) in [(ReadFrom::Folder, formal::Place::Folder), (ReadFrom::Registry, formal::Place::Registry)] {
                let asked: BTreeSet<_> = formal::asks(lean, model_crate(m)).0.into_iter().map(|q| format!("{q:?}")).collect();
                assert_eq!(m.asks(rust).iter().map(|(n, v)| format!("{:?}", model_request(n, v))).collect::<BTreeSet<_>>(), asked, "{m:?}");
            }
        }

        let roots = if listed {
            Roots::Members(own.iter().map(|m| (m.name.clone(), RootMember { file: format!("{}/rack.toml", m.name), version: m.version.clone(), dependencies: m.asks(ReadFrom::Folder) })).collect())
        } else {
            Roots::Project(own[0].asks(ReadFrom::Folder))
        };
        let records: Vec<CanRecord> = releases.iter().map(record).collect();
        let found = walk(&records, &roots, None).unwrap();
        let got: BTreeSet<_> = found.requests.iter().map(|q| format!("{:?}", model_request(&q.name, &q.version))).collect();
        let want: BTreeSet<_> = formal::reads(model(&releases), model(&own)).0.into_iter().map(|q| format!("{q:?}")).collect();
        assert_eq!(got, want, "own {own:?}, releases {releases:?}");
        spared += releases.iter().filter(|m| found.releases.contains_key(&format!("{}@{}", m.name, m.version))).flat_map(|m| m.test_dependencies.keys()).filter(|n| !found.requests.iter().any(|q| q.name == **n)).count();

        // The graph that is locked: of each can the largest version that is asked for.
        let chosen = rack_registry::wanted_of(&found.requests);
        let graph: Vec<Manifest> = releases.into_iter().filter(|m| chosen.get(&m.name) == Some(&m.version)).collect();
        let cans: Vec<LockedCan> = graph.iter().map(|m| LockedCan { name: m.name.clone(), version: m.version.clone(), archive_sha256: String::new(), dependencies: m.asks(ReadFrom::Registry) }).collect();
        for can in &cans {
            let got = rack_project::label(&cans, &own.iter().collect::<Vec<_>>(), &can.name);
            let want = match got {
                Label::Direct => formal::Label::Direct,
                Label::Transitive => formal::Label::Transitive,
                Label::Build => formal::Label::Build,
                Label::Test => formal::Label::Test,
            };
            assert_eq!(formal::label(model(&graph), model(&own), can.name.clone()), want, "{}: own {own:?}, graph {graph:?}", can.name);
            *seen.entry(got).or_default() += 1;
        }
    }
    for label in [Label::Direct, Label::Transitive, Label::Build, Label::Test] {
        assert!(seen.get(&label).copied().unwrap_or(0) > 1000, "{label} came up {:?} times: the cases do not exercise it", seen.get(&label));
    }
    assert!(spared > 1000, "{spared} cans of another crate's tests were left out: the cases do not exercise it");
}
