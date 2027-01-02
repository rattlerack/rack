//! rack's tests of clearing the homes of projects.

use std::os::unix::fs::PermissionsExt;

use super::*;
use crate::race_test::{homes, temp_dir, wait};
use crate::{GRACE, LOCK_FILE};

const SECOND: Duration = Duration::from_secs(1);

/// A project with a home that has something in it.
fn project(at: &Path, name: &str) -> (PathBuf, Home) {
    let top = at.join(name);
    fs::create_dir_all(&top).unwrap();
    fs::write(top.join(MANIFEST_FILE), "m").unwrap();
    let p = Project::open(&top, &homes(at), wait(SECOND)).unwrap();
    let home = p.home().clone();
    put(&home.at("out/app"), "built");
    p.close().unwrap();
    (top, home)
}

fn put(file: &Path, text: &str) {
    fs::create_dir_all(file.parent().unwrap()).unwrap();
    fs::write(file, text).unwrap();
}

fn kept(at: &Path, home: &Home) -> Kept {
    homes(at).all().unwrap().into_iter().find(|k| k.home.dir == home.dir).unwrap()
}

fn clear(at: &Path, home: &Home, asker: Asker, later: u64) -> Cleared {
    kept(at, home).clear(asker, Time::now().add(later as i64)).unwrap()
}

/// Leaves in a home the change that a rack was cut off in: the lock from `before` to "new lock".
fn cut_off(home: &Home, before: &str) {
    let digest = |text: &str| crate::sha256(text.as_bytes());
    put(&home.at("txn/journal.json"), &format!("[{{\"after\":\"{}\",\"before\":\"{}\",\"name\":\"{LOCK_FILE}\"}}]", digest("new lock"), digest(before)));
    put(&home.at("txn").join(LOCK_FILE), "new lock");
}

fn went(c: &Cleared) -> bool {
    matches!(c, Cleared::Gone { change: None, editor: None, .. })
}

#[test]
fn a_project_that_is_gone_is_cleared_when_asked_or_after_seven_days() {
    let at = temp_dir("clear-gone").canonicalize().unwrap();
    let ((there, there_home), (gone, home), (_, asked)) = (project(&at, "there"), project(&at, "gone"), project(&at, "asked"));
    put(&home.replaced.join("copy"), "mine");
    fs::remove_dir_all(&gone).unwrap();
    // Its folder may still be there, with no project in it.
    fs::remove_file(at.join("asked").join(MANIFEST_FILE)).unwrap();
    assert_eq!(clear(&at, &home, Asker::Tidy, GRACE - 60), Cleared::Left(StaysWhy::Recent));
    assert!(home.at("out/app").exists());
    assert!(matches!(clear(&at, &home, Asker::Tidy, GRACE + 60), Cleared::Gone { bytes, .. } if bytes > 5));
    assert!(went(&clear(&at, &asked, Asker::Prune, 0)));
    for asker in [Asker::Tidy, Asker::Prune] {
        assert_eq!(clear(&at, &there_home, asker, 10 * GRACE), Cleared::Left(StaysWhy::There), "{asker:?}");
    }
    // Nothing of the two is left, their locks neither, and the copies of edited files are.
    let mut left: Vec<_> = fs::read_dir(homes(&at).projects).unwrap().map(|e| e.unwrap().path()).collect();
    left.sort();
    assert_eq!(left, [there_home.dir.clone(), there_home.lock.clone()]);
    assert_eq!(fs::read_to_string(home.replaced.join("copy")).unwrap(), "mine");
    // Named, one goes whose project is there, and the project is as it was and works on.
    assert!(went(&clear(&at, &there_home, Asker::Named, 0)));
    assert_eq!(fs::read_dir(&there).unwrap().count(), 1);
    Project::open(&there, &homes(&at), wait(SECOND)).unwrap().close().unwrap();
    remove_tree(&at).unwrap();
}

#[test]
fn a_home_of_nobody_known_is_cleared_only_by_name() {
    let at = temp_dir("clear-unknown").canonicalize().unwrap();
    let ((_, damaged), (_, another)) = (project(&at, "damaged"), project(&at, "another"));
    fs::write(damaged.at(PROJECT_NAME), "{").unwrap();
    fs::write(another.at(PROJECT_NAME), "{\"path\":\"/nowhere\"}").unwrap();
    for home in [&damaged, &another] {
        assert_eq!(kept(&at, home).project, None);
        assert_eq!(clear(&at, home, Asker::Prune, 10 * GRACE), Cleared::Left(StaysWhy::Unknown));
        assert!(went(&clear(&at, home, Asker::Named, 0)));
    }
    remove_tree(&at).unwrap();
}

#[test]
fn what_a_command_uses_is_not_cleared_and_not_waited_for() {
    let at = temp_dir("clear-used").canonicalize().unwrap();
    let (top, home) = project(&at, "app");
    let p = Project::open(&top, &homes(&at), wait(SECOND)).unwrap();
    assert!(kept(&at, &home).is_held().unwrap());
    assert_eq!(clear(&at, &home, Asker::Named, 0), Cleared::Left(StaysWhy::InUse));
    assert!(home.at("out/app").exists());
    p.close().unwrap();
    assert!(!kept(&at, &home).is_held().unwrap());
    remove_tree(&at).unwrap();
}

// What was made with a toolchain goes from every home but one that a command is using, and nothing else of them does. Asked again, it goes there too.
#[test]
fn what_was_made_with_a_toolchain_is_cleared_from_every_home() {
    let at = temp_dir("clear-with").canonicalize().unwrap();
    let [(_, one), (used, held), (_, without)] = ["one", "held", "without"].map(|name| project(&at, name));
    for home in [&one, &held] {
        put(&home.at("with/0.2.0/out/app"), "built with 0.2.0");
        put(&home.at("with/0.3.0/out/app"), "built with 0.3.0");
    }
    let p = Project::open(&used, &homes(&at), wait(SECOND)).unwrap();
    let left = held.at("with/0.2.0");
    assert_eq!(homes(&at).clear_with("0.2.0").unwrap(), ClearedWith { bytes: 16, held: vec![(Some(used.clone()), left.clone())] });
    assert!(!one.at("with/0.2.0").exists() && left.exists());
    p.close().unwrap();
    assert_eq!(homes(&at).clear_with("0.2.0").unwrap(), ClearedWith { bytes: 16, held: vec![] });
    assert_eq!(homes(&at).clear_with("0.2.0").unwrap(), ClearedWith::default());
    assert!(!left.exists() && [&one, &held].iter().all(|h| h.at("with/0.3.0/out/app").exists()) && [&one, &held, &without].iter().all(|h| h.at("out/app").exists()));
    remove_tree(&at).unwrap();
}

// A lock's file goes with the home. Who waited for it then takes the new one, and never two at once.
#[test]
fn a_command_that_waits_while_a_home_is_cleared_has_the_project_alone() {
    let at = temp_dir("clear-race").canonicalize().unwrap();
    let (top, home) = project(&at, "app");
    let inside = std::sync::atomic::AtomicUsize::new(0);
    std::thread::scope(|s| {
        for _ in 0..4 {
            s.spawn(|| {
                for _ in 0..60 {
                    let p = Project::open(&top, &homes(&at), wait(Duration::from_secs(30))).unwrap();
                    assert_eq!(inside.fetch_add(1, std::sync::atomic::Ordering::SeqCst), 0, "two have the project");
                    assert!(p.home().at(PROJECT_NAME).exists(), "the home was cleared under a command");
                    inside.fetch_sub(1, std::sync::atomic::Ordering::SeqCst);
                    p.close().unwrap();
                }
            });
        }
        s.spawn(|| {
            for _ in 0..200 {
                if let Some(k) = homes(&at).find(&top).unwrap() {
                    k.clear(Asker::Named, Time::now()).unwrap();
                }
            }
        });
    });
    clear(&at, &project(&at, "app").1, Asker::Named, 0);
    assert!(!home.dir.exists() && !home.lock.exists());
    remove_tree(&at).unwrap();
}

#[test]
fn a_change_that_was_cut_off_is_finished_first() {
    let at = temp_dir("clear-finish").canonicalize().unwrap();
    let (top, home) = project(&at, "app");
    fs::write(top.join(LOCK_FILE), "old lock").unwrap();
    cut_off(&home, "old lock");
    let Cleared::Gone { finished, change: None, editor: None, .. } = clear(&at, &home, Asker::Named, 0) else { panic!() };
    assert_eq!((finished, fs::read_to_string(top.join(LOCK_FILE)).unwrap().as_str()), (vec![LOCK_FILE.to_string()], "new lock"));
    assert!(!home.dir.exists());
    remove_tree(&at).unwrap();
}

#[test]
fn a_change_that_cannot_be_finished_stays_and_is_named() {
    let at = temp_dir("clear-change").canonicalize().unwrap();
    for (what, says) in [("edited", "which was edited since"), ("gone", "its project is gone"), ("closed", "cannot write to")] {
        let (top, home) = project(&at, what);
        fs::write(top.join(LOCK_FILE), if what == "edited" { "mine" } else { "old lock" }).unwrap();
        cut_off(&home, "old lock");
        match what {
            "gone" => fs::remove_file(top.join(MANIFEST_FILE)).unwrap(),
            "closed" => fs::set_permissions(&top, fs::Permissions::from_mode(0o555)).unwrap(),
            _ => {}
        }
        // SAFETY: geteuid has no preconditions and cannot fail.
        if what == "closed" && unsafe { libc::geteuid() } == 0 {
            continue;
        }
        let Cleared::Gone { finished, change: Some(change), .. } = clear(&at, &home, Asker::Named, 0) else { panic!("{what}") };
        assert!(finished.is_empty() && change.at == home.at("txn") && change.files == [LOCK_FILE] && change.why.contains(says), "{what}: {change:?}");
        assert!(!home.at("out").exists() && fs::read_to_string(home.at("txn").join(LOCK_FILE)).unwrap() == "new lock", "{what}");
        assert_ne!(fs::read_to_string(top.join(LOCK_FILE)).unwrap(), "new lock", "{what}");
        // The home still says whose it is. Cleared again, nothing goes, and the change is named again.
        assert_eq!(kept(&at, &home).project.as_ref(), Some(&top), "{what}");
        assert_eq!(clear(&at, &home, Asker::Named, 0), Cleared::Gone { bytes: 0, finished: vec![], change: Some(change), editor: None }, "{what}");
        fs::set_permissions(&top, fs::Permissions::from_mode(0o755)).unwrap();
    }
    remove_tree(&at).unwrap();
}

#[test]
fn what_an_editor_has_open_stays_until_it_is_closed() {
    let at = temp_dir("clear-editor").canonicalize().unwrap();
    let (_, home) = project(&at, "app");
    let (editor, open) = home.open_editor().unwrap();
    // Another of the same project has them open as well.
    let (_, other) = home.open_editor().unwrap();
    put(&editor.join("cans/base/src/lib.rt"), "can");
    other.release().unwrap();
    let Cleared::Gone { change: None, editor: Some(left), .. } = clear(&at, &home, Asker::Named, 0) else { panic!() };
    assert!(left == editor && editor.join("cans/base/src/lib.rt").exists() && !home.at("out").exists());
    open.release().unwrap();
    // That of a server of AnTT counts by itself.
    put(&editor.join("7").join(crate::home::HELD), "");
    let server = acquire(&editor.join("7").join(crate::home::HELD), None).unwrap();
    assert_eq!(clear(&at, &home, Asker::Named, 0), Cleared::Gone { bytes: 0, finished: vec![], change: None, editor: Some(editor.clone()) });
    server.release().unwrap();
    assert!(went(&clear(&at, &home, Asker::Named, 0)));
    // It is made anew for the next one.
    drop(home.open_editor().unwrap());
    remove_tree(&at).unwrap();
}

#[test]
fn quick_checks_give_way_by_when_they_were_last_used() {
    let at = temp_dir("clear-checks").canonicalize().unwrap();
    let [(_, old), (_, workspace), (used, held)] = ["old", "workspace", "held"].map(|name| project(&at, name));
    // One project alone, two members, and one that a command is using: 1000 bytes each.
    let part = |home: &Home, dir: &str, age: u64| {
        let dir = home.at("check").join(dir);
        put(&dir.join("cache/record.json"), &"x".repeat(400));
        put(&dir.join("project/record.json"), &"x".repeat(600));
        fs::File::open(&dir).unwrap().set_modified(SystemTime::now() - Duration::from_secs(age)).unwrap();
        dir
    };
    let folders = [part(&old, "", 300), part(&workspace, "one", 100), part(&workspace, "two", 200), part(&held, "", 900)];
    let there = || folders.each_ref().map(|d| d.exists());
    let p = Project::open(&used, &homes(&at), wait(SECOND)).unwrap();
    let trim = |budget: u64| {
        homes(&at).trim_checks(|total| {
            assert!(total <= 4000);
            Ok(budget)
        }).unwrap()
    };
    assert!(trim(4000).is_empty());
    assert_eq!((trim(3999), there()), (vec![(folders[0].clone(), 1000)], [false, true, true, true]));
    // What is in use counts, and stays whatever it takes.
    assert_eq!((trim(2500), there()), (vec![(folders[2].clone(), 1000)], [false, true, false, true]));
    assert_eq!((trim(10), there()), (vec![(folders[1].clone(), 1000)], [false, false, false, true]));
    assert!(trim(0).is_empty() && old.at("out/app").exists());
    p.close().unwrap();
    remove_tree(&at).unwrap();
}
