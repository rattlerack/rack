//! What a can of a locked graph is to the crates that lock it. [`label`] follows
//! formal/RackFormal/Dependencies.lean; a defect is fixed there first.

use std::collections::BTreeSet;
use std::fmt;

use rack_schema::{LockedCan, Manifest};

/// Why a can is in a locked graph.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Label {
    /// A crate at hand uses it itself.
    Direct,
    /// A can that those crates use needs it.
    Transitive,
    /// Only their tests need it.
    Test,
}

impl fmt::Display for Label {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Label::Direct => "direct",
            Label::Transitive => "transitive",
            Label::Test => "test",
        })
    }
}

/// The names of a locked graph that the crates at hand lead to by what they use themselves. A crate at hand is
/// no can, whoever asks for it.
fn needed<'a>(cans: &'a [LockedCan], own: &[&'a Manifest]) -> BTreeSet<&'a str> {
    let at_hand = |name: &str| own.iter().any(|m| m.name == name);
    let mut met = BTreeSet::new();
    let mut todo: Vec<&str> = own.iter().flat_map(|m| m.dependencies.keys()).map(String::as_str).collect();
    while let Some(name) = todo.pop() {
        if !at_hand(name) && met.insert(name) {
            todo.extend(cans.iter().filter(|c| c.name == name).flat_map(|c| c.dependencies.keys()).map(String::as_str));
        }
    }
    met
}

/// What the can `name` of the locked graph `cans` is to the crates at hand.
pub fn label(cans: &[LockedCan], own: &[&Manifest], name: &str) -> Label {
    if own.iter().any(|m| m.dependencies.contains_key(name)) {
        Label::Direct
    } else if needed(cans, own).contains(name) {
        Label::Transitive
    } else {
        Label::Test
    }
}
