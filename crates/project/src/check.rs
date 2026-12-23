//! rack check's decision about the state it keeps between runs. It follows the Lean model in
//! formal/RackFormal/Check.lean: [`decide_part`] is its decidePart and [`decide_check`] its
//! decide, check for check in the same order. tests/model checks the two against each other; a
//! defect is fixed in the model first.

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

/// What a check finds of its three parts: the standard library's, which every project shares, the
/// project's own, and the cache of the project's last trial.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CheckFacts {
    pub shared: PartFacts,
    pub project: PartFacts,
    pub cache: PartFacts,
}

/// What a check does before its trial. To make the cache is to start the trial with none.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CheckPlan {
    pub shared: PartAction,
    pub project: PartAction,
    pub cache: PartAction,
}

/// The model's decide: each part is decided by itself.
pub fn decide_check(f: CheckFacts) -> CheckPlan {
    CheckPlan { shared: decide_part(f.shared), project: decide_part(f.project), cache: decide_part(f.cache) }
}
