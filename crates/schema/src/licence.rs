//! An SPDX licence expression, by its form alone: what rack.toml and a list of cans give as a crate's licence.
//! Which identifiers a can may be under is `rack-licenses`' to say, where a can is taken: a list that names one
//! that this rack does not know yet is read all the same.

use std::fmt;

use crate::fields::field_error;
use crate::Error;

/// The most bytes of an expression.
pub const MAX_LICENCE_BYTES: usize = 256;
/// The deepest that parentheses may stand in one another.
const MAX_NESTING: usize = 8;

/// The licences that every released rack knows, one of which each can of the catalog is under by itself
/// (specification section 5).
pub const FIRST_LICENCES: &[&str] = &["Apache-2.0", "MIT", "BSD-2-Clause", "BSD-3-Clause", "ISC", "Zlib"];

/// One licence of an expression, `ID` or `ID WITH EXCEPTION`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Term {
    pub licence: String,
    pub exception: Option<String>,
}

/// The model's `Expr` (`formal/RackFormal/Licences.lean`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Expr {
    Term(Term),
    /// `a AND b`: both hold.
    Both(Box<Expr>, Box<Expr>),
    /// `a OR b`: whoever uses the can chooses.
    Either(Box<Expr>, Box<Expr>),
}

impl fmt::Display for Expr {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let within = |f: &mut fmt::Formatter<'_>, e: &Expr| if matches!(e, Expr::Either(..)) { write!(f, "({e})") } else { write!(f, "{e}") };
        match self {
            Expr::Term(Term { licence, exception: None }) => f.write_str(licence),
            Expr::Term(Term { licence, exception: Some(e) }) => write!(f, "{licence} WITH {e}"),
            Expr::Both(a, b) => {
                within(f, a)?;
                f.write_str(" AND ")?;
                within(f, b)
            }
            Expr::Either(a, b) => write!(f, "{a} OR {b}"),
        }
    }
}

struct Reader<'a> {
    words: Vec<&'a str>,
    at: usize,
}

impl<'a> Reader<'a> {
    fn take(&mut self, word: &str) -> bool {
        let there = self.words.get(self.at) == Some(&word);
        self.at += usize::from(there);
        there
    }

    fn identifier(&mut self, what: &str) -> Result<&'a str, String> {
        let word = self.words.get(self.at).copied().ok_or_else(|| format!("ends where {what} has to follow"))?;
        let plain = word.starts_with(|c: char| c.is_ascii_alphanumeric()) && word.chars().all(|c| c.is_ascii_alphanumeric() || "-.".contains(c));
        if matches!(word, "AND" | "OR" | "WITH" | "(" | ")") {
            return Err(format!("has {word} where {what} has to be"));
        }
        if let Some(id) = word.strip_suffix('+') {
            return Err(format!("has {word:?}: name the licence that says so itself, such as {id}-or-later"));
        }
        if !plain {
            return Err(format!("has {word:?}, which is not an SPDX identifier"));
        }
        self.at += 1;
        Ok(word)
    }

    fn either(&mut self, depth: usize) -> Result<Expr, String> {
        let mut e = self.both(depth)?;
        while self.take("OR") {
            e = Expr::Either(e.into(), self.both(depth)?.into());
        }
        Ok(e)
    }

    fn both(&mut self, depth: usize) -> Result<Expr, String> {
        let mut e = self.term(depth)?;
        while self.take("AND") {
            e = Expr::Both(e.into(), self.term(depth)?.into());
        }
        Ok(e)
    }

    fn term(&mut self, depth: usize) -> Result<Expr, String> {
        if self.take("(") {
            if depth == MAX_NESTING {
                return Err(format!("has more than {MAX_NESTING} parentheses in one another"));
            }
            let e = self.either(depth + 1)?;
            return if self.take(")") { Ok(e) } else { Err("has a parenthesis that is not closed".into()) };
        }
        let licence = self.identifier("a licence")?.to_string();
        let exception = if self.take("WITH") { Some(self.identifier("an exception")?.to_string()) } else { None };
        Ok(Expr::Term(Term { licence, exception }))
    }
}

impl Expr {
    /// Reads an expression, or says what is wrong with its form.
    pub fn parse(s: &str) -> Result<Expr, String> {
        if s.len() > MAX_LICENCE_BYTES {
            return Err(format!("has {} bytes, more than {MAX_LICENCE_BYTES}", s.len()));
        }
        if s.is_empty() || s.trim() != s || s.chars().any(|c| c != ' ' && c.is_whitespace()) {
            return Err("is not an SPDX licence expression on one line".into());
        }
        let spaced = s.replace('(', " ( ").replace(')', " ) ");
        let mut r = Reader { words: spaced.split_whitespace().collect(), at: 0 };
        let e = r.either(0)?;
        match r.words.get(r.at) {
            None => Ok(e),
            Some(word) => Err(format!("has {word:?} where AND, OR or the end has to be")),
        }
    }

    /// The model's `isFirst`: whether it is one of the first licences by itself.
    pub fn is_first(&self) -> bool {
        matches!(self, Expr::Term(Term { licence, exception: None }) if FIRST_LICENCES.contains(&licence.as_str()))
    }
}

/// Holds a string at `path` to the form of an expression.
pub(crate) fn check_licence(s: &str, path: &str) -> Result<(), Error> {
    Expr::parse(s).map(drop).map_err(|why| field_error(path, format!("{s:?} {why}")))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_expression_reads_as_spdx_binds_it() {
        for (s, want) in [
            ("MIT", "MIT"),
            ("GPL-2.0-only WITH Classpath-exception-2.0", "GPL-2.0-only WITH Classpath-exception-2.0"),
            ("MIT OR Apache-2.0 AND ISC", "MIT OR Apache-2.0 AND ISC"),
            ("(MIT OR Apache-2.0) AND ISC", "(MIT OR Apache-2.0) AND ISC"),
            ("((MIT))", "MIT"),
        ] {
            let e = Expr::parse(s).unwrap();
            assert_eq!(e.to_string(), want);
            assert_eq!(Expr::parse(&e.to_string()).unwrap(), e, "{s} reads otherwise once written");
        }
        assert!(matches!(Expr::parse("MIT OR Apache-2.0 AND ISC").unwrap(), Expr::Either(..)), "AND binds before OR");
    }

    #[test]
    fn what_is_no_expression_is_refused_with_its_reason() {
        let deep = "(".repeat(9) + "MIT" + &")".repeat(9);
        for (s, why) in [
            ("", "is not an SPDX"),
            (" MIT", "is not an SPDX"),
            ("MIT\nISC", "is not an SPDX"),
            ("MIT ISC", "\"ISC\" where AND, OR"),
            ("MIT/Apache-2.0", "not an SPDX identifier"),
            ("MIT OR", "ends where a licence"),
            ("OR MIT", "has OR where a licence"),
            ("(MIT", "not closed"),
            ("MIT WITH", "ends where an exception"),
            ("Apache-2.0+", "Apache-2.0-or-later"),
            (deep.as_str(), "more than 8"),
            ("M".repeat(257).as_str(), "257 bytes"),
        ] {
            let err = Expr::parse(s).unwrap_err();
            assert!(err.contains(why), "{s:?}: {err}");
        }
    }

    #[test]
    fn only_one_of_the_first_by_itself_is_first() {
        for (s, want) in [("MIT", true), ("(MIT)", true), ("MIT OR Apache-2.0", false), ("MIT WITH Classpath-exception-2.0", false), ("0BSD", false)] {
            assert_eq!(Expr::parse(s).unwrap().is_first(), want, "{s}");
        }
    }
}
