//! rack's tests of ending the `.rack/` of an earlier rack.

use std::os::unix::fs::{PermissionsExt, symlink};
use std::sync::{Arc, Mutex};

use rack_progress::{Event, Progress};

use super::*;
use crate::race_test::{homes, temp_dir};
use crate::{LOCK_FILE, MANIFEST_FILE};

/// Keeps what a person is told.
struct Told(Arc<Mutex<Vec<String>>>);

impl rack_progress::Listener for Told {
    fn hear(&self, e: Event) {
        if let Event::Note(text) | Event::Warning(text) = e {
            self.0.lock().unwrap().push(text);
        }
    }
}

/// Opens the project as a command does, and gives what a person was told.
fn opened(top: &Path, at: &Path) -> (Result<PathBuf>, Vec<String>) {
    let said = Arc::new(Mutex::new(vec![]));
    let progress = Progress::to(Told(said.clone()));
    let p = Project::open(top, &homes(at), Wait { limit: Duration::from_millis(100), progress: &progress, stop: &|| false });
    let done = p.and_then(|p| {
        let replaced = p.home().replaced.clone();
        p.close().map(|()| replaced)
    });
    let said = said.lock().unwrap().clone();
    (done, said)
}

fn put(top: &Path, files: &[(&str, &str)]) {
    for (name, text) in files {
        let path = top.join(name);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, text).unwrap();
    }
}

fn project(name: &str) -> (PathBuf, PathBuf) {
    let at = temp_dir(name).canonicalize().unwrap();
    let top = at.join("demo");
    put(&top, &[(MANIFEST_FILE, "m"), (LOCK_FILE, "old lock")]);
    (at, top)
}

fn all(dir: &Path) -> Vec<String> {
    let mut all: Vec<String> = files(dir).unwrap().into_iter().map(|f| f.display().to_string()).collect();
    all.sort();
    all
}

#[test]
fn what_rack_made_goes_and_what_nobody_can_make_again_is_kept() {
    let (at, top) = project("old");
    put(&top, &[
        (".rack/project.lock", ""), (".rack/out/demo", "a program"), (".rack/reports/build.log", "log"), (".rack/check/cache/x", &"x".repeat(5000)), (".rack/doc/index.html", "page"),
        (".rack/reports/BUILD.bazel.hand-edited-0011223344556677", "mine"), (".rack/.rack-tmp-export-1/x", ""), (".rack/editor/12/held.lock", ""),
        (".rack/txn/journal.json", "[\"rack.lock\"]"), (".rack/txn/rack.lock", "new lock"), (".rack/txn/crates/a/MODULE.bazel", "new module"),
    ]);
    // The links that Bazel run by hand had lead out of the project.
    put(&at, &[("toolchain/file", "theirs")]);
    symlink(at.join("toolchain"), top.join(".rack/toolchain")).unwrap();
    let (replaced, said) = opened(&top, &at);
    let replaced = replaced.unwrap();
    assert_eq!(all(&top), [LOCK_FILE, MANIFEST_FILE]);
    assert!(!top.join(".rack").exists() && at.join("toolchain/file").exists());
    assert_eq!(fs::read_to_string(top.join(LOCK_FILE)).unwrap(), "old lock", "the change that was cut off was gone on with");
    let kept = all(&replaced);
    assert_eq!(kept.iter().map(|f| f.split_once('/').map_or(f.as_str(), |(_, rest)| rest)).collect::<Vec<_>>(), ["BUILD.bazel.hand-edited-0011223344556677", "crates/a/MODULE.bazel", "journal.json", "rack.lock"]);
    assert_eq!(fs::read_to_string(replaced.join(&kept[0])).unwrap(), "mine");
    assert_eq!(fs::read_to_string(replaced.join(&kept[3])).unwrap(), "new lock");
    assert!(said.len() == 3 && said[0].contains(replaced.join(&kept[0]).to_str().unwrap()) && said[1].contains("cut off") && said[2].starts_with(&format!("removed {} (4 KiB)", top.join(".rack").display())), "{said:?}");
    // Once.
    assert_eq!(opened(&top, &at).1, [""; 0]);
    remove_tree(&at).unwrap();
}

#[test]
fn what_rack_did_not_make_stays_and_is_named_once() {
    let (at, top) = project("foreign");
    put(&top, &[(".rack/out/demo", "a program"), (".rack/notes.txt", "mine")]);
    let (_, said) = opened(&top, &at);
    assert!(said.len() == 1 && said[0].ends_with("as rack did not make it: notes.txt"), "{said:?}");
    assert_eq!(all(&top.join(".rack")), ["notes.txt"]);
    assert_eq!(opened(&top, &at).1, [""; 0]);
    remove_tree(&at).unwrap();
}

#[test]
fn nothing_behind_a_link_is_touched() {
    let (at, top) = project("links");
    put(&at, &[("home/out/theirs", "x"), ("home/project.lock", ""), ("home/BUILD.bazel.hand-edited-00", "x")]);
    let before = all(&at.join("home"));
    symlink(at.join("home"), top.join(".rack")).unwrap();
    let (done, said) = opened(&top, &at);
    done.unwrap();
    assert!(said.len() == 1 && said[0].contains("is a link"), "{said:?}");
    assert_eq!(opened(&top, &at).1, [""; 0], "it is said at every command");
    fs::remove_file(top.join(".rack")).unwrap();
    // The parts of a `.rack/` can be links as well.
    fs::create_dir(top.join(".rack")).unwrap();
    for name in ["out", "reports", "txn", "editor", "check"] {
        symlink(at.join("home"), top.join(".rack").join(name)).unwrap();
    }
    let (replaced, _) = opened(&top, &at);
    assert!(!replaced.unwrap().exists() && !top.join(".rack").exists());
    assert_eq!(all(&at.join("home")), before);
    remove_tree(&at).unwrap();
}

#[test]
fn an_earlier_rack_or_editor_that_works_there_is_not_disturbed() {
    let (at, top) = project("busy");
    put(&top, &[(".rack/project.lock", ""), (".rack/out/demo", "a program"), (".rack/editor/12/held.lock", "")]);
    let held = acquire(&top.join(".rack/project.lock"), None).unwrap();
    assert_eq!(opened(&top, &at).0.unwrap_err().code, Code::Locked);
    assert!(top.join(".rack/out/demo").exists());
    held.release().unwrap();
    let editor = acquire(&top.join(".rack/editor/12/held.lock"), None).unwrap();
    let (done, said) = opened(&top, &at);
    done.unwrap();
    assert!(said.len() == 1 && said[0].contains("an editor still uses"), "{said:?}");
    assert_eq!(all(&top.join(".rack")), ["editor/12/held.lock", "project.lock"]);
    editor.release().unwrap();
    opened(&top, &at).0.unwrap();
    assert!(!top.join(".rack").exists());
    remove_tree(&at).unwrap();
}

#[test]
fn a_project_that_nobody_may_write_to_is_used_with_a_warning() {
    let (at, top) = project("read-only");
    put(&top, &[(".rack/out/demo", "a program")]);
    let mode = |mode: u32| [".rack/out", ".rack", ""].iter().for_each(|d| fs::set_permissions(top.join(d), fs::Permissions::from_mode(mode)).unwrap());
    mode(0o555);
    let (done, said) = opened(&top, &at);
    // SAFETY: geteuid has no preconditions and cannot fail.
    if unsafe { libc::geteuid() } != 0 {
        assert!(said.len() == 1 && said[0].contains("cannot be removed") && said[0].contains("rack reads nothing there"), "{said:?}");
        assert_eq!(opened(&top, &at).1, [""; 0], "it is said at every command");
        mode(0o755);
    }
    done.unwrap();
    remove_tree(&at).unwrap();
}

// Root built the project once, with an earlier rack: its owner is told whose the folder is and what to do, and goes on.
// Another user's closed folder is here root's own /root, bound over the project's in namespaces of the test's own.
#[cfg(target_os = "linux")]
#[test]
fn a_folder_of_another_users_is_said_to_be_theirs() {
    const INSIDE: &str = "RACK_TEST_BESIDE_ROOT";
    if std::env::var_os(INSIDE).is_none() {
        let run = |c: &str| std::process::Command::new("unshare").args(["--user", "--map-root-user", "--mount", "sh", "-c", c]).arg(std::env::current_exe().unwrap()).output();
        // SAFETY: getuid has no preconditions and cannot fail.
        if unsafe { libc::getuid() } == 0 || !run("true").is_ok_and(|o| o.status.success()) {
            println!("skipped: this needs a user other than root, and a mount namespace of the test's own");
            return;
        }
        let out = run(&format!("{INSIDE}=1 exec \"$0\" --exact old::old_test::a_folder_of_another_users_is_said_to_be_theirs --nocapture")).unwrap();
        let said = String::from_utf8_lossy(&out.stdout);
        assert!(out.status.success() && said.contains("1 passed"), "{said}{}", String::from_utf8_lossy(&out.stderr));
        return;
    }
    let (at, top) = project("theirs");
    let old = top.join(".rack");
    fs::create_dir(&old).unwrap();
    let mount = |args: &[&str]| assert!(std::process::Command::new(args[0]).args(&args[1..]).arg(&old).status().unwrap().success(), "{args:?}");
    mount(&["mount", "--rbind", "/root"]);
    let owner = user_name(fs::metadata(&old).unwrap().uid());
    let (done, said) = opened(&top, &at);
    mount(&["umount", "-l"]);
    done.unwrap();
    assert!(said.len() == 1 && said[0].contains(old.to_str().unwrap()) && said[0].ends_with(&format!("It belongs to {owner}: with sudo, remove it or give it back to the project's owner")), "{said:?}");
    remove_tree(&at).unwrap();
}
