//! What the name at a place leads to. Where the compiler has a say, it was asked: toolchain 0.3.58 took each of these with items of
//! different types, so that another item would not have compiled.

use std::collections::{BTreeMap, HashMap};
use std::rc::Rc;

use rack_source::{Known, Library, Named, World};

const CORE: &str = "pub mod prelude; pub mod option; pub mod mem; mod macros;";
const CORE_PRELUDE: &str = "pub use crate::option::Option::{self, None, Some}; pub use crate::mem::{drop, size_of}; pub use crate::assert;";
const STD: &str = "pub mod prelude; pub mod vec; mod macros; pub use core::mem;";
const STD_PRELUDE: &str = "pub use crate::vec::Vec; pub use crate::println; pub mod unconfined { pub use crate::assert; }";

fn known(name: &str, files: &[(&str, &str)]) -> Rc<Known> {
    let files = files.iter().map(|(f, t)| (f.to_string(), t.to_string())).collect::<BTreeMap<_, _>>();
    Rc::new(Known::read(name, files, false).unwrap())
}

/// A crate with the library and a can, `hexbite`; `gone` is a can whose source is not there.
fn world(files: &[(&str, &str)]) -> World {
    let core = known("core", &[
        ("src/lib.rt", CORE),
        ("src/prelude.rt", CORE_PRELUDE),
        ("src/option.rt", "/// One or none.\npub enum Option<T> { None, Some(T) }\nimpl<T> Option<T> { pub fn is_some(&self) -> bool { true } }"),
        ("src/mem.rt", "pub fn drop<T>(x: T) {}\npub fn size_of<T>() -> usize { 0 }"),
        ("src/macros.rt", "#[macro_export]\nmacro_rules! assert { ($c:expr) => { if $c {} }; }"),
    ]);
    let std = known("std", &[
        ("src/lib.rt", STD),
        ("src/prelude.rt", STD_PRELUDE),
        ("src/vec.rt", "macro_rules! writes_impls { ($t:ident) => { impl<T> Clone for $t<T> { fn clone(&self) {} } }; }\npub struct Vec<T> { items: T }\nimpl<T> Vec<T> { pub fn new() -> Vec<T> { loop {} } }\nwrites_impls!(Vec);"),
        ("src/macros.rt", "#[macro_export]\nmacro_rules! assert { ($c:expr) => { if $c {} }; }\n#[macro_export]\nmacro_rules! println { ($($t:tt)*) => {}; }"),
    ]);
    let can = known("hexbite", &[("src/lib.rt", "mod digits;\npub use digits::decode;\npub struct HexError;"), ("src/digits.rt", "/// Reads digits.\npub fn decode(text: &str) -> u8\n    requires { text }\n{ 0 }")]);
    let library = |std| Some(Library { core: 0, std });
    let uses = |all: &[(&str, Option<usize>)]| all.iter().map(|(n, k)| (n.to_string(), *k)).collect::<HashMap<_, _>>();
    let own = known("own", files);
    World::new(vec![
        (core, uses(&[]), library(None)),
        (std, uses(&[("core", Some(0))]), library(Some(1))),
        (can, uses(&[("std", Some(1)), ("core", Some(0))]), library(Some(1))),
        (own, uses(&[("std", Some(1)), ("core", Some(0)), ("hexbite", Some(2)), ("gone", None)]), library(Some(1))),
    ])
}

/// What the name after the `^` leads to, in a crate of these files.
fn named_in(files: &[(&str, &str)]) -> Option<Named> {
    let (file, byte) = files.iter().find_map(|(f, t)| Some((*f, t.find('^')?))).expect("a file has the mark");
    let bare: Vec<(&str, String)> = files.iter().map(|(f, t)| (*f, t.replace('^', ""))).collect();
    let w = world(&bare.iter().map(|(f, t)| (*f, t.as_str())).collect::<Vec<_>>());
    w.at(3, file, byte).map(|l| w.named(l))
}

fn leads(code: &str) -> String {
    named_in(&[("src/lib.rt", code)]).map_or("nothing".into(), |n| n.path.join("::"))
}

#[track_caller]
fn all(cases: &[(&str, &str)]) {
    let wrong: Vec<String> = cases.iter().filter_map(|(code, want)| Some(leads(code)).filter(|got| got != want).map(|got| format!("{code}\n  leads to {got}, not to {want}"))).collect();
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

#[test]
fn the_nearest_declaration_is_meant() {
    all(&[
        ("fn f() {} fn t() { ^f() }", "own::f"),
        ("fn ^f() {}", "own::f"),
        ("mod a { pub fn f() {} } use a::*; fn t() { ^f() }", "own::a::f"),
        // The module's own before a glob's, and a glob's before the prelude's.
        ("mod a { pub fn f() {} } use a::*; fn f() {} fn t() { ^f() }", "own::f"),
        ("mod a { pub fn drop() {} } use a::*; fn t() { ^drop() }", "own::a::drop"),
        ("fn t() { ^drop() }", "core::mem::drop"),
        // A glob brings only what it may see: from outside no private item, from inside a private import too.
        ("mod a { fn size_of() {} } use a::*; fn t() { ^size_of() }", "core::mem::size_of"),
        ("mod a { pub fn only() {} } mod h { use crate::a::only; mod k { use super::*; fn t() { ^only() } } }", "own::a::only"),
        ("mod a { pub fn f() {} } mod b { fn t() { ^f() } }", "nothing"),
        // Two globs with one name are refused by the compiler; two of one item are not.
        ("mod a { pub fn f() {} } mod b { pub fn f() {} } use a::*; use b::*; fn t() { ^f() }", "nothing"),
        ("mod a { pub fn f() {} } mod b { pub use crate::a::f; } use a::*; use b::*; fn t() { ^f() }", "own::a::f"),
        ("mod core { pub mod mem { pub fn size_of() {} } } fn t() { core::mem::^size_of() }", "own::core::mem::size_of"),
        ("mod core { pub mod mem { pub fn size_of() {} } } fn t() { ::core::mem::^size_of() }", "core::mem::size_of"),
    ]);
}

#[test]
fn a_function_declares_names_of_its_own() {
    all(&[
        ("mod a { pub fn f() {} } fn f() {} fn t() { use a::f; ^f() }", "own::a::f"),
        ("mod a { pub fn f() {} } fn f() {} fn t() { use a::*; ^f() }", "own::a::f"),
        ("mod a { pub fn f() {} } fn t() { inner(); use a::f as inner; ^inner() }", "own::a::f"),
        ("fn f() {} fn t() { return ^f(); fn f() {} }", "nothing"),
        ("fn f() {} fn t() { mod q {} use q::f; ^f() }", "nothing"),
        ("mod a { pub fn f() {} } fn t() { { use a::f; } ^f() }", "nothing"),
    ]);
}

#[test]
fn a_local_may_stand_for_a_function_and_for_nothing_else() {
    all(&[
        ("fn f() {} fn t(f: u8) { ^f }", "nothing"),
        ("fn f() {} fn t() { let f = 1; ^f }", "nothing"),
        ("fn f() {} fn t() { let (a, f) = x; ^f }", "nothing"),
        ("fn f() {} fn t() { for (i, f) in x { ^f } }", "nothing"),
        ("fn f() {} fn t() { g(|a, f| ^f) }", "nothing"),
        ("fn f() {} fn t() { match x { P { f } if f => ^f, _ => 1 } }", "nothing"),
        ("fn f() {} fn t() { if let Some(f) = x { ^f } }", "nothing"),
        ("fn f() {} fn t() { let a = f(); match a { 1 => ^f(), _ => 2 } }", "own::f"),
        // The compiler takes such a pattern for the constant or the variant.
        ("const LOW: u8 = 1; fn t() { match x { ^LOW => 1, _ => 2 } }", "own::LOW"),
        ("fn t() { match x { Some(a) => a, ^None => 2 } }", "core::option::Option::None"),
        // Methods, fields and what a pattern or a literal calls them.
        ("fn f() {} fn t() { x.^f() }", "nothing"),
        ("fn f() {} fn t() { x.^f }", "nothing"),
        ("fn f() {} fn t() { S { ^f: 1 } }", "nothing"),
        ("struct T; fn t<T>(x: ^T) {}", "nothing"),
        ("struct T; impl<T> S<T> { fn t(x: ^T) {} } struct S<T>(T);", "nothing"),
        ("struct T; fn t() { fn u<T>(x: ^T) {} }", "nothing"),
    ]);
}

#[test]
fn a_path_leads_through_types_and_crates() {
    all(&[
        ("enum E { Round, Flat } fn t() { E::^Flat }", "own::E::Flat"),
        ("mod a { pub enum E { Round } } use a::E::*; fn t() { ^Round }", "own::a::E::Round"),
        ("enum E { ^Round }", "own::E::Round"),
        ("struct T; impl T { fn new() {} } fn t() { T::^new() }", "own::T::new"),
        ("struct T; impl T { fn new() {} fn u() { Self::^new() } }", "own::T::new"),
        ("struct T; impl T { fn new() -> ^Self {} }", "own::T"),
        // Its own comes before a trait's; a trait's alone is not looked for.
        ("struct T; trait N { fn name(); } impl N for T { fn name() {} } impl T { fn name() {} } fn t() { T::^name() }", "own::T::name"),
        ("struct T; trait N { fn name(); } impl N for T { fn name() {} } fn t() { T::^name() }", "nothing"),
        ("trait N { fn name(); } fn t() { N::^name() }", "own::N::name"),
        ("struct T; type A = T; impl T { fn new() {} } fn t() { A::^new() }", "nothing"),
        ("fn t() { ^Vec::<u8>::new() }", "std::vec::Vec"),
        ("fn t() { Vec::<u8>::^new() }", "std::vec::Vec::new"),
        ("fn t() -> Option<^Vec<u8>> {}", "std::vec::Vec"),
        ("use hexbite::{HexError, ^decode};", "hexbite::digits::decode"),
        ("use hexbite::decode as read; fn t() { ^read() }", "hexbite::digits::decode"),
        ("fn t() { hexbite::^decode() }", "hexbite::digits::decode"),
        ("fn t() { ^hexbite::decode() }", "hexbite"),
        ("use ^std::mem;", "std"),
        ("fn t(x: ^u8) {}", "nothing"),
        ("fn t() { <T as N>::^f() } fn f() {}", "nothing"),
    ]);
    // The other file of a module, and the ways up.
    let there = named_in(&[("src/lib.rt", "mod a; fn f() {}"), ("src/a.rt", "mod b; use super::f; fn t() { ^f() }"), ("src/a/b.rt", "")]);
    assert_eq!(there.unwrap().path, ["own", "f"]);
    assert_eq!(named_in(&[("src/lib.rt", "mod ^a;"), ("src/a.rt", "//! What a is.")]).map(|n| (n.file, n.docs, n.at)), Some(("src/a.rt".into(), "What a is.".into(), 0..0)));
}

/// What cannot be known makes what is beyond it uncertain, and what is before it not.
#[test]
fn what_is_not_known_is_never_guessed_past() {
    all(&[
        // A can that is not there may have it.
        ("use gone::*; fn t() { ^drop() }", "nothing"),
        ("use gone::drop; fn t() { ^drop() }", "nothing"),
        // Nor is one that the crate does not even list.
        ("use unlisted::*; fn t() { ^drop() }", "nothing"),
        ("use unlisted::*; mod a { pub fn f() {} } use a::*; fn t() { ^f() }", "nothing"),
        ("use unlisted::drop; fn t() { ^drop() }", "nothing"),
        ("mod a { pub use super::b::*; } mod b { pub use super::a::*; pub fn f() {} } use a::*; fn t() { ^f() }", "own::b::f"),
        ("use gone::*; fn drop() {} fn t() { ^drop() }", "own::drop"),
        // Under a condition, it is told only where nothing else would be meant without it.
        ("#[cfg(x)] fn f() {} fn t() { ^f() }", "own::f"),
        ("#[cfg(x)] fn drop() {} fn t() { ^drop() }", "nothing"),
        ("mod a { pub fn drop() {} } #[cfg(x)] use a::drop; fn t() { ^drop() }", "nothing"),
        ("#[cfg(x)] fn f() {} #[cfg(not(x))] fn f() {} fn t() { ^f() }", "nothing"),
        // A macro may write what it is given a name of, or names itself.
        ("mod a { pub fn f() {} } use a::*; macro_rules! mk { ($n:ident) => { fn $n() {} }; } mk!(f); fn t() { ^f() }", "nothing"),
        ("mod a { pub fn f() {} } use a::*; macro_rules! mk { () => { fn f() {} }; } mk!(); fn t() { ^f() }", "nothing"),
        ("mod a { pub fn f() {} } use a::*; macro_rules! one { () => { fn f() {} }; } macro_rules! mk { () => { one!(); }; } mk!(); fn t() { ^f() }", "nothing"),
        ("mod a { pub fn f() {} } use a::*; macro_rules! mk { ($($i:item)*) => { $($i)* }; } mk!(fn f() {}); fn t() { ^f() }", "nothing"),
        ("mod a { pub fn f() {} } use a::*; unknown!(); fn t() { ^f() }", "nothing"),
        ("mod a { pub fn f() {} } use a::*; macro_rules! mk { ($n:ident) => { fn $n() {} }; } mk!(g); fn t() { ^f() }", "own::a::f"),
        ("macro_rules! mk { ($n:ident) => { fn $n() {} }; } fn f() {} fn t() { mk!(f); ^f() }", "nothing"),
        // What stands in a macro is its own to read, but for the library's that take code.
        ("fn f() {} macro_rules! m { ($e:expr) => {}; } fn t() { m!(^f()) }", "nothing"),
        ("fn f() {} fn t() { assert!(^f()) }", "own::f"),
        ("fn f() {} macro_rules! assert { ($e:ident) => {}; } fn t() { assert!(^f) }", "nothing"),
        ("macro_rules! m { () => { ^f() }; } fn f() {}", "nothing"),
        ("macro_rules! m { () => {}; } fn t() { ^m!() }", "own::m"),
        ("fn t() { ^println!() }", "std::println"),
        // The library has two, one of them for a crate that is not confined.
        ("fn t() { ^assert!(true) }", "nothing"),
        ("#[^total] fn t() {} fn total() {}", "nothing"),
        ("fn f() {} fn t() requires { ^f } {}", "nothing"),
    ]);
}

#[test]
fn a_file_that_does_not_read_whole_still_leads() {
    all(&[
        // The body that is being written, and what is before and after it.
        ("fn f() {}\nfn t() {\n    ^f();\n    if x {\n}\nfn g() {}\n", "own::f"),
        ("fn f() {}\nfn t() {\n    if x {\n}\nfn g() { ^f() }\n", "own::f"),
        ("fn t( {\n}\nfn g() { ^h() }\nfn h() {}\n", "own::h"),
        ("fn t() ->\nfn h() {}\nfn g() { ^h() }\n", "own::h"),
        ("mod m {\n    use super::*;\n    fn t() {\n        if x {\n    }\n    fn u() { ^f() }\n}\nfn f() {}\n", "own::f"),
        ("struct T;\nimpl T {\n    fn a() { if x { }\n    fn b() { Self::^c() }\n    fn c() {}\n}\n", "own::T::c"),
        ("fn f() {}\nstruct\n\nfn t() { ^f() }\n", "own::f"),
        // What is lost has the name, so it may be meant.
        ("mod a { pub fn drop() {} }\nuse a::drop\nfn t() { ^drop() }\n", "nothing"),
        ("fn drop( {\n}\nfn t() { ^drop() }\n", "nothing"),
        ("mod a { pub fn drop() {} }\nuse a::other\nfn t() { ^drop() }\n", "core::mem::drop"),
        ("fn t() ->\nfn drop() { }\nfn g() { ^drop() }\n", "own::drop"),
        ("mod gone_file;\nfn t() { gone_file::^f() }\nfn f() {}\n", "nothing"),
        ("enum E {\n    ^drop,\n    (\n}\n", "nothing"),
    ]);
}

#[test]
fn a_function_is_described_as_it_is_written() {
    let n = named_in(&[("src/lib.rt", "fn t() { hexbite::^decode() }")]).unwrap();
    assert_eq!((n.text.whole.as_str(), n.docs.as_str(), n.file.as_str(), n.line), ("pub fn decode(text: &str) -> u8\n    requires { text }", "Reads digits.", "src/digits.rt", 2));
    assert_eq!(n.at, 25..31);
    let n = named_in(&[("src/lib.rt", "pub struct S { pub a: u8, b: u8 }\n#[cfg(x)]\nimpl S { #[total] pub fn ^f() {} }")]).unwrap();
    assert_eq!((n.header.as_deref(), n.total, n.conditions), (Some("impl S"), true, vec!["#[cfg(x)]".to_string()]));
    let n = named_in(&[("src/lib.rt", "pub struct ^S { pub a: u8, b: u8 }")]).unwrap();
    assert_eq!((n.text.whole.as_str(), n.text.open.as_deref()), ("pub struct S { pub a: u8, b: u8 }", Some("pub struct S {\n    pub a: u8,\n    // private fields\n}")));
}

/// A stranger's crate may be made to be slow to follow.
#[test]
fn a_question_ends_soon() {
    let many = |n: usize, each: &dyn Fn(usize) -> String| (0..n).map(each).collect::<String>();
    let chain = many(5000, &|n| format!("pub mod m{n} {{ pub use super::m{}::x; }}\n", n + 1));
    let web = many(40, &|n| format!("pub mod m{n} {{ {} }}\n", many(40, &|o| format!("pub use super::m{o}::*; "))));
    let macros = many(300, &|n| format!("macro_rules! r{n} {{ () => {{ r{}!(); r{}!(); r{}!(); }}; }}\n", (n + 1) % 300, (n + 7) % 300, (n + 31) % 300));
    for code in [format!("{chain}fn t() {{ m0::^x() }}"), format!("{web}use m0::*;\nfn t() {{ ^x() }}"), format!("{macros}r0!();\nfn t() {{ ^x() }}")] {
        let start = std::time::Instant::now();
        assert_eq!(leads(&code), "nothing");
        assert!(start.elapsed() < std::time::Duration::from_secs(10), "it took {:?}", start.elapsed());
    }
}
