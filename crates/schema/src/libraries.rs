//! The crates of Rattle's library, with what rack has decided of each. A toolchain may have fewer; one with a crate that is not here is not
//! released before it is, which the gates hold (`a_toolchains_rules_and_libraries_are_those_rack_knows`).

use std::fmt;

/// A crate of Rattle's library.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Library {
    pub name: &'static str,
    /// It is `std` or below it, and a proof of any crate can import it without the crate being given it.
    pub in_std: bool,
    /// It calls C, and is foreign code of each program above a crate that has it.
    pub calls_c: bool,
}

const fn library(name: &'static str, in_std: bool, calls_c: bool) -> Library {
    Library { name, in_std, calls_c }
}

/// By name. Rattle's rules give `core` to every crate, and rack gives each `std`.
pub const LIBRARIES: [Library; 10] = [
    library("access", true, false),
    library("alloc", true, false),
    library("arena", false, false),
    library("bump", false, false),
    library("core", true, false),
    library("global", true, false),
    library("heap", true, false),
    library("os", true, false),
    library("process", false, true),
    library("std", true, false),
];

/// Those that every crate has, whatever it names.
const EVERYBODYS: [&str; 2] = ["core", "std"];

/// Some of [`LIBRARIES`], in their order.
#[derive(Clone, Copy, PartialEq, Eq, Default, Hash)]
pub struct Libraries(u16);

impl Libraries {
    /// The one of this name, or none where it is no library, or one that every crate has.
    pub fn named(name: &str) -> Option<Libraries> {
        let at = LIBRARIES.iter().position(|l| l.name == name && !EVERYBODYS.contains(&name))?;
        Some(Libraries(1 << at))
    }

    pub fn iter(self) -> impl Iterator<Item = &'static Library> {
        LIBRARIES.iter().enumerate().filter(move |(at, _)| self.0 >> at & 1 == 1).map(|(_, l)| l)
    }

    pub fn is_empty(self) -> bool {
        self.0 == 0
    }

    /// Those of either.
    #[must_use]
    pub fn and(self, others: Libraries) -> Libraries {
        Libraries(self.0 | others.0)
    }

    /// Those that `others` has not.
    #[must_use]
    pub fn without(self, others: Libraries) -> Libraries {
        Libraries(self.0 & !others.0)
    }

    /// Those that both have.
    #[must_use]
    pub fn both(self, others: Libraries) -> Libraries {
        Libraries(self.0 & others.0)
    }

    pub fn has(self, name: &str) -> bool {
        Libraries::named(name).is_some_and(|l| !self.both(l).is_empty())
    }
}

impl FromIterator<Libraries> for Libraries {
    fn from_iter<T: IntoIterator<Item = Libraries>>(all: T) -> Libraries {
        all.into_iter().fold(Libraries::default(), Libraries::and)
    }
}

impl fmt::Debug for Libraries {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_set().entries(self.iter().map(|l| l.name)).finish()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_set_has_the_libraries_that_were_put_in_it() {
        assert!(LIBRARIES.is_sorted_by(|a, b| a.name < b.name));
        let set: Libraries = ["process", "alloc", "alloc"].into_iter().filter_map(Libraries::named).collect();
        assert_eq!(set.iter().map(|l| l.name).collect::<Vec<_>>(), ["alloc", "process"]);
        assert!(set.has("alloc") && !set.has("arena") && !set.has("std") && !set.has("hexbite"));
        assert_eq!((format!("{set:?}"), set.without(Libraries::named("alloc").unwrap())), ("{\"alloc\", \"process\"}".into(), Libraries::named("process").unwrap()));
        // What every crate has is asked for by none.
        for name in ["core", "std", "third_party", "hexbite", ""] {
            assert_eq!(Libraries::named(name), None, "{name}");
        }
    }
}
