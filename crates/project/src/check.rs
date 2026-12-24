//! rack check's decisions: about the state it keeps between runs, and what it says of its trials'
//! answers. They follow the Lean model in formal/RackFormal/Check.lean: [`decide_part`] is its
//! decidePart, [`decide_check`] its decide, [`goes_on`] its goesOn and [`say`] its say, check for
//! check in the same order. tests/model checks the two against each other; a defect is fixed in the
//! model first.

/// What rack finds of a part of the state.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PartFacts {
    /// Something is at the part's place.
    pub present: bool,
    /// It has the record that is written last, once all else is there.
    pub sealed: bool,
    /// The record names what this check needs.
    pub fits: bool,
    /// Every file is as the record says.
    pub intact: bool,
}

/// Why what is there cannot be used.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Reason {
    Unfinished,
    Outdated,
    Damaged,
}

/// What a check does about a part.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PartAction {
    /// Use it as it is.
    Use,
    /// Make it: there is none.
    Make,
    /// Put a new one in its place, and say so and why.
    Remake(Reason),
}

/// The model's decidePart: a part is used only when it is there, finished, for this check and
/// undamaged.
pub fn decide_part(f: PartFacts) -> PartAction {
    if !f.present {
        PartAction::Make
    } else if !f.sealed {
        PartAction::Remake(Reason::Unfinished)
    } else if !f.fits {
        PartAction::Remake(Reason::Outdated)
    } else if !f.intact {
        PartAction::Remake(Reason::Damaged)
    } else {
        PartAction::Use
    }
}

/// What a check finds of its four parts: the standard library's, which every project shares, the
/// project's own, and the caches of its trials with the crate's tests and of the crate as it ships.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CheckFacts {
    pub shared: PartFacts,
    pub project: PartFacts,
    pub tests: PartFacts,
    pub shipped: PartFacts,
}

/// What a check does before its trials. To make a cache is to start its trial with none.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CheckPlan {
    pub shared: PartAction,
    pub project: PartAction,
    pub tests: PartAction,
    pub shipped: PartAction,
}

/// The model's decide: each part is decided by itself.
pub fn decide_check(f: CheckFacts) -> CheckPlan {
    CheckPlan { shared: decide_part(f.shared), project: decide_part(f.project), tests: decide_part(f.tests), shipped: decide_part(f.shipped) }
}

/// What a trial answered.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Answer {
    /// It checked every function asked for, and no goal is open.
    Passed,
    /// The crate has no tests, so the trial with them checked nothing.
    NoTests,
    /// No function has the name asked for.
    NoName,
    DoesNotCompile,
    DoesNotProve,
    /// It ended well, and said nothing that rack knows.
    Unclear,
    /// It did not run.
    NotRun,
}

/// The two trials of a check: of the crate with its tests, and of the crate as it ships.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Of {
    WithTests,
    Shipped,
}

/// What a check says.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Said {
    NoOpenGoals,
    NoSuchName,
    DoesNotCompile(Of),
    DoesNotProve(Of),
    /// rack cannot tell that every function asked for was checked.
    CannotTell,
}

/// The model's goesOn: whether the crate as it ships is tried after the trial with its tests.
pub fn goes_on(tests: Answer) -> bool {
    matches!(tests, Answer::Passed | Answer::NoTests | Answer::NoName)
}

/// The model's say: no goal is open only when the crate as it ships was checked, and its tests
/// were too or have nothing to prove.
pub fn say(tests: Answer, shipped: Answer) -> Said {
    match (tests, shipped) {
        (Answer::DoesNotCompile, _) => Said::DoesNotCompile(Of::WithTests),
        (Answer::DoesNotProve, _) => Said::DoesNotProve(Of::WithTests),
        (Answer::Unclear | Answer::NotRun, _) => Said::CannotTell,
        (_, Answer::DoesNotCompile) => Said::DoesNotCompile(Of::Shipped),
        (_, Answer::DoesNotProve) => Said::DoesNotProve(Of::Shipped),
        (_, Answer::Passed) => Said::NoOpenGoals,
        // A name that only the tests have.
        (Answer::Passed, Answer::NoName) => Said::NoOpenGoals,
        (_, Answer::NoName) => Said::NoSuchName,
        _ => Said::CannotTell,
    }
}
