//! rack's decisions about installed programs. They follow the Lean model in
//! formal/RackFormal/Programs.lean definition by definition: [`pick`], [`act`], [`used`], [`goes`], [`commands`], [`builder`], [`profiled`],
//! [`revoked`] and [`tell`] are its definitions of those names, whose laws
//! formal/RackFormal/ProgramsLaws.lean proves: only an active release is installed, with an active
//! toolchain that it was checked with; a file that rack did not put there is never replaced; a folder
//! in use never goes; and a revoked program is told of at most once a day. tests/model checks the two
//! against each other. A defect is fixed in the model first.

use rack_release::elapsed;
use rack_schema::Version;
use rack_trust::Status;

/// A toolchain that the registry checked a release with.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Toolchain {
    pub id: rack_release::Version,
    pub state: Status,
    /// The registry has a file of it for this computer.
    pub here: bool,
    /// It is or was promoted here, was not taken back, and this rack can use it.
    pub promoted: bool,
}

/// A release of the program, as the catalog has it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Release {
    pub version: Version,
    pub state: Status,
    pub toolchains: Vec<Toolchain>,
}

/// Why nothing is installed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Why {
    /// The catalog has no such version, or none at all.
    Unlisted,
    /// The version asked for was yanked.
    Yanked,
    /// The version asked for was revoked.
    Revoked,
    /// None was asked for, and every one was yanked or revoked.
    NoneActive,
    /// None was asked for, and those that are active are pre-releases, of which this is the newest.
    PreReleasesAlone(Version),
    /// None was asked for, and no active toolchain that it was checked with is there for this computer and promoted.
    NoToolchain,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Choice {
    Take { version: Version, toolchain: rack_release::Version },
    Refuse(Why),
}

/// The model's pick: the version asked for if it is active, or the newest active release, and no pre-release, where none is
/// asked for, with the newest toolchain that may build it here.
///
/// `given` is the toolchain that is asked for by its number, which whoever asks has found to be one that may be used.
pub fn pick(asked: Option<Version>, given: Option<rack_release::Version>, releases: &[Release]) -> Choice {
    let active = || releases.iter().filter(|r| r.state == Status::Active).map(|r| &r.version);
    let Some(version) = asked.or_else(|| active().filter(|v| v.is_release()).max().cloned()) else {
        return Choice::Refuse(match active().max() {
            _ if releases.is_empty() => Why::Unlisted,
            None => Why::NoneActive,
            Some(newest) => Why::PreReleasesAlone(newest.clone()),
        });
    };
    let Some(release) = releases.iter().find(|r| r.version == version) else {
        return Choice::Refuse(Why::Unlisted);
    };
    match release.state {
        Status::Yanked => Choice::Refuse(Why::Yanked),
        Status::Revoked => Choice::Refuse(Why::Revoked),
        Status::Active => match given.or_else(|| release.toolchains.iter().filter(|t| t.state == Status::Active && t.here && t.promoted).map(|t| t.id).max()) {
            None => Choice::Refuse(Why::NoToolchain),
            Some(toolchain) => Choice::Take { version: release.version.clone(), toolchain },
        },
    }
}

/// What is where a program's command goes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum At {
    Nothing,
    /// rack's link to this program.
    Ours,
    /// Anything else.
    Other,
}

/// A program that is installed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Standing {
    pub version: Version,
    /// The one that it was built with.
    pub toolchain: rack_release::Version,
    /// It came from the registry, and not from a project's folder.
    pub published: bool,
    /// Its files are all there, as they were built.
    pub whole: bool,
    /// Every proof was checked on this computer.
    pub proved: bool,
    /// It, a can in it or the toolchain it was built with was revoked since.
    pub revoked: bool,
}

/// What is asked for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Asked {
    pub version: Version,
    /// The toolchain that is asked for by its number.
    pub toolchain: Option<rack_release::Version>,
    /// It is a project's, by --path.
    pub project: bool,
    /// By --verify: every proof is to be checked here.
    pub prove: bool,
    /// By --force: it is to be built whatever is there.
    pub anew: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Act {
    /// A file that rack did not put there is where the command goes.
    Refuse,
    /// What is asked for is there already.
    Keep,
    Build,
}

/// The model's act.
pub fn act(standing: Option<&Standing>, place: At, a: &Asked) -> Act {
    if place == At::Other {
        return Act::Refuse;
    }
    if a.anew || a.project {
        return Act::Build;
    }
    let meets = |s: &Standing| s.version == a.version && a.toolchain.is_none_or(|t| t == s.toolchain) && s.published && s.whole && !s.revoked && (s.proved || !a.prove);
    if place == At::Ours && standing.is_some_and(meets) { Act::Keep } else { Act::Build }
}

/// What the system says of the programs that may run from a version's folder. A process can hide from the others of its user, as one
/// may that holds secrets.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Signs {
    /// A process that does not hide was started from it.
    pub seen: bool,
    /// The system refuses to have a file of it written, since it is being executed.
    pub busy: bool,
    /// This system refuses that of every file that is being executed. Some versions of Linux do not.
    pub refuses: bool,
    /// A process of this user hides which file it was started from.
    pub hidden: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Used {
    Idle,
    Runs,
    /// It cannot be told.
    Untold,
}

/// The model's used: whether a program runs from a folder.
pub fn used(s: Signs) -> Used {
    if s.seen || s.busy {
        Used::Runs
    } else if s.refuses || !s.hidden {
        Used::Idle
    } else {
        Used::Untold
    }
}

/// The folder of one version of a program.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Folder {
    /// The program's command leads to it.
    pub current: bool,
    pub used: Used,
}

/// The model's goes: whether an install or an uninstall removes the folder.
pub fn goes(f: Folder) -> bool {
    !f.current && f.used == Used::Idle
}

/// The model's commands: the file of the package's name, wherever that comes from, or else each of its programs. `files` are those that can be started and
/// lie at the top of its folder.
pub fn commands(name: &str, files: &[&str], programs: &[&str]) -> Vec<String> {
    if files.contains(&name) { vec![name.into()] } else { programs.iter().map(|p| p.to_string()).collect() }
}

/// Who runs `rack install --system`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Caller {
    /// It is root, who alone can put a program in the system's place.
    pub root: bool,
    /// sudo says that another person started it, who is not root.
    pub behind: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Builder {
    Nobody,
    /// The person behind sudo, with their own rights.
    Person,
    /// root, who is alone there.
    Root,
}

/// The model's builder: who builds a program for the system's place. A build may run a build script.
pub fn builder(c: Caller) -> Builder {
    match (c.root, c.behind) {
        (false, _) => Builder::Nobody,
        (true, true) => Builder::Person,
        (true, false) => Builder::Root,
    }
}

/// What there is to know of the leave that AppArmor gives.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Leave {
    /// Whoever installs the program lets it make user namespaces.
    pub asked: bool,
    /// This Linux can keep them from programs that no profile names.
    pub restricts: bool,
    /// It is put where root alone can write, and so is every folder above.
    pub closed: bool,
}

/// The model's profiled: whether rack gives a program a profile.
pub fn profiled(l: Leave) -> bool {
    l.asked && l.restricts && l.closed
}

/// The model's revoked: whether something of an installed program was revoked. The parts are the
/// program itself, its cans and its toolchain, with the states that the catalog gives them: `None` for
/// what it does not list, as a project of one's own.
pub fn revoked(parts: impl IntoIterator<Item = Option<Status>>) -> bool {
    parts.into_iter().any(|p| p == Some(Status::Revoked))
}

/// The model's tell: whether a command at `now` says that an installed program was revoked, and when
/// that was said last. `reads` is that a person reads what it says, and not CI. Times are Unix seconds.
pub fn tell(reads: bool, found: bool, told_at: u64, now: u64) -> (bool, u64) {
    if reads && found && elapsed(told_at, now) { (true, now) } else { (false, told_at) }
}
