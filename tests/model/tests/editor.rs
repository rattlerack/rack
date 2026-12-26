//! rack lsp's decisions (`rack_lsp`) against the Lean model they follow (`formal/RackFormal/Editor.lean`), run through the
//! Rust package lungo generates from it.

use rack_lsp::decide::{Answer, Checks, Event, Faults, FileFacts, Shown, shown, step};
use rack_model::editor as formal;

fn checks(c: Checks) -> formal::Checks {
    match c {
        Checks::Idle => formal::Checks::Idle,
        Checks::Running => formal::Checks::Running,
        Checks::RunningThenAgain => formal::Checks::RunningThenAgain,
    }
}

/// Every state with every event.
#[test]
fn when_a_check_starts_agrees() {
    for c in [Checks::Idle, Checks::Running, Checks::RunningThenAgain] {
        for (e, model) in [(Event::Asked, formal::Event::Asked), (Event::Ended, formal::Event::Ended)] {
            let want = formal::step(checks(c), model);
            let (next, starts) = step(c, e);
            assert_eq!((checks(next), starts), (want.checks, want.starts), "{c:?} {e:?}");
        }
    }
}

/// Every answer with all that is known of a file.
#[test]
fn what_a_file_shows_agrees() {
    for (a, model) in [(Answer::Passed, formal::Answer::Passed), (Answer::Failed, formal::Answer::Failed), (Answer::NotChecked, formal::Answer::NotChecked)] {
        for bits in 0..8 {
            let (as_read, faulty, reached) = (bits & 1 != 0, bits & 2 != 0, bits & 4 != 0);
            let m = formal::shown(model.clone(), formal::FileFacts { as_read, faulty, reached });
            let faults = match m.faults {
                formal::Faults::Clear => Faults::Clear,
                formal::Faults::Replace => Faults::Replace,
                formal::Faults::Leave => Faults::Leave,
            };
            assert_eq!(shown(a, FileFacts { as_read, faulty, reached }), Shown { notice: m.notice, faults }, "{a:?} {as_read} {faulty} {reached}");
        }
    }
}
