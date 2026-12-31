//! What rack makes for a project is in its cache, and nothing of it in the project.

use std::fs;
#[cfg(target_os = "linux")]
use std::os::unix::fs::MetadataExt;
use std::os::unix::fs::{PermissionsExt, symlink};
use std::path::{Path, PathBuf};
use std::process::Command;

use rack_journeys::{Ended, World};
use serde_json::Value;

fn world(name: &str) -> World {
    World::new(env!("CARGO_BIN_EXE_rack-on-a-world"), name)
}

#[track_caller]
fn run(w: &World, dir: &str, args: &[&str]) -> Ended {
    let e = w.rack(dir, args).terminals(false, false, false).run();
    assert_eq!(e.code, 0, "rack {args:?} in {dir}: {e:?}");
    e
}

/// The one path that rack path prints.
#[track_caller]
fn path(w: &World, dir: &str, args: &[&str]) -> PathBuf {
    let e = run(w, dir, &[&["path"], args].concat());
    let path = PathBuf::from(e.stdout.strip_suffix('\n').unwrap());
    assert!(path.is_absolute() && path.exists(), "{e:?}");
    path
}

fn paths(files: Vec<(PathBuf, Vec<u8>)>) -> Vec<PathBuf> {
    files.into_iter().map(|(p, _)| p).collect()
}

#[test]
fn after_every_command_a_project_holds_only_what_is_committed() {
    let w = world("clean");
    run(&w, "", &["init", "fresh", "--kind", "bin"]);
    let made = paths(w.files("fresh"));
    run(&w, "fresh", &["lock"]);
    let committed = w.files("fresh");
    let mut with_lock = made;
    with_lock.push(w.at("fresh/rack.lock"));
    with_lock.sort();
    let mut now = paths(committed.clone());
    now.sort();
    assert_eq!(now, with_lock);
    run(&w, "site", &["lock"]);
    let workspace = w.files("site");
    let each: [&[&str]; 9] = [&["check"], &["build"], &["test"], &["run", "--", "once", "there"], &["verify"], &["doc"], &["fetch"], &["deps"], &["path"]];
    for args in each {
        run(&w, "fresh", args);
        assert_eq!(w.files("fresh"), committed, "after rack {args:?}");
        // A program is of one member, and so is what was built of it.
        let one: &[&str] = if matches!(args[0], "run" | "path") { &["--member", "policy"] } else { &[] };
        run(&w, "site", &[&args[..1], one, &args[1..]].concat());
        assert_eq!(w.files("site"), workspace, "after rack {args:?} in a workspace");
    }
    for dir in ["fresh", "site", "site/policy"] {
        assert!(!w.at(dir).join(".rack").exists());
    }
}

// A program finds none of the user's files in rack run. What rack then says is the line that starts it with them, as a shell reads it.
#[test]
fn a_program_that_fails_is_shown_how_to_start_with_the_users_files() {
    let w = world("by-itself");
    for (dir, flags) in [("app", &[][..]), ("site", &["--member", "probe"])] {
        fs::write(w.at(dir).join("a friend's note.txt"), "read\n").unwrap();
        let e = w.rack(dir, &[&["run"], flags, &["--", "reads", "a friend's note.txt"]].concat()).terminals(false, false, false).run();
        assert!(e.code == 1 && e.stdout.is_empty(), "{e:?}");
        let (_, said) = e.stderr.split_once("rack: the program exited with status 1\n").expect("its status");
        let line = said.strip_prefix("rack: it was given none of your files. This starts it with them: ").expect("the line").strip_suffix('\n').unwrap();
        assert_eq!(line.lines().count(), 1, "{e:?}");

        let asked = [&["path"], flags].concat();
        let script = format!("rack() {{ [ \"$*\" = '{}' ] && echo '{}'; }}\n{line}\n", asked.join(" "), path(&w, dir, flags).display());
        let ran = Command::new("sh").args(["-c", &script]).current_dir(w.at(dir)).output().unwrap();
        assert!(ran.status.success() && ran.stdout == b"read\n", "{script}{ran:?}");

        // Nothing of it after a program that ended well, nor for one who asked for quiet.
        let e = run(&w, dir, &[&["run"], flags, &["--", "once", "there"]].concat());
        assert!(e.stdout == "hello there\n" && !e.stderr.contains("your files"), "{e:?}");
        let e = w.rack(dir, &[&["-q", "run"], flags, &["--", "reads", "a friend's note.txt"]].concat()).terminals(false, false, false).run();
        assert!(e.code == 1 && e.stderr.is_empty(), "{e:?}");
    }
}

// What rack lsp starts to know the types ends soon where another rack holds the project, by a status of its own: it is no fault of the text.
#[test]
fn what_tells_the_types_does_not_wait_for_a_build() {
    let w = world("types-held");
    let mut s = w.rack("app", &["build"]).slow(100).start();
    s.sees("of 100");
    let began = std::time::Instant::now();
    let e = w.rack("app", &["lsp", "--types"]).terminals(false, false, false).input("").run();
    assert!(e.code == 76 && e.stdout.is_empty() && e.stderr.contains("another rack operation holds"), "{e:?}");
    assert!(began.elapsed() < std::time::Duration::from_secs(8), "{:?}", began.elapsed());
    s.types("\x03");
    assert_eq!(s.end().code, 130);
}

#[test]
fn rack_path_prints_where_things_are() {
    let w = world("path");
    let refused = |dir: &str, args: &[&str], code: i32, says: &str| {
        let e = w.rack(dir, &[&["--json", "path"], args].concat()).terminals(false, false, false).run();
        assert!(e.code == code && e.stdout.contains(says), "rack path {args:?} in {dir}: {e:?}");
    };
    for (what, says) in [(&[][..], "run `rack build`"), (&["log"], "no command has left a log"), (&["report"], "run `rack verify`"), (&["docs"], "run `rack doc`")] {
        refused("app", what, 3, says);
    }
    refused("app", &["out"], 2, "ask for log, report, docs or toolchain");
    let built = run(&w, "app", &["build"]).stdout;
    let e = run(&w, "app", &["path"]);
    assert!(e.stdout == built && e.stderr.contains("built at "), "{e:?}");
    assert_eq!(path(&w, "app", &[]), w.kept("app", "out/app"));
    let json: Value = serde_json::from_str(run(&w, "app", &["--json", "path"]).stdout.lines().last().unwrap()).unwrap();
    assert!(json["result"]["path"] == built.trim_end() && json["result"]["builtAt"].as_str().is_some_and(|at| at.ends_with('Z')), "{json}");
    // A copy that a person takes starts wherever it is put.
    fs::copy(path(&w, "app", &[]), w.at("taken")).unwrap();
    assert_eq!(Command::new(w.at("taken")).args(["once", "there"]).output().unwrap().stdout, b"hello there\n");

    run(&w, "app", &["verify"]);
    run(&w, "app", &["doc"]);
    assert_eq!(path(&w, "app", &["report"]), w.kept("app", "reports/trust-report.md"));
    assert_eq!(path(&w, "app", &["docs"]), w.kept("app", "doc/index.html"));
    assert_eq!(path(&w, "app", &["toolchain"]), w.at("home/.local/share/rattlerack/toolchains/0.1.0"));
    // The log is the failure's, whatever passed since, until that command passes.
    let failed = |command: &str| assert_ne!(w.rack("app", &[command]).build("refuted").terminals(false, false, false).run().code, 0);
    assert_eq!(path(&w, "app", &["log"]), w.kept("app", "reports/verify.log"));
    w.edit("app/src/main.rt");
    failed("build");
    run(&w, "app", &["verify"]);
    assert_eq!(path(&w, "app", &["log"]), w.kept("app", "reports/build.log"));
    // The build before the one that failed is still there.
    path(&w, "app", &[]);
    run(&w, "app", &["build"]);
    failed("test");
    assert!(path(&w, "app", &["log"]).starts_with(w.kept("app", "reports")));
    // What fails on the very files of the last build takes it back, so there is none to give.
    refused("app", &[], 3, "run `rack build`");
    run(&w, "app", &["build"]);

    // A library's is the interface that a crate is compiled with, and a workspace has one of each member.
    run(&w, "site", &["build"]);
    assert_eq!(path(&w, "site/wire", &[]), w.kept("site", "out/wire.rti"));
    assert_eq!(path(&w, "site", &["--member", "probe"]), w.kept("site", "out/probe"));
    refused("site", &[], 2, "takes one member");
    for pick in ["--member", "--bin"] {
        refused("site", &["log", pick, "probe"], 2, "--member and --bin pick what was built");
    }

    // It waits for nothing: a build that runs has the project meanwhile.
    w.edit("app/src/main.rt");
    let mut s = w.rack("app", &["build"]).slow(40).start();
    s.sees("of 100");
    let e = run(&w, "app", &["path"]);
    assert!(!e.stderr.contains("waiting"), "{e:?}");
    assert_eq!(s.end().code, 0);
}

#[test]
fn two_folders_of_one_project_have_nothing_in_common() {
    let w = world("worktrees");
    run(&w, "app", &["build"]);
    assert!(Command::new("cp").arg("-a").args([w.at("app"), w.at("copy")]).status().unwrap().success());
    let e = w.rack("copy", &["path"]).terminals(false, false, false).run();
    assert_eq!(e.code, 3, "a copy has what the other built: {e:?}");
    let e = run(&w, "copy", &["build"]);
    assert!(!e.stderr.contains("has not changed") && w.kept("copy", "out/app") == *e.stdout.trim_end(), "{e:?}");
    assert_ne!(w.kept("copy", ""), w.kept("app", ""));
    // Through a link it is the same project.
    symlink(w.at("app"), w.at("link")).unwrap();
    assert!(run(&w, "link", &["build"]).stderr.contains("has not changed since"));
}

#[test]
fn an_earlier_racks_folder_goes_and_its_edits_are_kept() {
    let w = world("moved");
    let committed = w.files("app");
    let old = w.at("app/.rack");
    for (file, text) in [("out/app", "an old program"), ("reports/MODULE.bazel.hand-edited-0011223344556677", "mine"), ("check/project/key", "x"), ("project.lock", "")] {
        fs::create_dir_all(old.join(file).parent().unwrap()).unwrap();
        fs::write(old.join(file), text).unwrap();
    }
    let e = run(&w, "app", &["build"]);
    assert!(e.stderr.contains(&format!("removed {} (", old.display())) && e.stderr.contains("`rack path` says where"), "{e:?}");
    assert_ne!(fs::read(e.stdout.trim_end()).unwrap(), b"an old program");
    assert_eq!(w.files("app"), committed);
    let kept = w.files("home/.local/share/rattlerack/replaced");
    assert!(kept.len() == 1 && kept[0].1 == b"mine" && e.stderr.contains(kept[0].0.to_str().unwrap()), "{kept:?} {e:?}");
    assert!(!run(&w, "app", &["build"]).stderr.contains("removed"));
}

#[test]
fn a_project_that_nobody_may_write_to_is_built() {
    let w = world("read-only");
    let mode = |mode: u32| ["app/src", "app"].iter().for_each(|d| fs::set_permissions(w.at(d), fs::Permissions::from_mode(mode)).unwrap());
    mode(0o555);
    for args in [&["check"][..], &["build"], &["test"], &["run", "--", "once", "there"], &["verify"]] {
        run(&w, "app", args);
    }
    mode(0o755);
}

/// A folder on another disk than the world's, removed when dropped.
#[cfg(target_os = "linux")]
struct Elsewhere(PathBuf);

#[cfg(target_os = "linux")]
impl Drop for Elsewhere {
    fn drop(&mut self) {
        let _ = Command::new("chmod").args(["-R", "u+w"]).arg(&self.0).status();
        let _ = fs::remove_dir_all(&self.0);
    }
}

#[cfg(target_os = "linux")]
#[test]
fn a_cache_on_another_disk_serves_as_well() {
    let w = world("disks");
    let disk = |p: &Path| fs::metadata(p).unwrap().dev();
    let away = Elsewhere(PathBuf::from(format!("/dev/shm/rack-journey-{}", std::process::id())));
    fs::create_dir(&away.0).unwrap();
    assert_ne!(disk(&away.0), disk(&w.at("app")), "this test needs a temporary folder that is not on /dev/shm");
    let cache = w.at("home/.cache");
    assert!(Command::new("cp").arg("-a").args([&cache, &away.0.join("cache")]).status().unwrap().success());
    assert!(Command::new("rm").arg("-rf").arg(&cache).status().unwrap().success());
    symlink(away.0.join("cache"), &cache).unwrap();
    // It writes several of the project's files, all or none, from the one disk to the other.
    let edited = format!("{}# mine\n", fs::read_to_string(w.at("app/MODULE.bazel")).unwrap());
    fs::write(w.at("app/MODULE.bazel"), &edited).unwrap();
    run(&w, "app", &["lock", "--regenerate"]);
    assert!(!fs::read_to_string(w.at("app/MODULE.bazel")).unwrap().contains("# mine"));
    for args in [&["check"][..], &["build"], &["test"], &["run", "--", "once", "there"], &["verify"], &["doc"]] {
        run(&w, "app", args);
    }
    assert_eq!(disk(&path(&w, "app", &[])), disk(&away.0));
}

#[test]
fn what_goes_with_an_edited_build_file_is_in_the_answer() {
    let w = world("edited-build");
    let file = w.at("app/BUILD.bazel");
    let own = fs::read_to_string(&file).unwrap();
    fs::write(&file, own.replacen("    o3 = True,\n", "    o3 = True,\n    whole_program = True,\n    stack_size = 1,\n", 1)).unwrap();
    let answer = |args: &[&str], code: i32| {
        let e = w.rack("app", args).terminals(false, false, false).run();
        assert_eq!(e.code, code, "{e:?}");
        serde_json::from_str::<Value>(e.stdout.lines().last().unwrap()).unwrap()
    };
    let refused = answer(&["--json", "lock"], 2);
    assert_eq!((&refused["error"]["details"]["attributes"], &refused["error"]["details"]["files"]), (&"stack_size,whole_program".into(), &"BUILD.bazel".into()), "{refused}");
    let locked = answer(&["--json", "lock", "--regenerate"], 0);
    let line = 1 + own.lines().position(|l| l == "    o3 = True,").unwrap() as i64;
    let taken: Vec<_> = locked["result"]["notTaken"].as_array().unwrap().iter().map(|n| (n["file"].as_str().unwrap(), n["line"].as_i64().unwrap(), n["name"].as_str().unwrap(), n["why"].as_str().unwrap().split(": ").next().unwrap())).collect();
    assert_eq!(taken, [("BUILD.bazel", line + 1, "whole_program", "whole_program = True"), ("BUILD.bazel", line + 2, "stack_size", "stack_size = 1")]);
    assert_eq!((fs::read_to_string(&file).unwrap(), &answer(&["--json", "lock"], 0)["result"]["notTaken"]), (own, &serde_json::json!([])));
}

#[test]
fn what_is_kept_is_listed_and_cleared() {
    let w = world("cache");
    run(&w, "app", &["build"]);
    run(&w, "site", &["build"]);
    let e = run(&w, "", &["cache", "list"]);
    let rows: Vec<&str> = e.stdout.lines().collect();
    assert!(rows[0].starts_with("PROJECT") && rows[1].starts_with(w.at("app").to_str().unwrap()) && rows[2].starts_with(w.at("site").to_str().unwrap()) && rows[3].starts_with("For all projects: archives "), "{e:?}");
    // A program that runs has nothing of it: it is cleared beside the program, which goes on.
    let mut s = w.rack("app", &["run"]).terminals(true, true, true).start();
    s.sees("ready");
    let e = run(&w, "app", &["cache", "prune", "--here"]);
    assert!(e.stderr.contains(&format!("cleared what rack kept for {}, ", w.at("app").display())), "{e:?}");
    assert!(!w.kept("app", "").exists() && w.kept("site", "out/probe").exists());
    s.types("\x03");
    assert_eq!(s.end().code, 7);
    // While a build runs it is left.
    let mut s = w.rack("app", &["build"]).slow(40).start();
    s.sees("of 100");
    let e = run(&w, "", &["cache", "prune", "--all"]);
    assert!(e.stderr.contains(&format!("left what rack keeps for {}: a command is using it", w.at("app").display())) && !w.kept("site", "").exists(), "{e:?}");
    let e = s.end();
    assert!(e.code == 0 && Path::new(e.stdout.trim_end()).exists(), "{e:?}");

    let gone = w.kept("app", "");
    fs::remove_dir_all(w.at("app")).unwrap();
    assert!(run(&w, "", &["cache", "list"]).stdout.contains("app (gone)"));
    let json: Value = serde_json::from_str(run(&w, "", &["--json", "cache", "prune"]).stdout.lines().last().unwrap()).unwrap();
    assert!(json["result"]["projects"][0]["project"] == w.at("app").to_str().unwrap() && json["result"]["projects"][0]["left"] == serde_json::json!([]) && !gone.exists(), "{json}");
    let e = w.rack("", &["cache", "prune", "--project", "app"]).terminals(false, false, false).run();
    assert!(e.code == 2 && e.stderr.contains("rack keeps nothing for a project at"), "{e:?}");
    let e = w.rack("site", &["cache", "prune", "--here", "--all"]).terminals(false, false, false).run();
    assert!(e.code == 2 && e.stderr.contains("exclude each other"), "{e:?}");
}
