//! What the commands do with a workspace, as far as they go without a sandbox: which members one
//! is for, a lock's freshness, edits, staging, the names in errors, and what a publication waits
//! for.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::time::Duration;

use rack_failure::{Code, Error, Failure, Place};
use rack_registrytest::Home;
use rack_schema::{Lock, LockedMember, Manifest};

use crate::pick::Open;
use crate::workflow_test::{Fixture, want_code};
use crate::*;

fn open(dir: &Path, homes: &rack_project::Homes) -> rack_failure::Result<Open> {
    Open::at(dir, homes, rack_project::Wait { limit: Duration::from_secs(2), progress: &Default::default(), stop: &|| false })
}

/// A workspace of three members in folders of other names: floor, which stands alone, mid, which
/// uses it, and the program app, which uses mid.
pub(crate) fn workspace(parent: &Path) -> PathBuf {
    let top = parent.join("ws");
    std::fs::create_dir_all(top.join("crates")).unwrap();
    let toolchain = generation_toolchain("0.1.0");
    for (folder, name, kind, dependency) in [("crates/a", "floor", "lib", None), ("crates/b", "mid", "lib", Some("floor")), ("app", "app", "bin", Some("mid"))] {
        let dir = top.join(folder);
        std::fs::rename(rack_project::init(parent, name, kind, &toolchain).unwrap().path, &dir).unwrap();
        rack_registrytest::fill_in(&dir);
        let mut m = rack_project::read_manifest(&dir).unwrap();
        m.dependencies = dependency.map(|d| (d.to_string(), "0.1.0".to_string())).into_iter().collect();
        write(&dir, &m);
    }
    std::fs::write(top.join(rack_project::WORKSPACE_FILE), "schema = 1\nmembers = [\"app\", \"crates/a\", \"crates/b\"]\n").unwrap();
    top
}

/// Writes a manifest and what it generates.
pub(crate) fn write(dir: &Path, m: &Manifest) {
    std::fs::write(dir.join(rack_project::MANIFEST_FILE), m.text()).unwrap();
    std::fs::write(dir.join(rack_project::MODULE_FILE), rack_project::generate_module(m, &generation_toolchain(&m.toolchain)).unwrap()).unwrap();
    std::fs::write(dir.join(rack_project::BUILD_FILE), rack_project::generate_build(m, rack_project::project_shows(dir).unwrap()).unwrap()).unwrap();
}

/// Writes the lock that rack lock would for a workspace that uses no can.
pub(crate) fn lock_by_hand(f: &Fixture, top: &Path) {
    let cat = f.manager.catalog(&f.cancel, false).unwrap();
    let inst = f.manager.use_toolchain(&rack_transport::Cancel::new(), "0.1.0").unwrap();
    let o = open(top, &f.manager.dirs.homes()).unwrap();
    let members = o.w.members.iter().zip(o.p.read_generated(&o.w, &inst.manifest, None).unwrap()).map(|(m, g)| LockedMember {
        folder: m.folder.clone(),
        name: m.manifest.name.clone(),
        manifest_sha256: rack_project::manifest_sha256(&m.manifest).unwrap(),
        generated_module_sha256: rack_project::sha256(&g.want_module),
        generated_build_sha256: rack_project::sha256(&g.want_build),
    });
    let l = Lock {
        members: members.collect(),
        registry_id: cat.parsed.registry_id.clone(),
        catalog_sequence: cat.parsed.sequence,
        catalog_payload_sha256: rack_trust::payload_hash(&cat.payload),
        toolchain_id: "0.1.0".into(),
        toolchain_archive_sha256: crate::consumer::toolchain_record_of(&cat, "0.1.0").unwrap().archive.sha256.clone(),
        bazel_version: inst.manifest.bazel_version.clone(),
        cans: vec![],
        upstream_inputs_sha256: rack_toolchain::upstream_inputs_sha256(&inst.dir, &inst.manifest).unwrap(),
    };
    std::fs::write(top.join(rack_project::LOCK_FILE), rack_project::encode_lock(&l).unwrap()).unwrap();
    o.p.close().unwrap();
    inst.release().unwrap();
}

#[test]
fn a_command_is_for_the_member_here_or_the_ones_asked_for() {
    let home = Home::new("pick");
    let top = workspace(home.path());
    let homes = rack_project::Homes { projects: home.path().join("kept"), replaced: home.path().join("replaced") };
    let open = |dir: &Path| open(dir, &homes).unwrap();
    let picked = |dir: &Path, pick: Pick| {
        let o = open(dir);
        let picked = o.picked(&pick);
        o.p.close().unwrap();
        picked
    };
    let member = |name: &str| Pick::Member(name.into());
    assert_eq!(picked(&top, Pick::Here).unwrap(), ["floor", "mid", "app"]);
    assert_eq!(picked(&top.join("crates/b"), Pick::Here).unwrap(), ["mid"]);
    assert_eq!(picked(&top.join("crates/b"), Pick::All).unwrap(), ["floor", "mid", "app"]);
    assert_eq!(picked(&top.join("crates/b"), member("app")).unwrap(), ["app"]);
    want_code("an unknown member", picked(&top, member("b")), Code::InvalidArgument, "no member b: its members are app, floor, mid");
    let o = open(&top);
    want_code("one of all", o.picked_one(&Pick::Here, "a run"), Code::InvalidArgument, "--member NAME");
    want_code("no member's folder", o.here().map(|_| ()), Code::InvalidArgument, "run the command in a member's folder");
    o.p.close().unwrap();

    let alone = rack_project::init(home.path(), "alone", "lib", &generation_toolchain("0.1.0")).unwrap().path;
    assert_eq!(picked(&alone, Pick::Here).unwrap(), ["alone"]);
    for pick in [Pick::All, member("alone")] {
        want_code("a choice outside a workspace", picked(&alone, pick), Code::InvalidArgument, "no rack-workspace.toml is here or above");
    }
}

#[test]
fn one_lock_is_for_all_members() {
    let f = Fixture::new();
    let e = f.env();
    let parent = f.temp("ws");
    let top = workspace(&parent);
    let mid = top.join("crates/b");
    want_code("no lock", build(&e, &mid, &Pick::Here, false), Code::StaleLock, "the workspace has no rack.lock");
    lock_by_hand(&f, &top);
    let graph = deps(&e, &mid).unwrap();
    assert_eq!(graph.members.iter().map(|m| (m.name.as_str(), m.folder.as_str())).collect::<Vec<_>>(), [("floor", "crates/a"), ("mid", "crates/b"), ("app", "app")]);
    want_code("a fresh lock, and no sandbox", build(&e, &mid, &Pick::Here, false), Code::UnsupportedHost, "no sandbox");
    // Its sources are no part of a lock; another member's manifest is.
    std::fs::write(top.join("crates/a/src/more.rt"), "// more\n").unwrap();
    want_code("an edited source", test(&e, &mid, &Pick::Here, false, None, false), Code::UnsupportedHost, "no sandbox");

    // A member's own version is no part of a lock either, while it still meets the others' needs.
    let floor = top.join("crates/a/rack.toml");
    let text = std::fs::read_to_string(&floor).unwrap();
    std::fs::write(&floor, text.replace("version = \"0.1.0\"", "version = \"0.2.7\"")).unwrap();
    want_code("a member's new version", build(&e, &mid, &Pick::Here, false), Code::UnsupportedHost, "no sandbox");
    std::fs::write(&floor, text.replace("version = \"0.1.0\"", "version = \"0.0.9\"")).unwrap();
    want_code("a version too low", build(&e, &mid, &Pick::Here, false), Code::InvalidManifest, "mid asks for floor 0.1.0, and crates/a is 0.0.9");
    std::fs::write(&floor, text).unwrap();

    // The edit is of the member here, and the other member it names is its version's authority.
    let e_ = |r: &str| add(&e, &mid, &[r.into()], Table::Crate);
    want_code("a version floor has not", e_("floor@0.2.0"), Code::InvalidManifest, "mid asks for floor 0.2.0, and crates/a is 0.1.0");
    want_code("a cycle", add(&e, &top.join("crates/a"), &["mid@0.1.0".into()], Table::Crate), Code::InvalidManifest, "in a cycle: mid → floor → mid");
    want_code("a program", e_("app@0.1.0"), Code::InvalidManifest, "app, which is a program");
    want_code("no member here", add(&e, &top, &["floor@0.1.0".into()], Table::Crate), Code::InvalidArgument, "in a member's folder");
    assert!(!e_("floor@0.1.0").unwrap().lock_stale, "the same request again");
    assert!(add(&e, &top.join("app"), &["floor@0.1.0".into()], Table::Crate).unwrap().lock_stale);
    want_code("another member's manifest changed", build(&e, &mid, &Pick::Here, false), Code::StaleLock, "app/rack.toml changed");
    remove(&e, &top.join("app"), &["floor".into()]).unwrap();
    want_code("changed back", build(&e, &mid, &Pick::Here, false), Code::UnsupportedHost, "no sandbox");

    // A hand edit is named by its path.
    let module = top.join("crates/a/MODULE.bazel");
    let good = std::fs::read(&module).unwrap();
    std::fs::write(&module, [&good[..], b"# mine\n"].concat()).unwrap();
    want_code("a hand edit", check(&e, &mid, &Pick::Here, false, None), Code::StaleLock, "crates/a/MODULE.bazel was edited by hand");
    want_code("a lock over a hand edit", lock(&e, &mid, &LockOptions::default()), Code::InvalidManifest, "crates/a/MODULE.bazel was edited by hand");
    std::fs::write(&module, good).unwrap();

    // The list is what the lock was made for.
    std::fs::write(top.join(rack_project::WORKSPACE_FILE), "schema = 1\nmembers = [\"crates/a\", \"crates/b\"]\n").unwrap();
    want_code("a member less", build(&e, &mid, &Pick::Here, false), Code::StaleLock, "not written for the members");
}

#[test]
fn every_member_takes_the_toolchain() {
    let f = Fixture::new();
    f.manager.install(&f.cancel, "0.9.0").unwrap();
    let e = f.env();
    let top = workspace(&f.temp("ws"));
    use_toolchain(&e, &top, "0.9.0").unwrap();
    for folder in ["app", "crates/a", "crates/b"] {
        assert_eq!(rack_project::read_manifest(&top.join(folder)).unwrap().toolchain, "0.9.0", "{folder}");
    }
}

#[test]
fn a_publication_waits_for_the_members_it_uses() {
    let f = Fixture::new();
    let e = f.env();
    let top = workspace(&f.temp("ws"));
    let out = f.temp("prepared");
    let refused = can_prepare(&e, &top.join("crates/b"), &[], &out).unwrap_err();
    assert_eq!((refused.text("rule").unwrap(), refused.text("members").unwrap()), (rack_publish::RULE_UNPUBLISHED, "floor"));
    want_code::<()>("a member not published", Err(refused), Code::Policy, "mid depends on floor 0.1.0, a member of this workspace that is not published: publish it first");
    // floor waits for none: it goes on to its resolution, which needs a sandbox.
    want_code("a member that uses none", can_prepare(&e, &top.join("crates/a"), &[], &out), Code::UnsupportedHost, "no sandbox");
    want_code("no member here", can_prepare(&e, &top, &[], &out), Code::InvalidArgument, "in a member's folder");
}

pub(crate) fn staged(top: &Path, targets: &[&str]) -> Staged {
    Staged {
        top: top.into(),
        state: top.join(".rack"),
        workspace: rack_project::locate(top).unwrap().read().unwrap(),
        targets: targets.iter().map(|t| t.to_string()).collect(),
        toolchain_dir: "/toolchain".into(),
        toolchain: generation_toolchain("0.1.0"),
        releases: vec![],
        cas_dir: None,
        jobs: 1,
        memory_mb: 1024,
        limits: rack_bazel::REGISTRY_LIMITS,
        overrides: BTreeMap::new(),
        expect: None,
        progress: Default::default(),
        results: None,
        shared: None,
        only: None,
        without: Default::default(),
        without_tests: false,
        without_tests_below: false,
        proofs_alone: false,
        links: false,
        proof_files: None,
        compiles_library: false,
        scripts: Default::default(),
            code: Default::default(),
            cans: Default::default(),
            traced: None,
            whose: Default::default(),
    }
}

// The build that proves the toolchain's library for its proof files has more scratch than another, but never what the machine cannot hold.
#[test]
fn a_build_that_proves_the_library_has_more_scratch_as_far_as_the_memory_goes() {
    let home = Home::new("stage-scratch");
    let st = staged(&workspace(home.path()), &["mid"]);
    let scratch = |machine: u64, proves: bool| {
        let limits = rack_bazel::REGISTRY_LIMITS.within(machine << 30, None);
        Staged { limits, proof_files: proves.then_some(rack_bazel::LibraryProofs::Here), ..st.clone() }.build_limits().scratch_bytes.unwrap() >> 30
    };
    assert_eq!([scratch(64, false), scratch(64, true)], [16, 22]);
    // Less 1 GiB for the machine, and 2 for what is no file.
    assert_eq!([scratch(16, false), scratch(16, true), scratch(22, true)], [13, 13, 19]);
}

// Every member's module is staged, for the graph; the sources only of what is built.
#[test]
fn a_stage_holds_the_sources_of_a_member_and_those_below() {
    let home = Home::new("stage-members");
    let top = workspace(home.path());
    let stage = staged(&top, &["mid"]).stage("").unwrap();
    let has = |p: &str| stage.join(p).exists();
    for p in ["MODULE.bazel", "BUILD.bazel", ".rack/registry/bazel_registry.json", ".rack/members/app/MODULE.bazel", ".rack/members/floor/src/lib.rt", ".rack/members/mid/proofs/Lib.antt", ".rack/members/mid/rack.toml"] {
        assert!(has(p), "the stage lacks {p}");
    }
    for p in ["rack.lock", ".rack/members/app/src", "crates", ".rack/members/mid/LICENSE"] {
        assert!(!has(p), "the stage has {p}");
    }
    assert!(!top.join("crates/b/.rack").exists() && !top.join("MODULE.bazel").exists(), "staging wrote into the workspace");
}

// Nothing above a library rests on its tests: a run for the members above leaves them out of the stage, and says whose they were.
// What it was made from is the project's own files all the same, so that a build of one member and of all compare alike.
#[test]
fn a_run_leaves_out_the_tests_below_the_members_asked_for() {
    let home = Home::new("tests-below");
    let top = workspace(home.path());
    // The template has a test, which is taken from one member.
    let lib = top.join("crates/a/src/lib.rt");
    assert!(rack_project::project_shows_tests(&top.join("crates/a")).unwrap());
    let run = |targets: &[&str], able| Staged { without_tests_below: able, ..staged(&top, targets) };
    let build_of = |st: &Staged, member: &str| {
        let stage = st.stage("").unwrap();
        std::fs::read_to_string(stage.join(st.staged_folder(member)).join("BUILD.bazel")).unwrap()
    };
    let has_tests = |st: &Staged, member: &str| {
        let build = build_of(st, member);
        assert_eq!(build.contains("rattle_test("), !build.contains("has_tests = False"), "{build}");
        build.contains("rattle_test(")
    };
    let of = |targets: &[&str], able| {
        let st = run(targets, able);
        (["floor", "mid", "app"].map(|m| has_tests(&st, m)), st.tests_not_proved().unwrap())
    };
    assert_eq!(of(&["app"], true), ([false, false, true], vec!["floor".to_string(), "mid".to_string()]));
    assert_eq!(of(&["app", "floor"], true), ([true, false, true], vec!["mid".to_string()]));
    assert_eq!(of(&["floor", "mid", "app"], true), ([true; 3], vec![]));
    assert_eq!(of(&["app"], false), ([true; 3], vec![]), "a toolchain that cannot leave them out");
    let read = |targets: &[&str]| run(targets, true).target_files_now().unwrap().remove("app").unwrap();
    assert_eq!(read(&["app"]), read(&["floor", "mid", "app"]));

    // With the proofs of a can left out, those of each crate are asked for by name.
    let st = Staged { without: ["wire".to_string()].into(), expect: Some(vec![rack_schema::LockedCan { name: "wire".into(), version: "1.0.0".into(), archive_sha256: String::new(), dependencies: BTreeMap::new() }]), ..run(&["mid"], true) };
    let mut st = st;
    st.workspace.members.iter_mut().find(|m| m.manifest.name == "mid").unwrap().manifest.dependencies.insert("wire".into(), "1.0.0".into());
    let own = std::fs::read_to_string(st.stage("").unwrap().join(".rack/own/BUILD.bazel")).unwrap();
    assert!(own.contains("//:mid.tests\"") && own.contains("//:floor\"") && !own.contains("floor.tests"), "{own}");

    // A member without tests is not told.
    let source = std::fs::read_to_string(&lib).unwrap();
    std::fs::write(&lib, source.replace("#[test]\n", "")).unwrap();
    assert_eq!(run(&["app"], true).tests_not_proved().unwrap(), ["mid"]);
}

#[test]
fn an_error_names_files_from_the_top() {
    let home = Home::new("places");
    let st = staged(&workspace(home.path()), &["mid"]);
    let place = |file: &str| Some(Place { file: file.into(), line: 3, column: None });
    let mut e = Error::new(Code::ProofFailed, "x").with("diagnostics", "--> ../can.floor+/src/lib.rt:3 and .rack/members/mid/src/lib.rt");
    e.failures = vec![
        Failure::Compiler { message: "m".into(), place: place("external/can.mid+/src/lib.rt"), goals: vec![], text: "see external/can.floor+/specs/Lib.antt".into(), advice: String::new(), more_goals: 0, note: String::new() },
        Failure::Test { name: "mid::t".into(), reason: "panicked".into(), message: None, place: None, output: None, declared: place("src/lib.rt") },
    ];
    let e = st.with_folders(e);
    assert_eq!(e.text("diagnostics").unwrap(), "--> crates/a/src/lib.rt:3 and crates/b/src/lib.rt");
    let Failure::Compiler { place: Some(p), text, .. } = &e.failures[0] else { panic!() };
    assert_eq!((p.file.as_str(), text.as_str()), ("crates/b/src/lib.rt", "see crates/a/specs/Lib.antt"));
    let Failure::Test { declared: Some(p), .. } = &e.failures[1] else { panic!() };
    assert_eq!(p.file, "crates/b/src/lib.rt");
}

// Each member's test log has a name of its own, that of a member called build too, and a run
// clears those of the run before.
#[test]
fn each_member_has_its_own_test_log() {
    let home = Home::new("logs");
    let p = rack_project::Project::open_within(home.path(), rack_project::Wait { limit: Duration::from_secs(1), progress: &Default::default(), stop: &|| false }).unwrap();
    let out = home.path().join("exports");
    std::fs::create_dir_all(&out).unwrap();
    let run = |members: &[(&str, &str)]| {
        let mut o = rack_bazel::Outcome { result: Default::default(), failed_actions: vec![], tests: BTreeMap::new(), diagnostics: "all that Bazel wrote".into(), test_logs: BTreeMap::new(), test_lists: BTreeMap::new(), export_dir: None, sizes: BTreeMap::new() };
        for (name, status) in members {
            let (target, log) = (format!("@{name}//:{name}_test"), out.join(name));
            std::fs::write(&log, format!("{name}'s tests")).unwrap();
            o.tests.insert(target.clone(), status.to_string());
            o.test_logs.insert(target, log);
        }
        StagedRun { graph: vec![], outcome: Some(o), events_log: None, artifacts: vec![], untested: vec![], left_out: BTreeMap::new(), reach: BTreeMap::new(), assumed: BTreeMap::new(), read: BTreeMap::new(), made_from: BTreeMap::new() }
    };
    let keep = |r: &StagedRun, result| crate::frozen::TEST_REPORTS.keep(&p, Some(r), result);
    let read = |name: &str| std::fs::read_to_string(home.path().join(".rack/reports").join(name)).ok();
    let e = keep(&run(&[("build", "PASSED"), ("wire", "FAILED")]), Err(Error::new(Code::TestFailed, "x"))).unwrap_err();
    assert!(e.text("log").unwrap().ends_with(".rack/reports/test.wire.log"), "{e:?}");
    assert_eq!((read("test-build.log").as_deref(), read("test.build.log").as_deref()), (Some("all that Bazel wrote"), Some("build's tests")));
    keep(&run(&[("wire", "PASSED")]), Ok(())).unwrap();
    assert!(read("test.build.log").is_none() && read("test.wire.log").is_some() && read("test-build.log").is_some());
    p.close().unwrap();
}

// A path is changed once, and only where it is one of Bazel's own: a folder may have another
// member's name, and an author's path may look like the stage's.
#[test]
fn a_path_is_named_from_the_top_once() {
    let home = Home::new("paths");
    let top = workspace(home.path());
    std::fs::create_dir_all(top.join("members")).unwrap();
    std::fs::rename(top.join("crates/a"), top.join("members/mid")).unwrap();
    std::fs::write(top.join(rack_project::WORKSPACE_FILE), "schema = 1\nmembers = [\"app\", \"members/mid\", \"crates/b\"]\n").unwrap();
    let st = staged(&top, &["mid"]);
    let named = |text: &str| st.with_folders(Error::new(Code::ProofFailed, text)).message;
    assert_eq!(named("--> external/can.floor+/src/lib.rt:3, ../can.mid+/src/lib.rt"), "--> members/mid/src/lib.rt:3, crates/b/src/lib.rt");
    for own in ["left members/mid/src/lib.rt alone", "docs/external/can.mid+/x", "a/../can.mid+/x", "bazel-out/bin/external/can.mid+/mid.rti", "can.mid+/x"] {
        assert_eq!(named(own), own);
    }
    // The stage's own folder of a member, as a message that leads through it gives it.
    let stage = st.stage("").unwrap();
    let in_stage = |name: &str| st.staged_folder(name);
    assert!(stage.join(in_stage("mid")).join("src/lib.rt").exists());
    assert_eq!(named(&format!("({}/src/lib.rt)", in_stage("mid"))), "(crates/b/src/lib.rt)");
}

// In a workspace each member is built with its tests: a member that only they use is staged with it, is asked for by the same rules and
// makes a cycle as any other.
#[test]
fn a_members_tests_may_use_another_member() {
    let f = Fixture::new();
    let e = f.env();
    let top = workspace(&f.temp("ws"));
    let floor = top.join("crates/a");
    let extra = top.join("crates/c");
    let made = f.temp("made");
    std::fs::create_dir_all(&made).unwrap();
    std::fs::rename(rack_project::init(&made, "extra", "lib", &generation_toolchain("0.1.0")).unwrap().path, &extra).unwrap();
    std::fs::write(top.join(rack_project::WORKSPACE_FILE), "schema = 1\nmembers = [\"app\", \"crates/a\", \"crates/b\", \"crates/c\"]\n").unwrap();
    add(&e, &floor, &["extra@0.1.0".into()], Table::Tests).unwrap();
    let closure = |name: &str| rack_project::locate(&top).unwrap().read().unwrap().closure(&[name.to_string()]).iter().map(|m| m.manifest.name.clone()).collect::<Vec<_>>();
    assert_eq!(closure("floor"), ["extra", "floor"]);
    assert_eq!(closure("mid"), ["floor", "mid"], "what only the tests of a member below need");
    assert_eq!(closure("extra"), ["extra"]);
    want_code("a version it has not", add(&e, &top.join("crates/b"), &["extra@0.2.0".into()], Table::Tests), Code::InvalidManifest, "mid asks for extra 0.2.0, and crates/c is 0.1.0");
    want_code("a cycle through the tests", add(&e, &extra, &["mid@0.1.0".into()], Table::Crate), Code::InvalidManifest, "in a cycle: ");
    let refused = can_prepare(&e, &floor, &[], &f.temp("prepared")).unwrap_err();
    assert_eq!((refused.text("rule").unwrap(), refused.text("members").unwrap()), (rack_publish::RULE_UNPUBLISHED, "extra"), "{refused}");
}
