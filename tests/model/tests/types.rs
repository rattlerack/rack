//! rack lsp's decisions about a toolchain's rattle-names (`rack_lsp::typing::decide`) against the Lean model they follow
//! (`formal/RackFormal/Types.lean`), run through the Rust package lungo generates from it.

use rack_lsp::typing::decide::{Event, Facts, Item, Life, Shown, TOO_MANY, asks, shown, step, usable};
use rack_model::types as formal;

fn life(l: Life) -> formal::Life {
    match l {
        Life::On => formal::Life::On,
        Life::Off => formal::Life::Off,
    }
}

/// All that can be known of a place.
#[test]
fn what_is_shown_agrees() {
    for bits in 0..128 {
        let on = |n: u32| bits & (1 << n) != 0;
        let f = Facts { settled: on(0), says: on(1), fits: on(2), current: on(3), headers_now: on(4), doubt: on(5), agrees: on(6) };
        let model = || formal::Facts {
            names: if f.settled { formal::Names::Settled } else { formal::Names::Nothing },
            program: if f.says { formal::Program::Says } else { formal::Program::Nothing },
            fits: f.fits,
            current: f.current,
            headers_now: f.headers_now,
            doubt: f.doubt,
            agrees: f.agrees,
        };
        let want = formal::shown(model());
        let item = match want.item {
            formal::Item::None => Item::None,
            formal::Item::OfNames => Item::OfNames,
            formal::Item::OfProgram => Item::OfProgram,
        };
        assert_eq!(shown(f), Shown { item, ty: want.r#type, says_before: want.says_before, logs: want.logs }, "{f:?}");
        assert_eq!(usable(f), formal::usable(model()), "{f:?}");
    }
}

/// Both lives with every event, on either side of how many ends are too many.
#[test]
fn when_it_is_left_alone_agrees() {
    for l in [Life::On, Life::Off] {
        let events = (0..2 * TOO_MANY).map(|n| (Event::Ended { lately: n }, formal::Event::Ended { lately: n.into() }));
        for (e, model) in events.chain([(Event::Saved, formal::Event::Saved)]) {
            let want = formal::step(life(l), model);
            let (next, tells) = step(l, e);
            assert_eq!((life(next), tells), (want.life, want.tells), "{l:?} {e:?}");
        }
        for bits in 0..4 {
            let (fits, ended) = (bits & 1 != 0, bits & 2 != 0);
            assert_eq!(asks(l, fits, ended), formal::asks(life(l), fits, ended), "{l:?} {fits} {ended}");
        }
    }
}
