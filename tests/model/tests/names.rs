//! What a name leads to (`rack_source::settle`) against the Lean model it follows (`formal/RackFormal/Names.lean`), run through
//! the Rust package lungo generates from it.

use rack_model::names as formal;
use rack_source::settle::{Finds, There, beside, brought, either_there, imported, nearer};

fn model(f: &Finds<u32>) -> formal::Finds {
    match f {
        Finds::Nothing => formal::Finds::Nothing,
        Finds::Sure(a) => formal::Finds::Sure { item: (*a).into() },
        Finds::Maybe(a) => formal::Finds::Maybe { item: (*a).into() },
        Finds::Unclear => formal::Finds::Unclear,
    }
}

fn there(t: There) -> formal::There {
    match t {
        There::No => formal::There::No,
        There::Perhaps => formal::There::Perhaps,
        There::Surely => formal::There::Surely,
    }
}

/// Every two places, by whether they have something.
#[test]
fn what_is_there_agrees() {
    let all = [There::No, There::Perhaps, There::Surely];
    for a in all {
        for b in all {
            assert_eq!(there(either_there(a, b)), formal::either_there(there(a), there(b)), "{a:?} nearer than {b:?}");
        }
    }
}

/// Every two finds, of one item and of two.
#[test]
fn what_a_name_leads_to_agrees() {
    let all = [Finds::Nothing, Finds::Unclear, Finds::Sure(0), Finds::Sure(1), Finds::Maybe(0), Finds::Maybe(1)];
    for a in &all {
        assert_eq!(a.clone().told().map(Into::into), formal::told(model(a)), "{a:?}");
        assert_eq!(model(&a.clone().if_there()), formal::if_there(model(a)), "{a:?}");
        assert_eq!(there(a.there()), formal::there(model(a)), "{a:?}");
        for (one, two) in [(false, false), (false, true), (true, false), (true, true)] {
            assert_eq!(model(&imported(a.clone(), one, two)), formal::imported(model(a), one, two), "{a:?} {one} {two}");
        }
        for b in &all {
            for waits in [false, true] {
                assert_eq!(model(&brought(a, waits, b.clone())), formal::brought(model(a), waits, model(b)), "{b:?} by {a:?} {waits}");
            }
            assert_eq!(model(&nearer(a.clone(), b.clone())), formal::nearer(model(a), model(b)), "{a:?} nearer than {b:?}");
            assert_eq!(model(&beside(a.clone(), b.clone())), formal::beside(model(a), model(b)), "{a:?} beside {b:?}");
        }
    }
}
