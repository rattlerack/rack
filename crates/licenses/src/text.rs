//! Whether a file is made of licences' texts: SPDX's templates over the letters and digits of a file alone, so
//! that line breaks, bullets, quotes and decoration do not matter.
//!
//! A template has places where texts differ: a copyright line, a name, a number. What stands there is the
//! author's to write, so a condition of theirs could be put there and go unseen. So a place takes what belongs
//! there, names, years, titles and addresses, and no prose: no word that states terms, and no two words on end that
//! are written small and are not such as stand in a copyright line. It is bounded too. A file with anything else in a
//! place is not the licence's text.

use std::collections::{BTreeMap, BTreeSet};


/// Words that state terms, or take them back. None stands in a copyright line, a name, a title or a number.
const TERMS: &[&str] = &[
    "agree", "agreement", "allowed", "buy", "charge", "commercial", "commercially", "condition", "conditions", "except", "excluding", "exclusively", "fee", "fees", "forbidden", "however", "liable", "may",
    "must", "no", "non", "noncommercial", "not", "nor", "notwithstanding", "only", "owe", "owes", "paid", "pay", "payment", "pays", "permission", "permitted", "profit", "prohibited", "provided", "purpose", "purposes",
    "require", "required", "requires", "restricted", "restriction", "restrictions", "sell", "sold", "shall", "should", "terminate", "terminates", "unless", "use", "used", "uses",
    "using", "warranty", "without",
];

/// Words that are written small in a copyright line, a name or a title.
const SMALL: &[&str] = &[
    "a", "al", "all", "an", "and", "at", "author", "authors", "by", "c", "co", "com", "contributing", "contributor", "contributors", "copr", "copyright", "da", "de", "den", "der", "des", "developer",
    "developers", "di", "dot", "du", "et", "for", "from", "gmail", "group", "holder", "holders", "in", "inc", "individual", "its", "la", "le", "license", "licence", "listed", "llc", "ltd", "maintainer",
    "maintainers", "members", "of", "on", "or", "other", "others", "owner", "owners", "portions", "present", "project", "reserved", "respective", "rights", "team", "the", "their", "to", "und",
    "van", "version", "von", "y",
];

/// A part of a template.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Part {
    /// Letters and digits that are there as they are.
    Text(String),
    /// A place for up to so many letters and digits of the author's.
    Place(usize),
    /// One or more digits.
    Digits,
    /// One of these.
    Any(Vec<Vec<Part>>),
}

/// Reads a template as `examples/spdx.rs` writes it: letters and digits stand for themselves, `~N;` is a
/// place, `#` digits, and `{a|b}` a choice.
pub(crate) fn read(s: &str) -> Vec<Part> {
    fn run(s: &mut std::iter::Peekable<std::str::Chars>) -> Vec<Part> {
        let mut out = Vec::new();
        while let Some(&c) = s.peek() {
            match c {
                '|' | '}' => break,
                '{' => {
                    let mut any = Vec::new();
                    while s.next() != Some('}') {
                        any.push(run(s));
                        if s.peek() == Some(&'}') {
                            s.next();
                            break;
                        }
                    }
                    out.push(Part::Any(any));
                }
                '~' => {
                    s.next();
                    let n: String = std::iter::from_fn(|| s.next_if(char::is_ascii_digit)).collect();
                    s.next();
                    out.push(Part::Place(n.parse().expect("a place says how much it takes")));
                }
                '#' => {
                    s.next();
                    out.push(Part::Digits);
                }
                _ => out.push(Part::Text(std::iter::from_fn(|| s.next_if(|c| !"|}{~#".contains(*c))).collect())),
            }
        }
        out
    }
    run(&mut s.chars().peekable())
}

/// A file's letters and digits in lower case, and what is needed to say where it departs from a text.
pub(crate) struct Letters {
    text: String,
    /// For each byte of `text`, where its character is in the file.
    from: Vec<usize>,
    /// For each byte of `text` and its end, how far a place that begins there may go at most: to the word that states
    /// terms, or that makes prose of the one before it.
    limits: Vec<usize>,
}

/// The letters and digits of a text, as templates have them: a copyright sign is a `c`, as `(c)` is, and an
/// address says nothing of how it is fetched.
pub(crate) fn letters(s: &str) -> String {
    Letters::of(s).text
}

impl Letters {
    pub(crate) fn of(s: &str) -> Letters {
        let (mut text, mut from, mut stops) = (String::new(), Vec::new(), Vec::new());
        // Where the word before this one begins, when it is written small and is not one of a name's.
        let mut plain: Option<usize> = None;
        let mut rest = s;
        let word_at = |c: char| c.is_alphanumeric() || c == '©';
        while let Some(i) = rest.find(word_at) {
            let start = s.len() - rest.len() + i;
            let word: &str = &s[start..];
            let end = if word.starts_with('©') { '©'.len_utf8() } else { word.find(|c: char| !c.is_alphanumeric()).unwrap_or(word.len()) };
            let word = &word[..end];
            rest = &s[start + end..];
            if matches!(word.to_ascii_lowercase().as_str(), "http" | "https") && rest.starts_with("://") {
                continue;
            }
            let lower = if word == "©" { "c".to_string() } else { word.to_lowercase() };
            // An address is one word of a name, however many it has in it.
            let (left, right) = (s[..start].char_indices().rev().find(|(_, c)| c.is_whitespace()).map_or(0, |(i, c)| i + c.len_utf8()), s[start..].find(char::is_whitespace).map_or(s.len(), |i| start + i));
            let address = s[left..right].contains('@') || s[left..right].contains("://") || s[left..right].trim_end_matches(['.', ',', ')', '>']).contains('.');
            let small = word.starts_with(char::is_lowercase) && !address && !SMALL.contains(&lower.as_str());
            // `rattle-network` and `author's` are one word each.
            let joined = s[..start].ends_with(['-', '_', '\'', '’']) && start > 0 && s[..start].trim_end_matches(['-', '_', '\'', '’']).ends_with(char::is_alphanumeric);
            if TERMS.contains(&lower.as_str()) {
                stops.push((text.len(), text.len()));
            } else if let Some(before) = plain.filter(|_| small && !joined) {
                stops.push((before, text.len()));
            }
            if !joined {
                plain = small.then_some(text.len());
            }
            text.push_str(&lower);
            from.resize(text.len(), start);
        }
        let mut limits = vec![usize::MAX; text.len() + 1];
        for (begin, stop) in stops {
            limits[begin] = limits[begin].min(stop);
        }
        for i in (0..text.len()).rev() {
            limits[i] = limits[i].min(limits[i + 1]);
        }
        Letters { text, from, limits }
    }

    pub(crate) fn is_empty(&self) -> bool {
        self.text.is_empty()
    }

    pub(crate) fn len(&self) -> usize {
        self.text.len()
    }

    /// Where in the file the byte `at` of its letters is from.
    pub(crate) fn origin(&self, at: usize) -> Option<usize> {
        self.from.get(at).copied()
    }

    /// Every end of `parts` from one of `starts`. `far` becomes the furthest that any text of them reached.
    fn ends(&self, parts: &[Part], starts: BTreeSet<usize>, far: &mut usize) -> BTreeSet<usize> {
        let mut at = starts;
        for part in parts {
            at = match part {
                Part::Text(t) => at.into_iter().filter(|&i| self.text[i..].starts_with(t.as_str())).map(|i| i + t.len()).collect(),
                Part::Digits => {
                    let digits = |i: usize| self.text.as_bytes()[i..].iter().take_while(|b| b.is_ascii_digit()).count();
                    at.into_iter().flat_map(|i| i + 1..=i + digits(i)).collect()
                }
                Part::Place(n) => {
                    let mut out = BTreeSet::new();
                    let mut done = 0;
                    for i in at {
                        let end = (i + n).min(self.text.len()).min(self.limits[i]);
                        out.extend((i.max(done)..=end).filter(|&e| self.text.is_char_boundary(e)));
                        done = done.max(end + 1);
                    }
                    out
                }
                Part::Any(any) => any.iter().flat_map(|parts| self.ends(parts, at.clone(), far)).collect(),
            };
            let Some(&last) = at.last() else { return at };
            if !matches!(part, Part::Place(_)) {
                *far = (*far).max(last);
            }
        }
        at
    }

    /// The texts, by key, that the whole file is made of, one after another; or how far any of them goes.
    pub(crate) fn made_of<'t>(&self, texts: &[(&'t str, &[Part])]) -> Result<Vec<&'t str>, usize> {
        // How each place was first reached: from where, and by which text.
        let mut reached: BTreeMap<usize, Option<(usize, &'t str)>> = BTreeMap::from([(0, None)]);
        let (mut next, mut far) = (0, 0);
        loop {
            for (key, parts) in texts {
                for end in self.ends(parts, BTreeSet::from([next]), &mut far) {
                    if end > next {
                        reached.entry(end).or_insert(Some((next, *key)));
                    }
                }
            }
            if reached.contains_key(&self.len()) {
                break;
            }
            // Where a text may have ended is many places when its end is one of the author's.
            next = *reached.range(next + 1..).next().ok_or(far)?.0;
        }
        let (mut keys, mut at) = (Vec::new(), self.len());
        while let Some((from, key)) = reached[&at] {
            keys.push(key);
            at = from;
        }
        keys.reverse();
        Ok(keys)
    }
}
