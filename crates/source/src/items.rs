//! A crate's items, as its source declares them, and what of them its users see.

use std::collections::BTreeMap;

use crate::names::{Found, Names};
use crate::parse::{Impled, Use, parse_file};

/// Where a thing is in the crate's files.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Place {
    /// From the crate's folder, such as `src/lib.rt`.
    pub file: String,
    /// From 1.
    pub line: usize,
}

/// Source that cannot be read as the compiler would, and why.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Unread {
    pub place: Place,
    pub why: String,
}

/// How far an item's own `pub` lets it be seen.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Seen {
    Public,
    /// `pub(crate)` and its like, or public and hidden from the documentation.
    Restricted,
    Private,
}

/// An item of a crate, wherever it is shown: its module, by its index among the crate's, and its own in that.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct Declaration {
    pub module: usize,
    pub item: usize,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Kind {
    Macro,
    Struct,
    Enum,
    Union,
    Trait,
    Function,
    Const,
    Static,
    Type,
    Ghost,
}

/// A function, constant, type or ghost inside a trait or an impl.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Member {
    pub kind: Kind,
    pub name: String,
    pub docs: String,
    /// The conditions it is under, each `#[cfg(…)]` as it is written.
    pub conditions: Vec<String>,
    /// Its declaration as it is written, with its contract and without its body. Only the indent it had is taken off its lines.
    pub text: String,
    pub place: Place,
    pub seen: Seen,
    /// A function that has to be proved to end without a panic, by its own mark or its crate's.
    pub total: bool,
    /// The generic parameters in scope: what they name is no item.
    pub generics: Vec<String>,
    /// The module it is written in, by its index: that of its impl, which may be another than its type's.
    pub home: usize,
}

/// A trait that a type implements.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Impl {
    /// The trait as the impl names it, or `for` a reference to the type: `Iterator`, or `IntoIterator for &'a List`.
    pub of: String,
    /// The impl's header, when it has members to show.
    pub header: String,
    /// What it says that the trait does not: its ghosts, and the functions with a contract of their own.
    pub members: Vec<Member>,
    pub place: Place,
    pub generics: Vec<String>,
    pub home: usize,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Item {
    pub kind: Kind,
    /// The name it has where it is shown, which a re-export may change.
    pub name: String,
    pub docs: String,
    pub conditions: Vec<String>,
    /// Its declaration as it is written, as a member's is; of a struct, all of it.
    pub text: String,
    /// What a page shows in the text's place: a struct as its users see it, when some of its fields are not public, or a trait or a
    /// macro with `{ … }` for what is in it.
    pub open_text: Option<String>,
    pub place: Place,
    pub seen: Seen,
    /// A function that has to be proved to end without a panic, by its own mark or its crate's.
    pub total: bool,
    pub members: Vec<Member>,
    pub impls: Vec<Impl>,
    pub generics: Vec<String>,
    /// Where the crate declares it: names in it are read there, and [`crate::Target::Own`] leads to it.
    pub declared: Declaration,
}

/// A `pub use` of what the crate itself does not declare.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Reexport {
    /// As one import, such as `pub use other::Thing;`.
    pub text: String,
    pub path: Vec<String>,
    pub docs: String,
    pub place: Place,
    pub seen: Seen,
}

/// A macro called where items stand. What it writes is not known here.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Call {
    pub name: String,
    pub place: Place,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Module {
    /// Its index among the crate's modules, in which its re-exports are read.
    pub index: usize,
    /// From the crate's own name.
    pub path: Vec<String>,
    pub docs: String,
    pub conditions: Vec<String>,
    pub place: Place,
    pub seen: Seen,
    pub items: Vec<Item>,
    pub reexports: Vec<Reexport>,
    pub calls: Vec<Call>,
}

/// A crate's files, by path from its folder, and its name.
#[derive(Debug, Clone, Copy)]
pub struct Source<'a> {
    pub name: &'a str,
    pub files: &'a BTreeMap<String, String>,
    /// It is a program, whose root is src/main.
    pub program: bool,
}

/// Every module of a crate as its files declare it, before anything is said of who sees what.
pub struct Crate {
    pub(crate) modules: Vec<Declared>,
    /// The crate's own mark says that its functions are total.
    pub(crate) total: bool,
}

/// A module as it is declared.
pub(crate) struct Declared {
    pub module: Module,
    pub parent: Option<usize>,
    pub uses: Vec<Use>,
    pub impls: Vec<Impled>,
}

/// Where a crate's submodules are looked for.
pub(crate) struct Around {
    pub module: usize,
    pub folder: String,
    /// Where a `#[path]` starts.
    pub start: String,
}

/// Reads a crate from its files. A module's file is found as the compiler finds it.
pub fn read_crate(source: Source) -> Result<Crate, Unread> {
    let base = if source.program { "src/main" } else { "src/lib" };
    let roots: Vec<String> = [".rt", ".rs"].iter().map(|e| format!("{base}{e}")).filter(|f| source.files.contains_key(f)).collect();
    let root = match &roots[..] {
        [one] => one.clone(),
        [] => return Err(Unread { place: Place { file: format!("{base}.rt"), line: 1 }, why: format!("the crate has neither {base}.rt nor {base}.rs") }),
        _ => return Err(Unread { place: Place { file: roots[0].clone(), line: 1 }, why: format!("the crate has both {base}.rt and {base}.rs") }),
    };
    let mut c = Crate { modules: vec![], total: false };
    c.modules.push(Declared {
        module: Module {
            index: 0,
            path: vec![source.name.to_string()],
            docs: String::new(),
            conditions: vec![],
            place: Place { file: root.clone(), line: 1 },
            seen: Seen::Public,
            items: vec![],
            reexports: vec![],
            calls: vec![],
        },
        parent: None,
        uses: vec![],
        impls: vec![],
    });
    parse_file(&mut c, source.files, &root, Around { module: 0, folder: "src".into(), start: "src".into() })?;
    c.attach();
    Ok(c)
}

impl Crate {
    /// Gives each type its impls, by what the impl's type names where it stands.
    fn attach(&mut self) {
        let mut found = Vec::new();
        for (m, declared) in self.modules.iter().enumerate() {
            for (i, impled) in declared.impls.iter().enumerate() {
                if let Some(Found::Item(to, item)) = Names(self).resolve(m, &impled.of).into_iter().find(|f| matches!(f, Found::Item(m, i) if self.modules[*m].module.items[*i].kind.is_type())) {
                    found.push((m, i, to, item));
                }
            }
        }
        for (m, i, to, item) in found {
            let impled = self.modules[m].impls[i].clone();
            let item = &mut self.modules[to].module.items[item];
            match impled.of_trait {
                Some(of) => item.impls.push(Impl {
                    of,
                    header: impled.header,
                    members: impled.members.into_iter().filter(|m| m.kind == Kind::Ghost || (m.kind == Kind::Function && has_contract(&m.text))).collect(),
                    place: impled.place,
                    generics: impled.generics,
                    home: m,
                }),
                None => item.members.extend(impled.members),
            }
        }
    }

    /// The crate's modules as its users see them or, with `private`, all that it declares.
    pub fn view(&self, private: bool) -> Vec<Module> {
        let names = Names(self);
        let mut out = Vec::new();
        for (at, declared) in self.modules.iter().enumerate() {
            if !private && !self.reachable(at) {
                continue;
            }
            let mut m = declared.module.clone();
            m.items.retain(|i| private || i.seen == Seen::Public);
            for u in declared.uses.iter().filter(|u| u.seen == Seen::Public || (private && u.seen == Seen::Restricted)) {
                let brought = names.brought(at, u);
                if brought.is_empty() {
                    m.reexports.push(u.reexport());
                }
                for (name, docs, module, item) in brought {
                    let mut item = self.modules[module].module.items[item].clone();
                    // One that a private view already shows in this module is not shown again.
                    if m.items.iter().any(|i| i.name == name && i.declared == item.declared) {
                        continue;
                    }
                    item.docs = joined(&docs, &item.docs);
                    item.name = name;
                    item.seen = u.seen;
                    m.items.push(item);
                }
            }
            for i in &mut m.items {
                if !private {
                    i.members.retain(|m| i.kind == Kind::Trait || m.seen == Seen::Public);
                }
            }
            out.push(m);
        }
        out
    }

    fn reachable(&self, at: usize) -> bool {
        self.modules[at].module.seen == Seen::Public && self.modules[at].parent.is_none_or(|p| self.reachable(p))
    }
}

pub(crate) fn joined(first: &str, second: &str) -> String {
    [first, second].iter().filter(|d| !d.is_empty()).copied().collect::<Vec<_>>().join("\n\n")
}

/// Whether a declaration has a clause of its own.
fn has_contract(text: &str) -> bool {
    crate::lex(text).iter().any(|t| t.kind == crate::Lexeme::OpenAntt)
}

impl Kind {
    pub(crate) fn is_type(self) -> bool {
        matches!(self, Kind::Struct | Kind::Enum | Kind::Union | Kind::Trait | Kind::Type)
    }
}
