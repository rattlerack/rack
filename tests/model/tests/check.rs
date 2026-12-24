//! rack check's decisions (`rack_project`) against the Lean model it follows
//! (`formal/RackFormal/Check.lean`), run through the Rust package lungo generates from it.

use rack_model::check as formal;
use rack_project::{Answer, CheckFacts, CheckPlan, Of, PartAction, PartFacts, Reason, Said};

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

/// Every combination of the four parts' facts.
#[test]
fn check_model_agrees() {
    let part = |bits: u32| PartFacts { present: bits & 1 != 0, sealed: bits & 2 != 0, fits: bits & 4 != 0, intact: bits & 8 != 0 };
    for bits in 0..1 << 16 {
        let f = CheckFacts { shared: part(bits), project: part(bits >> 4), tests: part(bits >> 8), shipped: part(bits >> 12) };
        let m = formal::decide(formal::Facts { shared: model_part(f.shared), project: model_part(f.project), tests: model_part(f.tests), shipped: model_part(f.shipped) });
        let want = CheckPlan { shared: action_of(&m.shared), project: action_of(&m.project), tests: action_of(&m.tests), shipped: action_of(&m.shipped) };
        assert_eq!(rack_project::decide_check(f), want, "{f:?}");
    }
}

fn model_answer(a: Answer) -> formal::Answer {
    match a {
        Answer::Passed => formal::Answer::Passed,
        Answer::NoTests => formal::Answer::NoTests,
        Answer::NoName => formal::Answer::NoName,
        Answer::DoesNotCompile => formal::Answer::DoesNotCompile,
        Answer::DoesNotProve => formal::Answer::DoesNotProve,
        Answer::Unclear => formal::Answer::Unclear,
        Answer::NotRun => formal::Answer::NotRun,
    }
}

fn of(o: &formal::Of) -> Of {
    match o {
        formal::Of::WithTests => Of::WithTests,
        formal::Of::Shipped => Of::Shipped,
    }
}

/// Every pair of the two trials' answers.
#[test]
fn what_a_check_says_agrees() {
    let all = [Answer::Passed, Answer::NoTests, Answer::NoName, Answer::DoesNotCompile, Answer::DoesNotProve, Answer::Unclear, Answer::NotRun];
    for tests in all {
        assert_eq!(rack_project::goes_on(tests), formal::goes_on(model_answer(tests)), "{tests:?}");
        for shipped in all {
            let want = match formal::say(model_answer(tests), model_answer(shipped)) {
                formal::Said::NoOpenGoals => Said::NoOpenGoals,
                formal::Said::NoSuchName => Said::NoSuchName,
                formal::Said::DoesNotCompile { of: o } => Said::DoesNotCompile(of(&o)),
                formal::Said::DoesNotProve { of: o } => Said::DoesNotProve(of(&o)),
                formal::Said::CannotTell => Said::CannotTell,
            };
            assert_eq!(rack_project::say(tests, shipped), want, "{tests:?} {shipped:?}");
        }
    }
}
