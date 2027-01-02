//! A can that the registry checked with another toolchain than the project's is taken, and said so: as news, in the same words whichever toolchain is
//! newer, and with nothing called proved that was not. Bazel is played here, as in without_test.

use std::path::{Path, PathBuf};

use rack_bazel::Confine;
use rack_failure::Code;
use rack_registrytest::Library;
use rack_schema::Status;

use crate::without_test::{Played, Ran};
use crate::workflow_test::{Fixture, want_code};
use crate::*;

const OLD: &str = "0.1.0";
const NEW: &str = "0.9.0";

fn library(name: &str, below: &[(&str, &str)], toolchains: &[&str]) -> Library {
    Library::new(name, "1.0.0", below, "pub fn f() {}\n".into(), toolchains)
}

/// What a command gives, the runs of Bazel and what rack said.
fn on<T>(f: &Fixture, run: impl Fn(&Env) -> T) -> (T, Vec<Ran>, String) {
    f.progress.lock().unwrap().clear();
    let played = Played::default();
    let sandbox = || Ok(Box::new(played.clone()) as Box<dyn Confine>);
    let result = run(&Env { sandbox: &sandbox, ..f.env() });
    let ran = played.0.lock().unwrap().clone();
    (result, ran, f.said())
}

/// A project for `running` that uses wire, which `checked` alone checked, and is locked.
fn project(running: &str, checked: &str) -> (Fixture, PathBuf) {
    let f = Fixture::with_two_that_take_results();
    f.publish(&[library("wire", &[], &[checked])]);
    let dir = f.project_with("app", "bin", running);
    add(&f.env(), &dir, &["wire@1.0.0".into()], Table::Crate).unwrap();
    lock(&f.env(), &dir, &LockOptions::default()).unwrap();
    (f, dir)
}

fn note(running: &str, checked: &str) -> String {
    format!("wire 1.0.0 was checked with toolchain {checked}, and you're running {running}\n")
}

fn wire(checked: &str) -> CheckedWith {
    CheckedWith { name: "wire".into(), version: "1.0.0".into(), toolchain: checked.into() }
}

fn built_by(f: &Fixture, dir: &Path) -> (BuildResult, Vec<Ran>, String) {
    on(f, |e| build(e, dir, &Pick::Here, false).unwrap())
}

#[test]
fn a_can_that_another_toolchain_checked_is_taken_with_a_note() {
    for (running, checked) in [(NEW, OLD), (OLD, NEW)] {
        let f = Fixture::with_two_that_take_results();
        f.publish(&[library("wire", &[], &[checked]), library("frame", &[("wire", "1.0.0")], &[checked])]);
        let dir = f.project_with("app", "bin", running);
        let note = note(running, checked);

        let (added, _, said) = on(&f, |e| add(e, &dir, &["wire@1.0.0".into()], Table::Crate).unwrap());
        assert_eq!((added.checked_with, said.matches(&note).count()), (vec![wire(checked)], 1), "{said}");
        let (locked, _, said) = on(&f, |e| lock(e, &dir, &LockOptions::default()).unwrap());
        assert_eq!((locked.checked_with, said.matches(&note).count()), (vec![wire(checked)], 1), "{said}");

        for again in [false, true] {
            let (built, ran, said) = built_by(&f, &dir);
            // Nothing is called proved that was not, and it is no warning.
            assert!(!built.proofs_checked && built.built[0].verdict == Some(false), "{built:?}");
            assert_eq!(built.not_proved, [NotProved { name: "wire".into(), version: "1.0.0".into(), platforms: vec![], tests_alone: false, checked_with: Some(checked.into()) }]);
            assert!(!said.contains("warning:"), "{said}");
            assert_eq!((ran.len(), said.matches(&note).count()), if again { (0, 0) } else { (1, 1) }, "{said}");
        }
        let (tested, _, said) = on(&f, |e| test(e, &dir, &Pick::Here, false, None, false).unwrap());
        assert!(tested.passed && tested.not_proved[0].checked_with.as_deref() == Some(checked) && said.matches(&note).count() == 1 && !said.contains("warning:"), "{said}");

        // Those with the same story share a line.
        let (added, _, said) = on(&f, |e| add(e, &dir, &["frame@1.0.0".into()], Table::Crate).unwrap());
        assert_eq!(added.checked_with.iter().map(|c| c.name.as_str()).collect::<Vec<_>>(), ["frame"], "wire was there already");
        assert!(said.contains(&format!("\nframe 1.0.0 was checked with toolchain {checked}, and you're running {running}\n")), "{said}");
        let (_, _, said) = on(&f, |e| lock(e, &dir, &LockOptions::default()).unwrap());
        assert!(said.contains(&format!("\n2 crates were checked with toolchain {checked}, and you're running {running}: frame, wire\n")), "{said}");
    }
}

// What this computer proved with the project's toolchain is news no more, and what the registry checks with it later neither, with no new lock.
#[test]
fn the_note_goes_once_the_can_is_proved_with_the_projects_toolchain() {
    for (running, checked) in [(NEW, OLD), (OLD, NEW)] {
        let (f, dir) = project(running, checked);
        built_by(&f, &dir);
        let (verified, ran, said) = on(&f, |e| verify(e, &dir, &Pick::Here, false, None).unwrap());
        assert!(verified.proofs_checked && ran[0].line == "build //:app //:app_test" && !said.contains("was checked with"), "{said}");
        let report = std::fs::read_to_string(&verified.trust_report_path).unwrap();
        assert!(report.contains(&format!("the registry has published no proof report for toolchain {running}, but for {checked}\n")), "{report}");
        let (built, _, said) = built_by(&f, &dir);
        assert!(built.proofs_checked && built.built[0].verdict == Some(true) && built.not_proved.is_empty() && !said.contains("was checked with"), "{built:?} {said}");
        let (locked, _, said) = on(&f, |e| lock(e, &dir, &LockOptions::default()).unwrap());
        assert!(locked.checked_with.is_empty() && !said.contains("was checked with"), "{said}");
    }
}

#[test]
fn the_registrys_own_check_with_the_projects_toolchain_ends_the_note_without_a_new_lock() {
    let (f, dir) = project(NEW, OLD);
    assert!(!built_by(&f, &dir).0.proofs_checked);
    let before = std::fs::read(dir.join(rack_project::LOCK_FILE)).unwrap();
    let cat = f.published(&[library("wire", &[], &[OLD])]);
    let mut next = cat.next();
    let of_both = rack_registrytest::publish(None, &[library("wire", &[], &[OLD, NEW])], cat.issued).unwrap().remove(0);
    *next.cans.iter_mut().find(|c| c.name == "wire").unwrap() = of_both;
    next.serve(&f.origin);
    f.manager.catalog(&f.cancel, false).unwrap();
    // Offline, since this registry has no results to give with the proofs.
    let (built, ran, said) = on(&f, |e| build(e, &dir, &Pick::Here, true).unwrap());
    assert!(built.proofs_checked && built.built[0].verdict == Some(true) && !said.contains("was checked with"), "{built:?} {said}");
    assert_eq!(ran[0].line, "build //:app");
    assert_eq!(std::fs::read(dir.join(rack_project::LOCK_FILE)).unwrap(), before);
}

// A toolchain that was revoked may have let through what it should not have: its check counts for nothing, by name.
#[test]
fn a_can_that_only_a_revoked_toolchain_checked_is_refused() {
    let (f, dir) = project(NEW, OLD);
    let mut next = f.published(&[library("wire", &[], &[OLD])]).next();
    next.toolchains.iter_mut().find(|t| t.id == OLD).unwrap().status = Status::Revoked;
    next.serve(&f.origin);
    const WHY: &str = "wire@1.0.0 was checked only with toolchain 0.1.0, which was revoked since";
    let other = f.project_with("other", "bin", NEW);
    want_code("add", add(&f.env(), &other, &["wire@1.0.0".into()], Table::Crate), Code::Resolution, WHY);
    want_code("lock", lock(&f.env(), &dir, &LockOptions::default()), Code::Resolution, "wire@1.0.0, which was checked only with toolchain 0.1.0, which was revoked since");
}

// The registry publishes no can over one that it did not check with the same toolchain, and the can's author hears it here first.
#[test]
fn a_can_is_not_prepared_over_one_that_another_toolchain_checked() {
    for (running, checked) in [(NEW, OLD), (OLD, NEW)] {
        let f = Fixture::with_two_that_take_results();
        f.publish(&[library("wire", &[], &[checked])]);
        let dir = f.project_with("demo_can", "lib", running);
        add(&f.env(), &dir, &["wire@1.0.0".into()], Table::Crate).unwrap();
        lock(&f.env(), &dir, &LockOptions::default()).unwrap();
        want_code(running, can_prepare(&f.env(), &dir, &f.temp("prepared")), Code::Resolution, &format!("wire@1.0.0, which was not checked with toolchain {running} (but with {checked})"));
    }
}

// A program from the registry is built with the newest promoted toolchain that checked it, and by its number with any published one: a newer
// that is only published, or one that did not check it, which is then said.
#[test]
fn a_program_is_built_with_a_promoted_toolchain_or_the_one_that_is_named() {
    let f = Fixture::with_two_that_take_results();
    let program = |name: &str, toolchains: &[&str]| Library::new(name, "1.0.0", &[], "fn main() {}\n".into(), toolchains).as_program();
    let cat = f.published(&[program("lone", &[OLD, NEW]), program("fresh", &[NEW])]);
    let with = |name: &str, toolchain: Option<&str>| on(&f, |e| install(e, name, None, toolchain, InstallOptions::default()));
    let (r, _, said) = with("lone", None);
    assert!(r.unwrap().toolchain == OLD && !said.contains("was checked with"), "the newer one is published and not promoted: {said}");
    want_code("no promoted one checked it", with("fresh", None).0, Code::ToolchainMissing, "no toolchain that fresh was checked with is promoted for this computer");
    let (r, _, said) = with("fresh", Some(NEW));
    assert!(r.unwrap().toolchain == NEW && !said.contains("was checked with"), "{said}");
    let (r, _, said) = with("fresh", Some(OLD));
    let r = r.unwrap();
    assert!(r.toolchain == OLD && r.installed && said.contains("\nfresh 1.0.0 was checked with toolchain 0.9.0, and you're running 0.1.0\n"), "{r:?} {said}");
    want_code("one that is not published", with("fresh", Some("0.5.0")).0, Code::ToolchainMissing, "the catalog lists no toolchain 0.5.0");

    // What is there stays unless another toolchain is asked for.
    assert!(!with("lone", None).0.unwrap().installed && !with("lone", Some(OLD)).0.unwrap().installed);
    let r = with("lone", Some(NEW)).0.unwrap();
    assert!(r.installed && r.toolchain == NEW, "{r:?}");
    // Once the newer one is promoted it is taken, and once it was taken back no more.
    let linux = rack_schema::LINUX_X86_64;
    let mut list = rack_registrytest::promotions_after(&f.catalog.promotions(&[(linux, OLD, OLD), (rack_schema::MACOS_ARM64, OLD, OLD)]));
    list.promotions.extend(cat.promotions(&[(linux, NEW, OLD)]).promotions);
    rack_registrytest::serve_promotions(&f.origin, &list);
    assert_eq!(with("fresh", None).0.unwrap().toolchain, OLD, "what is there is not built again for it");
    on(&f, |e| uninstall(e, "fresh").unwrap());
    assert_eq!(with("fresh", None).0.unwrap().toolchain, NEW);
    let mut back = rack_registrytest::promotions_after(&list);
    back.promotions[2] = back.promotions[2].take_back("it loses proofs").unwrap();
    rack_registrytest::serve_promotions(&f.origin, &back);
    on(&f, |e| uninstall(e, "fresh").unwrap());
    want_code("taken back", with("fresh", None).0, Code::ToolchainMissing, "no toolchain that fresh was checked with is promoted");
    // With no list at all nothing is guessed.
    let bare = Fixture::new();
    bare.publish(&[program("lone", &[OLD])]);
    bare.origin.remove(&format!("{}/catalog/promotions/latest.json", rack_registrytest::ORIGIN));
    // The fixture's toolchain was installed with the list at hand.
    std::fs::remove_file(bare.manager.dirs.cache.join("promotions.json")).unwrap();
    want_code("no list", on(&bare, |e| install(e, "lone", None, None, InstallOptions::default())).0, Code::Network, "rack does not know which toolchains are promoted for this computer");
}

/// Every file of a project, with its bytes.
fn files_of(dir: &Path) -> std::collections::BTreeMap<PathBuf, Vec<u8>> {
    let mut all = std::collections::BTreeMap::new();
    for e in std::fs::read_dir(dir).unwrap() {
        let path = e.unwrap().path();
        if path.is_dir() { all.extend(files_of(&path)) } else { all.insert(path.clone(), std::fs::read(&path).unwrap()); }
    }
    all
}

// One command runs with another published toolchain, promoted or not, newer or older: the project, its lock and its last build are byte for byte
// what they were, and what is built lies apart.
#[test]
fn a_command_with_another_toolchain_leaves_the_project_as_it_is() {
    for (own, other) in [(OLD, NEW), (NEW, OLD)] {
        let f = Fixture::with_two_that_take_results();
        f.publish(&[library("wire", &[], &[own])]);
        let dir = f.project_with("app", "bin", own);
        add(&f.env(), &dir, &["wire@1.0.0".into()], Table::Crate).unwrap();
        lock(&f.env(), &dir, &LockOptions::default()).unwrap();
        let built = built_by(&f, &dir).0;
        let out = || std::fs::read(&built.built[0].artifact_path).unwrap();
        let (files, program) = (files_of(&dir), out());
        let with = |run: &dyn Fn(&Env) -> String| on(&f, |e| run(&Env { with: Some(other), progress: e.progress.clone(), ..*e }));

        let apart = |path: &Path| path.to_string_lossy().contains(&format!("/with/{other}/"));
        let (said_toolchain, ran, said) = with(&|e| {
            let r = build(e, &dir, &Pick::Here, false).unwrap();
            assert!(apart(&r.built[0].artifact_path) && r.built[0].artifact_path.is_file(), "{r:?}");
            r.toolchain
        });
        assert_eq!((said_toolchain.as_str(), ran.len()), (other, 1));
        assert!(said.contains(&format!("\nwire 1.0.0 was checked with toolchain {own}, and you're running {other}\n")), "{said}");
        assert_eq!(said.contains(&format!("toolchain {other} was never promoted\n")), other == NEW, "{said}");
        let (_, ran, _) = with(&|e| format!("{:?}", test(e, &dir, &Pick::Here, false, None, false).unwrap().passed));
        assert_eq!(ran.len(), 1);
        let (_, ran, said) = with(&|e| {
            let r = verify(e, &dir, &Pick::Here, false, None).unwrap();
            assert!(apart(&r.trust_report_path) && r.toolchain == other, "{r:?}");
            r.toolchain
        });
        assert!(ran.len() == 1 && !said.contains("was checked with"), "{said}");
        let (started, _, _) = with(&|e| {
            let at = std::cell::RefCell::new(PathBuf::new());
            run(e, &dir, &Pick::Here, false, &|program| {
                at.replace(program.into());
                Ok(())
            })
            .unwrap();
            at.take().to_string_lossy().into_owned()
        });
        assert!(apart(Path::new(&started)), "{started}");
        // Nothing has changed, so what it made is used again, offline too.
        let (_, ran, _) = on(&f, |e| build(&Env { with: Some(other), progress: e.progress.clone(), ..*e }, &dir, &Pick::Here, true).unwrap());
        assert!(ran.is_empty(), "{ran:?}");

        assert_eq!(files_of(&dir), files, "the project's files");
        assert_eq!(out(), program, "its last build");
        let (again, ran, _) = built_by(&f, &dir);
        assert!(ran.is_empty() && again.toolchain == own, "its own build is on record still: {again:?}");

        // Its lock is made again once rack.toml says something else.
        assert!(remove(&f.env(), &dir, &["wire".into()]).unwrap().lock_stale);
        let (_, ran, said) = with(&|e| build(e, &dir, &Pick::Here, false).unwrap().toolchain);
        assert!(ran.len() == 1 && said.contains("0 cans checked") && !said.contains("was checked with"), "{said}");
    }
}

#[test]
fn a_command_with_another_toolchain_needs_no_lock_and_takes_none_that_is_refused() {
    let f = Fixture::with_two_that_take_results();
    let dir = f.project("app", "bin");
    let build_with = |toolchain: &'static str, offline: bool| on(&f, |e| build(&Env { with: Some(toolchain), progress: e.progress.clone(), ..*e }, &dir, &Pick::Here, offline));
    want_code("offline, one that is not there", build_with(NEW, true).0, Code::ToolchainMissing, "toolchain 0.9.0 is not installed, and --offline keeps rack off the network");
    assert!(build_with(NEW, false).0.unwrap().toolchain == NEW && !dir.join(rack_project::LOCK_FILE).exists());
    want_code("one that is not published", build_with("0.5.0", false).0, Code::ToolchainMissing, "the catalog lists no toolchain 0.5.0");
    let mut next = f.catalog.next();
    next.toolchains.iter_mut().find(|t| t.id == NEW).unwrap().status = Status::Revoked;
    next.serve(&f.origin);
    want_code("revoked", build_with(NEW, false).0, Code::Revoked, "toolchain 0.9.0 is revoked");
}
