//! rack's tests of the move of an older rack's cache.

use std::ffi::OsString;
use std::fs::{self, File};
use std::os::unix::fs::{MetadataExt, PermissionsExt, symlink};
use std::path::Path;
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime};

use rack_failure::Code;
use rack_progress::{Event, Listener, Progress};
use rack_project::Wait;
use rack_registrytest::Home;

use crate::Dirs;
use crate::moved::PARTS;

const LONG: Duration = Duration::from_secs(20);
const DAY: Duration = Duration::from_secs(24 * 60 * 60);

/// Keeps the notes, and what is waited for.
struct Heard(Arc<Mutex<Vec<String>>>);

impl Listener for Heard {
    fn hear(&self, event: Event) {
        match event {
            Event::Note(text) => self.0.lock().unwrap().push(text),
            Event::Waiting { what } => self.0.lock().unwrap().push(format!("waiting for {what}")),
            _ => {}
        }
    }
}

struct Place {
    home: Home,
    dirs: Dirs,
    said: Arc<Mutex<Vec<String>>>,
    progress: Progress,
}

impl Place {
    fn new(name: &str, variables: &[(&str, &str)]) -> Place {
        let home = Home::new(name);
        let dirs = Dirs::from_env(|k| match variables.iter().find(|(v, _)| *v == k) {
            Some((_, folder)) => Some(home.path().join(folder).into()),
            None => (k == "HOME").then(|| OsString::from(home.path())),
        });
        let said = Arc::new(Mutex::new(vec![]));
        let progress = Progress::to(Heard(said.clone()));
        Place { dirs: dirs.unwrap(), home, said, progress }
    }

    fn settle(&self, limit: Duration) -> rack_failure::Result<()> {
        self.dirs.settle_cache(Wait { limit, progress: &self.progress, stop: &|| false })
    }

    fn said(&self) -> Vec<String> {
        std::mem::take(&mut self.said.lock().unwrap())
    }
}

fn write(path: &Path, text: &str) {
    rack_project::ensure_private_dir(path.parent().unwrap()).unwrap();
    fs::write(path, text).unwrap();
}

/// What a rack leaves in its cache.
fn fill(cache: &Path, sequence: &str) {
    write(&cache.join("trust-state.json"), sequence);
    write(&cache.join("trust.lock"), "");
    write(&cache.join("cas/sha256/0"), "archive");
    write(&cache.join("cas/locks/0.use"), "");
}

fn read(path: impl AsRef<Path>) -> String {
    fs::read_to_string(path).unwrap()
}

/// Makes all under `path` as old as this.
fn age(path: &Path, by: Duration) {
    if path.is_dir() {
        fs::read_dir(path).unwrap().for_each(|e| age(&e.unwrap().path(), by));
    }
    File::open(path).unwrap().set_modified(SystemTime::now() - by).unwrap();
}

#[test]
fn an_older_racks_cache_is_moved_whole_and_once() {
    let p = Place::new("moved", &[]);
    let (old, new) = (p.dirs.old_cache(), p.dirs.cache.clone());
    assert!(old.ends_with(".cache/rattlerack") && new.ends_with(".cache/rack"));
    p.settle(LONG).unwrap();
    assert!(!new.exists() && p.said().is_empty(), "nothing is made or said where there is no old cache");

    fill(&old, "7");
    let folder = fs::metadata(&old).unwrap().ino();
    assert!(p.dirs.cache_to_move());
    p.settle(LONG).unwrap();
    assert!(!old.exists() && fs::metadata(&new).unwrap().ino() == folder, "it is not the same folder at its new place");
    assert_eq!((read(new.join("trust-state.json")), read(new.join("cas/sha256/0"))), ("7".into(), "archive".into()));
    assert_eq!(p.said(), [format!("moved rack's cache from {} to {}", old.display(), new.display())]);
    p.settle(LONG).unwrap();
    assert!(!p.dirs.cache_to_move() && p.said().is_empty());
}

// The gate, and the locks that rack run, a check and a build hold after they have let go of it.
#[test]
fn nothing_is_moved_from_under_a_command_of_an_older_rack() {
    for lock in ["trust.lock", "cas/locks/0.use", "cas/locks/x.view", "prepared/0.lock", "proofs/use.lock", "builds/change.lock"] {
        let p = Place::new("moved-held", &[]);
        let old = p.dirs.old_cache();
        fill(&old, "7");
        write(&old.join(lock), "");
        let used = rack_project::acquire_shared(&old.join(lock), None).unwrap();
        let err = p.settle(Duration::from_millis(50)).unwrap_err();
        assert!(err.code == Code::Locked && err.to_string().contains("a command of an older rack uses"), "{lock}: {err}");
        assert!(old.join("cas/sha256/0").exists() && !p.dirs.cache.exists(), "{lock}: moved while it was held");
        assert_eq!(p.said(), [format!("waiting for another rack, which holds {}", old.join(lock).display())]);

        std::thread::scope(|s| {
            let moving = s.spawn(|| p.settle(LONG));
            std::thread::sleep(Duration::from_millis(100));
            assert!(old.exists(), "{lock}: moved while it was held");
            used.release().unwrap();
            moving.join().unwrap().unwrap();
        });
        assert!(!old.exists() && p.dirs.cache.join("cas/sha256/0").exists(), "{lock}: not moved once it was free");
    }
}

#[test]
fn commands_at_once_move_it_once() {
    let p = Place::new("moved-at-once", &[]);
    fill(&p.dirs.old_cache(), "7");
    std::thread::scope(|s| {
        for _ in 0..8 {
            s.spawn(|| p.settle(LONG).unwrap());
        }
    });
    assert_eq!(p.said().iter().filter(|s| s.starts_with("moved ")).count(), 1);
    assert!(!p.dirs.old_cache().exists() && read(p.dirs.cache.join("trust-state.json")) == "7");
}

// An older rack that is still installed makes its cache again. It keeps it while it uses it, and this rack keeps its own.
#[test]
fn a_cache_that_an_older_rack_made_again_goes_when_it_is_unused() {
    let p = Place::new("moved-again", &[]);
    let (old, new) = (p.dirs.old_cache(), &p.dirs.cache);
    fill(new, "9");
    fill(&old, "7");
    age(&old, 8 * DAY);
    // One file that changed is a use of it.
    File::open(old.join("trust-state.json")).unwrap().set_modified(SystemTime::now() - 6 * DAY).unwrap();
    p.settle(LONG).unwrap();
    assert!(old.join("cas/sha256/0").exists() && p.said().is_empty());

    age(&old, 8 * DAY);
    let used = rack_project::acquire_shared(&old.join("cas/locks/0.use"), None).unwrap();
    p.settle(LONG).unwrap();
    assert!(old.exists() && p.said().is_empty() && p.dirs.remove_old_cache().unwrap().is_none(), "removed while a command uses it");
    used.release().unwrap();
    age(&old, 8 * DAY);
    p.settle(LONG).unwrap();
    assert!(!old.exists() && read(new.join("trust-state.json")) == "9");
    let said = p.said();
    assert!(said.len() == 1 && said[0].starts_with(&format!("removed {}, the cache of an older rack", old.display())), "{said:?}");

    // rack cache prune does not wait for the 7 days.
    fill(&old, "7");
    assert_eq!(p.dirs.remove_old_cache().unwrap(), Some(8));
    assert!(!old.exists() && new.join("cas/sha256/0").exists());
}

#[test]
fn a_folder_that_is_not_racks_is_named_and_left() {
    let p = Place::new("moved-foreign", &[]);
    fill(&p.dirs.old_cache(), "7");
    fs::create_dir_all(&p.dirs.cache).unwrap();
    // An empty folder is in nobody's way.
    let theirs = p.dirs.cache.join("servers");
    fs::write(&theirs, "theirs").unwrap();
    let err = p.settle(LONG).unwrap_err();
    assert!(err.code == Code::Io && err.to_string().contains("what is there is not rack's"), "{err}");
    assert!(read(&theirs) == "theirs" && p.dirs.old_cache().join("cas/sha256/0").exists());
    fs::remove_file(&theirs).unwrap();
    p.settle(LONG).unwrap();
    assert!(p.dirs.cache.join("cas/sha256/0").exists() && !p.dirs.old_cache().exists());
}

// rack takes no state folder behind a link, so such a one never was its cache.
#[test]
fn a_link_is_left_as_it_is() {
    let p = Place::new("moved-link", &[]);
    let (old, disk) = (p.dirs.old_cache(), p.home.path().join("disk"));
    fill(&disk, "7");
    fs::create_dir_all(old.parent().unwrap()).unwrap();
    symlink(&disk, &old).unwrap();
    p.settle(LONG).unwrap();
    assert!(fs::symlink_metadata(&old).unwrap().is_symlink() && disk.join("cas/sha256/0").exists() && !p.dirs.cache.exists() && p.said().is_empty());
}

#[test]
fn a_cache_that_cannot_be_moved_is_an_error_that_says_what_to_do() {
    let p = Place::new("moved-stuck", &[]);
    let old = p.dirs.old_cache();
    fill(&old, "7");
    let above = old.parent().unwrap();
    fs::set_permissions(above, fs::Permissions::from_mode(0o500)).unwrap();
    let moved = p.settle(LONG);
    fs::set_permissions(above, fs::Permissions::from_mode(0o700)).unwrap();
    // Root is held back by no mode.
    if fs::metadata(&old).is_ok_and(|m| m.uid() != 0) {
        let err = moved.unwrap_err();
        assert!(err.code == Code::Io && err.to_string().contains("move it there yourself"), "{err}");
        assert!(old.join("cas/sha256/0").exists() && !p.dirs.cache.exists());
    }
}

// With one folder for data and cache, only what is the cache's is moved, and a move that was cut short goes on.
#[test]
fn a_folder_that_holds_racks_data_too_keeps_it() {
    let p = Place::new("moved-shared", &[("XDG_DATA_HOME", "all"), ("XDG_CACHE_HOME", "all")]);
    let (old, new) = (p.dirs.old_cache(), &p.dirs.cache);
    assert_eq!(old, p.dirs.data);
    fill(&old, "7");
    write(&old.join("toolchains/0.1.0/bin/rattle"), "toolchain");
    write(&new.join("catalog/7.json"), "catalog");
    p.settle(LONG).unwrap();
    assert_eq!((read(new.join("trust-state.json")), read(new.join("cas/sha256/0")), read(new.join("catalog/7.json"))), ("7".into(), "archive".into(), "catalog".into()));
    assert!(read(old.join("toolchains/0.1.0/bin/rattle")) == "toolchain" && PARTS.iter().all(|name| !old.join(name).exists()));
    p.said();
    p.settle(LONG).unwrap();
    assert!(p.said().is_empty() && !p.dirs.cache_to_move());
}
