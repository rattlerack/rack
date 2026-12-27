//! rack run's decision (`rack_project`) against the Lean model it follows
//! (`formal/RackFormal/Run.lean`), run through the Rust package lungo generates from it.

use rack_model::run as formal;
use rack_project::{BuildWhy, RunAction, RunFacts, decide_run};

/// Every combination of the facts.
#[test]
fn run_model_agrees() {
    for bits in 0..1u32 << 8 {
        let on = |n: u32| bits & (1 << n) != 0;
        let f = RunFacts { recorded: on(0), rack: on(1), toolchain: on(2), options: on(3), lock: on(4), files: on(5), imported: on(6), intact: on(7) };
        let m = formal::decide(formal::Facts { recorded: f.recorded, rack: f.rack, toolchain: f.toolchain, options: f.options, lock: f.lock, files: f.files, imported: f.imported, intact: f.intact });
        let want = match m {
            formal::Action::Start => RunAction::Start,
            formal::Action::Build { why } => RunAction::Build(match why {
                formal::Why::NoBuild => BuildWhy::NoBuild,
                formal::Why::OtherRack => BuildWhy::OtherRack,
                formal::Why::OtherToolchain => BuildWhy::OtherToolchain,
                formal::Why::OtherOptions => BuildWhy::OtherOptions,
                formal::Why::OtherLock => BuildWhy::OtherLock,
                formal::Why::OtherFiles => BuildWhy::OtherFiles,
                formal::Why::ImportedGone => BuildWhy::ImportedGone,
                formal::Why::Changed => BuildWhy::Changed,
            }),
        };
        assert_eq!(decide_run(f), want, "{f:?}");
    }
}
