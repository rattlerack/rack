//! Asking a person: one of several things, or a value typed.

use std::io;
use std::time::Duration;

use crate::block::{Block, size};
use crate::keys::{Key, Keys};
use crate::lines::Out;
use crate::style::{Paint, Row, Style, width};

/// How often a question looks whether the command was interrupted.
const LOOK: Duration = Duration::from_millis(100);

/// Up to this many options are read at a glance, with nothing to filter.
const GLANCE: usize = 5;

/// The most rows a picker's options take.
const OPTIONS: usize = 10;

/// One thing to choose.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Choice {
    /// What the command line would say.
    pub value: String,
    /// What it is.
    pub what: String,
}

/// Where questions are asked, and what ends one unanswered.
pub struct Asker<'a> {
    pub out: Out,
    pub style: Style,
    /// Whether the command was interrupted.
    pub stop: &'a dyn Fn() -> bool,
}

/// What a picker shows: what was typed to filter by, and the option selected among those left.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
struct Picking {
    filter: String,
    at: usize,
}

/// The options that have every word typed, in their value or in what they are.
fn left(choices: &[Choice], filter: &str) -> Vec<usize> {
    let words: Vec<String> = filter.to_lowercase().split_whitespace().map(str::to_string).collect();
    let has = |c: &Choice| {
        let text = format!("{} {}", c.value, c.what).to_lowercase();
        words.iter().all(|w| text.contains(w.as_str()))
    };
    (0..choices.len()).filter(|i| has(&choices[*i])).collect()
}

/// What a key makes of a picker.
enum Next {
    Go(Picking),
    Chosen(usize),
    Declined,
}

fn press(p: Picking, key: Key, choices: &[Choice]) -> Next {
    let left_now = left(choices, &p.filter);
    let filters = choices.len() > GLANCE;
    match key {
        Key::Esc => Next::Declined,
        Key::Enter => left_now.get(p.at).map_or(Next::Go(p), |i| Next::Chosen(*i)),
        Key::Up => Next::Go(Picking { at: p.at.saturating_sub(1), ..p }),
        Key::Down => Next::Go(Picking { at: (p.at + 1).min(left_now.len().saturating_sub(1)), ..p }),
        Key::Backspace if filters => {
            let mut filter = p.filter;
            filter.pop();
            Next::Go(Picking { filter, at: 0 })
        }
        Key::Char(c) if filters => Next::Go(Picking { filter: p.filter + c.encode_utf8(&mut [0; 4]), at: 0 }),
        _ => Next::Go(p),
    }
}

/// A picker's rows. `flag` is what the command line would say before the value chosen.
fn picker(what: &str, flag: &str, choices: &[Choice], p: &Picking, style: Style, lines: usize) -> Vec<Row> {
    let (left, filters) = (left(choices, &p.filter), choices.len() > GLANCE);
    let mut head = Row::new().with(Paint::Name, &format!("Choose {what}:"));
    if filters {
        head = head.with(Paint::Plain, &format!(" {}", p.filter)).with(Paint::Aside, &format!("  {}/{}", left.len(), choices.len()));
    }
    let mut rows = vec![head];
    let shown = OPTIONS.min(lines.saturating_sub(4)).max(1);
    let first = p.at.saturating_sub(shown - 1);
    let pad = left.iter().map(|i| width(&choices[*i].value)).max().unwrap_or(0).min(36);
    for (at, i) in left.iter().enumerate().skip(first).take(shown) {
        let c = &choices[*i];
        let (pointer, paint) = if at == p.at { (style.pointer(), Paint::Active) } else { (" ", Paint::Plain) };
        let gap = " ".repeat(pad.saturating_sub(width(&c.value)) + 2);
        rows.push(Row::new().with(paint, &format!("{pointer} {}", c.value)).with(Paint::Plain, &gap).with(Paint::Aside, &c.what));
    }
    let mut keys = vec![];
    if filters {
        keys.push("type to filter".to_string());
    }
    match (p.at > 0, p.at + 1 < left.len()) {
        (true, true) => keys.push(style.mark("↑ ↓ move", "Up/Down move").into()),
        (true, false) => keys.push(style.mark("↑ move", "Up move").into()),
        (false, true) => keys.push(style.mark("↓ move", "Down move").into()),
        (false, false) => {}
    }
    if left.get(p.at).is_some() {
        keys.push("Enter choose".into());
    }
    keys.push("Esc cancel".into());
    if let Some(i) = left.get(p.at)
        && !flag.is_empty()
    {
        keys.push(format!("the same as {flag} {}", choices[*i].value));
    }
    rows.push(Row::new().with(Paint::Aside, &keys.join(style.dot())));
    rows
}

impl Asker<'_> {
    /// Has a person choose one of `choices`; `None` when they decline.
    pub fn pick(&self, what: &str, flag: &str, choices: &[Choice]) -> io::Result<Option<usize>> {
        let (block, mut keys, mut p) = (Block::open(self.out.clone(), self.style)?, Keys::default(), Picking::default());
        loop {
            block.draw(picker(what, flag, choices, &p, self.style, size().1))?;
            let key = loop {
                if (self.stop)() {
                    return Ok(None);
                }
                if let Some(key) = keys.next(LOOK)? {
                    break key;
                }
            };
            match press(p, key, choices) {
                Next::Go(next) => p = next,
                Next::Chosen(i) => return Ok(Some(i)),
                Next::Declined => return Ok(None),
            }
        }
    }

    /// Has a person type a value; `None` when they decline. `forms` says what it looks like.
    pub fn value(&self, what: &str, forms: &str) -> io::Result<Option<String>> {
        let (block, mut keys, mut typed) = (Block::open(self.out.clone(), self.style)?, Keys::default(), String::new());
        loop {
            let mut told = vec![forms];
            if !typed.is_empty() {
                told.push("Enter give");
            }
            told.push("Esc cancel");
            block.draw(vec![
                Row::new().with(Paint::Name, &format!("{what}: ")).with(Paint::Plain, &typed).with(Paint::Active, "_"),
                Row::new().with(Paint::Aside, &told.join(self.style.dot())),
            ])?;
            let key = loop {
                if (self.stop)() {
                    return Ok(None);
                }
                if let Some(key) = keys.next(LOOK)? {
                    break key;
                }
            };
            match key {
                Key::Esc => return Ok(None),
                Key::Enter if !typed.is_empty() => return Ok(Some(typed)),
                Key::Backspace => {
                    typed.pop();
                }
                Key::Char(c) => typed.push(c),
                _ => {}
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn choices(n: usize) -> Vec<Choice> {
        (0..n).map(|i| Choice { value: format!("can{i}"), what: format!("Thing number {i}") }).collect()
    }

    fn text(rows: &[Row]) -> Vec<String> {
        rows.iter().map(|r| r.render(Style { colour: false, unicode: true }, 100)).collect()
    }

    fn after(mut p: Picking, keys: &[Key], choices: &[Choice]) -> Picking {
        for k in keys {
            match press(p, *k, choices) {
                Next::Go(next) => p = next,
                _ => panic!("{k:?} ended the picker"),
            }
        }
        p
    }

    #[test]
    fn typing_keeps_what_has_every_word() {
        let mut c = choices(8);
        c.push(Choice { value: "hexbite".into(), what: "Hexadecimal encoding".into() });
        assert_eq!(left(&c, "ENCOD hex"), [8]);
        assert_eq!(left(&c, "encod can1"), [0usize; 0]);
        assert_eq!(left(&c, " "), (0..9).collect::<Vec<_>>());
        let p = after(Picking::default(), &[Key::Down, Key::Char('h'), Key::Char('e')], &c);
        assert_eq!(p, Picking { filter: "he".into(), at: 0 }, "typing starts at the first left");
        assert!(matches!(press(p, Key::Enter, &c), Next::Chosen(8)));
    }

    #[test]
    fn a_few_options_are_not_filtered() {
        let c = choices(2);
        assert_eq!(after(Picking::default(), &[Key::Char('x')], &c), Picking::default());
        let rows = text(&picker("what frames is", "--kind", &c, &Picking::default(), Style { colour: false, unicode: true }, 24));
        assert_eq!(rows, ["Choose what frames is:", "› can0  Thing number 0", "  can1  Thing number 1", "↓ move · Enter choose · Esc cancel · the same as --kind can0"]);
    }

    #[test]
    fn only_keys_that_do_something_are_offered() {
        let c = choices(7);
        let keys = |p: Picking| text(&picker("a can", "", &c, &p, Style { colour: false, unicode: true }, 24)).pop().unwrap();
        assert_eq!(keys(Picking::default()), "type to filter · ↓ move · Enter choose · Esc cancel");
        assert_eq!(keys(Picking { at: 3, ..Default::default() }), "type to filter · ↑ ↓ move · Enter choose · Esc cancel");
        assert_eq!(keys(Picking { at: 6, ..Default::default() }), "type to filter · ↑ move · Enter choose · Esc cancel");
        let none = Picking { filter: "zzz".into(), at: 0 };
        assert_eq!(keys(none.clone()), "type to filter · Esc cancel");
        assert!(matches!(press(none, Key::Enter, &c), Next::Go(_)), "Enter chose what is not there");
    }

    #[test]
    fn a_long_list_scrolls_with_what_is_selected() {
        let c = choices(30);
        let p = after(Picking::default(), &[Key::Down; 40], &c);
        assert_eq!(p.at, 29);
        let rows = text(&picker("a can", "", &c, &p, Style { colour: false, unicode: true }, 24));
        assert_eq!(rows.len(), OPTIONS + 2);
        assert!(rows[OPTIONS].starts_with("› can29"), "{rows:?}");
        // On a terminal of few rows, as many as fit.
        assert_eq!(picker("a can", "", &c, &p, Style::default(), 7).len(), 5);
    }
}
