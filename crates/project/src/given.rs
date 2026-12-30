//! The libraries of the toolchain that a crate is given beside `std`. The compiler says which it needs, as `rack lock` asks it, and the crate's
//! BUILD.bazel has the answer on record: whatever reads the crate later takes them from there. So a rack that asks otherwise refuses no
//! can that another one published, and a list that is too short is told by the compiler.

use std::collections::BTreeMap;

use rack_schema::{LIBRARIES, Libraries};

use crate::generate::PROCESS;

/// The libraries that a crate is given, by who names them.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Given {
    /// The crate itself.
    pub own: Libraries,
    /// Its tests alone.
    pub tests: Libraries,
    /// Its build script, which always has the one by which it starts programs.
    pub script: Libraries,
}

impl Default for Given {
    fn default() -> Given {
        Given { own: Libraries::default(), tests: Libraries::default(), script: Given::every_scripts() }
    }
}

impl Given {
    /// What every build script is given.
    pub fn every_scripts() -> Libraries {
        Libraries::named(PROCESS).expect("process is a library")
    }

    /// What each crate of a package is given, as the version's table in the index of cans has it: by the crate's name, with `.tests` for what its tests alone
    /// are given and `.build` for its build script beside what every script has.
    pub fn table(given: &BTreeMap<String, Given>) -> BTreeMap<String, Libraries> {
        let lists = given.iter().flat_map(|(name, g)| [(name.clone(), g.own), (format!("{name}.tests"), g.tests), (format!("{name}.build"), g.script.without(Given::every_scripts()))]);
        lists.filter(|(_, libraries)| !libraries.is_empty()).collect()
    }

    /// The same, read from such a table.
    pub fn of_table(table: &BTreeMap<String, Libraries>) -> BTreeMap<String, Given> {
        let mut all: BTreeMap<String, Given> = BTreeMap::new();
        for (key, libraries) in table {
            let (name, part) = key.split_once('.').unwrap_or((key, ""));
            let given = all.entry(name.to_string()).or_default();
            match part {
                "tests" => given.tests = *libraries,
                "build" => given.script = libraries.and(Given::every_scripts()),
                _ => given.own = *libraries,
            }
        }
        all
    }

    /// Whether two BUILD.bazel files that rack wrote have the same on record.
    pub fn same_record(one: &[u8], other: &[u8]) -> bool {
        let programs = |build: &[u8]| {
            let text = String::from_utf8_lossy(build);
            text.split_once(&format!("\n{PROGRAMS}\n")).and_then(|(_, all)| all.split_once("\n}\n")).map(|(all, _)| all.to_string())
        };
        Given::on_record(one) == Given::on_record(other) && programs(one) == programs(other)
    }

    /// Those that a crate's files of specifications and proofs import, and the proofs in its sources, of the libraries that no proof can import
    /// unless its crate is given them. `files` are the crate's, by their paths in it. The full name that an import has is told from the text.
    pub fn imported(files: &BTreeMap<String, Vec<u8>>) -> Given {
        let mut given = Given::default();
        for (path, data) in files {
            let text = String::from_utf8_lossy(data);
            let named: Libraries = LIBRARIES.iter().filter(|l| !l.in_std && crate::source::imports(&text, l.name)).filter_map(|l| Libraries::named(l.name)).collect();
            // Rattle reads these files with the tests alone.
            let of_tests = path.ends_with("/ForTests.antt") || path.contains("/ForTests/");
            let to = if of_tests { &mut given.tests } else { &mut given.own };
            *to = to.and(named);
        }
        given.tests = given.tests.without(given.own);
        given
    }

    /// Those that a BUILD.bazel which rack wrote gives. What is there otherwise than rack writes it is left out here, and so the file is not
    /// what rack generates from what was read: a name that rack does not know, one that is there twice, or for the crate and for its tests too.
    pub fn on_record(build: &[u8]) -> Given {
        let text = String::from_utf8_lossy(build);
        let given = |rules: &[&str], list: &str| rules.iter().filter_map(|rule| list_of(&text, rule, list)).next().map(read).unwrap_or_default();
        let crates = ["rattle_library", "rattle_binary"];
        let own = given(&crates, "deps");
        Given { own, tests: given(&crates, "test_deps").without(own), script: given(&["rattle_build_script"], "deps").and(Given::every_scripts()) }
    }
}

impl Given {
    /// The value of a package's BUILD.bazel that has on record what each of these programs, by name, is given.
    pub(crate) fn programs(programs: &[(String, Given)]) -> String {
        let mut text = format!("\n# What the programs of src/bin are given of Rattle's library beside std. rack builds each in a folder of its own.\n{PROGRAMS}\n");
        for (name, given) in programs {
            text.push_str(&format!("    \"{name}\": {{\n"));
            for (list, libraries) in [("deps", given.own), ("test_deps", given.tests)] {
                let names: Vec<String> = libraries.iter().map(|l| format!("\"{}\"", l.name)).collect();
                text.push_str(&format!("        \"{list}\": [{}],\n", names.join(", ")));
            }
            text.push_str("    },\n");
        }
        text + "}\n"
    }

    /// Those of the program `name` that the BUILD.bazel of its package has on record, read as [`Given::on_record`] does. Its build script is the package's.
    pub fn of_program(build: &[u8], name: &str) -> Given {
        let text = String::from_utf8_lossy(build);
        let entry = text.split_once(&format!("\n{PROGRAMS}\n")).and_then(|(_, all)| all.split_once("\n}\n")).and_then(|(all, _)| {
            let all = format!("\n{all}\n");
            let (_, entry) = all.split_once(&format!("\n    \"{name}\": {{\n"))?;
            entry.split_once("    },\n").map(|(entry, _)| entry.to_string())
        });
        let list = |list: &str| -> Libraries {
            let line = entry.iter().flat_map(|e| e.lines()).find_map(|line| line.strip_prefix(&format!("        \"{list}\": ["))?.strip_suffix("],"));
            line.unwrap_or_default().split(", ").filter_map(|n| n.strip_prefix('"')?.strip_suffix('"')).filter_map(Libraries::named).collect()
        };
        let own = list("deps");
        Given { own, tests: list("test_deps").without(own), ..Given::default() }
    }
}

/// Starts the value of a package's BUILD.bazel that has its programs on record.
const PROGRAMS: &str = "PROGRAMS = {";

/// The lines of a list in the first call of a rule.
fn list_of<'a>(text: &'a str, rule: &str, list: &str) -> Option<&'a str> {
    let (_, call) = text.split_once(&format!("\n{rule}(\n"))?;
    let call = &call[..call.find("\n)\n").map_or(call.len(), |end| end + 1)];
    let (_, items) = match call.strip_prefix(&format!("    {list} = [\n")) {
        Some(items) => ("", items),
        None => call.split_once(&format!("\n    {list} = [\n"))?,
    };
    items.split_once("    ],\n").map(|(items, _)| items)
}

fn read(items: &str) -> Libraries {
    items.lines().filter_map(|line| line.strip_prefix("        \"@rattle//library/")?.strip_suffix("\",")).filter_map(Libraries::named).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn set(names: &[&str]) -> Libraries {
        names.iter().map(|n| Libraries::named(n).unwrap()).collect()
    }

    // The file is the record: what is written there is what is read, for the crate, its tests, its script and each program.
    #[test]
    fn what_a_file_gives_is_read_as_it_was_written() {
        let rule = |name: &str, lists: &str| format!("\n{name}(\n    name = \"a\",\n{lists})\n");
        let list = |name: &str, labels: &[&str]| format!("    {name} = [\n{}    ],\n", labels.iter().map(|l| format!("        \"{l}\",\n")).collect::<String>());
        let lib = |l: &'static str| crate::library_label(l);
        let text = rule("rattle_build_script", &list("deps", &[&lib("heap"), &lib("process"), "@cc//:cc"]))
            + &rule("rattle_library", &(list("deps", &[&lib("std"), &lib("alloc"), "@hexbite//:hexbite"]) + &list("test_deps", &[&lib("arena"), &lib("process")])));
        assert_eq!(Given::on_record(text.as_bytes()), Given { own: set(&["alloc"]), tests: set(&["arena", "process"]), script: set(&["heap", "process"]) });
        // Lists that only a later rule has are not the crate's.
        assert_eq!(Given::on_record(rule("rattle_test", &list("deps", &[&lib("alloc")])).as_bytes()), Given::default());
        assert_eq!(Given::on_record(b""), Given::default());

        let programs = [("a_b".to_string(), Given { own: set(&["alloc", "process"]), ..Given::default() }), ("b".to_string(), Given { tests: set(&["os"]), ..Given::default() })];
        let text = Given::programs(&programs);
        for (name, given) in &programs {
            assert_eq!(Given::of_program(text.as_bytes(), name), *given, "{text}");
        }
        assert_eq!(Given::of_program(text.as_bytes(), "c"), Given::default());
    }
}
