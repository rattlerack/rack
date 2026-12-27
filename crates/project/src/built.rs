//! Whether a command uses what the last build made, or the last pass of the tests, or does the work
//! itself, and what becomes of the records of both when it has. It follows the Lean model in
//! formal/RackFormal/Built.lean: [`decide_built`] is its decide and [`after`] its after, check for check
//! in the same order. tests/model checks them against each other; a defect is fixed in the model first.

/// Which of a project's tests.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Tests {
    All,
    /// Those that `rack test NAME` runs.
    Named(String),
}

impl Tests {
    /// Tests that passed speak for these: all of them for any, and those of a name for the same name alone.
    pub fn speak_for(&self, asked: &Tests) -> bool {
        match self {
            Tests::All => true,
            Tests::Named(_) => self == asked,
        }
    }
}

/// What a command needs.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Need {
    /// What a build makes: rack build and rack run.
    Artifact,
    /// That these tests pass: rack test.
    Tests(Tests),
    /// That they pass when they are run now: rack test --again.
    TestsAgain(Tests),
    /// That rack checks everything itself: rack verify, rack can prepare and rack registry build.
    FromScratch,
}

impl Need {
    /// The command does the work whatever is on record.
    fn always(&self) -> bool {
        matches!(self, Need::TestsAgain(_) | Need::FromScratch)
    }
}

/// What a record is of.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RecordKind {
    Build,
    Passed(Tests),
}

impl RecordKind {
    /// A record of this kind can meet the need. What rack test built is never taken for a build.
    fn meets(&self, need: &Need) -> bool {
        match (self, need) {
            (RecordKind::Build, Need::Artifact) => true,
            (RecordKind::Passed(ran), Need::Tests(asked)) => ran.speak_for(asked),
            _ => false,
        }
    }
}

/// What rack finds of the last build, or of the last pass of the tests. What cannot be compared counts
/// as not the same.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BuiltFacts {
    /// There is a record of it that this rack can read.
    pub recorded: bool,
    /// This version of rack made it.
    pub rack: bool,
    /// It was made with the toolchain that would be used now.
    pub toolchain: bool,
    /// It was given the options that would be given now.
    pub options: bool,
    /// rack.lock is the one that it read.
    pub lock: bool,
    /// The project's files are those that it read, with none more and none less.
    pub files: bool,
    /// Each can whose proofs it left out would be left out now too.
    pub proofs: bool,
    /// Each proof result that it took and the user had imported is kept still.
    pub imported: bool,
    /// What it is of.
    pub kind: RecordKind,
    /// All that it says was made is on the disk as it was made.
    pub intact: bool,
}

/// Why rack does the work.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WorkWhy {
    /// The command always does.
    Asked,
    NoRecord,
    OtherRack,
    OtherToolchain,
    OtherOptions,
    OtherLock,
    OtherFiles,
    /// Proofs that it left out are there by now.
    MoreProofs,
    /// The user removed an imported proof result that it took.
    ImportedGone,
    /// The record is of something else, such as of other tests.
    OtherKind,
    /// What was built is missing or changed.
    Changed,
}

/// What a command does.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BuiltAction {
    /// Use what is there, and say since when nothing has changed.
    Use,
    /// Build, or run the tests.
    Work(WorkWhy),
}

/// The model's decide: what is there is used only when all that it was made from, and it itself, is the same.
pub fn decide_built(need: &Need, f: &BuiltFacts) -> BuiltAction {
    if need.always() {
        BuiltAction::Work(WorkWhy::Asked)
    } else if !f.recorded {
        BuiltAction::Work(WorkWhy::NoRecord)
    } else if !f.rack {
        BuiltAction::Work(WorkWhy::OtherRack)
    } else if !f.toolchain {
        BuiltAction::Work(WorkWhy::OtherToolchain)
    } else if !f.options {
        BuiltAction::Work(WorkWhy::OtherOptions)
    } else if !f.lock {
        BuiltAction::Work(WorkWhy::OtherLock)
    } else if !f.files {
        BuiltAction::Work(WorkWhy::OtherFiles)
    } else if !f.proofs {
        BuiltAction::Work(WorkWhy::MoreProofs)
    } else if !f.imported {
        BuiltAction::Work(WorkWhy::ImportedGone)
    } else if !f.kind.meets(need) {
        BuiltAction::Work(WorkWhy::OtherKind)
    } else if !f.intact {
        BuiltAction::Work(WorkWhy::Changed)
    } else {
        BuiltAction::Use
    }
}

/// What rack did.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Work {
    Build,
    Tests(Tests),
    /// rack verify, rack can prepare and rack registry build.
    FromScratch,
}

/// How it ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Ended {
    Passed,
    /// The project does not build, or a proof of it fails.
    Failed,
    /// The project may be good, but not its tests: they do not build, or a proof of theirs or a test fails.
    TestsFailed,
    /// It says nothing of the project: it was cancelled, or could not be run.
    Unfinished,
}

/// A record that the project has or may have.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RecordPlace {
    /// That of its last build.
    Build,
    /// That of the last pass of its tests, and which passed, if there is one.
    Tests(Option<Tests>),
}

/// What becomes of a record.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RecordStep {
    /// Leave it, or leave that there is none.
    Keep,
    /// Put that of the work in its place.
    Write,
    Forget,
}

/// The model's after: what the work does to a record. `same` says that the record was made from all that the
/// work was.
pub fn after(place: &RecordPlace, same: bool, work: &Work, ended: Ended) -> RecordStep {
    match ended {
        Ended::Unfinished => RecordStep::Keep,
        Ended::Failed if same => RecordStep::Forget,
        // A build is made without the tests that rack test ran.
        Ended::TestsFailed if same && !matches!((work, place), (Work::Tests(_), RecordPlace::Build)) => RecordStep::Forget,
        Ended::Failed | Ended::TestsFailed => RecordStep::Keep,
        Ended::Passed => match (place, work) {
            (RecordPlace::Build, Work::Build) => RecordStep::Write,
            (RecordPlace::Tests(was), Work::Tests(ran)) if same && *ran != Tests::All && *was == Some(Tests::All) => RecordStep::Keep,
            (RecordPlace::Tests(_), Work::Tests(_)) => RecordStep::Write,
            _ => RecordStep::Keep,
        },
    }
}
