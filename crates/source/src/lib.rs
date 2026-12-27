//! What rack reads in Rattle and AnTT source, without the compiler: the tokens of a text ([`lex`]), whether a
//! crate may have tests ([`shows_tests`]), and a crate's items with their contracts, documentation and places
//! ([`read_crate`]), and its functions by the names that the compiler has for them ([`read_functions`]).
//!
//! It follows the compiler's own rules for where a token, a proof text and an item end. A macro is not expanded: what
//! one writes is known to the compiler alone, so [`read_crate`] says where one is called.

mod code;
mod functions;
mod items;
mod lead;
mod lex;
mod names;
mod parse;
pub mod settle;

pub use code::{shows_tests, written_targets};
pub use functions::{Function, read_functions};
pub use items::{Call, Crate, Declaration, Impl, Item, Kind, Lines, Member, Module, Place, Reexport, Seen, Source, Unread, read_crate};
pub use lead::{Known, Led, Library, Named, Text, Uses, World};
pub use lead::offer::{Closeness, Stand, Standing, What, closeness, word_around};
pub use lex::{Lexeme, Lexed, is_keyword, lex, lex_antt};
pub use names::{Generics, Target, spec_names};
