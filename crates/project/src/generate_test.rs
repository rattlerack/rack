//! rack's tests of the generated files and the manifest.

use std::fs;

use rack_failure::Code;
use rack_schema::{Libraries, Manifest, ToolchainBazel, ToolchainManifest, ToolchainTools};

use super::*;
use crate::generate::with_programs;
use crate::race_test::temp_dir;

/// The toolchain the tests generate for: only its id, module version and Bazel module matter.
pub(crate) fn test_toolchain() -> ToolchainManifest {
    ToolchainManifest {
        id: "0.1.0".into(),
        toolchain_module_version: "0.1.0".into(),
        target: String::new(),
        source_repo: String::new(),
        source_commit: String::new(),
        patch_set_sha256: String::new(),
        deps_lock_sha256: String::new(),
        bazel_version: String::new(),
        compiler_sha256: String::new(),
        proof_report_sha256: String::new(),
        tools: ToolchainTools { bazel: String::new(), rattle: String::new(), antt: String::new() },
        bazel: ToolchainBazel { module: "rattle".into(), registry: String::new(), distdir: String::new(), build_flags: vec![] },
        proof_report: String::new(),
        sbom: String::new(),
    }
}

pub(crate) fn manifest(name: &str, kind: &str, version: &str, toolchain: &str, deps: &[(&str, &str)]) -> Manifest {
    let mut m = Manifest::new(name, kind, version, toolchain);
    m.dependencies = deps.iter().map(|(n, v)| (n.to_string(), v.to_string())).collect();
    m
}

pub(crate) fn demo() -> Manifest {
    manifest("demo", "bin", "0.1.0", "0.1.0", &[("tincan", "1.0.0"), ("hexbite", "1.1.0")])
}

/// What a crate with a test shows.
fn tested() -> Shown {
    Shown { tests: true, ..Shown::default() }
}

fn libraries(names: &[&str]) -> Libraries {
    names.iter().map(|n| Libraries::named(n).unwrap()).collect()
}

/// The crate demo as it is in its own folder, showing this.
fn staging(shown: Shown) -> Staging {
    Staging { shown, linked: Linked::alone("demo", shown), script_ran: false, tests_left_out: false, no_verdict: None, loads_foreign_code: false }
}

/// Checks that `data` ends with a valid seal and returns the rest.
pub(crate) fn without_seal(data: &[u8]) -> String {
    assert!(sealed(data), "not sealed:\n{}", String::from_utf8_lossy(data));
    let s = std::str::from_utf8(data).unwrap();
    let i = s.trim_end_matches('\n').rfind('\n').unwrap();
    s[..i + 1].to_string()
}

// The generated files of section 8.3, byte for byte.
#[test]
fn generated_files_are_exactly_section_8_3() {
    let module = generate_module(&demo(), &test_toolchain()).unwrap();
    let want_module = HEADER.to_string()
        + r#"
module(name = "can.demo")

bazel_dep(name = "rattle", version = "0.1.0")
local_path_override(
    module_name = "rattle",
    path = ".rack/toolchain/rattle",
)

bazel_dep(name = "can.hexbite", version = "1.1.0", repo_name = "hexbite")
bazel_dep(name = "can.tincan", version = "1.0.0", repo_name = "tincan")
"#;
    assert_eq!(without_seal(&module), want_module);

    let build = generate_build(&demo(), tested()).unwrap();
    let want_build = HEADER.to_string()
        + r#"
load("@rattle//bazel:rules.bzl", "rattle_binary", "rattle_test")

rattle_binary(
    name = "demo",
    deps = [
        "@rattle//library/std",
        "@hexbite//:hexbite",
        "@tincan//:tincan",
    ],
    o3 = True,
)

rattle_test(
    name = "demo_test",
    crate = ":demo",
)
"#;
    assert_eq!(without_seal(&build), want_build);

    let lib = manifest("example", "lib", "1.0.0", "0.1.0", &[]);
    let got = without_seal(&generate_build(&lib, tested()).unwrap());
    assert!(got.contains("rattle_library(\n    name = \"example\",\n    deps = [\n        \"@rattle//library/std\",\n    ],\n)\n") && !got.contains("o3"), "library BUILD.bazel:\n{got}");
    let got = without_seal(&generate_module(&lib, &test_toolchain()).unwrap());
    assert_eq!(got.matches("bazel_dep(").count(), 1, "a library with no dependencies depends on rattle only:\n{got}");
}

// A crate without tests has no test target, which Rattle's rule would refuse, and loads no rule for one.
#[test]
fn a_crate_without_tests_has_no_test_target() {
    for kind in ["lib", "bin"] {
        let m = manifest("example", kind, "1.0.0", "0.1.0", &[]);
        let (with, without) = (without_seal(&generate_build(&m, tested()).unwrap()), without_seal(&generate_build(&m, Shown::default()).unwrap()));
        assert_eq!(without, with.replacen(", \"rattle_test\")", ")", 1).replacen("\nrattle_test(\n    name = \"example_test\",\n    crate = \":example\",\n)\n", "", 1));
        assert!(!without.contains("test"), "{without}");
    }
}

// A manifest that declares const-eval gives it to its crate's rule, and nothing else changes.
#[test]
fn const_eval_is_in_the_crates_rule() {
    for kind in ["lib", "bin"] {
        let mut m = manifest("example", kind, "1.0.0", "0.1.0", &[("tincan", "1.0.0")]);
        let (module, off) = (generate_module(&m, &test_toolchain()).unwrap(), without_seal(&generate_build(&m, tested()).unwrap()));
        assert!(!off.contains("const_eval"), "{off}");
        m.const_eval = true;
        let on = without_seal(&generate_build(&m, tested()).unwrap());
        assert_eq!(on, off.replacen("    ],\n", "    ],\n    const_eval = True,\n", 1));
        assert_eq!(generate_module(&m, &test_toolchain()).unwrap(), module);
    }
}

// A manifest that declares large gives it to its crate's rule, after const-eval, and nothing else changes.
#[test]
fn large_is_in_the_crates_rule() {
    for kind in ["lib", "bin"] {
        let mut m = manifest("example", kind, "1.0.0", "0.1.0", &[("tincan", "1.0.0")]);
        m.const_eval = true;
        let (module, off) = (generate_module(&m, &test_toolchain()).unwrap(), without_seal(&generate_build(&m, tested()).unwrap()));
        assert!(!off.contains("large"), "{off}");
        m.large = true;
        let on = without_seal(&generate_build(&m, tested()).unwrap());
        assert_eq!(on, off.replacen("    const_eval = True,\n", "    const_eval = True,\n    large = True,\n", 1));
        assert_eq!(generate_module(&m, &test_toolchain()).unwrap(), module);
    }
}

// The features, the edition and the variables of a rack.toml are in the rule of its crate, and the features in that of its build script; nothing else
// changes, and a crate whose rack.toml names none has the file that it ever had.
#[test]
fn what_a_crate_is_compiled_with_is_in_its_rule() {
    for kind in ["lib", "bin"] {
        let m = manifest("example", kind, "1.0.0", "0.1.0", &[("tincan", "1.0.0")]);
        let shown = Shown { script: true, ..tested() };
        let (module, off) = (generate_module(&m, &test_toolchain()).unwrap(), without_seal(&generate_build(&m, shown).unwrap()));
        assert!(!off.contains("crate_"), "{off}");
        let set = Manifest { crate_features: ["std", "fast-path"].map(String::from).into(), crate_edition: Some("2021".into()), crate_env: [("VERSION".to_string(), "1.2 'x' $HOME".to_string())].into(), ..m };
        let on = without_seal(&generate_build(&set, shown).unwrap());
        let (script, rest) = off.split_once("\n)\n").unwrap();
        let features = "    crate_features = [\"fast-path\", \"std\"],\n";
        let own = format!("    build_script = \":example.build_script\",\n    crate_edition = \"2021\",\n    crate_env = {{\n        \"VERSION\": \"1.2 'x' $HOME\",\n    }},\n{features}");
        let label = rest.lines().find(|l| l.starts_with("    build_script = ")).unwrap();
        let own = own.replacen("    build_script = \":example.build_script\",", label, 1);
        assert_eq!(on, format!("{script}\n{features})\n{}", rest.replacen(&format!("{label}\n"), &own, 1)));
        assert_eq!(generate_module(&set, &test_toolchain()).unwrap(), module);
    }
}

// Generation depends on the manifest's content only.
#[test]
fn generation_is_deterministic() {
    let first = generate_module(&demo(), &test_toolchain()).unwrap();
    for i in 0..50 {
        assert_eq!(generate_module(&demo(), &test_toolchain()).unwrap(), first, "generation {i} differs");
    }
}

#[test]
fn generation_refuses_what_the_schema_refuses() {
    for m in [
        manifest("Demo", "bin", "0.1.0", "0.1.0", &[]),
        manifest("demo", "bin", "0.1.0", "0.1.0", &[("he-x", "1.0.0")]),
        manifest("demo", "bin", "01.0.0", "0.1.0", &[]),
        manifest("demo", "tool", "0.1.0", "0.1.0", &[]),
        manifest("rattle", "lib", "0.1.0", "0.1.0", &[]),
        manifest("demo", "bin", "0.1.0", "0.1.0", &[("x", "1.0.0\"\n)")]),
    ] {
        assert_eq!(generate_build(&m, tested()).unwrap_err().code, Code::InvalidManifest, "{m:?}: BUILD");
        assert_eq!(generate_module(&m, &test_toolchain()).unwrap_err().code, Code::InvalidManifest, "{m:?}: MODULE");
    }
    let mut m = demo();
    m.toolchain = "0.2.0".into();
    assert!(generate_module(&m, &test_toolchain()).is_err(), "MODULE.bazel generated for another toolchain than the manifest selects");
}

#[test]
fn classify_generated_states() {
    let now = generate_module(&demo(), &test_toolchain()).unwrap();
    let mut older = demo();
    older.dependencies.remove("hexbite");
    let before = generate_module(&older, &test_toolchain()).unwrap();
    let edited = String::from_utf8(now.clone()).unwrap().replacen(r#"version = "1.1.0""#, r#"version = "1.2.0""#, 1);
    let mut after_seal = now.clone();
    after_seal.extend_from_slice(b"# more\n");
    let cases: [(&str, Option<Vec<u8>>, GeneratedState); 8] = [
        ("same", Some(now.clone()), GeneratedState::Current),
        ("from an earlier manifest", Some(before), GeneratedState::Stale),
        ("absent", None, GeneratedState::Missing),
        ("edited by hand", Some(edited.into_bytes()), GeneratedState::Modified),
        ("seal removed", Some(without_seal(&now).into_bytes()), GeneratedState::Modified),
        ("text after the seal", Some(after_seal), GeneratedState::Modified),
        ("empty", Some(vec![]), GeneratedState::Modified),
        ("no final newline", Some(now[..now.len() - 1].to_vec()), GeneratedState::Modified),
    ];
    for (name, on_disk, want) in cases {
        assert_eq!(classify_generated(on_disk.as_deref(), &now), want, "{name}");
    }
}

// manifestSha256 is of what a lock rests on: the file's layout and comments do not change it, nor
// does the project's own version, and every other field does.
#[test]
fn manifest_hash_is_of_the_content() {
    let want = r#"{"dependencies":{"hexbite":"1.1.0","tincan":"1.0.0"},"kind":"bin","name":"demo","schema":1,"toolchain":"0.1.0"}"#;
    let dir = temp_dir("manifest");
    for text in [
        demo().text(),
        demo().text().replacen("version = \"0.1.0\"", "version = \"0.2.7\"", 1),
        "# mine\ntoolchain = '0.1.0'\nversion = \"0.1.0\" # mine\nkind = \"bin\"\nname = \"demo\"\nschema = 1\n[dependencies]\ntincan = \"1.0.0\"\n\nhexbite = \"1.1.0\"\n".to_string(),
    ] {
        fs::write(dir.join(MANIFEST_FILE), text).unwrap();
        assert_eq!(manifest_sha256(&read_manifest(&dir).unwrap()).unwrap(), sha256(want.as_bytes()));
    }
    type Change = fn(&mut Manifest);
    let changes: [(&str, Change); 13] = [
        ("name", |m| m.name = "other".into()),
        ("kind", |m| m.kind = "lib".into()),
        ("toolchain", |m| m.toolchain = "0.2.0".into()),
        ("a need", |m| *m.dependencies.get_mut("tincan").unwrap() = "1.0.1".into()),
        ("no need", |m| m.dependencies.clear()),
        ("description", |m| m.description = Some("Frames".into())),
        ("homepage", |m| m.homepage = Some("https://example.org/demo".into())),
        ("license", |m| m.license = Some("MIT".into())),
        ("const-eval", |m| m.const_eval = true),
        ("large", |m| m.large = true),
        ("crate-features", |m| m.crate_features = ["std".to_string()].into()),
        ("crate-edition", |m| m.crate_edition = Some("2021".into())),
        ("crate-env", |m| m.crate_env = [("A".to_string(), "1".to_string())].into()),
    ];
    for (what, change) in changes {
        let mut m = demo();
        change(&mut m);
        assert_ne!(manifest_sha256(&m).unwrap(), sha256(want.as_bytes()), "{what}");
    }
    remove_tree(&dir).unwrap();
}

#[test]
fn read_manifest_rejects() {
    let with = |old: &str, new: &str| demo().text().replacen(old, new, 1);
    let cases = [
        ("unknown field", with("kind", "registry = \"x\"\nkind"), "line 3: registry: "),
        ("duplicate key", with("kind", "name = \"demo\"\nkind"), "line 3: duplicate key name"),
        ("invalid dependency", with("\"1.1.0\"", "\"^1.0\""), "line 8: dependencies.hexbite: "),
        ("missing field", with("toolchain = \"0.1.0\"\n", ""), "toolchain: is required"),
        ("too large", " ".repeat(rack_schema::MAX_MANIFEST_BYTES + 1), "more than 65536"),
    ];
    for (name, body, mention) in cases {
        let dir = temp_dir("reject");
        fs::write(dir.join(MANIFEST_FILE), body).unwrap();
        let err = read_manifest(&dir).expect_err(name);
        assert!(err.code == Code::InvalidManifest && err.to_string().contains(mention), "{name}: {err}");
        remove_tree(&dir).unwrap();
    }
    let dir = temp_dir("none");
    assert_eq!(read_manifest(&dir).unwrap_err().code, Code::InvalidArgument, "no rack.toml");
    remove_tree(&dir).unwrap();
}

// Cans of the tests alone are given to the tests alone, and a library leaves its tests out where it is read from the registry. What a
// crate without any generates is as it was.
#[test]
fn test_dependencies_are_given_to_the_tests() {
    for kind in ["lib", "bin"] {
        let mut m = manifest("example", kind, "1.0.0", "0.1.0", &[("tincan", "1.0.0")]);
        let before = without_seal(&generate_build(&m, tested()).unwrap());
        assert!(!before.contains("test_deps") && !before.contains("has_tests"), "{before}");
        m.test_dependencies.insert("hexbite".into(), "1.1.0".into());
        let left_out = if kind == "lib" { "    has_tests = module_version() == \"\",\n" } else { "" };
        let want = before.replacen("        \"@tincan//:tincan\",\n    ],\n", &format!("        \"@tincan//:tincan\",\n    ],\n    test_deps = [\n        \"@hexbite//:hexbite\",\n    ],\n{left_out}"), 1);
        assert_eq!(without_seal(&generate_build(&m, tested()).unwrap()), want);
        // Where the proofs of a can of the tests alone are missing, the harness alone gets no verdict; where those of another are,
        // the program does not either, and what is built beside it has no tests.
        let unproved_harness = want.replacen("    crate = \":example\",\n", "    crate = \":example\",\n    proved = False,\n", 1);
        assert_eq!(without_seal(&generate_build_staged(&m, &Staging { no_verdict: Some(NoVerdict::Tests), ..staging(tested()) }).unwrap()), unproved_harness);
        let neither = without_seal(&generate_build_staged(&m, &Staging { no_verdict: Some(NoVerdict::Crate), ..staging(tested()) }).unwrap());
        assert_eq!((neither.matches("test_deps").count(), neither.matches("proved = False").count()), (1, if kind == "bin" { 2 } else { 1 }), "{neither}");
        // A build of what uses the library alone has the same crate, and nothing of its tests or of their cans.
        if kind == "lib" {
            let without = without_seal(&generate_build_staged(&m, &Staging { tests_left_out: true, ..staging(tested()) }).unwrap());
            assert_eq!(without.matches("    has_tests = False,\n").count(), 1, "{without}");
            let harness = before.find("\nrattle_test(").unwrap();
            assert_eq!(without.replacen("    has_tests = False,\n", "", 1), before[..harness].replacen(", \"rattle_test\"", "", 1));
        }
        // Its own project resolves them with the others; its module still has no version, by which the two readers are told apart.
        let module = without_seal(&generate_module(&m, &test_toolchain()).unwrap());
        assert!(module.contains("module(name = \"can.example\")\n") && module.ends_with("\nbazel_dep(name = \"can.hexbite\", version = \"1.1.0\", repo_name = \"hexbite\")\nbazel_dep(name = \"can.tincan\", version = \"1.0.0\", repo_name = \"tincan\")\n"), "{module}");
    }
}

// A build.rt is a step of its own before the crate, with `process` and the cans of its own table. rack takes its results in its
// place where it ran the script itself, and the crate is the same in both.
#[test]
fn a_build_script_is_compiled_with_its_own_cans_and_its_results_taken_in_its_place() {
    let mut m = demo();
    m.build_dependencies = [("cc".to_string(), "0.1.0".to_string())].into();
    let shown = Shown { script: true, ..tested() };
    let own = without_seal(&generate_build(&m, shown).unwrap());
    let script = r#"
rattle_build_script(
    name = "demo.build_script",
    crate = "demo",
    version = module_version(),
    deps = [
        "@rattle//library/process",
        "@cc//:cc",
    ],
)
"#;
    let results = "\nrattle_build_script(\n    name = \"demo.build_script\",\n    crate = \"demo\",\n    version = module_version(),\n    ran_in = \".rack/ran/out\",\n    said = \".rack/ran/said\",\n)\n";
    let used = "    build_script = \":demo.build_script\",\n";
    assert!(own.contains("load(\"@rattle//bazel:rules.bzl\", \"rattle_binary\", \"rattle_build_script\", \"rattle_test\")\n"), "{own}");
    assert_eq!((own.matches(script).count(), own.matches(used).count()), (1, 1), "{own}");
    assert_eq!(without_seal(&generate_build_staged(&m, &Staging { script_ran: true, ..staging(shown) }).unwrap()), own.replace(script, results));
    // The crate itself is not given the script's cans, and without the file nothing says that there are any but MODULE.bazel.
    let without = own.replace(script, "").replace(used, "").replace(" \"rattle_build_script\",", "");
    assert_eq!(without_seal(&generate_build(&m, tested()).unwrap()), without);
    assert!(!without.contains("cc"), "{without}");
    let module = without_seal(&generate_module(&m, &test_toolchain()).unwrap());
    assert!(module.contains("bazel_dep(name = \"can.cc\", version = \"0.1.0\", repo_name = \"cc\")\n"), "{module}");

    // A program that is built without a verdict too, beside the proved one, takes the same results.
    let both = without_seal(&generate_build_staged(&m, &Staging { script_ran: true, no_verdict: Some(NoVerdict::Crate), ..staging(shown) }).unwrap());
    assert_eq!((both.matches(results).count(), both.matches(used).count()), (1, 2), "{both}");
}

// A crate is given the libraries that the compiler asked for, and `process` is foreign code of every program above it, which the toolchain's C starts
// programs by. No line of rack.toml says so, and the crate has none of its own.
#[test]
fn a_crate_that_is_given_process_has_foreign_code() {
    let names = Shown { given: Given { own: libraries(&["process"]), ..Given::default() }, ..tested() };
    let without_it = |text: &str| text.replace("        \"@rattle//library/process\",\n", "");
    let lib = manifest("runner", "lib", "0.1.0", "0.1.0", &[("hexbite", "1.1.0")]);
    let library = without_seal(&generate_build(&lib, names).unwrap());
    assert!(library.contains("    deps = [\n        \"@rattle//library/std\",\n        \"@rattle//library/process\",\n        \"@hexbite//:hexbite\",\n    ],\n)\n"), "{library}");
    assert!(library.contains("    crate = \":runner\",\n    cc_deps = [],\n    axioms = [\n        \"process\",\n    ],\n"), "{library}");
    // But for that, the library's own rule is as it was.
    let plain = without_seal(&generate_build(&lib, tested()).unwrap());
    let rule = |text: &str| text.split("\nrattle_test(").next().unwrap().to_string();
    assert_eq!(without_it(&rule(&library)), rule(&plain));

    let own = Linked::alone("demo", names);
    assert_eq!((own.program.crates.iter().map(String::as_str).collect::<Vec<_>>(), own.program.called), (vec!["process"], false));
    let program = without_seal(&generate_build(&demo(), names).unwrap());
    assert!(program.contains("    cc_deps = [],\n    o3 = True,\n    axioms = [\n        \"process\",\n    ],\n)\n"), "{program}");
    assert_eq!(Linked::named_in(program.as_bytes()), own);
    // With C of its own too, it names both.
    let both = Shown { foreign: rack_source::ForeignCode { calls: true, ..Default::default() }, ..names };
    assert!(without_seal(&generate_build(&demo(), both).unwrap()).contains("    axioms = [\n        \"demo\",\n        \"process\",\n    ],\n"));
}

// What only the tests ask for is theirs: the crate has none of it, and a program above it is proved as a whole though its tests start programs. The file
// is the record of it all, and a crate that asks for nothing has the file that it always had.
#[test]
fn a_library_that_only_tests_name_is_given_to_them_alone() {
    let given = Given { own: libraries(&["alloc"]), tests: libraries(&["arena", "process"]), script: libraries(&["heap", "process"]) };
    let shown = Shown { given, script: true, ..tested() };
    let mut lib = manifest("runner", "lib", "0.1.0", "0.1.0", &[("hexbite", "1.1.0")]);
    let build = generate_build(&lib, shown).unwrap();
    let text = without_seal(&build);
    let label = |l: &str| format!("        \"@rattle//library/{l}\",\n");
    let lists = format!("    deps = [\n{}{}        \"@hexbite//:hexbite\",\n    ],\n    test_deps = [\n{}{}    ],\n", label("std"), label("alloc"), label("arena"), label("process"));
    assert!(text.contains(&lists) && text.contains(&format!("    deps = [\n{}{}    ],\n)\n", label("heap"), label("process"))), "{text}");
    assert_eq!(Given::on_record(&build), given);
    let linked = Linked::alone("runner", shown);
    assert!(!linked.program.any() && linked.tests.crates.contains("process"), "{linked:?}");
    // The library may have cans of its tests too, and whoever uses it is spared all that.
    lib.test_dependencies = [("tincan".to_string(), "1.0.0".to_string())].into();
    let text = without_seal(&generate_build(&lib, shown).unwrap());
    assert!(text.contains(&format!("{}        \"@tincan//:tincan\",\n    ],\n", label("process"))), "{text}");
    let spared = without_seal(&generate_build_staged(&lib, &Staging { tests_left_out: true, ..staging(shown) }).unwrap());
    assert!(!spared.contains("test_deps") && spared.contains(&label("alloc")), "{spared}");
    // One in both lists is not what rack writes, and Bazel would refuse it.
    let twice = String::from_utf8(build).unwrap().replace(&label("arena"), &format!("{}{}", label("alloc"), label("arena")));
    assert_eq!(Given::on_record(twice.as_bytes()), given);
}

// The programs of src/bin have no file of their own: their package's has them on record, whether it has a crate itself or not.
#[test]
fn a_package_has_its_programs_on_record() {
    let programs = [("one".to_string(), Given { own: libraries(&["alloc"]), ..Given::default() }), ("two".to_string(), Given::default())];
    let plain = generate_build(&demo(), tested()).unwrap();
    let text = with_programs(plain.clone(), &programs);
    assert!(sealed(&text) && without_seal(&text).starts_with(&without_seal(&plain)));
    let list = "PROGRAMS = {\n    \"one\": {\n        \"deps\": [\"alloc\"],\n        \"test_deps\": [],\n    },\n    \"two\": {\n        \"deps\": [],\n        \"test_deps\": [],\n    },\n}\n";
    assert!(without_seal(&text).ends_with(list), "{}", without_seal(&text));
    assert_eq!((Given::of_program(&text, "one"), Given::of_program(&text, "two"), Given::on_record(&text)), (programs[0].1, programs[1].1, Given::default()));
    assert_eq!(with_programs(plain.clone(), &[]), plain);
}

// Rattle links a program with foreign code by the C compiler, and proves it with the contracts of that code on trust: BUILD.bazel names
// each crate that has any, wherever below the program it is, and a library names none but says that it has some itself.
#[test]
fn a_program_names_the_crates_whose_foreign_code_it_is_linked_with() {
    let calls = Shown { foreign: rack_source::ForeignCode { calls: true, ..Default::default() }, ..tested() };
    let own = |m: &Manifest, shown: Shown, linked: &Linked| without_seal(&generate_build_over(m, shown, linked).unwrap());
    let foreign = |crates: &[&str], called: bool| Foreign { crates: crates.iter().map(|c| c.to_string()).collect(), called };

    // One below the program, and one that its tests alone use.
    let linked = Linked { program: foreign(&["tincan"], false), tests: foreign(&["gauge", "tincan"], false) };
    let program = own(&demo(), tested(), &linked);
    assert!(program.contains("    cc_deps = [],\n    o3 = True,\n    axioms = [\n        \"tincan\",\n    ],\n)\n"), "{program}");
    assert!(program.contains("    crate = \":demo\",\n    cc_deps = [],\n    axioms = [\n        \"gauge\",\n        \"tincan\",\n    ],\n)\n"), "{program}");
    assert_eq!((crate_target(&demo(), &linked), crate_target(&demo(), &Linked::default())), ("demo.crate".into(), "demo".into()));

    // With a build script, the libraries come from that.
    let scripted = Shown { script: true, ..calls };
    let lib = manifest("crc", "lib", "0.1.0", "0.1.0", &[]);
    for (shown, libraries) in [(calls, ""), (scripted, "\":crc.build_script\"")] {
        let library = own(&lib, shown, &Linked::alone("crc", shown));
        assert!(library.contains(&format!("    cc_deps = [{libraries}],\n)\n")) && library.contains("    cc_deps = [],\n    axioms = [\n        \"crc\",\n    ],\n"), "{library}");
        assert_eq!(library.matches("axioms").count(), 1, "a library's own proofs take nothing on trust that has to be named: {library}");
    }
    // Its tests are a program of their own, which takes the options for the linker that the script gave, as the crate's program does. The file
    // that the crate itself has does not say so: the cans that are published with one would be refused.
    let tests_of = |text: &str| text.split("rattle_test(").nth(1).unwrap().to_string();
    let staged = |shown: Shown, linked: Linked| tests_of(&without_seal(&generate_build_staged(&lib, &Staging { linked, script_ran: shown.script, ..staging(shown) }).unwrap()));
    let tests = staged(scripted, Linked::alone("crc", scripted));
    assert!(tests.contains("    crate = \":crc\",\n    build_script = \":crc.build_script\",\n    cc_deps = [\":crc.build_script\"],\n    axioms = ["), "{tests}");
    assert_eq!(tests_of(&own(&lib, scripted, &Linked::alone("crc", scripted))), "\n    name = \"crc_test\",\n    crate = \":crc\",\n    cc_deps = [],\n    axioms = [\n        \"crc\",\n    ],\n)\n");
    // A script that links nothing gives them none, whatever is below the crate.
    let quiet = Shown { script: true, ..tested() };
    for (shown, linked) in [(quiet, Linked::alone("crc", quiet)), (quiet, linked.clone()), (calls, Linked::alone("crc", calls))] {
        let tests = staged(shown, linked);
        assert!(!tests.contains("build_script"), "{tests}");
    }
    // A library that has none itself says nothing of what is below it, but for its tests.
    let above = own(&lib, tested(), &linked);
    assert!(!above.split("rattle_test(").next().unwrap().contains("cc_deps") && above.contains("\"gauge\""), "{above}");

    // No verdict: where C calls in, on a Mac, and where the proofs of a library are missing, which leaves the program unproved.
    let called = Linked { program: foreign(&["tincan"], true), tests: foreign(&["tincan"], true) };
    let over = Staging { shown: tested(), linked: linked.clone(), ..staging(tested()) };
    for text in [own(&demo(), tested(), &called), without_seal(&generate_build_staged(&demo(), &Staging { loads_foreign_code: true, ..over.clone() }).unwrap())] {
        assert_eq!((text.matches("    verdict = False,\n").count(), text.matches("axioms").count()), (2, 0), "{text}");
    }
    let unproved = without_seal(&generate_build_staged(&demo(), &Staging { no_verdict: Some(NoVerdict::Crate), ..over }).unwrap());
    let beside = unproved.split("name = \"demo.unproved\"").nth(1).unwrap();
    assert!(beside.contains("    cc_deps = [],\n    o3 = True,\n    proved = False,\n)\n") && !beside.contains("axioms"), "{unproved}");
}
