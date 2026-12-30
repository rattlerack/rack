//! Which of Rattle's libraries a crate is given, on the real toolchain and through the CLI. What rack rests on here is the compiler's words, so each
//! library is left out of a crate that names it, and rack lock has to give it that one and no other.

use std::collections::BTreeMap;
use std::fs;
use std::path::Path;

use rack_e2e::*;
use rack_project::Given;
use rack_registrytest::{Library, Outcome};
use rack_schema::{LIBRARIES, Libraries};

/// Sources that no reading of the text alone tells right: each with its files and what it, and then its tests, are given.
const TRAPS: [(&str, &[(&str, &str)], &[&str], &[&str]); 9] = [
    ("own_module", &[("src/lib.rt", "mod process;\npub fn two() -> u8 { process::run() }\n#[cfg(test)]\nmod tests { use super::*; use process::run; #[test] fn runs() { assert!(run() == two()); } }\n"), ("src/process.rt", "#![dialect(Rust)]\npub fn run() -> u8 { 2 }\n")], &[], &[]),
    ("by_a_glob", &[("src/lib.rt", "mod inner { use super::*; pub fn n(v: &alloc::vec::Vec<u8>) -> usize { v.len() } }\npub use inner::n;\n")], &["alloc"], &[]),
    ("by_an_argument", &[("src/lib.rt", "macro_rules! m { ($k:ident) => { pub fn n(v: &$k::vec::Vec<u8>) -> usize { v.len() } } }\nm!(alloc);\n")], &["alloc"], &[]),
    ("by_a_macros_path", &[("src/lib.rt", "access::lent_local! { mod KEPT: u8, uses [std::alloc::Global] }\npub fn one() -> u8 { 1 }\n")], &["access"], &[]),
    ("by_another_name", &[("src/lib.rt", "extern crate alloc as a;\npub fn n(v: &a::vec::Vec<u8>) -> usize { v.len() }\n")], &["alloc"], &[]),
    ("in_another_file", &[("src/lib.rt", "include!(\"odd.inc\");\n"), ("src/odd.inc", "pub fn n(v: &alloc::vec::Vec<u8>) -> usize { v.len() }\n")], &["alloc"], &[]),
    ("of_std", &[("src/lib.rt", "use std::alloc;\npub fn n(l: alloc::Layout) -> usize { l.size() }\n")], &[], &[]),
    ("in_tests_alone", &[("src/lib.rt", "pub fn one() -> u8 { 1 }\n#[cfg(test)]\nmod tests { use super::*; use process::Command; #[test] fn starts() { let _ = Command::new(\"true\").status(); assert!(one() == 1); } }\n")], &[], &["process"]),
    ("with_a_rust_root", &[("src/lib.rs", "extern crate alloc;\npub fn n(v: &alloc::string::String) -> usize { v.len() }\n")], &[], &[]),
];

fn named(names: &[&str]) -> Libraries {
    names.iter().map(|n| Libraries::named(n).expect("a library")).collect()
}

fn write(dir: &Path, file: &str, text: &str) {
    let path = dir.join(file);
    fs::create_dir_all(path.parent().expect("a file lies in a folder")).unwrap();
    fs::write(path, text).unwrap();
}

/// Makes the member `name` of nothing but these sources, which are in Rust's dialect.
fn member(top: &Path, name: &str, kind: &str, toolchain: &str, more: &str, files: &[(&str, &str)]) {
    let dir = top.join(name);
    write(&dir, "rack.toml", &format!("schema = 1\nname = \"{name}\"\nkind = \"{kind}\"\nversion = \"0.1.0\"\ntoolchain = \"{toolchain}\"\n{more}"));
    for (file, text) in files {
        let root = ["src/lib.rt", "src/main.rt"].contains(file);
        write(&dir, file, &if root { format!("#![dialect(Rust)]\n{text}") } else { text.to_string() });
    }
}

pub fn each_library_is_given_to_the_crate_that_names_it() -> Outcome {
    // The can's own file gives it `heap`, and a macro of it writes `arena` into the crate that calls it.
    let below = |id: &str| {
        let source = "#![dialect(Rust)]\npub fn give_back() { heap::release_kept(); }\n#[macro_export]\nmacro_rules! fits { () => { arena::Arena::new_in(64, std::alloc::Global).is_ok() } }\n";
        vec![Library { given: vec!["heap"], const_eval: true, ..Library::new("below", "1.0.0", &[], source.into(), &[id]) }]
    };
    let (rack, a, _site) = super::build_scripts::with_toolchain("e2e-libraries", below)?;
    let id = manifest_of(&real_toolchain()?.1).id;
    let top = a.work().join("site");
    let mut want: BTreeMap<String, Given> = BTreeMap::new();
    let given = |own: &[&str], tests: &[&str]| Given { own: named(own), tests: named(tests), ..Given::default() };
    for l in LIBRARIES.iter().filter(|l| Libraries::named(l.name).is_some()) {
        let name = format!("names_{}", l.name);
        member(&top, &name, "lib", &id, "", &[("src/lib.rt", &format!("use {} as of_rattle;\npub fn nothing() {{}}\n", l.name))]);
        want.insert(name, given(&[l.name], &[]));
    }
    for (name, files, own, tests) in TRAPS {
        member(&top, name, "lib", &id, "", files);
        want.insert(name.into(), given(own, tests));
    }
    // A program over a library whose tests alone start programs, and over the can.
    member(&top, "above", "bin", &id, "\n[dependencies]\nbelow = \"1.0.0\"\nin_tests_alone = \"0.1.0\"\n", &[("src/main.rt", "fn main() -> u8 { below::give_back(); if below::fits!() { in_tests_alone::one() } else { 9 } }\n")]);
    want.insert("above".into(), given(&["arena"], &[]));
    let names: Vec<String> = want.keys().map(|n| format!("{n:?}")).collect();
    write(&top, "rack-workspace.toml", &format!("schema = 1\nmembers = [{}]\n", names.join(", ")));

    a.cli(&rack, &top, 0, &["lock"]);
    let on_record: BTreeMap<String, Given> = want.keys().map(|n| (n.clone(), Given::on_record(&fs::read(top.join(n).join("BUILD.bazel")).unwrap()))).collect();
    assert_eq!(on_record, want);
    assert!(want.keys().all(|n| fs::read_to_string(top.join(n).join("rack.toml")).unwrap().contains("\nconst-eval = true\n")));
    let tested = a.cli(&rack, &top, 0, &["test"]);
    let tests: Vec<&str> = tested["members"].as_array().expect("the members").iter().flat_map(|m| m["tests"].as_array().expect("a member's tests")).map(text).collect();
    assert_eq!(tests, ["in_tests_alone::tests::starts", "own_module::tests::runs"], "{tested}");
    a.cli(&rack, &top, 0, &["check", "--member", "by_a_macros_path"]);
    // No C is below it, though a test of the library starts a program: it is proved as a whole.
    let above = fs::read_to_string(top.join("above/BUILD.bazel")).unwrap();
    assert!(!above.contains("axioms"), "{above}");
    let built = a.cli(&rack, &top.join("above"), 0, &["build"]);
    assert_eq!(built["members"][0]["verdict"].as_bool(), Some(true), "{built}");
    assert_eq!(a.raw(&rack, &top, &["run", "--member", "above"]).code, 1);

    // A source that comes to need one is told what to do, and a lock does it.
    let of_std = top.join("of_std/src/lib.rt");
    fs::write(&of_std, "#![dialect(Rust)]\npub fn n(v: &alloc::vec::Vec<u8>) -> usize { v.len() }\n").unwrap();
    let refused = a.cli(&rack, &top.join("of_std"), 6, &["build"]);
    let message = text(&refused["message"]);
    assert_eq!(message, "`alloc` is a library of the toolchain that of_std/BUILD.bazel does not give the crate of_std yet: run `rack lock`");
    a.cli(&rack, &top, 0, &["lock"]);
    a.cli(&rack, &top.join("of_std"), 0, &["build"]);
    Ok(())
}
