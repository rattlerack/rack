//! What rack reads in Rattle and AnTT source, without the compiler: the tokens of a text ([`lex`]), whether a
//! crate may have tests ([`shows_tests`]), and a crate's items with their contracts, documentation and places
//! ([`read_crate`]), and its functions by the names that the compiler has for them ([`read_functions`]). For a trace, it marks
//! those functions so that the compiler keeps them apart ([`keep_apart`]).
//!
//! It follows the compiler's own rules for where a token, a proof text and an item end. A macro is not expanded: what
//! one writes is known to the compiler alone, so [`read_crate`] says where one is called.

mod apart;
mod code;
mod functions;
mod items;
mod lead;
mod lex;
mod names;
mod parse;
pub mod settle;

pub use apart::{Apart, keep_apart};
pub use code::shows_tests;
pub use functions::{Function, read_functions};
pub use items::{Call, Crate, Declaration, Impl, Item, Kind, Lines, Member, Module, Place, Reexport, Seen, Source, Unread, read_crate};
pub use lead::{Known, Led, Library, Named, Text, Uses, World};
pub use lex::{Lexeme, Lexed, is_keyword, lex, lex_antt};
pub use names::{Generics, Target, spec_names};
