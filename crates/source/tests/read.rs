//! Reads the seed cans, and a file of hard cases.

use std::collections::BTreeMap;
use std::path::Path;

use rack_source::{Item, Kind, Lexed, Module, Seen, Source, Target, Unread, lex, lex_antt, read_crate, spec_names};

fn files(of: &[(&str, &str)]) -> BTreeMap<String, String> {
    of.iter().map(|(p, t)| (p.to_string(), t.to_string())).collect()
}

fn read(name: &str, files: &BTreeMap<String, String>, private: bool) -> Vec<Module> {
    read_crate(Source { name, files, program: false }).unwrap().view(private)
}

fn refused(of: &[(&str, &str)]) -> (String, usize, String) {
    let files = files(of);
    let Unread { place, why } = read_crate(Source { name: "x", files: &files, program: false }).err().unwrap();
    (place.file, place.line, why)
}

fn seed(name: &str) -> BTreeMap<String, String> {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../registry/seeds").join(name);
    let mut out = BTreeMap::new();
    let mut open = vec![root.clone()];
    while let Some(dir) = open.pop() {
        for e in std::fs::read_dir(dir).unwrap() {
            let path = e.unwrap().path();
            if path.is_dir() {
                open.push(path);
            } else if path.extension().is_some_and(|e| e == "rt" || e == "antt") {
                out.insert(path.strip_prefix(&root).unwrap().to_str().unwrap().to_string(), std::fs::read_to_string(&path).unwrap());
            }
        }
    }
    out
}

fn hard() -> BTreeMap<String, String> {
    files(&[("src/lib.rt", include_str!("hard.rt"))])
}

fn names(m: &Module) -> Vec<String> {
    m.items.iter().map(|i| i.name.clone()).collect()
}

fn item<'a>(m: &'a Module, name: &str) -> &'a Item {
    m.items.iter().find(|i| i.name == name).unwrap_or_else(|| panic!("no {name}"))
}

/// A declaration of the source, from the line that starts with `from` to the one before `to`.
fn written<'a>(code: &'a str, from: &str, to: &str) -> &'a str {
    let start = code.find(&format!("\n{from}")).unwrap() + 1;
    &code[start..start + code[start..].find(&format!("\n{to}")).unwrap()]
}

fn joined(tokens: Vec<Lexed>) -> String {
    tokens.iter().map(|t| t.text).collect()
}

#[test]
fn the_tokens_of_a_source_joined_are_the_source() {
    for (path, code) in ["hexbite", "buzztail", "tincan"].into_iter().flat_map(seed).chain(hard()) {
        assert_eq!(joined(if path.ends_with(".antt") { lex_antt(&code) } else { lex(&code) }), code, "{path}");
    }
    // Nor does a source that the compiler refuses lose any.
    for code in ["r#\"never closed", "'", "\"\\", "fn f() ensures { \"é", "/* /* */", "b'", "ghost x = { «é", "é→", "fn f() ensures {- }"] {
        assert_eq!(joined(lex(code)), code);
        assert_eq!(joined(lex_antt(code)), code);
    }
}

#[test]
fn a_seeds_interface_is_what_its_source_makes_public() {
    let files = seed("hexbite");
    let all = read("hexbite", &files, false);
    let [m] = &all[..] else { panic!("one module") };
    assert_eq!(names(m), ["MAX_BYTES", "HexError", "encode", "decode", "decode_digits"]);
    let encode = item(m, "encode");
    assert_eq!(encode.docs, "`bytes` as lowercase hexadecimal, two digits for each byte, high digit first.");
    assert!(encode.total);
    assert_eq!(item(m, "HexError").impls.iter().map(|i| i.of.as_str()).collect::<Vec<_>>(), ["Clone", "Copy", "PartialEq", "Eq"]);
    assert!(m.docs.starts_with("Hexadecimal text for bytes."), "{}", m.docs);
    assert_eq!(names(&read("hexbite", &files, true)[0])[2..4], ["digit", "value"]);
}

/// The one promise of a page: a contract on it is the source's own.
#[test]
fn a_contract_is_word_for_word_the_sources() {
    let mut contracts = 0;
    for name in ["hexbite", "buzztail", "tincan"] {
        let files = seed(name);
        for i in read(name, &files, true).iter().flat_map(|m| &m.items).filter(|i| i.kind == Kind::Function) {
            let code = &files[&i.place.file];
            let from = code.split_inclusive('\n').take(i.place.line - 1).map(str::len).sum::<usize>();
            assert!(code[from..].starts_with(&format!("{}\n{{", i.text)), "{name}: {}", i.text);
            contracts += usize::from(i.text.contains("ensures"));
        }
    }
    assert!(contracts > 5, "{contracts}");
    let code = include_str!("hard.rt");
    let m = &read("x", &hard(), false)[0];
    assert_eq!(item(m, "braces").text, written(code, "pub fn braces", "{\n    if last"));
    assert_eq!(item(m, "bounded").text, written(code, "pub fn bounded", "{\n    prove!"));
}

#[test]
fn a_reader_sees_what_is_public_and_an_author_the_rest() {
    let public = &read("x", &hard(), false)[0];
    assert_eq!(names(public), ["braces", "bounded", "Wide", "Mixed", "Pair", "Tuple", "TABLE", "Walks", "Counted"]);
    let private = &read("x", &hard(), true)[0];
    assert_eq!(names(private), ["braces", "bounded", "Wide", "Mixed", "Pair", "Tuple", "Inner", "Closed", "unseen", "TABLE", "Walks", "Counted", "getter"]);
    assert_eq!([item(private, "Inner").seen, item(private, "Closed").seen, item(private, "unseen").seen], [Seen::Restricted, Seen::Private, Seen::Restricted]);
    assert_eq!((item(public, "braces").total, item(public, "bounded").total), (true, false));

    let mixed = item(public, "Mixed");
    assert_eq!(mixed.open_text.as_deref(), Some("pub struct Mixed<T> {\n    /// Shown, with its type on two lines.\n    pub shown: Map<\n        u8, T>,\n    // private fields\n}"));
    assert!(mixed.text.contains("ghost fits: { secret < 2 }"));
    assert_eq!(item(public, "Pair").open_text.as_deref(), Some("pub struct Pair<T>(pub T, _) where\n    T: Copy;"));
    assert_eq!(item(public, "Tuple").open_text, None);
    assert_eq!(mixed.members.iter().map(|m| m.name.as_str()).collect::<Vec<_>>(), ["new"]);
    assert_eq!(item(private, "Mixed").members.len(), 3);
}

#[test]
fn an_impl_shows_the_contracts_it_adds() {
    let m = &read("x", &hard(), false)[0];
    let mixed = item(m, "Mixed");
    assert_eq!(mixed.impls.iter().map(|i| i.of.as_str()).collect::<Vec<_>>(), ["Walks", "Iterator for &'a Mixed<T>", "From<Vec<T>>"]);
    assert_eq!(mixed.impls[0].members.iter().map(|m| m.text.as_str()).collect::<Vec<_>>(), ["ghost remaining = { specs.left };"]);
    assert_eq!(mixed.impls[1].members.iter().map(|m| m.text.as_str()).collect::<Vec<_>>(), ["fn next(&mut self) -> Option<u8>\n    ensures { ⊤ }"]);
    assert!(mixed.impls[2].members.is_empty());
    let walks = item(m, "Walks");
    assert_eq!(walks.members.iter().map(|m| m.text.as_str()).collect::<Vec<_>>(), [
        "type Item;",
        "ghost remaining: { Self → ℕ } = { λ _. 0 };",
        "fn must(&self) -> u8\n    ensures { result < 2 }",
        "fn may(&self) -> u8",
    ]);
}

#[test]
fn a_macros_call_is_named_where_it_stands() {
    let m = &read("x", &hard(), false)[0];
    let line = 1 + include_str!("hard.rt").lines().position(|l| l == "getter!(one);").unwrap();
    assert_eq!(m.calls.iter().map(|c| (c.name.as_str(), c.place.line)).collect::<Vec<_>>(), [("getter", line)]);
}

#[test]
fn modules_are_followed_into_their_files_and_reexports_to_their_items() {
    let files = files(&[
        ("src/lib.rt", "pub mod deep;\nmod inner;\npub use inner::{Kept as Renamed, *};\npub use std::vec::Vec;\nuse hexbite::HexError;\npub fn f(e: HexError, k: inner::Kept, r: Renamed) {}\n"),
        ("src/deep.rt", "//! What is deep.\npub trait T { fn must(&self) -> u8; }\npub mod more { pub const C: [u8; 2] = [1, 2]; }"),
        ("src/inner/mod.rs", "mod far;\npub struct Kept;\npub fn also() {}\nfn not() {}\npub use far::Chained;"),
        ("src/inner/far.rt", "/// From afar.\npub struct Chained;\nimpl super::Kept { pub fn made() {} }"),
    ]);
    let c = read_crate(Source { name: "x", files: &files, program: false }).unwrap();
    let all = c.view(false);
    assert_eq!(all.iter().map(|m| m.path.join("::")).collect::<Vec<_>>(), ["x", "x::deep", "x::deep::more"]);
    assert_eq!(names(&all[0]), ["f", "Renamed", "Kept", "also", "Chained"]);
    assert_eq!(all[0].reexports.iter().map(|r| r.text.as_str()).collect::<Vec<_>>(), ["pub use std::vec::Vec;"]);
    assert_eq!((all[1].docs.as_str(), item(&all[0], "Chained").docs.as_str()), ("What is deep.", "From afar."));
    assert_eq!(item(&all[0], "Kept").members[0].name, "made");

    let target = |path: &str, generics: &[&str]| c.target(0, &path.split("::").map(str::to_string).collect::<Vec<_>>(), &generics.iter().map(|g| g.to_string()).collect::<Vec<_>>());
    let kept = Some(Target::Own(item(&all[0], "Kept").declared));
    assert_eq!([target("Renamed", &[]), target("inner::Kept", &[]), target("crate::inner::Kept", &[]), target("self::Kept", &[])], [kept.clone(), kept.clone(), kept.clone(), kept]);
    assert_eq!(target("HexError", &[]), Some(Target::Other(vec!["hexbite".into(), "HexError".into()])));
    assert_eq!([target("Renamed", &["Renamed"]), target("Unknown", &[]), target("u8", &[]), target("Self", &[])], [None, None, None, None]);
}

/// Only a `.rs` file has conditions other than `cfg(test)`.
#[test]
fn an_item_says_the_condition_it_is_under() {
    let files = files(&[("src/lib.rs", "#[cfg(feature = \"wide\")]\npub fn wide() {}\n#[cfg(windows)]\npub mod windows;\n#[cfg(not(test))]\npub fn shipped() {}")]);
    let all = read("x", &files, false);
    assert_eq!(all.len(), 1);
    assert_eq!(item(&all[0], "wide").conditions, ["#[cfg(feature = \"wide\")]"]);
    assert_eq!(names(&all[0]), ["wide", "shipped"]);
}

/// Four words that Rattle keeps for itself are names in a `.rs` file.
#[test]
fn a_rust_dialect_file_may_name_a_thing_as_rattles_own_words() {
    let m = &read("x", &files(&[("src/lib.rs", "\u{feff}#!/bin/sh \"/*\n//! Said.\npub trait Needy { fn requires(&self) -> u8; }\npub mod gen { pub fn ghost() {} }")]), false);
    assert_eq!((m[0].docs.as_str(), item(&m[0], "Needy").members[0].name.as_str(), names(&m[1])), ("Said.", "requires", vec!["ghost".to_string()]));
    assert_eq!(refused(&[("src/lib.rt", "pub fn ghost() {}")]).2, "expected a name, not `ghost`");
}

#[test]
fn a_crate_keeps_its_name_beside_an_item_of_the_same() {
    let files = files(&[("src/lib.rt", "use left::left;\nuse other::inner;\npub fn f() {}\n")]);
    let c = read_crate(Source { name: "x", files: &files, program: false }).unwrap();
    let to = |path: &str| c.target(0, &path.split("::").map(str::to_string).collect::<Vec<_>>(), &[]);
    let other = |path: &str| Some(Target::Other(path.split("::").map(str::to_string).collect()));
    assert_eq!([to("left"), to("left::left"), to("left::Thing"), to("inner::Thing")], [other("left::left"), other("left::left"), other("left::Thing"), other("other::inner::Thing")]);
}

#[test]
fn a_cycle_of_uses_ends() {
    let files = files(&[("src/lib.rt", "pub mod a { pub use super::b::*; pub use super::b::Lost; }\npub mod b { pub use super::a::*; pub use super::a::Lost; pub struct Here; }")]);
    let all = read("x", &files, false);
    assert_eq!((names(&all[1]), names(&all[2])), (vec!["Here".to_string()], vec!["Here".to_string()]));
}

#[test]
fn what_cannot_be_read_is_an_error_with_its_place() {
    assert_eq!(refused(&[("src/main.rt", "")]).2, "the crate has neither src/lib.rt nor src/lib.rs");
    assert_eq!(refused(&[("src/lib.rt", ""), ("src/lib.rs", "")]).2, "the crate has both src/lib.rt and src/lib.rs");
    assert_eq!(refused(&[("src/lib.rt", "\nmod gone;")]), ("src/lib.rt".into(), 2, "the module gone has no file: neither src/gone.rt nor src/gone.rs nor src/gone/mod.rs".into()));
    assert_eq!(refused(&[("src/lib.rt", "mod a;"), ("src/a.rt", "pub fn f()\n{\n")]), ("src/a.rt".into(), 2, "nothing closes this `{`".into()));
    assert_eq!(refused(&[("src/lib.rt", "pub fn f() {}\n\nelse")]), ("src/lib.rt".into(), 3, "expected an item, not `else`".into()));
    assert_eq!(refused(&[("src/lib.rt", "pub fn f()\n  ensures { a \n")]).1, 2);
    assert_eq!(refused(&[("src/lib.rs", "#[path = \"../../x.rs\"] mod a;")]).2, "`#[path]` leads outside the crate");
    assert_eq!(refused(&[("src/lib.rs", "#[path = \"lib.rs\"] mod a;")]).2, "the module a is in its own file, src/lib.rs");
}

#[test]
fn a_name_of_the_specifications_is_found_where_it_is_defined_unless_two_define_it() {
    let found = spec_names(&files(&[("specs/A.antt", "pub mod B\nabbrev pub one : ℕ\npub two : ℕ\n  pub from A use x"), ("specs/B.antt", "abbrev pub two : ℕ"), ("proofs/P.antt", "pub three : ℕ")]));
    assert_eq!(found.iter().map(|(n, p)| (n.as_str(), p.file.as_str(), p.line)).collect::<Vec<_>>(), [("one", "specs/A.antt", 2)]);
}
