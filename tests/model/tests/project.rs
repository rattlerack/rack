//! rack's project decisions (`rack_project`) and the version rule rack checks Bazel against
//! (`rack_registry::wanted_of`) against the Lean model they follow
//! (`formal/RackFormal/Project.lean`), run through the Rust package lungo generates from it.

use lungo::List;
use rack_model::project as formal;
use rack_project::{GeneratedState, GeneratedVerdict, LockFacts, LockVerdict, MemberFacts};
use rack_registry::Request;
use rack_schema::Version;
use rack_schema::version::{newest, update};

mod go_rand;
mod versions;
use go_rand::Pcg;
use versions::{VERSIONS, model_of, model_version};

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
        formal::LockVerdict::MembersChanged => LockVerdict::MembersChanged,
        formal::LockVerdict::ManifestChanged { folder } => LockVerdict::ManifestChanged(folder.clone()),
        formal::LockVerdict::ToolchainChanged => LockVerdict::ToolchainChanged,
        formal::LockVerdict::GeneratedModified { folder } => LockVerdict::GeneratedModified(folder.clone()),
        formal::LockVerdict::GeneratedOutdated { folder } => LockVerdict::GeneratedOutdated(folder.clone()),
        formal::LockVerdict::GeneratedMismatch { folder } => LockVerdict::GeneratedMismatch(folder.clone()),
    }
}

fn generated_verdict_of(v: &formal::GeneratedVerdict) -> GeneratedVerdict {
    match v {
        formal::GeneratedVerdict::Write => GeneratedVerdict::Write,
        formal::GeneratedVerdict::WriteWithBackup => GeneratedVerdict::WriteWithBackup,
        formal::GeneratedVerdict::Refuse => GeneratedVerdict::Refuse,
    }
}

/// decideFresh over every combination of the lock's facts and of two members' facts, and
/// decideGenerated over every pair of files.
#[test]
fn freshness_model_agrees() {
    let bools = [false, true];
    let mut members = Vec::new();
    for manifest_matches in bools {
        for generated_in_lock in bools {
            for module in GENERATED_STATES {
                for build in GENERATED_STATES {
                    members.push((manifest_matches, module, build, generated_in_lock));
                }
            }
        }
    }
    let mut n = 0;
    for lock_present in bools {
        for members_match in bools {
            for toolchain_matches in bools {
                for a in &members {
                    for b in &members {
                        let facts: Vec<MemberFacts> = [("a", a), ("b", b)]
                            .into_iter()
                            .map(|(folder, &(manifest_matches, module, build, generated_in_lock))| MemberFacts { folder: folder.into(), manifest_matches, module, build, generated_in_lock })
                            .collect();
                        let model = facts
                            .iter()
                            .map(|m| formal::MemberFacts {
                                folder: m.folder.clone(),
                                manifest_matches: m.manifest_matches,
                                module: model_generated(m.module),
                                build: model_generated(m.build),
                                generated_in_lock: m.generated_in_lock,
                            })
                            .collect();
                        let f = LockFacts { lock_present, members_match, toolchain_matches, members: facts };
                        let v = formal::decide_fresh(formal::LockFacts { lock_present, members_match, toolchain_matches, members: List(model) });
                        assert_eq!(rack_project::decide_fresh(&f), lock_verdict_of(&v), "{f:?}");
                        n += 1;
                    }
                }
            }
        }
    }
    assert_eq!(n, 8 * 64 * 64, "compared cases");
    for module in GENERATED_STATES {
        for build in GENERATED_STATES {
            for regen in bools {
                let v = formal::decide_generated(List(vec![model_generated(module), model_generated(build)]), regen);
                assert_eq!(rack_project::decide_generated(&[module, build], regen), generated_verdict_of(&v), "{module} {build} {regen}");
            }
        }
    }
}

/// The order of every two versions, and whether the one gives a request for the other; and of every three what is the newest, and what an
/// update takes from each.
#[test]
fn version_model_agrees() {
    let all: Vec<Version> = VERSIONS.iter().map(|v| Version::of(v)).collect();
    let (mut before, mut given) = (0, 0);
    for a in &all {
        for b in &all {
            assert_eq!(a <= b, formal::version::le(model_version(a), model_version(b)), "{a} <= {b}");
            assert_eq!(a.gives(b), formal::version::gives(model_version(a), model_version(b)), "{a} gives {b}");
            before += usize::from(a < b);
            given += usize::from(a.gives(b));
        }
    }
    assert!(before > 100 && given > 40, "{before} {given}");
    let read = |v: Option<&str>| v.map(model_of);
    for a in VERSIONS {
        for b in VERSIONS {
            for c in VERSIONS {
                let some = [a, b, c];
                let model = || some.iter().map(|v| model_of(v)).collect::<List<_>>();
                assert_eq!(read(newest(some.iter().copied())), formal::newest(model()), "{some:?}");
                assert_eq!(read(update(a, some[1..].iter().copied())), formal::update(model_of(a), some[1..].iter().map(|v| model_of(v)).collect()), "from {a}: {b}, {c}");
            }
        }
    }
    assert_eq!((newest(std::iter::empty()), formal::newest(List(vec![]))), (None, None));
}

/// The largest-request rule on random request lists, including versions that only a numeric
/// order tells apart (1.10.0 against 1.9.0) and pre-releases, and the request that what is picked does not give.
#[test]
fn wanted_model_agrees() {
    let mut r = Pcg::new(5, 11);
    let names = ["a", "b", "c"];
    let parts = ["0", "1", "2", "9", "10"];
    let mut unmet = 0;
    for run in 0..3000 {
        let mut reqs = Vec::new();
        let mut model = Vec::new();
        for _ in 0..r.int_n(8) {
            let name = r.pick(&names).to_string();
            let v = if r.int_n(2) == 0 { r.pick(&VERSIONS).to_string() } else { format!("{}.{}.{}", r.pick(&parts), r.pick(&parts), r.pick(&parts)) };
            model.push(formal::Request { name: name.clone(), version: model_of(&v) });
            reqs.push(Request { name, version: v, by: "x".into() });
        }
        let got = rack_registry::wanted_of(&reqs);
        for name in names.iter().chain(&["none"]) {
            let want = formal::wanted(List(model.clone()), name.to_string());
            let at = format!("run {run}, {reqs:?}, {name}");
            assert_eq!(got.get(*name).map(|v| model_of(v)), want, "{at}");
            let not = rack_registry::unmet_of(&reqs, name).map(|(_, r)| formal::Request { name: r.name.clone(), version: model_of(&r.version) });
            unmet += usize::from(not.is_some());
            assert_eq!(not, formal::unmet(List(model.clone()), name.to_string()), "{at}");
        }
    }
    assert!(unmet > 500, "{unmet}");
}
