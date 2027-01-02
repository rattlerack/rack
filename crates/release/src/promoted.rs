//! What a command does about a promoted toolchain that is not the user's default: [`offered`], [`act`] and [`tell`] follow the Lean model's
//! definitions of those names (formal/RackFormal/Promotions.lean), whose laws formal/RackFormal/PromotionsLaws.lean proves. A defect is fixed in the
//! model first. [`note`] and [`decline`] keep what was told and asked in a file of its own, which no other rack reads.

use std::path::Path;

use rack_failure::{Code, Error, Result};
use rack_schema::Time;
use serde::{Deserialize, Serialize};

use crate::decide::{Setting, Version, allowed, elapsed};

/// The commands that take note of a promoted toolchain.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Moment {
    Setup,
    Init,
    /// `rack toolchain update`.
    Update,
    /// Any other command, which asks nothing.
    Other,
}

/// What is known where a command runs.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Here {
    /// The user's default toolchain.
    pub own: Option<Version>,
    /// It gives way to the promoted one: it was taken back, or may not be used afresh.
    pub withdrawn: bool,
    /// The toolchain that is promoted for this computer.
    pub promoted: Option<Version>,
    /// The toolchain that the user was last asked about and did not want.
    pub declined: Option<Version>,
}

/// What a command does about the promoted toolchain.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Act {
    /// Go on with what is there.
    Keep,
    /// Install it, and make it the default.
    Take(Version),
    /// Ask whether to.
    Ask(Version),
    /// Change nothing and say how to answer: nobody is there to be asked.
    Unanswered(Version),
    /// Stop and say why: there is no promoted toolchain to take, and rack guesses none.
    Stop,
}

/// The model's offered: the promoted toolchain, where it is to take the place of the user's.
pub fn offered(h: Here) -> Option<Version> {
    let p = h.promoted?;
    match h.own {
        Some(d) if p == d || !(h.withdrawn || p > d) => None,
        _ => Some(p),
    }
}

/// The model's act, at a terminal or not, and with `--yes` or not.
pub fn act(m: Moment, terminal: bool, yes: bool, h: Here) -> Act {
    match (m, offered(h)) {
        (Moment::Other, _) => Act::Keep,
        (_, None) if h.promoted.is_none() && (m == Moment::Update || h.own.is_none()) => Act::Stop,
        (_, None) => Act::Keep,
        (_, Some(p)) if h.own.is_none() => Act::Take(p),
        (Moment::Update, Some(p)) if yes => Act::Take(p),
        (Moment::Update, Some(p)) => if terminal { Act::Ask(p) } else { Act::Unanswered(p) },
        (_, Some(p)) => if terminal && h.declined != Some(p) { Act::Ask(p) } else { Act::Keep },
    }
}

/// The model's tell: the promoted toolchain that a command at `now` tells, if it tells one, and when one was last told.
pub fn tell_promoted(s: Setting, notified_at: u64, h: Here, now: u64) -> (Option<Version>, u64) {
    match offered(h) {
        Some(p) if allowed(s) && h.own.is_some() && h.declined != Some(p) && elapsed(notified_at, now) => (Some(p), now),
        _ => (None, notified_at),
    }
}

const FORMAT: u32 = 1;

/// What was told and asked of promoted toolchains, as promoted-toolchain.json holds it. Times are Unix seconds.
#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq, Eq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Told {
    format: u32,
    /// When one was last told.
    notified_at: u64,
    /// The one that the user was last asked about and did not want.
    declined: Option<String>,
}

/// The record at `path`. It loses nothing that cannot be asked or told again, so one that is missing, or that is not this rack's, says nothing.
fn load(path: &Path) -> Told {
    std::fs::read(path).ok().and_then(|d| serde_json::from_slice::<Told>(&d).ok()).filter(|t| t.format == FORMAT).unwrap_or_default()
}

fn save(path: &Path, told: &Told) -> Result<()> {
    let data = serde_json::to_vec(&Told { format: FORMAT, ..told.clone() }).map_err(|e| Error::wrap(Code::Internal, e, "cannot write what was told of promoted toolchains"))?;
    if let Some(dir) = path.parent() {
        rack_project::ensure_private_dir(dir)?;
    }
    rack_project::write_file_atomic(path, &data, 0o600)
}

/// The toolchain that the user was last asked about and did not want.
pub fn declined(path: &Path) -> Option<Version> {
    load(path).declined.and_then(|v| Version::parse(&v).ok())
}

/// Keeps that the user does not want this toolchain.
pub fn decline(path: &Path, toolchain: Version) -> Result<()> {
    save(path, &Told { declined: Some(toolchain.to_string()), ..load(path) })
}

/// After a command: the promoted toolchain to tell, if there is one to tell now. `here` finds out what is known, which takes longer than to see
/// that one was told today. It is marked told first; where that cannot be, it is not told, or it would be told after every command.
pub fn note_promoted(path: &Path, setting: Setting, now: Time, here: impl FnOnce() -> Option<Here>) -> Option<Version> {
    let (told, now) = (load(path), u64::try_from(now.unix()).unwrap_or(0));
    if !allowed(setting) || !elapsed(told.notified_at, now) {
        return None;
    }
    let (found, notified_at) = tell_promoted(setting, told.notified_at, Here { declined: declined(path), ..here()? }, now);
    let found = found?;
    save(path, &Told { notified_at, ..told }).ok()?;
    Some(found)
}
