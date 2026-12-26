//! When a check starts, what each file shows once it ends, what the goal panel says of a function, and whether the start of a
//! proof is written. They follow the Lean model in formal/RackFormal/Editor.lean, check for check in the same order:
//! [`step`], [`shown`], [`panel`] and [`start`] are its own of those names. tests/model checks the two against each other; a
//! defect is fixed in the model first.

/// The checks of one project or workspace.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Checks {
    #[default]
    Idle,
    Running,
    /// One runs, and one more follows it.
    RunningThenAgain,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Event {
    /// Something that a check reads may differ from what the last one read.
    Asked,
    /// The check that ran has ended, however it did.
    Ended,
}

/// The model's step: the checks after an event, and whether one starts now. None is cancelled for a later one, so
/// that a long first check ends however often files are saved.
pub fn step(checks: Checks, event: Event) -> (Checks, bool) {
    match (checks, event) {
        (Checks::Idle, Event::Asked) => (Checks::Running, true),
        (Checks::Running, Event::Asked) => (Checks::RunningThenAgain, false),
        (Checks::RunningThenAgain, Event::Asked) => (Checks::RunningThenAgain, false),
        (Checks::RunningThenAgain, Event::Ended) => (Checks::Running, true),
        (Checks::Running, Event::Ended) => (Checks::Idle, false),
        (Checks::Idle, Event::Ended) => (Checks::Idle, false),
    }
}

/// What a check came to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Answer {
    /// No goal is open.
    Passed,
    /// The code is at fault.
    Failed,
    /// rack could not check it, for no fault of the code.
    NotChecked,
}

/// What is known of a file when a check ends.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FileFacts {
    /// The editor's text is what the check read.
    pub as_read: bool,
    /// The answer names a fault in the file.
    pub faulty: bool,
    /// The check got to the file's project: in a workspace, it ends at the first member that is at fault.
    pub reached: bool,
}

/// What is done with the faults that a file shows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Faults {
    Clear,
    /// Put the answer's in their place.
    Replace,
    /// Leave those of the last check: the answer's lines are not the text's.
    Leave,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Shown {
    /// The file says that it is not checked, and why.
    pub notice: bool,
    pub faults: Faults,
}

/// The model's shown: what a file shows after a check.
pub fn shown(answer: Answer, f: FileFacts) -> Shown {
    let faults = match answer {
        Answer::NotChecked => return Shown { notice: true, faults: Faults::Clear },
        Answer::Passed if f.as_read => Faults::Clear,
        Answer::Passed => Faults::Leave,
        Answer::Failed if !f.reached => return Shown { notice: true, faults: Faults::Leave },
        Answer::Failed if !f.as_read => Faults::Leave,
        Answer::Failed if f.faulty => Faults::Replace,
        Answer::Failed => Faults::Clear,
    };
    Shown { notice: false, faults }
}

/// What is known of a function when the panel shows it. The check is the last one whose answer the function's file took.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PanelFacts {
    /// A check of its project has ended.
    pub checked: bool,
    pub answer: Answer,
    /// The check got to the function's project.
    pub reached: bool,
    /// The code compiled, so that its proofs were looked at.
    pub compiled: bool,
    /// The answer lists an open goal of the function.
    pub listed: bool,
    /// The answer names a fault in a proof of the function's.
    pub proof_faulty: bool,
    /// No text of the project was edited since the check read it.
    pub current: bool,
}

/// What the panel says of a function.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Says {
    NotCheckedYet,
    NotChecked,
    /// The check ended at the errors of another member of the workspace.
    NotReached,
    OpenGoals,
    /// A proof that it has does not check.
    ProofFails,
    DoesNotCompile,
    /// The check failed elsewhere and listed no goal here, which does not say that there is none.
    NoneListed,
    /// No goal was open before an edit.
    NoneBeforeEdit,
    NoOpenGoal,
}

/// The model's panel.
pub fn panel(f: PanelFacts) -> Says {
    if !f.checked {
        return Says::NotCheckedYet;
    }
    match f.answer {
        Answer::NotChecked => Says::NotChecked,
        Answer::Passed if f.current => Says::NoOpenGoal,
        Answer::Passed => Says::NoneBeforeEdit,
        Answer::Failed if !f.reached => Says::NotReached,
        Answer::Failed if f.listed => Says::OpenGoals,
        Answer::Failed if f.proof_faulty => Says::ProofFails,
        Answer::Failed if !f.compiled => Says::DoesNotCompile,
        Answer::Failed => Says::NoneListed,
    }
}

/// What is in proofs/Lib.antt.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ProofsFile {
    Absent,
    /// It takes the target, as whatever cites a goal has to.
    TakesTarget,
    /// It does not, and holds nothing but imports.
    OnlyImports,
    /// It does not, and holds more, which would come to take a target too.
    Declares,
}

/// What is known when a person asks for the start of a goal's proof.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct StartFacts {
    /// proofs/ declares an answer to the goal, as the editor and the disk have it now.
    pub answered: bool,
    /// The compiler's text for it has the one form that rack knows.
    pub known: bool,
    /// The function is as the check read it.
    pub as_read: bool,
    pub file: ProofsFile,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Start {
    /// Nothing is written: the answer that is there is shown.
    ShowAnswer,
    RefuseUnknown,
    RefuseEdited,
    RefuseDeclares,
    WriteNewFile,
    WriteBelowHeader,
    /// The header that takes the target is written above the imports too.
    WriteWithHeader,
}

/// The model's start.
pub fn start(f: StartFacts) -> Start {
    if f.answered {
        return Start::ShowAnswer;
    }
    if !f.known {
        return Start::RefuseUnknown;
    }
    if !f.as_read {
        return Start::RefuseEdited;
    }
    match f.file {
        ProofsFile::Absent => Start::WriteNewFile,
        ProofsFile::TakesTarget => Start::WriteBelowHeader,
        ProofsFile::OnlyImports => Start::WriteWithHeader,
        ProofsFile::Declares => Start::RefuseDeclares,
    }
}
