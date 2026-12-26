//! What a name in a crate's source stands for: an item of its own, or a path into another crate.
//!
//! The source may be a stranger's, written to be slow to read. So names are looked up in an [`Index`], an answer is
//! remembered, no module is walked twice for one question, and all the answers of a crate have one budget of work.

use std::borrow::Cow;
use std::cell::{Cell, RefCell};
use std::collections::{BTreeMap, HashMap, HashSet};

use crate::items::{Crate, Declaration, Declared, Place, Seen};

/// What a path leads to: indices into the crate's modules, and of the item in its module.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Found {
    Module(usize),
    Item(usize, usize),
    /// A path that starts with another crate's name.
    Other(Vec<String>),
}

/// What a name in a declaration leads to, for a link.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Target {
    /// This item of the crate.
    Own(Declaration),
    /// This path of another crate, its name first.
    Other(Vec<String>),
}

/// The generic parameters in scope, those of what is around a declaration with its own. What they name is no item.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Generics(Option<std::rc::Rc<Scope>>);

#[derive(Debug, PartialEq, Eq)]
struct Scope {
    names: HashSet<String>,
    around: Generics,
}

impl Generics {
    pub fn within(names: Vec<String>, around: &Generics) -> Generics {
        if names.is_empty() { around.clone() } else { Generics(Some(std::rc::Rc::new(Scope { names: names.into_iter().collect(), around: around.clone() }))) }
    }

    pub fn has(&self, name: &str) -> bool {
        self.0.as_ref().is_some_and(|s| s.names.contains(name) || s.around.has(name))
    }
}

/// How much work a crate's names may take. Rattle's own standard library, a large crate, takes less than a million.
const WORK: u64 = 20_000_000;
/// How many imports may each lead to the next before one leads to an item.
const CHAIN: usize = 64;
/// How many things of one module may have one name: a type, a function and a macro, each under some conditions.
const NAMESAKES: usize = 64;

/// The names of one module.
#[derive(Default)]
pub(crate) struct Names {
    pub items: HashMap<String, Vec<usize>>,
    pub children: HashMap<String, Vec<usize>>,
    pub uses: HashMap<String, Vec<usize>>,
    /// The `use …::*`.
    pub globs: Vec<usize>,
}

/// Every name that a crate declares, and what has been found of them.
#[derive(Default)]
pub(crate) struct Index {
    pub modules: Vec<Names>,
    /// Every name that some module has: any other is found nowhere.
    known: HashSet<String>,
    found: RefCell<HashMap<(usize, String), Vec<Found>>>,
    /// The modules that each `use …::*` leads to, by its module and its place there, once all are found.
    leads: HashMap<(usize, usize), Vec<usize>>,
    work: Cell<u64>,
    /// Imports lead on for longer than [`CHAIN`].
    endless: Cell<bool>,
}

/// One question: what it has found, or is finding, so that it asks nothing twice and a cycle ends.
#[derive(Default)]
struct Question {
    found: HashMap<(usize, String), Vec<Found>>,
    depth: usize,
}

impl Index {
    /// The names of these modules, or the module and name of which there are too many.
    pub fn of(modules: &[Declared]) -> Result<Index, (Place, String)> {
        let mut index = Index::default();
        index.modules.resize_with(modules.len(), Names::default);
        for (n, m) in modules.iter().enumerate() {
            for (i, item) in m.module.items.iter().enumerate() {
                let same = index.modules[n].items.entry(item.name.clone()).or_default();
                same.push(i);
                if same.len() > NAMESAKES {
                    return Err((item.place.clone(), format!("more than {NAMESAKES} items of one module are called {}", item.name)));
                }
            }
            for (i, u) in m.uses.iter().enumerate() {
                if u.name == "*" {
                    index.modules[n].globs.push(i);
                } else {
                    let same = index.modules[n].uses.entry(u.name.clone()).or_default();
                    same.push(i);
                    if same.len() > NAMESAKES {
                        return Err((u.place.clone(), format!("more than {NAMESAKES} imports of one module are called {}", u.name)));
                    }
                }
            }
            if let (Some(p), Some(name)) = (m.parent, m.module.path.last()) {
                let same = index.modules[p].children.entry(name.clone()).or_default();
                same.push(n);
                if same.len() > NAMESAKES {
                    return Err((m.module.place.clone(), format!("more than {NAMESAKES} modules in one are called {name}")));
                }
            }
        }
        index.known = index.modules.iter().flat_map(|m| m.items.keys().chain(m.children.keys()).chain(m.uses.keys())).cloned().collect();
        Ok(index)
    }

    /// Takes so much of the work, and says whether there was as much.
    pub fn spend(&self, n: usize) -> bool {
        self.work.set(self.work.get().saturating_add(n as u64));
        self.work.get() <= WORK
    }

    /// Why the names cannot be followed, once that is known.
    pub fn trouble(&self) -> Option<String> {
        if self.endless.get() {
            return Some(format!("its imports lead from one to the next for more than {CHAIN} steps"));
        }
        (self.work.get() > WORK).then(|| "its modules, imports and re-exports multiply to more than rack follows".to_string())
    }
}

impl Crate {
    /// What a path, read in the module `at`, leads to: more than one thing when a type and a function share the name. Nothing,
    /// when it is not known, as for a name that a macro writes.
    pub(crate) fn resolve(&self, at: usize, path: &[String]) -> Vec<Found> {
        self.follow(at, path, &mut Question::default())
    }

    fn follow(&self, at: usize, path: &[String], q: &mut Question) -> Vec<Found> {
        let (mut m, mut rest) = (at, path);
        let mut walked = false;
        while let Some(first) = rest.first() {
            match first.as_str() {
                "crate" => m = 0,
                "self" => {}
                "super" => match self.modules[m].parent {
                    Some(p) => m = p,
                    None => return vec![],
                },
                _ => break,
            }
            walked = true;
            rest = &rest[1..];
        }
        let Some(first) = rest.first() else { return if walked { vec![Found::Module(m)] } else { vec![] } };
        let mut found = self.named(m, first, q);
        // `use left::left;` brings in a function, and the crate `left` keeps its name before a `::`.
        let the_crate = rest.len() > 1 && matches!(&found[..], [Found::Other(p)] if p.len() > 1 && p[0] == *first);
        if (found.is_empty() || the_crate) && !walked {
            return vec![Found::Other(rest.to_vec())];
        }
        for (n, name) in rest.iter().enumerate().skip(1) {
            let inside = found.iter().find_map(|f| match f {
                Found::Module(m) => Some(self.named(*m, name, q)),
                Found::Other(p) => Some(vec![Found::Other(p.iter().chain(&rest[n..]).cloned().collect())]),
                Found::Item(..) => None,
            });
            match inside {
                Some(next) if matches!(next[..], [Found::Other(_)]) => return next,
                Some(next) => found = next,
                None => return vec![],
            }
        }
        found
    }

    /// What a name stands for in a module: itself, by a `use` there, or else in the modules whose names a `use …::*` brings in.
    fn named(&self, at: usize, name: &str, q: &mut Question) -> Vec<Found> {
        let index = &self.index;
        if !index.known.contains(name) || !index.spend(1) {
            return vec![];
        }
        let key = (at, name.to_string());
        if let Some(found) = q.found.get(&key) {
            return found.clone();
        }
        if q.depth == 0 && let Some(found) = index.found.borrow().get(&key) {
            return found.clone();
        }
        if q.depth >= CHAIN {
            index.endless.set(true);
            return vec![];
        }
        q.found.insert(key.clone(), vec![]);
        q.depth += 1;
        let mut out: Vec<Found> = Vec::new();
        let (mut open, mut seen) = (vec![at], HashSet::from([at]));
        while let Some(m) = open.pop() {
            let names = &index.modules[m];
            let of = |map: &HashMap<String, Vec<usize>>| map.get(name).cloned().unwrap_or_default();
            let mut here: Vec<Found> = of(&names.items).into_iter().map(|i| Found::Item(m, i)).chain(of(&names.children).into_iter().map(Found::Module)).collect();
            for u in of(&names.uses) {
                here.extend(self.used(m, u, q));
            }
            let leads_on = here.is_empty();
            for f in here {
                if !out.contains(&f) {
                    out.push(f);
                }
            }
            if leads_on {
                if !index.spend(1 + names.globs.len()) {
                    break;
                }
                for &u in names.globs.iter().rev() {
                    open.extend(self.leads(m, u, q).iter().filter(|to| seen.insert(**to)));
                }
            }
        }
        q.depth -= 1;
        if q.depth == 0 {
            // Only now is no part of an answer still open.
            q.found.clear();
            index.found.borrow_mut().insert(key, out.clone());
        } else {
            q.found.insert(key, out.clone());
        }
        out
    }

    /// What the import `u` of the module `m` leads to.
    fn used(&self, m: usize, u: usize, q: &mut Question) -> Vec<Found> {
        let u = &self.modules[m].uses[u];
        if u.global { vec![Found::Other(u.path.clone())] } else { self.follow(m, &u.path, q) }
    }

    /// The modules that the import `u` of the module `m`, a `use …::*`, leads to.
    fn leads(&self, m: usize, u: usize, q: &mut Question) -> Cow<'_, [usize]> {
        match self.index.leads.get(&(m, u)) {
            Some(known) => Cow::Borrowed(known),
            None => Cow::Owned(self.used(m, u, q).into_iter().filter_map(|f| if let Found::Module(to) = f { Some(to) } else { None }).collect()),
        }
    }

    /// Finds where each `use …::*` leads, once for every question after.
    pub(crate) fn lead(&mut self) {
        let mut all = HashMap::new();
        for (m, names) in self.index.modules.iter().enumerate() {
            for &u in &names.globs {
                all.insert((m, u), self.leads(m, u, &mut Question::default()).into_owned());
            }
        }
        self.index.leads = all;
        // What was found on the way was found without them.
        self.index.found.borrow_mut().clear();
    }

    /// The items of the crate that the import `u` brings into the module `at`.
    pub(crate) fn brought(&self, at: usize, u: usize) -> Vec<Brought> {
        let import = &self.modules[at].uses[u];
        if import.name != "*" {
            return self.used(at, u, &mut Question::default()).into_iter().filter_map(|f| if let Found::Item(module, item) = f { Some(Brought { name: import.name.clone(), docs: vec![(at, u)], of: Declaration { module, item } }) } else { None }).collect();
        }
        // Everything public in the module, its own and what it re-exports, and so on.
        let mut out = Vec::new();
        let mut seen = HashSet::from([at]);
        let mut open: Vec<(usize, Vec<(usize, usize)>)> = self.leads(at, u, &mut Question::default()).iter().map(|m| (*m, vec![(at, u)])).collect();
        while let Some((m, docs)) = open.pop() {
            if !seen.insert(m) {
                continue;
            }
            let own = &self.modules[m];
            if !self.index.spend(1 + own.module.items.len() + own.uses.len()) {
                break;
            }
            out.extend(own.module.items.iter().enumerate().filter(|(_, i)| i.seen == Seen::Public).map(|(item, i)| Brought { name: i.name.clone(), docs: docs.clone(), of: Declaration { module: m, item } }));
            let mut further = Vec::new();
            for (n, next) in own.uses.iter().enumerate().filter(|(_, u)| u.seen == Seen::Public) {
                if next.name == "*" {
                    further.extend(self.leads(m, n, &mut Question::default()).iter().filter(|to| !seen.contains(to)).map(|to| (*to, docs.clone())));
                    continue;
                }
                for f in self.used(m, n, &mut Question::default()) {
                    if let Found::Item(module, item) = f {
                        out.push(Brought { name: next.name.clone(), docs: docs.iter().copied().chain([(m, n)]).collect(), of: Declaration { module, item } });
                    }
                }
            }
            open.extend(further.into_iter().rev());
        }
        out
    }

    /// What a path in a declaration of the module `home` leads to, when the crate's source settles that. `generics` are the names
    /// that stand for parameters there.
    pub fn target(&self, home: usize, path: &[String], generics: &Generics) -> Option<Target> {
        if path.first().is_none_or(|f| f == "Self" || generics.has(f)) {
            return None;
        }
        let found = self.resolve(home, path);
        let item = |f: &Found| if let Found::Item(module, item) = f { Some(Declaration { module: *module, item: *item }) } else { None };
        let is_type = |d: &Declaration| self.modules[d.module].module.items[d.item].kind.is_type();
        // In a declaration a name is a type's before it is a function's or a constant's.
        if let Some(to) = found.iter().filter_map(item).find(is_type).or_else(|| found.iter().find_map(item)) {
            return Some(Target::Own(to));
        }
        found.into_iter().find_map(|f| if let Found::Other(p) = f { (p.len() > 1).then_some(Target::Other(p)) } else { None })
    }
}

/// An item that an import brings into a module.
#[derive(Debug, Clone)]
pub(crate) struct Brought {
    pub name: String,
    /// The imports on its way, whose documentation comes before its own: each by its module and its place there.
    pub docs: Vec<(usize, usize)>,
    pub of: Declaration,
}

/// Where each name that a crate's `specs/` define exactly once is defined.
pub fn spec_names(files: &BTreeMap<String, String>) -> BTreeMap<String, Place> {
    let mut found: BTreeMap<String, Option<Place>> = BTreeMap::new();
    for (file, code) in files.iter().filter(|(f, _)| f.starts_with("specs/")) {
        for (n, line) in code.split('\n').enumerate() {
            let Some(name) = defined(line) else { continue };
            found.entry(name.to_string()).and_modify(|p| *p = None).or_insert_with(|| Some(Place { file: file.clone(), line: n + 1 }));
        }
    }
    found.into_iter().filter_map(|(name, place)| Some((name, place?))).collect()
}

/// The name that a line of a proof file defines for others: after `pub`, before which only words such as `abbrev` stand.
fn defined(line: &str) -> Option<&str> {
    let mut words = line.split(' ');
    let mut word = words.next()?;
    while word != "pub" {
        if word.is_empty() || !word.bytes().all(|b| b.is_ascii_lowercase()) {
            return None;
        }
        word = words.next()?;
    }
    let next = words.next()?;
    let name = next.split([':', '(', '{']).next().unwrap_or_default().trim_end();
    (!name.is_empty() && !matches!(name, "mod" | "from")).then_some(name)
}
