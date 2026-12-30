//! A project's build script on the real toolchain, through the CLI: it writes Rattle source that is compiled and proved as the crate's own
//! is; it is not run again when nothing that it named has changed; and what it says as it fails is shown. Another
//! compiles C with the computer's compiler, which the program then calls.

use std::fs;
use std::path::PathBuf;

use rack_e2e::*;
use rack_registrytest::{Catalog, Library, Origin, Outcome, publish};
use rack_schema::names::{can_run_build_scripts, rules_file};

/// Writes a function that gives twice the number in factor.txt, with a contract that says 14, and adds a line to the file RAN.
const SCRIPT: &str = r#"#![dialect(Rust)]
use std::io::Write;
use std::{env, fs};

fn main() {
    fs::OpenOptions::new().create(true).append(true).open("RAN").unwrap().write_all(b"run\n").unwrap();
    let factor = fs::read_to_string("factor.txt").unwrap();
    let factor = factor.trim();
    let text = format!("/// Twice the factor.\n#[total]\npub fn twice() -> u8\n    ensures {{ result ≡ 14 }}\n{{\n    {factor} * 2\n}}\n");
    fs::write(format!("{}/twice.rt", env::var("OUT_DIR").unwrap()), text).unwrap();
    println!("cargo::rerun-if-changed=factor.txt");
    println!("cargo::warning=the factor is {factor}");
}
"#;
const PROGRAM: &str = "//! Ends with what its build script wrote.\n\ninclude!(concat!(env!(\"OUT_DIR\"), \"/twice.rt\"));\n\n#[total]\nfn main() -> u8 {\n    twice()\n}\n\n#[test]\nfn is_fourteen() {\n    assert!(twice() == 14);\n}\n";
const FAILS: &str = "#![dialect(Rust)]\nfn main() {\n    println!(\"looked for zlib\");\n    println!(\"cargo::error=install zlib first\");\n}\n";

/// The rack under test, a site whose registry has the toolchain and these cans, and a place there with that toolchain installed; or why there is
/// none to test.
fn with_toolchain(name: &str, cans: impl Fn(&str) -> Vec<Library>) -> Result<(PathBuf, Place, (Site, Origin)), String> {
    let (rack, archive) = real_toolchain()?;
    let manifest = manifest_of(&archive);
    let at = format!("{}{}/{}", rack_schema::TOOLCHAIN_ARCHIVE_TOP_PREFIX, manifest.id, rules_file(&manifest.bazel));
    let rules = rack_transport::read_member(&archive[..], &at, 1 << 20).expect("the toolchain's archive").expect("the toolchain's rules");
    if !can_run_build_scripts(&String::from_utf8(rules).expect("the rules are text")) {
        return Err(format!("needs a toolchain that can run a build script, and {} cannot", manifest.id));
    }
    let origin = public_origin()?;
    let issued = a_minute_ago();
    let toolchain = publish_toolchain(&origin, &manifest, &archive, issued);
    deploy(&origin, &Catalog { sequence: 1, issued, previous: None, toolchains: vec![toolchain], cans: publish(Some(&origin), &cans(&manifest.id), issued).unwrap(), files: vec![], before: None });
    let site = Site::new(name, &origin);
    let a = site.place("a");
    a.rack(&rack, 0, &["toolchain", "install", &manifest.id]);
    a.rack(&rack, 0, &["toolchain", "default", &manifest.id]);
    Ok((rack, a, (site, origin)))
}

pub fn a_build_script_writes_source_that_is_proved() -> Outcome {
    let (rack, a, _site) = with_toolchain("e2e-build-scripts", |_| vec![])?;
    a.cli(&rack, &a.work(), 0, &["init", "app", "--kind", "bin"]);
    let app = a.work().join("app");
    let runs = a.work().join("runs");
    let ran = || fs::read_to_string(&runs).unwrap_or_default().lines().count();
    fs::write(app.join("build.rt"), SCRIPT.replace("RAN", runs.to_str().unwrap())).unwrap();
    fs::write(app.join("factor.txt"), "7\n").unwrap();
    fs::write(app.join("src/main.rt"), PROGRAM).unwrap();

    // rack.toml has no line for it.
    let before = fs::read_to_string(app.join("rack.toml")).unwrap();
    a.cli(&rack, &app, 0, &["lock"]);
    assert_eq!((fs::read_to_string(app.join("rack.toml")).unwrap(), ran()), (before, 0), "rack lock runs no script");
    a.cli(&rack, &app, 0, &["check"]);
    assert_eq!(ran(), 1);
    // None of these runs it again: nothing that it named has changed. The crate's own files are nothing to it.
    let built = a.cli(&rack, &app, 0, &["build"]);
    assert_eq!((built["proofsChecked"].as_bool(), built["verdict"].as_bool()), (Some(true), Some(true)), "{built}");
    let tested = a.cli(&rack, &app, 0, &["test"]);
    assert_eq!(tested["tests"][0], "app::is_fourteen", "{tested}");
    assert_eq!(a.raw(&rack, &app, &["run"]).code, 14);
    let installed = a.cli(&rack, &app, 0, &["install", "--path", "."]);
    let status = std::process::Command::new(text(&installed["command"])).env_clear().status().unwrap();
    assert_eq!((status.code(), ran()), (Some(14), 1));
    // rack verify runs it from nothing.
    a.cli(&rack, &app, 0, &["verify"]);
    assert_eq!(ran(), 2);

    // It writes another function, whose contract does not hold any more: the proof fails, in the build and in the check.
    fs::write(app.join("factor.txt"), "8\n").unwrap();
    for command in ["check", "build"] {
        let e = a.cli(&rack, &app, 6, &[command]);
        assert_eq!(e["code"], "PROOF_FAILED", "{command}: {e}");
    }
    assert_eq!(ran(), 3);
    fs::write(app.join("factor.txt"), "7\n").unwrap();
    a.cli(&rack, &app, 0, &["build"]);

    // One that fails: its own words, and nothing is built.
    fs::write(app.join("build.rt"), FAILS).unwrap();
    let e = a.cli(&rack, &app, 6, &["build"]);
    assert_eq!((e["code"].as_str(), e["details"]["file"].as_str()), (Some("BUILD_FAILED"), Some("build.rt")), "{e}");
    assert!(text(&e["message"]).contains("install zlib first") && text(&e["details"]["diagnostics"]).contains("looked for zlib"), "{e}");
    Ok(())
}

/// Compiles sum.c by the computer's C compiler.
const COMPILES: &str = r#"#![dialect(Rust)]
use process::Command;
use std::env;

fn run(command: &mut Command) {
    assert!(command.status().unwrap().success());
}

fn main() {
    let out = env::var("OUT_DIR").unwrap();
    let object = format!("{out}/sum.o");
    run(Command::new("cc").args(["-O2", "-c", "sum.c", "-o", object.as_str()]));
    run(Command::new("ar").args(["crs", format!("{out}/libsum.a").as_str(), object.as_str()]));
    println!("cargo::rustc-link-search=native={out}");
    println!("cargo::rustc-link-lib=static=sum");
    println!("cargo::rerun-if-changed=sum.c");
}
"#;
const SUM: &str = "#include <stddef.h>\nunsigned sum(const unsigned char *all, size_t n) {\n    unsigned s = 0;\n    while (n--) s += all[n];\n    return s;\n}\n";
const CALLS_C: &str = "//! Ends with a sum that C makes.\n\nmod ffi {\n    unsafe extern \"C\" {\n        #[total]\n        pub safe fn sum(all: &[u8]) -> u32;\n    }\n}\n\nfn main() -> u8 {\n    if ffi::sum(&[20, 20, 2]) == 42 { 42 } else { 1 }\n}\n\n#[test]\nfn sums() {\n    assert!(ffi::sum(&[1, 2]) == 3);\n}\n";
/// A function that C can call, which it does as the program ends.
const CALLED_BACK: &str = "\nmod called {\n    unsafe extern \"C\" {\n        pub safe fn atexit(last: extern \"C\" fn()) -> i32;\n    }\n    pub extern \"C\" fn last() {}\n}\n";

pub fn a_build_script_compiles_c_that_the_program_calls() -> Outcome {
    let (rack, a, _site) = with_toolchain("e2e-foreign-code", |_| vec![])?;
    a.cli(&rack, &a.work(), 0, &["init", "app", "--kind", "bin"]);
    let app = a.work().join("app");
    for (file, text) in [("build.rt", COMPILES), ("sum.c", SUM), ("src/main.rt", CALLS_C)] {
        fs::write(app.join(file), text).unwrap();
    }
    a.cli(&rack, &app, 0, &["lock"]);
    a.cli(&rack, &app, 0, &["check"]);
    let built = a.cli(&rack, &app, 0, &["build"]);
    assert_eq!(built["verdict"], true, "{built}");
    assert_eq!(a.raw(&rack, &app, &["run"]).code, 42);
    a.cli(&rack, &app, 0, &["test"]);

    let verified = a.cli(&rack, &app, 0, &["verify"]);
    let assumed = verified["assumed"].as_array().unwrap();
    assert!(assumed.len() == 1 && assumed[0]["function"] == "app::ffi::sum" && assumed[0]["symbol"] == "sum", "{verified}");
    assert!(verified["buildScripts"][0] == "app" && verified["notWhole"].as_array().unwrap().is_empty(), "{verified}");
    let report = fs::read_to_string(text(&verified["trustReportPath"])).unwrap();
    assert!(report.contains("`app::ffi::sum`, of the symbol `sum`") && report.contains("rack ran the build script of app"), "{report}");

    // An option for the linker alone brings the function: the program takes it, and its tests, which are a program of their own.
    let by_option = COMPILES.replacen("cargo::rustc-link-lib=static=sum", "cargo::rustc-link-arg={object}", 1);
    assert_ne!(by_option, COMPILES);
    fs::write(app.join("build.rt"), by_option.replace("    run(Command::new(\"ar\").args([\"crs\", format!(\"{out}/libsum.a\").as_str(), object.as_str()]));\n", "")).unwrap();
    a.cli(&rack, &app, 0, &["build"]);
    assert_eq!(a.raw(&rack, &app, &["run"]).code, 42);
    a.cli(&rack, &app, 0, &["test"]);
    // A library that is not on the computer is named, with the script that asks for it, and not all that is missing for it.
    let nowhere = COMPILES.replacen("    println!(\"cargo::rerun", "    println!(\"cargo::rustc-link-lib=dylib=no_such_library\");\n    println!(\"cargo::rerun", 1);
    assert_ne!(nowhere, COMPILES);
    fs::write(app.join("build.rt"), nowhere).unwrap();
    let e = a.cli(&rack, &app, 6, &["build"]);
    assert_eq!((e["code"].as_str(), e["details"]["libraries"].as_str()), (Some("BUILD_FAILED"), Some("no_such_library")), "{e}");
    assert!(text(&e["message"]).contains("the C library no_such_library is not on this computer") && text(&e["message"]).contains("build.rt asks for no_such_library"), "{e}");
    assert!(!text(&e["details"]["diagnostics"]).contains("undefined reference"), "{e}");

    // A dynamic library that the script makes is found as the program and its tests start. On a Mac the tests do not find it.
    let dynamic = COMPILES.replacen("\"-c\", \"sum.c\", \"-o\", object.as_str()", "\"-shared\", \"-fPIC\", \"sum.c\", \"-o\", object.as_str()", 1).replacen("/sum.o", if cfg!(target_os = "macos") { "/libsum.dylib" } else { "/libsum.so" }, 1);
    let dynamic = dynamic.replacen("    run(Command::new(\"ar\").args([\"crs\", format!(\"{out}/libsum.a\").as_str(), object.as_str()]));\n", "", 1).replacen("static=sum", "dylib=sum", 1);
    fs::write(app.join("build.rt"), dynamic).unwrap();
    a.cli(&rack, &app, 0, &["build"]);
    assert_eq!(a.raw(&rack, &app, &["run"]).code, 42);
    if cfg!(not(target_os = "macos")) {
        a.cli(&rack, &app, 0, &["test"]);
    }
    fs::write(app.join("build.rt"), COMPILES).unwrap();

    // Where C calls back, the program is built and said to be unchecked as a whole.
    edit(&app.join("src/main.rt"), "fn main() -> u8 {\n    if ", "fn main() -> u8 {\n    if called::atexit(called::last) == 0 && ");
    let source = fs::read_to_string(app.join("src/main.rt")).unwrap();
    fs::write(app.join("src/main.rt"), source + CALLED_BACK).unwrap();
    a.cli(&rack, &app, 0, &["lock"]);
    let built = a.cli(&rack, &app, 0, &["build"]);
    assert!(built["verdict"] == false && built["proofsChecked"] == true, "{built}");
    assert_eq!(a.raw(&rack, &app, &["run"]).code, 42);
    let verified = a.cli(&rack, &app, 0, &["verify"]);
    assert!(verified["notWhole"][0] == "app" && verified["assumed"].as_array().unwrap().is_empty(), "{verified}");
    Ok(())
}

/// A can with C, a build script that compiles it, and Rattle source that the script writes.
fn crc(toolchain: &str) -> Vec<Library> {
    let source = "//! A sum that C makes.\n\nmod ffi {\n    unsafe extern \"C\" {\n        #[total]\n        pub safe fn sum(all: &[u8]) -> u32;\n    }\n}\n\ninclude!(concat!(env!(\"OUT_DIR\"), \"/seven.rt\"));\n\n/// The sum of these bytes.\n#[total]\npub fn sum(all: &[u8]) -> u32 {\n    ffi::sum(all)\n}\n";
    let mut can = Library::new("sums", "1.0.0", &[], source.into(), &[toolchain]);
    let writes = "    std::fs::write(format!(\"{out}/seven.rt\"), \"/// Seven.\\n#[total]\\npub fn seven() -> u8\\n    ensures { result ≡ 7 }\\n{\\n    7\\n}\\n\").unwrap();\n    println!(\"cargo::rustc-link-search";
    can.more.insert("build.rt".into(), COMPILES.replacen("    println!(\"cargo::rustc-link-search", writes, 1));
    can.more.insert("sum.c".into(), SUM.into());
    vec![can]
}

pub fn a_can_with_c_and_a_build_script_is_used() -> Outcome {
    let (rack, a, _site) = with_toolchain("e2e-can-with-c", crc)?;
    a.cli(&rack, &a.work(), 0, &["init", "user", "--kind", "bin"]);
    let user = a.work().join("user");
    fs::write(user.join("src/main.rt"), "//! Ends with sums of the can sums.\n\nfn main() -> u8 {\n    if sums::sum(&[20, 15]) == 35 { sums::seven() } else { 1 }\n}\n").unwrap();
    a.cli(&rack, &user, 0, &["add", "sums@1.0.0"]);
    a.cli(&rack, &user, 0, &["lock"]);
    assert!(fs::read_to_string(user.join("BUILD.bazel")).unwrap().contains("\"sums\",\n    ],"), "BUILD.bazel names no foreign code");
    a.cli(&rack, &user, 0, &["check"]);
    assert_eq!(a.cli(&rack, &user, 0, &["build"])["verdict"], true);
    assert_eq!(a.raw(&rack, &user, &["run"]).code, 7);
    let verified = a.cli(&rack, &user, 0, &["verify"]);
    assert!(verified["buildScripts"][0] == "sums" && verified["assumed"][0]["function"] == "sums::ffi::sum", "{verified}");
    Ok(())
}

/// A can that starts programs, by the crate `process` that its source names.
fn starts(toolchain: &str) -> Vec<Library> {
    let source = "//! Runs a line of the shell.\n\nuse process::Command;\n\n/// The status that the line ends with, or 255.\n#[partial]\n#[never_panics]\n#[unconfined]\npub fn status_of(line: &str) -> u8 {\n    let mut command = Command::new(\"sh\");\n    command.arg(\"-c\").arg(line);\n    match command.status() {\n        Ok(status) => match status.code() {\n            Some(code) => (code.cast_unsigned() % 256) as u8,\n            None => 255,\n        },\n        Err(_) => 255,\n    }\n}\n";
    vec![Library::new("shell", "1.0.0", &[], source.into(), &[toolchain])]
}

pub fn a_can_starts_programs_for_a_script_and_for_a_program() -> Outcome {
    let (rack, a, _site) = with_toolchain("e2e-can-starts-programs", starts)?;
    a.cli(&rack, &a.work(), 0, &["init", "app", "--kind", "bin"]);
    let app = a.work().join("app");
    fs::write(app.join("build.rt"), "#![dialect(Rust)]\nfn main() {\n    let out = std::env::var(\"OUT_DIR\").unwrap();\n    assert!(shell::status_of(&format!(\"echo 'pub const MADE: u8 = 40;' > '{out}/made.rt'\")) == 0);\n    println!(\"cargo::rerun-if-changed=build.rt\");\n}\n").unwrap();
    fs::write(app.join("src/main.rt"), "//! Ends with what a script made, and the shell says.\n\ninclude!(concat!(env!(\"OUT_DIR\"), \"/made.rt\"));\n\n#[partial]\n#[unconfined]\nfn main() -> u8 {\n    if MADE == 40 { shell::status_of(\"exit 42\") } else { 1 }\n}\n").unwrap();
    // The script alone has the can: then the program is linked with no foreign code.
    a.cli(&rack, &app, 0, &["add", "--build", "shell@1.0.0"]);
    a.cli(&rack, &app, 0, &["lock"]);
    assert!(!fs::read_to_string(app.join("BUILD.bazel")).unwrap().contains("axioms"));
    a.cli(&rack, &app, 0, &["add", "shell@1.0.0"]);
    a.cli(&rack, &app, 0, &["lock"]);
    a.cli(&rack, &app, 0, &["check"]);
    assert_eq!(a.cli(&rack, &app, 0, &["build"])["verdict"], !cfg!(target_os = "macos"));
    assert_eq!(a.raw(&rack, &app, &["run"]).code, 42);
    let verified = a.cli(&rack, &app, 0, &["verify"]);
    if cfg!(target_os = "macos") {
        assert_eq!(verified["notWhole"][0], "app", "{verified}");
    } else {
        assert!(verified["assumed"].as_array().unwrap().iter().all(|one| text(&one["function"]).starts_with("process::ffi::")) && !verified["assumed"][0].is_null(), "{verified}");
    }
    Ok(())
}

/// Two cans that each compile a C library: `one` brings `sum` and tells of its header, and `other` says that it brings the same.
fn libraries(toolchain: &str) -> Vec<Library> {
    let source = "//! A sum that C makes.\n\nmod ffi {\n    unsafe extern \"C\" {\n        #[total]\n        pub safe fn sum(all: &[u8]) -> u32;\n    }\n}\n\n/// The sum of these bytes.\n#[total]\npub fn sum(all: &[u8]) -> u32 {\n    ffi::sum(all)\n}\n";
    let can = |name: &str| {
        let mut can = Library::new(name, "1.0.0", &[], source.into(), &[toolchain]);
        can.links = Some("sum".into());
        can.more.insert("build.rt".into(), COMPILES.replacen("    println!(\"cargo::rustc-link-search", "    std::fs::write(format!(\"{out}/sum.h\"), \"unsigned sum(const unsigned char *, unsigned long);\\n\").unwrap();\n    println!(\"cargo::metadata=include={out}\");\n    println!(\"cargo::rustc-link-search", 1));
        can.more.insert("sum.c".into(), SUM.into());
        can
    };
    vec![can("one"), can("other")]
}

/// Compiles twice.c with the header that the can `one` tells of.
const ABOVE: &str = r#"#![dialect(Rust)]
use process::Command;
use std::env;

fn main() {
    let (out, include) = (env::var("OUT_DIR").unwrap(), env::var("DEP_SUM_INCLUDE").unwrap());
    let object = format!("{out}/twice.o");
    assert!(Command::new("cc").args(["-O2", "-Werror", "-I", include.as_str(), "-c", "twice.c", "-o", object.as_str()]).status().unwrap().success());
    assert!(Command::new("ar").args(["crs", format!("{out}/libtwice.a").as_str(), object.as_str()]).status().unwrap().success());
    println!("cargo::rustc-link-search=native={out}");
    println!("cargo::rustc-link-lib=static=twice");
    println!("cargo::rerun-if-changed=twice.c");
}
"#;

pub fn a_library_has_one_owner_who_tells_of_it() -> Outcome {
    let (rack, a, _site) = with_toolchain("e2e-links", libraries)?;
    a.cli(&rack, &a.work(), 0, &["init", "app", "--kind", "bin"]);
    let app = a.work().join("app");
    for (file, text) in [
        ("build.rt", ABOVE),
        ("twice.c", "#include <sum.h>\nunsigned twice(const unsigned char *all, unsigned long n) { return 2 * sum(all, n); }\n"),
        ("src/main.rt", "//! Ends with twice a sum, by C that calls the C of a can.\n\nmod ffi {\n    unsafe extern \"C\" {\n        #[total]\n        pub safe fn twice(all: &[u8]) -> u32;\n    }\n}\n\nfn main() -> u8 {\n    if one::sum(&[1, 2]) == 3 && ffi::twice(&[20, 1]) == 42 { 42 } else { 1 }\n}\n"),
    ] {
        fs::write(app.join(file), text).unwrap();
    }
    a.cli(&rack, &app, 0, &["add", "one@1.0.0"]);
    a.cli(&rack, &app, 0, &["lock"]);
    a.cli(&rack, &app, 0, &["check"]);
    assert_eq!(a.cli(&rack, &app, 0, &["build"])["verdict"], !cfg!(target_os = "macos"));
    assert_eq!(a.raw(&rack, &app, &["run"]).code, 42);

    a.cli(&rack, &app, 0, &["add", "other@1.0.0"]);
    let e = a.cli(&rack, &app, 5, &["lock"]);
    assert_eq!((e["code"].as_str(), e["details"]["library"].as_str()), (Some("RESOLUTION"), Some("sum")), "{e}");
    assert!(text(&e["message"]).contains("one@1.0.0, which app uses; and other@1.0.0, which app uses"), "{e}");
    Ok(())
}
