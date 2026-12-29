//! What a search finds: how a query is read, and where a text meets it. The site's search of
//! crates has the same rule, in the JavaScript of its own repository. The other names that both
//! know, and the cases that both are tested on, are in `registry/search/`: a change of the rule
//! is made in both.

use std::collections::BTreeMap;
use std::sync::LazyLock;

use serde::Deserialize;

/// `registry/search/names.json`.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Names {
    /// What a word is called in the crates' own descriptions: any one of these.
    names: BTreeMap<String, Vec<String>>,
    /// Words that say nothing in a search for a crate.
    passed: Vec<String>,
}

static NAMES: LazyLock<Names> = LazyLock::new(|| serde_json::from_str(include_str!("../../../registry/search/names.json")).expect("registry/search/names.json is well formed: a test reads it"));

/// Words that stand side by side: `sha256`, `SHA-256` and `sha 256` are all [sha, 256].
type Term = Vec<String>;

fn is_number(word: &str) -> bool {
    word.starts_with(char::is_numeric)
}

/// The words of a text, in lower case: runs of letters and runs of digits. Each says whether it
/// goes with the one before it: nothing stands between them, or it is a number.
fn split(text: &str) -> Vec<(String, bool)> {
    let mut found: Vec<(String, bool)> = Vec::new();
    // Whether the last character was a digit; None after one that is in no word.
    let mut run = None;
    for c in text.to_lowercase().chars() {
        if !c.is_alphanumeric() {
            run = None;
            continue;
        }
        let digit = c.is_numeric();
        match found.last_mut() {
            Some((word, _)) if run == Some(digit) => word.push(c),
            last => {
                let joined = last.is_some() && (run.is_some() || digit);
                found.push((c.into(), joined));
            }
        }
        run = Some(digit);
    }
    found
}

fn asked(query: &str) -> Vec<Term> {
    let mut terms: Vec<Term> = Vec::new();
    for (word, joined) in split(query) {
        match terms.last_mut() {
            Some(term) if joined => term.push(word),
            _ => terms.push(vec![word]),
        }
    }
    terms
}

/// A term without the s of a plural, where more than three letters are left.
fn singular(term: &Term) -> Term {
    match &term[..] {
        [word] if word.chars().count() > 4 && word.ends_with('s') => vec![word[..word.len() - 1].into()],
        _ => term.clone(),
    }
}

/// A text to be searched.
struct Entry {
    name: String,
    words: Vec<String>,
}

/// What a place in the description has added to it where the word there only begins as the one
/// sought does: more than a description has words.
const BEGUN: usize = 1000;

fn whole(word: &str, sought: &str) -> bool {
    matches!(word.strip_prefix(sought), Some("" | "s" | "es"))
}

/// Where a term is met, the less the better: 0 in the name, then the place of the word in the
/// description, and beyond [`BEGUN`] if it only begins so there. `typing` says that the term may
/// not be typed to its end.
fn direct(entry: &Entry, term: &Term, typing: bool) -> Option<usize> {
    if entry.name.contains(&term.concat()) {
        return Some(0);
    }
    let (sought, before) = term.split_last().expect("a term has a word");
    let at = |meets: &dyn Fn(&str) -> bool| entry.words.windows(term.len()).position(|w| w[..before.len()] == *before && meets(&w[before.len()]));
    if let Some(i) = at(&|w| whole(w, sought)) {
        return Some(i + 1);
    }
    if !typing && is_number(sought) {
        return None;
    }
    at(&|w| w.starts_with(sought.as_str())).map(|i| BEGUN + i + 1)
}

/// One word of a query.
pub(crate) struct Wanted {
    term: Term,
    typing: bool,
    /// Its other names, each all of these.
    others: Vec<Vec<Term>>,
}

impl Wanted {
    fn at(&self, entry: &Entry) -> Option<usize> {
        let others = self.others.iter().filter_map(|other| other.iter().map(|t| direct(entry, t, false)).collect::<Option<Vec<_>>>()?.into_iter().min());
        direct(entry, &self.term, self.typing).into_iter().chain(others).min()
    }
}

/// Where a crate meets a query: the best place, and the sum of all. The less comes first.
pub(crate) type Place = (usize, usize);

/// A query, read.
pub(crate) enum Query {
    /// Nothing is asked for: every crate answers.
    All,
    /// All of these are to be met. There are none in a query of signs alone, which nothing meets.
    Words(Vec<Wanted>),
}

impl Query {
    pub(crate) fn read(query: &str) -> Query {
        if query.trim().is_empty() {
            return Query::All;
        }
        let terms = asked(query);
        let telling: Vec<Term> = terms.iter().filter(|t| !NAMES.passed.contains(&t.concat())).cloned().collect();
        let wanted = if telling.is_empty() { terms } else { telling };
        let last = wanted.len().saturating_sub(1);
        let read = |(i, written): (usize, &Term)| {
            let (term, typing) = (singular(written), i == last);
            let (called, written) = (term.concat(), written.concat());
            let begun = typing && called.chars().count() >= 3;
            let named = NAMES.names.iter().filter(|(name, _)| **name == called || **name == written || begun && name.starts_with(&called));
            let others = named.flat_map(|(_, meant)| meant).map(|m| asked(m).iter().map(singular).collect()).collect();
            Wanted { term, typing, others }
        };
        Query::Words(wanted.iter().enumerate().map(read).collect())
    }

    /// Where a crate meets the query, or None if it lacks a word of it.
    pub(crate) fn place(&self, name: &str, description: &str) -> Option<Place> {
        let wanted = match self {
            Query::All => return Some((0, 0)),
            Query::Words(wanted) => wanted,
        };
        let words = |text| split(text).into_iter().map(|(word, _)| word).collect::<Vec<_>>();
        let entry = Entry { name: words(name).concat(), words: words(description) };
        let places = wanted.iter().map(|w| w.at(&entry)).collect::<Option<Vec<_>>>()?;
        Some((*places.iter().min()?, places.iter().sum()))
    }
}
