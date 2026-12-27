//! Setting rack up, updating it in place and removing it.

use std::fs;
use std::os::unix::fs::{PermissionsExt, symlink};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::{Mutex, MutexGuard};
use std::time::Duration;

use rack_failure::Code;
use rack_registrytest::{Home, Origin, ReleaseLine, digest, stand_in};
use rack_schema::Time;
use rack_toolchain::Dirs;
use rack_transport::Cancel;

use crate::published_test::{source, version};
use crate::*;

/// The tests here run executables they write. A process another thread starts meanwhile would
/// hold such a file open for writing for an instant, and the kernel then refuses to run it.
fn one_at_a_time() -> MutexGuard<'static, ()> {
    static LOCK: Mutex<()> = Mutex::new(());
    LOCK.lock().unwrap_or_else(|e| e.into_inner())
}

fn executable(path: &Path, content: &[u8]) -> PathBuf {
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, content).unwrap();
    fs::set_permissions(path, fs::Permissions::from_mode(0o755)).unwrap();
    path.to_path_buf()
}

/// A user whose downloaded rack says it is 1.0.0.
fn user(home: &Home) -> Installation {
    let h = home.path().join("user");
    fs::create_dir_all(&h).unwrap();
    let at = h.clone();
    Installation {
        dirs: Dirs::from_env(move |k| (k == "HOME").then(|| at.clone().into())).unwrap(),
        // A PATH with no zsh, whatever the host has.
        path: home.path().join("no-programs").into(),
        running: executable(&home.path().join("download/rack"), &stand_in("1.0.0")),
        home: h,
    }
}

fn status<'a>(checks: &'a [rack_toolchain::Check], name: &str) -> (&'a str, &'a str) {
    let c = checks.iter().find(|c| c.name == name).unwrap_or_else(|| panic!("no check {name}"));
    (&c.status, &c.message)
}

#[test]
fn setup_installs_rack_first_on_path_and_uninstall_leaves_nothing() {
    let _one = one_at_a_time();
    let home = Home::new("setup");
    let mut u = user(&home);
    let dotfiles = home.path().join("dotfiles/bashrc");
    fs::create_dir_all(dotfiles.parent().unwrap()).unwrap();
    fs::write(&dotfiles, "export A=1").unwrap();
    symlink(&dotfiles, u.home.join(".bashrc")).unwrap();
    fs::create_dir_all(u.home.join(".config/fish")).unwrap();

    let done = u.setup("1.0.0", true, Time::now()).unwrap();
    assert_eq!(done.program, u.home.join(".local/share/rattlerack/bin/rack"));
    assert_eq!(done.path_edits, [".profile", ".bashrc", ".config/fish/conf.d/rack.fish"].map(|f| u.home.join(f)));
    assert!(fs::symlink_metadata(u.home.join(".bashrc")).unwrap().is_symlink(), "a linked startup file was replaced");
    // A login shell finds the installed rack first, once, whatever PATH it starts with.
    let bin = u.dirs.bin();
    for (path, want) in [("/usr/bin:/bin".to_string(), format!("{}:/usr/bin:/bin", bin.display())), (format!("{}:/bin", bin.display()), format!("{}:/bin", bin.display()))] {
        let out = Command::new("/bin/sh").args(["-c", ". \"$HOME/.profile\"; . \"$HOME/.bashrc\"; printf %s \"$PATH\""]).env_clear().env("HOME", &u.home).env("PATH", &path).output().unwrap();
        assert_eq!(String::from_utf8_lossy(&out.stdout), want, "{}", String::from_utf8_lossy(&out.stderr));
    }
    // Again: nothing more is changed, and what is missing is put back.
    fs::remove_file(&done.program).unwrap();
    let again = u.setup("1.0.0", true, Time::now()).unwrap();
    assert!(again.path_edits.is_empty() && again.program.is_file(), "{again:?}");

    assert_eq!(status(&u.checks(None, Time::now()), "setup").0, "pass");
    assert_eq!(status(&u.checks(None, Time::now()), "release-line").0, "not-applicable");
    let shadow = executable(&home.path().join("other/rack"), b"#!/bin/sh\n");
    u.path = std::env::join_paths([shadow.parent().unwrap(), &bin]).unwrap();
    let checks = u.checks(None, Time::now());
    let (failed, why) = status(&checks, "setup");
    assert!(failed == "fail" && why.contains("other/rack comes before the installed rack"), "{why}");

    // Not while another operation of rack's runs.
    fs::write(u.dirs.store_lock(), "").unwrap();
    let held = rack_project::acquire(&u.dirs.store_lock(), None).unwrap();
    assert_eq!(u.uninstall().unwrap_err().code, Code::Locked);
    assert!(done.program.is_file(), "a refused uninstall removed rack");
    held.release().unwrap();
    fs::create_dir_all(&u.dirs.cache).unwrap();
    let removed = u.uninstall().unwrap();
    assert!(removed.removed.len() == 5 && removed.package.is_none(), "{removed:?}");
    assert!(!u.dirs.data.exists() && !u.dirs.cache.exists() && !u.home.join(".config/fish/conf.d/rack.fish").exists());
    assert_eq!(fs::read_to_string(u.home.join(".profile")).unwrap(), "");
    assert_eq!(fs::read_to_string(&dotfiles).unwrap(), "export A=1\n");
}

// What nobody can make again outlives rack: copies of files edited by hand, and a change that was cut off.
#[test]
fn uninstall_leaves_what_nobody_can_make_again() {
    let _one = one_at_a_time();
    let home = Home::new("uninstall-left");
    let u = user(&home);
    u.setup("1.0.0", false, Time::now()).unwrap();
    let homes = u.dirs.homes();
    let project = |name: &str| {
        let top = home.path().join(name);
        fs::create_dir_all(&top).unwrap();
        fs::write(top.join("rack.toml"), "m").unwrap();
        let wait = rack_project::Wait { limit: Duration::from_secs(1), progress: &Default::default(), stop: &|| false };
        rack_project::Project::open(&top, &homes, wait).unwrap()
    };
    let (plain, edited, cut) = (project("plain"), project("edited"), project("cut"));
    let copy = edited.backup("BUILD.bazel", b"mine").unwrap();
    let txn = cut.state("txn");
    fs::create_dir(&txn).unwrap();
    let digest = rack_project::sha256(b"new");
    fs::write(txn.join("journal.json"), format!("[{{\"after\":\"{digest}\",\"before\":null,\"name\":\"rack.lock\"}}]")).unwrap();
    fs::write(txn.join("rack.lock"), "new").unwrap();
    // Somebody made the file since.
    fs::write(home.path().join("cut/rack.lock"), "theirs").unwrap();
    edited.close().unwrap();
    cut.close().unwrap();
    // A command that works on a project is not cut short.
    assert_eq!(u.uninstall().unwrap_err().code, Code::Locked);
    assert!(u.program().is_file() && plain.state("").exists());
    let gone = plain.state("");
    plain.close().unwrap();

    let done = u.uninstall().unwrap();
    let left: Vec<&Path> = done.left.iter().map(|(p, _)| p.as_path()).collect();
    assert_eq!(left, [txn.as_path(), homes.replaced.as_path()], "{done:?}");
    assert_eq!((fs::read_to_string(&copy).unwrap().as_str(), fs::read_to_string(txn.join("rack.lock")).unwrap().as_str()), ("mine", "new"));
    assert!(!gone.exists() && !u.dirs.toolchains().exists() && !u.program().exists() && !u.dirs.config.exists());
    let names = |d: &Path| fs::read_dir(d).unwrap().map(|e| e.unwrap().file_name().into_string().unwrap()).collect::<Vec<_>>();
    assert_eq!((names(&u.dirs.cache), names(&u.dirs.data)), (vec!["projects".to_string()], vec!["replaced".to_string()]));
}

#[test]
fn an_update_installs_only_a_newer_release_that_verifies() {
    let _one = one_at_a_time();
    let (home, origin, line) = (Home::new("update"), Origin::new(), ReleaseLine::new());
    let (u, source) = (user(&home), source(&origin));
    let update = || u.update(&source, version("1.0.0"), &Cancel::new(), Time::now());
    let refused = |code: Code, want: &str| {
        let e = update().expect_err(want);
        assert!(e.code == code && e.to_string().contains(want), "want {code} {want:?}: {} {e}", e.code);
        assert_eq!(fs::read(u.program()).unwrap(), stand_in("1.0.0"), "{want}: the installed rack changed");
    };
    let e = update().unwrap_err();
    assert!(e.code == Code::InvalidArgument && e.to_string().contains("run `rack setup`"), "{e}");
    u.setup("1.0.0", false, Time::now()).unwrap();

    // A manifest signed by strangers, and an archive that is not the one the manifest describes,
    // by its digest and by its size.
    line.publish(&origin, "9.0.0", stand_in("9.0.0"));
    let archive = ReleaseLine::archive(stand_in("9.0.0"));
    let good = ReleaseLine::manifest("9.0.0", &digest(&archive), archive.len());
    ReleaseLine::deploy_manifest(&origin, good.clone(), ReleaseLine::stranger().sign(&good));
    refused(Code::Signature, "rack/manifest was refused");
    for (sha256, size, want) in [("0".repeat(64), archive.len(), "rack 9.0.0 was refused: "), (digest(&archive), archive.len() + 1, "rack 9.0.0 was refused: ")] {
        let bad = ReleaseLine::manifest("9.0.0", &sha256, size);
        ReleaseLine::deploy_manifest(&origin, bad.clone(), line.sign(&bad));
        refused(Code::Integrity, want);
    }
    line.publish(&origin, "9.0.0", stand_in("8.0.0"));
    refused(Code::Integrity, "rack 9.0.0 was refused: its executable says \"rack 8.0.0\"");

    // The same release, or an older one a signed manifest still names, changes nothing.
    for old in ["1.0.0", "0.9.9"] {
        line.publish(&origin, old, stand_in(old));
        assert_eq!(update().unwrap(), Updated { from: version("1.0.0"), to: version("1.0.0") }, "{old}");
        assert_eq!(fs::read(u.program()).unwrap(), stand_in("1.0.0"), "{old} replaced 1.0.0");
    }
    line.publish(&origin, "9.0.0", stand_in("9.0.0"));
    assert_eq!(update().unwrap(), Updated { from: version("1.0.0"), to: version("9.0.0") });
    let says = Command::new(u.program()).arg("--version").output().unwrap();
    assert_eq!(says.stdout, b"rack 9.0.0\n");
    let left: Vec<_> = fs::read_dir(u.dirs.bin()).unwrap().map(|e| e.unwrap().file_name()).collect();
    assert_eq!(left, ["rack"], "an update leaves nothing but rack");
}

#[test]
fn a_packages_rack_is_left_to_its_manager() {
    let _one = one_at_a_time();
    let (home, origin) = (Home::new("package"), Origin::new());
    let downloaded = user(&home);
    let program = executable(&home.path().join("opt/rack/rack"), &stand_in("1.0.0"));
    let marker = program.with_file_name(MARKER);
    let write = |program: &Path, format: u32| {
        let m = serde_json::json!({ "format": format, "manager": "apt", "program": program, "update": "sudo apt install --only-upgrade rack", "uninstall": "sudo apt remove rack" });
        fs::write(&marker, m.to_string()).unwrap();
    };
    write(&program, 1);
    let packaged = Installation { running: program.clone(), ..user(&home) };
    let done = packaged.setup("1.0.0", false, Time::now()).unwrap();
    assert_eq!(fs::read_link(&done.program).unwrap(), program, "setup copied a package's rack");
    // Whichever rack runs, the package's manager updates and removes it.
    for u in [&packaged, &downloaded] {
        let update = u.update(&source(&origin), version("1.0.0"), &Cancel::new(), Time::now()).unwrap_err();
        assert!(update.to_string().contains("installed with apt, which updates it: `sudo apt install --only-upgrade rack`"), "{update}");
        assert_eq!(u.update_command().unwrap(), "sudo apt install --only-upgrade rack");
    }
    assert!(downloaded.setup("1.0.0", false, Time::now()).unwrap_err().to_string().contains("is the rack apt installed"));
    // A marker about another executable, or of another format, is an error, not rack's own install.
    write(&downloaded.running, 1);
    assert!(Package::of(&program).unwrap_err().to_string().contains("is not the executable beside it"));
    write(&program, 2);
    assert!(Package::of(&program).unwrap_err().to_string().contains("its format is 2"));
    // The package removed, its link leads nowhere and rack installs itself again.
    fs::remove_dir_all(home.path().join("opt")).unwrap();
    let done = downloaded.setup("1.0.0", false, Time::now()).unwrap();
    assert!(fs::symlink_metadata(done.program).unwrap().is_file());
}

#[test]
fn an_uninstall_under_a_package_manager_removes_what_is_the_users_and_leaves_the_package() {
    let _one = one_at_a_time();
    let home = Home::new("package-uninstall");
    let program = executable(&home.path().join("opt/rack/rack"), &stand_in("1.0.0"));
    let m = serde_json::json!({ "format": 1, "manager": "apt", "program": program, "update": "sudo apt install --only-upgrade rack", "uninstall": "sudo apt remove rack" });
    fs::write(program.with_file_name(MARKER), m.to_string()).unwrap();
    let u = Installation { running: program.clone(), ..user(&home) };
    let link = u.setup("1.0.0", true, Time::now()).unwrap().program;
    let toolchain = executable(&u.dirs.data.join("toolchains/0.1.0/bin/rattle"), b"toolchain");
    let cached = executable(&u.dirs.cache.join("cas/sha256/0"), b"archive");
    let project = executable(&u.home.join("demo/src/main.rt"), b"fn main() {}");

    let done = u.uninstall().unwrap();
    assert_eq!(done.package.map(|p| p.uninstall).as_deref(), Some("sudo apt remove rack"));
    for gone in [&link, &toolchain, &cached, &u.dirs.data, &u.dirs.cache] {
        assert!(fs::symlink_metadata(gone).is_err(), "{} is left", gone.display());
    }
    assert_eq!(fs::read_to_string(u.home.join(".profile")).unwrap(), "", "the PATH lines are left");
    assert!(done.removed.iter().any(|r| r.starts_with("the PATH lines in ")), "{:?}", done.removed);
    assert!(program.is_file() && program.with_file_name(MARKER).is_file(), "the package's own files were removed");
    assert!(project.is_file(), "a project was removed");
    // Again: nothing is left to remove, and the package is still named.
    let again = u.uninstall().unwrap();
    assert!(again.removed.is_empty() && again.package.is_some(), "{again:?}");
}
