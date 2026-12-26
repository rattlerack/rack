//! What a name in a crate's source stands for: an item of its own, or a path into another crate.

use std::collections::BTreeMap;

use crate::items::{Crate, Declaration, Place, Seen, joined};
use crate::parse::Use;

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

pub(crate) struct Names<'a>(pub &'a Crate);

impl Names<'_> {
    /// What a path, read in the module `at`, leads to: more than one thing when a type and a function share the name. Nothing,
    /// when it is not known, as for a name that a macro writes.
    pub fn resolve(&self, at: usize, path: &[String]) -> Vec<Found> {
        self.follow(at, path, &mut vec![])
    }

    fn follow(&self, at: usize, path: &[String], open: &mut Vec<(usize, String)>) -> Vec<Found> {
        let modules = &self.0.modules;
        let (mut m, mut rest) = (at, path);
        let mut walked = false;
        while let Some(first) = rest.first() {
            match first.as_str() {
                "crate" => m = 0,
                "self" => {}
                "super" => match modules[m].parent {
                    Some(p) => m = p,
                    None => return vec![],
                },
                _ => break,
            }
            walked = true;
            rest = &rest[1..];
        }
        let Some(first) = rest.first() else { return if walked { vec![Found::Module(m)] } else { vec![] } };
        let mut found = self.named(m, first, open);
        // `use left::left;` brings in a function, and the crate `left` keeps its name before a `::`.
        let the_crate = rest.len() > 1 && matches!(&found[..], [Found::Other(p)] if p.len() > 1 && p[0] == *first);
        if (found.is_empty() || the_crate) && !walked {
            return vec![Found::Other(rest.to_vec())];
        }
        for (n, name) in rest.iter().enumerate().skip(1) {
            let inside = found.iter().find_map(|f| match f {
                Found::Module(m) => Some(self.named(*m, name, open)),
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

    /// What a name stands for in a module, itself or by a `use` there.
    fn named(&self, m: usize, name: &str, open: &mut Vec<(usize, String)>) -> Vec<Found> {
        let key = (m, name.to_string());
        if open.contains(&key) {
            return vec![];
        }
        open.push(key);
        let modules = &self.0.modules;
        let own = &modules[m];
        let mut out: Vec<Found> = own.module.items.iter().enumerate().filter(|(_, i)| i.name == name).map(|(i, _)| Found::Item(m, i)).collect();
        out.extend(modules.iter().enumerate().filter(|(_, d)| d.parent == Some(m) && d.module.path.last().is_some_and(|l| l == name)).map(|(i, _)| Found::Module(i)));
        for u in own.uses.iter().filter(|u| u.name == name) {
            for f in self.used(m, u, open) {
                if !out.contains(&f) {
                    out.push(f);
                }
            }
        }
        if out.is_empty() {
            for u in own.uses.iter().filter(|u| u.name == "*") {
                for f in self.used(m, u, open) {
                    if let Found::Module(to) = f {
                        out.extend(self.named(to, name, open));
                    }
                }
            }
        }
        open.pop();
        out
    }

    fn used(&self, m: usize, u: &Use, open: &mut Vec<(usize, String)>) -> Vec<Found> {
        if u.global { vec![Found::Other(u.path.clone())] } else { self.follow(m, &u.path, open) }
    }

    /// The items of the crate that a `use` brings into the module `at`, each `(name, docs, module, item)`.
    pub fn brought(&self, at: usize, u: &Use) -> Vec<(String, String, usize, usize)> {
        let found = self.used(at, u, &mut vec![]);
        if u.name != "*" {
            return found.into_iter().filter_map(|f| if let Found::Item(m, i) = f { Some((u.name.clone(), u.docs.clone(), m, i)) } else { None }).collect();
        }
        let mut out = Vec::new();
        for f in found {
            if let Found::Module(m) = f {
                self.given(m, &mut vec![at], &mut out);
            }
        }
        out.iter_mut().for_each(|(_, docs, ..)| *docs = joined(&u.docs, docs));
        out
    }

    /// Everything public in a module, its own and what it re-exports.
    fn given(&self, m: usize, open: &mut Vec<usize>, out: &mut Vec<(String, String, usize, usize)>) {
        if open.contains(&m) {
            return;
        }
        open.push(m);
        let own = &self.0.modules[m];
        out.extend(own.module.items.iter().enumerate().filter(|(_, i)| i.seen == Seen::Public).map(|(n, i)| (i.name.clone(), String::new(), m, n)));
        for u in own.uses.iter().filter(|u| u.seen == Seen::Public) {
            for f in self.used(m, u, &mut vec![]) {
                match f {
                    Found::Item(at, i) if u.name != "*" => out.push((u.name.clone(), u.docs.clone(), at, i)),
                    Found::Module(to) if u.name == "*" => self.given(to, open, out),
                    _ => {}
                }
            }
        }
        open.pop();
    }
}

impl Crate {
    /// What a path in a declaration of the module `home` leads to, when the crate's source settles that. `generics` are the names
    /// that stand for parameters there.
    pub fn target(&self, home: usize, path: &[String], generics: &[String]) -> Option<Target> {
        if path.first().is_none_or(|f| f == "Self" || generics.contains(f)) {
            return None;
        }
        let found = Names(self).resolve(home, path);
        let item = |f: &Found| if let Found::Item(module, item) = f { Some(Declaration { module: *module, item: *item }) } else { None };
        let is_type = |d: &Declaration| self.modules[d.module].module.items[d.item].kind.is_type();
        // In a declaration a name is a type's before it is a function's or a constant's.
        if let Some(to) = found.iter().filter_map(item).find(is_type).or_else(|| found.iter().find_map(item)) {
            return Some(Target::Own(to));
        }
        found.into_iter().find_map(|f| if let Found::Other(p) = f { (p.len() > 1).then_some(Target::Other(p)) } else { None })
    }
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
