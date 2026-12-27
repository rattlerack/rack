//! rack's decisions about reusing proof results. They follow the Lean model in
//! formal/RackFormal/Proofs.lean, definition by definition, check for check in the same order:
//! [`reuse`], [`library`], [`decide_record`], [`decide_import`], [`budget`] and [`kept`]. tests/model checks the
//! two against each other; a defect is fixed in the model first.

/// What a sandboxed run is for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Purpose {
    /// rack build, and the build that rack run does first where it needs one.
    Build,
    /// Making what rack check reads.
    Check,
    Test,
    Verify,
    /// rack can prepare and rack registry build.
    Release,
}

impl Purpose {
    /// The project's own compiled code runs in the sandbox.
    fn runs_project(self) -> bool {
        self == Purpose::Test
    }

    /// The run's answer is that rack proved everything itself.
    fn proves_all(self) -> bool {
        matches!(self, Purpose::Verify | Purpose::Release)
    }
}

/// What a run does with the user's proof results.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Reuse {
    /// It is given them to take.
    pub takes: bool,
    /// What it proves is added to them.
    pub adds: bool,
}

/// The model's reuse; `able` says that the toolchain's rules can take results. What a release's check proves goes
/// to the registry, and not to the store.
pub fn reuse(able: bool, p: Purpose) -> Reuse {
    Reuse { takes: able && !p.proves_all(), adds: able && !p.runs_project() && p != Purpose::Release }
}

/// What a run does about the proofs of a library that a project uses.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Library {
    /// They are part of the run: each is checked, or its result taken.
    Proved,
    /// They are left out, and the user is told. The project's own code is proved against what the library promises, and
    /// nobody here has checked that it keeps that.
    Without,
}

/// The model's library: `published` says that the registry has the library's proofs for this platform and toolchain, and
/// `kept` that this computer proved it before and has the results still.
pub fn library(able: bool, p: Purpose, published: bool, kept: bool) -> Library {
    if !able || p.proves_all() || published || kept { Library::Proved } else { Library::Without }
}

/// What rack finds of a record in the user's store, or in a file to import.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RecordFacts {
    /// In the store, what is written last is there; in a file, the record is.
    pub sealed: bool,
    /// Its bytes are those that were put there, or that the file's index lists.
    pub intact: bool,
    /// The key that it holds is its name.
    pub named: bool,
    /// It holds only files and folders, at paths that stay below their folder.
    pub plain: bool,
}

/// What can happen to a record by accident.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Harm {
    Unfinished,
    Damaged,
}

/// What no accident does to a record.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Fault {
    Changed,
    Misnamed,
    NotPlain,
}

/// What rack does about a record in the store before a run.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RecordAction {
    /// Give it to the run.
    Offer,
    /// Remove it and say so: its step is proved again.
    Drop(Harm),
    /// Run nothing: an error that names it.
    Refuse(Fault),
}

/// The model's decideRecord.
pub fn decide_record(f: RecordFacts) -> RecordAction {
    if !f.sealed {
        RecordAction::Drop(Harm::Unfinished)
    } else if !f.intact {
        RecordAction::Drop(Harm::Damaged)
    } else if !f.named {
        RecordAction::Refuse(Fault::Misnamed)
    } else if !f.plain {
        RecordAction::Refuse(Fault::NotPlain)
    } else {
        RecordAction::Offer
    }
}

/// What rack finds of a file to import.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ImportFacts {
    /// The file has the digest that the user gave, or the user gave none.
    pub asked: bool,
    /// It has an index, and exactly the records that this lists.
    pub whole: bool,
    /// An installed toolchain came from the archive that the index names.
    pub installed: bool,
    pub records: Vec<RecordFacts>,
}

/// Whether an import is taken: all of it, or nothing.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ImportVerdict {
    Accept,
    OtherFile,
    Malformed,
    OtherToolchain,
    BadRecord { index: usize, why: Fault },
}

fn fault_of(f: &RecordFacts) -> Option<Fault> {
    if !(f.sealed && f.intact) {
        Some(Fault::Changed)
    } else if !f.named {
        Some(Fault::Misnamed)
    } else if !f.plain {
        Some(Fault::NotPlain)
    } else {
        None
    }
}

/// The model's decideImport.
pub fn decide_import(f: &ImportFacts) -> ImportVerdict {
    if !f.asked {
        ImportVerdict::OtherFile
    } else if !f.whole {
        ImportVerdict::Malformed
    } else if !f.installed {
        ImportVerdict::OtherToolchain
    } else {
        match f.records.iter().enumerate().find_map(|(index, r)| fault_of(r).map(|why| (index, why))) {
            Some((index, why)) => ImportVerdict::BadRecord { index, why },
            None => ImportVerdict::Accept,
        }
    }
}

/// The model's budget: how many bytes the store may hold. That is at most `cap`, and at most what
/// leaves `need` free, counting what else rack holds: `free` is on the disk, `used` is the store's
/// and `held` all else of rack's.
pub fn budget(cap: u64, need: u64, free: u64, used: u64, held: u64) -> u64 {
    let room = (u128::from(free) + u128::from(used) + u128::from(held)).saturating_sub(u128::from(need));
    u64::try_from(room).unwrap_or(u64::MAX).min(cap)
}

/// The model's kept: how many records stay, given their sizes, the last used first.
pub fn kept(budget: u64, sizes: &[u64]) -> usize {
    let mut left = budget;
    sizes.iter().take_while(|size| left.checked_sub(**size).map(|rest| left = rest).is_some()).count()
}
