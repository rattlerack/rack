//! What rack reads in Rattle and AnTT source, without the compiler: the tokens of a text ([`lex`]), whether a
//! crate may have tests ([`shows_tests`]), and a crate's items with their contracts, documentation and places
//! ([`read_crate`]), its functions by the names that the compiler has for them ([`read_functions`]), and what its source says is proved of them ([`read_held`]). For a trace, it marks
//! those functions so that the compiler keeps them apart ([`keep_apart`]).
//!
//! [`starlark`] reads what a BUILD.bazel of an author's says.
//!
//! It follows the compiler's own rules for where a token, a proof text and an item end. A macro is not expanded: what
//! one writes is known to the compiler alone, so [`read_crate`] says where one is called.

mod allowances;
mod apart;
mod code;
mod constants;
mod functions;
mod held;
mod items;
mod lead;
mod lex;
mod names;
mod parse;
pub mod settle;
pub mod starlark;

pub use allowances::{Allowance, Allowed, read_allowances};
pub use apart::{Apart, keep_apart};
pub use code::{ForeignCode, foreign_code, names_crate, shows_tests, written_feature, written_targets};
pub use constants::{Unvalued, read_unvalued};
pub use functions::{Function, read_functions};
pub use held::{Held, HeldFunction, Unsettled, read_held, shows_a_value};
pub use items::{Call, Crate, Declaration, Impl, Item, Kind, Lines, Member, Module, Place, Reexport, Seen, Source, Unread, read_crate};
pub use lead::{Known, Led, Library, Named, Text, Uses, World};
pub use lead::offer::{Closeness, Stand, Standing, What, closeness, word_around};
pub use lex::{Lexeme, Lexed, is_keyword, lex, lex_antt};
pub use parse::{is_total, never_panics};
pub use names::{Generics, Target, spec_names};
