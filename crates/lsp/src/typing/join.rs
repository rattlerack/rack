//! What hover and go to definition show of a place, of what the names alone settle and what the toolchain's program answered. Which of the two is
//! shown is [`super::decide::shown`]'s to say; here is what that looks like.

use std::path::Path;

use rack_source::Led;
use serde_json::{Value, json};

use super::answer::{Answer, Found, Item as Named, Kind};
use super::decide::{Facts, Heard, Item, Shown, shown};
use crate::hover::{self, coded, fenced};
use crate::place;
use crate::sources::Names;

/// What hover says of a name that the program is asked about later.
const COMING: &str = "What the types tell of this comes once rack is done with what it does in this project now, such as a check.";

/// A question about a place, with what is known of it when the answer comes.
pub struct Place<'a> {
    pub names: &'a Names,
    /// The file as the editor has it.
    pub file: &'a Path,
    pub text: &'a str,
    /// What the names alone settle.
    pub led: Option<Led>,
    /// Nothing when the program was not asked, or gave no answer.
    pub answer: Option<&'a Answer>,
    pub fits: bool,
    pub current: bool,
    /// It is a name that the program was not asked about yet.
    pub coming: bool,
}

impl Place<'_> {
    fn found(&self) -> Option<&Found> {
        self.answer.and_then(|a| a.found.as_ref().ok()).filter(|f| f.ty.is_some() || f.item.is_some() || matches!(f.kind, Kind::Local(_)))
    }

    /// The item that the program names, where rack has its source.
    fn item(&self, named: &Named) -> Option<Led> {
        self.names.world().by_path(self.names.named(&named.krate)?, &named.path)
    }

    /// The same of what is at the place: a variant and not its enum.
    fn means(&self, f: &Found) -> Option<Led> {
        let of = self.item(f.item.as_ref()?)?;
        match &f.kind {
            Kind::Variant(name) => self.names.world().variant_of(of, name),
            _ => Some(of),
        }
    }

    fn decided(&self) -> Shown {
        let found = self.found();
        // An expression that is no name's says nothing of what the name means.
        let agrees = found.is_none_or(|f| match f.kind {
            Kind::Expression => true,
            Kind::Local(_) | Kind::Field { .. } => false,
            _ => self.led.is_some() && self.means(f) == self.led,
        });
        shown(Facts {
            settled: self.led.is_some(),
            heard: Heard {
                says: found.is_some(),
                fits: self.fits,
                current: self.current,
                headers_now: self.answer.is_none_or(|a| a.before.is_none()),
                doubt: found.is_some_and(|f| f.doubt),
            },
            agrees,
            coming: self.coming,
        })
    }

    /// A line for the log where the two name different items.
    pub fn disagreement(&self) -> Option<String> {
        let (led, f) = (self.led?, self.found()?);
        let theirs = match (&f.item, &f.kind) {
            (Some(i), _) => [std::slice::from_ref(&i.krate), &i.path].concat().join("::"),
            (None, Kind::Local(_)) => "a local".into(),
            _ => "something else".into(),
        };
        self.decided().logs.then(|| format!("rack takes `{}` in {} for {}, and the toolchain's rattle-names for {theirs}: the first is shown", &self.text[f.span.clone()], self.file.display(), self.names.world().named(led).path.join("::")))
    }

    /// The hover's contents, or null.
    pub fn hover(&self, markdown: bool) -> Value {
        let s = self.decided();
        let quoted = |t: &str| if markdown { coded(t) } else { t.to_string() };
        let code = |t: &str| if markdown { fenced("rattle", t) } else { t.to_string() };
        let found = self.found().filter(|_| s.ty);
        let ty = found.and_then(|f| f.ty.as_deref());
        // Of a call the type is that of what it gives.
        let typed = |f: &Found, ty: &str| match f.kind {
            Kind::Method | Kind::Function => format!("Gives {} here", quoted(ty)),
            _ => format!("Has the type {} here", quoted(ty)),
        };
        let mut parts = Vec::new();
        match (s.item, found) {
            (Item::None, _) if s.says_coming => {}
            (Item::None, _) => return Value::Null,
            (Item::OfNames, _) => {
                parts.push(hover::said(self.names, self.led.expect("the names settle it"), markdown));
                parts.extend(found.zip(ty).map(|(f, ty)| typed(f, ty)));
            }
            (Item::OfProgram, None) => return Value::Null,
            (Item::OfProgram, Some(f)) => {
                let name = &self.text[f.span.clone()];
                match (&f.kind, self.means(f)) {
                    (Kind::Expression, _) => parts.push(code(ty.unwrap_or_default())),
                    (Kind::Local(_), _) => match ty {
                        Some(ty) => parts.push(code(&format!("{name}: {ty}"))),
                        None => return Value::Null,
                    },
                    (Kind::Field { variant, .. }, _) => {
                        parts.extend(ty.map(|ty| code(&format!("{name}: {ty}"))));
                        let of = f.item.iter().flat_map(|i| std::iter::once(&i.krate).chain(&i.path)).chain(variant).map(String::as_str).collect::<Vec<_>>();
                        parts.push(format!("A field of {}", quoted(&of.join("::"))));
                    }
                    (_, Some(led)) => {
                        parts.push(hover::said(self.names, led, markdown));
                        parts.extend(ty.map(|ty| typed(f, ty)));
                    }
                    // Its source is not there, or a macro wrote it.
                    (_, None) => {
                        parts.extend(ty.map(|ty| typed(f, ty)));
                        parts.extend(f.item.as_ref().map(|i| quoted(&std::iter::once(&i.krate).chain(&i.path).map(String::as_str).collect::<Vec<_>>().join("::"))));
                    }
                }
            }
        }
        if let Some(b) = self.answer.and_then(|a| a.before.as_ref()).filter(|_| s.says_before) {
            parts.push(format!("From before the error in {}: {}", quoted(&b.path), quoted(&b.text)));
        }
        if s.says_coming {
            parts.push(COMING.into());
        }
        json!({"contents": {"kind": if markdown { "markdown" } else { "plaintext" }, "value": parts.join("\n\n")}})
    }

    /// Where what is at the place is declared, or null.
    pub fn definition(&self) -> Value {
        let to = match self.decided().item {
            Item::None => None,
            Item::OfNames => self.led.map(|led| hover::definition(self.names, led)),
            Item::OfProgram => self.found().and_then(|f| match &f.kind {
                Kind::Expression => None,
                Kind::Local(at) => Some(json!({"uri": place::uri_of(self.file), "range": place::span(self.text, at.clone())})),
                Kind::Field { name, variant } => {
                    let of = self.item(f.item.as_ref()?)?;
                    let of = variant.as_ref().map_or(Some(of), |v| self.names.world().variant_of(of, v))?;
                    let at = self.names.world().field(of, name)?;
                    Some(hover::place_in(self.names, of, at))
                }
                _ => self.means(f).map(|led| hover::definition(self.names, led)),
            }),
        };
        to.map_or(Value::Null, |to| json!([to]))
    }
}
