//! rack's documents: the manifest, rack.toml, which its author writes; the strict JSON of every
//! other document, its RFC 8785 canonical form, and the schemas of specification sections 7 and
//! 8. Every document rack reads is checked field by field, and every JSON document it writes is
//! canonical.

use std::fmt;

pub mod base64;
mod canonical;
mod cans;
mod documents;
mod encode;
mod entry;
mod facts;
mod fields;
pub mod gourl;
pub mod growing;
mod json;
mod ledger;
mod libraries;
mod manifest;
mod licence;
pub mod names;
mod platforms;
mod promotions;
mod publish;
mod seen;
mod statement;
mod toolchain;
mod time;
pub mod version;
mod workspace;

pub use canonical::{canonical, canonical_bytes, format_number};
pub use cans::{Cans, FIRST_RACK, KINDS_RACK, LIBRARIES_RACK, Need, SETTINGS_RACK, TERMS_RACK, THIS_RACK, rack_for};
pub use documents::*;
pub use encode::{m, nullable, string_map};
pub use entry::*;
pub use facts::*;
pub use statement::*;
pub use fields::{FieldError, MAX_URL_LENGTH, address_part, is_uuid, parse_https_url, parse_release_url};
pub use json::{Kind, MAX_DEPTH, MAX_SAFE_INTEGER, Member, Mode, SyntaxError, Value, parse};
pub use ledger::*;
pub use libraries::{LIBRARIES, Libraries, Library};
pub use licence::{Expr, FIRST_LICENCES, MAX_LICENCE_BYTES, Term};
pub use manifest::{LICENSE_FILES, LINKS, Manifest, ReadFrom, in_variable, with_tests};
pub use platforms::*;
pub use promotions::*;
pub use seen::*;
pub use version::{Version, compare_versions};
pub use publish::*;
pub use toolchain::*;
pub use workspace::*;
pub use time::{Time, format_time, from_civil, parse_time};

/// Why a document was refused.
#[derive(Debug, Clone, PartialEq)]
pub enum Error {
    /// Malformed or rejected JSON.
    Syntax(SyntaxError),
    /// Malformed TOML, or a key given twice, at a line of the file.
    Toml { line: usize, msg: String },
    /// A document longer than the limit its caller allows.
    TooLarge { size: usize, limit: usize },
    /// A NaN or an infinity, which JSON cannot carry.
    NotFinite,
    /// A field that is missing, unknown or invalid.
    Field(FieldError),
    /// A document that may grow needs these, which this rack does not understand.
    NeedsNewerRack(Vec<String>),
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Error::Syntax(e) => e.fmt(f),
            Error::Toml { line, msg } => write!(f, "line {line}: {msg}"),
            Error::TooLarge { size, limit } => write!(f, "the document exceeds its size limit: {size} bytes, limit {limit}"),
            Error::NotFinite => f.write_str("JSON numbers must be finite"),
            Error::Field(e) => e.fmt(f),
            Error::NeedsNewerRack(needs) => write!(f, "it needs what this rack does not understand ({}): run `rack self update`", needs.join(", ")),
        }
    }
}

impl std::error::Error for Error {}

impl Error {
    /// Whether the document has a field that this rack does not know, which a newer one may.
    pub fn is_unknown_field(&self) -> bool {
        matches!(self, Error::Field(e) if e.msg == fields::UNKNOWN)
    }
}

impl From<SyntaxError> for Error {
    fn from(e: SyntaxError) -> Error {
        Error::Syntax(e)
    }
}

impl Error {
    /// The field error, if this is one.
    pub fn field(&self) -> Option<&FieldError> {
        match self {
            Error::Field(e) => Some(e),
            _ => None,
        }
    }
}

#[cfg(test)]
mod canonical_test;
#[cfg(test)]
mod documents_test;
#[cfg(test)]
mod entry_test;
#[cfg(test)]
mod statement_test;
#[cfg(test)]
mod manifest_test;
#[cfg(test)]
mod names_test;
