//! When rack runs a build script again (`rack_project::decide_script`) against the Lean model it follows
//! (`formal/RackFormal/Scripts.lean`), run through the Rust package lungo generates from it.

use rack_model::scripts as formal;
use rack_project::{ScriptAction, ScriptFacts, ScriptWhy, decide_script};

fn why(why: ScriptWhy) -> formal::Why {
    match why {
        ScriptWhy::Asked => formal::Why::Asked,
        ScriptWhy::NoRecord => formal::Why::NoRecord,
        ScriptWhy::OtherRack => formal::Why::OtherRack,
        ScriptWhy::Changed => formal::Why::Changed,
        ScriptWhy::OtherProgram => formal::Why::OtherProgram,
        ScriptWhy::OtherEnvironment => formal::Why::OtherEnvironment,
        ScriptWhy::OtherFiles => formal::Why::OtherFiles,
        ScriptWhy::OtherVariables => formal::Why::OtherVariables,
        ScriptWhy::OtherCrate => formal::Why::OtherCrate,
    }
}

/// Every combination of the facts, for a command that takes what is there and for one that runs every script anew.
#[test]
fn scripts_model_agrees() {
    for (anew, bits) in [false, true].into_iter().flat_map(|anew| (0..1u32 << 9).map(move |bits| (anew, bits))) {
        let on = |n: u32| bits & (1 << n) != 0;
        let f = ScriptFacts { recorded: on(0), rack: on(1), program: on(2), environment: on(3), named: on(4), files: on(5), variables: on(6), crate_files: on(7), intact: on(8) };
        let facts = formal::Facts { recorded: f.recorded, rack: f.rack, program: f.program, environment: f.environment, named: f.named, files: f.files, variables: f.variables, crate_: f.crate_files, intact: f.intact };
        let got = decide_script(anew, &f);
        let want = match got {
            ScriptAction::Take => formal::Action::Take,
            ScriptAction::Run(reason) => {
                assert_eq!(reason.empties(), formal::empties(why(reason)), "{reason:?}");
                formal::Action::Run { why: why(reason) }
            }
        };
        assert_eq!(formal::decide(anew, facts), want, "{anew} {f:?}");
    }
}
