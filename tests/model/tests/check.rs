//! rack check's decision (`rack_project`) against the Lean model it follows
//! (`formal/RackFormal/Check.lean`), run through the Rust package lungo generates from it.

use rack_model::check as formal;
use rack_project::{CheckFacts, CheckPlan, PartAction, PartFacts, Reason};

fn model_part(f: PartFacts) -> formal::PartFacts {
    formal::PartFacts { present: f.present, sealed: f.sealed, fits: f.fits, intact: f.intact }
}

fn action_of(a: &formal::PartAction) -> PartAction {
    match a {
        formal::PartAction::Use => PartAction::Use,
        formal::PartAction::Make => PartAction::Make,
        formal::PartAction::Remake { why } => PartAction::Remake(match why {
            formal::Reason::Unfinished => Reason::Unfinished,
            formal::Reason::Outdated => Reason::Outdated,
            formal::Reason::Damaged => Reason::Damaged,
        }),
    }
}

/// Every combination of the three parts' facts.
#[test]
fn check_model_agrees() {
    let part = |bits: u32| PartFacts { present: bits & 1 != 0, sealed: bits & 2 != 0, fits: bits & 4 != 0, intact: bits & 8 != 0 };
    for bits in 0..1 << 12 {
        let f = CheckFacts { shared: part(bits), project: part(bits >> 4), cache: part(bits >> 8) };
        let m = formal::decide(formal::Facts { shared: model_part(f.shared), project: model_part(f.project), cache: model_part(f.cache) });
        let want = CheckPlan { shared: action_of(&m.shared), project: action_of(&m.project), cache: action_of(&m.cache) };
        assert_eq!(rack_project::decide_check(f), want, "{f:?}");
    }
}
