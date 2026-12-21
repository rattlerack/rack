//! Whether a newer rack is published, and saying so.
//!
//! Once a day, after a command, a detached, low-priority `rack self check --background` reads the
//! signed manifest `rack self update` installs from and records the newest release of this rack's
//! channel. The command never waits for it, and a later one tells what it found. A check that
//! fails is recorded and tried again a day later, and nothing is said about it.
//!
//! Adapted from QuickRust's src/update_check.rs; NOTICE records the copy.

use std::path::Path;

use rack_failure::{Code, Error, Result};
use rack_schema::Time;
use rack_transport::Cancel;
use serde::{Deserialize, Serialize};

use crate::decide::{self, Setting, Version};
use crate::line::Line;
use crate::published::{Release, Source};

const FORMAT: u32 = 1;

/// What the checks have found, as self-update.json holds it. Times are Unix seconds.
#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq, Eq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct State {
    pub format: u32,
    /// When the last check started, finished or not.
    pub checked_at: u64,
    /// The registry and channel `latest` was read from.
    pub registry: String,
    pub channel: String,
    /// The newest release, as the last check that finished found it.
    pub latest: Option<String>,
    /// Why the last check did not finish, when it did not.
    pub failed: Option<String>,
    /// When a newer release was last told.
    pub notified_at: u64,
}

impl State {
    fn is_of(&self, line: &Line) -> bool {
        self.registry == line.registry && self.channel == line.channel
    }

    /// The model's view of the state: what was found on another release line is not this rack's.
    fn view(&self, line: &Line) -> decide::State {
        let latest = self.latest.as_deref().filter(|_| self.is_of(line)).and_then(|v| Version::parse(v).ok());
        decide::State { checked_at: self.checked_at, notified_at: self.notified_at, latest }
    }
}

/// The state at `path`. It is a record of what can be asked again: a file that is missing or not
/// one of rack's is a state with nothing found yet, and the next check writes it anew.
pub fn load(path: &Path) -> State {
    std::fs::read(path).ok().and_then(|d| serde_json::from_slice::<State>(&d).ok()).filter(|s| s.format == FORMAT).unwrap_or_default()
}

fn save(path: &Path, state: &State) -> Result<()> {
    let data = serde_json::to_vec(&State { format: FORMAT, ..state.clone() }).map_err(|e| Error::wrap(Code::Internal, e, "cannot write the update check's state"))?;
    if let Some(dir) = path.parent() {
        rack_project::ensure_private_dir(dir)?;
    }
    rack_project::write_file_atomic(path, &data, 0o600)
}

fn seconds(now: Time) -> u64 {
    u64::try_from(now.unix()).unwrap_or(0)
}

/// After a command: whether it starts a check now. The check is marked started first, so that the
/// commands until it ends start no other; one that cannot be marked is not started, or it would
/// start after every command.
pub fn start_check(path: &Path, line: &Line, setting: Setting, now: Time) -> bool {
    let mut state = load(path);
    let (starts, next) = decide::start(setting, state.view(line), seconds(now));
    state.checked_at = next.checked_at;
    starts && save(path, &state).is_ok()
}

/// After a command of rack `current`: the newer release to tell, if there is one to tell now. It
/// is marked told first; one that cannot be marked is not told, or it would be told after every
/// command.
pub fn note(path: &Path, line: &Line, setting: Setting, current: Version, now: Time) -> Option<Version> {
    let mut state = load(path);
    let (told, next) = decide::tell(setting, state.view(line), current, seconds(now));
    let told = told?;
    state.notified_at = next.notified_at;
    save(path, &state).ok()?;
    Some(told)
}

/// Reads the newest release from `source` and records at `path` what was found, or why nothing
/// was. A failed check keeps the release an earlier one found on the same line.
pub fn check(path: &Path, source: &Source, cancel: &Cancel, now: Time) -> Result<Option<Release>> {
    let marked = path.exists();
    let found = source.newest(cancel, now);
    if marked && !path.exists() {
        // rack was removed meanwhile: its folders are not made again.
        return found;
    }
    let mut state = load(path);
    if !state.is_of(&source.line) {
        state.latest = None;
    }
    state.checked_at = seconds(now);
    state.registry = source.line.registry.clone();
    state.channel = source.line.channel.clone();
    match &found {
        Ok(release) => {
            state.latest = release.as_ref().map(|r| r.version.to_string());
            state.failed = None;
        }
        Err(e) => state.failed = Some(e.to_string()),
    }
    save(path, &state)?;
    found
}
