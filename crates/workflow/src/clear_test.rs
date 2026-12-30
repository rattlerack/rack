//! rack's tests of what it lists and clears of its cache, with commands that tidy at their end.

use std::path::{Path, PathBuf};
use std::time::Duration;

use rack_failure::Code;
use rack_project::{Cleared, StaysWhy};
use rack_schema::Time;

use crate::untested_test::{PLAIN, Played, library};
use crate::workflow_test::{Fixture, want_code};
use crate::*;

/// The fixture as it is when this many seconds have passed.
fn later(f: &mut Fixture, seconds: i64) {
    f.manager.now = Some(Box::new(move || Time::now().add(seconds)));
}

fn builds(f: &Fixture, dir: &Path) {
    let sandbox = || Ok(Box::new(Played::default()) as Box<dyn rack_bazel::Confine>);
    build(&Env { sandbox: &sandbox, ..f.env() }, dir, &Pick::Here, false).unwrap();
}

/// A project that was built, and what a quick check of it left, of this size and age.
fn built(f: &Fixture, size: usize, age: u64) -> PathBuf {
    let dir = library(f, PLAIN);
    builds(f, &dir);
    let check = f.at(&dir, "check");
    std::fs::create_dir_all(check.join("cache")).unwrap();
    std::fs::write(check.join("cache/record.json"), vec![b'x'; size]).unwrap();
    std::fs::File::open(&check).unwrap().set_modified(std::time::SystemTime::now() - Duration::from_secs(age)).unwrap();
    dir
}

#[test]
fn projects_are_listed_with_their_sizes_and_cleared_by_name() {
    let f = Fixture::new();
    let (one, two) = (built(&f, 5000, 0), built(&f, 100, 0));
    let l = cache_list(&f.manager).unwrap();
    let mut paths = [one.clone(), two.clone()];
    paths.sort();
    assert_eq!(l.projects.iter().map(|p| p.project.clone().unwrap()).collect::<Vec<_>>(), paths);
    let of = |dir: &Path| l.projects.iter().find(|p| p.project.as_deref() == Some(dir)).unwrap();
    assert!(of(&one).there && of(&one).checks_bytes == 5000 && of(&one).built_bytes > 0 && of(&one).bytes >= 5000 + of(&one).built_bytes, "{l:?}");
    assert!(of(&one).used.is_some() && l.archives_bytes > 0 && l.replaced_files == 0);

    // One that a command has is left, and named.
    let p = f.open(&one);
    let r = clear_projects(&f.env(), &Which::At(one.clone())).unwrap();
    assert!(matches!(&r.projects[..], [ClearedProject { cleared: Cleared::Left(StaysWhy::InUse), .. }]) && r.removed_bytes == 0, "{r:?}");
    p.close().unwrap();
    let r = clear_projects(&f.env(), &Which::At(one.clone())).unwrap();
    assert!(r.removed_bytes >= 5000 && f.at(&two, "out").exists() && !f.at(&one, "").exists(), "{r:?}");
    want_code("nothing is kept", clear_projects(&f.env(), &Which::At(one.clone())), Code::InvalidArgument, "`rack cache list` shows");
    builds(&f, &one);
    clear_projects(&f.env(), &Which::All).unwrap();
    assert!(cache_list(&f.manager).unwrap().projects.is_empty());
    // The project itself is whole, and builds again.
    builds(&f, &one);
}

#[test]
fn a_prune_clears_projects_that_are_gone_and_leaves_the_others() {
    let f = Fixture::new();
    let (there, gone) = (built(&f, 5000, 0), built(&f, 5000, 0));
    std::fs::remove_dir_all(&gone).unwrap();
    assert_eq!(cache_list(&f.manager).unwrap().projects.iter().filter(|p| !p.there).count(), 1);
    let r = cache_prune(&f.env()).unwrap();
    assert!(r.removed_bytes >= 5000 && r.projects.len() == 1 && r.projects[0].project.as_ref() == Some(&gone), "{r:?}");
    assert!(f.at(&there, "check/cache").exists() && f.at(&there, "out").exists());
    // One that is gone is found by the path that it had.
    let again = built(&f, 10, 0);
    std::fs::remove_dir_all(&again).unwrap();
    assert!(clear_projects(&f.env(), &Which::At(again)).unwrap().removed_bytes > 0);
}

#[test]
fn a_build_tidies_projects_that_are_gone_for_a_week() {
    let mut f = Fixture::new();
    let (there, gone) = (built(&f, 10, 0), built(&f, 10, 0));
    let homes = |f: &Fixture| cache_list(&f.manager).unwrap().projects.len();
    std::fs::remove_dir_all(&gone).unwrap();
    later(&mut f, 6 * 86400);
    builds(&f, &there);
    assert_eq!(homes(&f), 2);
    f.progress.lock().unwrap().clear();
    later(&mut f, 8 * 86400);
    builds(&f, &there);
    assert_eq!(homes(&f), 1);
    assert!(f.said().contains(&format!("cleared what rack kept for {}, which is gone", gone.display())), "{}", f.said());
}

// A change that nobody can finish stays for good. What a command tidies by itself is told when it goes, and not again at every
// command from then on; who asks is told each time.
#[test]
fn a_change_that_stays_is_told_of_once() {
    let mut f = Fixture::new();
    let (there, gone) = (built(&f, 10, 0), built(&f, 10, 0));
    let (home, txn) = (f.at(&gone, ""), f.at(&gone, "txn"));
    std::fs::create_dir(&txn).unwrap();
    let digest = rack_project::sha256(b"new");
    std::fs::write(txn.join("journal.json"), format!("[{{\"after\":\"{digest}\",\"before\":null,\"name\":\"rack.lock\"}}]")).unwrap();
    std::fs::write(txn.join("rack.lock"), "new").unwrap();
    std::fs::remove_dir_all(&gone).unwrap();
    later(&mut f, 8 * 86400);
    builds(&f, &there);
    assert!(f.said().contains(&format!("cleared what rack kept for {}, which is gone", gone.display())) && f.said().contains("cannot finish it: its project is gone"), "{}", f.said());
    f.progress.lock().unwrap().clear();
    builds(&f, &there);
    assert!(!f.said().contains("cleared what rack kept") && !f.said().contains("cannot finish"), "{}", f.said());
    assert!(txn.join("rack.lock").exists() && !home.join("out").exists());
    for _ in 0..2 {
        let r = cache_prune(&f.env()).unwrap();
        assert!(matches!(&r.projects[..], [ClearedProject { cleared: Cleared::Gone { bytes: 0, change: Some(c), .. }, .. }] if c.files == ["rack.lock"]), "{r:?}");
    }
}

#[test]
fn a_build_keeps_quick_checks_within_the_room_there_is() {
    let mut f = Fixture::new();
    let (oldest, older, own) = (built(&f, 50_000, 300), built(&f, 50_000, 200), built(&f, 50_000, 900));
    let check = |f: &Fixture| [&oldest, &older, &own].map(|dir| f.at(dir, "check/cache").exists());
    builds(&f, &own);
    assert_eq!(check(&f), [true; 3], "there is room for all");
    // With what is free, all that rack holds comes to so much more than it asks for: room for two of the three.
    let free = rack_toolchain::LEFT_BY_KEPT_BYTES + 120_000 - f.manager.dirs.held_bytes().unwrap();
    f.manager.host.free_bytes = Box::new(move |_| Ok(free));
    f.progress.lock().unwrap().clear();
    builds(&f, &own);
    assert_eq!(check(&f), [false, true, true]);
    assert!(f.said().contains("cleared what quick checks kept for 1 project,") && f.at(&oldest, "out").exists(), "{}", f.said());
    // What the command itself uses stays, however little room there is.
    f.manager.host.free_bytes = Box::new(|_| Ok(0));
    builds(&f, &own);
    assert_eq!(check(&f), [false, false, true]);
}
