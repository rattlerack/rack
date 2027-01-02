//! rack's decisions about installed programs (`rack_programs`) against the Lean model they follow
//! (`formal/RackFormal/Programs.lean`), run through the Rust package lungo generates from it.

use std::collections::BTreeMap;

use lungo::{List, Nat};
use rack_model::catalog::Status as ModelStatus;
use rack_model::programs as formal;
use rack_programs::{Act, Asked, At, Builder, Caller, Choice, Folder, Leave, Release, Signs, Standing, Toolchain, Used, Why, act, builder, goes, pick, profiled, revoked, tell, used};
use rack_release::INTERVAL;
use rack_schema::Version;
use rack_trust::Status;

mod go_rand;
mod versions;
use go_rand::Pcg;
use versions::{model_plain, model_version};

const STATES: [Status; 3] = [Status::Active, Status::Yanked, Status::Revoked];

fn model_state(s: Status) -> ModelStatus {
    match s {
        Status::Active => ModelStatus::Active,
        Status::Yanked => ModelStatus::Yanked,
        Status::Revoked => ModelStatus::Revoked,
    }
}

fn model_release(r: &Release) -> formal::Release {
    let toolchains = r.toolchains.iter().map(|t| formal::Toolchain { id: model_plain(t.id), state: model_state(t.state), here: t.here, promoted: t.promoted }).collect();
    formal::Release { version: model_version(&r.version), state: model_state(r.state), toolchains }
}

/// Every version asked for, and none, of random lists of releases and their toolchains.
#[test]
fn programs_model_agrees_on_what_is_taken() {
    let mut r = Pcg::new(27, 12);
    let id = |r: &mut Pcg| rack_release::Version { major: r.int_n(2) as u64, minor: r.int_n(2) as u64, patch: r.int_n(3) as u64 };
    let version = |r: &mut Pcg| Version::of(&format!("{}{}", id(r), r.pick(&["", "", "-rc.2", "-rc.10", "+a"])));
    let mut outcomes = BTreeMap::new();
    for _ in 0..10_000 {
        let releases: Vec<Release> = (0..r.int_n(5))
            .map(|_| Release {
                version: version(&mut r),
                state: r.pick(&STATES),
                toolchains: (0..r.int_n(4)).map(|_| Toolchain { id: id(&mut r), state: r.pick(&STATES), here: r.int_n(4) != 0, promoted: r.int_n(3) != 0 }).collect(),
            })
            .collect();
        let asked = (r.int_n(2) == 0).then(|| version(&mut r));
        let given = (r.int_n(4) == 0).then(|| id(&mut r));
        let mut alone = None;
        let want = match formal::pick(asked.as_ref().map(model_version), given.map(model_plain), releases.iter().map(model_release).collect()) {
            formal::Choice::Take { version, toolchain } => Ok((version, toolchain)),
            formal::Choice::Refuse { why } => Err(match why {
                formal::Why::Unlisted => "unlisted",
                formal::Why::Yanked => "yanked",
                formal::Why::Revoked => "revoked",
                formal::Why::NoneActive => "none active",
                formal::Why::PreReleasesAlone { newest } => { alone = Some(newest); "pre-releases alone" }
                formal::Why::NoToolchain => "no toolchain",
            }),
        };
        let got = match pick(asked.clone(), given, &releases) {
            Choice::Take { version, toolchain } => Ok((model_version(&version), model_plain(toolchain))),
            Choice::Refuse(why) => Err(match why {
                Why::Unlisted => "unlisted",
                Why::Yanked => "yanked",
                Why::Revoked => "revoked",
                Why::NoneActive => "none active",
                Why::PreReleasesAlone(newest) => {
                    assert_eq!(alone.take(), Some(model_version(&newest)), "{releases:?}");
                    "pre-releases alone"
                }
                Why::NoToolchain => "no toolchain",
            }),
        };
        assert_eq!(got, want, "{asked:?} with {given:?} of {releases:?}");
        *outcomes.entry(format!("{:?}", got.err())).or_insert(0) += 1;
    }
    assert!(outcomes.len() == 7 && outcomes.values().all(|n| *n > 50), "every outcome is drawn: {outcomes:?}");
}

/// Every combination of what is there and what is asked for.
#[test]
fn programs_model_agrees_on_what_is_done() {
    let version = |patch: u64| Version::of(&format!("1.0.{patch}"));
    let plain = |patch: u64| rack_release::Version { major: 0, minor: 1, patch };
    for bits in 0..1u32 << 10 {
        let on = |n: u32| bits & (1 << n) != 0;
        let a = Asked { version: version(1), toolchain: on(8).then(|| plain(1)), project: on(0), prove: on(1), anew: on(2) };
        let s = Standing { version: version(u64::from(on(3))), toolchain: plain(u64::from(on(9))), published: on(4), whole: on(5), proved: on(6), revoked: on(7) };
        let asked = || formal::Asked { version: model_version(&a.version), toolchain: a.toolchain.map(model_plain), project: a.project, prove: a.prove, anew: a.anew };
        let standing = formal::Standing { version: model_version(&s.version), toolchain: model_plain(s.toolchain), published: s.published, whole: s.whole, proved: s.proved, revoked: s.revoked };
        for (place, model_place) in [(At::Nothing, formal::At::Nothing), (At::Ours, formal::At::Ours), (At::Other, formal::At::Other)] {
            for (there, model_there) in [(None, None), (Some(&s), Some(standing.clone()))] {
                let want = match formal::act(model_there, model_place.clone(), asked()) {
                    formal::Act::Refuse => Act::Refuse,
                    formal::Act::Keep => Act::Keep,
                    formal::Act::Build => Act::Build,
                };
                assert_eq!(act(there, place, &a), want, "{there:?} {place:?} {a:?}");
            }
        }
    }
    for bits in 0..1u8 << 5 {
        let on = |n: u8| bits & (1 << n) != 0;
        let signs = Signs { seen: on(0), busy: on(1), refuses: on(2), hidden: on(3) };
        let is = formal::used(formal::Signs { seen: on(0), busy: on(1), refuses: on(2), hidden: on(3) });
        let want = match is {
            formal::Used::Idle => Used::Idle,
            formal::Used::Runs => Used::Runs,
            formal::Used::Untold => Used::Untold,
        };
        assert_eq!(used(signs), want, "{signs:?}");
        assert_eq!(goes(Folder { current: on(4), used: want }), formal::goes(formal::Folder { current: on(4), used: is }), "{} {signs:?}", on(4));
    }
}

/// Every caller, and all that there is to know of a profile.
#[test]
fn programs_model_agrees_on_the_systems_place() {
    for bits in 0..1u8 << 3 {
        let on = |n: u8| bits & (1 << n) != 0;
        let want = match formal::builder(formal::Caller { root: on(0), behind: on(1) }) {
            formal::Builder::Nobody => Builder::Nobody,
            formal::Builder::Person => Builder::Person,
            formal::Builder::Root => Builder::Root,
        };
        assert_eq!(builder(Caller { root: on(0), behind: on(1) }), want, "{bits:b}");
        assert_eq!(profiled(Leave { asked: on(0), restricts: on(1), closed: on(2) }), formal::profiled(formal::Leave { asked: on(0), restricts: on(1), closed: on(2) }), "{bits:b}");
    }
}

/// Every list of up to three parts, and every reader at the times about a day's end.
#[test]
fn programs_model_agrees_on_what_is_told() {
    let states: Vec<Option<Status>> = STATES.into_iter().map(Some).chain([None]).collect();
    let mut lists: Vec<Vec<Option<Status>>> = vec![vec![]];
    for from in 0..=2 {
        let longer: Vec<_> = lists.iter().filter(|l| l.len() == from).flat_map(|l| states.iter().map(move |s| [&l[..], &[*s]].concat())).collect();
        lists.extend(longer);
    }
    for list in &lists {
        let model: List<Option<ModelStatus>> = list.iter().map(|s| s.map(model_state)).collect();
        assert_eq!(revoked(list.iter().copied()), formal::revoked(model), "{list:?}");
    }
    let base = 1_000_000;
    for (reads, found) in [(false, false), (false, true), (true, false), (true, true)] {
        for told_at in [0, base] {
            for now in [0, base - 1, base, base + 1, base + INTERVAL - 1, base + INTERVAL, base + INTERVAL + 1] {
                let (says, at) = tell(reads, found, told_at, now);
                assert_eq!((says, Nat::from(at)), formal::tell(reads, found, Nat::from(told_at), Nat::from(now)), "{reads} {found} {told_at} {now}");
            }
        }
    }
}
