//! A person installs programs, updates them and removes them.

use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::process::Command;

use rack_journeys::{Cmd, Ended, World};
use serde_json::Value;

fn world(name: &str) -> World {
    World::new(env!("CARGO_BIN_EXE_rack-on-a-world"), name)
}

/// `rack ARGS`, with the registry at this catalog of its own, and rack's bin folder on PATH.
fn at(w: &World, catalog: u32, args: &[&str]) -> Cmd {
    let path = format!("{}:/usr/bin:/bin", w.at("home/.local/share/rattlerack/bin").display());
    w.rack("", args).env("RACK_WORLD_CATALOG", Some(&catalog.to_string())).env("PATH", Some(&path)).terminals(false, false, false)
}

#[track_caller]
fn good(cmd: Cmd) -> Ended {
    let e = cmd.run();
    assert_eq!(e.code, 0, "{e:?}");
    e
}

#[track_caller]
fn refused(cmd: Cmd, code: i32, says: &str) -> Ended {
    let e = cmd.run();
    assert!(e.code == code && e.stderr.contains(says), "want {code}, {says:?}: {e:?}");
    e
}

fn result(e: &Ended) -> Value {
    serde_json::from_str::<Value>(e.stdout.lines().last().unwrap()).unwrap()["result"].clone()
}

/// What an installed program answers, or none where its command is not there.
fn answers(w: &World, name: &str) -> Option<String> {
    let out = Command::new(w.at("home/.local/share/rattlerack/bin").join(name)).args(["once", "there"]).output().ok()?;
    Some(String::from_utf8(out.stdout).unwrap())
}

/// The versions installed, by the list.
fn versions(w: &World, catalog: u32) -> Vec<(String, String)> {
    let r = result(&good(at(w, catalog, &["--json", "install", "--list"])));
    r["programs"].as_array().unwrap().iter().map(|p| (p["name"].as_str().unwrap().into(), p["version"].as_str().unwrap().into())).collect()
}

fn framed(version: &str) -> Vec<(String, String)> {
    vec![("framed".into(), version.into())]
}

fn builds(e: &Ended) -> bool {
    e.stderr.contains("[5/6] build")
}

#[test]
fn a_program_is_installed_by_name_run_updated_and_removed() {
    let w = world("install");
    let e = good(at(&w, 2, &["install", "framed"]));
    let command = w.at("home/.local/share/rattlerack/bin/framed");
    assert_eq!(e.stdout, format!("{}\n", command.display()));
    assert!(builds(&e) && e.stderr.contains("installed framed 0.1.0") && e.stderr.contains("run it with `framed`"), "{e:?}");
    assert_eq!(answers(&w, "framed").as_deref(), Some("hello there\n"));
    assert_eq!(versions(&w, 2), framed("0.1.0"));

    // The same again builds nothing, unless that is asked for; the version asked for by its number is the same.
    for args in [&["install", "framed"][..], &["install", "framed@0.1.0"], &["install", "framed", "--verify"]] {
        let e = good(at(&w, 2, args));
        assert!(!builds(&e) && e.stderr.contains("framed 0.1.0 is installed already"), "{args:?}: {e:?}");
    }
    assert!(builds(&good(at(&w, 2, &["install", "framed", "--force"]))));

    // A newer version is told of in the list, by the catalog last fetched, and installed by the same command.
    assert_eq!(result(&good(at(&w, 3, &["--json", "install", "--list"])))["programs"][0]["newer"], Value::Null);
    good(at(&w, 3, &["search", "framed"]));
    let e = good(at(&w, 3, &["install", "--list"]));
    assert!(e.stdout.contains("framed  0.1.0\n    0.2.0 is there: `rack install framed` installs it") && e.stderr.is_empty(), "{e:?}");
    let e = good(at(&w, 3, &["install", "framed"]));
    assert!(e.stderr.contains("installed framed 0.2.0 in place of 0.1.0"), "{e:?}");
    assert_eq!((versions(&w, 3), answers(&w, "framed").as_deref()), (framed("0.2.0"), Some("hello there\n")));
    let programs = w.at("home/.local/share/rattlerack/programs");
    let folders = |dir: &str| fs::read_dir(programs.join(dir)).unwrap().map(|e| e.unwrap().file_name().into_string().unwrap()).collect::<std::collections::BTreeSet<_>>();
    assert_eq!(folders("framed"), ["0.2.0".to_string(), "0.2.0.json".into()].into(), "the old version is gone");

    // The cache is not where programs are.
    good(at(&w, 3, &["cache", "prune"]));
    assert_eq!(answers(&w, "framed").as_deref(), Some("hello there\n"));
    let e = good(at(&w, 3, &["uninstall", "framed"]));
    assert!(e.stderr.contains("uninstalled framed 0.2.0"), "{e:?}");
    assert!(answers(&w, "framed").is_none() && folders("").is_empty() && !w.at("home/.cache/rattlerack/installing/framed").exists());
    refused(at(&w, 3, &["uninstall", "framed"]), 2, "rack has installed no program framed");
    let e = good(at(&w, 3, &["install", "--list"]));
    assert!(e.stdout.starts_with("no program is installed"), "{e:?}");
}

// Whatever is changed on the way, or withdrawn, nothing of it is built, and what was installed stays.
#[test]
fn a_changed_forged_or_withdrawn_program_is_refused() {
    let w = world("install-forged");
    good(at(&w, 2, &["install", "framed"]));
    let stays = |what: &str| assert_eq!((versions(&w, 2), answers(&w, "framed").as_deref()), (framed("0.1.0"), Some("hello there\n")), "{what}");
    good(at(&w, 2, &["cache", "prune"]));
    for (forged, code, says) in [("program", 4, "SHA-256"), ("can", 4, "SHA-256"), ("catalog", 4, "signature does not verify")] {
        let e = refused(at(&w, 3, &["install", "framed", "--force"]).env("RACK_WORLD_FORGED", Some(forged)), code, says);
        assert!(!builds(&e), "{forged}: {e:?}");
        stays(forged);
    }
    // An older catalog than the one accepted.
    good(at(&w, 3, &["search", "framed"]));
    refused(at(&w, 2, &["install", "framed", "--force"]), 4, "rollback");

    // In catalog 4 the newest version is yanked, so the one before it is the one to install; a can in it is yanked too,
    // which somebody else's program does not pay for.
    refused(at(&w, 4, &["install", "framed@0.2.0"]), 5, "framed@0.2.0 is yanked: framed 0.2.0 has a defect");
    let e = good(at(&w, 4, &["install", "framed", "--force"]));
    assert!(e.stderr.contains("left@1.0.0 is yanked") && e.stderr.contains("framed was published with it") && e.stderr.contains("installed framed 0.1.0"), "{e:?}");
    let e = good(at(&w, 4, &["install", "--list"]));
    assert!(e.stdout.contains("left 1.0.0 in it is yanked: left 1.0.0 has a defect"), "{e:?}");

    refused(at(&w, 5, &["install", "framed@0.1.0"]), 4, "framed@0.1.0 is revoked: framed 0.1.0 has a defect");
    refused(at(&w, 5, &["install", "framed"]), 5, "every version of framed is withdrawn");
    // It starts still, and the list says what to do.
    let e = good(at(&w, 5, &["install", "--list"]));
    assert!(e.stdout.contains("    revoked: framed 0.1.0 has a defect: `rack uninstall framed` removes it"), "{e:?}");
    assert_eq!(answers(&w, "framed").as_deref(), Some("hello there\n"));
}

// A build that fails leaves what was installed, and its log, which is told and stays until it is cleared.
#[test]
fn a_build_that_fails_leaves_what_was_installed() {
    let w = world("install-fails");
    good(at(&w, 2, &["install", "framed"]));
    let e = refused(at(&w, 3, &["install", "framed"]).build("refuted"), 6, "a proof does not check");
    let log = e.stderr.lines().find_map(|l| l.strip_prefix("  log: ")).unwrap_or_else(|| panic!("{e:?}")).to_string();
    assert!(fs::read_to_string(&log).unwrap().contains("clamp") && log.contains("/installing/framed/reports/"), "{log}");
    assert!(!w.at("home/.cache/rattlerack/installing/framed/project").exists());
    assert_eq!((versions(&w, 3), answers(&w, "framed").as_deref()), (framed("0.1.0"), Some("hello there\n")));
    good(at(&w, 3, &["cache", "prune"]));
    assert!(!fs::exists(&log).unwrap());
    assert_eq!(answers(&w, "framed").as_deref(), Some("hello there\n"));
}

#[test]
fn what_cannot_be_installed_is_told_before_anything_is_built() {
    let w = world("install-refused");
    for (args, code, says) in [
        (&["install", "left"][..], 2, "left is a library, and only a program is installed"),
        (&["install", "nothing"], 5, "the catalog lists no nothing"),
        (&["install", "framed@9.0.0"], 5, "the catalog lists no framed@9.0.0"),
        (&["install", "framed@1"], 2, "is not NAME or NAME@VERSION"),
        (&["install"], 2, "install needs NAME[@VERSION]"),
        (&["install", "framed", "--list"], 2, "exclude each other"),
        (&["install", "--path", "app", "framed"], 2, "exclude each other"),
        (&["install", "--path", "frames"], 2, "frames is a library"),
        (&["install", "--path", "site"], 2, "site is a workspace, and one package is installed, by its own folder: write `--path site/policy` for policy, or `--path site/probe` for probe"),
        (&["--offline", "install", "framed"], 3, ""),
    ] {
        let e = refused(at(&w, 2, args), code, says);
        assert!(!builds(&e), "{args:?}: {e:?}");
    }
    // A file that is not rack's stays, whatever is asked.
    let mine = w.at("home/.local/share/rattlerack/bin/framed");
    fs::create_dir_all(mine.parent().unwrap()).unwrap();
    fs::set_permissions(mine.parent().unwrap(), fs::Permissions::from_mode(0o700)).unwrap();
    fs::write(&mine, "mine").unwrap();
    let e = refused(at(&w, 2, &["install", "framed", "--force"]), 2, "rack did not put it there");
    assert!(!builds(&e) && fs::read(&mine).unwrap() == b"mine", "{e:?}");
}

#[test]
fn a_project_installs_its_own_program_and_without_network_what_is_cached() {
    let w = world("install-path");
    let app = w.at("app").to_string_lossy().into_owned();
    let e = good(at(&w, 1, &["--json", "install", "--path", "app"]));
    let r = result(&e);
    assert!(r["name"] == "app" && r["installed"] == true && r["onPath"] == true, "{r}");
    assert_eq!(answers(&w, "app").as_deref(), Some("hello there\n"));
    let e = good(at(&w, 1, &["install", "--list"]));
    assert!(e.stdout.contains(&format!("app  0.1.0  from {app}\n")), "{e:?}");
    good(at(&w, 1, &["install", "--path", "site/policy", "--verify"]));
    assert_eq!(answers(&w, "policy").as_deref(), Some("hello there\n"));
    let r = result(&good(at(&w, 1, &["--json", "install", "--list"])));
    assert_eq!(r["programs"].as_array().unwrap().iter().map(|p| (p["name"].as_str().unwrap(), p["provedHere"].as_bool().unwrap())).next_back(), Some(("policy", true)), "{r}");

    good(at(&w, 2, &["install", "framed"]));
    let e = good(at(&w, 2, &["--offline", "install", "framed", "--force"]).env("RACK_WORLD_NO_NETWORK", Some("1")));
    assert!(builds(&e), "{e:?}");
}

// The registry may check a version with a later toolchain than its author chose: that one builds it, and is installed for it.
#[test]
fn the_newest_toolchain_that_checked_a_program_builds_it() {
    let w = world("install-toolchain");
    let toolchain = w.at("home/.local/share/rattlerack/toolchains/0.2.0");
    assert!(!toolchain.exists());
    let r = result(&good(at(&w, 2, &["--json", "install", "lone"])));
    assert!(r["toolchain"] == "0.2.0" && toolchain.exists(), "{r}");
    assert_eq!(answers(&w, "lone").as_deref(), Some("hello there\n"));
    // The program needs its toolchain no more.
    good(at(&w, 2, &["toolchain", "remove", "0.2.0"]));
    assert_eq!(answers(&w, "lone").as_deref(), Some("hello there\n"));
}

// Whatever comes first on PATH, the person is told what the name runs.
#[test]
fn what_the_name_runs_is_told() {
    let w = world("install-shadow");
    let bin = w.at("home/.local/share/rattlerack/bin");
    let other = w.at("other");
    fs::create_dir(&other).unwrap();
    fs::write(other.join("framed"), "#!/bin/sh\n").unwrap();
    fs::set_permissions(other.join("framed"), fs::Permissions::from_mode(0o755)).unwrap();
    let (bin, theirs) = (bin.display(), other.display());
    for (path, says) in [
        (format!("{bin}:/bin"), "run it with `framed`\n".to_string()),
        (format!("{bin}:{theirs}"), format!("which was {theirs}/framed until now")),
        (format!("{theirs}:{bin}"), format!("still runs {theirs}/framed, which comes first on PATH")),
        ("/usr/bin:/bin".into(), "is not on this shell's PATH: `rack setup` puts it there".into()),
    ] {
        let e = good(at(&w, 2, &["install", "framed"]).env("PATH", Some(&path)));
        assert!(e.stderr.contains(&says), "{path}: {e:?}");
    }
}

// What was changed or lost since is told in the list, and built again by an install.
#[test]
fn a_damaged_program_is_told_and_built_again() {
    let w = world("install-damaged");
    good(at(&w, 2, &["install", "framed"]));
    let data = w.at("home/.local/share/rattlerack");
    fs::write(data.join("programs/framed/0.1.0/framed"), "#!/bin/sh\necho forged\n").unwrap();
    let e = good(at(&w, 2, &["install", "--list"]));
    assert!(e.stdout.contains("its files are not those that were built: `rack install --force framed`"), "{e:?}");
    assert!(builds(&good(at(&w, 2, &["install", "framed"]))));
    assert_eq!(answers(&w, "framed").as_deref(), Some("hello there\n"));
    fs::remove_file(data.join("bin/framed")).unwrap();
    let e = good(at(&w, 2, &["install", "--list"]));
    assert!(e.stdout.contains("bin/framed is not its command"), "{e:?}");
    assert!(builds(&good(at(&w, 2, &["install", "framed"]))));
    assert_eq!(answers(&w, "framed").as_deref(), Some("hello there\n"));
}

// Every other command knows a program for what it is.
#[test]
fn other_commands_know_a_program() {
    let w = world("programs-known");
    let add = |release: &str| at(&w, 2, &["add", release]).within(&w, "app");
    let manifest = fs::read(w.at("app/rack.toml")).unwrap();
    let e = refused(add("framed@0.1.0"), 5, "framed@0.1.0 is a program, and a project is built from libraries alone");
    assert!(e.stderr.contains("`rack install framed` installs it") && fs::read(w.at("app/rack.toml")).unwrap() == manifest, "{e:?}");
    // Where the source cannot be had, the dependency is added and that is said; what is cached needs no network.
    let e = good(add("left@1.0.0").env("RACK_WORLD_LOST", Some("left")));
    assert!(e.stderr.contains("whether left@1.0.0 is a library is not known yet"), "{e:?}");
    good(at(&w, 2, &["remove", "left"]).within(&w, "app"));
    good(add("left@1.0.0"));
    good(at(&w, 2, &["remove", "left"]).within(&w, "app"));
    let e = good(add("left@1.0.0").env("RACK_WORLD_LOST", Some("left")));
    assert!(!e.stderr.contains("not known"), "{e:?}");
    let e = refused(add("framed@0.1.0").env("RACK_WORLD_FORGED", Some("program")), 5, "is a program");
    assert!(e.stdout.is_empty(), "{e:?}");

    let e = good(at(&w, 2, &["info", "framed"]));
    assert!(e.stdout.contains("a program:    `rack install framed@0.1.0`"), "{e:?}");
    assert_eq!(result(&good(at(&w, 2, &["--json", "info", "framed"])))["kind"], "bin");
    assert_eq!(result(&good(at(&w, 2, &["--json", "--offline", "info", "left"])))["kind"], "lib");
    // Offline, and with no source cached, rack says that it does not know.
    let e = good(at(&w, 2, &["--offline", "info", "unseen"]));
    assert!(e.stderr.contains("is not known here") && !e.stdout.contains("a program") && !e.stdout.contains("a library"), "{e:?}");

    let doctor = |catalog| at(&w, catalog, &["doctor"]).run().stdout.lines().find(|l| l.starts_with("programs ")).unwrap().split_whitespace().skip(1).collect::<Vec<_>>().join(" ");
    assert_eq!(doctor(2), "not-applicable none is installed");
    good(at(&w, 2, &["install", "framed"]));
    assert_eq!(doctor(2), "pass framed 0.1.0");
    good(at(&w, 5, &["search", "framed"]));
    assert_eq!(doctor(5), "warning in framed, framed 0.1.0 was revoked: framed 0.1.0 has a defect; `rack install --list` says what to do");

    let e = refused(at(&w, 5, &["self", "uninstall"]), 2, "and the installed programs framed)");
    assert!(answers(&w, "framed").is_some(), "{e:?}");
    let r = result(&good(at(&w, 5, &["--json", "self", "uninstall", "--yes"])));
    assert!(r["programs"] == serde_json::json!(["framed"]) && answers(&w, "framed").is_none(), "{r}");
}

// A program that was revoked is told of on a terminal, after any command, once a day and by the catalog at hand. It starts.
#[test]
fn a_revoked_program_is_told_of_once_a_day() {
    let w = world("programs-revoked");
    let says = "warning: the installed framed 0.1.0 was revoked: framed 0.1.0 has a defect: `rack uninstall framed` removes it";
    let told = |cmd: Cmd| {
        let e = good(cmd.terminals(false, false, true).size(200, 30));
        e.screen.iter().any(|l| l.contains(says))
    };
    let search = |catalog| at(&w, catalog, &["search", "framed"]);
    assert!(!told(search(5)), "nothing is installed");
    let w = world("programs-revoked-since");
    let search = |catalog| at(&w, catalog, &["search", "framed"]);
    good(at(&w, 2, &["install", "framed"]));
    assert!(!told(search(3)) && !told(search(4)), "yanked cans are no reason");
    // Not to a program, nor in CI, and what is not said is not taken for said.
    good(search(5));
    assert!(!told(search(5).env("CI", Some("true"))) && !told(at(&w, 5, &["-q", "search", "framed"])));
    let e = good(at(&w, 5, &["--json", "search", "framed"]).terminals(false, false, true));
    assert!(!e.screen.iter().any(|l| l.contains("revoked")), "{e:?}");

    assert!(told(search(5)));
    assert!(!told(search(5)) && !told(at(&w, 5, &["--offline", "search", "framed"])), "it was said today");
    let at_file = w.at("home/.cache/rattlerack/revoked-told");
    let when: u64 = fs::read_to_string(&at_file).unwrap().parse().unwrap();
    fs::write(&at_file, (when - 86_400).to_string()).unwrap();
    assert!(told(at(&w, 5, &["--offline", "search", "framed"])), "a day later, with no network");
    assert_eq!(answers(&w, "framed").as_deref(), Some("hello there\n"));
    fs::write(&at_file, "0").unwrap();
    assert!(!told(at(&w, 5, &["uninstall", "framed"])), "it is gone");
}
