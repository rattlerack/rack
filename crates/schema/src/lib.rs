//! rack's JSON documents: the strict JSON every document uses, its RFC 8785 canonical form,
//! and the schemas of specification sections 7 and 8. Every document rack reads is checked
//! field by field, and every one it writes is canonical.

use std::fmt;

pub mod base64;
mod canonical;
mod documents;
mod encode;
mod fields;
pub mod gourl;
mod json;
mod ledger;
mod publish;
mod sdk;
mod time;

pub use canonical::{canonical, canonical_bytes, format_number};
pub use documents::*;
pub use encode::{m, nullable, string_map};
pub use fields::{FieldError, MAX_URL_LENGTH, is_uuid, parse_https_url, parse_release_url};
pub use json::{Kind, MAX_DEPTH, MAX_SAFE_INTEGER, Member, Mode, SyntaxError, Value, parse};
pub use ledger::*;
pub use publish::*;
pub use sdk::*;
pub use time::{Time, format_time, from_civil, parse_time};

/// Why a document was refused.
#[derive(Debug, Clone, PartialEq)]
pub enum Error {
    /// Malformed or rejected JSON.
    Syntax(SyntaxError),
    /// A document longer than the limit its caller allows.
    TooLarge { size: usize, limit: usize },
    /// A NaN or an infinity, which JSON cannot carry.
    NotFinite,
    /// A field that is missing, unknown or invalid.
    Field(FieldError),
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Error::Syntax(e) => e.fmt(f),
            Error::TooLarge { size, limit } => write!(f, "JSON document exceeds its size limit: {size} bytes, limit {limit}"),
            Error::NotFinite => f.write_str("JSON numbers must be finite"),
            Error::Field(e) => e.fmt(f),
        }
    }
}

impl std::error::Error for Error {}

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
