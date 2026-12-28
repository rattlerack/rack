//! The reference pages of crates, drawn from their source: `rack doc`'s, and those of the cans on rattlerack.com, which are the
//! same but for the frame around them and the addresses in them.
//!
//! What an author wrote reaches a page through [`Html::text`] alone, which escapes it.

mod color;
mod html;
mod links;
mod local;
mod markdown;
mod pages;

pub use html::Html;
pub use links::{Page, Place};
pub use local::{INDEX, Local, Pages, Part, local_pages};
pub use markdown::tame;
pub use pages::{Shelf, Subject, Unshown};

/// The stylesheet of these pages, whose fonts are files beside it.
pub const STYLE: &str = include_str!("../assets/reference.css");
