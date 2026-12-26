//! `rack lsp`: the Language Server Protocol over stdio, the same server for every editor.
//!
//! [`serve`] is the server. When a file of a project is opened or saved it runs `rack check`, as a person would, and marks what
//! that answers: so a check has the confinement, the locks and the words it has anywhere. It hands hover, definition,
//! formatting and colours of .antt files to the AnTT of the project's own toolchain, which [`session`] runs confined.

pub mod decide;
mod layout;
mod marks;
mod place;
mod server;
pub mod session;
mod wire;

pub use server::{Setup, serve};
