//! How a rack command speaks (`rack_terminal`) against the Lean model it follows
//! (`formal/RackFormal/Terminal.lean`), run through the Rust package lungo generates from it.

use lungo::Nat;
use rack_model::terminal as formal;
use rack_terminal::{Act, Asked, ColorChoice, Conflict, Form, LINE_EVERY, Outcome, Phase, Place, ProgressChoice, RECORD_EVERY, Settled, Stream, Ways};

const BOTH: [bool; 2] = [false, true];

/// Every place a command can run in, and every set of flags.
#[test]
fn form_and_asking_models_agree() {
    let choices = [
        (ProgressChoice::Auto, formal::Progress::Auto),
        (ProgressChoice::Live, formal::Progress::Live),
        (ProgressChoice::Plain, formal::Progress::Plain),
        (ProgressChoice::None, formal::Progress::None),
    ];
    for bits in 0..1u32 << 9 {
        let on = |n: u32| bits & 1 << n != 0;
        let p = Place { stdin_terminal: on(0), stderr_terminal: on(1), background: on(2), ci: on(3), dumb: on(4) };
        for (progress, model) in &choices {
            let a = Asked { progress: *progress, quiet: on(5), verbose: on(6), json: on(7), no_input: on(8) };
            let mp = || formal::Place { stdin_terminal: p.stdin_terminal, stderr_terminal: p.stderr_terminal, background: p.background, ci: p.ci, dumb: p.dumb };
            let ma = || formal::Asked { progress: model.clone(), quiet: a.quiet, verbose: a.verbose, json: a.json, no_input: a.no_input };
            let want = match formal::form(mp(), ma()) {
                formal::Form::Live => Form::Live,
                formal::Form::Lines => Form::Lines,
                formal::Form::Silent => Form::Silent,
                formal::Form::Records => Form::Records,
                formal::Form::Answer => Form::Answer,
                formal::Form::Refused { why } => Form::Refused(match why {
                    formal::Conflict::QuietVerbose => Conflict::QuietVerbose,
                    formal::Conflict::QuietProgress => Conflict::QuietProgress,
                    formal::Conflict::JsonProgress => Conflict::JsonProgress,
                    formal::Conflict::CannotDraw => Conflict::CannotDraw,
                }),
            };
            assert_eq!(rack_terminal::form(p, a), want, "{p:?} {a:?}");
            assert_eq!(rack_terminal::can_ask(p, a), formal::can_ask(mp(), ma()), "{p:?} {a:?}");
        }
    }
}

#[test]
fn settle_model_agrees() {
    for (ways, model) in [(Ways::None, formal::Ways::None), (Ways::One, formal::Ways::One), (Ways::Open, formal::Ways::Open)] {
        for asks in BOTH {
            for takes in BOTH {
                let want = match formal::settle(asks, takes, model.clone()) {
                    formal::Settled::Take => Settled::Take,
                    formal::Settled::Ask => Settled::Ask,
                    formal::Settled::Name => Settled::Name,
                    formal::Settled::Nothing => Settled::Nothing,
                };
                assert_eq!(rack_terminal::settle(asks, takes, ways), want, "{asks} {takes} {ways:?}");
            }
        }
    }
}

#[test]
fn colour_model_agrees() {
    for (choice, model) in [(ColorChoice::Auto, formal::ColorChoice::Auto), (ColorChoice::Always, formal::ColorChoice::Always), (ColorChoice::Never, formal::ColorChoice::Never)] {
        for bits in 0..16u32 {
            let s = Stream { terminal: bits & 1 != 0, dumb: bits & 2 != 0, no_color: bits & 4 != 0, machine: bits & 8 != 0 };
            let want = formal::colour(model.clone(), formal::Stream { terminal: s.terminal, dumb: s.dumb, no_color: s.no_color, machine: s.machine });
            assert_eq!(rack_terminal::colour(choice, s), want, "{choice:?} {s:?}");
        }
    }
}

#[test]
fn telling_model_agrees() {
    for every in [LINE_EVERY, RECORD_EVERY] {
        for verbose in BOTH {
            for new in BOTH {
                for last in [0, 1, 5_000, 123_456] {
                    for passed in [0, 1, every - 1, every, every + 1, 10 * every] {
                        let now = last + passed;
                        let want = formal::worth_telling(Nat::from(every), verbose, new, Nat::from(last), Nat::from(now));
                        assert_eq!(rack_terminal::worth_telling(every, verbose, new, last, now), want, "{every} {verbose} {new} {last} {now}");
                    }
                }
            }
        }
    }
}

#[test]
fn interrupt_and_outcome_models_agree() {
    let phase = |p: Phase| match p {
        Phase::Running => formal::Phase::Running,
        Phase::Cancelling => formal::Phase::Cancelling,
    };
    for p in [Phase::Running, Phase::Cancelling] {
        let m = formal::interrupt(phase(p));
        let (act, next) = rack_terminal::interrupt(p);
        assert_eq!(act == Act::Cancel, matches!(m.0, formal::Act::Cancel), "{p:?}");
        assert_eq!(next == Phase::Cancelling, matches!(m.1, formal::Phase::Cancelling), "{p:?}");
        for finished in BOTH {
            let want = match formal::outcome(phase(p), finished) {
                formal::Outcome::Succeeded => Outcome::Succeeded,
                formal::Outcome::Failed => Outcome::Failed,
                formal::Outcome::Cancelled => Outcome::Cancelled,
            };
            assert_eq!(rack_terminal::outcome(p, finished), want, "{p:?} {finished}");
        }
    }
}
