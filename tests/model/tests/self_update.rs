//! rack's decisions about its own releases and about a promoted toolchain (`rack_release`) against the Lean models they follow
//! (`formal/RackFormal/SelfUpdate.lean` and `Promotions.lean`), run through the Rust package lungo generates from them.

use lungo::Nat;
use rack_model::{promotions, self_update as formal};
use rack_release::{Act, CheckState, Here, INTERVAL, Moment, Setting, UpdateVerdict, Version};

mod go_rand;
mod versions;
use go_rand::Pcg;
use versions::model_plain;

fn model_setting(s: Setting) -> formal::Setting {
    formal::Setting { released: s.released, ci: s.ci, off: s.off, looks: s.looks }
}

fn model_state(s: CheckState) -> formal::State {
    formal::State { checked_at: Nat::from(s.checked_at), notified_at: Nat::from(s.notified_at), latest: s.latest.map(model_plain) }
}

/// Commands at times around the day's edges, from random states, under every setting: whether each
/// starts a check, what it tells and the states it leaves; and the update from every version drawn
/// to every other.
#[test]
fn self_update_model_agrees() {
    let mut r = Pcg::new(8, 7);
    let version = |r: &mut Pcg| Version { major: r.int_n(3) as u64, minor: r.int_n(3) as u64, patch: r.int_n(3) as u64 };
    let (mut started, mut told, mut installed) = (0, 0, 0);
    for run in 0..300 {
        let base = 1_000_000 + r.int_n(1000) as u64;
        // A time near `base`, or near a day before or after it.
        let time = |r: &mut Pcg| base + INTERVAL * r.int_n(3) as u64 + r.int_n(3) as u64 - INTERVAL - 1;
        for bits in 0..16u8 {
            let s = Setting { released: bits & 1 != 0, ci: bits & 2 != 0, off: bits & 4 != 0, looks: bits & 8 != 0 };
            let st = CheckState { checked_at: if r.int_n(5) == 0 { 0 } else { time(&mut r) }, notified_at: time(&mut r), latest: (r.int_n(5) != 0).then(|| version(&mut r)) };
            let (now, current, published) = (time(&mut r), version(&mut r), version(&mut r));
            let at = format!("run {run}: {s:?} {st:?} {current} at {now}");
            assert_eq!(rack_release::allowed(s), formal::allowed(model_setting(s)), "{at}");
            let (starts, next) = rack_release::start(s, st, now);
            assert_eq!((starts, model_state(next)), formal::start(model_setting(s), model_state(st), Nat::from(now)), "{at}: start");
            let (tells, next) = rack_release::tell(s, st, current, now);
            assert_eq!((tells.map(model_plain), model_state(next)), formal::tell(model_setting(s), model_state(st), model_plain(current), Nat::from(now)), "{at}: tell");
            let verdict = match formal::decide_update(model_plain(current), model_plain(published)) {
                formal::UpdateVerdict::Install => UpdateVerdict::Install,
                formal::UpdateVerdict::Keep => UpdateVerdict::Keep,
            };
            assert_eq!(rack_release::decide_update(current, published), verdict, "{current} to {published}");
            started += usize::from(starts);
            told += usize::from(tells.is_some());
            installed += usize::from(verdict == UpdateVerdict::Install);
        }
    }
    assert!(started > 100 && told > 20 && installed > 1000, "every outcome is drawn: {started} {told} {installed}");
}

/// Each command with every pair of toolchains, the user's and the promoted one, with and without each: what it does about the promoted one, and
/// whether it tells of it.
#[test]
fn promoted_toolchain_model_agrees() {
    let of = |v: u64| Version { major: 0, minor: v, patch: 0 };
    let some = [None, Some(of(1)), Some(of(2)), Some(of(10))];
    let model_version = |v: Option<Version>| v.map(model_plain);
    let (mut acts, mut told) = (std::collections::BTreeMap::new(), 0);
    for own in some {
        for promoted in some {
            for declined in some {
                for bits in 0..8u8 {
                    let (withdrawn, terminal, yes) = (bits & 1 != 0, bits & 2 != 0, bits & 4 != 0);
                    let h = Here { own, withdrawn, promoted, declined };
                    let model = || promotions::Here { own: model_version(own), withdrawn, promoted: model_version(promoted), declined: model_version(declined) };
                    assert_eq!(rack_release::offered(h).map(model_plain), promotions::offered(model()), "{h:?}");
                    for (m, formal_moment) in [(Moment::Setup, promotions::Moment::Setup), (Moment::Init, promotions::Moment::Init), (Moment::Update, promotions::Moment::Update), (Moment::Other, promotions::Moment::Other)] {
                        let got = rack_release::act(m, terminal, yes, h);
                        let want = match promotions::act(formal_moment, terminal, yes, model()) {
                            promotions::Act::Keep => ("keep", None),
                            promotions::Act::Take { toolchain } => ("take", Some(toolchain)),
                            promotions::Act::Ask { toolchain } => ("ask", Some(toolchain)),
                            promotions::Act::Unanswered { toolchain } => ("unanswered", Some(toolchain)),
                            promotions::Act::Stop => ("stop", None),
                        };
                        let got = match got {
                            Act::Keep => ("keep", None),
                            Act::Take(v) => ("take", Some(model_plain(v))),
                            Act::Ask(v) => ("ask", Some(model_plain(v))),
                            Act::Unanswered(v) => ("unanswered", Some(model_plain(v))),
                            Act::Stop => ("stop", None),
                        };
                        assert_eq!(got, want, "{m:?}, at a terminal {terminal}, --yes {yes}: {h:?}");
                        *acts.entry(got.0).or_insert(0) += 1;
                    }
                    for (setting, at, now) in (0..16u8).flat_map(|s| [(s, 0, INTERVAL), (s, 5, INTERVAL), (s, 5, INTERVAL + 5), (s, 9, 8)]) {
                        let s = Setting { released: setting & 1 != 0, ci: setting & 2 != 0, off: setting & 4 != 0, looks: setting & 8 != 0 };
                        let (got, next) = rack_release::tell_promoted(s, at, h, now);
                        assert_eq!((got.map(model_plain), Nat::from(next)), promotions::tell(model_setting(s), Nat::from(at), model(), Nat::from(now)), "{s:?}, told at {at}, now {now}: {h:?}");
                        told += usize::from(got.is_some());
                    }
                }
            }
        }
    }
    assert!(acts.len() == 5 && told > 100, "{acts:?} {told}");
}
