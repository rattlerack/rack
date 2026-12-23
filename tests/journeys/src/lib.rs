//! The world that journeys are played in, and the terminal they are played on.
//!
//! The world is a registry on the loopback, a user's home with a toolchain that compiles nothing, some
//! projects, and a sandbox that plays a script in place of Bazel: what it writes was written by the
//! Toolchain's Bazel for a real build. All else is rack's own code.

mod scripted;
mod terminal;
mod world;

/// What a user's first build with the journeys' toolchain says, once.
pub const TOLD_ONCE: &str = "toolchain 0.1.0 cannot take proof results from earlier builds, so each build proves everything again; a later toolchain can";

pub use scripted::{Build, Scripted};
pub use terminal::{Cmd, Ended, Session};
pub use world::{Registry, World, host, manager};
