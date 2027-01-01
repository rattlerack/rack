//! All that can be said to Rattle's rules of a crate, with what rack does of each. A toolchain with a parameter or an attribute that is not here, or
//! without one that is, is not released: the gate `a_toolchains_rules_and_libraries_are_those_rack_knows` names it.

use rack_source::starlark::Value;

use crate::said::Fate;

/// A rule of Rattle's that says something of a crate.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Rule {
    Library,
    Binary,
    Test,
    Script,
}

impl Rule {
    pub const ALL: [Rule; 4] = [Rule::Library, Rule::Binary, Rule::Test, Rule::Script];

    /// Its name in a BUILD file.
    pub fn name(self) -> &'static str {
        match self {
            Rule::Library => "rattle_library",
            Rule::Binary => "rattle_binary",
            Rule::Test => "rattle_test",
            Rule::Script => "rattle_build_script",
        }
    }

    pub fn named(name: &str) -> Option<Rule> {
        Rule::ALL.into_iter().find(|r| r.name() == name)
    }
}

/// What a rule takes an attribute for that is not given. Whoever gives this says nothing.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Unsaid {
    /// It has to be given, or Rattle's rule finds it out.
    Nothing,
    False,
    True,
    Int(i64),
    Text(&'static str),
    /// An empty list or dictionary.
    Empty,
}

impl Unsaid {
    /// Whether an attribute with this value says no more than one that is not given.
    pub fn is(self, value: &Value) -> bool {
        match (self, value) {
            (_, Value::None) => true,
            (Unsaid::False, Value::Bool(b)) => !b,
            (Unsaid::True, Value::Bool(b)) => *b,
            (Unsaid::Int(n), Value::Int(m)) => n == *m,
            (Unsaid::Text(t), Value::Text(s)) => t == s,
            (Unsaid::Empty, Value::List(all)) => all.is_empty(),
            (Unsaid::Empty, Value::Dict(all)) => all.is_empty(),
            _ => false,
        }
    }
}

/// An attribute of some of the rules.
#[derive(Debug, Clone, Copy)]
pub struct Attribute {
    pub rules: &'static [Rule],
    pub name: &'static str,
    pub unsaid: Unsaid,
    pub fate: Fate,
    /// What rack does of it, and what its author can do. `{}` stands for the file with the crate's rack.toml.
    pub why: &'static str,
}

const fn on(rules: &'static [Rule], name: &'static str, unsaid: Unsaid, fate: Fate, why: &'static str) -> Attribute {
    Attribute { rules, name, unsaid, fate, why }
}

const LIBRARY: &[Rule] = &[Rule::Library];
const BINARY: &[Rule] = &[Rule::Binary];
const TEST: &[Rule] = &[Rule::Test];
const SCRIPT: &[Rule] = &[Rule::Script];
/// The rules that make a crate that somebody uses.
const CRATE: &[Rule] = &[Rule::Library, Rule::Binary];
/// Those that make a program.
const PROGRAM: &[Rule] = &[Rule::Binary, Rule::Test];
const ALL: &[Rule] = &[Rule::Library, Rule::Binary, Rule::Test];

const SPEED: &str = "rack chooses this itself: it changes how fast the crate is built or runs, and nothing that it does";
const OWN_LOGIC: &str = "rack proves with Rattle's own logic alone and accepts no axiom, so a crate whose proofs need more is built without rack";
const EVERY_MODULE: &str = "rack proves every module, so these have to be proved too";
const THE_RULES: &str = "only Rattle's rules themselves give it";
const OF_THE_HARNESS: &str = "it is of the program that runs the tests, which has no code of the crate's: rack writes that program's rule itself";
const LARGE: &str = "proving the crate takes much memory: write `large = true` in {}";
const NO_KEY: &str = "it changes how the program runs, and rack has no line for it";
const TEST_LIMITS: &str = "how long a test may take is for rack and the registry to say";

/// By what they are about. Where a rule passes an attribute on to another, it has it too.
pub const ATTRIBUTES: &[Attribute] = &[
    // What the crate is.
    on(CRATE, "name", Unsaid::Nothing, Fate::Taken, "{} names the crate"),
    on(&[Rule::Test, Rule::Script], "name", Unsaid::Nothing, Fate::Taken, "rack names its targets itself"),
    on(&[Rule::Test, Rule::Script], "crate", Unsaid::Nothing, Fate::Taken, "it is the crate itself"),
    on(CRATE, "root", Unsaid::Nothing, Fate::Note, "rack builds a library from src/lib.rt or src/lib.rs, and a program from src/main.rt or src/main.rs"),
    on(CRATE, "srcs", Unsaid::Empty, Fate::Note, "rack builds a crate from the files of src/ alone. Another that it includes has to be in src/, and one that is made has to be written by a build script, build.rt"),
    on(CRATE, "specs", Unsaid::Empty, Fate::Named, "rack takes the specifications from specs/ and lemmas/ alone: move these there"),
    on(CRATE, "proofs", Unsaid::Empty, Fate::Named, "rack takes the proofs from proofs/ alone: move these there"),
    // What it is built with.
    on(CRATE, "deps", Unsaid::Empty, Fate::Named, "write each as a can in [dependencies] of {}, with its version. One that is no can yet has to be published first"),
    on(CRATE, "test_deps", Unsaid::Empty, Fate::Named, "write each as a can in [test-dependencies] of {}, with its version. One that is no can yet has to be published first"),
    on(LIBRARY, "uses_core", Unsaid::True, Fate::Refused, "rack gives every crate Rattle's `core` and `std`, so a crate that cannot have them is built without rack"),
    on(CRATE, "const_eval", Unsaid::False, Fate::Key, "the crate's constants need the code or the types of another crate: write `const-eval = true` in {}"),
    on(TEST, "const_eval", Unsaid::False, Fate::Note, OF_THE_HARNESS),
    // Foreign code.
    on(ALL, "cc_deps", Unsaid::Empty, Fate::Note, "Bazel compiles or links this C, and rack does not: a build script, build.rt, has to do it"),
    on(ALL, "rust_deps", Unsaid::Nothing, Fate::Refused, "only rustc links a crate of Rust, and rack has none: it links C, by `extern \"C\"`"),
    on(PROGRAM, "verdict", Unsaid::True, Fate::Taken, "rack tells from the sources whether a program can have a verdict"),
    on(LIBRARY, "axioms", Unsaid::Empty, Fate::Refused, OWN_LOGIC),
    on(PROGRAM, "axioms", Unsaid::Empty, Fate::Refused, OWN_LOGIC),
    on(PROGRAM, "foreign_stack", Unsaid::Int(0), Fate::Named, NO_KEY),
    // The build script.
    on(ALL, "build_script", Unsaid::Nothing, Fate::Taken, "rack runs the file build.rt beside rack.toml"),
    on(SCRIPT, "root", Unsaid::Text("build.rt"), Fate::Key, "rack runs the file build.rt in the crate's folder, or VERSION.build.rt beside a recipe: write it there"),
    on(SCRIPT, "deps", Unsaid::Empty, Fate::Named, "write each as a can in [build-dependencies] of {}, with its version. One that is no can yet has to be published first"),
    on(SCRIPT, "version", Unsaid::Text(""), Fate::Taken, "{} has the version"),
    on(SCRIPT, "crate_features", Unsaid::Empty, Fate::Named, "the build script finds the crate's own features: write these as `crate-features` in {}"),
    on(SCRIPT, "env", Unsaid::Empty, Fate::Named, "rack gives a build script Cargo's variables and no others"),
    on(SCRIPT, "data", Unsaid::Empty, Fate::Named, "a build script finds the files of the crate's folder, and no others: move there what it reads"),
    on(SCRIPT, "ran_in", Unsaid::Nothing, Fate::Taken, "rack runs the build script itself"),
    on(SCRIPT, "said", Unsaid::Nothing, Fate::Taken, "rack runs the build script itself"),
    on(SCRIPT, "tags", Unsaid::Empty, Fate::Silent, "it is Bazel's own"),
    on(SCRIPT, "visibility", Unsaid::Nothing, Fate::Silent, "it is Bazel's own"),
    // What is proved, and with what.
    on(ALL, "proved", Unsaid::True, Fate::Note, "rack proves the crate all the same: a can has every proof checked"),
    on(CRATE, "unproved", Unsaid::Empty, Fate::Refused, EVERY_MODULE),
    on(TEST, "unproved", Unsaid::Empty, Fate::Note, OF_THE_HARNESS),
    on(CRATE, "unproved_tests", Unsaid::Empty, Fate::Refused, EVERY_MODULE),
    on(TEST, "unproved_tests", Unsaid::Empty, Fate::Note, OF_THE_HARNESS),
    on(ALL, "logic", Unsaid::Nothing, Fate::Refused, OWN_LOGIC),
    on(ALL, "processor", Unsaid::Text(""), Fate::Named, "it changes which code runs, and rack has no line for it"),
    on(ALL, "needs_type_depth", Unsaid::Int(-1), Fate::Note, "rack proves every crate at the depth that Rattle has by itself"),
    on(ALL, "proves_on_build", Unsaid::True, Fate::Note, "rack checks every proof as it builds"),
    on(ALL, "sliced", Unsaid::False, Fate::Note, SPEED),
    on(LIBRARY, "has_tests", Unsaid::True, Fate::Taken, "rack tells from the sources whether there are tests"),
    on(TEST, "test_deps", Unsaid::Empty, Fate::Note, OF_THE_HARNESS),
    // What proving it takes.
    on(CRATE, "large", Unsaid::False, Fate::Key, LARGE),
    on(CRATE, "proof_megabytes", Unsaid::Int(0), Fate::Note, LARGE),
    on(CRATE, "threads", Unsaid::Int(1), Fate::Note, LARGE),
    on(TEST, "large", Unsaid::False, Fate::Note, OF_THE_HARNESS),
    on(TEST, "proof_megabytes", Unsaid::Int(0), Fate::Note, OF_THE_HARNESS),
    on(TEST, "threads", Unsaid::Int(1), Fate::Note, OF_THE_HARNESS),
    // How its code is made.
    on(BINARY, "o3", Unsaid::False, Fate::Taken, "rack builds every program so"),
    on(TEST, "o3", Unsaid::False, Fate::Note, "rack builds the tests without it, which changes only how fast they run"),
    on(PROGRAM, "whole_program", Unsaid::False, Fate::Note, SPEED),
    on(PROGRAM, "fallback", Unsaid::True, Fate::Note, SPEED),
    on(PROGRAM, "profile", Unsaid::Nothing, Fate::Note, SPEED),
    on(PROGRAM, "baseline", Unsaid::False, Fate::Note, SPEED),
    on(ALL, "fuel", Unsaid::Int(-1), Fate::Note, SPEED),
    on(PROGRAM, "stack_size", Unsaid::Int(0), Fate::Named, NO_KEY),
    on(PROGRAM, "table_space", Unsaid::Int(0), Fate::Named, NO_KEY),
    // Its .rs files.
    on(CRATE, "crate_edition", Unsaid::Text(""), Fate::Named, "without it rack builds every .rs file by the rules of 2024: write `crate-edition` with this year in {}. In a file of an older edition a temporary, such as a lock's guard, may be dropped earlier than its author meant"),
    on(CRATE, "crate_env", Unsaid::Empty, Fate::Named, "without them `env!` finds only what the crate's build script sets: write each, with this value, in [crate-env] of {}"),
    on(CRATE, "crate_features", Unsaid::Empty, Fate::Named, "without it a .rs file is built without what stands under one: write `crate-features` with these in {}"),
    on(CRATE, "debug_assertions", Unsaid::True, Fate::Named, "rack builds .rs files with their debug assertions"),
    on(TEST, "crate_edition", Unsaid::Text(""), Fate::Note, OF_THE_HARNESS),
    on(TEST, "crate_env", Unsaid::Empty, Fate::Note, OF_THE_HARNESS),
    on(TEST, "crate_features", Unsaid::Empty, Fate::Note, OF_THE_HARNESS),
    on(TEST, "debug_assertions", Unsaid::True, Fate::Note, OF_THE_HARNESS),
    // How its tests run.
    on(TEST, "args", Unsaid::Empty, Fate::Note, TEST_LIMITS),
    on(TEST, "flaky", Unsaid::False, Fate::Note, "rack runs a test once, and one that fails has failed"),
    on(TEST, "size", Unsaid::Text("medium"), Fate::Note, TEST_LIMITS),
    on(TEST, "timeout", Unsaid::Nothing, Fate::Note, TEST_LIMITS),
    // What the rules say to each other.
    on(ALL, "calls_foreign", Unsaid::False, Fate::Refused, THE_RULES),
    on(ALL, "keeps_tests", Unsaid::False, Fate::Refused, THE_RULES),
    on(ALL, "libraries", Unsaid::Empty, Fate::Refused, THE_RULES),
    on(ALL, "shims", Unsaid::Nothing, Fate::Refused, THE_RULES),
    on(ALL, "with_tests", Unsaid::Nothing, Fate::Refused, THE_RULES),
];

/// What Bazel gives every rule, whatever Rattle's take: what rack does of those that say something of the crate, and nothing of any other.
const TARGETS: &str = "rack builds a crate for every system that the crate itself does not rule out: name the crate's systems in its root file, by `#![targets(…)]`";
const BAZELS: &[(&str, Fate, &str)] = &[
    ("applicable_licenses", Fate::Silent, ""),
    ("compatible_with", Fate::Note, TARGETS),
    ("deprecation", Fate::Silent, ""),
    ("exec_compatible_with", Fate::Silent, ""),
    ("exec_group_compatible_with", Fate::Silent, ""),
    ("exec_properties", Fate::Silent, ""),
    ("features", Fate::Silent, ""),
    ("licenses", Fate::Silent, ""),
    ("package_metadata", Fate::Silent, ""),
    ("restricted_to", Fate::Note, TARGETS),
    ("tags", Fate::Silent, ""),
    ("target_compatible_with", Fate::Note, TARGETS),
    ("testonly", Fate::Silent, ""),
    ("toolchains", Fate::Silent, ""),
    ("visibility", Fate::Silent, ""),
];

/// What is known of an attribute of a rule: its fate and why, and what it is where it is not given.
pub(crate) fn known(rule: Rule, name: &str) -> Option<(Unsaid, Fate, &'static str)> {
    let own = ATTRIBUTES.iter().find(|a| a.name == name && a.rules.contains(&rule)).map(|a| (a.unsaid, a.fate, a.why));
    own.or_else(|| BAZELS.iter().find(|(n, ..)| *n == name).map(|(_, fate, why)| (Unsaid::Empty, *fate, *why)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_attribute_of_a_rule_is_decided_once_and_says_why() {
        for rule in Rule::ALL {
            let mut names: Vec<&str> = ATTRIBUTES.iter().filter(|a| a.rules.contains(&rule)).map(|a| a.name).collect();
            let all = names.len();
            names.sort_unstable();
            names.dedup();
            assert!(all == names.len() && all > 9, "{} has one twice, or none", rule.name());
            assert_eq!(Rule::named(rule.name()), Some(rule));
        }
        for a in ATTRIBUTES {
            assert!(!a.why.is_empty() && !a.why.ends_with('.'), "{}: {}", a.name, a.why);
            // What a line of rack.toml or a file says has to be written.
            assert!(a.fate != Fate::Key || a.why.contains("write "), "{}: {}", a.name, a.why);
        }
        // Bazel gives each rule some more, and none has another's.
        assert!(known(Rule::Library, "tags").is_some() && known(Rule::Library, "o3").is_none() && known(Rule::Script, "processor").is_none());
    }

    #[test]
    fn a_value_that_is_the_rules_own_says_nothing() {
        let list = |all: &[&str]| Value::List(all.iter().map(|t| Value::Text(t.to_string())).collect());
        for (unsaid, same, other) in [
            (Unsaid::False, Value::Bool(false), Value::Bool(true)),
            (Unsaid::True, Value::Bool(true), Value::Bool(false)),
            (Unsaid::Int(-1), Value::Int(-1), Value::Int(0)),
            (Unsaid::Text(""), Value::Text(String::new()), Value::Text("2021".into())),
            (Unsaid::Empty, list(&[]), list(&["a"])),
            (Unsaid::Empty, Value::Dict(vec![]), Value::Files(vec![])),
            (Unsaid::Nothing, Value::None, Value::Text(String::new())),
        ] {
            assert!(unsaid.is(&same) && unsaid.is(&Value::None) && !unsaid.is(&other), "{unsaid:?}");
            assert!(!unsaid.is(&Value::Unread("`select(…)`".into())), "{unsaid:?}");
        }
    }
}
