//! The world that journeys are played in, and the terminal they are played on.
//!
//! The world is a registry on the loopback, a user's home with an SDK that compiles nothing, some
//! projects, and a sandbox that plays a script in place of Bazel: what it writes was written by the
//! SDK's Bazel for a real build. All else is rack's own code.

mod scripted;
mod terminal;
mod world;

pub use scripted::{Build, Scripted};
pub use terminal::{Cmd, Ended, Session};
pub use world::{Registry, World, host, manager};
