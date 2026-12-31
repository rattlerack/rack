//! The programs that `rack install` puts on a user's PATH (specification sections 7.6 and 8.2): what
//! it takes, what it may replace, when an old version goes, and what is said of a revoked one.

mod apparmor;
mod decide;
mod running;
mod store;

pub use decide::{Act, Asked, At, Builder, Caller, Choice, Folder, Leave, Release, Signs, Standing, Toolchain, Used, Why, act, builder, commands, goes, pick, profiled, revoked, tell, used};
pub use apparmor::{AppArmor, Profile};
pub use store::{in_the_way, File, Installed, Program, Programs, Record, RecordedCan, Removed, Staged};

#[cfg(test)]
mod store_test;
#[cfg(test)]
mod system_test;
