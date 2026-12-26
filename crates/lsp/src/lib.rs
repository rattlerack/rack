//! `rack lsp`: the Language Server Protocol over stdio, the same server for every editor.
//!
//! [`serve`] is the server. When a file of a project is opened or saved it runs `rack check`, as a person would, and marks what
//! that answers: so a check has the confinement, the locks and the words it has anywhere. It hands hover, definition,
//! formatting and colours of .antt files to the AnTT of the project's own toolchain, which [`session`] runs confined.
//!
//! In .rt files it answers hover and definition itself, from the sources: [`rack_source::World`] says what a name leads to.
//!
//! What a toolchain's own program knows of the types in a file as it is typed is [`typing`]'s.
//!
//! It also says what is open in the function at a place, for a panel beside the code, leads from a function to its proofs and
//! back, and has the editor write the start of a proof that is missing.

pub mod decide;
mod folders;
mod goals;
mod hover;
mod layout;
mod marks;
mod place;
mod proofs;
mod server;
pub mod session;
mod sources;
pub mod typing;
mod wire;

pub use server::{Setup, serve};
pub use sources::Stores;
