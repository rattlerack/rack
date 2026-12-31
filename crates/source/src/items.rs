//! A crate's items, as its source declares them, and what of them its users see.

use std::cell::Cell;
use std::collections::{BTreeMap, HashSet};
use std::ops::Range;

use crate::names::{Brought, Found, Generics, Index};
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
    /// `pub(crate)`.
    Crate,
    /// `pub(super)` and its like, or public and hidden from the documentation.
    Restricted,
    Private,
}

/// An item of a crate, wherever it is shown: its module, by its index among the crate's, and its own in that.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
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

/// The lines of a thing in its file, both from 1: its documentation, its attributes and its body among them.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Lines {
    pub first: usize,
    pub last: usize,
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
    /// Where its name is in its file, in bytes.
    pub at: usize,
    pub lines: Lines,
    pub seen: Seen,
    /// A function that has to be proved to end without a panic, by its own mark or its crate's.
    pub total: bool,
    /// A function that has to be proved never to panic, where it may not end too.
    pub never_panics: bool,
    pub generics: Generics,
    /// The module it is written in, by its index: that of its impl, which may be another than its type's.
    pub home: usize,
}

/// A variant of an enum.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Variant {
    pub name: String,
    pub docs: String,
    pub conditions: Vec<String>,
    /// As it is written, its fields with it.
    pub text: String,
    pub place: Place,
    pub at: usize,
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
    pub generics: Generics,
    pub home: usize,
}

/// A crate's marks: `#![total]` and `#![never_panics]`.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct CrateMarks {
    pub(crate) total: bool,
    pub(crate) never_panics: bool,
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
    /// Those of an enum.
    pub variants: Vec<Variant>,
    pub place: Place,
    /// Where its name is in its file, in bytes.
    pub at: usize,
    pub lines: Lines,
    pub seen: Seen,
    /// A function that has to be proved to end without a panic, by its own mark or its crate's.
    pub total: bool,
    /// A function that has to be proved never to panic, where it may not end too.
    pub never_panics: bool,
    /// Its own mark, `#[total]` or `#[partial]`; of a type it is for what the type derives.
    pub marked: Option<bool>,
    pub members: Vec<Member>,
    pub impls: Vec<Impl>,
    pub generics: Generics,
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
    pub lines: Lines,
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
    /// Where its name is declared: the file and the byte there. The crate's root has none.
    pub named: Option<(String, usize)>,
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
    /// What is there for the crate's tests alone is read too.
    pub tests: bool,
}

/// Every module of a crate as its files declare it, before anything is said of who sees what.
pub struct Crate {
    pub(crate) modules: Vec<Declared>,
    /// What the crate's own marks say of its functions.
    pub(crate) marks: CrateMarks,
    /// The crate's own mark says that what its types derive is total: `#![total]`, or `#![total(derives)]` for that alone.
    pub(crate) derives_total: bool,
    /// What is there for its tests alone is read too.
    pub(crate) tests: bool,
    /// How many bytes its modules' and imports' paths have, as they are read.
    pub(crate) paths: Cell<usize>,
    pub(crate) index: Index,
    /// The conditions, such as `#[cfg(feature = "wide")]`, that items are under, with the place of each: which of them hold is not known here.
    pub(crate) choices: Vec<(Place, String)>,
    /// For an editor: what does not read is left out, and [`Crate::left`] says what that was.
    pub(crate) lenient: bool,
    pub(crate) left: Left,
    /// Where each function with a body starts that says nothing of inlining, after its attributes: its file, and the byte there.
    pub(crate) apart: Vec<(String, usize)>,
    /// The items that each import brings, by its module and its place there; none for one that only its module sees.
    brought: Vec<Vec<Vec<Brought>>>,
}

/// What a lenient reading keeps beside the items.
#[derive(Default)]
pub(crate) struct Left {
    pub spans: Vec<Span>,
    /// The names that the parts of each module which do not read may declare, by the module.
    pub lost: BTreeMap<usize, HashSet<String>>,
    /// The macros that each module calls where items stand, each by its path and the words it is given.
    pub calls: BTreeMap<usize, Vec<Called>>,
}

/// A macro's call that may write items.
#[derive(Debug, Clone)]
pub(crate) struct Called {
    pub path: Vec<String>,
    /// What it is given.
    pub words: HashSet<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Part {
    Read,
    /// A macro's own rules.
    Rules,
    Lost,
}

/// A piece of a file and what its names are read by. Of those that hold a place the shortest counts.
#[derive(Debug, Clone)]
pub(crate) struct Span {
    pub file: String,
    pub bytes: Range<usize>,
    pub module: usize,
    pub part: Part,
    pub generics: Generics,
    /// The impl it is in, by its place among the module's.
    pub of: Option<usize>,
}

/// A module as it is declared.
pub(crate) struct Declared {
    pub module: Module,
    pub parent: Option<usize>,
    pub uses: Vec<Use>,
    pub impls: Vec<Impled>,
    /// Those that are left out of the documentation, when the crate's tests are not read.
    pub hidden: Vec<Impled>,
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
    let mut c = declared(source, false)?;
    c.index = Index::of(&c.modules).map_err(|(place, why)| Unread { place, why })?;
    c.lead();
    c.followed(&c.modules[0].module.place)?;
    c.attach()?;
    c.bring()?;
    Ok(c)
}

/// Reads a crate while it is written: what does not read is left out, and what is around it is read. Only a crate with no root, or one that is made to be
/// slow to read, is an error.
pub(crate) fn read_leniently(source: Source) -> Result<Crate, Unread> {
    let mut c = declared(source, true)?;
    c.index = Index::of(&c.modules).map_err(|(place, why)| Unread { place, why })?;
    Ok(c)
}

/// Reads what each module of a crate declares, and follows no name.
pub(crate) fn declared(source: Source, lenient: bool) -> Result<Crate, Unread> {
    let base = if source.program { "src/main" } else { "src/lib" };
    let roots: Vec<String> = [".rt", ".rs"].iter().map(|e| format!("{base}{e}")).filter(|f| source.files.contains_key(f)).collect();
    let root = match &roots[..] {
        [one] => one.clone(),
        [] => return Err(Unread { place: Place { file: format!("{base}.rt"), line: 1 }, why: format!("the crate has neither {base}.rt nor {base}.rs") }),
        _ => return Err(Unread { place: Place { file: roots[0].clone(), line: 1 }, why: format!("the crate has both {base}.rt and {base}.rs") }),
    };
    let mut c = Crate { modules: vec![], marks: CrateMarks::default(), derives_total: false, tests: source.tests, paths: Cell::new(0), index: Index::default(), choices: vec![], lenient, left: Left::default(), apart: vec![], brought: vec![] };
    c.modules.push(Declared {
        module: Module {
            index: 0,
            path: vec![source.name.to_string()],
            docs: String::new(),
            conditions: vec![],
            place: Place { file: root.clone(), line: 1 },
            named: None,
            seen: Seen::Public,
            items: vec![],
            reexports: vec![],
            calls: vec![],
        },
        parent: None,
        uses: vec![],
        impls: vec![],
        hidden: vec![],
    });
    parse_file(&mut c, source.files, &root, Around { module: 0, folder: "src".into(), start: "src".into() })?;
    Ok(c)
}

impl Crate {
    /// The file of its root.
    pub(crate) fn root(&self) -> &str {
        &self.modules[0].module.place.file
    }

    /// Fails once the crate's names cannot be followed, at the place that was read then.
    pub(crate) fn followed(&self, place: &Place) -> Result<(), Unread> {
        self.index.trouble().map_or(Ok(()), |why| Err(Unread { place: place.clone(), why }))
    }

    /// Gives each type its impls, by what the impl's type names where it stands.
    fn attach(&mut self) -> Result<(), Unread> {
        let mut found = Vec::new();
        for (m, declared) in self.modules.iter().enumerate() {
            for (i, impled) in declared.impls.iter().enumerate() {
                if let Some(Found::Item(to, item)) = self.resolve(m, &impled.of).into_iter().find(|f| matches!(f, Found::Item(m, i) if self.modules[*m].module.items[*i].kind.is_type())) {
                    found.push((m, i, to, item));
                }
                self.followed(&impled.place)?;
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
        Ok(())
    }

    /// The type of the crate that a path in a module leads to.
    pub(crate) fn type_of(&self, module: usize, path: &[String]) -> Option<Declaration> {
        self.resolve(module, path).into_iter().find_map(|f| match f {
            Found::Item(m, i) if self.modules[m].module.items[i].kind.is_type() => Some(self.modules[m].module.items[i].declared),
            _ => None,
        })
    }

    /// Finds what each import brings that others may see. What that makes the pages hold is part of the work.
    fn bring(&mut self) -> Result<(), Unread> {
        let size = |i: &Item| {
            let docs = |d: &str| d.len();
            64 + i.text.len() + docs(&i.docs) + i.members.iter().chain(i.impls.iter().flat_map(|x| &x.members)).map(|m| 64 + m.text.len() + docs(&m.docs)).sum::<usize>()
        };
        let sizes: Vec<Vec<usize>> = self.modules.iter().map(|m| m.module.items.iter().map(size).collect()).collect();
        let mut all = Vec::with_capacity(self.modules.len());
        for (at, m) in self.modules.iter().enumerate() {
            let mut of = Vec::with_capacity(m.uses.len());
            for (n, u) in m.uses.iter().enumerate() {
                let brought = if u.seen == Seen::Private { vec![] } else { self.brought(at, n) };
                self.index.spend(brought.iter().map(|b| sizes[b.of.module][b.of.item]).sum());
                self.followed(&u.place)?;
                of.push(brought);
            }
            all.push(of);
        }
        self.brought = all;
        Ok(())
    }

    /// The crate's modules as its users see them or, with `private`, all that it declares.
    pub fn view(&self, private: bool) -> Vec<Module> {
        let mut out = Vec::new();
        for (at, declared) in self.modules.iter().enumerate() {
            if !private && !self.reachable(at) {
                continue;
            }
            let mut m = declared.module.clone();
            m.items.retain(|i| private || i.seen == Seen::Public);
            // One that a private view already shows in this module is not shown again.
            let mut shown: HashSet<(String, crate::Declaration)> = m.items.iter().map(|i| (i.name.clone(), i.declared)).collect();
            for (u, brought) in declared.uses.iter().zip(&self.brought[at]).filter(|(u, _)| u.seen == Seen::Public || (private && matches!(u.seen, Seen::Crate | Seen::Restricted))) {
                if brought.is_empty() {
                    m.reexports.push(u.reexport());
                }
                for b in brought {
                    if !shown.insert((b.name.clone(), b.of)) {
                        continue;
                    }
                    let mut item = self.modules[b.of.module].module.items[b.of.item].clone();
                    let docs = b.docs.iter().map(|(m, u)| self.modules[*m].uses[*u].docs.as_str()).chain([item.docs.as_str()]);
                    item.docs = docs.filter(|d| !d.is_empty()).collect::<Vec<_>>().join("\n\n");
                    item.name = b.name.clone();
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
