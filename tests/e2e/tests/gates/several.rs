//! Packages of several programs on the real toolchain, through the CLI: each program of `src/bin` is a crate of its own, with its own limits, that
//! is built, proved, tested and run beside `src/main.rt`, over one build script.

use std::fs;

use rack_e2e::*;
use rack_registrytest::Outcome;

use crate::build_scripts::with_toolchain;

/// What the functions of a program may do, by lines of the table in its specs/Allows.antt.
fn allows(lines: &str) -> String {
    format!(
        "from Prim.Native.String use String\nfrom RattleDescriptions.Mode use Allowance, allocations, no_more\nfrom std.List use List, [], ◌∷◌\n\nabbrev pub allowances {{𝓁}} : List (String × Allowance {{𝓁}})\nallowances = [\n{lines}]\n"
    )
}

/// Compiles what `app` calls. `helper` calls nothing of it, and takes the constant that the script writes.
const SCRIPT: &str = r#"#![dialect(Rust)]
use process::Command;
use std::env;

fn main() {
    let out = env::var("OUT_DIR").unwrap();
    let object = format!("{out}/two.o");
    assert!(Command::new("cc").args(["-O2", "-c", "c/two.c", "-o", object.as_str()]).status().unwrap().success());
    assert!(Command::new("ar").args(["crs", format!("{out}/libtwo.a").as_str(), object.as_str()]).status().unwrap().success());
    std::fs::write(format!("{out}/made.rt"), "pub const MADE: u8 = 20;\n").unwrap();
    println!("cargo::rustc-link-search=native={out}");
    println!("cargo::rustc-link-lib=static=two");
    println!("cargo::rerun-if-changed=c");
}
"#;

const MAIN: &str = "//! Ends with what C gives it.\n\nmod ffi {\n    unsafe extern \"C\" {\n        #[total]\n        pub safe fn two(n: u32) -> u32;\n    }\n}\n\nfn main() -> u8 {\n    if ffi::two(21) == 42 { 42 } else { 1 }\n}\n";

const HELPER: &str = "//! Makes a text, and ends with a number that the build script wrote.\n\nmod text;\n\ninclude!(concat!(env!(\"OUT_DIR\"), \"/made.rt\"));\n\nfn main() -> u8 {\n    if text::made().is_empty() { 1 } else { MADE }\n}\n";

const TEXT: &str = "//! Makes a text.\n\npub fn made() -> String {\n    String::from(\"twenty\")\n}\n\n#[test]\nfn is_not_empty() {\n    assert!(!made().is_empty());\n}\n";

pub fn a_package_has_several_programs() -> Outcome {
    let (rack, a, _site) = with_toolchain("e2e-bins", |_| vec![])?;
    a.cli(&rack, &a.work(), 0, &["init", "app", "--kind", "bin"]);
    let app = a.work().join("app");
    fs::remove_dir_all(app.join("specs")).unwrap();
    let write = |file: &str, text: &str| {
        fs::create_dir_all(app.join(file).parent().unwrap()).unwrap();
        fs::write(app.join(file), text).unwrap();
    };
    write("build.rt", SCRIPT);
    write("c/two.c", "unsigned two(unsigned n) { return 2 * n; }\n");
    write("src/main.rt", MAIN);
    write("src/bin/helper/main.rt", HELPER);
    write("src/bin/helper/text.rt", TEXT);
    write("src/bin/helper/specs/Lib.antt", "pub mod Allows\n");
    let limit = |lines: &str| write("src/bin/helper/specs/Allows.antt", &allows(lines));
    let own = "  (\"\", allocations),\n";
    limit(own);
    let before = fs::read_to_string(app.join("rack.toml")).unwrap();
    a.cli(&rack, &app, 0, &["lock"]);
    assert_eq!(fs::read_to_string(app.join("rack.toml")).unwrap(), before, "rack.toml has no line for a program");

    let built = a.cli(&rack, &app, 0, &["build"]);
    let names = |r: &serde_json::Value| r["members"].as_array().unwrap().iter().map(|m| text(&m["name"]).to_string()).collect::<Vec<_>>();
    assert_eq!((names(&built), &built["members"][1]["verdict"]), (vec!["app".to_string(), "helper".into()], &serde_json::Value::Bool(true)), "{built}");
    for (name, status) in [("app", 42), ("helper", 20)] {
        assert_eq!(a.raw(&rack, &app, &["run", "--bin", name]).code, status, "{name}");
    }
    let e = a.raw(&rack, &app, &["run"]);
    assert!(e.code == 2 && e.stderr.contains("app has several programs, app, helper: name the one to run with --bin NAME"), "{}", e.stderr);
    let tested = a.cli(&rack, &app, 0, &["test", "--bin", "helper"]);
    assert_eq!((names(&tested), &tested["members"][0]["tests"][0]), (vec!["helper".to_string()], &serde_json::json!("helper::text::is_not_empty")), "{tested}");
    a.cli(&rack, &app, 0, &["check"]);

    // The limits of a program are its own: narrower ones are refused, in the file as its author has it.
    limit("  (\"\", no_more),\n");
    let e = a.cli(&rack, &app, 6, &["build", "--bin", "helper"]);
    assert!(e["code"] == "PROOF_FAILED" && e["details"]["failures"][0]["file"] == "src/bin/helper/text.rt", "{e}");
    a.cli(&rack, &app, 0, &["build", "--bin", "app"]);
    limit(own);
    let verified = a.cli(&rack, &app, 0, &["verify"]);
    let report = fs::read_to_string(text(&verified["trustReportPath"])).unwrap();
    assert!(report.contains("## Programs") && report.contains("from `src/bin/helper`"), "{report}");
    Ok(())
}
