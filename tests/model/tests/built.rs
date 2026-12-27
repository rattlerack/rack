//! rack's decisions about using what is built or has passed (`rack_project`) against the Lean model they follow
//! (`formal/RackFormal/Built.lean`), run through the Rust package lungo generates from it.

use rack_model::built as formal;
use rack_project::{BuiltAction, BuiltFacts, Ended, Need, RecordKind, RecordPlace, RecordStep, Tests, Work, WorkWhy, after, decide_built};

/// All the tests, and those of two names.
fn some_tests() -> [Tests; 3] {
    [Tests::All, Tests::Named("adds".into()), Tests::Named("ends".into())]
}

fn tests(t: &Tests) -> formal::Tests {
    match t {
        Tests::All => formal::Tests::All,
        Tests::Named(name) => formal::Tests::Named { name: name.clone() },
    }
}

/// Every need with every combination of the facts and every kind of record.
#[test]
fn use_model_agrees() {
    let needs = [Need::Artifact, Need::FromScratch].into_iter().chain(some_tests().into_iter().flat_map(|t| [Need::Tests(t.clone()), Need::TestsAgain(t)]));
    let kinds: Vec<RecordKind> = [RecordKind::Build].into_iter().chain(some_tests().map(RecordKind::Passed)).collect();
    for need in needs {
        let formal_need = match &need {
            Need::Artifact => formal::Need::Artifact,
            Need::Tests(t) => formal::Need::Tests { which: tests(t) },
            Need::TestsAgain(t) => formal::Need::TestsAgain { which: tests(t) },
            Need::FromScratch => formal::Need::FromScratch,
        };
        for (kind, bits) in kinds.iter().flat_map(|k| (0..1u32 << 9).map(move |bits| (k, bits))) {
            let on = |n: u32| bits & (1 << n) != 0;
            let f = BuiltFacts { recorded: on(0), rack: on(1), toolchain: on(2), options: on(3), lock: on(4), files: on(5), imported: on(6), kind: kind.clone(), intact: on(7), proofs: on(8) };
            let kind = match kind {
                RecordKind::Build => formal::Kind::Build,
                RecordKind::Passed(t) => formal::Kind::Passed { which: tests(t) },
            };
            let facts = formal::Facts { recorded: f.recorded, rack: f.rack, toolchain: f.toolchain, options: f.options, lock: f.lock, files: f.files, proofs: f.proofs, imported: f.imported, kind, intact: f.intact };
            let want = match formal::decide(formal_need.clone(), facts) {
                formal::Action::Use => BuiltAction::Use,
                formal::Action::Work { why } => BuiltAction::Work(match why {
                    formal::Why::Asked => WorkWhy::Asked,
                    formal::Why::NoRecord => WorkWhy::NoRecord,
                    formal::Why::OtherRack => WorkWhy::OtherRack,
                    formal::Why::OtherToolchain => WorkWhy::OtherToolchain,
                    formal::Why::OtherOptions => WorkWhy::OtherOptions,
                    formal::Why::OtherLock => WorkWhy::OtherLock,
                    formal::Why::OtherFiles => WorkWhy::OtherFiles,
                    formal::Why::MoreProofs => WorkWhy::MoreProofs,
                    formal::Why::ImportedGone => WorkWhy::ImportedGone,
                    formal::Why::OtherKind => WorkWhy::OtherKind,
                    formal::Why::Changed => WorkWhy::Changed,
                }),
            };
            assert_eq!(decide_built(&need, &f), want, "{need:?} {f:?}");
        }
    }
}

/// Every record with every work and every end of it.
#[test]
fn record_model_agrees() {
    let places: Vec<RecordPlace> = [RecordPlace::Build, RecordPlace::Tests(None)].into_iter().chain(some_tests().map(|t| RecordPlace::Tests(Some(t)))).collect();
    let works: Vec<Work> = [Work::Build, Work::FromScratch].into_iter().chain(some_tests().map(Work::Tests)).collect();
    let ends = [(Ended::Passed, formal::Outcome::Passed), (Ended::Failed, formal::Outcome::Failed), (Ended::TestsFailed, formal::Outcome::TestsFailed), (Ended::Unfinished, formal::Outcome::Unfinished)];
    for (place, work, same) in places.iter().flat_map(|p| works.iter().flat_map(move |w| [true, false].map(|same| (p, w, same)))) {
        for (ended, outcome) in &ends {
            let formal_place = match place {
                RecordPlace::Build => formal::Place::Build,
                RecordPlace::Tests(was) => formal::Place::Tests { was: was.as_ref().map(tests) },
            };
            let formal_work = match work {
                Work::Build => formal::Work::Build,
                Work::Tests(t) => formal::Work::Tests { which: tests(t) },
                Work::FromScratch => formal::Work::FromScratch,
            };
            let want = match formal::after(formal_place, same, formal_work, outcome.clone()) {
                formal::Step::Keep => RecordStep::Keep,
                formal::Step::Write => RecordStep::Write,
                formal::Step::Forget => RecordStep::Forget,
            };
            assert_eq!(after(place, same, work, *ended), want, "{place:?} {same} {work:?} {ended:?}");
        }
    }
}
