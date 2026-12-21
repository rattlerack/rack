//! rack's project decisions (`rack_project`) and the version rule rack checks Bazel against
//! (`rack_registry::wanted_of`) against the Lean model they follow
//! (`formal/RackFormal/Project.lean`), run through the Rust package lungo generates from it.

use lungo::{List, Nat};
use rack_model::project as formal;
use rack_project::{GeneratedState, GeneratedVerdict, LockFacts, LockVerdict};
use rack_registry::Request;

mod go_rand;
use go_rand::Pcg;

const GENERATED_STATES: [GeneratedState; 4] = [GeneratedState::Current, GeneratedState::Stale, GeneratedState::Missing, GeneratedState::Modified];

fn model_generated(s: GeneratedState) -> formal::GeneratedState {
    match s {
        GeneratedState::Current => formal::GeneratedState::Current,
        GeneratedState::Stale => formal::GeneratedState::Stale,
        GeneratedState::Missing => formal::GeneratedState::Missing,
        GeneratedState::Modified => formal::GeneratedState::Modified,
    }
}

fn lock_verdict_of(v: &formal::LockVerdict) -> LockVerdict {
    match v {
        formal::LockVerdict::Fresh => LockVerdict::Fresh,
        formal::LockVerdict::Missing => LockVerdict::Missing,
        formal::LockVerdict::ManifestChanged => LockVerdict::ManifestChanged,
        formal::LockVerdict::SdkChanged => LockVerdict::SdkChanged,
        formal::LockVerdict::GeneratedModified => LockVerdict::GeneratedModified,
        formal::LockVerdict::GeneratedOutdated => LockVerdict::GeneratedOutdated,
        formal::LockVerdict::GeneratedMismatch => LockVerdict::GeneratedMismatch,
    }
}

fn generated_verdict_of(v: &formal::GeneratedVerdict) -> GeneratedVerdict {
    match v {
        formal::GeneratedVerdict::Write => GeneratedVerdict::Write,
        formal::GeneratedVerdict::WriteWithBackup => GeneratedVerdict::WriteWithBackup,
        formal::GeneratedVerdict::Refuse => GeneratedVerdict::Refuse,
    }
}

/// Every combination of facts: decideFresh and decideGenerated.
#[test]
fn freshness_model_agrees() {
    let bools = [false, true];
    let mut n = 0;
    for lock_present in bools {
        for manifest_matches in bools {
            for sdk_matches in bools {
                for generated_in_lock in bools {
                    for module in GENERATED_STATES {
                        for build in GENERATED_STATES {
                            let f = LockFacts { lock_present, manifest_matches, sdk_matches, module, build, generated_in_lock };
                            let v = formal::decide_fresh(formal::LockFacts {
                                lock_present,
                                manifest_matches,
                                sdk_matches,
                                module: model_generated(module),
                                build: model_generated(build),
                                generated_in_lock,
                            });
                            assert_eq!(rack_project::decide_fresh(f), lock_verdict_of(&v), "{f:?}");
                            n += 1;
                        }
                    }
                }
            }
        }
    }
    assert_eq!(n, 256, "compared cases");
    for module in GENERATED_STATES {
        for build in GENERATED_STATES {
            for regen in bools {
                let v = formal::decide_generated(model_generated(module), model_generated(build), regen);
                assert_eq!(rack_project::decide_generated(module, build, regen), generated_verdict_of(&v), "{module} {build} {regen}");
            }
        }
    }
}

fn model_version(s: &str) -> formal::Version {
    let p: Vec<u64> = s.split('.').map(|x| x.parse().unwrap()).collect();
    formal::Version { major: Nat::from(p[0]), minor: Nat::from(p[1]), patch: Nat::from(p[2]) }
}

/// The largest-request rule on random request lists, including versions that only a numeric
/// order tells apart (1.10.0 against 1.9.0).
#[test]
fn wanted_model_agrees() {
    let mut r = Pcg::new(5, 11);
    let names = ["rt_a", "rt_b", "rt_c"];
    let parts = ["0", "1", "2", "9", "10"];
    for run in 0..3000 {
        let mut reqs = Vec::new();
        let mut model = Vec::new();
        for _ in 0..r.int_n(8) {
            let name = r.pick(&names).to_string();
            let v = format!("{}.{}.{}", r.pick(&parts), r.pick(&parts), r.pick(&parts));
            model.push(formal::Request { name: name.clone(), version: model_version(&v) });
            reqs.push(Request { name, version: v, by: "x".into() });
        }
        let got = rack_registry::wanted_of(&reqs);
        for name in names.iter().chain(&["rt_none"]) {
            let want = formal::wanted(List(model.clone()), name.to_string());
            let at = format!("run {run}, {reqs:?}, {name}");
            assert_eq!(got.get(*name).map(|v| model_version(v)), want, "{at}");
        }
    }
}
