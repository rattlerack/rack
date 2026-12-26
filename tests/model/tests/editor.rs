//! rack lsp's decisions (`rack_lsp`) against the Lean model they follow (`formal/RackFormal/Editor.lean`), run through the
//! Rust package lungo generates from it.

use rack_lsp::decide::{Answer, Checks, Event, Faults, FileFacts, PanelFacts, ProofsFile, Says, Shown, Start, StartFacts, panel, shown, start, step};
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

/// Every answer with all that is known of a function.
#[test]
fn what_the_panel_says_agrees() {
    for (answer, model) in [(Answer::Passed, formal::Answer::Passed), (Answer::Failed, formal::Answer::Failed), (Answer::NotChecked, formal::Answer::NotChecked)] {
        for bits in 0..64 {
            let on = |n: u32| bits & (1 << n) != 0;
            let f = PanelFacts { checked: on(0), answer, reached: on(1), compiled: on(2), listed: on(3), proof_faulty: on(4), current: on(5) };
            let want = match formal::panel(formal::PanelFacts { checked: f.checked, answer: model.clone(), reached: f.reached, compiled: f.compiled, listed: f.listed, proof_faulty: f.proof_faulty, current: f.current }) {
                formal::Says::NotCheckedYet => Says::NotCheckedYet,
                formal::Says::NotChecked => Says::NotChecked,
                formal::Says::NotReached => Says::NotReached,
                formal::Says::OpenGoals => Says::OpenGoals,
                formal::Says::ProofFails => Says::ProofFails,
                formal::Says::DoesNotCompile => Says::DoesNotCompile,
                formal::Says::NoneListed => Says::NoneListed,
                formal::Says::NoneBeforeEdit => Says::NoneBeforeEdit,
                formal::Says::NoOpenGoal => Says::NoOpenGoal,
            };
            assert_eq!(panel(f), want, "{f:?}");
        }
    }
}

/// Every state of proofs/Lib.antt with all that is known of a goal.
#[test]
fn whether_a_proof_is_started_agrees() {
    let files = [
        (ProofsFile::Absent, formal::ProofsFile::Absent),
        (ProofsFile::TakesTarget, formal::ProofsFile::TakesTarget),
        (ProofsFile::OnlyImports, formal::ProofsFile::OnlyImports),
        (ProofsFile::Declares, formal::ProofsFile::Declares),
    ];
    for (file, model) in files {
        for bits in 0..8 {
            let f = StartFacts { answered: bits & 1 != 0, known: bits & 2 != 0, as_read: bits & 4 != 0, file };
            let want = match formal::start(formal::StartFacts { answered: f.answered, known: f.known, as_read: f.as_read, file: model.clone() }) {
                formal::Start::ShowAnswer => Start::ShowAnswer,
                formal::Start::RefuseUnknown => Start::RefuseUnknown,
                formal::Start::RefuseEdited => Start::RefuseEdited,
                formal::Start::RefuseDeclares => Start::RefuseDeclares,
                formal::Start::WriteNewFile => Start::WriteNewFile,
                formal::Start::WriteBelowHeader => Start::WriteBelowHeader,
                formal::Start::WriteWithHeader => Start::WriteWithHeader,
            };
            assert_eq!(start(f), want, "{f:?}");
        }
    }
}
