//! rack fmt's decisions (`rack_project`) against the Lean model they follow
//! (`formal/RackFormal/Layout.lean`), run through the Rust package lungo generates from it.

use rack_model::layout as formal;
use rack_project::{Given, LayoutAction, LayoutFacts};

const ACTIONS: [(LayoutAction, formal::Action); 5] = [
    (LayoutAction::Leave, formal::Action::Leave),
    (LayoutAction::Write, formal::Action::Write),
    (LayoutAction::Name, formal::Action::Name),
    (LayoutAction::Refuse, formal::Action::Refuse),
    (LayoutAction::Moved, formal::Action::Moved),
];

#[test]
fn layout_model_agrees_on_every_file() {
    for (given, model) in [(Given::Nothing, formal::Given::Nothing), (Given::Same, formal::Given::Same), (Given::Other, formal::Given::Other)] {
        for (check, as_read) in [(false, false), (false, true), (true, false), (true, true)] {
            let want = formal::decide(formal::Facts { given: model.clone(), check, as_read });
            let got = rack_project::decide_layout(LayoutFacts { given, check, as_read });
            assert!(ACTIONS.iter().any(|(ours, theirs)| *ours == got && *theirs == want), "{given:?} {check} {as_read}: {got:?}");
        }
    }
}

#[test]
fn layout_model_agrees_on_what_passes() {
    let mut lists: Vec<Vec<usize>> = vec![vec![]];
    for a in 0..ACTIONS.len() {
        lists.push(vec![a]);
        lists.extend((0..ACTIONS.len()).map(|b| vec![a, b]));
    }
    for list in lists {
        let ours: Vec<LayoutAction> = list.iter().map(|i| ACTIONS[*i].0).collect();
        let theirs: Vec<formal::Action> = list.iter().map(|i| ACTIONS[*i].1.clone()).collect();
        assert_eq!(rack_project::layout_passes(&ours), formal::passes(theirs.into()), "{ours:?}");
    }
}
