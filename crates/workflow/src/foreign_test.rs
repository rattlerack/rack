//! Projects with foreign code: what rack writes for them, what it says is proved, and where it refuses. Bazel is played.

use std::fs;
use std::sync::{Arc, Mutex};

use rack_bazel::Confine;
use rack_failure::Code;

use crate::script_test::Scripted;
use crate::workflow_test::want_code;
use crate::*;

const CALLS: &str = "pub mod inner;\nunsafe extern \"C\" {\n    #[total]\n    pub safe fn crc32(bytes: &[u8]) -> u32;\n}\n";
const CALLED: &str = "extern \"C\" fn compare(a: &i32, b: &i32) -> i32 { 0 }\n";

/// A program whose script links C, with this source for its functions.
fn over(source: &str) -> Scripted {
    let s = Scripted::new("true");
    s.write("src/ffi.rt", source);
    s.script("echo made > \"$OUT_DIR/libcrc.a\"; echo cargo::rustc-link-search=$OUT_DIR; echo cargo::rustc-link-lib=static=crc; echo cargo::rerun-if-changed=build.rt");
    s
}

fn silent() -> rack_bazel::Sink {
    Arc::new(Mutex::new(vec![]))
}

#[test]
fn a_verification_lists_each_foreign_contract_and_each_script() {
    let s = over(CALLS);
    let written = fs::read_to_string(s.dir.join("BUILD.bazel")).unwrap();
    assert!(written.contains("    cc_deps = [\":app.build_script\"],\n") && written.contains("    axioms = [\n        \"app\",\n    ],\n"), "{written}");
    let r = s.on(|e, dir| verify(e, dir, &Pick::Here, false, None)).0.unwrap();
    let [one] = &r.assumed["app"][..] else { panic!("{r:?}") };
    assert_eq!((one.krate.as_str(), one.function.as_str(), one.symbol.as_str()), ("app", "app::ffi::crc32", "crc32"));
    assert!(r.over_foreign.is_empty() && r.scripts == ["app"], "{r:?}");
    let report = fs::read_to_string(&r.trust_report_path).unwrap();
    for part in [
        "## Build scripts\n\n- rack ran the build script of app 0.1.0, `build.rt`, for this build outside the sandbox, with the rights of whoever ran rack.",
        "take these contracts of `app` on trust. If one of them is false, nothing that is proved of `app` holds.",
        "- `app::ffi::crc32`, of the symbol `crc32`:\n\n  ```rattle\n  #[total]\n  pub safe fn crc32(bytes: &[u8]) -> u32;\n  ```\n",
    ] {
        assert!(report.contains(part), "no {part:?} in\n{report}");
    }
    // A build has its verdict, on those contracts.
    let r = s.on(|e, dir| build(e, dir, &Pick::Here, false)).0.unwrap();
    assert_eq!((r.built[0].verdict, r.built[0].over_foreign), (Some(true), false));
}

#[test]
fn a_program_that_c_calls_gets_no_verdict_and_is_said_to_have_none_each_time() {
    let s = over(&format!("{CALLS}{CALLED}"));
    let written = fs::read_to_string(s.dir.join("BUILD.bazel")).unwrap();
    assert!(written.contains("    verdict = False,\n") && !written.contains("axioms"), "{written}");
    for unchanged in [false, true] {
        let r = s.on(|e, dir| build(e, dir, &Pick::Here, false)).0.unwrap();
        assert_eq!((r.built[0].verdict, r.built[0].over_foreign, r.built[0].unchanged_since.is_some()), (Some(false), true, unchanged));
        s.on(|e, dir| run(e, dir, &Pick::Here, false, &[], silent(), silent())).0.unwrap();
        assert!(s.f.said().contains("app as a whole is not proved, and nothing here can prove it"), "{}", s.f.said());
    }
    let r = s.on(|e, dir| verify(e, dir, &Pick::Here, false, None)).0.unwrap();
    assert!(r.assumed.is_empty() && r.over_foreign == ["app"], "{r:?}");
    let report = fs::read_to_string(&r.trust_report_path).unwrap();
    assert!(report.contains("nobody has checked that they fit together: it is linked with the foreign code of `app`."), "{report}");
}

#[test]
fn what_is_linked_has_to_be_declared_in_c() {
    let s = over("");
    let (r, runs) = s.on(|e, dir| build(e, dir, &Pick::Here, false));
    want_code("a library that nothing declares", r, Code::BuildFailed, "links foreign code (cargo::rustc-link-lib=static=crc), and no source of the crate declares a function of it");
    // The same of a script that need not run again.
    let (r, again) = s.on(|e, dir| build(e, dir, &Pick::Here, false));
    assert!(r.is_err() && (runs, again) == (1, 0), "{r:?}");
    s.write("src/ffi.rt", "\n#[rust_path = \"std\"]\nextern \"Rust\" { type String; }\n");
    want_code("a crate of Rust", s.on(|e, dir| lock(e, dir, &LockOptions::default())).0, Code::InvalidManifest, "src/ffi.rt:3: `extern \"Rust\"` calls a crate of Rust");
}

// `process` is foreign code of a program wherever below it a crate is given that, a can as well as itself, as BUILD.bazel has it on record. The toolchain
// here is one that cannot be asked, so a crate keeps what it has, until the name of no library stands in its source.
#[test]
fn a_crate_that_is_given_process_has_foreign_code_in_every_program_above() {
    let s = Scripted::new("true");
    fs::remove_file(s.dir.join("build.rt")).unwrap();
    let mut tool = rack_registrytest::Library::new("tool", "1.0.0", &[], "/// One.\npub fn one() -> bool { process::Command::new(\"true\").status().is_ok() }\n".into(), &["0.1.0"]);
    let crc = rack_registrytest::Library::new("crc", "1.0.0", &[("tool", "1.0.0")], "use std::process;\n/// One.\npub fn one() -> bool { tool::one() }\n".into(), &["0.1.0"]);
    tool.given = vec!["process"];
    s.f.publish(&[tool, crc]);
    let relock = || drop(s.on(|e, dir| lock(e, dir, &LockOptions::default())).0.unwrap());
    let mut m = rack_project::read_manifest(&s.dir).unwrap();
    m.dependencies.insert("crc".into(), "1.0.0".into());
    s.write("rack.toml", &m.text());
    relock();
    let written = fs::read_to_string(s.dir.join("BUILD.bazel")).unwrap();
    assert!(!written.contains("library/process") && written.contains("    axioms = [\n        \"process\",\n    ],\n"), "{written}");
    assert_eq!(s.on(|e, dir| build(e, dir, &Pick::Here, false)).0.unwrap().built[0].verdict, Some(true));

    m.dependencies.clear();
    s.write("rack.toml", &m.text());
    s.write("src/ffi.rt", "use process::Command;\n");
    let given = rack_project::Given { own: rack_schema::Libraries::named("process").unwrap(), ..Default::default() };
    s.write("BUILD.bazel", std::str::from_utf8(&rack_project::generate_build(&m, rack_project::Shown { given, ..rack_project::project_shows(&s.dir).unwrap() }).unwrap()).unwrap());
    relock();
    let written = fs::read_to_string(s.dir.join("BUILD.bazel")).unwrap();
    assert!(written.contains("        \"@rattle//library/std\",\n        \"@rattle//library/process\",\n    ],\n") && written.contains("        \"process\",\n"), "{written}");
    // Without the word, not a byte of it is left.
    s.write("src/ffi.rt", "use std::fs;\n");
    relock();
    assert!(!fs::read_to_string(s.dir.join("BUILD.bazel")).unwrap().contains("process"));

    m.toolchain = "0.9.0".into();
    s.write("rack.toml", &m.text());
    s.write("src/ffi.rt", "use process::Command;\n");
    want_code("a toolchain without process", s.on(|e, dir| lock(e, dir, &LockOptions::default())).0, Code::InvalidManifest, "app uses `process` of Rattle's library, and toolchain 0.9.0 has none");
}

// Somebody has the generated file name fewer crates than there are, with the seal and the lock's digest made to fit.
#[test]
fn a_file_that_names_too_few_crates_is_never_used() {
    let s = over(CALLS);
    let m = rack_project::read_manifest(&s.dir).unwrap();
    let hidden = rack_project::generate_build_over(&m, rack_project::Shown { script: true, ..Default::default() }, &Default::default()).unwrap();
    let (was, lock) = (fs::read(s.dir.join("BUILD.bazel")).unwrap(), fs::read_to_string(s.dir.join("rack.lock")).unwrap());
    let digest = rack_project::sha256(&was);
    assert_eq!(lock.matches(&digest).count(), 1);
    s.write("BUILD.bazel", std::str::from_utf8(&hidden).unwrap());
    s.write("rack.lock", &lock.replace(&digest, &rack_project::sha256(&hidden)));
    want_code("rack build", s.on(|e, dir| build(e, dir, &Pick::Here, false)).0, Code::StaleLock, "are not what rack.toml and src/ generate");
    want_code("rack verify", s.on(|e, dir| verify(e, dir, &Pick::Here, false, None)).0, Code::StaleLock, "are not what rack.toml and src/ generate");
}

// There a program loads its foreign code from a library beside it, and is in no way proved as a whole.
#[test]
fn on_a_mac_a_program_and_its_foreign_code_are_two_files() {
    let s = over(CALLS);
    let (mac, _) = s.f.mac();
    let sandbox = || Ok(Box::new(s.m.clone()) as Box<dyn Confine>);
    let e = Env { manager: &mac, sandbox: &sandbox, ..s.f.env() };
    let two = ["app", "libapp_image.dylib"];
    let r = build(&e, &s.dir, &Pick::Here, false).unwrap();
    let out = r.built[0].artifact_path.parent().unwrap();
    assert!(r.built[0].artifact_path.ends_with("app") && two.iter().all(|file| out.join(file).is_file()), "{r:?}");
    assert_eq!((r.built[0].verdict, r.built[0].over_foreign), (Some(false), true));
    let staged = s.read("BUILD.bazel").unwrap();
    assert!(staged.contains("    verdict = False,\n") && fs::read_to_string(s.dir.join("BUILD.bazel")).unwrap().contains("axioms"), "the project's own file is Linux's, and what is staged is not:\n{staged}");
    run(&e, &s.dir, &Pick::Here, false, &[], silent(), silent()).unwrap();
    assert_eq!(*s.m.started.lock().unwrap(), two);
    let installed = install_project(&e, &s.dir, ".", None, InstallOptions::default()).unwrap();
    let there = fs::canonicalize(&installed.command).unwrap();
    assert!(two.iter().all(|file| there.with_file_name(file).is_file()), "{installed:?}");
    // One of the two alone is no build.
    fs::remove_file(out.join(two[1])).unwrap();
    s.m.bazel.ran.lock().unwrap().clear();
    assert!(build(&e, &s.dir, &Pick::Here, false).unwrap().built[0].unchanged_since.is_none());

    s.write("src/ffi.rt", CALLED);
    s.lock();
    want_code("C that calls back", build(&e, &s.dir, &Pick::Here, false), Code::BuildFailed, "This is a limit of Rattle on macOS and no mistake in your code");
}

#[test]
fn a_computer_without_a_c_compiler_is_told_so() {
    let s = over(CALLS);
    s.on(|e, dir| build(e, dir, &Pick::Here, false)).0.unwrap();
    let pr = s.on(|e, dir| crate::frozen::prepare(e, dir, &Pick::Here, false)).0.unwrap();
    let st = crate::frozen::frozen_staged(&s.f.env(), &pr);
    st.check_c_compiler(|_| true).unwrap();
    let st = Staged { targets: vec!["app".into()], ..st };
    st.check_c_compiler(|_| true).unwrap();
    want_code("no gcc", st.check_c_compiler(|_| false), Code::UnsupportedHost, "app is linked by the C compiler, and there is no gcc in ");
    pr.close().unwrap();
}
