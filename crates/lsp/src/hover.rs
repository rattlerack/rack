//! What an editor shows of the item that a name leads to, and where that is.

use serde_json::{Value, json};
use rack_source::Led;

use crate::place;
use crate::sources::{Names, Whose};

/// A text in a block that nothing in it ends.
pub fn fenced(language: &str, text: &str) -> String {
    let longest = text.split(|c| c != '`').map(str::len).max().unwrap_or(0);
    let fence = "`".repeat(longest.max(2) + 1);
    format!("{fence}{language}\n{text}\n{fence}")
}

/// A text as code in a line, which nothing in it ends: a stranger's may hold what would else draw a picture from the web. A line's end in it is a space.
pub fn coded(text: &str) -> String {
    let text = text.split_whitespace().collect::<Vec<_>>().join(" ");
    let fence = "`".repeat((1..).find(|n| text.split(|c| c != '`').all(|run| run.len() != *n)).expect("a text has not every number of them"));
    let pad = if text.starts_with('`') || text.ends_with('`') { " " } else { "" };
    format!("{fence}{pad}{text}{pad}{fence}")
}

/// The item's declaration with its contract, its conditions, its documentation and where it is from, in that order.
pub fn said(names: &Names, led: Led, markdown: bool) -> String {
    let n = names.world().named(led);
    let (_, from, whose) = names.place(led);
    // Another crate's struct is shown as its users see it, and a trait or a macro without what is in it.
    let less = whose != Whose::Own || names.world().is_shown_closed(led);
    let text = n.text.open.filter(|_| less).unwrap_or(n.text.whole);
    let code = n.header.into_iter().chain([text]).collect::<Vec<_>>().join("\n");
    let mut parts = vec![if markdown { fenced("rattle", &code) } else { code }];
    let quoted = |t: &str| if markdown { coded(t) } else { t.to_string() };
    let mut about: Vec<String> = n.conditions.iter().map(|c| quoted(c)).collect();
    if n.total {
        about.push(format!("{}: it has to be proved to end, and without a panic", quoted("total")));
    }
    if !about.is_empty() {
        parts.push(about.join("\n\n"));
    }
    if !n.docs.is_empty() {
        parts.push(if markdown { rack_doc::tame(&n.docs) } else { n.docs });
    }
    parts.push(format!("{} · {from} · {}", quoted(&n.path.join("::")), quoted(&format!("{}:{}", n.file, n.line))));
    parts.join("\n\n")
}

/// Where the item is declared, at its name.
pub fn definition(names: &Names, led: Led) -> Value {
    place_in(names, led, names.world().named(led).at)
}

/// The place of some bytes of the file that has an item.
pub fn place_in(names: &Names, led: Led, at: std::ops::Range<usize>) -> Value {
    let file = names.world().named(led).file;
    let (dir, ..) = names.place(led);
    let text = names.world().known(led.known).file(&file).unwrap_or("");
    json!({"uri": place::uri_of(&dir.join(&file)), "range": place::span(text, at)})
}
