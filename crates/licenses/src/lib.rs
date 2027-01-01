//! The licences a can may be under (specification section 5): every one of the SPDX licence list that the OSI has
//! approved, the FSF calls free or Fedora allows for code, alone or in an expression; and what it asks of whoever passes on a
//! program made with the can. It is what the author declares: no licence file is read here, and [`terms`] says by its name which files a can
//! has for that.
//!
//! The decisions are the Lean model's (`formal/RackFormal/Licences.lean`), definition by definition: [`Table::refuse`]
//! and [`Table::asks`]. A defect is fixed in the model first. What the model takes as given is here: the table, which `examples/spdx.rs`
//! makes from the two lists.

use std::collections::{BTreeMap, BTreeSet};
use std::io::Read;
use std::sync::OnceLock;

use rack_schema::{Expr, Term};

/// How the names of the files begin in which authors say under what terms a crate is and who made it, in capitals.
const TERMS: [&str; 15] =
    ["LICENSE", "LICENCE", "COPYING", "UNLICENSE", "COPYRIGHT", "NOTICE", "THIRD_PARTY", "THIRD-PARTY", "THIRDPARTY", "AUTHORS", "CONTRIBUTORS", "PATENTS", "CREDITS", "ACKNOWLEDG", "ATTRIBUTION"];

/// The folders in which they keep more of them.
const TERMS_FOLDERS: [&str; 3] = ["LICENSES", "LICENCES", "NOTICES"];

/// A file of terms: a licence, a notice, a list of authors or of what others made, by the names that people give them, in any case. For
/// the path of one from a crate's folder or its repository's root, its name there, or that of the folder of them that it is in; none for
/// any other file.
pub fn terms(path: &str) -> Option<&str> {
    let (top, inside) = path.split_once('/').map_or((path, false), |(top, _)| (top, true));
    let name = top.to_ascii_uppercase();
    (if inside { TERMS_FOLDERS.contains(&name.as_str()) } else { TERMS.iter().any(|t| name.starts_with(t)) }).then_some(top)
}

/// How the names of licence files among them begin.
const LICENCES: [&str; 4] = ["LICENSE", "LICENCE", "COPYING", "UNLICENSE"];

/// Whether a file of terms is a licence by its name, or lies in a folder of them.
pub fn is_licence(path: &str) -> bool {
    terms(path).is_some_and(|name| LICENCES.iter().any(|l| name.to_ascii_uppercase().starts_with(l)))
}

/// A file of terms in a can without a build script, by the racks that take a can with it: the model's `TermsFile`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TermsFile {
    /// Every rack does.
    Always,
    /// Those that know the list of cans beside the catalog.
    WithTheList,
    /// Those that take files of terms by any of these names.
    Later,
}

impl TermsFile {
    /// That of a file at a path for which [`terms`] has a name.
    pub fn of(path: &str) -> TermsFile {
        match path {
            "LICENSE" | "NOTICE" => TermsFile::Always,
            _ if !path.contains('/') && is_licence(path) => TermsFile::WithTheList,
            _ => TermsFile::Later,
        }
    }
}

/// Whether the record of a release under `licence` names the kind of cans whose files of terms a rack from before that kind may not take: the
/// model's `namesTerms`.
pub fn names_terms(licence: &Expr, files: &[TermsFile]) -> bool {
    files.iter().any(|f| match f {
        TermsFile::Always => false,
        TermsFile::WithTheList => licence.is_first(),
        TermsFile::Later => true,
    })
}

/// What the table says of a licence's identifier: the model's `Standing`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Standing {
    /// It is an open-source licence, which may ask something of whoever passes on a program.
    Taken { asks: bool },
    /// SPDX has withdrawn it: it does not say which of these is meant, or, when there are none, has another name now.
    Unclear { choices: Vec<String> },
    /// None of the lists that the table is made of has it as open source.
    NotOpen,
}

/// Why no can is taken under an expression: the model's `Refusal`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Refusal {
    UnknownLicence(String),
    UnclearLicence(String, Vec<String>),
    NotOpen(String),
    UnknownException(String),
}

impl std::fmt::Display for Refusal {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Refusal::UnknownLicence(id) => write!(f, "{id} is no licence of the SPDX list {}: https://spdx.org/licenses has them", table().version),
            Refusal::UnclearLicence(id, choices) if choices.is_empty() => write!(f, "SPDX has withdrawn the identifier {id}: https://spdx.org/licenses says which one the licence has now"),
            Refusal::UnclearLicence(id, choices) => write!(f, "{id} does not say which licence is meant: say {}", choices.join(" or ")),
            Refusal::NotOpen(id) => write!(f, "{id} is not known to rack as an open-source licence: the OSI has not approved it, the FSF does not list it as free, and Fedora does not allow it for code"),
            Refusal::UnknownException(id) => write!(f, "{id} is no exception of the SPDX list {}: https://spdx.org/licenses/exceptions-index.html has them", table().version),
        }
    }
}

impl std::error::Error for Refusal {}

/// What a licence asks of whoever passes on a program made with a can under it: the licences that ask something, and
/// those that this rack does not know. Both are empty when it asks nothing. The model's `Asks`.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Asks {
    pub asking: Vec<String>,
    pub unknown: Vec<String>,
}

impl Asks {
    /// What a licence asks that a signed list gives, whose expression has been read before.
    pub fn of(licence: &str) -> Asks {
        Expr::parse(licence).map(|e| table().asks(&e)).unwrap_or_else(|_| Asks { asking: vec![], unknown: vec![licence.to_string()] })
    }

    /// What a person who takes a can under `licence` is told, or none when it asks nothing.
    pub fn remark(&self, can: &str, licence: &str) -> Option<String> {
        let [asks, unknown] = says();
        let line = if !self.asking.is_empty() {
            asks
        } else if !self.unknown.is_empty() {
            unknown
        } else {
            return None;
        };
        Some(line.replace("{can}", can).replace("{licence}", licence).replace("{unknown}", &self.unknown.join(" and ")))
    }

    pub fn is_nothing(&self) -> bool {
        self.asking.is_empty() && self.unknown.is_empty()
    }

    fn and(self, other: Asks) -> Asks {
        Asks { asking: [self.asking, other.asking].concat(), unknown: [self.unknown, other.unknown].concat() }
    }
}

/// What this rack knows of the SPDX licence list.
#[derive(Debug, Clone)]
pub struct Table {
    /// The version of SPDX's list.
    pub version: String,
    /// And of Fedora's.
    pub fedora: String,
    pub licences: BTreeMap<String, Standing>,
    pub exceptions: BTreeSet<String>,
}

/// What is said of a can whose licence asks something, and of one whose licence this rack does not know, with `{can}`,
/// `{licence}` and `{unknown}` where the values go. The registry's site reads the file too, to say the same: a change of it
/// is a change of the site.
fn says() -> [&'static str; 2] {
    let mut lines = include_str!("../spdx/says.txt").lines();
    [lines.next().expect("says.txt has a line for a licence that asks something"), lines.next().expect("says.txt has a line for a licence that is not known")]
}

/// The table that this rack carries. The registry's site reads `spdx/table.gz` too, for which licences ask something: the form
/// that `examples/spdx.rs` writes is the site's to follow.
pub fn table() -> &'static Table {
    static TABLE: OnceLock<Table> = OnceLock::new();
    TABLE.get_or_init(|| {
        let mut data = String::new();
        flate2::read::GzDecoder::new(&include_bytes!("../spdx/table.gz")[..]).read_to_string(&mut data).expect("rack's table of licences is whole");
        Table::read(&data)
    })
}

impl Table {
    /// Reads the table as `examples/spdx.rs` writes it.
    #[doc(hidden)]
    pub fn read(data: &str) -> Table {
        let mut t = Table { version: String::new(), fedora: String::new(), licences: BTreeMap::new(), exceptions: BTreeSet::new() };
        let split = |s: &str| s.split(',').map(str::to_string).collect::<Vec<_>>();
        for line in data.lines() {
            let words: Vec<&str> = line.split(' ').collect();
            match words[..] {
                ["V", version, fedora] => (t.version, t.fedora) = (version.into(), fedora.into()),
                ["W", id] => drop(t.licences.insert(id.into(), Standing::Unclear { choices: vec![] })),
                ["L", id, asks] => drop(t.licences.insert(id.into(), Standing::Taken { asks: asks == "asks" })),
                ["U", id, choices] => drop(t.licences.insert(id.into(), Standing::Unclear { choices: split(choices) })),
                ["N", id] => drop(t.licences.insert(id.into(), Standing::NotOpen)),
                ["X", id] => drop(t.exceptions.insert(id.into())),
                _ => panic!("rack's table of licences has a line it cannot read: {line:.60}"),
            }
        }
        t
    }

    fn refuse_term(&self, x: &Term) -> Option<Refusal> {
        match self.licences.get(&x.licence) {
            None => Some(Refusal::UnknownLicence(x.licence.clone())),
            Some(Standing::Unclear { choices }) => Some(Refusal::UnclearLicence(x.licence.clone(), choices.clone())),
            Some(Standing::NotOpen) => Some(Refusal::NotOpen(x.licence.clone())),
            Some(Standing::Taken { .. }) => x.exception.as_ref().filter(|e| !self.exceptions.contains(*e)).map(|e| Refusal::UnknownException(e.clone())),
        }
    }

    /// Why no can is taken under an expression, by its first licence that is refused.
    pub fn refuse(&self, e: &Expr) -> Option<Refusal> {
        match e {
            Expr::Term(x) => self.refuse_term(x),
            Expr::Both(a, b) | Expr::Either(a, b) => self.refuse(a).or_else(|| self.refuse(b)),
        }
    }

    /// What an expression asks. Its choice is free, so it asks nothing if one of its choices does.
    pub fn asks(&self, e: &Expr) -> Asks {
        match e {
            Expr::Term(x) => match self.licences.get(&x.licence) {
                Some(Standing::Taken { asks: true }) => Asks { asking: vec![x.licence.clone()], unknown: vec![] },
                Some(Standing::Taken { asks: false }) => Asks::default(),
                _ => Asks { asking: vec![], unknown: vec![x.licence.clone()] },
            },
            Expr::Both(a, b) => self.asks(a).and(self.asks(b)),
            Expr::Either(a, b) => {
                let (a, b) = (self.asks(a), self.asks(b));
                if a.is_nothing() || b.is_nothing() { Asks::default() } else { a.and(b) }
            }
        }
    }
}

#[cfg(test)]
mod tests;
