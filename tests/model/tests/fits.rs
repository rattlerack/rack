//! rack's decisions about releases that were checked with other toolchains (`rack_registry::fit`, `Asker::takes`, `proposed` and `update`)
//! against the Lean model they follow (`formal/RackFormal/Fits.lean`), run through the Rust package lungo generates from it: on 20,000
//! generated lists of releases, drawn from a random source of fixed seed.

use std::collections::HashSet;

use rack_model::{catalog, fits as formal};
use rack_registry::{Asker, Check, Fit, Offered, fit, proposed, update};
use rack_schema::Version;
use rack_trust::Status;

mod go_rand;
mod versions;
use go_rand::Pcg;
use versions::model_version;

const TOOLCHAINS: [&str; 4] = ["0.2.0", "0.9.0", "0.10.0", "0.33.440"];
const VERSIONS: [&str; 7] = ["0.9.0", "1.0.0-rc.2", "1.0.0-rc.10", "1.0.0", "1.2.0", "1.10.0", "2.0.0"];

fn checks(g: &mut Pcg) -> Vec<Check> {
    (0..g.int_n(4)).map(|_| Check { toolchain: Version::of(g.pick(&TOOLCHAINS)), state: g.pick(&[Status::Active, Status::Active, Status::Yanked, Status::Revoked]) }).collect()
}

fn model_checks(all: &[Check]) -> lungo::List<formal::Check> {
    let state = |s| match s {
        Status::Active => catalog::Status::Active,
        Status::Yanked => catalog::Status::Yanked,
        Status::Revoked => catalog::Status::Revoked,
    };
    all.iter().map(|c| formal::Check { toolchain: model_version(&c.toolchain), state: state(c.state) }).collect()
}

fn model_fit(f: &Fit) -> formal::Fit {
    match f {
        Fit::Same => formal::Fit::Same,
        Fit::Older(v) => formal::Fit::Older { toolchain: model_version(v) },
        Fit::Newer(v) => formal::Fit::Newer { toolchain: model_version(v) },
        Fit::Unchecked => formal::Fit::Unchecked,
    }
}

#[test]
fn model_agrees_on_what_is_taken_and_proposed() {
    let mut g = Pcg::new(2, 27);
    let (mut fits, mut given, mut others) = (HashSet::new(), 0, 0);
    for i in 0..20_000 {
        let running = Version::of(g.pick(&TOOLCHAINS));
        // A can has each version once.
        let mut left = VERSIONS.to_vec();
        let all: Vec<(&str, Vec<Check>)> = (0..g.int_n(5)).map(|_| (left.remove(g.int_n(left.len())), checks(&mut g))).collect();
        let mut offered = vec![];
        for (version, checks) in &all {
            let got = fit(&running, checks);
            assert_eq!(model_fit(&got), formal::fit(model_version(&running), model_checks(checks)), "case {i}: {running} and {checks:?}");
            for (asker, model) in [(Asker::User, formal::Asker::User), (Asker::Registry, formal::Asker::Registry)] {
                assert_eq!(asker.takes(&got), formal::taken(model, model_fit(&got)), "case {i}: {asker:?} and {got:?}");
            }
            fits.insert(std::mem::discriminant(&got));
            offered.push(Offered { version, fit: got });
        }
        let releases = || all.iter().map(|(v, checks)| formal::Release { version: model_version(&Version::of(v)), checks: model_checks(checks) }).collect();
        let read = |v: Option<&str>| v.map(|v| model_version(&Version::of(v)));
        let got = proposed(&offered);
        assert_eq!(read(got), formal::proposed(model_version(&running), releases()), "case {i}: {running} and {all:?}");
        given += usize::from(got.is_some());
        let current = g.pick(&VERSIONS);
        let got = update(current, &offered);
        assert_eq!(read(got), formal::update(model_version(&Version::of(current)), model_version(&running), releases()), "case {i}: from {current}, {running} and {all:?}");
        others += usize::from(got.is_some_and(|v| offered.iter().any(|o| o.version == v && matches!(o.fit, Fit::Newer(_)))));
    }
    assert!(fits.len() == 4 && given > 1000 && others > 100, "{} fits, {given} proposed, {others} updates to what a newer toolchain alone checked", fits.len());
}
