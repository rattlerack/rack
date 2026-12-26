//! The names that can stand at a place where one is being typed, as far as the source alone settles it.
//!
//! Each is looked for as hover looks for the name at a place, and given only where it is surely there, seen from there and of a kind that
//! the place takes. What a place takes is told by the tokens before it: where they leave that open, nothing is given.

use std::collections::{BTreeMap, HashSet};
use std::ops::Range;

use super::*;
use crate::settle::{There, either_there};

/// What a name stands for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum What {
    /// A type that no source declares, as `u8`.
    Primitive,
    Module,
    Struct,
    Enum,
    Union,
    /// Another name of a type.
    Alias,
    Trait,
    Function,
    Const,
    Static,
    Variant,
    Macro,
}

/// A name that can stand at a place.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Standing {
    pub name: String,
    pub what: What,
    /// What it leads to: none for a type that no source declares, and for a macro that the library has twice, as `assert!`.
    pub led: Option<Led>,
}

/// The place of a name that is being typed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Stand {
    /// The word that is there, before the place and after it, in bytes of the file: the name takes its place.
    pub word: Range<usize>,
    /// By their names.
    pub names: Vec<Standing>,
}

/// What stands for the name while the place is read. No text has it.
const MADE_UP: &str = "rack_is_asked_for_this_name";

/// What a place takes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Wants {
    Type,
    /// A trait, as after `impl` or a parameter's `:`.
    Bound,
    /// Either, as at the start of an impl.
    Header,
    Value {
        /// In a constant, which calls none but its like.
        constant: bool,
    },
    Pattern,
    Import,
}

/// A type and a macro of one name are two.
type Found = BTreeMap<(String, bool), Standing>;

/// How close a name is to the letters that are typed, large or small. The toolchain's rattle-names has the same.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Closeness {
    Whole,
    Begins,
    /// It has them in this order, as editors match them.
    Has,
    Other,
}

pub fn closeness(letters: &str, name: &str) -> Closeness {
    let mut left = name.chars();
    if name.eq_ignore_ascii_case(letters) {
        Closeness::Whole
    } else if name.get(..letters.len()).is_some_and(|n| n.eq_ignore_ascii_case(letters)) {
        Closeness::Begins
    } else if letters.chars().all(|l| left.any(|n| n.eq_ignore_ascii_case(&l))) {
        Closeness::Has
    } else {
        Closeness::Other
    }
}

impl World {
    /// The word at a byte of a crate's file, where a name can stand or be typed: in code, and in no comment, string or AnTT.
    pub fn word_at(&self, k: usize, file: &str, byte: usize) -> Option<Range<usize>> {
        let known = &self.crates[k];
        let text = known.files.get(file)?;
        let word = word_around(text, byte)?;
        // Between two items there is no part to read it by; its line says whether it is in a comment.
        let from = known.span_typed_in(file, word.start).map_or_else(|| text[..byte].rfind('\n').map_or(0, |n| n + 1), |s| s.bytes.start);
        let read = format!("{}{MADE_UP}", text.get(from..word.start)?);
        lex(&read).last().is_some_and(|t| t.text == MADE_UP && !t.antt).then_some(word)
    }

    /// The names that surely can stand at a byte of a crate's file and have the letters before it, or the macros among them.
    pub fn names_at(&self, k: usize, file: &str, byte: usize, only_macros: bool) -> Option<Stand> {
        let known = &self.crates[k];
        let word = self.word_at(k, file, byte)?;
        let nothing = Some(Stand { word: word.clone(), names: vec![] });
        let whole = known.files.get(file)?;
        let Some(span) = known.span_typed_in(file, word.start) else { return nothing };
        let from = span.bytes.start;
        let text = format!("{}{MADE_UP}{}", whole.get(from..word.start)?, whole.get(word.end..span.bytes.end.max(word.end))?);
        let code = Code::read(&text);
        let Some(i) = code.tokens.iter().position(|t| t.text == MADE_UP && !t.antt) else { return nothing };
        let letters = &whole[word.start..byte];
        let old = &whole[word.clone()];
        let mut q = Question::new();
        let Some((here, open)) = Here::at(k, span, &text, code, i) else { return nothing };
        let found = self.standing(&here, i, &open, letters, old, only_macros, &mut q).unwrap_or_default();
        Some(Stand { word, names: found.into_values().collect() })
    }

    #[allow(clippy::too_many_arguments)]
    fn standing(&self, here: &Here, i: usize, open: &[usize], letters: &str, old: &str, only_macros: bool, q: &mut Question) -> Option<Found> {
        let (k, m, tokens) = (here.known, here.span.module, &here.code.tokens[..]);
        let is_wanted = |name: &str| closeness(letters, name) != Closeness::Other && name != MADE_UP;
        let next = |n: usize| tokens.get(i + n).map_or("", |t| t.text);
        // The path before the name, what the place takes, and the names that it has already.
        let (path, global, wants) = match import_to(tokens, i) {
            Some((path, global, from)) => {
                if here.span.part == Part::Lost && from > 0 && !matches!(before(tokens, from, 1), "pub" | ")" | "]" | ";" | "{" | "}") {
                    return None;
                }
                (path, global, Wants::Import)
            }
            None => {
                if !self.is_code(here, open, q) {
                    return None;
                }
                let (path, global) = path_to(tokens, i)?;
                let start = i.checked_sub(2 * (path.len() - 1) + usize::from(global)).filter(|_| tokens[..i].iter().rev().take(2 * (path.len() - 1)).all(|t| t.text == "::" || is_word(t)))?;
                (path, global, wants(&here.code, start, open)?)
            }
        };
        let spaces: &[Space] = match next(1) {
            _ if only_macros => &[Space::Macro],
            "::" => &[Space::Type],
            "!" if matches!(next(2), "(" | "[" | "{") => &[Space::Macro],
            "(" if matches!(wants, Wants::Value { .. } | Wants::Pattern) => &[Space::Value],
            _ => &SPACES,
        };
        let by = Some((k, m));
        let prefix = &path[..path.len() - 1];
        let mut out = Found::new();
        let give = |out: &mut Found, name: &str, space: Space, found: Finds<Led>| {
            let Finds::Sure(led) = found else { return };
            if let Some(what) = self.fits(led, wants) {
                out.entry((name.to_string(), space == Space::Macro)).or_insert_with(|| Standing { name: name.into(), what, led: Some(led) });
            }
        };

        if prefix.is_empty() {
            if global {
                for name in self.uses[k].keys().filter(|n| is_wanted(n)) {
                    give(&mut out, name, Space::Type, self.a_crate(k, name));
                }
                return Some(out);
            }
            if spaces.contains(&Space::Type) && matches!(wants, Wants::Type | Wants::Value { .. }) {
                for name in PRIMITIVES.iter().filter(|n| is_wanted(n)) {
                    out.insert((name.to_string(), false), Standing { name: name.to_string(), what: What::Primitive, led: None });
                }
            }
            let names = self.in_reach(here, q);
            for name in names.iter().filter(|n| is_wanted(n)) {
                // What each name costs beyond the questions about it: a look through the text.
                q.work.set(q.work.get() + tokens.len() / 8);
                if q.work.get() > WORK {
                    break;
                }
                for space in spaces.iter().filter(|s| **s != Space::Macro) {
                    // A parameter or a local may hide it.
                    if here.span.generics.has(name) || has_generic(&here.code, name) {
                        continue;
                    }
                    let found = if wants == Wants::Import { self.path(k, m, false, std::slice::from_ref(name), *space, q) } else { self.in_code(here, *space, name, q) };
                    let hidden = *space == Space::Value && matches!(&found, Finds::Sure(l) if !self.is_no_function(*l)) && binds(&here.code, name);
                    if !hidden {
                        give(&mut out, name, *space, found);
                    }
                }
                if spaces.contains(&Space::Macro) && matches!(wants, Wants::Value { .. }) {
                    let (there, led) = self.macro_there(here, name, q);
                    if there == There::Surely && led.is_none_or(|l| self.is_called(l)) {
                        out.insert((name.clone(), true), Standing { name: name.clone(), what: What::Macro, led });
                    }
                }
            }
            return Some(out);
        }

        let first = prefix[0].as_str();
        if !global && (here.span.generics.has(first) || has_generic(&here.code, first)) {
            return None;
        }
        let from = match first {
            "Self" if wants != Wants::Import => self.of_self(here, &prefix[1..], Space::Type, q),
            _ if wants == Wants::Import => self.path(k, m, global, prefix, Space::Type, q),
            _ => self.path_by(k, m, global, prefix, Space::Type, q, |w, s, name, q| w.in_code(here, s, name, q)),
        };
        let Finds::Sure(to) = from else { return None };
        for name in self.inside(to, q).iter().filter(|n| is_wanted(n)) {
            if q.work.get() > WORK {
                break;
            }
            for space in spaces {
                // What the module has already is refused, but for the very word that is there.
                if wants == Wants::Import && name != old && self.has_own(k, m, *space, name) {
                    continue;
                }
                let found = self.step(Finds::Sure(to), *space, name, by, q);
                give(&mut out, name, *space, found);
            }
        }
        Some(out)
    }

    /// The names that a place without a path may reach, whether or not they are there.
    fn in_reach(&self, here: &Here, q: &mut Question) -> HashSet<String> {
        let (k, m) = (here.known, here.span.module);
        let mut out: HashSet<String> = self.uses[k].keys().cloned().collect();
        let mut seen = HashSet::new();
        self.gather(k, m, &mut out, &mut seen, q);
        for b in &here.blocks {
            out.extend(b.uses.iter().filter(|u| u.name != "*").map(|u| u.name.clone()));
            for u in b.uses.iter().filter(|u| u.name == "*") {
                self.gather_from(k, m, u, &mut out, &mut seen, q);
            }
        }
        // The macros of the modules around.
        let mut at = self.crates[k].source.modules[m].parent;
        while let Some(m) = at {
            let module = &self.crates[k].source.modules[m];
            q.work.set(q.work.get() + module.module.items.len());
            out.extend(module.module.items.iter().filter(|i| i.kind == Kind::Macro).map(|i| i.name.clone()));
            at = module.parent;
        }
        if let Some(library) = self.libraries[k] {
            for (known, path) in [(Some(library.core), &["crate", "prelude"][..]), (library.std, &["crate", "prelude"]), (library.std, &["crate", "prelude", "unconfined"])] {
                let Some(known) = known else { continue };
                let path: Vec<String> = path.iter().map(|p| p.to_string()).collect();
                if let Some(Led { known, def: Def::Module(m) }) = self.path(known, 0, false, &path, Space::Type, q).told() {
                    let mut brought = HashSet::new();
                    self.gather(known, m, &mut brought, &mut seen, q);
                    // Its own modules are the library's, and not for people.
                    brought.retain(|n| !self.crates[known].source.index.modules[m].children.contains_key(n));
                    out.extend(brought);
                }
            }
        }
        out
    }

    /// The names that a module may have, those of its `use …::*` too.
    fn gather(&self, k: usize, m: usize, out: &mut HashSet<String>, seen: &mut HashSet<(usize, usize)>, q: &mut Question) {
        if !seen.insert((k, m)) || q.work.get() > WORK {
            return;
        }
        let c = &self.crates[k].source;
        let names = &c.index.modules[m];
        q.work.set(q.work.get() + names.items.len() + names.children.len() + names.uses.len());
        out.extend(names.items.keys().chain(names.children.keys()).chain(names.uses.keys()).filter(|n| !n.is_empty() && *n != "_").cloned());
        for u in &names.globs {
            self.gather_from(k, m, &c.modules[m].uses[*u], out, seen, q);
        }
    }

    fn gather_from(&self, k: usize, m: usize, u: &Use, out: &mut HashSet<String>, seen: &mut HashSet<(usize, usize)>, q: &mut Question) {
        match self.path(k, m, u.global, &u.path, Space::Type, q).told() {
            Some(Led { known, def: Def::Module(m) }) => self.gather(known, m, out, seen, q),
            Some(Led { known, def: Def::Item(m, i) }) => out.extend(self.crates[known].item(m, i).variants.iter().map(|v| v.name.clone())),
            _ => {}
        }
    }

    /// The names that may stand after a path that leads to this.
    fn inside(&self, to: Led, q: &mut Question) -> HashSet<String> {
        let c = &self.crates[to.known];
        let mut out = HashSet::new();
        match to.def {
            Def::Module(m) => self.gather(to.known, m, &mut out, &mut HashSet::new(), q),
            Def::Item(m, i) => {
                let item = c.item(m, i);
                out.extend(item.variants.iter().map(|v| v.name.clone()));
                if item.kind == Kind::Trait {
                    out.extend(item.members.iter().map(|x| x.name.clone()));
                } else {
                    let impls = c.impls.get(&item.name).into_iter().flatten();
                    out.extend(impls.flat_map(|(m, n)| c.source.modules[*m].impls[*n].members.iter().map(|x| x.name.clone())));
                }
            }
            _ => {}
        }
        out
    }

    /// Whether a module declares or imports a name itself.
    fn has_own(&self, k: usize, m: usize, space: Space, name: &str) -> bool {
        let c = &self.crates[k].source;
        let (declared, names) = (&c.modules[m], &c.index.modules[m]);
        names.items.get(name).into_iter().flatten().any(|i| space != Space::Macro && is_in(&declared.module.items[*i], space))
            || (space == Space::Type && names.children.contains_key(name))
            || names.uses.contains_key(name)
    }

    /// Whether some macro is reached by its name alone, and which where that is settled. One is seen in all of the module that has its rules and
    /// in those inside it, before them and after; and an exported one in the crate's root.
    fn macro_there(&self, here: &Here, name: &str, q: &mut Question) -> (There, Option<Led>) {
        let (k, m) = (here.known, here.span.module);
        let c = &self.crates[k].source;
        let (mut there, mut own) = (There::No, None);
        let mut at = Some(m);
        while let Some(m) = at {
            for i in c.index.modules[m].items.get(name).into_iter().flatten() {
                let item = &c.modules[m].module.items[*i];
                if item.kind != Kind::Macro {
                    continue;
                }
                // An exported one is the root's, but its name alone reaches from where it is written.
                let reaches = item.seen != Seen::Public || here.span.module == 0 || self.written_around(here, item);
                let one = if reaches && item.conditions.is_empty() { There::Surely } else { There::Perhaps };
                if one == There::Surely && there != There::Surely {
                    own = Some(Led { known: k, def: Def::Item(m, *i) });
                }
                there = either_there(there, one);
            }
            at = c.modules[m].parent;
        }
        let found = self.in_code(here, Space::Macro, name, q);
        there = either_there(there, found.there());
        let [unconfined, std, core] = self.preludes(k, Space::Macro, name, q);
        for f in [&unconfined, &std, &core] {
            there = either_there(there, f.there());
        }
        let which = own.or(if let Finds::Sure(l) = found { Some(l) } else { None });
        (there, which)
    }

    /// Whether a macro of this crate is written in the module of a place, or in one around it.
    fn written_around(&self, here: &Here, item: &Item) -> bool {
        let c = &self.crates[here.known].source;
        let Some(home) = c.left.spans.iter().find(|s| s.part == Part::Rules && s.file == item.place.file && s.bytes.contains(&item.at)).map(|s| s.module) else { return false };
        std::iter::successors(Some(here.span.module), |m| c.modules[*m].parent).any(|m| m == home)
    }

    /// Whether a macro is called with a `!`, and is not one for attributes or derives.
    fn is_called(&self, led: Led) -> bool {
        let Def::Item(m, i) = led.def else { return false };
        let code = Code::read(&self.crates[led.known].item(m, i).text);
        let rules = code.tokens.iter().position(opens);
        rules.and_then(|r| code.tokens.get(r + 1)).is_some_and(opens)
    }

    /// What a name leads to, if a place that takes `wants` takes that.
    fn fits(&self, led: Led, wants: Wants) -> Option<What> {
        let what = self.what(led);
        let text = |led: Led| match led.def {
            Def::Item(m, i) => self.crates[led.known].item(m, i).text.as_str(),
            Def::OfImpl(m, i, n) => self.crates[led.known].source.modules[m].impls[i].members[n].text.as_str(),
            Def::OfTrait(m, i, n) => self.crates[led.known].item(m, i).members[n].text.as_str(),
            _ => "",
        };
        let is_marked = |mark: &str| lex(text(led)).iter().take_while(|t| t.text != "fn").any(|t| t.kind == Lexeme::Word && t.text == mark);
        let is_type = matches!(what, What::Struct | What::Enum | What::Union | What::Alias);
        let takes = match wants {
            Wants::Type => is_type || what == What::Module,
            // Every type has a size, so the compiler takes this one in a file of the Rust dialect alone.
            Wants::Bound | Wants::Header | Wants::Value { .. } if what == What::Trait && self.is_library(led.known) && self.named(led).path == ["core", "marker", "Sized"] => false,
            Wants::Bound => matches!(what, What::Trait | What::Module),
            Wants::Header => is_type || matches!(what, What::Trait | What::Module),
            // An unsafe function has to be in a block that says so.
            Wants::Value { constant } if what == What::Function => !is_marked("unsafe") && (!constant || is_marked("const")),
            Wants::Value { .. } => what != What::Macro || self.is_called(led),
            Wants::Pattern => is_type || matches!(what, What::Module | What::Const | What::Variant),
            // What a type has by an impl is reached through the type alone.
            Wants::Import => !matches!(led.def, Def::OfImpl(..) | Def::OfTrait(..)),
        };
        takes.then_some(what)
    }

    /// What is declared at a byte of a crate's file, by its name there.
    pub fn declared_at(&self, k: usize, file: &str, byte: usize) -> Option<Led> {
        self.crates[k].declared_at(file, byte).map(|def| Led { known: k, def })
    }

    /// What a name stands for.
    pub fn what(&self, led: Led) -> What {
        let of = |kind: Kind| match kind {
            Kind::Macro => What::Macro,
            Kind::Struct => What::Struct,
            Kind::Enum => What::Enum,
            Kind::Union => What::Union,
            Kind::Trait => What::Trait,
            Kind::Function => What::Function,
            Kind::Const | Kind::Ghost => What::Const,
            Kind::Static => What::Static,
            Kind::Type => What::Alias,
        };
        match led.def {
            Def::Module(_) => What::Module,
            Def::Variant(..) => What::Variant,
            Def::Item(m, i) => of(self.crates[led.known].item(m, i).kind),
            Def::OfImpl(m, i, n) => of(self.crates[led.known].source.modules[m].impls[i].members[n].kind),
            Def::OfTrait(m, i, n) => of(self.crates[led.known].item(m, i).members[n].kind),
        }
    }
}

impl Known {
    /// What a name that is typed at a byte is read by. A part that breaks off there ends before the space that follows it.
    fn span_typed_in(&self, file: &str, byte: usize) -> Option<&Span> {
        let text = self.files.get(file)?;
        let end = text.get(..byte)?.trim_end().len();
        let broken = self.source.left.spans.iter().filter(|s| s.part == Part::Lost && s.file == file && s.bytes.end == end);
        broken.min_by_key(|s| s.bytes.len()).or_else(|| self.span_at(file, byte))
    }
}

/// The word around a byte of a text, which has no letters between two others: nothing in a number or a lifetime.
pub fn word_around(text: &str, byte: usize) -> Option<Range<usize>> {
    let of = |c: &char| c.is_alphanumeric() || *c == '_';
    let start = byte - text.get(..byte)?.chars().rev().take_while(of).map(char::len_utf8).sum::<usize>();
    let end = byte + text[byte..].chars().take_while(of).map(char::len_utf8).sum::<usize>();
    // A number is no name's start, and a lifetime's name none of these.
    (!text[start..].starts_with(|c: char| c.is_ascii_digit()) && !text[..start].ends_with('\'')).then_some(start..end)
}

/// The words after which a value stands.
const BEFORE_VALUE: [&str; 9] = ["break", "if", "in", "match", "move", "mut", "return", "while", "yield"];

/// What the place of a path takes that starts at the token `i`, by what is before it, or nothing where that does not say.
fn wants(code: &Code, i: usize, open: &[usize]) -> Option<Wants> {
    let tokens = &code.tokens[..];
    let item = keyword(code)?;
    let what = tokens[item].text;
    // The body of a function, or of one in it.
    if what == "fn" && open.first().is_some_and(|o| tokens[*o].text == "{") {
        return in_body(code, i, open);
    }
    let last = open.last().copied();
    let from = last.unwrap_or(item);
    let has_value = |from: usize| (from..i).any(|n| tokens[n].text == "=" && depth_is(code, from, n));
    match (what, open) {
        ("const" | "static", []) if has_value(item) => return Some(Wants::Value { constant: true }),
        ("const" | "static", [first, ..]) if (item..*first).any(|n| tokens[n].text == "=") => return in_expression(code, i, true),
        ("impl" | "trait" | "mod", [first, ..]) if tokens[*first].text == "{" => return None,
        ("enum", [_]) if before(tokens, i, 1) == "=" => return Some(Wants::Value { constant: true }),
        _ => {}
    }
    let angle = angle_around(tokens, from, i);
    let mut p = i;
    while matches!(before(tokens, p, 1), "&" | "&&" | "mut" | "*") || p.checked_sub(1).is_some_and(|n| tokens[n].kind == Lexeme::Lifetime && before(tokens, n, 1) == "&") || (before(tokens, p, 1) == "const" && before(tokens, p, 2) == "*") {
        p -= 1;
    }
    let is_parameter = open.len() == 1 && what == "fn" || open.len() == 1 && tokens[open[0]].text == "{";
    match before(tokens, p, 1) {
        "impl" if p == item + 1 => Some(Wants::Header),
        "!" if what == "impl" => Some(Wants::Bound),
        // The parameters of an impl stand before what it is for.
        ">" if what == "impl" && open.is_empty() && code.text(item + 1) == "<" && closes_angle(tokens, item + 1) == Some(p - 1) => Some(Wants::Header),
        "impl" | "dyn" | "+" => Some(Wants::Bound),
        "as" => Some(Wants::Bound),
        "->" | "for" => Some(Wants::Type),
        ":" if open.is_empty() && !matches!(what, "const" | "static") => Some(if before(tokens, p, 3) == "const" { Wants::Type } else { Wants::Bound }),
        ":" => Some(Wants::Type),
        "=" if what == "type" || angle.is_some() => Some(Wants::Type),
        "where" => Some(Wants::Type),
        // The names of parameters are being declared.
        "<" | "," if angle.is_some_and(|a| declares_generics(tokens, a, item)) => None,
        "<" => Some(Wants::Type),
        "," if angle.is_some() => Some(Wants::Type),
        "," if open.is_empty() => (item..i).any(|n| tokens[n].text == "where").then_some(Wants::Type),
        "(" | "," | "pub" | ")" if !is_parameter && last.is_some_and(|o| tokens[o].text == "(") => (before(tokens, p, 1) != ")" || before(tokens, p, 4) == "pub").then_some(Wants::Type),
        "[" => Some(Wants::Type),
        _ => None,
    }
}

/// The word that says what item a part is.
fn keyword(code: &Code) -> Option<usize> {
    let mut i = 0;
    while let Some(t) = code.tokens.get(i) {
        match t.text {
            "#" => i = code.after.get(i + 1).copied()?,
            "pub" if code.text(i + 1) == "(" => i = code.after[i + 1],
            "const" if matches!(code.text(i + 1), "fn" | "unsafe" | "async" | "extern") => i += 1,
            "static" | "const" | "fn" | "struct" | "union" | "enum" | "trait" | "type" | "impl" | "mod" => return Some(i),
            "pub" | "unsafe" | "async" | "final" | "extern" | "safe" | "default" => i += 1,
            _ if t.kind == Lexeme::Quoted => i += 1,
            _ => return None,
        }
    }
    None
}

/// Whether a token stands in no bracket that opens after `from`.
fn depth_is(code: &Code, from: usize, n: usize) -> bool {
    !(from + 1..n).any(|b| opens(&code.tokens[b]) && code.after[b] > n)
}

/// The `<` that is open at a token, of those after `from`.
fn angle_around(tokens: &[Lexed], from: usize, i: usize) -> Option<usize> {
    let mut open = Vec::new();
    let mut brackets = 0i32;
    for (n, t) in tokens.iter().enumerate().take(i).skip(from + 1) {
        match t.text {
            _ if opens(t) => brackets += 1,
            _ if closes(t) => brackets -= 1,
            "<" if brackets == 0 => open.push(n),
            ">" if brackets == 0 => drop(open.pop()),
            ">>" if brackets == 0 => open.truncate(open.len().saturating_sub(2)),
            _ => {}
        }
    }
    open.pop()
}

/// The `>` that closes a `<`.
fn closes_angle(tokens: &[Lexed], open: usize) -> Option<usize> {
    let mut depth = 0i32;
    for (n, t) in tokens.iter().enumerate().skip(open) {
        depth += match t.text {
            "<" => 1,
            ">" => -1,
            ">>" => -2,
            _ => 0,
        };
        if depth <= 0 {
            return Some(n);
        }
    }
    None
}

/// Whether a `<` is the one after an item's own name, or after its `impl`.
fn declares_generics(tokens: &[Lexed], angle: usize, item: usize) -> bool {
    angle == item + 1 || (angle == item + 2 && tokens[item].text != "impl") || before(tokens, angle, 1) == "for"
}

/// What a place in a function's body takes.
fn in_body(code: &Code, i: usize, open: &[usize]) -> Option<Wants> {
    let tokens = &code.tokens[..];
    let start = code.statements()[i];
    if matches!(tokens[start].text, "fn" | "struct" | "enum" | "union" | "trait" | "impl" | "type" | "mod" | "const" | "static" | "pub" | "use" | "macro_rules") && start < i {
        return None;
    }
    // What a `{` after a type's name holds are fields.
    if open.last().is_some_and(|o| tokens[*o].text == "{" && o.checked_sub(1).is_some_and(|n| is_name(&tokens[n]) && tokens[n].text.starts_with(|c: char| c.is_uppercase()))) && matches!(before(tokens, i, 1), "{" | ",") {
        return None;
    }
    // After `let name:` and before its `=`.
    let mut of_let = false;
    if tokens[start].text == "let" {
        let marks = (start..i).filter(|n| matches!(tokens[*n].text, ":" | "=" | "else") && depth_is(code, start, *n)).map(|n| tokens[n].text);
        of_let = marks.last() == Some(":");
    }
    let turbofish = angle_around(tokens, start.max(open.last().map_or(0, |o| *o)), i).is_some_and(|a| before(tokens, a, 1) == "::");
    if of_let || turbofish || matches!(before(tokens, i, 1), "->" | "impl" | "dyn") {
        let mut p = i;
        while matches!(before(tokens, p, 1), "&" | "&&" | "mut" | "*") || p.checked_sub(1).is_some_and(|n| tokens[n].kind == Lexeme::Lifetime) {
            p -= 1;
        }
        return match before(tokens, p, 1) {
            "impl" | "dyn" | "+" => Some(Wants::Bound),
            ":" | "->" | "<" | "," | "(" | "[" => Some(Wants::Type),
            _ => None,
        };
    }
    if code.patterns.get_or_init(|| patterns(code))[i] {
        return match before(tokens, i, 1) {
            ":" => Some(Wants::Type),
            "mut" | "ref" | "@" | ".." => None,
            _ => Some(Wants::Pattern),
        };
    }
    in_expression(code, i, false)
}

/// What a place in an expression takes: nothing where another value has just ended.
fn in_expression(code: &Code, i: usize, constant: bool) -> Option<Wants> {
    let Some(last) = i.checked_sub(1).map(|n| &code.tokens[n]) else { return None };
    match last.kind {
        _ if last.text == "as" => Some(Wants::Type),
        Lexeme::Word if BEFORE_VALUE.contains(&last.text) => Some(Wants::Value { constant }),
        Lexeme::Word | Lexeme::Number | Lexeme::Quoted | Lexeme::Lifetime => None,
        _ if matches!(last.text, "." | "?" | ")" | "]" | "$" | "#" | "@" | "'") => None,
        _ => Some(Wants::Value { constant }),
    }
}
