//! When rack runs a crate's build script again, and whether its OUT_DIR is emptied first. It follows the Lean model in
//! formal/RackFormal/Scripts.lean, check for check in the same order: [`decide_script`] is its decide and
//! [`ScriptWhy::empties`] its empties. tests/model checks them against each other; a defect is fixed in the model first.

/// What rack finds of a script's last run. Contents are compared, never dates, and what cannot be compared counts as not
/// the same.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ScriptFacts {
    /// There is a record of it that this rack can read. A run that failed or was ended leaves none.
    pub recorded: bool,
    /// This version of rack made it.
    pub rack: bool,
    /// The script is made from what it was made from then: its source, the cans that it uses, and the toolchain.
    pub program: bool,
    /// rack would set for it the variables that it set then. How many jobs it may run is none of them.
    pub environment: bool,
    /// It named a file or a variable.
    pub named: bool,
    /// Each file and folder that it named is there and holds what it held.
    pub files: bool,
    /// Each variable that it named has the value that it had, or none as then.
    pub variables: bool,
    /// The crate's files are those that there were, with none more and none less.
    pub crate_files: bool,
    /// What it wrote and said is on the disk as it left it.
    pub intact: bool,
}

/// Why a script runs.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ScriptWhy {
    /// The command always runs it.
    Asked,
    NoRecord,
    OtherRack,
    /// What it wrote or said is missing or changed.
    Changed,
    OtherProgram,
    OtherEnvironment,
    OtherFiles,
    OtherVariables,
    /// It named nothing, and a file of the crate is another.
    OtherCrate,
}

impl ScriptWhy {
    /// Whether OUT_DIR is emptied before the script runs. What a run left that is on record and unharmed stays there for the
    /// next, as Cargo has it.
    pub fn empties(self) -> bool {
        match self {
            ScriptWhy::Asked | ScriptWhy::NoRecord | ScriptWhy::OtherRack | ScriptWhy::Changed => true,
            ScriptWhy::OtherProgram | ScriptWhy::OtherEnvironment | ScriptWhy::OtherFiles | ScriptWhy::OtherVariables | ScriptWhy::OtherCrate => false,
        }
    }
}

/// What rack does with a script.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ScriptAction {
    /// Take what it wrote and said the last time.
    Take,
    Run(ScriptWhy),
}

/// Whether a script runs. `anew` says that the command runs it whatever is on record.
pub fn decide_script(anew: bool, f: &ScriptFacts) -> ScriptAction {
    if anew {
        ScriptAction::Run(ScriptWhy::Asked)
    } else if !f.recorded {
        ScriptAction::Run(ScriptWhy::NoRecord)
    } else if !f.rack {
        ScriptAction::Run(ScriptWhy::OtherRack)
    } else if !f.intact {
        ScriptAction::Run(ScriptWhy::Changed)
    } else if !f.program {
        ScriptAction::Run(ScriptWhy::OtherProgram)
    } else if !f.environment {
        ScriptAction::Run(ScriptWhy::OtherEnvironment)
    } else if !f.files {
        ScriptAction::Run(ScriptWhy::OtherFiles)
    } else if !f.variables {
        ScriptAction::Run(ScriptWhy::OtherVariables)
    } else if !f.named && !f.crate_files {
        ScriptAction::Run(ScriptWhy::OtherCrate)
    } else {
        ScriptAction::Take
    }
}
