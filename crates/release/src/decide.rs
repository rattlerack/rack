//! rack's decisions about its own releases. They follow the Lean model in
//! formal/RackFormal/SelfUpdate.lean definition by definition: [`allowed`], [`elapsed`],
//! [`start`], [`newer`], [`decide_update`] and [`tell`] are its definitions of those names, whose
//! laws formal/RackFormal/SelfUpdateLaws.lean proves: a check starts, and a newer release is told,
//! at most once a day, never in CI, when turned off or from a build from source, and an update
//! never installs an older rack. tests/model checks the two against each other. A defect is fixed
//! in the model first.

/// The least time between two checks, and between two notes: a day, in seconds.
pub const INTERVAL: u64 = 86_400;

/// A version, in its numeric order.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct Version {
    pub major: u64,
    pub minor: u64,
    pub patch: u64,
}

impl Version {
    /// Reads MAJOR.MINOR.PATCH, as rack's versions are written.
    pub fn parse(s: &str) -> Result<Version, String> {
        rack_schema::check_version_string(s).map_err(|e| e.to_string())?;
        let mut parts = s.split('.').map(|p| p.parse::<u64>().map_err(|e| format!("{s:?}: {e}")));
        let mut next = || parts.next().unwrap_or_else(|| Err(format!("{s:?} is not MAJOR.MINOR.PATCH")));
        Ok(Version { major: next()?, minor: next()?, patch: next()? })
    }
}

impl std::fmt::Display for Version {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}.{}.{}", self.major, self.minor, self.patch)
    }
}

/// What decides whether a command looks for a newer release at all.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Setting {
    /// This rack was released: it has a release line.
    pub released: bool,
    /// The command runs in CI.
    pub ci: bool,
    /// The user turned the check off.
    pub off: bool,
    /// The command is one that may look: online, and neither the program's own run nor a command
    /// about rack itself.
    pub looks: bool,
}

/// What rack remembers of its checks. Times are Unix seconds, 0 for never.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct State {
    pub checked_at: u64,
    pub notified_at: u64,
    /// The newest release the last finished check found on this rack's release line.
    pub latest: Option<Version>,
}

/// The model's allowed.
pub fn allowed(s: Setting) -> bool {
    s.released && !s.ci && !s.off && s.looks
}

/// The model's elapsed: a day passed since `since`, or the clock was set back before it.
pub fn elapsed(since: u64, now: u64) -> bool {
    since.saturating_add(INTERVAL) <= now || now < since
}

/// The model's start: whether a command at `now` starts a check, and the state it leaves.
pub fn start(s: Setting, st: State, now: u64) -> (bool, State) {
    if allowed(s) && elapsed(st.checked_at, now) { (true, State { checked_at: now, ..st }) } else { (false, st) }
}

/// The model's newer.
pub fn newer(a: Version, b: Version) -> bool {
    a > b
}

/// What an update to the newest published release does.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UpdateVerdict {
    /// Install it in place of the rack that runs.
    Install,
    /// The rack that runs is as new, or newer: change nothing.
    Keep,
}

/// The model's decideUpdate.
pub fn decide_update(current: Version, published: Version) -> UpdateVerdict {
    if newer(published, current) { UpdateVerdict::Install } else { UpdateVerdict::Keep }
}

/// The model's tell: the release a command of rack `current` tells at `now`, if it tells one, and
/// the state it leaves.
pub fn tell(s: Setting, st: State, current: Version, now: u64) -> (Option<Version>, State) {
    match st.latest {
        Some(v) if allowed(s) && newer(v, current) && elapsed(st.notified_at, now) => (Some(v), State { notified_at: now, ..st }),
        _ => (None, st),
    }
}
