//! What a crate's source says is proved of it, and what the source alone does not settle.

use std::collections::BTreeMap;

use rack_source::{Allowance, Held, HeldFunction, Source, read_allowances, read_held};

mod cpu;

fn held(of: &[(&str, &str)]) -> Held {
    let files: BTreeMap<String, String> = of.iter().map(|(p, t)| (p.to_string(), t.to_string())).collect();
    read_held(Source { name: "x", files: &files, program: false, tests: false }).unwrap()
}

fn root(text: &str) -> Held {
    held(&[("src/lib.rt", text)])
}

fn function<'a>(h: &'a Held, name: &str) -> &'a HeldFunction {
    h.functions.iter().find(|f| f.name == name).unwrap_or_else(|| panic!("no {name} in {:?}", h.functions.iter().map(|f| &f.name).collect::<Vec<_>>()))
}

fn why(h: &Held) -> Vec<(usize, &str)> {
    h.unsettled.iter().map(|u| (u.place.line, u.why.as_str())).collect()
}

#[test]
fn a_function_is_total_by_a_mark_that_holds_for_it() {
    let of = |crate_mark: &str, marks: &str, clause: &str| function(&root(&format!("{crate_mark}\n{marks}\npub fn f(n: u8) -> u8 {clause} {{ n }}")), "f").total;
    assert!(of("#![total]", "", "") && of("", "#[total]", "") && of("#![total]", "", "ensures { result ≡ n }"));
    assert!(!of("", "", "") && !of("#![total]", "#[partial]", "") && !of("#![total(derives)]", "", ""));
    // A clause of its own takes the place of the crate's mark, and a parameter of that name does not.
    assert!(!of("#![total]", "", "total_if { n ≡ 0 }") && !of("#![total]", "", "panics_only_if { n ≡ 0 }"));
    assert!(function(&root("#![total]\npub fn f(spec: u8) -> u8 { spec }"), "f").total);
}

#[test]
fn a_function_has_the_path_that_users_have_for_it() {
    let h = held(&[
        ("src/lib.rt", "#![total]\nmod jar;\npub mod open;\npub use jar::Jar;\nfn own() {}"),
        ("src/jar.rt", "pub struct Jar { n: u8, ghost small: { n < 9 } }\nimpl Jar {\n    pub fn load(&self) ensures { ⊤ } {}\n    fn put(&self) {}\n}\nimpl Show for Jar { fn show(&self) requires { ⊤ } {} }\npub struct Lost;\nimpl Lost { pub fn lost() {} }\ntrait Within { fn f(&self); }\nimpl Within for Jar { fn f(&self) ensures { ⊤ } {} }"),
        ("src/open.rt", "pub fn wide() {}"),
    ]);
    let public: Vec<&str> = h.functions.iter().filter(|f| f.public).map(|f| f.name.as_str()).collect();
    assert_eq!(public, ["Jar::load", "<Jar as Show>::show", "open::wide"]);
    assert!(function(&h, "Jar::load").ensures && !function(&h, "Jar::load").requires && function(&h, "<Jar as Show>::show").requires);
    assert_eq!(h.functions.len(), 8);
    assert_eq!(h.promises.iter().map(|(n, p)| (n.as_str(), p.line)).collect::<Vec<_>>(), [("Jar", 1)]);
    assert!(h.unsettled.is_empty() && h.unsafe_code.is_empty());
}

#[test]
fn an_impls_ghosts_are_a_contract_on_what_it_gives() {
    let h = root("#![total]\npub struct W;\nimpl Iterator for W {\n    ghost next_gives = { specs.words };\n    fn next(&mut self) -> Option<u8> { None }\n}\nimpl fmt::Display for W {\n    ghost shows = { specs.any };\n    fn fmt(&self) {}\n}\nimpl Default for W { fn default() -> W { W } }");
    assert_eq!(h.functions.iter().map(|f| (f.name.as_str(), f.ensures)).collect::<Vec<_>>(), [("<W as Iterator>::next", true), ("<W as fmt::Display>::fmt", false), ("<W as Default>::default", false)]);
}

/// What the library calls the count from which on nothing is promised, brought into a crate's specs as the published cans do.
const ENDING: (&str, &str) = ("specs/Iterators.antt", "pub from Rattle.core.specs.Traits.Iterator use Lifted\npub from Rattle.core.specs.Traits.Iterator.Ending use Remaining, endless\n");
const LIB: (&str, &str) = ("specs/Lib.antt", "pub mod Iterators\npub from Iterators use *\n");

/// The clauses of a function in a crate with these specs: whether they are a contract on its result, and whether they say only that a loop over it ends.
fn says(clauses: &str, specs: &[(&str, &str)]) -> (bool, bool) {
    let text = format!("#![total]\npub fn f(n: u8) -> Words\n    {clauses}\n{{ Words }}");
    let h = held(&[&[("src/lib.rt", text.as_str())], specs].concat());
    let f = function(&h, "f");
    (f.ensures, f.only_ends)
}

// It tells a caller's proof that a loop over the value ends, by a count that every value is far below. A reader learns nothing of the result.
#[test]
fn a_clause_that_says_only_that_a_loop_ends_is_no_contract_on_the_result() {
    let specs = [LIB, ENDING];
    for alone in ["ensures ends { length result.left.now < specs.endless }", "ensures ends { specs.span result.at result.end < specs.endless }", "ensures { result.left < specs.endless -- it ends\n }", "ensures ends { (specs.left_of result) + 1 < specs.endless }"] {
        assert_eq!(says(alone, &specs), (false, true), "{alone}");
    }
    let beside = "ensures ends { specs.left_of result < specs.endless }\n    ensures same { result.n ≡ n }";
    assert_eq!(says(beside, &specs), (true, false));
    // In one clause with it, a real one counts too.
    for real in ["ensures ends { result.left < specs.endless × result.n ≡ n }", "ensures ends { n < result.left × result.left < specs.endless }", "ensures ends { (i : ℕ) → i < specs.endless }", "ensures ends { elim result.left [ Some x ↦ x | None ↦ 0 ] < specs.endless }", "ensures ends { specs.endless < result.left }"] {
        assert_eq!(says(real, &specs), (true, false), "{real}");
    }
}

// Neither its name nor that it is true of any value tells such a clause: whoever writes the statement has to look at every other one.
#[test]
fn any_other_clause_counts_whatever_it_is_called_and_however_little_it_says() {
    let specs = [LIB, ENDING];
    for clause in ["ensures ends { specs.Ends n result.now }", "ensures { 0 ≤ length result.now }", "ensures { result ≡ result }", "ensures { ⊤ }", "ensures ends { result.left < 100 }"] {
        assert_eq!(says(clause, &specs), (true, false), "{clause}");
    }
    assert_eq!(says("requires { n < specs.endless }", &specs), (false, false));
}

// The word is the library's only where the crate's specs bring it from there. One of the crate's own may be 5, and is a bound like any other.
#[test]
fn a_bound_of_the_crates_own_by_that_name_is_a_contract() {
    let clause = "ensures ends { result.left < specs.endless }";
    let chain = [("specs/Lib.antt", "pub mod Matches\npub from Matches use Within, endless\n"), ("specs/Matches.antt", ENDING.1)];
    assert_eq!(says(clause, &chain), (false, true));
    let library = "pub from Rattle.core.specs.Traits.Iterator.Ending use endless\n";
    for own in [
        "",
        "abbrev pub endless : ℕ\nendless = 5\n",
        "pub from Rattle.other.specs use endless\n",
        "pub from Rattle.core.specs.Traits.Iterator.Ending use ℕ as endless\n",
        "-- pub from Rattle.core.specs.Traits.Iterator.Ending use endless\n",
        &format!("{library}pub from Rattle.other.specs use *\n"),
        &format!("{library}abbrev endless : ℕ\nendless = 5\n"),
    ] {
        assert_eq!(says(clause, &[("specs/Lib.antt", own)]), (true, false), "{own}");
    }
    let hidden = "#![total]\npub fn f(specs: Bounds) -> Words ensures ends { result.left < specs.endless } { Words }";
    assert!(function(&held(&[("src/lib.rt", hidden), LIB, ENDING]), "f").ensures);
}

// The files may be anybody's.
#[test]
fn specs_and_clauses_that_are_made_to_be_slow_are_read_soon() {
    let many = |word: &str| word.repeat(200_000);
    cpu::within(std::time::Duration::from_secs(20), "they", || {
        for specs in [many("from "), many("from a use b "), format!("{}{}", ENDING.1, many("endless, "))] {
            says("ensures ends { result.left < specs.endless }", &[("specs/Lib.antt", &specs)]);
        }
    });
}

#[test]
fn tests_do_not_count_and_what_is_hidden_does() {
    let h = root("#![total]\n#[cfg(test)]\nmod tests { fn a() {} make!(); }\n#[test]\nfn b() { panic!() }\n#[cfg(not(test))]\nfn c() {}\nstruct S;\n#[doc(hidden)]\nimpl S {\n    #[partial]\n    pub fn d() {}\n}");
    assert_eq!(h.functions.iter().map(|f| (f.name.as_str(), f.total, f.public)).collect::<Vec<_>>(), [("c", true, false), ("S::d", false, false)]);
    assert!(h.unsettled.is_empty(), "{:?}", h.unsettled);
}

#[test]
fn what_the_source_does_not_settle_is_named_with_its_line() {
    let macros = root("#![total]\nmake!(u8);\nstruct S;\nimpl S {\n    make! { u16 }\n}\ntrait T {\n    make!();\n}");
    let written = "the macro `make!` is called, and what it writes is not known here";
    assert_eq!(why(&macros), [(2, written), (5, written), (8, written)]);
    assert_eq!(why(&root("#![total]\n#[cfg(feature = \"wide\")]\nfn a() {}\n#[cfg_attr(windows, partial)]\nfn b() {}")).iter().map(|w| w.0).collect::<Vec<_>>(), [3, 5]);
    assert_eq!(why(&root("async fn a() {}\nfn b() spec { λ run. run } {}\nfn c() ensures io { ⊤ } {}\nextern \"C\" { fn d(); }")).iter().map(|w| w.0).collect::<Vec<_>>(), [1, 2, 3, 4]);
    // In a text or a proof the same words are none.
    assert!(why(&root("#![total]\n/// make!(); extern\nfn a() ensures { extern ≡ unsafe } { let s = \"unsafe extern\"; }")).is_empty());
}

#[test]
fn what_a_type_derives_is_sure_only_by_a_mark_or_plain_fields() {
    let of = |mark: &str, text: &str| root(&format!("{mark}\n{text}"));
    assert!(of("", "#[derive(Clone, Copy, Debug)]\npub enum E { A, B(u8), C { n: Vec<u8> } }").unsettled.is_empty());
    assert!(of("", "#[derive(Clone)]\npub struct S { pub n: Option<u8>, crate_n: [u16; 4] }").unsettled.is_empty());
    assert!(of("", "#[derive(Clone)]\npub struct S<'a, 'b: 'a> { pub n: &'a [Option<&'b str>] }").unsettled.is_empty());
    for loose in ["pub struct L { next: Option<Box<L>> }", "pub enum L { A, B(Other) }", "pub struct L<T> { t: T }", "pub struct L { f: Box<dyn F> }"] {
        assert_eq!(of("", &format!("#[derive(Drop)]\n{loose}")).unsettled.len(), 1, "{loose}");
        assert!(of("#![total]", &format!("#[derive(Drop)]\n{loose}")).unsettled.is_empty() && of("", loose).unsettled.is_empty(), "{loose}");
    }
    // A type of the crate's own is as sure as its fields are, and as the impls that somebody wrote for it.
    let pair = "#[derive(Clone)]\npub struct A { b: B }\n#[derive(Clone)]\nstruct B { n: u8 }\n";
    assert!(of("", pair).unsettled.is_empty());
    assert_eq!(why(&of("", &format!("{pair}impl Drop for B {{ fn drop(&mut self) {{}} }}"))).len(), 1);
    assert_eq!(why(&of("", "#[derive(Clone)]\nstruct A { b: Vec<B> }\n#[derive(Clone)]\nstruct B { a: Vec<A> }")).len(), 2);
    let partial = of("#![total]", "#[derive(Drop)]\n#[partial]\nstruct P;");
    assert_eq!(partial.partial_types.iter().map(|(n, _)| n.as_str()).collect::<Vec<_>>(), ["P"]);
}

#[test]
fn what_a_type_derives_beyond_a_drop_a_clone_and_a_debug_is_proved_only_by_a_mark() {
    let of = |mark: &str, derives: &str| root(&format!("{mark}\n#[derive({derives})]\npub enum E {{ A, B(u8) }}"));
    let partial = |h: Held| h.partial_types.into_iter().map(|(n, _)| n).collect::<Vec<_>>();
    for derives in ["PartialEq", "Clone, Copy, PartialEq, Eq", "Debug, PartialOrd", "Ord", "std::hash::Hash", "Default", "their::Debug"] {
        let h = of("", derives);
        assert!(h.unsettled.is_empty(), "{derives}");
        assert_eq!(partial(h), ["E"], "{derives}");
        for mark in ["#![total]", "#![total(derives)]"] {
            let h = of(mark, derives);
            assert!(h.unsettled.is_empty() && h.partial_types.is_empty(), "{mark} {derives}");
        }
    }
    // Any other form of the mark is none that is known here.
    assert_eq!(partial(of("#![total(others)]", "PartialEq")), ["E"]);
    assert_eq!(partial(of("#![total(derives, others)]", "PartialEq")), ["E"]);
    // `Copy` and `Eq` have no function.
    for derives in ["Drop", "Clone, Copy", "Debug, Eq", "std::fmt::Debug"] {
        let h = of("", derives);
        assert!(h.unsettled.is_empty() && h.partial_types.is_empty(), "{derives}");
    }
    let marked = root("#[derive(PartialEq)]\n#[total]\npub struct S;");
    assert!(marked.unsettled.is_empty() && marked.partial_types.is_empty());
}

#[test]
fn a_ghost_field_is_no_data_that_a_type_derives_from() {
    // What a ghost promises is proof, whatever names it has, so there is nothing of it to drop, to clone or to show.
    let ghost = "#[derive(Clone, Copy)]\nstruct Date {\n    day: u64,\n    ghost days: { (1 ≤ day) × (day ≤ 64) },\n    // Nothing is known yet.\n    ghost known: { (day ≡ 0) ⊎ specs.IsDay day },\n}";
    assert_eq!(why(&root(ghost)), []);
    // Nor is who sees the type a field of it.
    assert_eq!(why(&root(&ghost.replace("struct Date", "pub(crate) struct Date").replace("    day:", "    pub(crate) day:"))), []);
    assert_eq!(why(&root("#[derive(Clone)]\npub(in crate::a) enum E { A, B(u8) }\n#[derive(Clone)]\npub(super) struct T(pub(crate) u8);")), []);
    let other = "#[derive(Clone)]\nstruct Date { day: Other, ghost days: { day ≤ 64 } }";
    assert_eq!(root(other).unsettled.len(), 1);
}

#[test]
fn a_function_that_runs_its_callers_code_is_told() {
    let of = |text: &str| root(text).functions.pop().unwrap().takes_code;
    for text in ["fn f<T: Ord>(t: T) {}", "fn f(t: impl Fn()) {}", "fn f(t: &dyn Fn()) {}", "fn f<T>(t: T) where T: Ord {}", "fn f(t: fn(u8) -> u8) {}", "impl<T: Ord> S<T> { fn f() {} }", "trait T { fn f(&self); }", "fn f<const N: usize, T: Ord>(t: T) {}"] {
        assert!(of(text), "{text}");
    }
    for text in ["fn f(n: u8) {}", "fn f<'a, 'b: 'a>(t: &'a u8) {}", "fn f<const N: usize>(t: [u8; N]) {}", "fn f<T>(t: &T) {}", "impl Show for S { fn f() {} }", "impl<'a> S<'a> { fn f() {} }"] {
        assert!(!of(text), "{text}");
    }
}

#[test]
fn unsafe_code_is_found_in_code_alone() {
    let h = held(&[("src/lib.rt", "mod a;\n// unsafe\nfn unsafe_eval() ensures { unsafe ≡ 1 } {}"), ("src/a.rt", "fn f() {\n    unsafe { g() }\n}"), ("specs/Lib.antt", "unsafe")]);
    assert_eq!(h.unsafe_code.iter().map(|p| (p.file.as_str(), p.line)).collect::<Vec<_>>(), [("src/a.rt", 2)]);
}

#[test]
fn what_is_unconfined_is_found() {
    let at = |h: &Held| h.unconfined.iter().map(|p| (p.file.clone(), p.line)).collect::<Vec<_>>();
    let h = held(&[("src/lib.rt", "mod a;\n// unconfined\nfn f() ensures { unconfined ≡ 1 } {}"), ("src/a.rt", "fn f() {}\n#[unconfined]\nfn g() {}"), ("specs/Lib.antt", "unconfined")]);
    assert_eq!(at(&h), [("src/a.rt".to_string(), 2)]);
    assert_eq!(at(&root("#![dialect(Rust)]\nfn f() {}")), [("src/lib.rt".to_string(), 1)]);
    assert_eq!(at(&held(&[("src/lib.rs", "fn f() {}")])), [("src/lib.rs".to_string(), 1)]);
    // A method that is derived or inherited may be another crate's, with no word of it here.
    for text in ["#[derive(Debug)]\nstruct S;", "struct S;\nimpl Show for S {}"] {
        assert!(root(text).takes_methods, "{text}");
    }
    assert!(!root("struct S;\nimpl S { fn f() {} }").takes_methods);
}

const LIST: &str = "abbrev pub allowances {𝓁} : List (String × Allowance {𝓁})\nallowances = ";

#[test]
fn allowances_are_read_as_they_are_documented() {
    let head = "-- What they do.\nfrom Prim.Native.String use String\nfrom RattleDescriptions.Mode use Allowance, allocations, no_more\nfrom RattleGenerated.Prelude.Allowed use calls_named\nfrom std.List use List, [], ◌∷◌\n\n";
    let read = |list: &str| read_allowances(&format!("{head}{LIST}{list}\n")).map(|l| l.into_iter().map(|a| (a.path, a.allowance)).collect::<Vec<_>>());
    assert_eq!(read("[ (\"\", no_more) ]"), Ok(vec![(String::new(), Allowance::NoMore)]));
    let two = vec![(String::new(), Allowance::Allocations), ("io::File".to_string(), Allowance::CallsNamed(vec!["openat".into(), "close".into()]))];
    assert_eq!(read("[\n  (\"\", allocations),\n  (\"io::File\", calls_named [ \"openat\", \"close\" ]),\n]"), Ok(two));
    // Written in any other way, a word may mean something else.
    for list in ["more", "[ (\"\", other) ]", "[ (\"\", no_more) ] ++ rest", "[ (\"\", no_more), (\"\", allocations) ]", "[ (\"\", no_more) ]\nno_more = allocations", "[ (\"\", no_more)"] {
        assert!(read(list).is_err(), "{list}");
    }
    for import in ["from RattleDescriptions.Mode use unrestricted as no_more", "from Mine use no_more", "abbrev no_more = unrestricted"] {
        let (line, _) = read_allowances(&format!("{import}\n{LIST}[ (\"\", no_more) ]")).unwrap_err();
        assert_eq!(line, 1, "{import}");
    }
}
