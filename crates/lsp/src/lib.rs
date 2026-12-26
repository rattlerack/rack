//! `rack lsp`: the Language Server Protocol over stdio, the same server for every editor.
//!
//! [`serve`] is the server. When a file of a project is opened or saved it runs `rack check`, as a person would, and marks what
//! that answers: so a check has the confinement, the locks and the words it has anywhere. It hands hover, definition,
//! formatting and colours of .antt files to the AnTT of the project's own toolchain, which [`session`] runs confined.
//!
//! It also says what is open in the function at a place, for a panel beside the code, leads from a function to its proofs and
//! back, and has the editor write the start of a proof that is missing.

pub mod decide;
mod goals;
mod layout;
mod marks;
mod place;
mod proofs;
mod server;
pub mod session;
mod wire;

pub use server::{Setup, serve};
