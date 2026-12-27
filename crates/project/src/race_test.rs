//! rack's tests of the transaction primitives.

use std::fs;
use std::io::Write;
use std::os::unix::fs::{PermissionsExt, symlink};
use std::path::Path;
use std::process::Command;
use std::time::Duration;

use super::*;

pub(crate) fn temp_dir(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("rack-project-{name}-{}-{}", std::process::id(), random_suffix()));
    fs::create_dir_all(&dir).unwrap();
    dir
}

/// How the tests wait for another operation.
pub(crate) fn wait(limit: Duration) -> Wait<'static> {
    static NOBODY: std::sync::OnceLock<Progress> = std::sync::OnceLock::new();
    Wait { limit, progress: NOBODY.get_or_init(Progress::default), stop: &|| false }
}

/// Opens a project that has its state in its own folder, so that a copy of the folder is a copy of both.
pub(crate) fn open(dir: &Path) -> Result<Project> {
    Project::open_within(dir, wait(Duration::from_secs(1)))
}

/// Homes in the folder of a test.
pub(crate) fn homes(dir: &Path) -> Homes {
    Homes { projects: dir.join("cache/projects"), replaced: dir.join("data/replaced") }
}

fn journal(dir: &Path, line: &str) {
    let mut f = OpenOptions::new().append(true).create(true).mode(0o600).open(dir.join("journal")).unwrap_or_else(|_| std::process::exit(6));
    writeln!(f, "{line}").unwrap_or_else(|_| std::process::exit(6));
}

/// One process's transactions when the test binary is started by
/// two_processes_serialize_transactions: each reads a counter, writes it back one higher, and
/// journals its entry and exit, under the transaction lock.
#[test]
fn helper_process() {
    if std::env::var("RACK_TEST_HELPER").as_deref() != Ok("counter") {
        return; // run by two_processes_serialize_transactions
    }
    let dir = PathBuf::from(std::env::var("RACK_TEST_DIR").unwrap());
    let rounds: usize = std::env::var("RACK_TEST_ROUNDS").unwrap().parse().unwrap();
    let pid = std::process::id();
    for _ in 0..rounds {
        let l = acquire(&dir.join("state.lock"), Some(Duration::from_secs(60))).unwrap_or_else(|e| {
            eprintln!("{e}");
            std::process::exit(2)
        });
        journal(&dir, &format!("enter {pid}"));
        let n: u64 = match fs::read_to_string(dir.join("counter")) {
            Ok(s) => s.parse().unwrap(),
            Err(e) if e.kind() == io::ErrorKind::NotFound => 0,
            Err(_) => std::process::exit(3),
        };
        std::thread::sleep(Duration::from_millis(2)); // widen the window a lost update needs
        if write_file_atomic(&dir.join("counter"), (n + 1).to_string().as_bytes(), 0o600).is_err() {
            std::process::exit(4);
        }
        journal(&dir, &format!("leave {pid}"));
        if l.release().is_err() {
            std::process::exit(5);
        }
    }
    std::process::exit(0);
}

// T05: two racing processes leave consistent state. Every increment lands, and no transaction
// ever overlaps another.
#[test]
fn two_processes_serialize_transactions() {
    let dir = temp_dir("race");
    const ROUNDS: usize = 20;
    let exe = std::env::current_exe().unwrap();
    let mut procs: Vec<_> = (0..2)
        .map(|_| {
            Command::new(&exe)
                .args(["--exact", "race_test::helper_process", "--nocapture", "--test-threads=1"])
                .env("RACK_TEST_HELPER", "counter")
                .env("RACK_TEST_DIR", &dir)
                .env("RACK_TEST_ROUNDS", ROUNDS.to_string())
                .spawn()
                .unwrap()
        })
        .collect();
    for p in &mut procs {
        let status = p.wait().unwrap();
        assert!(status.success(), "helper {}: {status}", p.id());
    }
    assert_eq!(fs::read_to_string(dir.join("counter")).unwrap(), (2 * ROUNDS).to_string(), "an update was lost");
    let journal = fs::read_to_string(dir.join("journal")).unwrap();
    let mut holder: Option<&str> = None;
    let mut lines = 0;
    for line in journal.lines() {
        lines += 1;
        let (what, pid) = line.split_once(' ').unwrap();
        match (what, holder) {
            ("enter", None) => holder = Some(pid),
            ("leave", Some(h)) if h == pid => holder = None,
            _ => panic!("line {lines} {line:?}: transactions overlapped (holder {holder:?})"),
        }
    }
    assert_eq!(lines, 4 * ROUNDS);
    fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn acquire_times_out_with_locked() {
    let dir = temp_dir("timeout");
    let path = dir.join("x.lock");
    let held = acquire(&path, None).unwrap();
    // flock locks belong to an open file, so a second open in this process contends exactly as
    // another process would.
    let second = acquire(&path, Some(Duration::from_millis(100)));
    match second {
        Err(e) => {
            assert_eq!(e.code, Code::Locked);
            assert!(e.to_string().contains("another rack operation"), "{e}");
        }
        Ok(_) => panic!("second acquire succeeded"),
    }
    let shared = acquire_shared(&path, Some(Duration::from_millis(100)));
    assert!(matches!(shared, Err(ref e) if e.code == Code::Locked), "a shared lock beside an exclusive one: {shared:?}");
    held.release().unwrap();
    let a = acquire_shared(&path, Some(Duration::from_millis(100))).unwrap();
    let b = acquire_shared(&path, Some(Duration::from_millis(100))).expect("two shared holders at once");
    assert!(acquire(&path, Some(Duration::from_millis(100))).is_err(), "an exclusive lock beside shared ones");
    drop(a);
    drop(b);
    acquire(&path, Some(Duration::from_millis(100))).expect("dropped locks are released");
    fs::remove_dir_all(&dir).unwrap();
}

// Whoever waited for a lock whose file is removed with what it guards does not end up with a file that nobody else sees.
#[test]
fn a_lock_that_is_removed_leaves_one_holder_among_those_that_wait() {
    let dir = temp_dir("removed-lock");
    let path = dir.join("state.lock");
    let first = acquire(&path, None).unwrap();
    std::thread::scope(|s| {
        let waits = s.spawn(|| acquire(&path, Some(Duration::from_secs(10))).unwrap());
        // It has opened the file by then, and waits for it.
        std::thread::sleep(Duration::from_millis(200));
        first.remove().unwrap();
        let second = waits.join().unwrap();
        assert_eq!(acquire(&path, Some(Duration::ZERO)).unwrap_err().code, Code::Locked, "two hold the lock");
        second.release().unwrap();
        acquire(&path, Some(Duration::ZERO)).unwrap();
    });
    remove_tree(&dir).unwrap();
}

#[test]
fn ensure_private_dir_refuses_unsafe_directories() {
    let base = temp_dir("private");
    let state = base.join("state");
    ensure_private_dir(&state).unwrap();
    assert_eq!(fs::metadata(&state).unwrap().permissions().mode() & 0o777, 0o700);
    let open = base.join("open");
    fs::create_dir(&open).unwrap();
    fs::set_permissions(&open, fs::Permissions::from_mode(0o777)).unwrap();
    assert!(ensure_private_dir(&open).is_err(), "a world-writable directory was accepted");
    let link = base.join("link");
    symlink(&state, &link).unwrap();
    assert!(ensure_private_dir(&link).is_err(), "a symbolic link was accepted");
    assert!(ensure_private_dir(Path::new("relative/dir")).is_err(), "a relative path was accepted");
    fs::remove_dir_all(&base).unwrap();
}

#[test]
fn write_file_atomic_replaces_with_the_mode_asked() {
    let dir = temp_dir("atomic");
    let path = dir.join("state.json");
    write_file_atomic(&path, b"old", 0o600).unwrap();
    write_file_atomic(&path, b"new", 0o644).unwrap();
    assert_eq!(fs::read(&path).unwrap(), b"new");
    assert_eq!(fs::metadata(&path).unwrap().permissions().mode() & 0o777, 0o644);
    let names: Vec<_> = fs::read_dir(&dir).unwrap().map(|e| e.unwrap().file_name()).collect();
    assert_eq!(names, ["state.json"], "a temporary file was left");
    fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn clean_temp_removes_only_temporaries() {
    let dir = temp_dir("clean");
    fs::write(dir.join(format!("{TEMP_PREFIX}partial")), "x").unwrap();
    fs::create_dir(dir.join(format!("{TEMP_PREFIX}toolchain-1"))).unwrap();
    fs::write(dir.join("kept"), "y").unwrap();
    clean_temp(&dir).unwrap();
    let names: Vec<_> = fs::read_dir(&dir).unwrap().map(|e| e.unwrap().file_name()).collect();
    assert_eq!(names, ["kept"]);
    fs::remove_dir_all(&dir).unwrap();
}

// An install interrupted after its staged tree was made read-only leaves a tree only root
// could remove as it is; a user's next install must still clean it, without changing what a
// link in it points to.
#[test]
fn clean_temp_removes_read_only_trees() {
    let dir = temp_dir("readonly");
    let elsewhere = temp_dir("outside");
    let outside = elsewhere.join("outside");
    fs::create_dir(&outside).unwrap();
    fs::set_permissions(&outside, fs::Permissions::from_mode(0o500)).unwrap();
    let stage = dir.join(format!("{TEMP_PREFIX}0.1.0"));
    fs::create_dir_all(stage.join("bin/deeper")).unwrap();
    fs::write(stage.join("bin/deeper/bazel"), "partial").unwrap();
    fs::set_permissions(stage.join("bin/deeper/bazel"), fs::Permissions::from_mode(0o400)).unwrap();
    symlink(&outside, stage.join("bin/link")).unwrap();
    for d in [stage.join("bin/deeper"), stage.join("bin"), stage.clone()] {
        fs::set_permissions(&d, fs::Permissions::from_mode(0o500)).unwrap();
    }
    clean_temp(&dir).unwrap();
    assert!(fs::symlink_metadata(&stage).is_err(), "the read-only tree is still there");
    assert_eq!(fs::metadata(&outside).unwrap().permissions().mode() & 0o777, 0o500, "the link's target changed");
    fs::set_permissions(&outside, fs::Permissions::from_mode(0o700)).unwrap();
    fs::remove_dir_all(&dir).unwrap();
    fs::remove_dir_all(&elsewhere).unwrap();
}

// A program that another thread is starting holds every open file of rack's until it becomes that program. A
// lock that is dropped meanwhile is free at once all the same.
#[test]
fn a_dropped_lock_is_free_while_a_program_starts() {
    let dir = temp_dir("dropped-lock");
    let path = dir.join("l.lock");
    for shared in [false, true] {
        let lock = if shared { acquire_shared(&path, Some(Duration::ZERO)) } else { acquire(&path, Some(Duration::ZERO)) }.unwrap();
        // The same open file, as a child has it between fork and exec.
        let child = lock.file.try_clone().unwrap();
        drop(lock);
        acquire(&path, Some(Duration::ZERO)).unwrap_or_else(|e| panic!("shared {shared}: {e}")).release().unwrap();
        drop(child);
    }
    remove_tree(&dir).unwrap();
}
