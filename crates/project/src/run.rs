//! rack run's decision whether to start the program that the last build left. It follows the Lean
//! model in formal/RackFormal/Run.lean: [`decide_run`] is its decide, check for check in the same
//! order. tests/model checks the two against each other; a defect is fixed in the model first.

/// What rack finds of the last build of a program. What cannot be compared counts as not the same.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RunFacts {
    /// There is a record of it that this rack can read.
    pub recorded: bool,
    /// This version of rack made it.
    pub rack: bool,
    /// It was made with the toolchain that a build now would use.
    pub toolchain: bool,
    /// It was given the options that a build now would be.
    pub options: bool,
    /// rack.lock is the one that it read.
    pub lock: bool,
    /// The project's files are those that it read, with none more and none less.
    pub files: bool,
    /// Each proof result that it took and the user had imported is kept still.
    pub imported: bool,
    /// What it made is on the disk as it was made.
    pub intact: bool,
}

/// Why rack builds first.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BuildWhy {
    NoBuild,
    OtherRack,
    OtherToolchain,
    OtherOptions,
    OtherLock,
    OtherFiles,
    /// The user removed an imported proof result that it took.
    ImportedGone,
    /// What was built is missing or changed.
    Changed,
}

/// What rack run does.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RunAction {
    /// Start the program that is there.
    Start,
    /// Build, and start what that makes.
    Build(BuildWhy),
}

/// The model's decide: a program is started as built only when all that it was built from, and it
/// itself, is the same.
pub fn decide_run(f: RunFacts) -> RunAction {
    if !f.recorded {
        RunAction::Build(BuildWhy::NoBuild)
    } else if !f.rack {
        RunAction::Build(BuildWhy::OtherRack)
    } else if !f.toolchain {
        RunAction::Build(BuildWhy::OtherToolchain)
    } else if !f.options {
        RunAction::Build(BuildWhy::OtherOptions)
    } else if !f.lock {
        RunAction::Build(BuildWhy::OtherLock)
    } else if !f.files {
        RunAction::Build(BuildWhy::OtherFiles)
    } else if !f.imported {
        RunAction::Build(BuildWhy::ImportedGone)
    } else if !f.intact {
        RunAction::Build(BuildWhy::Changed)
    } else {
        RunAction::Start
    }
}
