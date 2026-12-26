//! A crate's functions with the names that the compiler has for them, by which its proofs answer their goals.

use std::collections::HashMap;

use crate::items::{Crate, Kind, Lines, Member, Source, Unread, declared};

/// A function of a crate, or a call of a macro that may write some.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Function {
    /// What tells it from every other in the crate, wherever its lines have moved to.
    pub id: String,
    /// The compiler's name for it, such as `frame-body_length` or `impl-Ord-for-Point-cmp`; `None` where the source alone does
    /// not settle it.
    pub name: Option<String>,
    /// As the source names it, such as `body_length`, or `make!`.
    pub shown: String,
    /// From the crate's folder.
    pub file: String,
    /// The line that its declaration starts on, from 1.
    pub line: usize,
    pub lines: Lines,
}

/// A name that a function may have, and whether the source settles it.
struct Named {
    name: String,
    settled: bool,
}

/// Reads a crate's functions from its files, by file and line. It follows no name, so it takes less than [`crate::read_crate`].
pub fn read_functions(source: Source) -> Result<Vec<Function>, Unread> {
    declared(source, false).map(|c| c.functions())
}

impl Crate {
    fn functions(&self) -> Vec<Function> {
        let mut out: Vec<(Named, Function)> = Vec::new();
        // The compiler tells apart what would share a name by a number, in an order that conditions change.
        let mut taken: HashMap<String, usize> = HashMap::new();
        let mut add = |named: Named, shown: String, file: &str, line: usize, lines: Lines| {
            out.push((named, Function { id: String::new(), name: None, shown, file: file.into(), line, lines }));
        };
        for declared in &self.modules {
            let m = &declared.module;
            let own = |name: &str| m.path[1..].iter().map(String::as_str).chain([name]).collect::<Vec<_>>().join("-");
            for c in &m.calls {
                add(Named { name: own(&format!("{}!", c.name)), settled: false }, format!("{}!", c.name), &c.place.file, c.place.line, c.lines);
            }
            let mut member = |of: &str, settled: bool, m: &Member| match m.kind {
                Kind::Function => add(Named { name: format!("{of}-{}", m.name), settled }, m.name.clone(), &m.place.file, m.place.line, m.lines),
                Kind::Macro => add(Named { name: format!("{of}-{}!", m.name), settled: false }, format!("{}!", m.name), &m.place.file, m.place.line, m.lines),
                _ => {}
            };
            for i in &m.items {
                i.members.iter().filter(|_| i.kind == Kind::Trait).for_each(|x| member(&own(&i.name), true, x));
            }
            // How many impls have each name, whether one of them is under a condition, and how many are gone past.
            let mut same: HashMap<&str, (usize, bool, usize)> = HashMap::new();
            for i in &declared.impls {
                let (count, conditional, _) = same.entry(&i.name).or_default();
                *count += 1;
                *conditional |= !i.conditions.is_empty();
            }
            for i in &declared.impls {
                let (count, conditional, nth) = same.get_mut(i.name.as_str()).expect("each was counted");
                *nth += 1;
                let name = if *nth == 1 { own(&i.name) } else { own(&format!("{}-{nth}", i.name)) };
                // One under a condition may not count, and a level in a header is no part of the name.
                let settled = (*count == 1 || !*conditional) && !i.header.contains("level ");
                i.members.iter().for_each(|x| member(&name, settled, x));
            }
            for i in m.items.iter().filter(|i| i.kind != Kind::Macro) {
                if i.kind == Kind::Function {
                    // A function `m` would have a `m-uses` of its own.
                    let name = if i.name == "uses" && m.path.len() > 1 { own("uses-item-1") } else { own(&i.name) };
                    add(Named { name, settled: true }, i.name.clone(), &i.place.file, i.place.line, i.lines);
                } else if i.kind.is_type() {
                    *taken.entry(own(&i.name)).or_default() += 1;
                }
            }
        }
        out.sort_by(|(_, a), (_, b)| (&a.file, a.line, a.lines.first).cmp(&(&b.file, b.line, b.lines.first)));
        for (n, _) in &out {
            *taken.entry(n.name.clone()).or_default() += 1;
        }
        let mut seen: HashMap<String, usize> = HashMap::new();
        out.into_iter()
            .map(|(n, f)| {
                let nth = seen.entry(n.name.clone()).or_default();
                *nth += 1;
                let id = if *nth == 1 { n.name.clone() } else { format!("{} {nth}", n.name) };
                Function { id, name: Some(n.name).filter(|name| n.settled && taken[name] == 1), ..f }
            })
            .collect()
    }
}
