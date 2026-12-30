//! The programs that `rack install` puts on a user's PATH (specification sections 7.6 and 8.2): what
//! it takes, what it may replace, when an old version goes, and what is said of a revoked one.

mod decide;
mod running;
mod store;

pub use decide::{Act, Asked, At, Choice, Folder, Release, Signs, Standing, Toolchain, Used, Why, act, goes, pick, revoked, tell, used};
pub use store::{in_the_way, File, Installed, Program, Programs, Record, RecordedCan, Removed};

#[cfg(test)]
mod store_test;
