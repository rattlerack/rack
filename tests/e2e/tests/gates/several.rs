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

/// Leaves the number of the user that it runs as, and compiles the command.
const BOXES: &str = r#"#![dialect(Rust)]
use process::Command;
use std::env;

fn main() {
    let out = env::var("OUT_DIR").unwrap();
    assert!(Command::new("sh").args(["-c", "id -u > \"$OUT_DIR/who\""]).status().unwrap().success());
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
    fs::create_dir(app.join("c")).unwrap();
    for (file, text) in [("build.rt", BOXES), ("c/boxed.c", BOXED), ("src/main.rt", &helper(20))] {
        fs::write(app.join(file), text).unwrap();
    }
    let plain = fs::read_to_string(app.join("rack.toml")).unwrap();
    let write = |version: &str| {
        let several = "\n[host]\nsystem = \"linux\"\nallows = [\"user-namespaces\"]\n\n[files]\n\"boxed\" = \"script:boxed\"\n\"libexec/helper\" = \"program:boxed\"\n\"who\" = \"script:who\"\n";
        fs::write(app.join("rack.toml"), plain.replace("version = \"0.1.0\"", &format!("version = \"{version}\"")) + several).unwrap();
        a.cli(&rack, &app, 0, &["lock"]);
    };
    write("0.1.0");
    // In the user's own place it would not run.
    let e = a.cli(&rack, &app, 3, &["install", "--path", "."]);
    assert!(e["code"] == "UNSUPPORTED_HOST" && e.to_string().contains("sudo rack install --system"), "{e}");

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
        let r = by_root(own, 0, &["install", "--system", "--path", "."]);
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

    by_root(own, 0, &["uninstall", "--system", "boxed"]);
    let (_, profiles) = sudo(&["cat", "/sys/kernel/security/apparmor/profiles"]);
    assert!(!there.exists() && !Path::new("/etc/apparmor.d/rack-boxed").exists() && !profiles.contains("rack-boxed"), "{profiles}");
    assert!(fs::symlink_metadata("/usr/local/bin/boxed").is_err());
    Ok(())
}
