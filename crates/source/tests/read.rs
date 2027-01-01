//! Reads the seed cans, and a file of hard cases.

use std::collections::BTreeMap;
use std::path::Path;

use rack_source::{Generics, Item, Kind, Lexed, Module, Seen, Source, Target, Unread, keep_apart, lex, lex_antt, read_crate, read_functions, spec_names};

mod cpu;

fn files(of: &[(&str, &str)]) -> BTreeMap<String, String> {
    of.iter().map(|(p, t)| (p.to_string(), t.to_string())).collect()
}

fn read(name: &str, files: &BTreeMap<String, String>, private: bool) -> Vec<Module> {
    read_crate(Source { name, files, program: false, tests: false }).unwrap().view(private)
}

fn refused(of: &[(&str, &str)]) -> (String, usize, String) {
    let files = files(of);
    let Unread { place, why } = read_crate(Source { name: "x", files: &files, program: false, tests: false }).err().unwrap();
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
    assert_eq!([item(private, "Inner").seen, item(private, "Closed").seen, item(private, "unseen").seen], [Seen::Crate, Seen::Private, Seen::Restricted]);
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
    let c = read_crate(Source { name: "x", files: &files, program: false, tests: false }).unwrap();
    let all = c.view(false);
    assert_eq!(all.iter().map(|m| m.path.join("::")).collect::<Vec<_>>(), ["x", "x::deep", "x::deep::more"]);
    assert_eq!(names(&all[0]), ["f", "Renamed", "Kept", "also", "Chained"]);
    assert_eq!(all[0].reexports.iter().map(|r| r.text.as_str()).collect::<Vec<_>>(), ["pub use std::vec::Vec;"]);
    assert_eq!((all[1].docs.as_str(), item(&all[0], "Chained").docs.as_str()), ("What is deep.", "From afar."));
    assert_eq!(item(&all[0], "Kept").members[0].name, "made");

    let target = |path: &str, generics: &[&str]| c.target(0, &path.split("::").map(str::to_string).collect::<Vec<_>>(), &Generics::within(generics.iter().map(|g| g.to_string()).collect(), &Generics::default()));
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
    let c = read_crate(Source { name: "x", files: &files, program: false, tests: false }).unwrap();
    let to = |path: &str| c.target(0, &path.split("::").map(str::to_string).collect::<Vec<_>>(), &Generics::default());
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

/// How much of the processor's time a crate that is made to be slow may take, in a build without optimizations on a slow computer. Read without
/// care each takes minutes, or for ever.
const SOON: std::time::Duration = std::time::Duration::from_secs(60);

/// What becomes of a crate of one file, in time: why it is refused, or the names that its root shows.
fn soon(what: &str, code: String) -> Result<Vec<String>, String> {
    assert!(code.len() <= 4 << 20, "{what}: a can's file has at most 4 MiB, and this has {}", code.len());
    let files = files(&[("src/lib.rt", &code)]);
    cpu::within(SOON, what, || read_crate(Source { name: "x", files: &files, program: false, tests: false }).map(|c| names(&c.view(false)[0])).map_err(|e| e.why))
}

fn many(n: usize, each: impl Fn(usize) -> String) -> String {
    (0..n).map(each).collect()
}

#[test]
fn modules_that_all_bring_in_each_other_are_read_soon() {
    // No module has the name that is asked for, so every way through them would be walked.
    let all = |n: usize| many(n, |m| format!("pub mod m{m} {{ {} impl Nowhere {{ pub fn f() {{}} }} }}\n", many(n, |o| if o == m { String::new() } else { format!("pub use super::m{o}::*; ") })));
    // Walked so, 10 take a minute and a half, and the test fails; 24 never end.
    assert_eq!(soon("10 modules", all(10) + "pub use m0::*; pub struct Here;"), Ok(vec!["Here".into()]));
    assert_eq!(soon("24 modules", all(24) + "pub use m0::*; pub struct Here;"), Ok(vec!["Here".into()]));
    assert_eq!(soon("24 modules, one with the name", all(24) + "pub mod last { pub struct Nowhere; } pub use m0::*; pub use last::*;").map(|n| n.len()), Ok(1));
    let e = soon("200 modules", all(200).replace("impl Nowhere", "impl m1::Nowhere"));
    assert!(e.is_ok() || e.unwrap_err().contains("multiply"));
}

#[test]
fn reexports_that_multiply_are_refused() {
    let items = many(20_000, |i| format!("pub fn f{i}() {{}}\n"));
    let e = soon("20,000 items in 9,000 modules", format!("mod all {{ {items} }}\n{}", many(9_000, |m| format!("pub mod m{m} {{ pub use crate::all::*; }}\n")))).unwrap_err();
    assert_eq!(e, "its modules, imports and re-exports multiply to more than rack follows");
    let long = "n".repeat(200);
    let e = soon("long names in a deep module", format!("{} {} {}", format!("mod {long} {{ ").repeat(60), many(3_000, |m| format!("mod m{m} {{}} ")), "}".repeat(60))).unwrap_err();
    assert_eq!(e, "the crate's modules and imports have too many names in all");
}

#[test]
fn what_nests_deeper_than_people_write_is_refused_and_ends_nothing() {
    let deep = 100_000;
    for (what, code, why) in [
        ("modules", "mod a { ".repeat(deep), "modules nest more than 64 deep"),
        ("imports", format!("use {}b", "a::{".repeat(deep)), "an import nests more than 64 deep"),
        ("import braces", format!("use {}b", "{".repeat(deep)), "an import nests more than 64 deep"),
        ("an import's path", format!("use {}b;", "a::".repeat(deep)), "an import has more than 64 names, or one of more than 256 characters"),
        ("foreign blocks", "extern \"C\" { ".repeat(deep), "blocks nest more than 64 deep"),
        ("a chain of imports", format!("use n0::n0 as a{deep}; {} impl a0 {{}}", many(deep, |n| format!("use a{} as a{n};", n + 1))), "its imports lead from one to the next for more than 64 steps"),
        ("a name", format!("pub fn {}() {{}}", "f".repeat(deep)), "a name has more than 256 characters"),
        ("modules side by side", "mod a {} ".repeat(20_000), "the crate has more than 10000 modules"),
        ("one name", "fn a() {} ".repeat(deep), "more than 64 items of one module are called a"),
    ] {
        assert_eq!(soon(what, code), Err(why.to_string()), "{what}");
    }
    assert_eq!(soon("brackets", format!("pub fn f(x: {}", "(".repeat(deep * 10))), Err("nothing closes this `(`".into()));
    assert_eq!(soon("modules that people write", format!("{} pub fn f() {{}} {} pub struct Here;", "mod a { ".repeat(60), "}".repeat(60))), Ok(vec!["Here".into()]));
}

#[test]
fn a_large_file_is_read_in_the_time_that_its_size_needs() {
    let n = 60_000;
    assert_eq!(soon("a line for each item", many(n, |i| format!("/// Said.\npub fn f{i}() {{}}\n"))).map(|n| n.len()), Ok(n));
    assert_eq!(soon("one line for all", many(n, |i| format!("pub fn f{i}(x: T{i}) {{}} "))).map(|n| n.len()), Ok(n));
    assert_eq!(soon("one type's impls", format!("pub struct A; {}", many(n, |i| format!("impl T{i} for A {{}} ")))), Ok(vec!["A".into()]));
    assert_eq!(soon("parameters in scope", format!("pub trait A<{}> {{ {} }}", many(n, |i| format!("T{i}, ")), many(n, |i| format!("fn f{i}(); ")))), Ok(vec!["A".into()]));
}

/// A string that nothing closes, each quote in it escaped for the one before, is no search to the end from each.
#[test]
fn quotes_that_nothing_closes_are_read_soon() {
    for (what, code) in [("strings", "\"\\".repeat(1 << 20)), ("characters", "'\\".repeat(1 << 20)), ("raw strings", "r#\"".repeat(1 << 20)), ("comments", "/*".repeat(1 << 20)), ("proofs", "ghost x = { «{- \"\\\n".repeat(1 << 17))] {
        cpu::within(SOON, what, || {
            assert_eq!(joined(lex(&code)), code);
            assert_eq!(joined(lex_antt(&code)), code);
            rack_source::shows_tests(code.as_bytes());
        });
    }
}

#[test]
fn a_name_of_the_specifications_is_found_where_it_is_defined_unless_two_define_it() {
    let found = spec_names(&files(&[("specs/A.antt", "pub mod B\nabbrev pub one : ℕ\npub two : ℕ\n  pub from A use x"), ("specs/B.antt", "abbrev pub two : ℕ"), ("proofs/P.antt", "pub three : ℕ")]));
    assert_eq!(found.iter().map(|(n, p)| (n.as_str(), p.file.as_str(), p.line)).collect::<Vec<_>>(), [("one", "specs/A.antt", 2)]);
}

/// A crate whose functions the compiler of toolchain 0.3.58 named in `rack check`'s errors: the name of each, by its place.
const NAMED: &[(&str, &str)] = &[
    (
        "src/lib.rt",
        "//! Names.
pub mod parts;
pub struct Pair<T> { pub left: T, pub right: T }
impl<T> Pair<T> {
    pub fn first(&self, n: u8) -> u8 ensures { result ≡ n } { n / 2 }
}
impl Pair<u8> { pub fn only(n: u8) -> u8 { n / 2 } }
impl<'a, T> Held<'a, T> { pub fn held(&self, n: u8) -> u8 { n / 2 } }
impl<'a> Held<'a, Pair<u8>> { pub fn deep(&self, n: u8) -> u8 { n / 2 } }
impl<T> Size<T> for Pair<T> { fn size(&self, n: u8) -> u8 { n / 2 } }
impl<T> Size<u8> for &T where T: Copy { fn size(&self, n: u8) -> u8 { n / 2 } }
impl Size<u8> for [u8; 3] { fn size(&self, n: u8) -> u8 { n / 2 } }
impl Size<u8> for (u8, u16) { fn size(&self, n: u8) -> u8 { n / 2 } }
pub fn uses(n: u8) -> u8 { n / 2 }
make!(made);
impl P { pub fn one(n: u8) -> u8 { n / 2 } }
impl /* the same */ P { pub fn two(n: u8) -> u8 { n / 2 } }
impl P { pub fn three(n: u8) -> u8 { n / 2 } }
pub trait T { fn dflt(n: u8) -> u8 { n / 2 } }
pub fn r#type(n: u8) -> u8 { n / 2 }
#[cfg(test)]
mod tests {
    fn helper(n: u8) -> u8 { n / 2 }
}
",
    ),
    ("src/parts.rt", "pub fn uses(n: u8) -> u8 { n / 2 }\nimpl T for super::P { fn dflt(n: u8) -> u8 { n / 3 } }\npub mod deep { pub fn low_er(n: u8) -> u8 { n / 2 } }\n"),
];

#[test]
fn functions_have_the_compilers_names() {
    let files = files(NAMED);
    let functions = |tests| read_functions(Source { name: "x", files: &files, program: false, tests }).unwrap();
    let all = functions(true);
    let names: Vec<(&str, usize, Option<&str>)> = all.iter().map(|f| (f.file.as_str(), f.line, f.name.as_deref())).collect();
    let (lib, parts) = ("src/lib.rt", "src/parts.rt");
    assert_eq!(
        names,
        [
            (lib, 5, Some("impl-Pair-T-first")),
            (lib, 7, Some("impl-Pair-u8-only")),
            (lib, 8, Some("impl-Held-a-T-held")),
            (lib, 9, Some("impl-Held-a-Pair-u8-deep")),
            (lib, 10, Some("impl-Size-T-for-Pair-T-size")),
            (lib, 11, Some("impl-Size-u8-for-T-size")),
            (lib, 12, Some("impl-Size-u8-for-u8-3-size")),
            (lib, 13, Some("impl-Size-u8-for-u8-u16-size")),
            (lib, 14, Some("uses")),
            // What a macro writes, the compiler alone knows.
            (lib, 15, None),
            (lib, 16, Some("impl-P-one")),
            (lib, 17, Some("impl-P-2-two")),
            (lib, 18, Some("impl-P-3-three")),
            (lib, 19, Some("T-dflt")),
            (lib, 20, Some("r#type")),
            (lib, 23, Some("tests-helper")),
            (parts, 1, Some("parts-uses-item-1")),
            (parts, 2, Some("parts-impl-T-for-super-P-dflt")),
            (parts, 3, Some("parts-deep-low_er")),
        ]
    );
    assert!(functions(false).iter().all(|f| f.shown != "helper"));
}

#[test]
fn a_function_has_its_lines_and_no_name_that_is_not_settled() {
    let text = "/// What it does.\n#[total]\npub fn f(n: u8) -> u8\n    ensures { result ≡ n }\n{\n    n\n}\n#[cfg(a)]\nfn g() {}\n#[cfg(b)]\nfn g() {\n}\nstruct S;\n#[cfg(a)]\nimpl S { fn a() {} }\nimpl S { fn b() {} }\nfn s() {} struct s;\n";
    let files = files(&[("src/lib.rt", text)]);
    let all = read_functions(Source { name: "x", files: &files, program: false, tests: true }).unwrap();
    let seen: Vec<_> = all.iter().map(|f| (f.id.as_str(), f.name.as_deref(), f.line, f.lines.first, f.lines.last)).collect();
    assert_eq!(
        seen,
        [
            ("f", Some("f"), 3, 1, 7),
            ("g", None, 9, 8, 9),
            ("g 2", None, 11, 10, 12),
            ("impl-S-a", None, 15, 15, 15),
            ("impl-S-2-b", None, 16, 16, 16),
            ("s", None, 17, 17, 17),
        ]
    );
}

#[test]
fn each_function_is_kept_apart_on_its_own_line() {
    let written = r#"//! A program.
#![dialect(Rust)]

macro_rules! make { ($n:ident) => { fn $n() {} } }
make!(written);

/// Its documentation.
#[total]
pub(crate) const fn first(f: fn(u8) -> u8) -> u8 { f(1) }
#[inline] fn asked() {}
#[cfg_attr(test, inline(always))]
fn sometimes() {}
trait Area { fn area(&self) -> u8; fn twice(&self) -> u8 { fn inner() {} 2 } }
impl<T: Copy> Area for Vec<T> {
    fn area(&self) -> u8 { 1 }
}
extern "C" { fn foreign(); }
mod inside { pub unsafe fn deep<T>(it: T) -> T where T: Copy { it } }
fn main() { let s = "fn quoted() {}"; }
"#;
    let marked = r#"//! A program.
#![dialect(Rust)]

macro_rules! make { ($n:ident) => { fn $n() {} } }
make!(written);

/// Its documentation.
#[total]
#[inline(never)] pub(crate) const fn first(f: fn(u8) -> u8) -> u8 { f(1) }
#[inline] fn asked() {}
#[cfg_attr(test, inline(always))]
fn sometimes() {}
trait Area { fn area(&self) -> u8; #[inline(never)] fn twice(&self) -> u8 { fn inner() {} 2 } }
impl<T: Copy> Area for Vec<T> {
    #[inline(never)] fn area(&self) -> u8 { 1 }
}
extern "C" { fn foreign(); }
mod inside { #[inline(never)] pub unsafe fn deep<T>(it: T) -> T where T: Copy { it } }
#[inline(never)] fn main() { let s = "fn quoted() {}"; }
"#;
    let all = files(&[("src/main.rt", written), ("src/other.rt", "fn unused() {}")]);
    let apart = keep_apart(Source { name: "x", files: &all, program: true, tests: true }).unwrap();
    assert_eq!(apart.files["src/main.rt"], marked);
    assert_eq!(apart.files["src/other.rt"], "fn unused() {}", "no module names it");
    assert_eq!((apart.marked, apart.calls), (5, 1));
}
