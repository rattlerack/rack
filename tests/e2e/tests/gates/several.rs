//! A program of several programs and files on the real toolchain, through the CLI: one in Rattle starts a second in Rattle and one in C, which
//! its build script compiles, and reads a file that is downloaded. It is installed from its workspace, updated and uninstalled, and a
//! download that is not what the project names is refused.

use std::collections::BTreeSet;
use std::fs;
use std::path::Path;
use std::process::Command;

use rack_e2e::*;
use rack_registrytest::Outcome;

use crate::build_scripts::with_toolchain;

/// Compiles what the program calls, and the program in C that lies beside it.
const SCRIPT: &str = r#"#![dialect(Rust)]
use process::Command;
use std::env;

fn run(command: &mut Command) {
    assert!(command.status().unwrap().success());
}

fn main() {
    let out = env::var("OUT_DIR").unwrap();
    let object = format!("{out}/start.o");
    run(Command::new("cc").args(["-O2", "-c", "c/start.c", "-o", object.as_str()]));
    run(Command::new("ar").args(["crs", format!("{out}/libstart.a").as_str(), object.as_str()]));
    run(Command::new("cc").args(["-O2", "c/counts.c", "-o", format!("{out}/counts").as_str()]));
    println!("cargo::rustc-link-search=native={out}");
    println!("cargo::rustc-link-lib=static=start");
    println!("cargo::rerun-if-changed=c");
}
"#;

/// Starts the program of a name in libexec/ beside its own executable, and gives the status that it ends with.
const START: &str = r#"#include <limits.h>
#include <spawn.h>
#include <stdio.h>
#include <string.h>
#include <sys/wait.h>
#include <unistd.h>
unsigned start(unsigned which) {
    char own[PATH_MAX], path[PATH_MAX + 32], *none[] = {NULL}, *args[] = {path, NULL};
    ssize_t n = readlink("/proc/self/exe", own, sizeof own - 1);
    if (n <= 0) return 200;
    own[n] = 0;
    *strrchr(own, '/') = 0;
    snprintf(path, sizeof path, "%s/libexec/%s", own, which ? "counts" : "helper");
    pid_t child;
    int status;
    if (posix_spawn(&child, path, NULL, NULL, args, none) || waitpid(child, &status, 0) != child || !WIFEXITED(status)) return 201;
    return WEXITSTATUS(status);
}
"#;

/// Ends with how many letters share/words.txt has, which lies in the folder above its own.
const COUNTS: &str = r#"#include <limits.h>
#include <stdio.h>
#include <string.h>
#include <unistd.h>
int main(void) {
    char own[PATH_MAX], path[PATH_MAX + 32];
    ssize_t n = readlink("/proc/self/exe", own, sizeof own - 1);
    if (n <= 0) return 100;
    own[n] = 0;
    *strrchr(own, '/') = 0;
    snprintf(path, sizeof path, "%s/../share/words.txt", own);
    FILE *words = fopen(path, "r");
    if (!words) return 101;
    int count = 0;
    for (int c; (c = fgetc(words)) != EOF;) count += c != '\n';
    return count;
}
"#;

const MAIN: &str = "//! Ends with the sum of what the programs beside it end with.\n\nmod ffi {\n    unsafe extern \"C\" {\n        #[total]\n        pub safe fn start(which: u32) -> u32;\n    }\n}\n\nfn main() -> u8 {\n    match (ffi::start(0), ffi::start(1)) {\n        (20, 22) => 42,\n        (21, 22) => 43,\n        _ => 1,\n    }\n}\n";

fn helper(status: u8) -> String {
    format!("//! Ends with {status}.\n\n#[total]\nfn main() -> u8 {{\n    {status}\n}}\n")
}

/// Every file below a folder, by its path there.
fn files(dir: &Path) -> BTreeSet<String> {
    let mut found = BTreeSet::new();
    for e in fs::read_dir(dir).into_iter().flatten().map(|e| e.unwrap()) {
        let name = e.file_name().into_string().unwrap();
        if e.file_type().unwrap().is_dir() {
            found.extend(files(&e.path()).into_iter().map(|rel| format!("{name}/{rel}")));
        } else {
            found.insert(name);
        }
    }
    found
}

pub fn a_program_starts_those_that_it_is_installed_with() -> Outcome {
    let (rack, a, (_site, origin)) = with_toolchain("e2e-several", |_| vec![])?;
    let words = b"twentytwo\nlettersinall\nx\n".to_vec();
    assert_eq!(words.iter().filter(|b| **b != b'\n').count(), 22);
    // Of any host: this one is named on the loopback.
    let address = format!("https://{}/maker/words.txt", rack_registrytest::REGISTRY_HOST);
    origin.put(&address, words.clone());
    let top = a.work().join("ws");
    fs::create_dir_all(&top).unwrap();
    fs::write(top.join("rack-workspace.toml"), "schema = 1\nmembers = []\n").unwrap();
    for name in ["app", "helper"] {
        a.cli(&rack, &top, 0, &["init", name, "--kind", "bin"]);
    }
    let app = top.join("app");
    fs::create_dir(app.join("c")).unwrap();
    for (file, text) in [("build.rt", SCRIPT), ("c/start.c", START), ("c/counts.c", COUNTS), ("src/main.rt", MAIN)] {
        fs::write(app.join(file), text).unwrap();
    }
    fs::write(top.join("helper/src/main.rt"), helper(20)).unwrap();
    let plain = fs::read_to_string(app.join("rack.toml")).unwrap();
    let write = |version: &str, sha256: &str| {
        let several = format!(
            "\n[programs]\nhelper = \"=0.1.0\"\n\n[downloads.words]\nurl = \"{address}\"\nsha256 = \"{sha256}\"\nlicense = \"MIT\"\n\n[files]\n\"app\" = \"program:app\"\n\"libexec/helper\" = \"program:helper\"\n\"libexec/counts\" = \"script:counts\"\n\"share/words.txt\" = \"words:words.txt\"\n"
        );
        fs::write(app.join("rack.toml"), plain.replace("version = \"0.1.0\"", &format!("version = \"{version}\"")) + &several).unwrap();
        a.cli(&rack, &app, 0, &["lock"]);
    };
    let programs = a.home.join("data/rattlerack/programs");
    let there = |version: &str| -> BTreeSet<String> { ["app", "libexec/helper", "libexec/counts", "share/words.txt"].iter().map(|f| format!("app/{version}/{f}")).chain([format!("app/{version}.json")]).collect() };

    // Another file than the project names: nothing is installed.
    write("0.1.0", &"a".repeat(64));
    let e = a.cli(&rack, &app, 4, &["install", "--path", "."]);
    assert!(e["code"] == "INTEGRITY" && files(&programs).is_empty(), "{e}");

    write("0.1.0", &rack_transport::sha256_hex(&words));
    let installed = a.cli(&rack, &app, 0, &["install", "--path", "."]);
    assert_eq!(installed["foreign"], serde_json::json!(["libexec/counts"]), "{installed}");
    let command = text(&installed["command"]).to_string();
    let status = || Command::new(&command).env_clear().status().unwrap().code();
    assert_eq!((status(), files(&programs)), (Some(42), there("0.1.0")));

    // An update: the second program is another, and nothing of the old version is left.
    fs::write(top.join("helper/src/main.rt"), helper(21)).unwrap();
    write("0.2.0", &rack_transport::sha256_hex(&words));
    let updated = a.cli(&rack, &app, 0, &["install", "--path", "."]);
    assert_eq!((updated["replaced"].as_str(), status(), files(&programs)), (Some("0.1.0"), Some(43), there("0.2.0")));

    a.cli(&rack, &app, 0, &["uninstall", "app"]);
    assert!(files(&programs).is_empty() && fs::symlink_metadata(&command).is_err(), "{:?}", files(&programs));
    Ok(())
}
