//! When a check starts, and what each file shows once it ends. They follow the Lean model in
//! formal/RackFormal/Editor.lean, check for check in the same order: [`step`] is its step and [`shown`] its
//! shown. tests/model checks the two against each other; a defect is fixed in the model first.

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
