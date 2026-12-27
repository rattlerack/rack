//! rack's decisions about reusing proof results (`rack_project`) against the Lean model they follow
//! (`formal/RackFormal/Proofs.lean`), run through the Rust package lungo generates from it.

use lungo::{List, Nat};
use rack_model::proofs as formal;
use rack_project::{Fault, Harm, ImportFacts, ImportVerdict, Library, Purpose, RecordAction, RecordFacts, Reuse};

mod go_rand;
use go_rand::Pcg;

fn model_record(f: RecordFacts) -> formal::RecordFacts {
    formal::RecordFacts { sealed: f.sealed, intact: f.intact, named: f.named, plain: f.plain }
}

fn fault_of(f: &formal::Fault) -> Fault {
    match f {
        formal::Fault::Changed => Fault::Changed,
        formal::Fault::Misnamed => Fault::Misnamed,
        formal::Fault::NotPlain => Fault::NotPlain,
    }
}

fn record(bits: u32) -> RecordFacts {
    RecordFacts { sealed: bits & 1 != 0, intact: bits & 2 != 0, named: bits & 4 != 0, plain: bits & 8 != 0 }
}

/// Every purpose, with a toolchain that can take results and one that cannot.
#[test]
fn reuse_model_agrees() {
    let purposes = [
        (Purpose::Build, formal::Purpose::Build),
        (Purpose::Check, formal::Purpose::Check),
        (Purpose::Test, formal::Purpose::Test),
        (Purpose::Verify, formal::Purpose::Verify),
        (Purpose::Release, formal::Purpose::Release),
    ];
    for able in [false, true] {
        for (p, m) in purposes.clone() {
            let reuse = formal::reuse(able, m.clone());
            assert_eq!(rack_project::reuse(able, p), Reuse { takes: reuse.takes, adds: reuse.adds }, "{able} {p:?}");
            for (published, kept) in [(false, false), (false, true), (true, false), (true, true)] {
                let want = match formal::library(able, m.clone(), published, kept) {
                    formal::Library::Proved => Library::Proved,
                    formal::Library::Without => Library::Without,
                };
                assert_eq!(rack_project::library(able, p, published, kept), want, "{able} {p:?} {published} {kept}");
            }
        }
    }
}

/// Every combination of a stored record's facts.
#[test]
fn record_model_agrees() {
    for bits in 0..16 {
        let f = record(bits);
        let want = match formal::decide_record(model_record(f)) {
            formal::RecordAction::Offer => RecordAction::Offer,
            formal::RecordAction::Drop { why: formal::Harm::Unfinished } => RecordAction::Drop(Harm::Unfinished),
            formal::RecordAction::Drop { why: formal::Harm::Damaged } => RecordAction::Drop(Harm::Damaged),
            formal::RecordAction::Refuse { why } => RecordAction::Refuse(fault_of(&why)),
        };
        assert_eq!(rack_project::decide_record(f), want, "{f:?}");
    }
}

/// Every combination of a file's facts with every pair of records, and with none and one.
#[test]
fn import_model_agrees() {
    let mut lists = vec![vec![]];
    lists.extend((0..16).map(|a| vec![record(a)]));
    lists.extend((0..256).map(|b| vec![record(b & 15), record(b >> 4)]));
    for bits in 0..8 {
        for records in &lists {
            let f = ImportFacts { asked: bits & 1 != 0, whole: bits & 2 != 0, installed: bits & 4 != 0, records: records.clone() };
            let records: List<formal::RecordFacts> = records.iter().map(|r| model_record(*r)).collect();
            let want = match formal::decide_import(formal::ImportFacts { asked: f.asked, whole: f.whole, installed: f.installed, records }) {
                formal::ImportVerdict::Accept => ImportVerdict::Accept,
                formal::ImportVerdict::OtherFile => ImportVerdict::OtherFile,
                formal::ImportVerdict::Malformed => ImportVerdict::Malformed,
                formal::ImportVerdict::OtherToolchain => ImportVerdict::OtherToolchain,
                formal::ImportVerdict::BadRecord { index, why } => ImportVerdict::BadRecord { index: u64::try_from(&index).unwrap() as usize, why: fault_of(&why) },
            };
            assert_eq!(rack_project::decide_import(&f), want, "{f:?}");
        }
    }
}

/// Random stores, small and near the largest sizes a disk can have.
#[test]
fn room_model_agrees() {
    let mut r = Pcg::new(24, 7);
    for _ in 0..3000 {
        let base = if r.int_n(4) == 0 { u64::MAX - 40 } else { 0 };
        let mut n = || base + r.int_n(40) as u64;
        let (cap, need, free, used, held) = (n(), n(), n(), n(), n());
        let want = formal::budget(Nat::from(cap), Nat::from(need), Nat::from(free), Nat::from(used), Nat::from(held));
        let got = rack_project::budget(cap, need, free, used, held);
        assert_eq!(Nat::from(got), want, "{cap} {need} {free} {used} {held}");
        let sizes: Vec<u64> = (0..r.int_n(8)).map(|_| r.int_n(30) as u64).collect();
        let budget = r.int_n(90) as u64;
        let want = formal::kept(Nat::from(budget), sizes.iter().map(|s| Nat::from(*s)).collect());
        assert_eq!(Nat::from(rack_project::kept(budget, &sizes) as u64), want, "{budget} {sizes:?}");
    }
}
