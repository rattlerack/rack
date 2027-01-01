//! What rack says of a failure whose cause it knows: the compiler's words are played, as toolchain 0.33.440 says them, first for each cause by
//! itself, and then through the commands.

use std::fs;
use std::path::{Path, PathBuf};

use rack_bazel::{Confine, RunResult, Spec};
use rack_failure::{Code, Error, Failure, Result};
use rack_registrytest::{Home, Library};
use rack_transport::Cancel;

use crate::members_test::{lock_by_hand as lock_members, workspace, write};
use crate::script_test::{Machine, machine};
use crate::workflow_test::{Fixture, lock_by_hand};
use crate::*;

const NOT_FOUND: &str = "is no child of the module that writes it and no module that a `use` line of it brings, and it is neither this library's name nor that of a library that it declares as a dependency";
const NO_VARIABLE: &str = "the build gives no variable of this name, as with `--env`";
const NO_CODE: &str = "the codegen interfaces don't describe `core::sync::atomic::plain::Atomic`, so one is out of date, or a constant needs it and the crate's rule lacks `const_eval = True`";

fn error(message: &str, place: &str) -> String {
    format!("error: {message}\n --> {place}\n  |\n1 | the line\n  | ^^^\n\n")
}

fn nothing_named(name: &str, place: &str) -> String {
    error(&format!("nothing named `{name}` is in scope"), place)
}

/// The open goal of a function that returns a constant whose value its proof does not know.
fn open_goal(constant: &str, place: &str) -> String {
    format!(
        "error: `fixed` has goals that its tactic doesn't prove\n --> {place}\n  |\n3 | pub fn fixed() -> Option<u8> ensures {{ result ≡ Some 7 }} {{ {constant} }}\n  | ^\n      this-call : ThisCall\n      {constant} : {{ result : option-Option-Value ℕ; range-variants : {{ Some : (this-field-0 : ℕ) → ({constant}.result ≡ option-Option-make-Some ℕ this-field-0) → this-field-0 < (2 ^ 8); }}; }}\n    goal returns, line 3 : ⟦result ≡ Some 7⟧ where result = {constant}.result\n      -- change the statement\n\nfound 1 error\n"
    )
}

/// What rack makes of an error of a run of `st` in which the compiler said this: the message, the hint and the note of each failure.
fn told(st: &Staged, said: &str) -> (String, Option<String>, Vec<String>) {
    let e = st.explained(rack_bazel::compiler_error(Error::new(Code::ProofFailed, "a proof does not check"), said));
    let notes = e.failures.iter().map(|f| if let Failure::Compiler { note, .. } = f { note.clone() } else { panic!("{f:?}") }).collect();
    (e.message.clone(), e.hinted().map(String::from), notes)
}

/// A toolchain's folder that lists these crates in its library.
fn toolchain(home: &Home, crates: &[&str]) -> PathBuf {
    let dir = home.path().join("toolchain");
    fs::create_dir_all(&dir).unwrap();
    fs::write(dir.join(rack_schema::TOOLCHAIN_INVENTORY_NAME), crates.iter().map(|c| format!("00  rattle/library/{c}/BUILD.bazel\n")).collect::<String>()).unwrap();
    dir
}

const LIBRARY: [&str; 10] = ["access", "alloc", "arena", "bump", "core", "global", "heap", "os", "process", "std"];

/// A build of these, whose rack.toml files say nothing of const-eval, as those from before `rack init` wrote it.
fn told_of(top: &Path, targets: &[&str]) -> Staged {
    let mut st = crate::members_test::staged(top, targets);
    st.workspace.members.iter_mut().for_each(|m| m.manifest.const_eval = false);
    st
}

/// A project alone with this source, which its BUILD.bazel gives these libraries too.
fn project(home: &Home, source: &str, given: &[&str]) -> Staged {
    let dir = rack_project::init(home.path(), &format!("wire{}", fs::read_dir(home.path()).unwrap().count()), "lib", &generation_toolchain("0.1.0")).unwrap().path;
    fs::write(dir.join("src/lib.rt"), source).unwrap();
    give(&dir, given);
    let name = rack_project::read_manifest(&dir).unwrap().name;
    Staged { toolchain_dir: toolchain(home, &LIBRARY), ..told_of(&dir, &[&name]) }
}

fn give(dir: &Path, given: &[&str]) {
    let file = dir.join("BUILD.bazel");
    let labels: String = given.iter().map(|g| format!("        \"@rattle//library/{g}\",\n")).collect();
    let text = fs::read_to_string(&file).unwrap();
    assert!(text.contains("        \"@rattle//library/std\",\n"), "{text}");
    fs::write(&file, text.replacen("        \"@rattle//library/std\",\n", &format!("{labels}        \"@rattle//library/std\",\n"), 1)).unwrap();
}

#[test]
fn each_cause_in_a_projects_own_crate_has_its_sentence() {
    let home = Home::new("explain-own");
    let at = "src/lib.rt:1:5";
    for (source, given, said, want) in [
        ("use alloc::vec::Vec;", &[][..], nothing_named("alloc", at), "`alloc` is a library of the toolchain that BUILD.bazel does not give this crate yet: run `rack lock`"),
        ("access::lent_local! { }", &[], error("no macro named `lent_local` is in scope", "src/lib.rt:1:1"), "`access` is a library of the toolchain that BUILD.bazel does not give this crate yet: run `rack lock`"),
        ("", &[], error(&format!("module `Rattle.arena`: not found: `Rattle.arena` {NOT_FOUND}"), "proofs/Lib.antt:2:6"), "`arena` is a library of the toolchain that BUILD.bazel does not give this crate yet: run `rack lock`"),
        ("", &[], error(&format!("module `Rattle.process.specs`: not found: `Rattle` {NOT_FOUND}"), "src/lib.rt:1:8"), "`process` is a library of the toolchain that BUILD.bazel does not give this crate yet: run `rack lock`"),
        ("use heap::S;", &["heap"], error("`heap` could mean more than one thing", at), "`heap` is a library of the toolchain that this crate is given, and the name of something else in it: write `self::heap` or `crate::heap` for a module of your own, or run `rack lock` if you no longer use the library"),
        ("static N: AtomicUsize = AtomicUsize::new(0);", &[], error(NO_CODE, "src/lib.rt:1:1"), "a constant of this crate needs another crate's code or layout: write `const-eval = true` in rack.toml, above [dependencies], then run `rack lock`"),
        ("use env!(\"KEY\");", &[], error(NO_VARIABLE, at), "rack gives a crate no variables but those of its `[crate-env]` and its build script, and `KEY` is none of them: write `KEY = \"VALUE\"` in [crate-env] of rack.toml, or have build.rt print `cargo::rustc-env=KEY=VALUE`"),
        ("use m!(\"KEY\");", &[], error(NO_VARIABLE, at), "rack gives a crate no variables but those of its `[crate-env]` and its build script, and this is none of them: write `NAME = \"VALUE\"` in [crate-env] of rack.toml, or have build.rt print `cargo::rustc-env=NAME=VALUE`"),
        ("", &[], error(&format!("module `mathlib`: not found: `mathlib` {NOT_FOUND}"), "proofs/Lib.antt:2:5"), "rack gives no AnTT library beside Rattle's, and this crate has no module `mathlib`: copy the files of it that you need into proofs/"),
        ("", &[], error("this rests on the axiom `Prim.Axiom.lem`", "proofs/Lib.antt:1:1"), "the proofs of this crate rest on the axiom `Prim.Axiom.lem`, and rack accepts none: prove it without that"),
        ("use alloc::string::String;", &["alloc"], nothing_named("string", "src/lib.rt:1:12"), "Rattle's `alloc` has no `string`, unlike Rust's, and its `std` has: write `std::string`"),
        ("use std::alloc::System;", &[], nothing_named("System", "src/lib.rt:1:17"), "Rattle's `std` has no `alloc::System`: its library is its own, and lacks some of what Rust's has"),
        ("use alloc::vec::Vec;", &[], nothing_named("alloc", "build.rt:1:5"), "`alloc` is a library of the toolchain that BUILD.bazel does not give build.rt yet: run `rack lock`"),
        ("use env!(\"KEY\");", &[], error(NO_VARIABLE, "build.rt:1:5"), "rack gives build.rt no variable `KEY` as it is compiled: read it as the script runs, with `std::env::var`"),
    ] {
        let st = project(&home, source, given);
        fs::write(st.top.join("build.rt"), source).unwrap();
        assert_eq!(told(&st, &said), (want.into(), None, vec![want.into()]), "{said}");
    }
}

#[test]
fn an_error_with_another_cause_is_told_as_the_compiler_does() {
    let home = Home::new("explain-none");
    for (source, given, said) in [
        ("pub fn f() -> u8 { heap }", &[][..], nothing_named("heap", "src/lib.rt:1:20")),
        ("use serde::Serialize;", &[], nothing_named("serde", "src/lib.rt:1:5")),
        // BUILD.bazel gives it: the compiler was not told so for another reason, or the name is a module's of its own.
        ("use alloc::vec::Vec;", &["alloc"], nothing_named("alloc", "src/lib.rt:1:5")),
        ("use heap::S;", &[], nothing_named("S", "src/lib.rt:1:11")),
        ("use heap::S;", &[], error("`heap` could mean more than one thing", "src/lib.rt:1:5")),
        // The library's own source is nobody's here.
        ("", &[], nothing_named("alloc", "external/rattle+/library/std/src/lib.rt:1:5")),
        ("", &[], nothing_named("alloc", "external/can.stranger+/src/lib.rt:1:5")),
    ] {
        let st = project(&home, source, given);
        assert_eq!(told(&st, &said), ("a proof does not check".into(), None, vec![String::new()]), "{said}");
    }
    // The setting is on, so what the compiler was given of the crates below is what is out of date.
    let mut st = project(&home, "", &[]);
    st.workspace.members[0].manifest.const_eval = true;
    assert_eq!(told(&st, &error(NO_CODE, "src/lib.rt:1:1")).0, "a proof does not check");
}

#[test]
fn all_the_libraries_that_a_crate_lacks_are_told_at_once_and_other_causes_after_them() {
    let home = Home::new("explain-many");
    let st = project(&home, "use heap::trim;\nuse alloc::vec::Vec as V;\nuse serde::S;\nuse env!(\"KEY\");\n", &[]);
    let said = [nothing_named("heap", "src/lib.rt:1:5"), nothing_named("alloc", "src/lib.rt:2:5"), nothing_named("serde", "src/lib.rt:3:5"), error(NO_VARIABLE, "src/lib.rt:4:5")].concat();
    let (message, hint, notes) = told(&st, &said);
    assert_eq!(message, "`alloc` and `heap` are libraries of the toolchain that BUILD.bazel does not give this crate yet: run `rack lock`");
    let variable = "rack gives a crate no variables but those of its `[crate-env]` and its build script, and `KEY` is none of them: write `KEY = \"VALUE\"` in [crate-env] of rack.toml, or have build.rt print `cargo::rustc-env=KEY=VALUE`";
    assert_eq!(hint.as_deref(), Some(variable));
    let one = |name: &str| format!("`{name}` is a library of the toolchain that BUILD.bazel does not give this crate yet: run `rack lock`");
    assert_eq!(notes, [one("heap"), one("alloc"), String::new(), variable.into()]);

    // A toolchain from before a library.
    let st = Staged { toolchain_dir: toolchain(&home, &["alloc", "core", "std"]), ..st };
    let (message, hint, _) = told(&st, &said);
    assert_eq!(message, "toolchain 0.1.0 does not have `heap`, a library that this crate uses: select a newer one with `rack toolchain use`");
    assert_eq!(hint.unwrap(), format!("{}. {variable}", one("alloc")));
}

#[test]
fn a_member_a_program_a_can_and_a_recipe_are_told_apart() {
    let home = Home::new("explain-whose");
    let top = workspace(home.path());
    for (folder, file) in [("crates/b", "src/lib.rt"), ("crates/b", "build.rt")] {
        fs::write(top.join(folder).join(file), "use alloc::vec::Vec;\n").unwrap();
    }
    let st = Staged { toolchain_dir: toolchain(&home, &LIBRARY), ..told_of(&top, &["mid"]) };
    let of_mid = "`alloc` is a library of the toolchain that crates/b/BUILD.bazel does not give the crate mid yet: run `rack lock`";
    // As a build, a trial and a message about the stage name its files.
    for place in ["external/can.mid+/src/lib.rt:1:5", "../can.mid+/src/lib.rt:1:5", ".rack/members/mid/src/lib.rt:1:5"] {
        assert_eq!(told(&st, &nothing_named("alloc", place)).0, of_mid, "{place}");
    }
    assert_eq!(told(&st, &nothing_named("alloc", "external/can.mid+/build.rt:1:5")).0, "`alloc` is a library of the toolchain that crates/b/BUILD.bazel does not give crates/b/build.rt yet: run `rack lock`");
    assert_eq!(told(&st, &error(NO_CODE, "external/can.mid+/src/lib.rt:1:1")).0, "a constant of the crate mid needs another crate's code or layout: write `const-eval = true` in crates/b/rack.toml, above [dependencies], then run `rack lock`");

    // The programs of a package.
    let dir = rack_project::init(home.path(), "tool", "bin", &generation_toolchain("0.1.0")).unwrap().path;
    fs::create_dir_all(dir.join("src/bin")).unwrap();
    fs::write(dir.join("src/bin/serve.rt"), "use alloc::vec::Vec;\nfn main() {}\n").unwrap();
    let mut st = Staged { toolchain_dir: toolchain(&home, &LIBRARY), ..told_of(&dir, &["tool"]) };
    st.workspace = st.workspace.unrolled(&dir).unwrap();
    assert_eq!(told(&st, &nothing_named("alloc", "external/can.serve+/src/main.rt:1:5")).0, "`alloc` is a library of the toolchain that the program serve is not given yet: run `rack lock`");
    assert_eq!(told(&st, &error(NO_CODE, "external/can.serve+/src/main.rt:2:1")).0, "a constant of the program serve needs another crate's code or layout: write `const-eval = true` in rack.toml, above [dependencies], then run `rack lock`");

    // A can that is built by itself, as the registry does and an installation: nobody there can edit it.
    let can = Staged { whose: Whose::Cans, ..project(&home, "use alloc::vec::Vec;", &[]) };
    let name = can.targets[0].clone();
    assert_eq!(told(&can, &nothing_named("alloc", "src/lib.rt:1:5")).0, format!("the can {name} is broken: its BUILD.bazel lacks `alloc`, which its source uses. Use another version of it, or tell its author"));
    let recipe = Staged { whose: Whose::Recipes, ..can };
    assert_eq!(told(&recipe, &error(NO_CODE, "src/lib.rt:1:1")).0, "a constant of this crate needs another crate's code or layout: write `const-eval = true` in the recipe, above [dependencies]");
    assert_eq!(told(&recipe, &nothing_named("alloc", "src/lib.rt:1:5")).0, "`alloc` is a library of the toolchain that the recipe's can does not give this crate: run `rack can prepare --recipe` again");
}

/// A constant whose value the proofs of a crate without `const-eval` do not know.
const FIXED: &str = "/// Seven.\npub const FIXED: Option<u8> = Some(3 + 4);\n";

#[test]
fn an_open_goal_that_lacks_a_constants_value_names_the_constant() {
    let home = Home::new("explain-constant");
    let mut st = project(&home, &format!("{FIXED}pub fn fixed() -> Option<u8> ensures {{ result ≡ Some 7 }} {{ FIXED }}\n"), &[]);
    let want = "the proof does not know the value of `FIXED` (src/lib.rt:2), since this crate is built without `const-eval`. If the goal needs it, write `const-eval = true` in rack.toml, above [dependencies], and run `rack lock`";
    for constant in ["FIXED", "FIXED-a"] {
        assert_eq!(told(&st, &open_goal(constant, "src/lib.rt:3:1")), ("a proof does not check".into(), Some(want.into()), vec![want.into()]), "{constant}");
    }
    // A goal that has nothing of it, or of a constant of a like name, and a crate that has the setting.
    for constant in ["OTHER", "FIXED_TOO", "fixed"] {
        assert_eq!(told(&st, &open_goal(constant, "src/lib.rt:3:1")).1, None, "{constant}");
    }
    st.workspace.members[0].manifest.const_eval = true;
    assert_eq!(told(&st, &open_goal("FIXED", "src/lib.rt:3:1")).1, None);
    // Its value is a plain literal, which every proof knows.
    let st = project(&home, "pub const FIXED: Option<u8> = Some(7);\n", &[]);
    assert_eq!(told(&st, &open_goal("FIXED", "src/lib.rt:3:1")).1, None);
}

#[test]
fn a_constant_of_a_member_below_is_named_with_that_member() {
    let home = Home::new("explain-below");
    let top = workspace(home.path());
    fs::write(top.join("crates/a/src/lib.rt"), FIXED).unwrap();
    let st = told_of(&top, &["app"]);
    let (message, hint, _) = told(&st, &open_goal("FIXED", "external/can.app+/src/main.rt:3:1"));
    assert_eq!(message, "a proof does not check");
    assert_eq!(hint.unwrap(), "the proof does not know the value of `FIXED` (crates/a/src/lib.rt:2), since the crate floor is built without `const-eval`. If the goal needs it, write `const-eval = true` in crates/a/rack.toml, above [dependencies], and run `rack lock`");
    // floor uses neither of those above it.
    fs::write(top.join("crates/a/src/lib.rt"), "").unwrap();
    fs::write(top.join("crates/b/src/lib.rt"), FIXED).unwrap();
    assert_eq!(told(&st, &open_goal("FIXED", "external/can.floor+/src/lib.rt:3:1")).1, None);
}

/// Bazel, in whose runs with this target one step fails, by what the compiler says.
#[derive(Clone)]
struct Refusing {
    machine: Machine,
    target: &'static str,
    kind: &'static str,
    says: String,
}

impl Confine for Refusing {
    fn run(&self, cancel: &Cancel, spec: &Spec) -> Result<RunResult> {
        if spec.command.iter().any(|w| w == "mod") || !spec.command.iter().any(|w| w.ends_with(self.target)) {
            return self.machine.run(cancel, spec);
        }
        spec.stderr.as_ref().unwrap().lock().unwrap().write_all(self.says.as_bytes()).unwrap();
        let logs = spec.export_dir.as_ref().unwrap().join("logs");
        fs::create_dir_all(&logs).unwrap();
        let failed = format!("{{\"id\":{{}},\"action\":{{\"success\":false,\"exitCode\":1,\"label\":\"@@//:app\",\"type\":\"{}\",\"failureDetail\":{{\"spawn\":{{\"code\":\"NON_ZERO_EXIT\",\"spawnExitCode\":1}}}}}}}}\n", self.kind);
        fs::write(logs.join(rack_bazel::EVENTS_LOG), format!("{failed}{{\"id\":{{}},\"finished\":{{}}}}\n")).unwrap();
        Ok(RunResult { exit_code: 1, ..RunResult::default() })
    }
}

/// The failure of a command in which the step of this kind refuses a target with these words.
fn refused<T: std::fmt::Debug>(f: &Fixture, (target, kind): (&'static str, &'static str), says: &str, go: impl Fn(&Env) -> Result<T>) -> Error {
    let refusing = Refusing { machine: machine(), target, kind, says: says.into() };
    let sandbox = || Ok(Box::new(refusing.clone()) as Box<dyn Confine>);
    go(&Env { sandbox: &sandbox, ..f.env() }).unwrap_err()
}

#[test]
fn every_command_that_compiles_says_what_a_crate_lacks() {
    let f = Fixture::new();
    let program = f.project("app", "bin");
    fs::write(program.join("src/main.rt"), "use bump::PerThread;\nfn main() {}\n").unwrap();
    write(&program, &rack_project::read_manifest(&program).unwrap());
    lock_by_hand(&f, &program);
    let says = nothing_named("bump", "src/main.rt:1:5");
    let want = "toolchain 0.1.0 does not have `bump`, a library that this crate uses: select a newer one with `rack toolchain use`";
    let step = ("//:app", "RattleBodies");
    for (what, e) in [
        ("build", refused(&f, step, &says, |e| build(e, &program, &Pick::Here, false))),
        ("test", refused(&f, step, &says, |e| test(e, &program, &Pick::Here, false, None, false))),
        ("verify", refused(&f, step, &says, |e| verify(e, &program, &Pick::Here, false, None))),
        ("run", refused(&f, step, &says, |e| run(e, &program, &Pick::Here, false, &|_| Ok(())))),
        ("install --path", refused(&f, step, &says, |e| install_project(e, &program, ".", None, InstallOptions::default()))),
    ] {
        assert_eq!((e.code, e.message.as_str()), (Code::BuildFailed, want), "{what}");
        let [Failure::Compiler { message, note, text, .. }] = &e.failures[..] else { panic!("{what}: {e:?}") };
        assert_eq!((message.as_str(), note.as_str(), text.as_str()), ("nothing named `bump` is in scope", want, "|\n1 | the line\n| ^^^"), "{what}: the compiler's words stay");
        assert!(e.text("log").is_some(), "{what}: {e:?}");
    }
}

#[test]
fn a_build_script_and_a_can_are_told_by_the_commands_too() {
    let f = Fixture::new();
    let dir = f.project("app", "bin");
    fs::write(dir.join("build.rt"), "use alloc::vec::Vec;\nfn main() {}\n").unwrap();
    let m = rack_project::read_manifest(&dir).unwrap();
    write(&dir, &m);
    lock_by_hand(&f, &dir);
    let e = refused(&f, ("app.build_script.program", "RattleBodies"), &error(NO_VARIABLE, "build.rt:2:1"), |e| build(e, &dir, &Pick::Here, false));
    assert_eq!(e.message, "rack gives build.rt no variable as it is compiled: read it as the script runs, with `std::env::var`");

    // A can whose BUILD.bazel lacks what its source uses, and one below it with a constant that no proof knows.
    let on = ["0.1.0"];
    f.publish(&[
        Library::new("tool", "1.0.0", &[], FIXED.into(), &on),
        Library { given: vec!["process"], ..Library::new("crc", "1.0.0", &[("tool", "1.0.0")], "use process::Command;\npub static N: AtomicUsize = AtomicUsize::new(0);\n".into(), &on) },
    ]);
    fs::remove_file(dir.join("build.rt")).unwrap();
    let mut m = rack_project::read_manifest(&dir).unwrap();
    m.dependencies.insert("crc".into(), "1.0.0".into());
    write(&dir, &m);
    let sandbox = || Ok(Box::new(machine()) as Box<dyn Confine>);
    lock(&Env { sandbox: &sandbox, ..f.env() }, &dir, &LockOptions::default()).unwrap();
    let of = |says: &str| refused(&f, ("//:app", "RattleTheorem"), says, |e| build(e, &dir, &Pick::Here, false));
    let e = of(&error(NO_CODE, "external/can.crc+/src/lib.rt:2:1"));
    assert_eq!((e.code, e.message.as_str()), (Code::ProofFailed, "the can crc is broken: a constant of its needs `const-eval = true` in its rack.toml. Use another version of it, or tell its author"));
    // Its file names `process`, so no other word of that is said.
    assert!(of(&nothing_named("process", "external/can.crc+/src/lib.rt:1:5")).message.starts_with("a proof does not check"));
    let e = of(&nothing_named("tool", "external/can.crc+/src/lib.rt:1:5"));
    assert!(e.message.starts_with("a proof does not check") && e.hinted().is_none(), "{e:?}");
    let e = of(&open_goal("FIXED", "src/main.rt:3:1"));
    assert!(e.message.starts_with("a proof does not check"), "{e}");
    assert_eq!(e.hinted(), Some("the proof does not know the value of `FIXED` in the can tool, which was published without `const-eval`. If the goal needs it, only its author can mend that, by a version with `const-eval = true` in its rack.toml"));
}

#[test]
fn a_preparation_says_what_the_crate_lacks() {
    let f = Fixture::new();
    let dir = f.project("wire", "lib");
    fs::write(dir.join("src/lib.rt"), "/// One.\npub fn one() -> u8 { env!(\"KEY\").len() }\n").unwrap();
    write(&dir, &rack_project::read_manifest(&dir).unwrap());
    lock_by_hand(&f, &dir);
    let e = refused(&f, ("//:wire", "RattleBodies"), &error(NO_VARIABLE, "src/lib.rt:2:22"), |e| can_prepare(e, &dir, &f.temp("prepared")));
    assert_eq!(e.message, "rack gives a crate no variables but those of its `[crate-env]` and its build script, and `KEY` is none of them: write `KEY = \"VALUE\"` in [crate-env] of rack.toml, or have build.rt print `cargo::rustc-env=KEY=VALUE`");
}

#[test]
fn a_lock_warns_once_of_a_crate_that_asks_for_a_feature() {
    let f = Fixture::new();
    let top = workspace(&f.temp("ws"));
    fs::write(top.join("crates/a/src/lib.rs"), "#![cfg_attr(not(feature = \"std\"), no_std)]\n#[cfg(feature = \"fast\")]\npub fn f() {}\n").unwrap();
    fs::remove_file(top.join("crates/a/src/lib.rt")).unwrap();
    fs::write(top.join("crates/b/src/fast.rs"), "// feature = \"x\"\n").unwrap();
    for folder in ["app", "crates/a", "crates/b"] {
        write(&top.join(folder), &rack_project::read_manifest(&top.join(folder)).unwrap());
    }
    lock_members(&f, &top);
    let locked = || {
        f.progress.lock().unwrap().clear();
        let sandbox = || Ok(Box::new(machine()) as Box<dyn Confine>);
        lock(&Env { sandbox: &sandbox, ..f.env() }, &top, &LockOptions::default()).unwrap();
        f.said().lines().filter(|l| l.contains("feature")).map(String::from).collect::<Vec<_>>()
    };
    assert_eq!(locked(), ["warning: crates/a/src/lib.rs:1: `feature = \"std\"` is false here, and the code that needs it is left out, since crates/a/rack.toml names no features: `crate-features = [\"std\"]` there sets this one"]);
    // Its rack.toml names it, and then its build script does instead.
    let (at, plain) = (top.join("crates/a"), rack_project::read_manifest(&top.join("crates/a")).unwrap());
    write(&at, &rack_schema::Manifest { crate_features: ["std".to_string()].into(), ..plain.clone() });
    assert_eq!(locked(), [""; 0]);
    write(&at, &plain);
    fs::write(top.join("crates/a/build.rt"), "fn main() { println!(\"cargo::rustc-cfg=feature=\\\"std\\\"\"); }\n").unwrap();
    write(&top.join("crates/a"), &rack_project::read_manifest(&top.join("crates/a")).unwrap());
    assert_eq!(locked(), [""; 0]);
}
