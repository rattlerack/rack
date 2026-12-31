//! rack lsp's decisions about a toolchain's rattle-names (`rack_lsp::typing::decide`) against the Lean model they follow
//! (`formal/RackFormal/Types.lean`), run through the Rust package lungo generates from it.

use rack_lsp::typing::decide::{
    Asked, Asking, Candidate, Comes, Event, Facts, Heard, Item, Life, Listed, Offer, Offered, Put, Reply, Shown, TOO_MANY, Wait, offered, put, shown, step, turn, usable, whole,
};
use rack_model::types as formal;

fn life(l: Life) -> formal::Life {
    match l {
        Life::On => formal::Life::On,
        Life::Off => formal::Life::Off,
    }
}

/// All that can be known of an answer, with the model's of the same.
fn all_heard() -> impl Iterator<Item = (Heard, formal::Heard)> {
    (0..32).map(|bits: u32| {
        let on = |n: u32| bits & (1 << n) != 0;
        let h = Heard { says: on(0), fits: on(1), current: on(2), headers_now: on(3), doubt: on(4) };
        let program = if h.says { formal::Program::Says } else { formal::Program::Nothing };
        (h, formal::Heard { program, fits: h.fits, current: h.current, headers_now: h.headers_now, doubt: h.doubt })
    })
}

fn names(settled: bool) -> formal::Names {
    if settled { formal::Names::Settled } else { formal::Names::Nothing }
}

/// All that can be known of a place.
#[test]
fn what_is_shown_agrees() {
    for ((heard, model), bits) in all_heard().flat_map(|h| (0..8).map(move |bits| (h.clone(), bits))) {
        let f = Facts { settled: bits & 1 != 0, heard, agrees: bits & 2 != 0, coming: bits & 4 != 0 };
        let want = formal::shown(formal::Facts { names: names(f.settled), heard: model.clone(), agrees: f.agrees, coming: f.coming });
        let item = match want.item {
            formal::Item::None => Item::None,
            formal::Item::OfNames => Item::OfNames,
            formal::Item::OfProgram => Item::OfProgram,
        };
        assert_eq!(shown(f), Shown { item, ty: want.r#type, says_before: want.says_before, logs: want.logs, says_coming: want.says_coming }, "{f:?}");
        assert_eq!(usable(heard), formal::usable(model), "{f:?}");
    }
}

/// All that can be known of a name that may be offered, and of a list.
#[test]
fn what_is_offered_agrees() {
    for (h, model) in all_heard() {
        let listed = [(Listed::Fits, formal::Listed::Fits), (Listed::LacksMut, formal::Listed::LacksMut), (Listed::NotListed, formal::Listed::NotListed)];
        for ((listed, of_model), bits) in listed.into_iter().flat_map(|l| (0..4).map(move |bits| (l.clone(), bits))) {
            let c = Candidate { is_macro: bits & 1 != 0, settled: bits & 2 != 0, listed };
            let want = formal::offered(model.clone(), formal::Candidate { is_macro: c.is_macro, names: names(c.settled), listed: of_model });
            let offer = match want.offer {
                formal::Offer::No => Offer::No,
                formal::Offer::Yes => Offer::Yes,
                formal::Offer::NeedsMut => Offer::NeedsMut,
            };
            assert_eq!(offered(h, c), Offered { offer, says_before: want.says_before }, "{h:?} {c:?}");
        }
        for bits in 0..4 {
            let (programs, cut) = (bits & 1 != 0, bits & 2 != 0);
            assert_eq!(whole(h, programs, cut), formal::whole(model.clone(), programs, cut), "{h:?} {programs} {cut}");
        }
    }
}

/// Each question, wherever it is, with all that can come.
#[test]
fn what_becomes_of_a_question_agrees() {
    let wait = |w: Wait| match w {
        Wait::Waits => formal::Wait::Waits,
        Wait::LetGo => formal::Wait::LetGo,
        Wait::Over => formal::Wait::Over,
    };
    for (asked, a) in [(Asked::Place, formal::Asked::Place), (Asked::List, formal::Asked::List)] {
        for w in [Wait::Waits, Wait::LetGo, Wait::Over] {
            for (comes, c) in [(Comes::Answer, formal::Comes::Answer), (Comes::NewerList, formal::Comes::NewerList), (Comes::Cancel, formal::Comes::Cancel)] {
                let want = formal::turn(a.clone(), wait(w), c);
                let (next, reply) = turn(asked, w, comes);
                let reply = match reply {
                    Reply::Nothing => formal::Reply::Nothing,
                    Reply::Found => formal::Reply::Found,
                    Reply::EmptyList => formal::Reply::EmptyList,
                    Reply::Cancelled => formal::Reply::Cancelled,
                };
                assert_eq!((wait(next), reply), (want.wait, want.reply), "{asked:?} {w:?} {comes:?}");
            }
        }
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
        for bits in 0..32 {
            let a = Asking { has: bits & 16 != 0, life: l, runs: bits & 1 != 0, checking: bits & 2 != 0, prepared: bits & 4 != 0, ended_on_this: bits & 8 != 0 };
            let becomes = match put(a) {
                Put::Asked => formal::Put::Asked,
                Put::NotYet => formal::Put::NotYet,
                Put::No => formal::Put::No,
            };
            assert_eq!(becomes, formal::put(formal::Asking { has: a.has, life: life(l), runs: a.runs, checking: a.checking, prepared: a.prepared, ended_on_this: a.ended_on_this }), "{a:?}");
        }
    }
}
