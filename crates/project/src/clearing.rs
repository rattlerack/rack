//! What rack clears of what it keeps for each project, as `formal/RackFormal/Clearing.lean` decides it.

use crate::proofs::kept;

/// Who clears.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Asker {
    /// rack, at the end of a command.
    Tidy,
    /// rack cache prune.
    Prune,
    /// rack cache prune --here, --project or --all, for each project it names, and rack self uninstall.
    Named,
}

/// A change of a project's files that was cut short.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Change {
    None,
    /// Each of the project's files is as it was before the change, or as it is to be after it.
    CanFinish,
    /// One is neither, or cannot be written.
    CannotFinish,
}

/// What rack finds of a project's home. Times are seconds.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct HomeFacts {
    /// Its record can be read, and names the project that the home is for.
    pub known: bool,
    /// That project is where the record says. Where rack cannot tell, it counts as there.
    pub there: bool,
    /// When a command last used it.
    pub used: u64,
    /// A command is using it.
    pub held: bool,
    pub change: Change,
    /// An editor has the files open that rack lsp wrote for it.
    pub editor: bool,
    /// Something is in it beside such a change, such files and its record.
    pub more: bool,
}

/// Why a home stays as it is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StaysWhy {
    Unknown,
    There,
    /// Its project is gone, but not for long: its disk may be back.
    Recent,
    InUse,
    NothingMore,
}

/// How a home is cleared: all goes but what this says stays, and with that the home's record.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Clear {
    /// First the change is finished, in the project.
    pub finish: bool,
    pub leave_change: bool,
    pub leave_editor: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ClearAction {
    Leave(StaysWhy),
    Clear(Clear),
}

/// How long the home of a project that is gone stays by itself: 7 days.
pub const GRACE: u64 = 604_800;

/// The model's decide.
pub fn decide_clear(asker: Asker, now: u64, f: &HomeFacts) -> ClearAction {
    let finish = f.known && f.there && f.change == Change::CanFinish;
    let leaves = f.change != Change::None && !finish;
    if asker != Asker::Named && !f.known {
        ClearAction::Leave(StaysWhy::Unknown)
    } else if asker != Asker::Named && f.there {
        ClearAction::Leave(StaysWhy::There)
    } else if asker == Asker::Tidy && now < f.used.saturating_add(GRACE) {
        ClearAction::Leave(StaysWhy::Recent)
    } else if f.held {
        ClearAction::Leave(StaysWhy::InUse)
    } else if (leaves || f.editor) && !f.more && !finish {
        ClearAction::Leave(StaysWhy::NothingMore)
    } else {
        ClearAction::Clear(Clear { finish, leave_change: leaves, leave_editor: f.editor })
    }
}

/// What quick checks keep for one project or member.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Checks {
    pub size: u64,
    /// A command is using it, such as the one that clears.
    pub held: bool,
}

/// The model's checksKept: how many of those that are not in use stay, the last used first. What is in use counts towards
/// the budget.
pub fn checks_kept(budget: u64, all: &[Checks]) -> usize {
    let in_use = all.iter().filter(|c| c.held).fold(0u64, |sum, c| sum.saturating_add(c.size));
    let idle: Vec<u64> = all.iter().filter(|c| !c.held).map(|c| c.size).collect();
    kept(budget.saturating_sub(in_use), &idle)
}
