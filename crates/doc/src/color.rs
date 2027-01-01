//! Source as HTML, with its words marked for what they are and links from the names that lead somewhere.

use rack_source::{Lexed, Lexeme, is_keyword, lex, lex_antt};

use crate::Html;

/// The language of a text, by its file's or its code block's name for it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Language {
    Rattle,
    Antt,
    Other,
}

impl Language {
    pub fn named(name: &str) -> Language {
        match name {
            "rattle" | "rust" | "rt" | "rs" => Language::Rattle,
            "antt" => Language::Antt,
            _ => Language::Other,
        }
    }
}

/// What the names of a text lead to.
pub(crate) trait Leads {
    /// The address of a name that stands after `specs.` in a proof text.
    fn spec(&self, name: &str) -> Option<String>;
    /// The address of the item that a path in a declaration names.
    fn item(&self, path: &[String]) -> Option<String>;
}

/// Names that lead nowhere.
pub(crate) struct Nowhere;

impl Leads for Nowhere {
    fn spec(&self, _: &str) -> Option<String> {
        None
    }

    fn item(&self, _: &[String]) -> Option<String> {
        None
    }
}

fn class(t: &Lexed) -> Option<&'static str> {
    match t.kind {
        Lexeme::Comment | Lexeme::Doc | Lexeme::InnerDoc => Some("c"),
        Lexeme::Quoted => Some("s"),
        Lexeme::Number => Some("n"),
        Lexeme::Lifetime => Some("l"),
        _ if is_keyword(t) => Some("k"),
        _ => None,
    }
}

/// The source as the lines of a page: no element goes from one line into the next.
pub(crate) fn lines(code: &str, language: Language, leads: &dyn Leads) -> Vec<Html> {
    let mut out = vec![Html::new()];
    if language == Language::Other {
        return code.split('\n').map(|l| std::mem::take(Html::new().text(l))).collect();
    }
    let tokens = if language == Language::Antt { lex_antt(code) } else { lex(code) };
    let mut linked = links(&tokens, leads).into_iter().peekable();
    for (n, t) in tokens.iter().enumerate() {
        let to = linked.next_if(|(at, _)| *at == n).map(|(_, to)| to);
        for (i, part) in t.text.split('\n').enumerate() {
            if i > 0 {
                out.push(Html::new());
            }
            let line = out.last_mut().expect("a text has a line");
            if let Some(to) = &to {
                line.markup("<a href=\"").text(to).markup("\">").text(part).markup("</a>");
            } else if !part.is_empty() {
                line.classed(class(t), part);
            }
        }
    }
    out
}

pub(crate) fn block(code: &str, language: Language, leads: &dyn Leads) -> Html {
    let mut out = Html::new();
    for (n, line) in lines(code, language, leads).iter().enumerate() {
        out.markup(if n > 0 { "\n" } else { "" }).html(line);
    }
    out
}

/// The tokens that are links, by their index, each with its address.
fn links(tokens: &[Lexed], leads: &dyn Leads) -> Vec<(usize, String)> {
    let mut out = Vec::new();
    let solid: Vec<usize> = (0..tokens.len()).filter(|i| !matches!(tokens[*i].kind, Lexeme::Space | Lexeme::Comment | Lexeme::Doc | Lexeme::InnerDoc)).collect();
    let text = |k: usize| solid.get(k).map_or("", |i| tokens[*i].text);
    let mut k = 0;
    while k < solid.len() {
        let t = &tokens[solid[k]];
        let before = |n: usize| k.checked_sub(n).map_or("", text);
        if t.kind != Lexeme::Word {
            k += 1;
            continue;
        }
        if t.antt {
            if before(1) == "." && before(2) == "specs" && before(3) != "." {
                out.extend(leads.spec(t.text).map(|to| (solid[k], to)));
            }
            k += 1;
            continue;
        }
        let mut path = vec![t.text.to_string()];
        let mut end = k;
        while text(end + 1) == "::" && solid.get(end + 2).is_some_and(|i| tokens[*i].kind == Lexeme::Word) {
            end += 2;
            path.push(text(end).to_string());
        }
        // What follows these is the name that is declared, a clause's among them, and so is what a `:` follows; an attribute's words are its own.
        let declares = matches!(before(1), "ensures" | "requires" | "fn" | "struct" | "enum" | "union" | "trait" | "type" | "static" | "mod" | "ghost" | "." | "!") || (before(1) == "const" && before(2) != "*") || (before(1) == "[" && before(2) == "#");
        if !declares && !is_keyword(&tokens[solid[end]]) && text(end + 1) != ":" {
            out.extend(leads.item(&path).map(|to| (solid[end], to)));
        }
        k = end + 1;
    }
    out
}
