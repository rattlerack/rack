use std::collections::BTreeMap;

use super::*;
use crate::generate::{Linked, Staging, generate_build, generate_build_staged};
use crate::source::Shown;
use rack_schema::Libraries;

const LOAD: &str = "load(\"@rattle//bazel:rules.bzl\", \"rattle_binary\", \"rattle_build_script\", \"rattle_library\", \"rattle_test\")\n";

fn manifest(kind: &str) -> Manifest {
    let mut m = Manifest::new("wire", kind, "1.0.0", "0.1.0");
    m.dependencies.insert("base".into(), "1.0.0".into());
    m.test_dependencies.insert("gauge".into(), "1.0.0".into());
    m
}

/// What is not taken over of this file, of a package with these files: each as its line, its attribute, its fate and why.
fn all_of(m: &Manifest, files: &[&str], build: &str) -> Vec<NotTaken> {
    let held: BTreeMap<String, &[u8]> = files.iter().map(|f| (f.to_string(), &b"fn main() {}\n"[..])).collect();
    not_taken(m, &held, ("BUILD.bazel", build.as_bytes()), "rack.toml").unwrap()
}

fn of(m: &Manifest, build: &str) -> Vec<NotTaken> {
    all_of(m, &[if m.kind == "bin" { "src/main.rt" } else { "src/lib.rt" }], &format!("{LOAD}{build}"))
}

fn short(found: &[NotTaken]) -> Vec<(&str, Fate)> {
    found.iter().map(|n| (n.name.as_deref().unwrap_or(""), n.fate)).collect()
}

/// What an argument of the library's rule comes to, in a crate that has nothing else to say.
fn argument_of(argument: &str) -> Vec<(String, Fate)> {
    short(&of(&manifest("lib"), &format!("rattle_library(\n    name = \"wire\",\n    {argument},\n)\n"))).into_iter().map(|(n, f)| (n.to_string(), f)).collect()
}

#[test]
fn what_an_author_says_is_taken_over_noted_or_stops_the_crate() {
    for (argument, want) in [
        // Rattle's own libraries are asked of the compiler, by whatever name the repository has.
        ("deps = [\"@rattle//library/std\", \"@@rattle+//library/alloc:alloc\", \"@base//:base\"]", None),
        ("deps = [\"@rattle//library/std\", \"//crates/json\"]", Some(("deps", Fate::Named))),
        ("deps = [\"@rattle//examples/zlib/inflate\"]", Some(("deps", Fate::Named))),
        ("deps = [\"//library/std\"]", Some(("deps", Fate::Named))),
        ("deps = [\"@gauge\"]", Some(("deps", Fate::Named))),
        ("test_deps = [\"@gauge\", \"@base\"]", None),
        ("test_deps = [\":near\"]", Some(("test_deps", Fate::Named))),
        ("deps = [\"@base\"] + select({})", Some(("deps", Fate::Note))),
        ("const_eval = True", Some(("const_eval", Fate::Key))),
        ("const_eval = False", None),
        ("const_eval = CONSTANTS", Some(("const_eval", Fate::Named))),
        ("large = True", Some(("large", Fate::Key))),
        ("threads = 1", None),
        ("proof_megabytes = 9000", Some(("proof_megabytes", Fate::Note))),
        ("proved = False", Some(("proved", Fate::Note))),
        ("proved = True", None),
        ("processor = \"x86-64-v3\"", Some(("processor", Fate::Named))),
        ("processor = select({\"a\": \"\"})", Some(("processor", Fate::Named))),
        ("processor = \"\"", None),
        ("processor = None", None),
        ("crate_features = [\"simd\"]", Some(("crate_features", Fate::Named))),
        ("crate_edition = \"2021\"", Some(("crate_edition", Fate::Named))),
        ("crate_edition = \"2024\"", None),
        ("crate_env = {\"A\": \"1\"}", Some(("crate_env", Fate::Named))),
        ("debug_assertions = False", Some(("debug_assertions", Fate::Named))),
        ("logic = \":logic\"", Some(("logic", Fate::Refused))),
        ("logic = \"@rattle//bazel:checked_logic\"", None),
        ("axioms = [\"Prim.Axiom.lem\"]", Some(("axioms", Fate::Refused))),
        ("unproved = [\"io-error\"]", Some(("unproved", Fate::Refused))),
        ("unproved = []", None),
        ("unproved = MODULES", Some(("unproved", Fate::Named))),
        ("rust_deps = []", Some(("rust_deps", Fate::Refused))),
        ("uses_core = False", Some(("uses_core", Fate::Refused))),
        ("cc_deps = []", None),
        ("cc_deps = [\":shim\"]", Some(("cc_deps", Fate::Note))),
        ("has_tests = module_version() == \"\"", None),
        ("srcs = glob([\"src/**/*.rt\"]) + [\":src/x.rs\"]", None),
        ("srcs = [\"src/lib.rt\", \"data/table.bin\"]", Some(("srcs", Fate::Note))),
        ("srcs = [\":made\"]", Some(("srcs", Fate::Note))),
        ("specs = glob([\"specs/**\", \"lemmas/*.antt\"])", None),
        ("specs = [\"theory/Lib.antt\"]", Some(("specs", Fate::Named))),
        ("proofs = [\"@base//:proofs/Lib.antt\"]", Some(("proofs", Fate::Named))),
        ("root = \"src/lib.rt\"", None),
        ("visibility = [\"//visibility:public\"]", None),
        ("target_compatible_with = [\"@platforms//os:linux\"]", Some(("target_compatible_with", Fate::Note))),
        ("stands_in = True", Some(("stands_in", Fate::Named))),
        ("keeps_tests = True", Some(("keeps_tests", Fate::Refused))),
        ("**{\"processor\": \"x86-64-v3\"}", Some(("processor", Fate::Named))),
        ("**COMMON", Some(("", Fate::Note))),
    ] {
        assert_eq!(argument_of(argument), want.map(|(n, f)| (n.to_string(), f)).into_iter().collect::<Vec<_>>(), "{argument}");
    }
}

// What rack.toml says already is not told again, and of a program its foreign axioms are the sources' to tell.
#[test]
fn what_the_crate_has_already_is_not_told() {
    let mut m = manifest("bin");
    (m.const_eval, m.large) = (true, true);
    let build = "rattle_binary(name = \"tool\", const_eval = True, large = True, threads = 4, proof_megabytes = 9000, o3 = True, cc_deps = [], axioms = [\"sys\", \"sys::ffi::*\"])\n";
    assert_eq!(of(&m, build), []);
    assert_eq!(short(&of(&m, &build.replace("\"sys\"", "\"Prim.Axiom.lem\""))), [("axioms", Fate::Refused)]);
    // With a build script the crate compiles its own C.
    let with_c = "rattle_library(name = \"wire\", cc_deps = [\":c\"])\n";
    assert_eq!(short(&of(&manifest("lib"), with_c)), [("cc_deps", Fate::Note)]);
    assert_eq!(all_of(&manifest("lib"), &["src/lib.rt", "build.rt"], &format!("{LOAD}{with_c}")), []);
    // In Rattle's own repository its library has no name before it.
    let own = "load(\"//bazel:rules.bzl\", \"rattle_library\")\nrattle_library(name = \"wire\", deps = [\"//library/std\", \"//library/other\"])\n";
    let found = all_of(&manifest("lib"), &["src/lib.rt"], own);
    assert!(short(&found) == [("deps", Fate::Named)] && found[0].why.contains("`//library/other`") && !found[0].why.contains("std"), "{found:?}");
}

// What the rack.toml says of how the crate is compiled is settled by the same value and by no other, so that a version that has moved on is told.
#[test]
fn features_edition_and_variables_are_settled_by_the_same_value() {
    let mut m = manifest("lib");
    m.crate_features = ["std", "rattle"].map(String::from).into();
    m.crate_edition = Some("2021".into());
    m.crate_env = [("VERSION".to_string(), "1.2.3".to_string())].into();
    // The rule says all three, each as the rack.toml does but for the one that is tried.
    let same = ["crate_features = [\"rattle\", \"std\"]", "crate_edition = \"2021\"", "crate_env = {\"VERSION\": \"1.2.3\"}"];
    let says = |attribute: &str| {
        let name = attribute.split(' ').next().unwrap();
        let all: Vec<&str> = same.iter().copied().filter(|s| !s.starts_with(name)).chain([attribute]).collect();
        short(&of(&m, &format!("rattle_library(name = \"wire\", {})\n", all.join(", ")))).into_iter().map(|(name, fate)| (name.to_string(), fate)).collect::<Vec<_>>()
    };
    for same in same {
        assert_eq!(says(same), [], "{same}");
    }
    for (other, name) in [
        ("crate_features = [\"rattle\"]", "crate_features"),
        ("crate_features = [\"rattle\", \"std\"] + select({})", "crate_features"),
        ("crate_edition = \"2018\"", "crate_edition"),
        ("crate_edition = \"2024\"", "crate_edition"),
        ("crate_env = {\"VERSION\": \"1.2.4\"}", "crate_env"),
        ("crate_env = {\"VERSION\": \"1.2.3\", \"B\": \"\"}", "crate_env"),
    ] {
        assert_eq!(says(other), [(name.to_string(), Fate::Named)], "{other}");
    }
}

// What the rack.toml says and the author's rule does not is told too, since an author who takes it out of a later version says so by nothing else. Of an
// edition, none and 2024 are the same.
#[test]
fn what_the_author_no_longer_says_of_how_a_crate_is_compiled_is_told() {
    let plain = manifest("lib");
    let set = |change: fn(&mut Manifest)| { let mut m = plain.clone(); change(&mut m); m };
    let (features, edition, env) = (set(|m| m.crate_features = ["rattle".to_string()].into()), set(|m| m.crate_edition = Some("2021".into())), set(|m| m.crate_env = [("VERSION".to_string(), "1.2".to_string())].into()));
    let rule = |more: &str| format!("rattle_library(name = \"wire\"{more})\n");
    for (m, name, line) in [(&features, "crate_features", "`crate-features = [\"rattle\"]`"), (&edition, "crate_edition", "`crate-edition = \"2021\"`"), (&env, "crate_env", "`VERSION = \"1.2\"` in [crate-env]")] {
        for none in ["".to_string(), format!(", {name} = None"), format!(", {name} = {}", match name { "crate_features" => "[]", "crate_edition" => "\"\"", _ => "{}" })] {
            let found = of(m, &rule(&none));
            assert!(short(&found) == [(name, Fate::Named)] && found[0].line == Some(2) && found[0].why.contains(line), "{none}: {found:?}");
        }
        // What is there by a name that rack reads is compared, and what it cannot read is told as that alone.
        assert!(of(m, &rule(&format!(", **{{\"{name}\": {}}}", match name { "crate_features" => "[\"rattle\"]", "crate_edition" => "\"2021\"", _ => "{\"VERSION\": \"1.2\"}" }))).is_empty(), "{name}");
        assert_eq!(short(&of(m, &rule(", **COMMON"))), [("", Fate::Note)], "{name}");
    }
    assert_eq!(of(&set(|m| m.crate_edition = Some("2024".into())), &rule("")), []);
    assert_eq!(of(&plain, &rule(", crate_edition = \"2024\"")), []);
}

// A file that rack has written says nothing that rack does not take over, whatever the crate is.
#[test]
fn what_rack_writes_is_taken_over_whole() {
    for kind in ["lib", "bin"] {
        for bits in 0..64u32 {
            let on = |n: u32| bits >> n & 1 == 1;
            let mut m = manifest(kind);
            (m.const_eval, m.large) = (on(0), on(1));
            m.build_dependencies.insert("tools".into(), "1.0.0".into());
            let some = |names: &[&str]| -> Libraries { names.iter().filter(|_| on(4)).filter_map(|n| Libraries::named(n)).collect() };
            let given = crate::Given { own: some(&["alloc", "process"]), tests: some(&["arena"]), script: some(&["heap"]).and(crate::Given::every_scripts()) };
            let mut shown = Shown { tests: on(2), script: on(3), given, ..Shown::default() };
            shown.foreign.calls = on(5);
            let files: &[&str] = if shown.script { &["src/lib.rt", "src/main.rt", "build.rt"] } else { &["src/lib.rt", "src/main.rt"] };
            let mut linked = Linked::alone("wire", shown);
            linked.program.crates.insert("base".into());
            let staging = Staging { shown, linked, script_ran: false, tests_left_out: false, no_verdict: None, loads_foreign_code: false };
            for build in [generate_build(&m, shown).unwrap(), generate_build_staged(&m, &staging).unwrap()] {
                let text = String::from_utf8(build).unwrap();
                assert_eq!(all_of(&m, files, &text), [], "{text}");
            }
        }
    }
}

#[test]
fn the_rule_with_the_crates_root_is_compared() {
    let of_lib = |build: &str| of(&manifest("lib"), build);
    // By its root, whatever its name is, and a program beside a library is another crate.
    let found = of_lib("rattle_binary(name = \"wire\", processor = \"a\")\nrattle_library(name = \"other\", root = \"src/other.rt\", logic = \":l\")\nrattle_library(name = \"json\", proved = False)\n");
    assert_eq!(short(&found), [("proved", Fate::Note), ("", Fate::Note)]);
    assert!(found[1].why.contains("it makes other crates too, `wire`, `other`:"), "{}", found[1].why);
    // Of several with one root it is the one with the crate's name.
    let several = "rattle_library(name = \"slow\", proved = False)\nrattle_library(name = \"wire\", sliced = True)\n";
    assert_eq!(short(&of_lib(several)), [("sliced", Fate::Note), ("", Fate::Note)]);
    let found = of_lib(&several.replace("wire", "fast"));
    assert_eq!(short(&found), [("", Fate::Note), ("proved", Fate::Note), ("", Fate::Note)]);
    assert!(found[0].line == Some(2) && found[0].why == "several rules may make src/lib.rt, and none is named wire: rack compared the first, `slow`, and not `fast`", "{found:?}");
    // One whose root is not read may be it, and with none of its root nothing is compared, which is said.
    assert_eq!(short(&of_lib("rattle_library(name = \"wire\", root = ROOT, sliced = True)\n")), [("root", Fate::Note), ("sliced", Fate::Note)]);
    let found = of_lib("rattle_library(name = \"wire\", root = \"wire.rt\", sliced = True)\n");
    assert!(found.len() == 1 && found[0].why == "no rattle_library here is made of src/lib.rt, so rack compared rack.toml with none", "{found:?}");
    assert_eq!(of_lib("cc_library(name = \"c\")\n"), []);
}

#[test]
fn the_tests_and_the_build_script_of_a_crate_are_compared_with_it() {
    let m = manifest("lib");
    let found = of(&m, "rattle_library(name = \"json\", processor = \"v\", build_script = \":script\")\nrattle_test(name = \"a\", crate = \":json\", size = \"small\", processor = \"v\", o3 = True)\nrattle_test(name = \"b\", crate = \"//x:json\", size = \"small\")\nrattle_test(name = \"c\", crate = \":other\", timeout = \"long\")\nrattle_build_script(name = \"script\", root = \"tools/build.rt\", deps = [\"@rattle//library/process\", \"@cc\"], env = {\"A\": \"1\"})\nrattle_build_script(name = \"another\", data = [\"x\"])\n");
    assert_eq!(short(&found), [("processor", Fate::Named), ("size", Fate::Note), ("o3", Fate::Note), ("root", Fate::Key), ("deps", Fate::Named), ("env", Fate::Named)]);
    assert_eq!(found[1].line, Some(3), "of two tests that say the same, the first tells");
    assert!(found[4].why.contains("[build-dependencies]") && found[4].why.contains("`@cc`") && !found[4].why.contains("process"), "{}", found[4].why);
}

// Each program of a package has a rule of its own.
#[test]
fn each_program_of_a_package_is_compared_with_its_own_rule() {
    let mut m = manifest("bin");
    m.test_dependencies.clear();
    let build = format!("{LOAD}rattle_binary(name = \"wire\")\nrattle_binary(name = \"probe\", root = \"src/bin/probe.rt\", stack_size = 8192)\nrattle_binary(name = \"extra\", root = \"extra.rt\", processor = \"v\")\n");
    let found = all_of(&m, &["src/main.rt", "src/bin/probe.rt"], &build);
    assert_eq!(short(&found), [("stack_size", Fate::Named), ("", Fate::Note)]);
    assert!(found[1].why.contains("`extra`") && !found[1].why.contains("probe"), "{}", found[1].why);
}

#[test]
fn what_rack_cannot_read_of_a_file_is_said() {
    let lib = |build: &str| all_of(&manifest("lib"), &["src/lib.rt"], build);
    let found = lib("rattle_library(name = \"wire\"");
    assert!(short(&found) == [("", Fate::Note)] && found[0].told().starts_with("BUILD.bazel: rack could not read this file, since in line 1 nothing closes `(`: compare it with rack.toml yourself"), "{found:?}");
    // A function of the author's own, under the rule's name too.
    let found = lib("load(\"//tools:defs.bzl\", \"rattle_library\", \"checked\")\nload(\"@rules_cc//cc:defs.bzl\", \"cc_library\")\ncc_library(name = \"c\")\nrattle_library(name = \"wire\", logic = \":l\")\nchecked(name = \"x\")\n");
    assert!(found.len() == 1 && found[0].why.contains("`checked from //tools:defs.bzl`, `rattle_library from //tools:defs.bzl`"), "{found:?}");
    // Rattle's rule under another name.
    assert_eq!(short(&lib("load(\"@rattle//bazel:rules.bzl\", lib = \"rattle_library\")\nlib(name = \"wire\", logic = \":l\")\n")), [("logic", Fate::Refused)]);
    // Nothing of a stranger's reaches the terminal as it is.
    let found = lib("rattle_library(name = \"wire\", processor = \"\\x1b[2J\", deps = [\"\\x07\"])\n");
    assert!(found.len() == 2 && found.iter().all(|n| !n.told().contains(char::is_control)), "{found:?}");
}

#[test]
fn what_is_left_out_by_name_is_settled_and_nothing_else() {
    let found = || of(&manifest("lib"), "rattle_library(name = \"wire\", processor = \"v\", proved = False, crate_features = [\"x\"], const_eval = True)\n");
    let names = |all: &[NotTaken]| all.iter().filter_map(|n| n.name.clone()).collect::<Vec<_>>().join(",");
    let why = settled(found(), &["processor".into(), "sliced".into()]).unwrap_err();
    assert_eq!((names(&why.stopping), names(&why.notes), &why.unknown[..], why.names.join(",")), ("crate_features,const_eval".into(), "processor,proved".into(), &["sliced".to_string()][..], "const_eval,crate_features,sliced".into()));
    let mut ready = found();
    ready.retain(|n| n.fate != Fate::Key);
    assert_eq!(settled(ready.clone(), &["processor".into(), "crate_features".into()]).unwrap(), ready);
    assert_eq!(settled(vec![], &[]).unwrap(), []);
}
