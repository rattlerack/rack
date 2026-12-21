//! rack's decisions about its own releases (`rack_release`) against the Lean model they follow
//! (`formal/RackFormal/SelfUpdate.lean`), run through the Rust package lungo generates from it.

use lungo::Nat;
use rack_model::project::Version as ModelVersion;
use rack_model::self_update as formal;
use rack_release::{CheckState, INTERVAL, Setting, UpdateVerdict, Version};

mod go_rand;
use go_rand::Pcg;

fn model_version(v: Version) -> ModelVersion {
    ModelVersion { major: Nat::from(v.major), minor: Nat::from(v.minor), patch: Nat::from(v.patch) }
}

fn model_setting(s: Setting) -> formal::Setting {
    formal::Setting { released: s.released, ci: s.ci, off: s.off, looks: s.looks }
}

fn model_state(s: CheckState) -> formal::State {
    formal::State { checked_at: Nat::from(s.checked_at), notified_at: Nat::from(s.notified_at), latest: s.latest.map(model_version) }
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
            assert_eq!((tells.map(model_version), model_state(next)), formal::tell(model_setting(s), model_state(st), model_version(current), Nat::from(now)), "{at}: tell");
            let verdict = match formal::decide_update(model_version(current), model_version(published)) {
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
