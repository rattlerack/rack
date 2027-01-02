//! rack's own releases (specification section 8.7, F20): the release line a released rack carries,
//! what makes a release trusted, the daily check for a newer one, and installing, updating and
//! removing rack.
//!
//! The design and much of the code are QuickRust's (github.com/machinefabric/quickrust); NOTICE
//! records what was adapted.

mod check;
mod decide;
mod line;
mod package;
mod promoted;
mod published;
mod setup;

pub use check::{State, check, load, note, start_check};
pub use decide::{INTERVAL, Setting, State as CheckState, UpdateVerdict, Version, allowed, decide_update, elapsed, newer, start, tell};
pub use line::{INPUTS, Line, bake, parse_baked};
pub use package::{MARKER, Package};
pub use promoted::{Act, Here, Moment, act, decline, declined, note_promoted, offered, tell_promoted};
pub use published::{APP_ID, ARCHIVE_ROOT, PLATFORM, Release, Source, latest};
pub use setup::{Done, Installation, Uninstalled, Updated};

/// This build's release line, or `None` for a rack built from source.
pub fn baked() -> Option<Line> {
    option_env!("RACK_BAKED_RELEASE_LINE").map(parse_baked)
}

#[cfg(test)]
mod check_test;
#[cfg(test)]
mod line_test;
#[cfg(test)]
mod published_test;
#[cfg(test)]
mod setup_test;
