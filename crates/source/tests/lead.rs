//! What the name at a place leads to. Where the compiler has a say, it was asked: toolchain 0.3.58 took each of these with items of
//! different types, so that another item would not have compiled.

use std::collections::{BTreeMap, HashMap};
use std::rc::Rc;

use rack_source::{Known, Library, Named, Stand, What, World};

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

/// No value is named where a type stands, so none of the type's name can be meant there.
#[test]
fn a_type_leads_to_its_declaration_wherever_it_stands() {
    let places = [
        "fn t(x: ^Tooth) {}",
        "fn t(x: &^Tooth) {}",
        "fn t(x: &mut ^Tooth) {}",
        "fn t<'a>(x: &'a ^Tooth) {}",
        "fn t<'a>(x: &'a mut ^Tooth) {}",
        "fn t(x: *mut ^Tooth) {}",
        "fn t(x: Of<^Tooth>) {}",
        "fn t(x: Of<&mut ^Tooth>) {}",
        "fn t(x: Two<u8, ^Tooth>, y: u8) {}",
        "fn t(x: Of<Of<u8>>, y: ^Tooth) {}",
        "fn t(x: Two<Of<u8>, ^Tooth>, y: u8) {}",
        "fn t(x: [^Tooth; 2]) {}",
        "fn t(x: &[^Tooth]) {}",
        "fn t(x: (u8, ^Tooth)) {}",
        "fn t((x, y): (u8, ^Tooth)) {}",
        "fn t(x: fn(^Tooth) -> u8) {}",
        "fn t<F: Fn(^Tooth) -> u8>(x: F) {}",
        "fn t<F: Fn(u8) -> u8>(x: F, y: &^Tooth) {}",
        "fn t(x: fn(a: u8, b: ^Tooth) -> u8, y: u8) {}",
        "fn t(x: impl Fn(^Tooth) -> u8, y: u8) {}",
        "fn t(x: &dyn for<'a> Fn(&'a ^Tooth) -> u8) {}",
        "fn t(x: u8) -> ^Tooth {}",
        "fn t(x: u8) -> &mut ^Tooth {}",
        "fn t(x: Tooth) -> Of<^Tooth> {}",
        "fn t(x: &mut Tooth) { let y: &mut ^Tooth = x; }",
        "fn t(x: &Tooth) { let y: ^Tooth = x; }",
        "fn t() { let y: Of<^Tooth> = x; }",
        "fn t() { let (x, y): (u8, ^Tooth) = z; }",
        "fn t() { g(|x: ^Tooth| x) }",
        "fn t() { g(|a, x: &mut ^Tooth, y| x) }",
        "fn t() { g(|a: Two<u8, ^Tooth>, y| x) }",
        "fn t(x: &Tooth) { ^Tooth { n: 1 }; }",
        "struct S { x: ^Tooth }",
        "struct S { x: &'static mut ^Tooth }",
        "struct S { x: Of<^Tooth>, y: Tooth }",
        "struct S(u8, ^Tooth);",
        "enum E { A { x: &mut ^Tooth }, B(Tooth) }",
        "trait N { fn t(&self, x: &^Tooth) -> u8; }",
        "trait N {} impl N for ^Tooth {}",
        "trait N {} impl N for Of<^Tooth> {}",
        "impl Tooth { fn t(&self, x: &^Tooth) {} }",
        "impl Tooth { fn t(&mut self, x: &mut ^Tooth) -> u8 { 0 } }",
        "fn t(x: &mut ^Tooth) {\n    if x {\n}\nfn u() {}\n",
    ];
    let whole: Vec<String> = places.iter().map(|p| format!("struct Of<T>(T); struct Two<T, U>(T, U); struct Tooth {{ n: u8 }}\n{p}")).collect();
    all(&whole.iter().map(|c| (c.as_str(), "own::Tooth")).collect::<Vec<_>>());
}

/// What stands beside a type may still name a value.
#[test]
fn a_local_beside_a_type_still_hides_a_function() {
    all(&[
        ("fn f() {} fn t(a: Two<u8, u8>, f: u8) { ^f }", "nothing"),
        ("fn f() {} fn t(a: Of<Of<u8>>, f: u8) { ^f }", "nothing"),
        ("fn f() {} fn t((a, f): (u8, u8)) { ^f }", "nothing"),
        ("fn f() {} fn t(P { a: f }: P) { ^f }", "nothing"),
        ("fn f() {} fn t(P { f }: P) { ^f }", "nothing"),
        ("fn f() {} fn t(&mut f: &mut u8) { ^f }", "nothing"),
        ("fn f() {} fn t(mut f: u8) { ^f }", "nothing"),
        ("fn f() {} fn t<F: Fn(u8) -> Of<u8>>((a, f): (F, u8)) { ^f }", "nothing"),
        ("fn f() {} fn t() { let &mut f = x; ^f }", "nothing"),
        ("fn f() {} fn t() { match x { &mut f => ^f } }", "nothing"),
        ("fn f() {} fn t() { let P { ref mut f } = x; ^f }", "nothing"),
        ("fn f() {} fn t() { g(|a: Two<u8, u8>, f| ^f) }", "nothing"),
        ("fn f() {} fn t() { g(|a: fn(u8) -> u8, f| ^f) }", "nothing"),
        ("fn f() {} fn t() { g(|(a, f): (u8, u8)| ^f) }", "nothing"),
        ("fn f() {} fn t() { for &mut f in x { ^f } }", "nothing"),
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
        stand_in(&[("src/lib.rt", &code.replace("^x()", "^"))]);
        assert!(start.elapsed() < std::time::Duration::from_secs(10), "it took {:?}", start.elapsed());
    }
}

/// Asks for the name in each text, made by repeating a piece, and fails for those that take long. The time that a stranger's file of its size may need
/// has room for a build without optimizations on a busy computer; where a piece makes every other be read again it is minutes.
#[track_caller]
fn all_end_soon(shapes: &[(&str, &str, &str)]) {
    const SIZE: usize = 1 << 19;
    let mut slow = Vec::new();
    for (before, piece, after) in shapes {
        // `N#` is another number in each, and what is after a `…` closes what is before it.
        let code = match (piece.split_once("N#"), piece.split_once('…')) {
            (_, Some((one, two))) => format!("{before}{}{}{after}", one.repeat(SIZE / piece.len()), two.repeat(SIZE / piece.len())),
            (None, _) => format!("{before}{}{after}", piece.repeat(SIZE / piece.len())),
            (Some((one, two)), _) => format!("{before}{}{after}", (0..SIZE / piece.len()).map(|n| format!("{one}{n}{}", two.replace("N#", &n.to_string()))).collect::<String>()),
        };
        let (send, ended) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            // Read once, as an editor has it: what the name leads to, and what else could stand there.
            let byte = code.find('^').expect("it has the mark");
            let w = world(&[("src/lib.rt", &code.replace('^', ""))]);
            w.at(3, "src/lib.rt", byte);
            w.names_at(3, "src/lib.rt", byte, false);
            let _ = send.send(());
        });
        if ended.recv_timeout(std::time::Duration::from_secs(8)).is_err() {
            slow.push(format!("{before}{piece}…{after}"));
        }
    }
    assert!(slow.is_empty(), "these take too long, or panic:\n{}", slow.join("\n"));
}

#[test]
fn items_that_do_not_end_are_read_soon() {
    let after = "fn t() { ^x() }";
    let pieces = ["fn a(\n", "fn a<\n", "fn a() ->\n", "mod a {\n", "impl a {\n", "impl a\n", "const a: u8 =\n", "extern \"C\" {\n", "#[a\n", "#[a]\n", "struct a(\n", "use a::{\n", "enum a { b,\n"];
    all_end_soon(&pieces.map(|p| ("", p, after)));
    all_end_soon(&[("impl a {\n", "  fn a(\n", "  fn t() { ^x() }\n}")]);
}

#[test]
fn code_that_repeats_is_read_soon() {
    let pieces = ["(", "{", "use a::b; {", "vec!{", "assert!(", "a => ", "let x ", "(|x ", "for x ", "fn a< ", "fn a( ", "fn x ", "use a::b; ", "use a::*; ", "|x: a, ", "(|x: a< ", "fn a(x: ", "fn a<b: c(", "fn a<b>(x: c<", "{} use a ", "{} use x ", "m!(x); ", "a::", "a::<"];
    all_end_soon(&pieces.map(|p| ("fn t() { ", p, "^x() }")));
    all_end_soon(&[("fn t() { match a { ", "a => ", "^x } }"), ("fn t() { ", "(…)", " ^x() }"), ("fn t() { ", "{…}", " ^x() }"), ("fn t() { ", "vec!{…}", " ^x() }")]);
}

#[test]
fn macros_that_repeat_are_read_soon() {
    let after = " }; } m!(); use b::*; mod b { pub fn x() {} } fn t() { ^x() }";
    all_end_soon(&["fn ", "impl ", "use ", "a!(…)", "m!(); ", "a::"].map(|p| ("macro_rules! m { () => { ", p, after)));
    all_end_soon(&[("", "macro_rules! mN# { () => { macro_rules! n } } mN#!(wN#); ", " fn t() { ^y!() }"), ("struct T; ", "impl T { fn x() {} } ", " fn t() { T::^x() }"), ("", "use a::*; ", " mod a {} fn t() { ^x() }")]);
}

/// A block that does not read whole leaves nothing twice.
#[test]
fn a_block_of_foreign_functions_reads_what_it_can() {
    all(&[
        ("extern \"C\" {\n    fn f();\n    fn g(\n}\nfn t() { ^f() }\n", "own::f"),
        ("extern \"C\" {\n    fn f();\n    fn drop(\n}\nfn t() { ^drop() }\n", "nothing"),
        ("extern \"C\" {\nextern \"C\" {\nfn f();\n}\nfn t() { ^f() }\n", "own::f"),
    ]);
}

/// The path that the compiler has for an item leads to it, or to nothing where the source does not settle which one it is.
#[test]
fn a_path_of_the_compiler_leads_to_its_item() {
    let code = "pub mod inner { pub struct In; impl In { pub fn new() {} } }
pub struct Of<T> { pub(crate) first: T, r#type: u8 }
pub struct Pair(u8, u8);
pub enum Kind { One { first: u8, second: Of<u8> }, Two(u8) }
pub trait Shape { fn area(&self) -> u8; }
impl Shape for Pair { fn area(&self) -> u8 { 0 } }
impl Pair { pub fn left(&self) {} }
impl Pair { pub fn right(&self) {} }
impl Kind { pub fn a(&self) {} }
#[cfg(test)]
impl Kind { pub fn b(&self) {} }
macro_rules! chew { () => {}; }
#[cfg(test)]
fn twice() {}
#[cfg(not(test))]
fn twice() {}";
    let w = world(&[("src/lib.rt", code)]);
    let by = |path: &[&str]| w.by_path(3, &path.iter().map(|p| p.to_string()).collect::<Vec<_>>());
    let line = |path: &[&str]| by(path).map(|l| w.named(l).line);
    let cases: [(&[&str], Option<usize>); 15] = [
        (&["inner", "In"], Some(1)),
        (&["inner", "impl-In", "new"], Some(1)),
        (&["Of"], Some(2)),
        (&["Shape", "area"], Some(5)),
        (&["impl-Shape-for-Pair", "area"], Some(6)),
        (&["impl-Pair", "left"], Some(7)),
        (&["impl-Pair-2", "right"], Some(8)),
        (&["impl-Pair", "right"], None),
        (&["impl-Pair-3", "right"], None),
        (&["impl-Kind", "a"], None),
        (&["impl-Kind-2", "b"], None),
        (&["chew"], None),
        (&["twice"], None),
        (&["gone"], None),
        (&["Of", "first", "more"], None),
    ];
    for (path, want) in cases {
        assert_eq!(line(path), want, "{path:?}");
    }
    let field = |of, name: &str| w.field(of, name).map(|at| (code[..at.start].matches('\n').count() + 1, &code[at]));
    let (of, kind) = (by(&["Of"]).unwrap(), by(&["Kind"]).unwrap());
    let one = w.variant_of(kind, "One").unwrap();
    assert_eq!((field(of, "first"), field(of, "T"), field(of, "gone")), (Some((2, "first")), None, None));
    assert_eq!((field(one, "second"), field(kind, "first")), (Some((4, "second")), None));
    assert_eq!((field(w.variant_of(kind, "Two").unwrap(), "0"), field(by(&["Pair"]).unwrap(), "0")), (None, None));
    assert!(w.variant_of(kind, "Three").is_none());
}

/// What the source offers at the `^`, in a crate of these files.
fn stand_in(files: &[(&str, &str)]) -> Option<Stand> {
    let (file, byte) = files.iter().find_map(|(f, t)| Some((*f, t.find('^')?))).expect("a file has the mark");
    let bare: Vec<(&str, String)> = files.iter().map(|(f, t)| (*f, t.replace('^', ""))).collect();
    world(&bare.iter().map(|(f, t)| (*f, t.as_str())).collect::<Vec<_>>()).names_at(3, file, byte, false)
}

/// Each code with names that have to be offered at its `^`, and some that must not be, after a `-`. A macro's name has a `!`.
#[track_caller]
fn offers(cases: &[(&str, &str)]) {
    let mut wrong = Vec::new();
    for (code, want) in cases {
        let names: Vec<String> = stand_in(&[("src/lib.rt", code)]).map(|s| s.names).unwrap_or_default().into_iter().map(|n| if n.what == What::Macro { n.name + "!" } else { n.name }).collect();
        for w in want.split(' ').filter(|w| !w.is_empty()) {
            let (w, there) = w.strip_prefix('-').map_or((w, true), |w| (w, false));
            let found = if w == "*" { !names.is_empty() } else { names.iter().any(|n| n == w) };
            if found != there {
                wrong.push(format!("{code}\n  {} {w} among {names:?}", if there { "has no" } else { "has" }));
            }
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

/// The library has `assert!` twice, and a crate sees one of them.
#[test]
fn macros_are_offered_where_one_is_surely_there() {
    offers(&[
        ("fn t() { ^ }", "assert! println!"),
        ("fn t() { asse^ }", "assert! -println!"),
        ("fn t() { asse^!(true) }", "assert! -t"),
        ("fn t(x: ^) {}", "-assert! -println!"),
        ("fn t() { assert!(^) }", "assert! t"),
        // The compiler takes a macro before its rules and after, in its module and in those inside.
        ("fn t() { ^ } macro_rules! chew { () => {}; }", "chew!"),
        ("macro_rules! chew { () => {}; } mod a { mod b { fn t() { ^ } } }", "chew!"),
        ("mod a { macro_rules! chew { () => {}; } } fn t() { ^ }", "-chew!"),
        ("mod a { macro_rules! chew { () => {}; } } mod b { fn t() { ^ } }", "-chew!"),
        ("mod a { #[macro_export] macro_rules! chew { () => {}; } } fn t() { ^ }", "chew!"),
        ("mod a { #[macro_export] macro_rules! chew { () => {}; } } mod b { fn t() { ^ } }", "-chew!"),
        ("mod a { #[macro_export] macro_rules! chew { () => {}; } fn t() { ^ } }", "chew!"),
        ("#[cfg(x)] macro_rules! chew { () => {}; } fn t() { ^ }", "-chew!"),
        ("fn t() { ^ macro_rules! chew { () => {}; } }", "-chew!"),
        // By a path there is only an exported one.
        ("macro_rules! chew { () => {}; } mod a { fn t() { crate::^ } }", "-chew! a -t"),
        ("mod a { #[macro_export] macro_rules! chew { () => {}; } } mod b { fn t() { crate::^ } }", "chew!"),
        // A derive is called by no `!`.
        ("macro_rules! Show { derive() ($i:item) => {}; } fn t() { ^ }", "-Show!"),
    ]);
}

#[test]
fn a_place_is_offered_what_it_takes() {
    let all = "struct Tooth { n: u8 } struct Unit; enum Bite { Soft } trait Chew {} fn f() {} const N: u8 = 1; static S: u8 = 1; mod deep {} ";
    let cases = [
        ("fn t(x: ^) {}", "Tooth Bite deep Vec Option u8 str -Chew -f -N -S -t"),
        ("fn t(x: &mut ^) {}", "Tooth -f"),
        ("fn t(x: Vec<^>) {}", "Tooth -f"),
        ("fn t(x: (u8, ^)) {}", "Tooth -f"),
        ("fn t(^) {}", "-*"),
        ("fn t(x: u8, ^) {}", "-*"),
        ("fn t<^>() {}", "-*"),
        ("fn ^() {}", "-*"),
        ("fn t<T: ^>() {}", "Chew deep -Tooth -f -u8"),
        ("fn t<T>() where T: ^ {}", "Chew -Tooth"),
        ("fn t(x: impl ^) {}", "Chew -Tooth"),
        ("fn t() { f(|x: ^| 1) }", "Tooth -f"),
        ("fn t() { f(|x: &mut ^| 1) }", "Tooth -f"),
        ("fn t() { f(|a, x: Vec<^>| 1) }", "Tooth -f"),
        ("fn t() { f(|x: u8, ^| 1) }", "-f -S"),
        ("fn t(x: &dyn ^) {}", "Chew -Tooth"),
        ("fn t() -> ^ {}", "Tooth -f -Chew"),
        ("struct A { x: ^ }", "Tooth -f"),
        ("struct A { ^ }", "-*"),
        ("struct A(^);", "Tooth -f"),
        ("struct A(pub ^);", "Tooth -f"),
        ("enum A { B(^) }", "Tooth -f"),
        ("enum A { ^ }", "-*"),
        ("type A = ^;", "Tooth -f"),
        ("const A: ^ = 1;", "Tooth -f"),
        ("const A: u8 = ^;", "N S Tooth -f"),
        ("impl ^ {}", "Tooth Chew -f"),
        ("impl<T> ^ {}", "Tooth Chew -f"),
        ("impl Chew for ^ {}", "Tooth -Chew -f"),
        ("impl Tooth { ^ }", "-*"),
        ("impl Tooth { fn u(&self) -> ^ {} }", "Tooth -f"),
        ("fn t() { ^ }", "f N S Tooth Unit Bite deep Vec Some drop core hexbite -unconfined"),
        ("fn t() { let x: ^ = 1; }", "Tooth -f"),
        ("fn t() { let x = ^; }", "f N Tooth"),
        ("fn t() { let x = Vec::<^>::new(); }", "Tooth -f"),
        ("fn t() { let ^ = 1; }", "N Bite -f -S"),
        ("fn t(x: u8) { match x { ^ => 1 } }", "N Bite -f -S"),
        ("fn t(x: u8) { x as ^ }", "Tooth -f"),
        ("fn t(x: u8) { x ^ }", "-*"),
        ("fn t(x: u8) { x.^ }", "-*"),
        ("fn t() { Tooth { ^ } }", "-*"),
        ("fn t() { // ^\n }", "-*"),
        ("fn t() { \"^\" }", "-*"),
        ("fn t() requires { ^ } {}", "-*"),
        ("#[derive(^)] struct A;", "-*"),
        ("fn t() { let a = 1^; }", "-*"),
        ("macro_rules! m { () => { ^ }; }", "-*"),
        ("macro_rules! m { ($e:expr) => {}; } fn t() { m!(^) }", "-*"),
        ("^", "-*"),
    ];
    let whole: Vec<(String, &str)> = cases.iter().map(|(c, w)| (format!("{all}{c}"), *w)).collect();
    offers(&whole.iter().map(|(c, w)| (c.as_str(), *w)).collect::<Vec<_>>());
}

#[test]
fn only_what_is_seen_from_there_is_offered() {
    offers(&[
        ("mod a { fn p() {} pub fn q() {} pub(crate) fn r() {} } fn t() { a::^ }", "q r -p"),
        ("mod a { pub mod c { pub(super) fn p() {} pub fn q() {} } } fn t() { a::c::^ }", "q -p"),
        ("mod a { fn p() {} mod b { fn t() { super::^ } } }", "p"),
        ("mod a { pub struct T; impl T { fn p() {} pub fn new() {} } } fn t() { a::T::^ }", "new -p"),
        ("fn t() { hexbite::^ }", "decode HexError -digits"),
        ("fn t() { Option::^ }", "Some None -is_none"),
        ("enum E { Round, Flat } fn t() { E::^ }", "Round Flat"),
        ("struct T; impl T { fn new() {} fn u() { Self::^ } }", "new u"),
        ("trait N { fn name(); } fn t() { N::^ }", "name"),
        ("struct T; type A = T; impl T { fn new() {} } fn t() { A::^ }", "-*"),
        // A generic parameter, a parameter and a local hide what has their name.
        ("struct T; fn t<T>(x: ^) {}", "-T Vec"),
        ("fn f() {} fn t(f: u8) { ^ }", "-f t"),
        ("fn f() {} fn t() { let f = 1; ^ }", "-f t"),
        // What may be another, or is not there under every condition, is left out.
        ("#[cfg(x)] fn f() {} fn t() { ^ }", "-f t"),
        ("mod a { pub fn f() {} } use a::*; macro_rules! mk { ($n:ident) => { fn $n() {} }; } mk!(f); fn t() { ^ }", "-f t"),
        ("use gone::thing; fn t() { ^ }", "-thing t"),
        // The compiler wants a block for the one, and only its like in a constant.
        ("unsafe fn f() {} fn g() {} fn t() { ^ }", "-f g"),
        ("const fn f() -> u8 { 1 } fn g() -> u8 { 1 } const C: u8 = ^;", "f -g"),
    ]);
}

#[test]
fn an_import_is_offered_what_it_can_bring() {
    offers(&[
        ("use hexbite::^;", "decode HexError -digits"),
        ("use hexbite::{decode, ^};", "HexError -decode"),
        ("use hexbite::deco^;", "decode -HexError"),
        ("use hexbite::deco^de;", "decode"),
        ("mod a { fn p() {} pub fn q() {} } use a::^;", "q -p"),
        ("enum E { Round } impl E { pub fn turn() {} } use E::^;", "Round -turn"),
        ("struct S; impl S { pub fn n() {} } use S::^;", "-*"),
        ("macro_rules! chew { () => {}; } mod a { use crate::^; }", "-chew!"),
        ("use ^;", "core std hexbite"),
        ("pub use std::^;", "vec println!"),
        ("fn t() { use hexbite::^; }", "decode"),
    ]);
}

/// While one types, the text seldom reads: the rest of the crate is offered all the same.
#[test]
fn a_text_with_an_error_is_offered_names_too() {
    offers(&[
        ("fn f() {}\nfn t() { let x = ( ; }\nfn u() { ^ }", "f u"),
        ("fn f() {}\nfn t() { ^\n\nfn u() {}", "f"),
        ("struct T;\nfn f(x: ^\n\nfn g() {}", "T Vec -g"),
        ("fn f() { let x = Vec::^\n\nfn g() {}", "new"),
        ("mod a { pub fn f() {} }\nuse a::*;\nmk!(f\nfn t() { ^ }", "-f t"),
        ("mod a { pub fn q() {} }\nuse a::^\n\nfn g() {}", "q"),
    ]);
    let s = stand_in(&[("src/lib.rt", "struct Tooth; fn t(x: Too^th) {}")]).unwrap();
    assert_eq!((s.word, s.names.iter().map(|n| n.name.as_str()).collect::<Vec<_>>()), (22..27, vec!["Tooth"]));
}

/// Many names, each of which might cost a look at all the others.
#[test]
fn a_list_of_many_names_ends_soon() {
    let many = |each: &dyn Fn(usize) -> String| (0..20_000).map(each).collect::<String>();
    all_end_soon(&[
        ("", "fn fN#() {} ", "fn t() { ^x() }"),
        ("", "use a::bN#; ", "fn t() { ^x() }"),
        ("fn t() { ", "use a::bN#; ", "^x() }"),
        ("fn t() { ", "let aN# = 1; ", "^x() }"),
        ("struct T; ", "impl T { fn mN#() {} } ", "fn t() { T::^x() }"),
        ("struct T; impl T { ", "fn mN#() {} ", "} fn t() { T::^x() }"),
    ]);
    let code = format!("{}{} fn t({}) {{ ^ }}", many(&|n| format!("fn f{n}() {{}} ")), many(&|n| format!("struct S{n}; ")), many(&|n| format!("f{n}: S{n}, ")));
    let start = std::time::Instant::now();
    stand_in(&[("src/lib.rt", &code)]);
    assert!(start.elapsed() < std::time::Duration::from_secs(10), "it took {:?}", start.elapsed());
}
