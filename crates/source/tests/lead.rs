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
            leads(&code);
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
    let pieces = ["(", "{", "use a::b; {", "vec!{", "assert!(", "a => ", "let x ", "(|x ", "for x ", "fn a< ", "fn a( ", "fn x ", "use a::b; ", "use a::*; ", "{} use a ", "{} use x ", "m!(x); ", "a::", "a::<"];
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
