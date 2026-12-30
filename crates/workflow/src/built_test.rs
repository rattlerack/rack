//! When rack build and rack run use what the last build left, and when they build. Bazel is played, and so is the
//! sandbox that the program runs in: what is told is whether Bazel ran, and which bytes were started.

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use rack_bazel::{Confine, RunResult, Spec};
use rack_failure::{Code, Result};
use rack_transport::Cancel;

use crate::built::{Artifacts, Of, Record, read};
use crate::proofs_test::{bundle, index, key, record};
use crate::untested_test::{Fails, PLAIN, Played, library};
use crate::members_test::{lock_by_hand as lock_members, workspace};
use crate::workflow_test::{Fixture, lock_by_hand, want_code};
use crate::*;

/// Bazel and the program's sandbox.
#[derive(Clone, Default)]
struct Machine {
    bazel: Played,
    /// The bytes of each program started.
    started: Arc<Mutex<Vec<Vec<u8>>>>,
    /// The file that the user writes to while Bazel builds.
    edits: Option<PathBuf>,
    /// The home of the project whose program never starts, as when the sandbox has no room for it.
    never_starts: Option<PathBuf>,
}

/// The folders that programs of the project are staged from.
fn staged_from(home: &Path) -> usize {
    fs::read_dir(home).unwrap().filter(|e| e.as_ref().unwrap().file_name().to_string_lossy().starts_with(".rack-tmp-run-")).count()
}

/// Whether another command could have the project now.
fn is_free(home: &Path) -> bool {
    match rack_project::acquire(&home.with_extension("lock"), Some(std::time::Duration::ZERO)) {
        Ok(_) => true,
        Err(e) if e.code == Code::Locked => false,
        Err(e) => panic!("{e}"),
    }
}

impl Confine for Machine {
    fn run(&self, cancel: &Cancel, spec: &Spec) -> Result<RunResult> {
        if let Some(announce) = &spec.announce {
            if let Some(home) = &self.never_starts {
                assert!(staged_from(home) == 1 && !is_free(home), "the project is let go before its program has started");
                return Ok(RunResult { exit_code: 125, ..RunResult::default() });
            }
            let name = spec.command[0].rsplit('/').next().unwrap();
            self.started.lock().unwrap().push(fs::read(spec.input.as_ref().unwrap().join(name)).unwrap());
            announce();
            return Ok(RunResult { started: true, ..RunResult::default() });
        }
        if let Some(file) = &self.edits {
            let was = fs::read_to_string(file).unwrap();
            fs::write(file, format!("{was}// edited while Bazel builds\n")).unwrap();
        }
        self.bazel.run(cancel, spec)
    }
}

/// What a command did: whether Bazel built, and what rack said.
#[derive(Debug)]
struct Did {
    built: bool,
    said: String,
}

impl Did {
    #[track_caller]
    fn used_what_is_there(&self) {
        assert!(!self.built && self.said.contains("uses the program built at ") && !self.said.contains("builds again"), "{self:?}");
    }

    #[track_caller]
    fn built_since(&self, why: &str) {
        assert!(self.built && self.said.contains(&format!("builds again: {why}")) && !self.said.contains("uses the program"), "want {why:?}: {self:?}");
    }

    /// rack build found it all there. The answer says so, and no note.
    #[track_caller]
    fn nothing_built(&self) {
        assert!(!self.built && !self.said.contains("builds"), "{self:?}");
    }

    /// Built as a program is the first time, with nothing said of an earlier build.
    #[track_caller]
    fn built_first(&self) {
        assert!(self.built && !self.said.contains("builds again") && !self.said.contains("uses the program"), "{self:?}");
    }
}

fn on(f: &Fixture, e: &Env, m: &Machine, go: &dyn Fn(&Env)) -> Did {
    m.bazel.ran.lock().unwrap().clear();
    f.progress.lock().unwrap().clear();
    let sandbox = || Ok(Box::new(m.clone()) as Box<dyn Confine>);
    go(&Env { sandbox: &sandbox, progress: e.progress.clone(), ..*e });
    let built = !m.bazel.ran.lock().unwrap().is_empty();
    Did { built, said: f.said() }
}

fn machine() -> Machine {
    Machine { bazel: Played { theorem: "a theorem", ..Played::default() }, ..Machine::default() }
}

fn build_on(f: &Fixture, e: &Env, m: &Machine, dir: &Path) {
    assert!(on(f, e, m, &|e| drop(build(e, dir, &Pick::Here, false).unwrap())).built);
}

/// rack build, where there may have been a build before.
fn build_again(f: &Fixture, e: &Env, m: &Machine, dir: &Path) -> (Vec<Built>, Did) {
    let built = std::cell::RefCell::new(vec![]);
    let did = on(f, e, m, &|e| *built.borrow_mut() = build(e, dir, &Pick::Here, false).unwrap().built);
    (built.into_inner(), did)
}

/// rack run, which has to start what the build made, whether it built or not.
fn run_on(f: &Fixture, e: &Env, m: &Machine, dir: &Path) -> Did {
    m.started.lock().unwrap().clear();
    let did = on(f, e, m, &|e| {
        let sink: Arc<Mutex<Vec<u8>>> = Default::default();
        assert_eq!(run(e, dir, &Pick::Here, false, &[], sink.clone(), sink).unwrap().status, 0);
    });
    assert_eq!(*m.started.lock().unwrap(), [b"built".to_vec()], "{did:?}");
    did
}

fn app(f: &Fixture) -> PathBuf {
    let dir = f.project("app", "bin");
    lock_by_hand(f, &dir);
    dir
}

/// Writes the generated files for the sources as they are.
fn generate(dir: &Path) {
    let m = rack_project::read_manifest(dir).unwrap();
    fs::write(dir.join(rack_project::BUILD_FILE), rack_project::generate_build(&m, rack_project::project_shows(dir).unwrap()).unwrap()).unwrap();
}

/// Every record of every project.
fn record_files(f: &Fixture) -> Vec<PathBuf> {
    let homes = fs::read_dir(f.manager.dirs.homes().projects).unwrap().map(|e| e.unwrap().path().join("builds"));
    homes.flat_map(|d| fs::read_dir(d).into_iter().flatten().map(|e| e.unwrap().path())).collect()
}

/// The one record that there is.
fn record_file(f: &Fixture) -> PathBuf {
    let files = record_files(f);
    let [file] = &files[..] else { panic!("{files:?}") };
    file.clone()
}

/// Puts another record in place of the one there, as a rack that built otherwise would have.
fn change_record(f: &Fixture, change: impl FnOnce(&mut Record)) {
    let file = record_file(f);
    let mut record = read(&file).unwrap();
    change(&mut record);
    record.write(file.parent().unwrap()).unwrap();
    assert_eq!(record_file(f), file);
}

#[test]
fn a_program_that_is_built_is_started_without_bazel() {
    let f = Fixture::new();
    let (e, m, dir) = (f.env(), machine(), app(&f));
    build_on(&f, &e, &m, &dir);
    run_on(&f, &e, &m, &dir).used_what_is_there();
    run_on(&f, &e, &m, &dir).used_what_is_there();
    // The build that rack run makes counts as well.
    let other = app(&f);
    run_on(&f, &e, &m, &other).built_first();
    run_on(&f, &e, &m, &other).used_what_is_there();
    build_again(&f, &e, &m, &dir).1.nothing_built();
}

#[test]
fn a_build_of_the_same_is_used_by_rack_build_too() {
    let f = Fixture::new();
    let e = f.env();
    let of_library = Machine { bazel: Played::default(), ..Machine::default() };
    for (m, dir, source, first_file, another) in [(machine(), app(&f), "src/main.rt", "app", "app"), (of_library, library(&f, PLAIN), "src/lib.rt", "wire.rti", "wire.rts")] {
        let out = f.at(&dir, "out");
        let start = rack_schema::Time::now().unix();
        let (first, did) = build_again(&f, &e, &m, &dir);
        did.built_first();
        assert!(first[0].unchanged_since.is_none() && first[0].artifact_path == out.join(first_file), "{first:?}");
        for _ in 0..2 {
            let (there, did) = build_again(&f, &e, &m, &dir);
            did.nothing_built();
            let since = there[0].unchanged_since.expect("it is there").unix();
            assert!((start..=rack_schema::Time::now().unix()).contains(&since) && there[0].artifact_path == first[0].artifact_path, "{there:?}");
        }
        fs::write(dir.join(source), format!("{}\n", fs::read_to_string(dir.join(source)).unwrap())).unwrap();
        build_again(&f, &e, &m, &dir).1.built_since(&format!("{source} has changed"));
        // Every file of a library counts, not the first alone.
        fs::write(out.join(another), "other").unwrap();
        build_again(&f, &e, &m, &dir).1.built_since(&format!("{first_file} is not as it was built"));
        assert_eq!(fs::read(out.join(another)).unwrap(), b"built");
    }
}

// A Mac's toolchain has no optimizer, so a library built there has no dev objects of its own, and rack asks for none.
#[test]
fn a_library_is_built_into_the_files_that_its_platforms_toolchain_makes() {
    let f = Fixture::new();
    let dir = library(&f, PLAIN);
    let (mac, _) = f.mac();
    for (manager, dev_objects) in [(&f.manager, true), (&mac, false)] {
        let m = Machine::default();
        let sandbox = || Ok(Box::new(m.clone()) as Box<dyn Confine>);
        let built = build(&Env { manager, sandbox: &sandbox, ..f.env() }, &dir, &Pick::Here, false).unwrap();
        let first = &built.built[0].artifact_path;
        assert!(first.ends_with("wire.rti") && ["rti", "rtg", "rtb", "rto", "rtc"].iter().all(|ext| first.with_extension(ext).exists()), "{built:?}");
        assert_eq!(first.with_extension("rts").exists(), dev_objects, "{built:?}");
    }
}

// What fails on the very files of the last build takes it back, unless only the tests fail that rack test ran. What says
// nothing of the project does not, and neither does a failure on other files.
#[test]
fn a_failure_on_the_same_files_takes_the_build_back() {
    type Command = fn(&Env, &Path) -> Result<()>;
    let verify: Command = |e, dir| verify(e, dir, &Pick::Here, false, None).map(drop);
    let test: Command = |e, dir| test(e, dir, &Pick::Here, false, None, false).map(drop);
    let named: Command = |e, dir| crate::test(e, dir, &Pick::Here, false, Some("is_seven"), false).map(drop);
    let builds: Command = |e, dir| build(e, dir, &Pick::Here, false).map(drop);
    let proof = |target| Fails::Action(target, "RattleTheorem");
    let cases = [
        ("a proof fails in rack verify", verify, proof("//:app"), Code::ProofFailed, true),
        ("a step fails in rack verify", verify, Fails::Action("//:app", "RattleCompile"), Code::BuildFailed, true),
        ("a proof of a test fails in rack verify", verify, proof("//:app_test"), Code::ProofFailed, true),
        ("a proof fails in rack test", test, proof("//:app"), Code::ProofFailed, true),
        ("a proof fails in rack test NAME", named, proof("//:app"), Code::ProofFailed, true),
        ("a proof of a test fails in rack test", test, proof("//:app_test"), Code::ProofFailed, false),
        ("a test fails", test, Fails::Test, Code::TestFailed, false),
        ("memory runs out in rack verify", verify, Fails::ShortOfMemory("//:app", "RattleTheorem"), Code::Unfinished, false),
        ("memory runs out in rack test", test, Fails::ShortOfMemory("//:app", "RattleTheorem"), Code::Unfinished, false),
        ("Bazel fails in rack verify", verify, Fails::Bazel, Code::BuildFailed, false),
        ("rack verify is cancelled", verify, Fails::Cancelled, Code::Unfinished, false),
        ("a prover is ended in rack verify", verify, Fails::Ended("//:app", "RattleTheorem", 143), Code::Unfinished, false),
        ("the compiler is ended in rack test", test, Fails::Ended("//:app", "RattleObject", 137), Code::Unfinished, false),
    ];
    let f = Fixture::new();
    let (e, m, dir) = (f.env(), machine(), app(&f));
    let source = dir.join("src/main.rt");
    fs::write(&source, format!("{}\n#[test]\nfn is_seven() {{}}\n", fs::read_to_string(&source).unwrap())).unwrap();
    generate(&dir);
    lock_by_hand(&f, &dir);
    let failing = |fails| Machine { bazel: Played { fails, ..m.bazel.clone() }, ..m.clone() };
    build_on(&f, &e, &m, &dir);
    for (what, command, fails, code, taken_back) in cases {
        let did = on(&f, &e, &failing(fails), &|e| {
            let err = command(e, &dir).unwrap_err();
            assert_eq!(err.code, code, "{what}: {err}");
        });
        assert!(did.built, "{what}: {did:?}");
        let (_, did) = build_again(&f, &e, &m, &dir);
        assert_eq!(did.built, taken_back, "{what}: {did:?}");
    }
    // On other files, a failure says nothing of the build that was made from the old ones.
    let was = fs::read_to_string(&source).unwrap();
    fs::write(&source, format!("{was}\n")).unwrap();
    for command in [verify, builds] {
        on(&f, &e, &failing(proof("//:app")), &|e| assert!(command(e, &dir).is_err()));
    }
    fs::write(&source, was).unwrap();
    build_again(&f, &e, &m, &dir).1.nothing_built();
    // A build that fails on the same, made because what the last one left was harmed, takes it back too.
    fs::write(f.at(&dir, "out/app"), "other").unwrap();
    on(&f, &e, &failing(proof("//:app")), &|e| assert!(builds(e, &dir).is_err()));
    fs::write(f.at(&dir, "out/app"), "built").unwrap();
    build_again(&f, &e, &m, &dir).1.built_first();
}

/// What rack test says of the only member, and whether anything ran.
fn test_on(f: &Fixture, e: &Env, m: &Machine, dir: &Path, only: Option<&str>, again: bool) -> (Tested, Did) {
    let tested = std::cell::RefCell::new(vec![]);
    let did = on(f, e, m, &|e| *tested.borrow_mut() = test(e, dir, &Pick::Here, false, only, again).unwrap().tested);
    (tested.into_inner().remove(0), did)
}

/// A library with the test wire::is_seven, which the played Bazel's log names too.
fn tested_library(f: &Fixture) -> PathBuf {
    library(f, &format!("{PLAIN}\n#[test]\nfn is_seven() {{\n    assert!(seven() == 7);\n}}\n"))
}

#[test]
fn tests_that_passed_run_again_only_after_a_change_or_when_asked() {
    let f = Fixture::new();
    let (e, m, dir) = (f.env(), machine(), tested_library(&f));
    let (first, did) = test_on(&f, &e, &m, &dir, None, false);
    assert!(did.built && !did.said.contains("tests again") && first.unchanged_since.is_none() && first.tests == ["wire::is_seven"], "{first:?} {did:?}");
    // All of them speak for the one, by its whole name or a part of it, and for all of them.
    for only in [None, Some("wire::is_seven"), Some("seven")] {
        let (there, did) = test_on(&f, &e, &m, &dir, only, false);
        assert!(!did.built && there.unchanged_since.is_some(), "{only:?}: {there:?} {did:?}");
        assert_eq!(Tested { unchanged_since: None, ..there }, first, "{only:?}");
    }
    // A name of none is refused from what is on record.
    let did = on(&f, &e, &m, &|e| want_code("no such test", test(e, &dir, &Pick::Here, false, Some("eight"), false), Code::InvalidArgument, "no test of wire has eight in its name; there is: wire::is_seven"));
    assert!(!did.built, "{did:?}");
    let (again, did) = test_on(&f, &e, &m, &dir, None, true);
    assert!(did.built && again.unchanged_since.is_none() && !did.said.contains("tests again"), "{did:?}");
    assert!(!test_on(&f, &e, &m, &dir, None, false).1.built);

    let source = dir.join("src/lib.rt");
    let edit = || fs::write(&source, fs::read_to_string(&source).unwrap() + "\n").unwrap();
    edit();
    let (_, did) = test_on(&f, &e, &m, &dir, Some("seven"), false);
    assert!(did.built && did.said.contains("tests again: src/lib.rt has changed"), "{did:?}");
    // Some tests speak for the same name, and for no other and not for all.
    assert!(!test_on(&f, &e, &m, &dir, Some("seven"), false).1.built);
    assert!(test_on(&f, &e, &m, &dir, Some("is_seven"), false).1.built);
    assert!(test_on(&f, &e, &m, &dir, None, false).1.built);
    // What passed of all of them stays when some of them pass again.
    test_on(&f, &e, &m, &dir, Some("seven"), true);
    assert!(!test_on(&f, &e, &m, &dir, None, false).1.built);
    // Neither takes what the other left: a build is not tested, and what the tests built is no build.
    assert!(build_again(&f, &e, &m, &dir).1.built);
    edit();
    build_again(&f, &e, &m, &dir);
    assert!(test_on(&f, &e, &m, &dir, None, false).1.built);
}

// A test that is seen to fail does not go on passing from the record, whoever saw it; what says nothing of it changes nothing.
#[test]
fn a_failure_takes_back_that_the_tests_passed() {
    let f = Fixture::new();
    let (e, m, dir) = (f.env(), machine(), tested_library(&f));
    let failing = |fails| Machine { bazel: Played { fails, ..m.bazel.clone() }, ..m.clone() };
    let proof = |target| Fails::Action(target, "RattleTheorem");
    type Command = fn(&Env, &Path) -> Result<()>;
    let all: Command = |e, dir| test(e, dir, &Pick::Here, false, None, true).map(drop);
    let named: Command = |e, dir| test(e, dir, &Pick::Here, false, Some("seven"), true).map(drop);
    let verify: Command = |e, dir| verify(e, dir, &Pick::Here, false, None).map(drop);
    test_on(&f, &e, &m, &dir, None, false);
    for (what, command, fails, taken_back) in [
        ("a test fails", all, Fails::Test, true),
        ("one by its name fails", named, Fails::Test, true),
        ("a proof fails in rack verify", verify, proof("//:wire"), true),
        ("a proof of a test fails in rack verify", verify, proof("//:wire_test"), true),
        ("memory runs out", all, Fails::ShortOfMemory("//:wire", "RattleTheorem"), false),
        ("the run is cancelled", all, Fails::Cancelled, false),
    ] {
        on(&f, &e, &failing(fails), &|e| assert!(command(e, &dir).is_err(), "{what}"));
        let (_, did) = test_on(&f, &e, &m, &dir, None, false);
        assert_eq!(did.built, taken_back, "{what}: {did:?}");
    }
    // Nor is the record another user's, or another place's.
    let theirs = f.temp("theirs");
    fs::rename(&dir, &theirs).unwrap();
    assert!(test_on(&f, &e, &m, &theirs, None, false).1.built);
}

// What an imported result proved for the tests is not known from the run itself, in which the project's code ran: every one
// that was at hand counts.
#[test]
fn removing_an_imported_result_takes_back_the_tests_that_had_it_at_hand() {
    let f = Fixture::new();
    let (e, m, dir) = (f.env(), machine(), tested_library(&f));
    let inst = f.manager.use_toolchain(&Cancel::new(), "0.1.0").unwrap();
    let (toolchain, mut able) = (inst.record.archive_sha256.clone(), inst.manifest.clone());
    inst.release().unwrap();
    able.bazel.build_flags = vec!["--define=reuse=off".into()];
    let (file, data) = (f.temp("results"), record(&key(1), b"proved"));
    bundle(&file, &[index(&toolchain, &[(key(1), &data)]), (format!("{}.tar", key(1)), data.clone())]);
    proofs_import(&e, &file, None).unwrap();
    let reusing = Reusing::start(&e, &able, &toolchain, rack_project::Purpose::Test).unwrap().unwrap();
    let at_hand = reusing.imported_at_hand().unwrap();
    assert_eq!(at_hand, BTreeMap::from([(key(1), rack_project::sha256(&data))]));
    drop(reusing);

    test_on(&f, &e, &m, &dir, None, false);
    change_record(&f, |r| r.imported = at_hand.clone());
    assert!(!test_on(&f, &e, &m, &dir, None, false).1.built);
    proofs_remove(&e, true).unwrap();
    let (_, did) = test_on(&f, &e, &m, &dir, None, false);
    assert!(did.built && did.said.contains("tests again: an imported proof result that was at hand is no longer kept"), "{did:?}");
}

#[test]
fn a_can_that_fails_its_checks_takes_the_librarys_build_back() {
    let f = Fixture::new();
    let (e, m, dir) = (f.env(), Machine::default(), library(&f, PLAIN));
    let prepare = |fails, code| {
        let m = Machine { bazel: Played { fails, ..Played::default() }, ..Machine::default() };
        on(&f, &e, &m, &|e| want_code("a library that fails", can_prepare(e, &dir, &[], &f.temp("prepared")), code, ""));
    };
    build_on(&f, &e, &m, &dir);
    prepare(Fails::Bazel, Code::BuildFailed);
    build_again(&f, &e, &m, &dir).1.nothing_built();
    prepare(Fails::Action("//:wire", "RattleTheorem"), Code::ProofFailed);
    build_again(&f, &e, &m, &dir).1.built_first();
}

#[test]
fn a_change_of_any_file_of_the_project_builds_again() {
    let f = Fixture::new();
    let (e, m, dir) = (f.env(), machine(), app(&f));
    let write = |file: &str, text: &str| {
        fs::create_dir_all(dir.join(file).parent().unwrap()).unwrap();
        fs::write(dir.join(file), text).unwrap();
    };
    build_on(&f, &e, &m, &dir);
    for file in ["src/main.rt", "specs/Lib.antt", "proofs/Lib.antt"] {
        let was = fs::read_to_string(dir.join(file)).unwrap();
        write(file, &format!("{was}\n"));
        run_on(&f, &e, &m, &dir).built_since(&format!("{file} has changed"));
        run_on(&f, &e, &m, &dir).used_what_is_there();
    }
    write("proofs/More.antt", "");
    write("proofs/Most.antt", "");
    run_on(&f, &e, &m, &dir).built_since("proofs/More.antt is new, and 1 more");
    fs::remove_file(dir.join("proofs/More.antt")).unwrap();
    run_on(&f, &e, &m, &dir).built_since("proofs/More.antt is gone");
    // A remark needs no new lock, and changes the bytes that Bazel reads.
    let toml = fs::read_to_string(dir.join("rack.toml")).unwrap();
    write("rack.toml", &format!("{toml}# a remark\n"));
    run_on(&f, &e, &m, &dir).built_since("rack.toml has changed");
    // What is no input of a build is none of a run's.
    write("README.md", "read me");
    run_on(&f, &e, &m, &dir).used_what_is_there();
}

#[test]
fn another_lock_toolchain_option_or_rack_builds_again() {
    let f = Fixture::new();
    let (e, m, dir) = (f.env(), machine(), app(&f));
    build_on(&f, &e, &m, &dir);

    // The same lock in other bytes: that they mean the same is not for rack run to say.
    let lock = dir.join("rack.lock");
    fs::write(&lock, format!("{}\n", fs::read_to_string(&lock).unwrap())).unwrap();
    run_on(&f, &e, &m, &dir).built_since("rack.lock has changed");

    // Bazel only orders its steps by the memory that it plans for.
    let less = Env { memory_mb: e.memory_mb / 2, ..f.env() };
    run_on(&f, &less, &m, &dir).used_what_is_there();
    // On another machine, or in another cgroup, a build has other bounds, and what it makes is the same.
    let small = Env { limits: e.limits.within(12 << 30, None), ..f.env() };
    run_on(&f, &small, &m, &dir).used_what_is_there();
    let more = Env { jobs: e.jobs + 1, ..f.env() };
    run_on(&f, &more, &m, &dir).built_since("the build's options have changed");
    run_on(&f, &e, &m, &dir).built_since("the build's options have changed");
    let limits = Env { limits: rack_bazel::Limits { pids: Some(9), timeout: None, ..e.limits }, ..f.env() };
    run_on(&f, &limits, &m, &dir).used_what_is_there();

    change_record(&f, |r| r.inputs.toolchain = "0".repeat(64));
    run_on(&f, &e, &m, &dir).built_since("the toolchain has changed");
    change_record(&f, |r| r.inputs.rack = "0.0.1".into());
    run_on(&f, &e, &m, &dir).built_since("rack 0.0.1 built app, and this is ");
    run_on(&f, &e, &m, &dir).used_what_is_there();
}

#[test]
fn a_program_that_was_changed_is_never_started() {
    let f = Fixture::new();
    let (e, m, dir) = (f.env(), machine(), app(&f));
    let program = f.at(&dir, "out/app");
    build_on(&f, &e, &m, &dir);
    // run_on sees that what is started is what the build made.
    fs::write(&program, "built!").unwrap();
    run_on(&f, &e, &m, &dir).built_since("app is not as it was built");
    fs::remove_file(&program).unwrap();
    run_on(&f, &e, &m, &dir).built_since("app is not as it was built");
    // A link to a file that would do is no file that a build left.
    fs::rename(&program, dir.join("elsewhere")).unwrap();
    std::os::unix::fs::symlink(dir.join("elsewhere"), &program).unwrap();
    run_on(&f, &e, &m, &dir).built_since("app is not as it was built");
}

#[test]
fn a_file_that_changes_during_the_build_is_not_taken_for_built() {
    let f = Fixture::new();
    let (e, dir) = (f.env(), app(&f));
    let source = dir.join("src/main.rt");
    build_on(&f, &e, &Machine { edits: Some(source), ..machine() }, &dir);
    run_on(&f, &e, &machine(), &dir).built_since("src/main.rt has changed");
}

// What somebody else's project brings in its .rack, the program and any record of it, counts for nothing.
#[test]
fn a_project_from_elsewhere_is_built_here_first() {
    let f = Fixture::new();
    let (e, m, dir) = (f.env(), machine(), app(&f));
    build_on(&f, &e, &m, &dir);
    let theirs = f.temp("theirs");
    fs::rename(&dir, &theirs).unwrap();
    let made = record_file(&f).parent().unwrap().parent().unwrap().to_path_buf();
    for file in ["out/app", "builds/app.build.json"] {
        let to = theirs.join(".rack").join(file);
        fs::create_dir_all(to.parent().unwrap()).unwrap();
        fs::copy(made.join(file), to).unwrap();
    }
    // Another place, with this user's own record of the old one.
    run_on(&f, &e, &m, &theirs).built_first();
    // The same place, on the machine of a user who built nothing.
    rack_project::remove_tree(&f.manager.dirs.homes().projects).unwrap();
    run_on(&f, &e, &m, &theirs).built_first();
    // A record under this project's name that is of another.
    let here = record_file(&f);
    let of_another = app(&f);
    build_on(&f, &e, &m, &of_another);
    let other = record_files(&f).into_iter().find(|p| *p != here).unwrap();
    fs::copy(&other, &here).unwrap();
    run_on(&f, &e, &m, &theirs).built_first();
}

#[test]
fn a_damaged_record_is_none_and_the_store_is_the_users_alone() {
    use std::os::unix::fs::PermissionsExt;
    let f = Fixture::new();
    let (e, m, dir) = (f.env(), machine(), app(&f));
    build_on(&f, &e, &m, &dir);
    let mode = |p: &Path| fs::metadata(p).unwrap().permissions().mode() & 0o777;
    assert_eq!((mode(record_file(&f).parent().unwrap()), mode(&record_file(&f))), (0o700, 0o600));
    let whole = fs::read_to_string(record_file(&f)).unwrap();
    // Still a record in form, of another program than was built.
    let digest = rack_project::sha256(b"built");
    assert!(whole.contains(&digest));
    for harmed in [whole.replace(&digest, &rack_project::sha256(b"other")), whole[..whole.len() / 2].to_string()] {
        fs::write(record_file(&f), harmed).unwrap();
        run_on(&f, &e, &m, &dir).built_first();
        run_on(&f, &e, &m, &dir).used_what_is_there();
    }
}

#[test]
fn removing_an_imported_result_takes_back_what_was_built_on_it() {
    let f = Fixture::new();
    let (e, m, dir) = (f.env(), machine(), app(&f));
    build_on(&f, &e, &m, &dir);
    let inst = f.manager.use_toolchain(&Cancel::new(), "0.1.0").unwrap();
    let toolchain = inst.record.archive_sha256.clone();
    let mut able = inst.manifest.clone();
    inst.release().unwrap();
    able.bazel.build_flags = vec!["--define=reuse=off".into()];

    let import = |theorem: &[u8]| {
        let (file, data) = (f.temp("results"), record(&key(1), theorem));
        bundle(&file, &[index(&toolchain, &[(key(1), &data)]), (format!("{}.tar", key(1)), data.clone())]);
        proofs_import(&e, &file, None).unwrap();
        rack_project::sha256(&data)
    };
    let digest = import(b"proved");
    // What a build says that it took.
    let reusing = Reusing::start(&e, &able, &toolchain, rack_project::Purpose::Build).unwrap().unwrap();
    let export = f.temp("export");
    for (step, origin, n) in [("app", "imported", 1), ("core", "own", 2)] {
        let left = export.join(rack_bazel::GATHERED).join(format!("{step}.theorem.record"));
        fs::create_dir_all(&left).unwrap();
        fs::write(left.join(format!("{}.taken", key(n))), format!("/given/{origin}\n")).unwrap();
    }
    let (_, took) = reusing.finish(&export, true).unwrap().unwrap();
    assert_eq!(took, BTreeMap::from([(key(1), digest)]));

    let on_it = || change_record(&f, |r| r.imported = took.clone());
    on_it();
    run_on(&f, &e, &m, &dir).used_what_is_there();
    // Another result under the same key is not the one that was taken.
    proofs_remove(&e, true).unwrap();
    import(b"proved otherwise");
    run_on(&f, &e, &m, &dir).built_since("an imported proof result that it took is no longer kept");
    on_it();
    proofs_remove(&e, true).unwrap();
    run_on(&f, &e, &m, &dir).built_since("an imported proof result that it took is no longer kept");
}

// rack proofs export gives the results of each member's last build. Where one is no longer kept, the next build is made,
// since that is what the error asks for.
#[test]
fn an_export_that_lacks_a_result_has_the_next_build_made() {
    let f = Fixture::new();
    let (e, m, dir) = (f.env(), machine(), app(&f));
    build_on(&f, &e, &m, &dir);
    let inst = f.manager.use_toolchain(&Cancel::new(), "0.1.0").unwrap();
    let toolchain = inst.record.archive_sha256.clone();
    inst.release().unwrap();
    let (file, one, two) = (f.temp("results"), record(&key(1), b"one"), record(&key(2), b"two"));
    bundle(&file, &[index(&toolchain, &[(key(1), &one), (key(2), &two)]), (format!("{}.tar", key(1)), one.clone()), (format!("{}.tar", key(2)), two.clone())]);
    proofs_import(&e, &file, None).unwrap();
    let report = |n| Report { schema: 1, toolchain_archive_sha256: toolchain.clone(), steps: vec![Step { step: format!("//:{n}.theorem"), key: key(n), taken: None }], not_proved: vec![], tests_not_proved: vec![] };
    let last = |n| fs::write(f.at(&dir, "reports").join(REPORT), serde_json::to_vec(&report(n)).unwrap()).unwrap();
    // The last build was of one part, and an earlier one, still in use, of the other.
    last(1);
    change_record(&f, |r| {
        let Of::Build(Artifacts { proofs, .. }) = &mut r.of else { panic!("{r:?}") };
        *proofs = Some(report(2));
    });
    assert_eq!(proofs_export(&e, &dir, &f.temp("both")).unwrap().records, 2);
    build_again(&f, &e, &m, &dir).1.nothing_built();

    proofs_remove(&e, false).unwrap();
    last(2);
    want_code("a result that is gone", proofs_export(&e, &dir, &f.temp("none")), Code::CacheMiss, "run `rack build`, then export again");
    build_again(&f, &e, &m, &dir).1.built_first();
}

#[test]
fn a_program_that_never_starts_holds_the_project_to_its_end() {
    let f = Fixture::new();
    let (e, m, dir) = (f.env(), machine(), app(&f));
    build_on(&f, &e, &m, &dir);
    let home = f.at(&dir, "");
    let m = Machine { never_starts: Some(home.clone()), ..m };
    on(&f, &e, &m, &|e| {
        let sink: Arc<Mutex<Vec<u8>>> = Default::default();
        want_code("a program that never starts", run(e, &dir, &Pick::Here, false, &[], sink.clone(), sink), Code::Internal, "the sandbox could not start app (status 125)");
    });
    assert!(staged_from(&home) == 0 && is_free(&home));
}

/// Bazel as it answers for the workspace of floor, mid and app, and aside, which none of them uses.
#[derive(Clone)]
struct OfMembers(Machine);

impl Confine for OfMembers {
    fn run(&self, cancel: &Cancel, spec: &Spec) -> Result<RunResult> {
        if spec.announce.is_some() {
            return self.0.run(cancel, spec);
        }
        let write = |rel: String, body: &str| {
            let path = spec.export_dir.as_ref().unwrap().join(rel);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, body).unwrap();
        };
        if spec.command.iter().any(|w| w == "mod") {
            let node = |name: &str, below: serde_json::Value| serde_json::json!({"key": format!("{name}@_"), "name": name, "dependencies": below});
            let again = |name: &str| serde_json::json!({"key": format!("{name}@_"), "name": name, "unexpanded": true});
            let rattle = node("rattle", serde_json::json!([]));
            let floor = node("can.floor", serde_json::json!([rattle]));
            let mid = node("can.mid", serde_json::json!([floor, again("rattle")]));
            let app = node("can.app", serde_json::json!([mid, again("rattle")]));
            let aside = node("can.aside", serde_json::json!([again("rattle")]));
            let graph = serde_json::json!({"key": "<root>", "name": "", "dependencies": [app, aside, again("can.floor"), again("can.mid"), again("rattle")]});
            spec.stdout.as_ref().unwrap().lock().unwrap().write_all(graph.to_string().as_bytes()).unwrap();
            return Ok(RunResult::default());
        }
        self.0.bazel.ran.lock().unwrap().push("build".into());
        let tests = spec.command.iter().filter(|w| w.ends_with("_test") && spec.command.iter().any(|w| w == "test"));
        let passed: String = tests.map(|t| format!("{{\"id\":{{\"testSummary\":{{\"label\":\"{t}\"}}}},\"testSummary\":{{\"overallStatus\":\"PASSED\"}}}}\n")).collect();
        for log in &spec.logs {
            write(format!("logs/{log}"), &if log == rack_bazel::EVENTS_LOG { format!("{passed}{{\"id\":{{}},\"finished\":{{}}}}\n") } else { "ok      it::holds\n1 passed, 0 failed\n".into() });
        }
        spec.results.iter().for_each(|r| write(format!("results/{r}"), "built"));
        Ok(RunResult::default())
    }
}

// The program of a workspace rests on the members that it uses, and not on the others' sources, however it was built.
#[test]
fn a_workspaces_program_is_built_again_for_the_members_that_it_uses() {
    let f = Fixture::new();
    let top = workspace(&f.temp("ws"));
    let wait = rack_project::Wait { limit: f.manager.lock_wait, progress: &Default::default(), stop: &|| false };
    rack_project::init_member(&top, &top, "aside", "lib", &generation_toolchain("0.1.0"), None, &f.manager.dirs.homes(), wait).unwrap();
    lock_members(&f, &top);
    let m = OfMembers(machine());
    let sandbox = || Ok(Box::new(m.clone()) as Box<dyn Confine>);
    let e = Env { sandbox: &sandbox, ..f.env() };
    let did = |go: &dyn Fn()| {
        m.0.bazel.ran.lock().unwrap().clear();
        f.progress.lock().unwrap().clear();
        go();
        Did { built: !m.0.bazel.ran.lock().unwrap().is_empty(), said: f.said() }
    };
    let run_app = || {
        did(&|| {
            let sink: Arc<Mutex<Vec<u8>>> = Default::default();
            assert_eq!(run(&e, &top, &Pick::Member("app".into()), false, &[], sink.clone(), sink).unwrap().status, 0);
        })
    };
    let add = |file: &str| {
        let was = fs::read_to_string(top.join(file)).unwrap();
        fs::write(top.join(file), format!("{was}\n")).unwrap();
    };
    assert!(did(&|| drop(build(&e, &top, &Pick::All, false).unwrap())).built);
    run_app().used_what_is_there();
    add("crates/a/src/lib.rt");
    run_app().built_since("crates/a/src/lib.rt has changed");
    run_app().used_what_is_there();
    add("app/src/main.rt");
    run_app().built_since("app/src/main.rt has changed");
    // A member that the program does not use, and then its rack.toml, from which the graph is resolved.
    add("aside/src/lib.rt");
    run_app().used_what_is_there();
    add("aside/rack.toml");
    run_app().built_since("aside/rack.toml has changed");
    // The lock of a workspace lies beside its members, and is staged with none of them.
    add("rack.lock");
    run_app().built_since("rack.lock has changed");
    run_app().used_what_is_there();

    // rack build makes the members that changed, and those that use them, and no other.
    let order = rack_project::locate(&top).unwrap().read().unwrap().order;
    let build_all = || {
        let all = std::cell::RefCell::new(vec![]);
        let did = did(&|| *all.borrow_mut() = build(&e, &top, &Pick::All, false).unwrap().built);
        let all = all.into_inner();
        assert_eq!(all.iter().map(|b| b.name.clone()).collect::<Vec<_>>(), order, "each member once, in their order");
        assert!(all.iter().all(|b| b.artifact_path.exists()));
        let mut made: Vec<String> = all.into_iter().filter(|b| b.unchanged_since.is_none()).map(|b| b.name).collect();
        made.sort();
        (made, did)
    };
    build_all();
    let (made, did) = build_all();
    assert!(made.is_empty() && !did.built, "{made:?} {did:?}");
    add("aside/src/lib.rt");
    let (made, did) = build_all();
    assert!(made == ["aside"] && did.said.contains("builds aside again: aside/src/lib.rt has changed"), "{made:?} {did:?}");
    add("crates/a/src/lib.rt");
    assert_eq!(build_all().0, ["app", "floor", "mid"]);
    assert!(build_all().0.is_empty());

    // So does rack test.
    let test_all = || {
        let all = test(&e, &top, &Pick::All, false, None, false).unwrap().tested;
        assert_eq!(all.iter().map(|t| t.name.clone()).collect::<Vec<_>>(), order, "each member once, in their order");
        let mut ran: Vec<String> = all.into_iter().filter(|t| t.unchanged_since.is_none()).map(|t| t.name).collect();
        ran.sort();
        ran
    };
    assert_eq!(test_all(), ["app", "aside", "floor", "mid"]);
    assert!(test_all().is_empty());
    add("aside/src/lib.rt");
    assert_eq!(test_all(), ["aside"]);
    assert!(test_all().is_empty());
}
