//! Packages of several programs on the real toolchain, through the CLI: each program of `src/bin` is a crate of its own, with its own limits, that
//! is built, proved, tested and run beside `src/main.rt`, over one build script. A package is installed with what that script leaves for it, for
//! its user or for the whole computer.

use std::collections::BTreeSet;
use std::fs;
use std::path::Path;
use std::process::Command;

use rack_e2e::*;
use rack_registrytest::Outcome;

use crate::build_scripts::with_toolchain;

/// What the functions of a program may do, by lines of the table in its specs/Allows.antt.
pub fn allows(lines: &str) -> String {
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
    // What an editor asks the types of finds each program, prepared by that check. Nothing is asked here, so it ends as it began.
    for name in ["app", "helper"] {
        let types = a.raw(&rack, &app, &["lsp", "--types", "--bin", name]);
        assert_eq!(types.code, 0, "{name}: {}", types.stderr);
    }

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

/// Every file below a folder, by its path there.
pub fn files(dir: &Path) -> BTreeSet<String> {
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

/// Leaves the command and another program, both in C, and a file that that reads.
const LEAVES: &str = r#"#![dialect(Rust)]
use process::Command;
use std::{env, fs};

fn main() {
    let to = env::var("RACK_INSTALL_DIR").unwrap();
    for (from, name) in [("c/launcher.c", "viewer"), ("c/counts.c", "counts")] {
        assert!(Command::new("cc").args(["-O2", from, "-o", format!("{to}/{name}").as_str()]).status().unwrap().success());
    }
    fs::create_dir(format!("{to}/share")).unwrap();
    fs::copy("words.txt", format!("{to}/share/words.txt")).unwrap();
    println!("cargo::rerun-if-changed=c");
    println!("cargo::rerun-if-changed=words.txt");
}
"#;

/// Starts the program of a name beside its own executable, and gives the status that it ends with.
const LAUNCHER: &str = r#"#include <limits.h>
#include <spawn.h>
#include <stdio.h>
#include <string.h>
#include <sys/wait.h>
#include <unistd.h>
int start(unsigned which) {
    char own[PATH_MAX], path[PATH_MAX + 32], *none[] = {NULL}, *args[] = {path, NULL};
    ssize_t n = readlink("/proc/self/exe", own, sizeof own - 1);
    if (n <= 0) return 200;
    own[n] = 0;
    *strrchr(own, '/') = 0;
    snprintf(path, sizeof path, "%s/%s", own, which ? "counts" : "a-helper");
    pid_t child;
    int status;
    if (posix_spawn(&child, path, NULL, NULL, args, none) || waitpid(child, &status, 0) != child || !WIFEXITED(status)) return 201;
    return WEXITSTATUS(status);
}
int main(void) {
    int helper = start(0), counts = start(1);
    return helper == 20 && counts == 22 ? 42 : helper == 21 && counts == 22 ? 43 : 1;
}
"#;

/// Ends with how many letters share/words.txt has.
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
    snprintf(path, sizeof path, "%s/share/words.txt", own);
    FILE *words = fopen(path, "r");
    if (!words) return 101;
    int count = 0;
    for (int c; (c = fgetc(words)) != EOF;) count += c != '\n';
    return count;
}
"#;

fn ends_with(status: u8) -> String {
    format!("//! Ends with {status}.\n\n#[total]\nfn main() -> u8 {{\n    {status}\n}}\n")
}

fn set_version(app: &Path, plain: &str, version: &str) {
    fs::write(app.join("rack.toml"), plain.replace("version = \"0.1.0\"", &format!("version = \"{version}\""))).unwrap();
}

/// Has the new project in `app` be the package viewer: two programs of its own, and what its build script leaves beside them.
pub fn lay_viewer(app: &Path) {
    for gone in ["src/main.rt", "specs", "proofs"] {
        rack_project::remove_tree(&app.join(gone)).unwrap();
    }
    for folder in ["c", "src/bin"] {
        fs::create_dir_all(app.join(folder)).unwrap();
    }
    let words = "twentytwo\nlettersinall\nx\n";
    assert_eq!(words.bytes().filter(|b| *b != b'\n').count(), 22);
    for (file, text) in [("build.rt", LEAVES), ("c/launcher.c", LAUNCHER), ("c/counts.c", COUNTS), ("words.txt", words), ("src/bin/a-helper.rt", &ends_with(20)), ("src/bin/idle.rt", &ends_with(0))] {
        fs::write(app.join(file), text).unwrap();
    }
}

pub fn a_package_is_installed_with_what_its_script_leaves() -> Outcome {
    let (rack, a, _site) = with_toolchain("e2e-install-dir", |_| vec![])?;
    a.cli(&rack, &a.work(), 0, &["init", "viewer", "--kind", "bin"]);
    let app = a.work().join("viewer");
    lay_viewer(&app);
    let plain = fs::read_to_string(app.join("rack.toml")).unwrap();
    a.cli(&rack, &app, 0, &["lock"]);
    let installed = a.cli(&rack, &app, 0, &["install", "--path", "."]);
    assert_eq!((&installed["foreign"], &installed["otherCommands"]), (&serde_json::json!(["counts", "viewer"]), &serde_json::json!([])), "{installed}");
    let command = text(&installed["command"]).to_string();
    let status = || Command::new(&command).env_clear().status().unwrap().code();
    let programs = a.home.join("data/rattlerack/programs");
    let there = |version: &str| -> BTreeSet<String> { ["viewer", "counts", "a-helper", "idle", "share/words.txt"].iter().map(|f| format!("viewer/{version}/{f}")).chain([format!("viewer/{version}.json")]).collect() };
    assert_eq!((status(), files(&programs)), (Some(42), there("0.1.0")));

    // An update: one of the programs is another, and nothing of the old version is left.
    fs::write(app.join("src/bin/a-helper.rt"), ends_with(21)).unwrap();
    set_version(&app, &plain, "0.2.0");
    a.cli(&rack, &app, 0, &["lock"]);
    let updated = a.cli(&rack, &app, 0, &["install", "--path", "."]);
    assert_eq!((updated["replaced"].as_str(), status(), files(&programs)), (Some("0.1.0"), Some(43), there("0.2.0")));
    a.cli(&rack, &app, 0, &["uninstall", "viewer"]);
    assert!(files(&programs).is_empty() && fs::symlink_metadata(&command).is_err(), "{:?}", files(&programs));

    // Without a file of the package's name, its programs are its commands.
    fs::remove_file(app.join("build.rt")).unwrap();
    a.cli(&rack, &app, 0, &["lock"]);
    let installed = a.cli(&rack, &app, 0, &["install", "--path", "."]);
    assert_eq!(installed["otherCommands"], serde_json::json!(["idle"]), "{installed}");
    let helper = text(&installed["command"]);
    assert_eq!((helper.rsplit('/').next(), Command::new(helper).env_clear().status().unwrap().code()), (Some("a-helper"), Some(21)));
    a.cli(&rack, &app, 0, &["uninstall", "viewer"]);
    assert!(files(&programs).is_empty());
    Ok(())
}

/// Leaves the number of the user that it runs as, and compiles the command.
const BOXES: &str = r#"#![dialect(Rust)]
use process::Command;
use std::env;

fn main() {
    let out = env::var("RACK_INSTALL_DIR").unwrap();
    assert!(Command::new("sh").args(["-c", "id -u > \"$RACK_INSTALL_DIR/who\""]).status().unwrap().success());
    assert!(Command::new("cc").args(["-O2", "c/boxed.c", "-o", format!("{out}/boxed").as_str()]).status().unwrap().success());
    println!("cargo::rerun-if-changed=c");
}
"#;

/// Makes a user namespace and uses the rights that it has there, as a browser does to isolate a page. Ubuntu lets everybody make one, and
/// takes those rights from a program that no profile names.
const BOXED: &str = r#"#define _GNU_SOURCE
#include <sched.h>
#include <stdio.h>
#include <sys/mount.h>
int main(void) {
    if (unshare(CLONE_NEWUSER | CLONE_NEWNS)) { perror("unshare"); return 2; }
    if (mount("none", "/", NULL, MS_REC | MS_PRIVATE, NULL)) { perror("mount"); return 3; }
    return 0;
}
"#;

pub fn a_program_for_the_whole_computer_makes_user_namespaces() -> Outcome {
    if std::env::var_os("RACK_E2E_SUDO").is_none() {
        return Err("needs RACK_E2E_SUDO, on a machine to be thrown away: it installs a program for all of it, by sudo".into());
    }
    let restricts = fs::read_to_string("/proc/sys/kernel/apparmor_restrict_unprivileged_userns").unwrap_or_default();
    if restricts.trim() != "1" {
        return Err("needs a Linux whose AppArmor keeps user namespaces from programs, as Ubuntu 24.04 does".into());
    }
    let (rack, a, _site) = with_toolchain("e2e-system", |_| vec![])?;
    let app = a.work().join("boxed");
    a.cli(&rack, &a.work(), 0, &["init", "boxed", "--kind", "bin"]);
    for gone in ["src/main.rt", "specs", "proofs"] {
        rack_project::remove_tree(&app.join(gone)).unwrap();
    }
    for folder in ["c", "src/bin"] {
        fs::create_dir_all(app.join(folder)).unwrap();
    }
    for (file, text) in [("build.rt", BOXES), ("c/boxed.c", BOXED), ("src/bin/helper.rt", &ends_with(20))] {
        fs::write(app.join(file), text).unwrap();
    }
    let plain = fs::read_to_string(app.join("rack.toml")).unwrap();
    let write = |version: &str| {
        set_version(&app, &plain, version);
        a.cli(&rack, &app, 0, &["lock"]);
    };
    write("0.1.0");
    // In the user's own place it is installed, and may make none.
    let own_place = a.cli(&rack, &app, 0, &["install", "--path", "."]);
    assert_eq!(Command::new(text(&own_place["command"])).status().unwrap().code(), Some(3));
    a.cli(&rack, &app, 0, &["uninstall", "boxed"]);
    let e = a.cli(&rack, &app, 2, &["install", "--allow-user-namespaces", "--path", "."]);
    assert!(text(&e["message"]).contains("goes with --system"), "{e}");

    let certificates = a.getenv("SSL_CERT_FILE").expect("the origin's certificate");
    let sudo = |args: &[&str]| {
        let out = Command::new("sudo").arg("-n").args(args).current_dir(&app).output().expect("sudo");
        println!("sudo {}: {}\n{}", args.join(" "), out.status, last_lines(&String::from_utf8_lossy(&out.stderr), 30));
        assert!(!args.contains(&"--json") || out.stderr.is_empty(), "it said more than its answer");
        (out.status.code().unwrap_or(-1), String::from_utf8(out.stdout).unwrap())
    };
    let own = "/usr/local/bin/rack-e2e";
    let by_root = |rack: &str, want: i32, args: &[&str]| {
        let trust = format!("SSL_CERT_FILE={}", certificates.to_str().unwrap());
        let (code, out) = sudo(&[&["env", trust.as_str(), rack, "--json"], args].concat());
        let answer: serde_json::Value = serde_json::from_str(out.lines().last().unwrap_or_default()).unwrap_or_else(|e| panic!("{args:?}: {e}: {out}"));
        assert_eq!(code, want, "{args:?}: {answer}");
        if want == 0 { answer["result"].clone() } else { answer["error"].clone() }
    };
    // A rack that its user could have changed is none for root.
    let loose = a.work().join("rack");
    fs::copy(&rack, &loose).unwrap();
    let e = by_root(loose.to_str().unwrap(), 2, &["install", "--system", "--path", "."]);
    assert!(text(&e["message"]).contains("others could change it"), "{e}");
    assert_eq!(sudo(&["install", "-m", "755", rack.to_str().unwrap(), own]).0, 0);
    // The user's rack keeps to their own home, and finds the toolchain's archive in its cache there.
    let cached = Path::new(&std::env::var_os("HOME").unwrap()).join(".cache/rattlerack/cas/sha256");
    std::os::unix::fs::DirBuilderExt::mode(fs::DirBuilder::new().recursive(true), 0o700).create(&cached).unwrap();
    for archive in fs::read_dir(a.home.join("cache/rattlerack/cas/sha256")).unwrap().map(|e| e.unwrap()) {
        fs::copy(archive.path(), cached.join(archive.file_name())).unwrap();
    }

    let there = Path::new("/opt/rattlerack/programs/boxed");
    let boxed = || Command::new("/usr/local/bin/boxed").status().unwrap().code();
    let user = String::from_utf8(Command::new("id").arg("-u").output().unwrap().stdout).unwrap();
    assert_ne!(user.trim(), "0");
    for (version, before) in [("0.1.0", None), ("0.2.0", Some("0.1.0"))] {
        write(version);
        let r = by_root(own, 0, &["install", "--system", "--allow-user-namespaces", "--path", "."]);
        assert_eq!((r["replaced"].as_str(), text(&r["profile"])), (before, "/etc/apparmor.d/rack-boxed"), "{r}");
        // The user built it, with their own rights, and it is root's now.
        assert_eq!(fs::read_to_string(there.join(version).join("who")).unwrap(), user);
        let owner = std::os::unix::fs::MetadataExt::uid(&fs::metadata(there.join(version).join("boxed")).unwrap());
        assert_eq!((owner, boxed()), (0, Some(0)), "{version}");
        assert_eq!(fs::read_dir(there).unwrap().count(), 2, "a folder and its record");
    }
    // It is the place that gives it leave: a copy elsewhere has none.
    let copy = a.work().join("boxed-copy");
    fs::copy("/usr/local/bin/boxed", &copy).unwrap();
    assert_eq!(Command::new(&copy).status().unwrap().code(), Some(3));
    let listed = a.cli(&rack, &app, 0, &["install", "--list"]);
    assert!(listed["programs"][0]["name"] == "boxed" && listed["programs"][0]["system"] == true && listed["programs"][0]["state"] == "installed", "{listed}");

    // Leave that is not given again is taken back.
    let r = by_root(own, 0, &["install", "--system", "--path", "."]);
    assert_eq!((&r["profile"], boxed()), (&serde_json::Value::Null, Some(3)), "{r}");

    by_root(own, 0, &["uninstall", "--system", "boxed"]);
    let (_, profiles) = sudo(&["cat", "/sys/kernel/security/apparmor/profiles"]);
    assert!(!there.exists() && !Path::new("/etc/apparmor.d/rack-boxed").exists() && !profiles.contains("rack-boxed"), "{profiles}");
    assert!(fs::symlink_metadata("/usr/local/bin/boxed").is_err());
    Ok(())
}
