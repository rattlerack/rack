//! The licences a can may be under (specification section 5): every one of the SPDX licence list that the OSI has
//! approved, the FSF calls free or Fedora allows for code, alone or in an expression; the texts that a can under it holds, and whether its
//! licence files are those; and what it asks of whoever passes on a program made with the can.
//!
//! The decisions are the Lean model's (`formal/RackFormal/Licences.lean`), definition by definition: [`Table::refuse`],
//! [`Table::texts`], [`fault`], [`Table::offers`] and [`Table::asks`]. A defect is fixed in the model first. What the
//! model takes as given is here: the table, which `examples/spdx.rs` makes from SPDX's list, and
//! which texts a file is made of ([`Table::made_of`]).

use std::collections::BTreeMap;
use std::io::Read;
use std::sync::OnceLock;

use rack_schema::{Expr, Term};

mod text;
use text::{Letters, Part};

/// The one licence file that every released rack takes in a can.
pub const LICENSE_FILE: &str = "LICENSE";

/// Whether a file of a crate's folder, or of its repository's root, has a licence's name.
pub fn is_licence_file(name: &str) -> bool {
    let name = name.to_ascii_uppercase();
    !name.contains('/') && ["LICENSE", "LICENCE", "COPYING", "UNLICENSE"].iter().any(|l| name.starts_with(l))
}

/// The text of the Apache License 2.0, as the Apache Software Foundation publishes it.
pub fn apache2() -> &'static [u8] {
    include_bytes!("../texts/Apache-2.0.txt")
}

/// The letters and digits of a text, as the table's templates have them.
#[doc(hidden)]
pub fn letters(s: &str) -> String {
    text::letters(s)
}

/// What the table says of a licence's identifier: the model's `Standing`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Standing {
    /// It is an open-source licence, with the keys of the texts that a can under it holds.
    Taken { texts: Vec<String>, asks: bool },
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

/// A can's licence file, with the keys of the texts it is made of, one after another, or none when it is not made of
/// licence texts alone: the model's `File`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct File {
    pub name: String,
    pub holds: Vec<String>,
}

/// What is wrong with a can's licence files: the model's `Fault`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Fault {
    /// The can's licence is one of the first by itself, so its text stands in LICENSE alone.
    NotInLicense(String),
    /// A file is something else than texts of the licences that rack.toml declares.
    OtherText(String),
    /// No file has these texts.
    Missing(Vec<String>),
}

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
    /// The key of each exception's text.
    pub exceptions: BTreeMap<String, String>,
    templates: BTreeMap<String, Vec<Part>>,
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
        let mut t = Table { version: String::new(), fedora: String::new(), licences: BTreeMap::new(), exceptions: BTreeMap::new(), templates: BTreeMap::new() };
        let split = |s: &str| s.split(',').map(str::to_string).collect::<Vec<_>>();
        for line in data.lines() {
            let words: Vec<&str> = line.split(' ').collect();
            match words[..] {
                ["V", version, fedora] => (t.version, t.fedora) = (version.into(), fedora.into()),
                ["W", id] => drop(t.licences.insert(id.into(), Standing::Unclear { choices: vec![] })),
                ["L", id, asks, texts] => drop(t.licences.insert(id.into(), Standing::Taken { texts: split(texts), asks: asks == "asks" })),
                ["U", id, choices] => drop(t.licences.insert(id.into(), Standing::Unclear { choices: split(choices) })),
                ["N", id] => drop(t.licences.insert(id.into(), Standing::NotOpen)),
                ["X", id, key] => drop(t.exceptions.insert(id.into(), key.into())),
                ["T", key, template] => drop(t.templates.insert(key.into(), text::read(template))),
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
            Some(Standing::Taken { .. }) => x.exception.as_ref().filter(|e| !self.exceptions.contains_key(*e)).map(|e| Refusal::UnknownException(e.clone())),
        }
    }

    /// Why no can is taken under an expression, by its first licence that is refused.
    pub fn refuse(&self, e: &Expr) -> Option<Refusal> {
        match e {
            Expr::Term(x) => self.refuse_term(x),
            Expr::Both(a, b) | Expr::Either(a, b) => self.refuse(a).or_else(|| self.refuse(b)),
        }
    }

    /// The keys of the texts that a can under an expression holds: that of every licence it names, also of one that is
    /// offered as a choice, since the choice is its user's.
    pub fn texts(&self, e: &Expr) -> Vec<String> {
        match e {
            Expr::Term(x) => {
                let mut texts = match self.licences.get(&x.licence) {
                    Some(Standing::Taken { texts, .. }) => texts.clone(),
                    _ => vec![],
                };
                texts.extend(x.exception.as_ref().and_then(|e| self.exceptions.get(e)).cloned());
                texts
            }
            Expr::Both(a, b) | Expr::Either(a, b) => [self.texts(a), self.texts(b)].concat(),
        }
    }

    /// The choices that an expression gives and whose texts are all there: when another text is missing, each of these may
    /// be declared alone.
    pub fn offers(&self, there: &[String], e: &Expr) -> Vec<Expr> {
        let Expr::Either(a, b) = e else { return vec![] };
        let of = |x: &Expr| if self.texts(x).iter().all(|t| there.contains(t)) { vec![x.clone()] } else { self.offers(there, x) };
        [of(a), of(b)].concat()
    }

    /// What an expression asks. Its choice is free, so it asks nothing if one of its choices does.
    pub fn asks(&self, e: &Expr) -> Asks {
        match e {
            Expr::Term(x) => match self.licences.get(&x.licence) {
                Some(Standing::Taken { asks: true, .. }) => Asks { asking: vec![x.licence.clone()], unknown: vec![] },
                Some(Standing::Taken { asks: false, .. }) => Asks::default(),
                _ => Asks { asking: vec![], unknown: vec![x.licence.clone()] },
            },
            Expr::Both(a, b) => self.asks(a).and(self.asks(b)),
            Expr::Either(a, b) => {
                let (a, b) = (self.asks(a), self.asks(b));
                if a.is_nothing() || b.is_nothing() { Asks::default() } else { a.and(b) }
            }
        }
    }

    /// The keys of the known texts that a file is made of, one after another: of those `needed` if it is made of them
    /// alone, since some licences have one text. Otherwise the line of the file, from 1, from which on it is no known text.
    pub fn made_of(&self, needed: &[String], data: &[u8]) -> Result<Vec<String>, usize> {
        let file = String::from_utf8_lossy(data);
        let letters = Letters::of(&file);
        if letters.is_empty() {
            return Err(1);
        }
        let of = |keep: &dyn Fn(&str) -> bool| {
            let texts: Vec<(&str, &[Part])> = self.templates.iter().filter(|(key, _)| keep(key)).map(|(key, parts)| (key.as_str(), &parts[..])).collect();
            letters.made_of(&texts).map(|keys| keys.into_iter().map(str::to_string).collect::<Vec<_>>())
        };
        of(&|key| needed.iter().any(|n| n == key)).or_else(|_| of(&|_| true)).map_err(|far| {
            let at = letters.origin(far.min(letters.len() - 1)).unwrap_or(0);
            file[..at].matches('\n').count() + 1
        })
    }
}

/// Whether a file is made of the texts needed and of nothing else.
pub fn fits(needed: &[String], f: &File) -> bool {
    !f.holds.is_empty() && f.holds.iter().all(|t| needed.contains(t))
}

/// The texts needed that no file has.
pub fn lacking(needed: &[String], files: &[File]) -> Vec<String> {
    needed.iter().filter(|t| !files.iter().any(|f| f.holds.contains(t))).cloned().collect()
}

/// What is wrong with the licence files of a can under `e`, if anything is.
pub fn fault(t: &Table, e: &Expr, files: &[File]) -> Option<Fault> {
    if let Some(f) = files.iter().find(|f| e.is_first() && f.name != LICENSE_FILE) {
        return Some(Fault::NotInLicense(f.name.clone()));
    }
    let needed = t.texts(e);
    if let Some(f) = files.iter().find(|f| !fits(&needed, f)) {
        return Some(Fault::OtherText(f.name.clone()));
    }
    let missing = lacking(&needed, files);
    (!missing.is_empty()).then_some(Fault::Missing(missing))
}

#[cfg(test)]
mod tests;
