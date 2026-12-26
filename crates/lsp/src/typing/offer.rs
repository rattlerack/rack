//! What is offered where a name is being typed, of what the source alone settles and what the toolchain's program listed. Which names those
//! are is [`super::decide::offered`]'s to say; here is what an editor gets of each.

use std::ops::Range;
use std::path::Path;

use rack_source::{Closeness, Led, Lexeme, Standing, What, closeness, lex, word_around};
use serde_json::{Value, json};

use super::answer::{Before, Entry, Item, List, MOST_NAMES, Sort};
use super::decide::{Candidate, Heard, Listed, Offer, offered, usable, whole};
use crate::hover;
use crate::place;
use crate::sources::{Names, Whose};

/// How long the program may look for names. What it has by then is offered, and the editor asks again as the name goes on.
pub const WITHIN: u64 = 60;
/// The longest signature that is shown beside a name.
const MAX_SHOWN: usize = 300;

/// What the editor says that it can take of an entry.
#[derive(Debug, Clone, Copy, Default)]
pub struct Takes {
    /// Another range for a name that goes in before the rest of the word than for one that replaces it.
    pub insert_replace: bool,
    /// Words beside the name.
    pub details: bool,
}

/// Nothing to offer now, and perhaps after the next letter.
pub fn nothing_yet() -> Value {
    json!({"isIncomplete": true, "items": []})
}

/// Whether nobody waits for a name where this sign was just typed: after one `:`, a range's `..` or a number's dot. An editor asks after each `.` and
/// `:`; once a letter follows, or a person asks, a name may stand there.
pub fn cannot_begin(text: &str, byte: usize, typed: Option<&str>) -> bool {
    let Some(word) = word_around(text, byte) else { return true };
    let before = &text[..word.start];
    let value = match typed {
        _ if !word.is_empty() => return false,
        Some(":") => return !before.ends_with("::"),
        Some(".") => before.strip_suffix('.').unwrap_or(before),
        _ => return false,
    };
    let last = value.rsplit(|c: char| !c.is_alphanumeric() && c != '_' && c != '.').next().unwrap_or("");
    // `x.0.` has a part of a tuple before the dot, and `1.` is a number.
    value.ends_with('.') || (last.starts_with(|c: char| c.is_ascii_digit()) && !last.contains('.') && !value.strip_suffix(last).is_some_and(|v| v.ends_with('.')))
}

/// A question about what can stand at a place, with what is known of it when the answer comes.
pub struct Typed<'a> {
    pub names: &'a Names,
    /// The document, as the editor names it.
    pub uri: &'a str,
    pub file: &'a Path,
    pub text: &'a str,
    pub byte: usize,
    /// Nothing when the program was not asked, or gave no answer.
    pub answer: Option<&'a List>,
    pub fits: bool,
    pub current: bool,
}

/// An entry before it is written for the editor.
struct Shown {
    name: String,
    kind: u8,
    /// Its signature, or its type.
    detail: Option<String>,
    /// Where it is from.
    from: Option<String>,
    data: Option<Value>,
    needs_mut: bool,
    says_before: bool,
    /// Which come first: a name of the crate's own before a can's, and that before the library's.
    near: u8,
}

impl Typed<'_> {
    fn heard(&self) -> Heard {
        let listing = self.answer.and_then(|a| a.found.as_ref().ok());
        Heard { says: listing.is_some(), fits: self.fits, current: self.current, headers_now: self.answer.is_none_or(|a| a.before.is_none()), doubt: listing.is_some_and(|l| l.doubt) }
    }

    /// The list for the editor.
    pub fn list(&self, takes: Takes) -> Value {
        let heard = self.heard();
        let Some(word) = word_around(self.text, self.byte) else { return nothing_yet() };
        let listing = self.answer.and_then(|a| a.found.as_ref().ok()).filter(|_| usable(heard));
        let listed = listing.map_or(&[][..], |l| &l.names);
        let source = self.names.standing_at(self.file, self.text, self.byte, usable(heard)).map(|s| s.names).unwrap_or_default();

        let mut all = Vec::new();
        for e in listed {
            let c = Candidate { is_macro: false, settled: false, listed: if e.lacks_mut { Listed::LacksMut } else { Listed::Fits } };
            all.extend(self.shown(heard, c, || self.by_program(e)));
        }
        let mut rest = Vec::new();
        for s in &source {
            let c = Candidate { is_macro: s.what == What::Macro, settled: true, listed: Listed::NotListed };
            rest.extend(self.shown(heard, c, || self.by_source(s)));
        }
        rest.sort_by(|a, b| (a.near, &a.name).cmp(&(b.near, &b.name)));
        // What lacks a `mut` stays last.
        let last = all.iter().position(|s| s.needs_mut).unwrap_or(all.len());
        all.splice(last..last, rest);

        let letters = &self.text[word.start..self.byte];
        let cut = all.len() > MOST_NAMES;
        if cut {
            // The closest are kept, so that one typed whole is always there.
            let mut kept: Vec<(Closeness, usize)> = all.iter().enumerate().map(|(n, s)| (closeness(letters, &s.name), n)).collect();
            kept.sort();
            let kept: std::collections::HashSet<usize> = kept.into_iter().take(MOST_NAMES).map(|(_, n)| n).collect();
            all = all.into_iter().enumerate().filter(|(n, _)| kept.contains(n)).map(|(_, s)| s).collect();
        }
        let before = self.answer.and_then(|a| a.before.as_ref());
        let items: Vec<Value> = all.into_iter().enumerate().map(|(n, s)| self.item(n, s, &word, before, takes)).collect();
        json!({"isIncomplete": !whole(heard, listing.is_some_and(|l| l.whole), cut), "items": items})
    }

    fn shown(&self, heard: Heard, c: Candidate, make: impl FnOnce() -> Shown) -> Option<Shown> {
        let o = offered(heard, c);
        (o.offer != Offer::No).then(|| Shown { needs_mut: o.offer == Offer::NeedsMut, says_before: o.says_before, ..make() })
    }

    fn led(&self, item: &Item) -> Option<Led> {
        self.names.world().by_path(self.names.named(&item.krate)?, &item.path)
    }

    fn by_program(&self, e: &Entry) -> Shown {
        let of = e.item.as_ref().and_then(|i| self.led(i));
        let led = if e.sort == Sort::Variant { of.and_then(|l| self.names.world().variant_of(l, &e.name)) } else { of };
        let kind = match e.sort {
            Sort::Local => 6,
            Sort::Field => 5,
            Sort::Method => 2,
            Sort::Function => 3,
            Sort::Constant | Sort::Static => 21,
            Sort::Variant => 20,
            Sort::Type => led.map_or(22, |l| kind(self.names.world().what(l))),
            Sort::Trait => 8,
            Sort::Module => 9,
        };
        let signature = led.filter(|_| !matches!(e.sort, Sort::Local | Sort::Field)).map(|l| signature(self.names, l));
        let from = e.item.as_ref().map(|i| {
            // An impl's words are the compiler's, and the name itself is no place.
            let own = matches!(e.sort, Sort::Field | Sort::Variant) as usize;
            let path = i.path.iter().take((i.path.len() + own).saturating_sub(1)).filter(|p| !p.starts_with("impl-"));
            std::iter::once(&i.krate).chain(path).map(String::as_str).collect::<Vec<_>>().join("::")
        });
        let data = e.item.as_ref().filter(|_| led.is_some() && e.sort != Sort::Field).map(|i| {
            let mut d = json!({"uri": self.uri, "crate": i.krate, "path": i.path});
            if e.sort == Sort::Variant {
                d["variant"] = e.name.as_str().into();
            }
            d
        });
        Shown { name: e.name.clone(), kind, detail: signature.or_else(|| e.ty.clone()), from, data, needs_mut: false, says_before: false, near: 0 }
    }

    fn by_source(&self, s: &Standing) -> Shown {
        let Some(led) = s.led else {
            return Shown { name: s.name.clone(), kind: kind(s.what), detail: (s.what == What::Macro).then(|| format!("macro_rules! {}", s.name)), from: None, data: None, needs_mut: false, says_before: false, near: 2 };
        };
        let n = self.names.world().named(led);
        let near = match self.names.place(led).2 {
            Whose::Own => 0,
            Whose::Can => 1,
            Whose::Library => 2,
        };
        let krate = &self.names.world().known(led.known).name;
        // A module is found again by its path, and what else is declared by where that is.
        let data = if s.what == What::Module { json!({"uri": self.uri, "crate": krate, "path": n.path[1..]}) } else { json!({"uri": self.uri, "crate": krate, "file": n.file, "at": n.at.start}) };
        let from = n.path[..n.path.len().saturating_sub(1)].join("::");
        Shown { name: s.name.clone(), kind: kind(s.what), detail: Some(signature(self.names, led)), from: Some(from).filter(|f| !f.is_empty()), data: Some(data), needs_mut: false, says_before: false, near }
    }

    fn item(&self, n: usize, s: Shown, word: &Range<usize>, before: Option<&Before>, takes: Takes) -> Value {
        let whole = place::span(self.text, word.clone());
        let edit = if takes.insert_replace {
            json!({"newText": s.name, "insert": place::span(self.text, word.start..self.byte), "replace": whole})
        } else {
            json!({"newText": s.name, "range": whole})
        };
        let mut item = json!({"label": s.name, "kind": s.kind, "sortText": format!("{n:04}"), "textEdit": edit});
        let needs = s.needs_mut.then(|| "needs mut".to_string());
        let mut detail: Vec<String> = s.detail.iter().cloned().collect();
        // An editor that shows no words beside a name shows them with its signature.
        detail.extend(needs.clone().filter(|_| !takes.details));
        detail.extend(before.filter(|_| s.says_before).map(|b| format!("from before the error in {}: {}", b.path, b.text)));
        if !detail.is_empty() {
            item["detail"] = detail.join(" · ").into();
        }
        if takes.details {
            let beside = s.detail.map(|d| format!(" {d}"));
            item["labelDetails"] = json!({"detail": beside, "description": needs.or(s.from)});
            item["labelDetails"].as_object_mut().expect("it was just made").retain(|_, v| !v.is_null());
        }
        if let Some(data) = s.data {
            item["data"] = data;
        }
        item
    }
}

/// An entry with its documentation and contract, as hover shows them; or as it was, where its item is gone.
pub fn resolved(names: &Names, mut item: Value, markdown: bool) -> Value {
    if let Some(led) = found_again(names, &item) {
        item["documentation"] = json!({"kind": if markdown { "markdown" } else { "plaintext" }, "value": hover::said(names, led, markdown)});
    }
    item
}

fn found_again(names: &Names, item: &Value) -> Option<Led> {
    let data = &item["data"];
    let k = names.named(data["crate"].as_str()?)?;
    if let Some(path) = data["path"].as_array() {
        let path = path.iter().map(|p| p.as_str().map(str::to_string)).collect::<Option<Vec<_>>>()?;
        let led = names.world().by_path(k, &path)?;
        return match data["variant"].as_str() {
            Some(v) => names.world().variant_of(led, v),
            None => Some(led),
        };
    }
    let led = names.world().declared_at(k, data["file"].as_str()?, data["at"].as_u64()?.try_into().ok()?)?;
    // An import may have given it another name; what is there now has to be of the same place.
    (names.world().named(led).at.start as u64 == data["at"].as_u64()?).then_some(led)
}

/// The protocol's number for what a name is.
fn kind(what: What) -> u8 {
    match what {
        What::Module => 9,
        // A word of the language.
        What::Primitive => 14,
        What::Struct | What::Union | What::Alias => 22,
        What::Enum => 13,
        What::Trait => 8,
        What::Function | What::Macro => 3,
        What::Const | What::Static => 21,
        What::Variant => 20,
    }
}

/// An item's declaration in one line, without its contract, its value and what is in it.
fn signature(names: &Names, led: Led) -> String {
    let n = names.world().named(led);
    let name = n.path.last().map_or("", String::as_str);
    let line = match names.world().what(led) {
        What::Module => format!("mod {name}"),
        What::Primitive => name.to_string(),
        What::Struct => format!("struct {name}"),
        What::Enum => format!("enum {name}"),
        What::Union => format!("union {name}"),
        What::Trait => format!("trait {name}"),
        What::Macro => format!("macro_rules! {name}"),
        What::Const | What::Static => without_contract(&n.text.whole, true),
        What::Function | What::Variant | What::Alias => without_contract(&n.text.whole, false),
    };
    match line.char_indices().nth(MAX_SHOWN) {
        Some((end, _)) => format!("{}…", &line[..end]),
        None => line,
    }
}

/// A declaration in one line, without its `pub`, comments and clauses, and `to_value` only up to its `=`.
fn without_contract(text: &str, to_value: bool) -> String {
    let mut out: Vec<(Lexeme, &str)> = Vec::new();
    let mut open = 0i32;
    for t in lex(text) {
        match t.kind {
            _ if t.antt => {}
            // The words before it are the clause's, as `requires` or `ghost name:`.
            Lexeme::OpenAntt => {
                let mut ends = |is: &dyn Fn(&(Lexeme, &str)) -> bool| {
                    while out.last().is_some_and(|t| t.0 == Lexeme::Space) {
                        out.pop();
                    }
                    out.pop_if(|t| is(t)).is_some()
                };
                let named = ends(&|t| t.1 == ":");
                ends(&|t| t.0 == Lexeme::Word);
                if named {
                    ends(&|t| t.1 == "ghost");
                }
            }
            Lexeme::CloseAntt | Lexeme::Comment | Lexeme::Doc | Lexeme::InnerDoc => {}
            Lexeme::Mark if t.text == "=" && to_value && open == 0 => break,
            _ => {
                open += i32::from(matches!(t.text, "(" | "[" | "{" | "<")) - i32::from(matches!(t.text, ")" | "]" | "}" | ">"));
                out.push((t.kind, t.text));
            }
        }
    }
    let line = out.iter().map(|t| t.1).collect::<String>().split_whitespace().collect::<Vec<_>>().join(" ");
    let line = line.trim_end_matches(';').trim_end();
    let line = line.strip_prefix("pub ").or_else(|| line.strip_prefix("pub(").and_then(|l| l.split_once(") ")).map(|(_, l)| l)).unwrap_or(line);
    line.replace("( ", "(").replace(", )", ")").replace(" )", ")")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_signature_is_one_line_without_its_contract() {
        for (text, line) in [
            ("pub fn decode(text: &str) -> u8\n    requires { text }", "fn decode(text: &str) -> u8"),
            ("pub(crate) fn f(\n    a: u8, // the first\n    b: Vec<u8>,\n) -> bool\n    requires { a < 1 }\n    ensures { true }", "fn f(a: u8, b: Vec<u8>) -> bool"),
            ("fn f() where T: Copy ghost n: { 1 }", "fn f() where T: Copy"),
            ("Hard(u8)", "Hard(u8)"),
        ] {
            assert_eq!(without_contract(text, false), line);
        }
        assert_eq!(without_contract("pub const MOST: [u8; 2] = [1, 2];", true), "const MOST: [u8; 2]");
    }

    #[test]
    fn a_dot_or_a_colon_does_not_always_begin_a_name() {
        for (text, typed, cannot) in [
            ("x.", ".", false),
            ("x.0.", ".", false),
            ("x.y.0.", ".", false),
            ("f(1).", ".", false),
            ("x1.", ".", false),
            ("1.", ".", true),
            ("0..", ".", true),
            ("x..", ".", true),
            ("a:", ":", true),
            ("a::", ":", false),
            ("0..text", "", false),
            ("0..", "", false),
            ("1.max", "", false),
        ] {
            assert_eq!(cannot_begin(text, text.len(), Some(typed).filter(|t| !t.is_empty())), cannot, "{text}");
        }
    }
}
