//! What a name leads to (`rack_source::settle`) against the Lean model it follows (`formal/RackFormal/Names.lean`), run through
//! the Rust package lungo generates from it.

use rack_model::names as formal;
use rack_source::settle::{Finds, beside, nearer};

fn model(f: &Finds<u32>) -> formal::Finds {
    match f {
        Finds::Nothing => formal::Finds::Nothing,
        Finds::Sure(a) => formal::Finds::Sure { item: (*a).into() },
        Finds::Maybe(a) => formal::Finds::Maybe { item: (*a).into() },
        Finds::Unclear => formal::Finds::Unclear,
    }
}

/// Every two finds, of one item and of two.
#[test]
fn what_a_name_leads_to_agrees() {
    let all = [Finds::Nothing, Finds::Unclear, Finds::Sure(0), Finds::Sure(1), Finds::Maybe(0), Finds::Maybe(1)];
    for a in &all {
        assert_eq!(a.clone().told().map(Into::into), formal::told(model(a)), "{a:?}");
        for b in &all {
            assert_eq!(model(&nearer(a.clone(), b.clone())), formal::nearer(model(a), model(b)), "{a:?} nearer than {b:?}");
            assert_eq!(model(&beside(a.clone(), b.clone())), formal::beside(model(a), model(b)), "{a:?} beside {b:?}");
        }
    }
}
