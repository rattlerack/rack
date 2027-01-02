//! rack's staged builds and tests on the real toolchain.
//!
//! The test binary is the sandbox's init too, as rack's executable is: started with
//! INIT_COMMAND, it runs the init. Otherwise it runs the tests its arguments name, by substring,
//! or exactly with --exact. They run only when RACK_SUPPORTED_HOST=1 says they run on a supported
//! host (which rack doctor passes, started as the only process of a delegated cgroup scope)
//! and RACK_TEST_TOOLCHAIN names an unpacked toolchain folder, and are skipped otherwise. The one that installs a toolchain needs its archive
//! in place of that, in RACK_TEST_ARCHIVE. Those of a build script at the registry need no toolchain: what they check comes before one is used.

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use rack_bazel::{REGISTRY_LIMITS, Confine, Limits, Sandbox};
use rack_failure::{Code, Failure};
use rack_project::Workspace;
use rack_registry::Roots;
use rack_registrytest::{Home, Library, Outcome, Test, fixtures, run_tests};
use rack_schema::{Manifest, CanRecord, ToolchainManifest, Time};
use rack_transport::Cancel;
use rack_workflow::{Quick, Staged, Trial, StagedRun, build_staged, check_staged, library_outputs, resolve, test_staged};

fn main() {
    let args: Vec<String> = std::env::args().collect();
    if args.get(1).map(String::as_str) == Some(rack_bazel::INIT_COMMAND) {
        std::process::exit(rack_bazel::init(&args[2..]));
    }
    if args.get(1).map(String::as_str) == Some(PREPARE_HERE) {
        let (s, toolchain_dir, toolchain) = real_toolchain().unwrap();
        let dir = PathBuf::from(&args[2]);
        let m = rack_project::read_manifest(&dir).unwrap();
        quick(&s, &staged(&dir, &m, &toolchain_dir, &toolchain, vec![], None), Path::new(&args[3]), None).0.unwrap();
        return;
    }
    let tests: [Test; 29] = [
        ("bazel_selects_what_rack_does", bazel_selects_what_rack_does),
        ("bazel_selects_what_rack_does_for_a_workspace", bazel_selects_what_rack_does_for_a_workspace),
        ("a_build_script_reaches_nothing_at_the_registry", a_build_script_reaches_nothing_at_the_registry),
        ("a_build_script_leaves_plain_files_and_no_more_than_so_many", a_build_script_leaves_plain_files_and_no_more_than_so_many),
        ("a_new_library_takes_specs_of_its_own", a_new_library_takes_specs_of_its_own),
        ("a_new_library_may_have_a_function_that_panics", a_new_library_may_have_a_function_that_panics),
        ("a_library_over_c_is_linked_without_a_test", a_library_over_c_is_linked_without_a_test),
        ("a_program_calls_the_c_that_its_build_script_compiled", a_program_calls_the_c_that_its_build_script_compiled),
        ("a_build_that_fills_its_scratch_decides_nothing", a_build_that_fills_its_scratch_decides_nothing),
        ("a_check_that_fills_its_scratch_decides_nothing", a_check_that_fills_its_scratch_decides_nothing),
        ("a_member_is_proved_without_the_tests_below", a_member_is_proved_without_the_tests_below),
        ("a_step_that_a_signal_ended_decides_nothing", a_step_that_a_signal_ended_decides_nothing),
        ("a_name_runs_its_tests_with_every_proof_checked", a_name_runs_its_tests_with_every_proof_checked),
        ("a_name_changes_nothing_that_is_built", a_name_changes_nothing_that_is_built),
        ("a_slow_test_goes_on_and_is_named", a_slow_test_goes_on_and_is_named),
        ("a_limit_that_stops_a_build_or_check_is_named", a_limit_that_stops_a_build_or_check_is_named),
        ("a_library_without_tests_is_built_as_one", a_library_without_tests_is_built_as_one),
        ("tests_pass_only_with_the_shipped_crate_proved", tests_pass_only_with_the_shipped_crate_proved),
        ("quick_check_of_a_crate_without_tests", quick_check_of_a_crate_without_tests),
        ("a_can_of_the_tests_left_out_costs_no_verdict", a_can_of_the_tests_left_out_costs_no_verdict),
        ("const_eval_takes_another_cans_layout", const_eval_takes_another_cans_layout),
        ("a_failure_says_what_the_crate_lacks", a_failure_says_what_the_crate_lacks),
        ("a_large_crate_is_proved_with_few_threads", a_large_crate_is_proved_with_few_threads),
        ("quick_check_of_a_program_with_cans", quick_check_of_a_program_with_cans),
        ("quick_check_survives_a_kill", quick_check_survives_a_kill),
        ("quick_check_finds_what_a_build_would", quick_check_finds_what_a_build_would),
        ("quick_check_reads_only_what_it_checked", quick_check_reads_only_what_it_checked),
       ("diamond_resolves_builds_and_tests", diamond_resolves_builds_and_tests), ("library_proofs_and_tests", library_proofs_and_tests)];
    run_tests(&tests);
}

/// The sandbox and the unpacked toolchain these tests build with, on the supported host of section
/// 1.3. There, a sandbox that cannot be made is a failure, not a skip.
fn real_toolchain() -> Result<(Sandbox, PathBuf, ToolchainManifest), String> {
    if std::env::var("RACK_SUPPORTED_HOST").as_deref() != Ok("1") {
        return Err("needs a supported host: run with RACK_SUPPORTED_HOST=1 in a delegated scope (systemd-run --user --scope -p Delegate=yes)".into());
    }
    let Some(dir) = std::env::var_os("RACK_TEST_TOOLCHAIN") else {
        return Err("needs an unpacked toolchain: set RACK_TEST_TOOLCHAIN to its folder".into());
    };
    let s = Sandbox::new(&std::env::temp_dir().join("rack-scratches")).unwrap_or_else(|e| panic!("the supported host cannot make a sandbox: {e}"));
    let dir = PathBuf::from(dir);
    let m = ToolchainManifest::parse(&fs::read(dir.join(rack_schema::TOOLCHAIN_MANIFEST_NAME)).unwrap()).unwrap();
    Ok((s, dir, m))
}

/// Section 11's build limits, scaled to a test host.
fn test_limits() -> Limits {
    Limits { memory_bytes: Some(12 << 30), cpus: Some(4), timeout: Some(Duration::from_secs(20 * 60)), ..REGISTRY_LIMITS }
}

/// The fixture libraries' archives in a cache folder, with their releases.
fn fixture_cans(home: &Home, toolchain_id: &str) -> (PathBuf, Vec<CanRecord>) {
    let cas = home.path().join("cas");
    fs::create_dir_all(cas.join("sha256")).unwrap();
    let mut records = Vec::new();
    for l in fixtures(toolchain_id, "0.9.0") {
        let archive = l.archive().unwrap();
        let r = l.record(&archive, Time::now());
        fs::write(cas.join("sha256").join(&r.archive.sha256), archive).unwrap();
        records.push(r);
    }
    (cas, records)
}

/// A project from the templates with these dependencies and, when given, this src/main.rt or
/// src/lib.rt.
fn new_project(home: &Home, toolchain: &ToolchainManifest, name: &str, kind: &str, deps: &BTreeMap<String, String>, source: &str) -> (PathBuf, Manifest) {
    let dir = rack_project::init(home.path(), name, kind, toolchain).unwrap().path;
    let mut m = rack_project::read_manifest(&dir).unwrap();
    // rack init writes const-eval. What a test says of it is the test's own.
    m.const_eval = false;
    m.dependencies = deps.clone();
    fs::write(dir.join(rack_project::MANIFEST_FILE), m.text()).unwrap();
    fs::write(dir.join(rack_project::MODULE_FILE), rack_project::generate_module(&m, toolchain).unwrap()).unwrap();
    if !source.is_empty() {
        fs::write(dir.join(if kind == "lib" { "src/lib.rt" } else { "src/main.rt" }), source).unwrap();
    }
    write_build(&dir, &m);
    (dir, m)
}

/// Writes the BUILD.bazel that rack lock would for the project's sources as they are.
fn write_build(dir: &Path, m: &Manifest) {
    let shown = rack_project::project_shows(dir).unwrap();
    fs::write(dir.join(rack_project::BUILD_FILE), rack_project::generate_build(m, shown).unwrap()).unwrap();
}

fn staged(dir: &Path, m: &Manifest, toolchain_dir: &Path, toolchain: &ToolchainManifest, releases: Vec<rack_registry::Release>, cas: Option<PathBuf>) -> Staged {
    Staged {
        top: dir.into(),
        state: dir.join(".rack"),
        workspace: Workspace::alone(m.clone(), vec![]).unwrap(),
        targets: vec![m.name.clone()],
        toolchain_dir: toolchain_dir.into(),
        toolchain: toolchain.clone(),
        releases,
        cas_dir: cas,
        jobs: 3,
        memory_mb: 8000,
        limits: test_limits(),
        overrides: BTreeMap::new(),
        traced: None,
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
            whose: Default::default(),
    }
}

fn diagnostics(r: &Option<StagedRun>) -> String {
    r.as_ref().and_then(|r| r.outcome.as_ref()).map(|o| o.diagnostics.clone()).unwrap_or_default()
}

const DIAMOND_APP: &str = "//! Exits with the level of the base that the graph selected.\n\n#[total]\nfn main() -> u8 {\n    left::left()\n}\n\n#[test]\nfn both_sides_agree() {\n    assert!(left::left() == right::right());\n}\n";

// T04 and T06 on the real toolchain: the diamond resolves to base 1.1.0 (the largest requested
// minimum, not the newest 1.2.0), builds with every proof checked into a program that exits with
// 11, and its tests pass.
fn diamond_resolves_builds_and_tests() -> Outcome {
    let (s, toolchain_dir, toolchain) = real_toolchain()?;
    let home = Home::new("diamond");
    let (cas, records) = fixture_cans(&home, &toolchain.id);
    let deps: BTreeMap<String, String> = [("left", "1.0.0"), ("right", "1.0.0")].iter().map(|(n, v)| (n.to_string(), v.to_string())).collect();
    let (dir, m) = new_project(&home, &toolchain, "app", "bin", &deps, DIAMOND_APP);
    let d = rack_registry::walk(&records, &Roots::project("app", deps.clone()), None).unwrap();
    let releases = d.releases.values().map(|r| rack_registry::Release { record: r.clone(), yanked: false }).collect();
    let st = staged(&dir, &m, &toolchain_dir, &toolchain, releases, Some(cas));
    let cancel = Cancel::new();
    let (run, err) = build_staged(&cancel, &s, &st, &home.path().join("out-build"));
    if let Err(e) = err {
        panic!("build: {e}\n{}", diagnostics(&run));
    }
    let run = run.unwrap();
    let graph: Vec<String> = run.graph.iter().map(|p| rack_registry::key(&p.name, &p.version)).collect();
    assert_eq!(graph.join(" "), "base@1.1.0 left@1.0.0 right@1.0.0");
    assert!(run.artifacts.len() == 1 && run.events_log.is_some(), "artifacts {:?}, events {:?}", run.artifacts, run.events_log);
    let status = std::process::Command::new(&run.artifacts[0].1).status().unwrap();
    assert_eq!(status.code(), Some(11), "the program exited with {status}, want status 11 (base 1.1.0)");
    let (run, err) = test_staged(&cancel, &s, &st, &home.path().join("out-test"));
    if let Err(e) = err {
        panic!("test: {e}\n{}", diagnostics(&run));
    }
    let tests = run.unwrap().outcome.unwrap().tests;
    assert_eq!(tests.get("//:app_test").map(String::as_str), Some("PASSED"), "tests {tests:?}");
    Ok(())
}

/// Releases by name and version, each with what it asks for, as a catalog has them.
type Listed<'a> = Vec<(&'a str, &'a str, &'a [(&'a str, &'a str)])>;

fn asks(of: &[(&str, &str)]) -> BTreeMap<String, String> {
    of.iter().map(|(n, v)| (n.to_string(), v.to_string())).collect()
}

/// The cans that Bazel selects for what `st` stages, of `listed` and of what `records` has too, as its own graph says, each without its build metadata.
/// `resolve` refuses a graph that is not the one that rack selects, so that what comes back is both's.
#[track_caller]
fn selected_by_both(s: &Sandbox, st: Staged, listed: &Listed, mut records: Vec<CanRecord>) -> Vec<String> {
    let any = fixtures(&st.toolchain.id, "0.9.0").remove(0);
    let any = any.record(&any.archive().unwrap(), Time::now());
    records.extend(listed.iter().map(|(name, version, needs)| CanRecord { name: name.to_string(), version: version.to_string(), dependencies: asks(needs), ..any.clone() }));
    let roots = if st.workspace.members.len() == 1 {
        Roots::project(&st.workspace.members[0].manifest.name, st.workspace.members[0].asks())
    } else {
        let member = |m: &rack_project::Member| (m.manifest.name.clone(), rack_registry::RootMember { file: m.folder.clone(), version: m.manifest.version.clone(), dependencies: m.asks() });
        Roots::Members(st.workspace.members.iter().map(member).collect())
    };
    let read = rack_registry::walk(&records, &roots, None).unwrap();
    // `withdrawn` is the one release of these that the registry no longer wants used.
    let releases = read.releases.values().map(|r| rack_registry::Release { record: r.clone(), yanked: r.name == "withdrawn" }).collect();
    let found = resolve(&Cancel::new(), s, &Staged { releases, ..st }).unwrap_or_else(|e| panic!("{e}: {:?}", e.details));
    let graph = rack_registry::parse_graph(&found.graph_json).unwrap();
    let mut of_bazel: Vec<String> = graph.names.keys().filter_map(|k| k.strip_prefix("can.")).filter(|k| !k.ends_with("@_")).map(String::from).collect();
    let mut of_rack: Vec<String> = found.graph.iter().map(|c| rack_registry::key(&c.name, rack_schema::version::bare(&c.version))).collect();
    of_bazel.sort();
    of_rack.sort();
    assert_eq!(of_bazel, of_rack);
    of_bazel
}

// F08: a lock has what rack selects, and a build what Bazel does, so the two have to be one. Each part of this graph is apart from the others, and the last
// ones are drawn.
fn bazel_selects_what_rack_does() -> Outcome {
    let (s, toolchain_dir, toolchain) = real_toolchain()?;
    let home = Home::new("selects");
    let listed: Listed = vec![
        // A diamond: the largest that is asked for, and not the newest.
        ("left", "1.0.0", &[("below", "1.0.0")]), ("right", "1.0.0", &[("below", "1.1.0")]), ("below", "1.0.0", &[]), ("below", "1.1.0", &[]), ("below", "1.2.0", &[]),
        // The end of a chain asks for a later one than the project, which needs another can.
        ("first", "1.0.0", &[("second", "1.0.0")]), ("second", "1.0.0", &[("third", "1.0.0")]), ("third", "1.0.0", &[("late", "1.10.0")]),
        ("late", "1.9.0", &[]), ("late", "1.10.0", &[("later", "1.0.0")]), ("later", "1.0.0", &[]),
        // 1.0.0 of `old` is read and not taken: `dropped` and `withdrawn` are for it alone and not taken either, and `counted` is taken in the version that `dropped` asks for.
        ("old", "1.0.0", &[("counted", "1.5.0"), ("dropped", "1.0.0"), ("withdrawn", "1.0.0")]), ("old", "1.1.0", &[("counted", "1.0.0")]), ("raises", "1.0.0", &[("old", "1.1.0")]),
        ("counted", "1.0.0", &[]), ("counted", "1.5.0", &[]), ("counted", "1.6.0", &[]), ("dropped", "1.0.0", &[("counted", "1.6.0")]), ("withdrawn", "1.0.0", &[]),
        // Pre-releases: numbers by their size, words after numbers and by their letters, fewer parts first, and the release last.
        ("pre_a", "1.0.0", &[("rc", "1.0.0-rc.2"), ("word", "1.0.0-rc.9"), ("case", "1.0.0-RC.2"), ("parts", "1.0.0-alpha"), ("done", "1.0.0-rc.1")]),
        ("pre_b", "1.0.0", &[("rc", "1.0.0-rc.10"), ("word", "1.0.0-rc.a"), ("case", "1.0.0-rc.1"), ("parts", "1.0.0-alpha.1"), ("done", "1.0.0")]),
        ("rc", "1.0.0-rc.2", &[]), ("rc", "1.0.0-rc.10", &[]), ("word", "1.0.0-rc.9", &[]), ("word", "1.0.0-rc.a", &[]), ("case", "1.0.0-RC.2", &[]), ("case", "1.0.0-rc.1", &[]),
        ("parts", "1.0.0-alpha", &[]), ("parts", "1.0.0-alpha.1", &[]), ("done", "1.0.0-rc.1", &[]), ("done", "1.0.0", &[]),
        // Build metadata, which one names and another does not.
        ("meta_a", "1.0.0", &[("meta", "2.0.9")]), ("meta_b", "1.0.0", &[("meta", "2.0.9+zstd.1.5.5")]), ("meta_c", "1.0.0", &[("meta", "2.0.8+zstd.1.6.0")]), ("meta", "2.0.9+zstd.1.5.5", &[]), ("meta", "2.0.8+zstd.1.6.0", &[]),
        // What the crate, its tests and its build script each ask for.
        ("shared", "1.0.0", &[]), ("shared", "1.2.0", &[]), ("shared", "1.3.0", &[]), ("of_tests", "1.0.0", &[("shared", "1.2.0")]), ("of_script", "1.0.0", &[]),
    ];
    let direct = [("left", "1.0.0"), ("right", "1.0.0"), ("first", "1.0.0"), ("late", "1.9.0"), ("old", "1.0.0"), ("raises", "1.0.0"), ("pre_a", "1.0.0"), ("pre_b", "1.0.0"), ("meta_a", "1.0.0"), ("meta_b", "1.0.0"), ("meta_c", "1.0.0"), ("shared", "1.0.0")];
    let mut want: Vec<String> = [
        "below@1.1.0", "case@1.0.0-rc.1", "counted@1.6.0", "done@1.0.0", "first@1.0.0", "late@1.10.0", "later@1.0.0", "left@1.0.0", "meta@2.0.9", "meta_a@1.0.0", "meta_b@1.0.0", "meta_c@1.0.0", "of_script@1.0.0", "of_tests@1.0.0", "old@1.1.0",
        "parts@1.0.0-alpha.1", "pre_a@1.0.0", "pre_b@1.0.0", "raises@1.0.0", "rc@1.0.0-rc.10", "right@1.0.0", "second@1.0.0", "shared@1.3.0", "third@1.0.0", "word@1.0.0-rc.a",
    ].map(String::from).into();
    want.sort();

    // Twelve graphs of five cans each, in four versions, each of which asks for some of the cans after it. What is drawn is the same in every run.
    let mut state = 20_270_102u64;
    let mut draw = |n: usize| {
        state = state.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
        (state >> 33) as usize % n
    };
    const DRAWN: [&str; 4] = ["1.0.0", "1.2.0", "1.10.0", "1.11.0-rc.1"];
    let name = |graph: usize, can: usize| format!("drawn_{graph}_{can}");
    let (mut drawn, mut direct) = (vec![], asks(&direct));
    let any = fixtures(&toolchain.id, "0.9.0").remove(0);
    let any = any.record(&any.archive().unwrap(), Time::now());
    for graph in 0..12 {
        for can in 0..5 {
            for version in DRAWN {
                // Only the last can of each is asked for in its pre-release, and by all who ask: who names none takes none.
                let mut needs = BTreeMap::new();
                for n in can + 1..5 {
                    if draw(2) == 0 {
                        let asked = DRAWN[draw(3)];
                        needs.insert(name(graph, n), if n == 4 { DRAWN[3] } else { asked }.to_string());
                    }
                }
                drawn.push(CanRecord { name: name(graph, can), version: version.into(), dependencies: needs, ..any.clone() });
            }
        }
        direct.insert(name(graph, 0), DRAWN[draw(3)].into());
        direct.insert(name(graph, 1), DRAWN[draw(3)].into());
    }

    let (dir, mut m) = new_project(&home, &toolchain, "app", "bin", &direct, "");
    m.test_dependencies = asks(&[("of_tests", "1.0.0")]);
    m.build_dependencies = asks(&[("shared", "1.3.0"), ("of_script", "1.0.0")]);
    fs::write(dir.join(rack_project::MANIFEST_FILE), m.text()).unwrap();
    fs::write(dir.join(rack_project::MODULE_FILE), rack_project::generate_module(&m, &toolchain).unwrap()).unwrap();
    let got = selected_by_both(&s, staged(&dir, &m, &toolchain_dir, &toolchain, vec![], None), &listed, drawn);
    let (drawn, named): (Vec<String>, Vec<String>) = got.into_iter().partition(|k| k.starts_with("drawn_"));
    assert_eq!(named, want);
    assert!(drawn.len() > 30 && drawn.len() < 60, "every can that is drawn is taken, or hardly one: {drawn:?}");
    Ok(())
}

// The same for members that use each other, for a can that needs a member, and for what the members' tests and build scripts ask for.
fn bazel_selects_what_rack_does_for_a_workspace() -> Outcome {
    let (s, toolchain_dir, toolchain) = real_toolchain()?;
    let home = Home::new("selects-members");
    let top = home.path().join("ws");
    fs::create_dir_all(&top).unwrap();
    for (name, of_crate, of_tests, of_script) in [
        ("gauge", &[("below", "1.0.0")][..], &[("of_tests", "1.0.0")][..], &[][..]),
        ("floor", &[("gauge", "0.1.0"), ("old", "1.0.0")], &[], &[("below", "1.1.0")]),
        ("mid", &[("floor", "0.1.0"), ("over", "1.0.0")], &[("old", "1.1.0")], &[]),
    ] {
        let (made, mut m) = new_project(&home, &toolchain, name, "lib", &asks(of_crate), "");
        (m.test_dependencies, m.build_dependencies) = (asks(of_tests), asks(of_script));
        fs::write(made.join(rack_project::MANIFEST_FILE), m.text()).unwrap();
        fs::write(made.join(rack_project::MODULE_FILE), rack_project::generate_module(&m, &toolchain).unwrap()).unwrap();
        fs::rename(made, top.join(name)).unwrap();
    }
    fs::write(top.join(rack_project::WORKSPACE_FILE), "schema = 1\nmembers = [\"floor\", \"gauge\", \"mid\"]\n").unwrap();
    let workspace = rack_project::locate(&top).unwrap().read().unwrap();
    let listed: Listed = vec![
        ("below", "1.0.0", &[]), ("below", "1.1.0", &[]), ("below", "1.2.0", &[]), ("of_tests", "1.0.0", &[("below", "1.0.0")]),
        ("old", "1.0.0", &[("dropped", "1.0.0")]), ("old", "1.1.0", &[]), ("dropped", "1.0.0", &[]),
        // The registry has a `gauge` too, which a can asks for. It gets the member.
        ("over", "1.0.0", &[("gauge", "0.1.0")]), ("gauge", "0.1.0", &[("dropped", "1.0.0")]),
    ];
    let floor = workspace.by_name("floor").unwrap().manifest.clone();
    let st = Staged { workspace: workspace.clone(), ..staged(&top, &floor, &toolchain_dir, &toolchain, vec![], None) };
    assert_eq!(selected_by_both(&s, st, &listed, vec![]), ["below@1.1.0", "of_tests@1.0.0", "old@1.1.0", "over@1.0.0"]);
    Ok(())
}

const MOVES: &str = "//! A piece's step.\n\n/// A step, whose layout is this crate's own.\n#[derive(Clone, Copy)]\npub struct Move {\n    pub down: u8,\n    pub across: u32,\n}\n\n/// The step `down` rows down and `across` columns across.\n#[total]\npub const fn step(down: u8, across: u32) -> Move {\n    Move { down, across }\n}\n";
const TABLE: &str = "//! A table that another crate's code fills.\n\nuse moves::{Move, step};\n\nstatic TABLE: [Move; 3] = [step(7, 1); 3];\nconst BYTES: usize = std::mem::size_of::<Move>();\n\n/// How far down the last step goes.\n#[total]\npub fn last() -> u8\n    ensures { result ≡ 7 }\n{\n    TABLE[2].down\n}\n\n/// The bytes of a step.\n#[total]\npub fn bytes() -> usize\n    ensures { result ≡ 8 }\n{\n    BYTES\n}\n\n#[test]\nfn reads_the_table() {\n    assert!(last() == 7 && bytes() == 8);\n}\n";
const TABLE_APP: &str = "//! Exits with what a can's table holds.\n\n#[total]\nfn main() -> u8 {\n    table::last()\n}\n";

// A can whose constants run another can's code and take its type's layout builds, proves and passes its tests when its rack.toml
// says const-eval, and does not build when it does not. A program that depends on it, from the
// registry, says nothing.
fn const_eval_takes_another_cans_layout() -> Outcome {
    let (s, toolchain_dir, toolchain) = real_toolchain()?;
    let home = Home::new("const-eval");
    let cas = home.path().join("cas");
    fs::create_dir_all(cas.join("sha256")).unwrap();
    let moves = Library::new("moves", "1.0.0", &[], MOVES.into(), &[&toolchain.id]);
    let table = Library { const_eval: true, ..Library::new("table", "1.0.0", &[("moves", "1.0.0")], TABLE.into(), &[&toolchain.id]) };
    let mut releases = Vec::new();
    for l in [&moves, &table] {
        let archive = l.archive().unwrap();
        let record = l.record(&archive, Time::now());
        fs::write(cas.join("sha256").join(&record.archive.sha256), archive).unwrap();
        releases.push(rack_registry::Release { record, yanked: false });
    }
    let cancel = Cancel::new();
    let deps = |name: &str| BTreeMap::from([(name.to_string(), "1.0.0".to_string())]);

    let (dir, mut m) = new_project(&home, &toolchain, "table", "lib", &deps("moves"), TABLE);
    let project = |m: &Manifest| {
        fs::write(dir.join(rack_project::MANIFEST_FILE), m.text()).unwrap();
        write_build(&dir, m);
        staged(&dir, m, &toolchain_dir, &toolchain, releases[..1].to_vec(), Some(cas.clone()))
    };
    let (run, err) = test_staged(&cancel, &s, &project(&m), &home.path().join("out-without"));
    assert_eq!(err.as_ref().err().map(|e| e.code), Some(Code::ProofFailed), "without const-eval: {err:?}\n{}", diagnostics(&run));
    // Each constant is named, with its place and what the crate lacks.
    let line_of = |text: &str| TABLE.lines().position(|l| l.starts_with(text)).unwrap() as u32 + 1;
    let err = err.unwrap_err();
    assert_eq!(err.message, "a constant of this crate needs another crate's code or layout: write `const-eval = true` in rack.toml, above [dependencies], then run `rack lock`");
    let refused = err.failures;
    for constant in ["static TABLE", "const BYTES"] {
        let named = |f: &Failure| matches!(f, Failure::Compiler { message, place: Some(p), .. } if message.contains("lacks `const_eval = True`") && p.file == "src/lib.rt" && p.line == line_of(constant));
        assert!(refused.iter().any(named), "{constant}: {refused:?}");
    }
    m.const_eval = true;
    let st = project(&m);
    let (run, err) = test_staged(&cancel, &s, &st, &home.path().join("out-test"));
    if let Err(e) = err {
        panic!("test: {e}\n{}", diagnostics(&run));
    }
    let tests = run.unwrap().outcome.unwrap().tests;
    assert_eq!(tests.get("//:table_test").map(String::as_str), Some("PASSED"), "tests {tests:?}");
    assert_eq!(quick(&s, &st, &home.path().join("prepared"), None).0.unwrap(), Trial::Passed);

    let (dir, m) = new_project(&home, &toolchain, "app", "bin", &deps("table"), TABLE_APP);
    assert!(!m.const_eval);
    let (run, err) = build_staged(&cancel, &s, &staged(&dir, &m, &toolchain_dir, &toolchain, releases.clone(), Some(cas.clone())), &home.path().join("out-app"));
    if let Err(e) = err {
        panic!("a program on the can: {e}\n{}", diagnostics(&run));
    }
    let status = std::process::Command::new(&run.unwrap().artifacts[0].1).status().unwrap();
    assert_eq!(status.code(), Some(7), "the program exited with {status}");
    Ok(())
}

const HELD: &str = "//! A constant that no proof knows without const-eval.\n\n/// Seven, worked out.\npub const HELD: Option<u8> = Some(3 + 4);\n";
const HOLDER: &str = "//! Two constants, a can's and its own.\n\nconst OWN: (u8, u8) = (1, 1 + 1);\n\n#[total]\npub fn held() -> Option<u8>\n    ensures { result ≡ Some 7 }\n{\n    held::HELD\n}\n\n#[total]\npub fn own() -> u8\n    ensures { result ≡ 2 }\n{\n    OWN.1\n}\n";
// rack reads the compiler's own words for what a crate lacks, so a toolchain that has others for it fails here: a library named in a path and one in
// that of a macro, whose name the message does not have; and a constant without a value, which it does not mention at all.
fn a_failure_says_what_the_crate_lacks() -> Outcome {
    let (s, toolchain_dir, toolchain) = real_toolchain()?;
    let home = Home::new("lacks");
    let cancel = Cancel::new();
    for (name, library, source) in [("calling", "access", "access::lent_local! { mod m: u8, uses [std] }\n"), ("naming", "alloc", "pub fn length(x: alloc::vec::Vec<u8>) -> usize {\n    x.len()\n}\n")] {
        let (dir, m) = new_project(&home, &toolchain, name, "lib", &BTreeMap::new(), source);
        let (run, err) = build_staged(&cancel, &s, &staged(&dir, &m, &toolchain_dir, &toolchain, vec![], None), &home.path().join(format!("out-{name}")));
        let err = err.expect_err("a crate was built without the library that it names");
        assert_eq!((err.code, err.message), (Code::BuildFailed, format!("`{library}` is a library of the toolchain that BUILD.bazel does not give this crate yet: run `rack lock`")), "{}", diagnostics(&run));
    }

    let can = Library::new("held", "1.0.0", &[], HELD.into(), &[&toolchain.id]);
    let archive = can.archive().unwrap();
    let record = can.record(&archive, Time::now());
    let cas = home.path().join("cas");
    fs::create_dir_all(cas.join("sha256")).unwrap();
    fs::write(cas.join("sha256").join(&record.archive.sha256), archive).unwrap();
    let locked = rack_schema::LockedCan { name: "held".into(), version: "1.0.0".into(), archive_sha256: record.archive.sha256.clone(), dependencies: BTreeMap::new() };
    let facts = rack_workflow::check_can_archive(fs::File::open(cas.join("sha256").join(&record.archive.sha256)).unwrap(), &record, home.path()).unwrap();
    let (dir, m) = new_project(&home, &toolchain, "holder", "lib", &BTreeMap::from([("held".to_string(), "1.0.0".to_string())]), HOLDER);
    let st = Staged { expect: Some(vec![locked]), cans: [("held".to_string(), facts)].into(), ..staged(&dir, &m, &toolchain_dir, &toolchain, vec![rack_registry::Release { record, yanked: false }], Some(cas)) };
    let (run, err) = build_staged(&cancel, &s, &st, &home.path().join("out-holder"));
    let err = err.expect_err("a proof knew a constant that Rattle leaves out");
    assert_eq!(err.code, Code::ProofFailed, "{err}\n{}", diagnostics(&run));
    let hint = err.hinted().unwrap_or_else(|| panic!("no word of the constants: {err:?}"));
    let own = "the proof does not know the value of `OWN` (src/lib.rt:3), since this crate is built without `const-eval`. If the goal needs it, write `const-eval = true` in rack.toml, above [dependencies], and run `rack lock`";
    let cans = "the proof does not know the value of `HELD` in the can held, which was published without `const-eval`. If the goal needs it, only its author can mend that, by a version with `const-eval = true` in its rack.toml";
    assert!([own, cans].contains(&hint), "{hint}");
    // With the setting its own is known, and the can's is all that is left.
    let on = Manifest { const_eval: true, ..m };
    fs::write(dir.join(rack_project::MANIFEST_FILE), on.text()).unwrap();
    write_build(&dir, &on);
    let (run, err) = build_staged(&cancel, &s, &Staged { workspace: Workspace::alone(on, vec![]).unwrap(), ..st }, &home.path().join("out-on"));
    let err = err.expect_err("a proof knew a can's constant that Rattle leaves out");
    assert_eq!((err.failures.len(), err.hinted()), (1, Some(cans)), "{err}\n{}", diagnostics(&run));
    Ok(())
}

const GAUGED_APP: &str = "//! Ends with 7.\n\n#[total]\nfn main() -> u8 {\n    7\n}\n\n#[test]\nfn is_what_base_says() {\n    assert!(base::level() == 10);\n}\n";

// Where the proofs of a can that the tests alone use are left out, Rattle still proves the program as a whole, and builds the
// harness of its tests, which gets no verdict; and where the tests are left out too, the can need not be there at all.
fn a_can_of_the_tests_left_out_costs_no_verdict() -> Outcome {
    let (s, toolchain_dir, toolchain) = real_toolchain()?;
    let home = Home::new("tests-left-out");
    let (cas, records) = fixture_cans(&home, &toolchain.id);
    let (dir, mut m) = new_project(&home, &toolchain, "app", "bin", &BTreeMap::new(), GAUGED_APP);
    let write = |m: &Manifest| {
        fs::write(dir.join(rack_project::MANIFEST_FILE), m.text()).unwrap();
        fs::write(dir.join(rack_project::MODULE_FILE), rack_project::generate_module(m, &toolchain).unwrap()).unwrap();
        write_build(&dir, m);
    };
    m.test_dependencies.insert("base".into(), "1.0.0".into());
    write(&m);
    let base = records.iter().find(|r| r.name == "base" && r.version == "1.0.0").unwrap().clone();
    let locked = rack_schema::LockedCan { name: base.name.clone(), version: base.version.clone(), archive_sha256: base.archive.sha256.clone(), dependencies: BTreeMap::new() };
    let st = Staged {
        expect: Some(vec![locked]),
        without: ["base".to_string()].into(),
        ..staged(&dir, &m, &toolchain_dir, &toolchain, vec![rack_registry::Release { record: base, yanked: false }], Some(cas.clone()))
    };
    let ends_with_7 = |run: StagedRun| {
        let program = &run.artifacts[0].1;
        assert!(program.ends_with("app") && std::process::Command::new(program).status().unwrap().code() == Some(7), "{program:?}");
    };
    let cancel = Cancel::new();
    let (run, err) = test_staged(&cancel, &s, &st, &home.path().join("out-test"));
    if let Err(e) = err {
        panic!("test: {e}\n{}", diagnostics(&run));
    }
    let tests = run.unwrap().outcome.unwrap().tests;
    assert_eq!(tests.get("//:app_test").map(String::as_str), Some("PASSED"), "tests {tests:?}");
    let (run, err) = build_staged(&cancel, &s, &st, &home.path().join("out-build"));
    if let Err(e) = err {
        panic!("build: {e}\n{}", diagnostics(&run));
    }
    ends_with_7(run.unwrap());

    m.test_dependencies.clear();
    write(&m);
    let st = Staged { without_tests: true, expect: Some(vec![]), ..staged(&dir, &m, &toolchain_dir, &toolchain, vec![], None) };
    let (run, err) = build_staged(&cancel, &s, &st, &home.path().join("out-spared"));
    if let Err(e) = err {
        panic!("without the tests: {e}\n{}", diagnostics(&run));
    }
    ends_with_7(run.unwrap());
    Ok(())
}

// A program that uses cans is checked against their contracts, which the project's own part holds,
// and nothing of theirs is in the part that every project shares.
fn quick_check_of_a_program_with_cans() -> Outcome {
    let (s, toolchain_dir, toolchain) = real_toolchain()?;
    let home = Home::new("quick-cans");
    let (cas, records) = fixture_cans(&home, &toolchain.id);
    let deps: BTreeMap<String, String> = [("left", "1.0.0"), ("right", "1.0.0")].iter().map(|(n, v)| (n.to_string(), v.to_string())).collect();
    let (dir, m) = new_project(&home, &toolchain, "app", "bin", &deps, DIAMOND_APP);
    let d = rack_registry::walk(&records, &Roots::project("app", deps.clone()), None).unwrap();
    let releases = d.releases.values().map(|r| rack_registry::Release { record: r.clone(), yanked: false }).collect();
    let st = staged(&dir, &m, &toolchain_dir, &toolchain, releases, Some(cas));
    let prepared = home.path().join("prepared");
    let folders = |dir: &Path| fs::read_dir(dir).unwrap().flatten().map(|e| e.file_name().to_string_lossy().into_owned()).collect::<std::collections::BTreeSet<_>>();
    let started = std::time::Instant::now();
    assert_eq!(quick(&s, &st, &prepared, None).0.unwrap(), Trial::Passed);
    println!("the first check took {:?}", started.elapsed());
    let (own, shared) = (folders(&dir.join(".rack/check/project/files/modules")), folders(&prepared.join("the-toolchain/files")));
    for can in ["left", "right", "base"] {
        assert!(own.iter().any(|f| f.contains(can)), "{can} is not in the project's part: {own:?}");
        assert!(!shared.iter().any(|f| f.contains(can)), "{can} is in the shared part: {shared:?}");
    }
    let started = std::time::Instant::now();
    assert_eq!(quick(&s, &st, &prepared, None).0.unwrap(), Trial::Passed);
    println!("the next check took {:?}", started.elapsed());
    edit(&dir.join("src/main.rt"), "    left::left()\n}\n\n#[test]", "    left::nothing()\n}\n\n#[test]");
    assert!(matches!(quick(&s, &st, &prepared, None).0.unwrap(), Trial::DoesNotCompile(_)), "a function no can has");
    Ok(())
}

// T06: a library from the template builds into its compiled crate; a false proof fails as a proof
// failure and a failing test as a test failure.
fn library_proofs_and_tests() -> Outcome {
    let (s, toolchain_dir, toolchain) = real_toolchain()?;
    let home = Home::new("library");
    let (dir, m) = new_project(&home, &toolchain, "example", "lib", &BTreeMap::new(), "");
    let st = staged(&dir, &m, &toolchain_dir, &toolchain, vec![], None);
    let cancel = Cancel::new();
    let (run, err) = build_staged(&cancel, &s, &st, &home.path().join("out-build"));
    if let Err(e) = err {
        panic!("build: {e}\n{}", diagnostics(&run));
    }
    let artifacts = run.unwrap().artifacts;
    assert_eq!(artifacts.len(), library_outputs(&toolchain.target).len(), "artifacts {artifacts:?}");
    for (_, a) in &artifacts {
        assert!(fs::metadata(a).is_ok_and(|m| m.is_file()), "{}", a.display());
    }
    let source = fs::read_to_string(dir.join("src/lib.rt")).unwrap();
    let false_proof = source.replacen("ensures { result ≡ specs.clamped value low high }", "ensures { result ≡ value }", 1);
    fs::write(dir.join("src/lib.rt"), false_proof).unwrap();
    let (run, err) = test_staged(&cancel, &s, &st, &home.path().join("out-false"));
    assert_eq!(err.as_ref().err().map(|e| e.code), Some(Code::ProofFailed), "a false proof: {err:?}\n{}", diagnostics(&run));
    // The error, its place and its goal are given, not the end of the message.
    let line_of = |text: &str| source.lines().position(|l| l.contains(text)).unwrap() as u32 + 1;
    // The goal is about what the body gives: the `if` whose last arm is `value`.
    let returned = source.lines().position(|l| l == "        value").unwrap() as u32 + 2;
    let failures = err.unwrap_err().failures;
    let [Failure::Compiler { message, place: Some(place), goals, .. }] = &failures[..] else { panic!("a false proof's failures: {failures:?}\n{}", diagnostics(&run)) };
    assert!(message.contains("`clamp` has goals") && place.file == "src/lib.rt" && place.line == line_of("pub fn clamp"), "{failures:?}");
    assert!(goals.len() == 1 && goals[0].line == Some(returned) && goals[0].text.starts_with("not proved when `clamp` returns"), "{failures:?}");
    let failing = source.replacen("assert!(clamp(42, 10, 100) == 42);", "assert!(clamp(42, 10, 100) == 42);\n    assert!(clamp(42, 10, 100) == 43);", 1);
    fs::write(dir.join("src/lib.rt"), failing).unwrap();
    let (run, err) = test_staged(&cancel, &s, &st, &home.path().join("out-failing"));
    assert_eq!(err.as_ref().err().map(|e| e.code), Some(Code::TestFailed), "a failing test: {err:?}\n{}", diagnostics(&run));
    // The test is named, with where it is declared: Rattle prints no message for its assertion, and the test wrote nothing.
    let failures = err.unwrap_err().failures;
    let [Failure::Test { name, reason, message: None, place: None, output: None, declared: Some(declared) }] = &failures[..] else { panic!("a failing test's failures: {failures:?}") };
    assert!(name == "example::clamps_into_the_range" && reason == "panicked", "{failures:?}");
    assert!(declared.file == "src/lib.rt" && declared.line == line_of("fn clamps_into_the_range"), "{failures:?}");
    let log = fs::read_to_string(&run.unwrap().outcome.unwrap().test_logs["//:example_test"]).unwrap();
    assert!(log.contains("FAILED  example::clamps_into_the_range: panicked") && log.contains("0 passed, 1 failed"), "the tests' log:\n{log}");
    Ok(())
}

/// Libraries as a first one is written: each with the files that it brings, one of them a specs/Lib.antt that names no other file.
const FIRST: [(&str, &[(&str, &str)]); 3] = [
    ("triples", &[
        ("src/lib.rt", "pub fn triple(count: u8) -> u8\n    requires { count < 85 }\n    ensures { result ≡ specs.thrice count }\n{\n    count * 3\n}\n"),
        ("specs/Lib.antt", "from Prim.Native.Nat use ℕ, ◌+◌\n\nabbrev pub thrice : ℕ → ℕ\nthrice count = count + count + count\n"),
    ]),
    ("lesser", &[
        ("src/lib.rt", "#[total]\npub fn min(x: u8, y: u8) -> u8\n    ensures { result ≡ specs.smaller x y }\n{\n    if x < y { x } else { y }\n}\n"),
        ("specs/Lib.antt", "from Prim.Native.Nat use ℕ\nfrom native.Bool use ltb\nfrom std.Bool use cond\n\nabbrev pub smaller : ℕ → ℕ → ℕ\nsmaller x y = cond (ltb x y) x y\n"),
        ("proofs/Lib.antt", "from RattleGenerated.Prelude use ThisTarget\nmod proofs ⦃this_target : ThisTarget⦄ where\n\nuse Rattle.lesser.crate.needs as needs\nfrom std.Logic use inl, inr\n\npub min {𝓁} : needs.min-needs {𝓁}\nmin = record {\n  returns = λ known. elim known.if-x-y.branch [\n    | inl less ↦ grind_qf\n    | inr more ↦ grind_qf\n  ];\n}\n"),
    ]),
    ("lows", &[
        ("src/lib.rt", "#[total]\npub fn count_below(items: &[u8], limit: u8) -> usize\n    ensures { result ≡ specs.below limit items.now }\n{\n    let mut found = 0;\n    for &x in items {\n        if x < limit {\n            found += 1;\n        }\n    }\n    found\n}\n"),
        ("specs/Lib.antt", "from Prim.Native.Nat use ℕ, ◌+◌\nfrom native.Bool use ltb\nfrom std.Bool use cond\nfrom std.List use List, [], ◌∷◌\n\nabbrev pub below : ℕ → List ℕ → ℕ\nbelow _ [] = 0\nbelow limit (x ∷ rest) = cond (ltb x limit) 1 0 + below limit rest\n"),
        ("proofs/Invariants.antt", "from RattleGenerated.Prelude use ThisTarget\nmod invariants ⦃this_target : ThisTarget⦄ where\n\nfrom Rattle.lows.crate.given use count_below-given\nfrom Rattle.lows.specs use below\nfrom Prim.Native.Nat use ◌+◌, ◌≤◌\nfrom native.List use length\nfrom std.Path use ◌≡◌\n\nabbrev pub count_below {𝓁} : count_below-given {𝓁, _}\ncount_below = record {\n  loop-x = λ now.\n      (now.found + below now.limit now.x-iterator ≡ below now.limit now.items.now)\n      × (now.found + length now.x-iterator ≤ length now.items.now);\n}\n"),
    ]),
];

/// Writes a library's own files over those that rack init made, which all stay, and builds it, or runs its tests where it has some.
fn over_a_new_library(name: &str, files: &[(&str, &str)]) -> Outcome {
    let (s, toolchain_dir, toolchain) = real_toolchain()?;
    let home = Home::new(name);
    let (dir, m) = new_project(&home, &toolchain, name, "lib", &BTreeMap::new(), "");
    for (file, text) in files {
        fs::write(dir.join(file), text).unwrap();
    }
    write_build(&dir, &m);
    let st = staged(&dir, &m, &toolchain_dir, &toolchain, vec![], None);
    let (run, err) = test_staged(&Cancel::new(), &s, &st, &home.path().join("out"));
    if let Err(e) = err {
        panic!("{name}: {e}\n{}", diagnostics(&run));
    }
    Ok(())
}

// Specs, proofs and invariants of the author's own take the place of the template's, and no other file of it asks for a word in them.
fn a_new_library_takes_specs_of_its_own() -> Outcome {
    for (name, files) in FIRST {
        over_a_new_library(name, files)?;
    }
    Ok(())
}

// In Rust's dialect a sum may overflow, and so panic, and a new library is not held to doing nothing.
fn a_new_library_may_have_a_function_that_panics() -> Outcome {
    let source = "#![dialect(Rust)]\n\npub fn past(start: u32, length: u32) -> u32 {\n    start + length + 1\n}\n\n#[test]\nfn is_past_the_end() {\n    assert_eq!(past(10, 5), 16);\n}\n";
    over_a_new_library("spans", &[("src/lib.rt", source)])
}

const SEVEN: &str = "//! Seven.\n\n/// Seven.\n#[total]\npub fn seven() -> u8 {\n    7\n}\n";
const CASES: &str = "//! Writes tests for other crates.\n\n/// A test of this name.\n#[macro_export]\nmacro_rules! case {\n    ($name:ident) => {\n        #[test]\n        fn $name() {}\n    };\n}\n";

// A build and a check that the kernel refuses a process or thread, or ends a process of for memory, name
// that limit with its number, and no proof.
fn a_limit_that_stops_a_build_or_check_is_named() -> Outcome {
    let (s, toolchain_dir, toolchain) = real_toolchain()?;
    let home = Home::new("limits");
    let (dir, m) = new_project(&home, &toolchain, "example", "lib", &BTreeMap::new(), "");
    let whole = staged(&dir, &m, &toolchain_dir, &toolchain, vec![], None);
    let prepared = home.path().join("prepared");
    assert_eq!(quick(&s, &whole, &prepared, None).0.unwrap(), Trial::Passed);
    let crowded = Limits { pids: Some(70), ..whole.limits };
    let starved = Limits { memory_bytes: Some(1 << 30), ..whole.limits };
    for (what, limits, says) in [("pids", crowded, "reached rack's limit of 70 processes and threads"), ("memory", starved, "ran out of memory")] {
        let (run, err) = build_staged(&Cancel::new(), &s, &Staged { limits, ..whole.clone() }, &home.path().join(format!("out-{what}")));
        let e = err.expect_err(what);
        // Memory may run out before the build, as Bazel resolves.
        assert!(e.code == Code::Unfinished && e.to_string().contains(says) && !e.to_string().contains("does not check"), "{what}: {e}\n{}", diagnostics(&run));
    }
    // A trial has few threads: a process for each job, two for each of its CPUs, and the shells.
    let few = Staged { limits: Limits { pids: Some(8), ..whole.limits }, ..whole.clone() };
    let e = quick(&s, &few, &prepared, None).0.expect_err("a check of 8 processes and threads");
    assert!(e.code == Code::Unfinished && e.to_string().contains("the check reached rack's limit of 8 processes and threads"), "{e}");
    Ok(())
}

/// A sandbox that notes how each of its runs ended.
struct Noting<'a>(&'a Sandbox, std::sync::Mutex<Vec<rack_bazel::RunResult>>);

impl Confine for Noting<'_> {
    fn root(&self) -> &str {
        self.0.root()
    }

    fn run(&self, cancel: &Cancel, spec: &rack_bazel::Spec) -> rack_failure::Result<rack_bazel::RunResult> {
        let ended = self.0.run(cancel, spec)?;
        self.1.lock().unwrap().push(ended.clone());
        Ok(ended)
    }
}

/// That a run is not finished since `by` filled its scratch.
fn is_filled(what: &str, e: &rack_failure::Error, by: &str) {
    let says = format!("{by} filled its scratch space of ");
    assert!(e.code == Code::Unfinished && e.message.starts_with(&says) && e.details["limit"].to_string() == rack_bazel::SCRATCH, "{what}: {e:?}");
}

fn within(st: &Staged, bytes: i64) -> Staged {
    Staged { limits: Limits { scratch_bytes: Some(bytes), ..st.limits }, ..st.clone() }
}

// Whatever a full scratch stops, the run is not finished and names the scratch: Bazel as it resolves modules, or a step of a build, a
// test run or a verify, whose own words are lost with it.
fn a_build_that_fills_its_scratch_decides_nothing() -> Outcome {
    let (s, toolchain_dir, toolchain) = real_toolchain()?;
    let home = Home::new("full");
    let (dir, m) = new_project(&home, &toolchain, "example", "lib", &BTreeMap::new(), "");
    let whole = staged(&dir, &m, &toolchain_dir, &toolchain, vec![], None);
    type Runs = fn(&Cancel, &dyn Confine, &Staged, &Path) -> (Option<StagedRun>, rack_failure::Result<()>);
    // With 500 MiB Bazel fills it as it resolves the modules already, and with 700 a build passes.
    let cases: [(&str, i64, Runs, &str); 4] = [
        ("resolving", 64 << 20, |c, s, st, out| build_staged(c, s, st, out), "bazel mod graph"),
        ("build", 600 << 20, |c, s, st, out| build_staged(c, s, st, out), "bazel build"),
        ("test", 600 << 20, |c, s, st, out| test_staged(c, s, st, out), "bazel test"),
        ("verify", 600 << 20, |c, s, st, out| check_staged(c, s, st, out), "bazel build"),
    ];
    for (what, bytes, runs, by) in cases {
        let (_, err) = runs(&Cancel::new(), &s, &within(&whole, bytes), &home.path().join(format!("out-{what}")));
        is_filled(what, &err.expect_err(what), by);
    }
    Ok(())
}

// So is a check whose cache does not fit its scratch, and one that has no cache yet and is refused room as it runs, which its script
// ends as a refusal of the crate. One that passes with nothing left passes.
fn a_check_that_fills_its_scratch_decides_nothing() -> Outcome {
    let (s, toolchain_dir, toolchain) = real_toolchain()?;
    let home = Home::new("full-check");
    let (dir, m) = new_project(&home, &toolchain, "example", "lib", &BTreeMap::new(), "");
    let whole = staged(&dir, &m, &toolchain_dir, &toolchain, vec![], None);
    let prepared = home.path().join("prepared");
    assert_eq!(quick(&s, &whole, &prepared, None).0.unwrap(), Trial::Passed);
    is_filled("a check's cache", &quick(&s, &within(&whole, 1 << 20), &prepared, None).0.unwrap_err(), "the check");

    let least = |n: &Noting| n.1.lock().unwrap().iter().map(|r| r.least_room.unwrap() as i64).min().unwrap();
    let room = 64 << 20;
    let noting = Noting(&s, Default::default());
    assert_eq!(quick(&noting, &within(&whole, room), &prepared, None).0.unwrap(), Trial::Passed);
    let held = room - least(&noting);
    let noting = Noting(&s, Default::default());
    assert_eq!(quick(&noting, &within(&whole, held), &prepared, None).0.unwrap(), Trial::Passed, "a check that needs all of its scratch");
    assert_eq!(least(&noting), 0);

    for cache in ["cache", "shipped-cache"] {
        fs::remove_dir_all(whole.state.join("check").join(cache)).unwrap();
    }
    let mut refused = false;
    for kib in (4..12).map(|n| 1 << n) {
        let noting = Noting(&s, Default::default());
        let e = match quick(&noting, &within(&whole, kib << 10), &prepared, None).0 {
            Ok(trial) => {
                assert_eq!(trial, Trial::Passed, "{kib} KiB");
                break;
            }
            Err(e) => e,
        };
        let ended = noting.1.lock().unwrap().last().unwrap().exit_code;
        println!("a check within {kib} KiB ended with {ended}: {}", e.message);
        is_filled("a check that runs", &e, "the check");
        // The init's own status is 125, when the check never ran.
        refused |= ended != 125;
    }
    assert!(refused, "no check ran out of room as it ran");
    Ok(())
}

/// Builds every target of the project's BUILD.bazel, as `bazel build //...` in its author's repository does.
fn build_all(s: &Sandbox, st: &Staged, out: &Path) -> (Option<rack_bazel::Outcome>, rack_failure::Result<()>) {
    rack_bazel::build(&Cancel::new(), s, &workspace(s, st), &["//:all".into()], &[], out)
}

fn workspace(s: &Sandbox, st: &Staged) -> rack_bazel::Workspace {
    rack_bazel::Workspace {
        toolchain: st.toolchain_dir.clone(),
        manifest: st.toolchain.clone(),
        input: st.stage(s.root()).unwrap(),
        cas: None,
        registries: vec![format!("{}/.rack/registry", rack_bazel::WORKSPACE_PATH)],
        jobs: st.jobs,
        memory_mb: st.memory_mb,
        limits: st.limits,
        links: [(rack_project::TOOLCHAIN_LINK.to_string(), rack_bazel::TOOLCHAIN_PATH.to_string())].into(),
        progress: Default::default(),
        results: None,
        shared: None,
        run_under: st.only.as_ref().map(|_| format!("{}/.rack/tests/run.sh", rack_bazel::WORKSPACE_PATH)),
        slow_tests: None,
        validations: true,
        proof_files: None,
        compiles_library: false,
    }
}

const NAMED: &str = "//! Seven, with tests of all kinds.\n\n/// Seven.\n#[total]\npub fn seven() -> u8\n    ensures { result ≡ 7 }\n{\n    7\n}\n\n#[test]\nfn is_seven() {\n    assert!(seven() == 7);\n}\n\n#[test]\nfn is_seven_again() {\n    assert!(seven() == 7);\n}\n\n#[test]\nfn is_eight() {\n    assert!(seven() == 8);\n}\n\n#[test]\n#[ignore]\nfn is_slow() {}\n";

/// A library of [`NAMED`], or of what `change` makes of it.
fn named_library(home: &Home, toolchain: &ToolchainManifest, change: impl Fn(&str) -> String) -> (PathBuf, Manifest) {
    new_project(home, toolchain, "example", "lib", &BTreeMap::new(), &change(NAMED))
}

// A whole name runs its test alone, beside one whose name it starts and one that fails; a part of names runs all that
// have it. A name of no test that runs is no pass, and neither is a false proof, whatever the name.
fn a_name_runs_its_tests_with_every_proof_checked() -> Outcome {
    let (s, toolchain_dir, toolchain) = real_toolchain()?;
    let home = Home::new("named");
    let (dir, m) = named_library(&home, &toolchain, str::to_string);
    let run = |name: &str, out: &str| {
        let st = Staged { only: Some(name.into()), ..staged(&dir, &m, &toolchain_dir, &toolchain, vec![], None) };
        test_staged(&Cancel::new(), &s, &st, &home.path().join(out))
    };
    let (ran, err) = run("example::is_seven", "out-whole");
    if let Err(e) = err {
        panic!("a whole name: {e}\n{}", diagnostics(&ran));
    }
    let ran = ran.unwrap();
    assert_eq!(ran.left_out, BTreeMap::from([("example".to_string(), 2)]), "the ignored one is not among them");
    assert_eq!(ran.outcome.unwrap().passed_tests().unwrap()["//:example_test"], ["example::is_seven"]);

    let (ran, err) = run("is_", "out-part");
    let e = err.unwrap_err();
    assert!(e.code == Code::TestFailed && matches!(&e.failures[..], [Failure::Test { name, .. }] if name == "example::is_eight"), "{e}\n{}", diagnostics(&ran));
    assert!(!e.details.contains_key("notRun") && ran.unwrap().outcome.unwrap().passed_tests().unwrap()["//:example_test"].len() == 2);
    let e = run("eight", "out-fails").1.unwrap_err();
    assert!(e.code == Code::TestFailed && e.number("notRun") == Some(2) && e.hinted().unwrap().starts_with("2 other tests did not run"), "{e:?}");

    let e = run("is_sevn", "out-none").1.unwrap_err();
    assert!(e.code == Code::InvalidArgument && e.message.contains("has is_sevn in its name; there are: example::is_seven, "), "{e}");
    let e = run("slow", "out-ignored").1.unwrap_err();
    assert!(e.code == Code::InvalidArgument && e.message.contains("only tests that are ignored, and none ran: example::is_slow"), "{e}");

    edit(&dir.join("src/lib.rt"), "result ≡ 7", "result ≡ 8");
    let (ran, err) = run("example::is_seven", "out-false");
    assert_eq!(err.as_ref().err().map(|e| e.code), Some(Code::ProofFailed), "a false proof: {err:?}\n{}", diagnostics(&ran));
    Ok(())
}

/// What a command notes, with when it did.
struct Noted(Arc<Mutex<Vec<(String, Instant)>>>);

impl rack_progress::Listener for Noted {
    fn hear(&self, event: rack_progress::Event) {
        if let rack_progress::Event::Note(text) = event {
            self.0.lock().unwrap().push((text, Instant::now()));
        }
    }
}

// On a person's own computer a test that takes longer than the runner and Bazel give one goes on to its end, and is named while it runs; what the
// build writes lies on the disk. Where one test has a limit, as at the registry, the runner ends it, and says so.
fn a_slow_test_goes_on_and_is_named() -> Outcome {
    // Over the runner's 60 seconds, and over Bazel's 300 for all of a crate's.
    const SLEEPS: u64 = 310;
    let (s, toolchain_dir, toolchain) = real_toolchain()?;
    let home = Home::new("slow");
    let sleeps = format!("#[unconfined]\nfn is_seven_again() {{\n    std::thread::sleep(std::time::Duration::from_secs({SLEEPS}));\n");
    let (dir, m) = named_library(&home, &toolchain, |source| source.replace("seven() == 8", "seven() == 7").replace("fn is_seven_again() {\n", &sleeps));
    let noted = Arc::new(Mutex::new(vec![]));
    let person = Limits { memory_bytes: Some(12 << 30), ..rack_bazel::NO_LIMITS };
    let st = Staged { limits: person, progress: rack_progress::Progress::to(Noted(noted.clone())), ..staged(&dir, &m, &toolchain_dir, &toolchain, vec![], None) };
    let (ran, err) = test_staged(&Cancel::new(), &s, &st, &home.path().join("out"));
    let ended = Instant::now();
    if let Err(e) = err {
        panic!("a slow test: {e}\n{}", diagnostics(&ran));
    }
    let o = ran.unwrap().outcome.unwrap();
    assert_eq!(o.passed_tests().unwrap()["//:example_test"].len(), 3);
    assert!(o.result.scratch_disk.is_some() && o.result.scratch_held.is_none(), "{:?}", o.result);
    let noted = noted.lock().unwrap();
    let named: Vec<_> = noted.iter().filter(|(text, _)| text.contains("has been running")).collect();
    let [(text, at)] = named[..] else { panic!("{noted:?}") };
    assert_eq!(text, "example::is_seven_again has been running for over a minute");
    assert!(ended - *at > Duration::from_secs(SLEEPS / 2), "it was named only when it had ended");

    let held = Staged { limits: Limits { test_time: Some(Duration::from_secs(5)), ..test_limits() }, ..staged(&dir, &m, &toolchain_dir, &toolchain, vec![], None) };
    let (ran, err) = test_staged(&Cancel::new(), &s, &held, &home.path().join("out-held"));
    let e = err.unwrap_err();
    assert!(e.code == Code::TestFailed && matches!(&e.failures[..], [Failure::Test { name, reason, .. }] if name == "example::is_seven_again" && reason == "timed out"), "{e:?}\n{}", diagnostics(&ran));
    Ok(())
}

// With a name, Bazel runs each step of the build and of the proofs with the same arguments on the same files, which
// is what the key of a kept proof result is made of, and makes the same test program: only the run of it differs.
fn a_name_changes_nothing_that_is_built() -> Outcome {
    const STEPS: &str = "steps.json";
    let (s, toolchain_dir, mut toolchain) = real_toolchain()?;
    toolchain.bazel.build_flags.push(format!("--execution_log_json_file={}/scratch/{STEPS}", s.root()));
    let home = Home::new("named-same");
    let (dir, m) = named_library(&home, &toolchain, |source| source.replace("seven() == 8", "seven() == 7"));
    let built = |only: Option<&str>, out: &str| {
        let st = Staged { only: only.map(str::to_string), ..staged(&dir, &m, &toolchain_dir, &toolchain, vec![], None) };
        let results = [STEPS, "workspace/bazel-bin/example_test_harness", "workspace/bazel-bin/example_test_io_harness"].map(String::from);
        let out = home.path().join(out);
        let (ran, err) = rack_bazel::test(&Cancel::new(), &s, &workspace(&s, &st), &["//:example".into()], &["//:example_test".into()], &results, &out);
        if let Err(e) = err {
            panic!("{only:?}: {e}\n{}", ran.map(|o| o.diagnostics).unwrap_or_default());
        }
        let [steps, plain, io] = results.map(|r| fs::read(out.join("results").join(r)).unwrap());
        let steps = serde_json::Deserializer::from_slice(&steps).into_iter::<serde_json::Value>().map(Result::unwrap);
        let (runs, mut builds): (Vec<_>, Vec<_>) = steps.partition(|step| step["mnemonic"] == "TestRunner");
        assert!(!runs.is_empty(), "the run of the tests, and Bazel's own report of it");
        builds.sort_by_key(|step| step["listedOutputs"].to_string());
        let builds: Vec<_> = builds.iter().map(|step| ["mnemonic", "commandArgs", "environmentVariables", "inputs", "actualOutputs"].map(|field| step[field].clone())).collect();
        (builds, plain, io, ran.unwrap().passed_tests().unwrap()["//:example_test"].len())
    };
    let (all, named) = (built(None, "out-all"), built(Some("example::is_seven"), "out-named"));
    assert_eq!((all.3, named.3), (3, 1), "tests that ran");
    let proofs = all.0.iter().filter(|step| rack_bazel::PROOF_MNEMONICS.iter().any(|m| step[0] == *m)).count();
    assert!(proofs > 0 && !all.1.is_empty(), "{proofs} proof steps");
    println!("{} steps, {proofs} of them of proofs", all.0.len());
    assert!(all.0 == named.0, "a step differs: {:?}", all.0.iter().zip(&named.0).find(|(a, b)| a != b));
    assert!(all.1 == named.1 && all.2 == named.2, "the test program differs");
    Ok(())
}

// A crate whose rack.toml says large has its theorem proved with 4 threads in place of 12, and every step of it gives the
// same bytes. No other step's command changes, nor any step's inputs. The number of threads is one of the arguments that the
// key of a kept proof result is made of, so the theorem's result has another key, and every other has the same.
fn a_large_crate_is_proved_with_few_threads() -> Outcome {
    const STEPS: &str = "steps.json";
    let (s, toolchain_dir, mut toolchain) = real_toolchain()?;
    toolchain.bazel.build_flags.push(format!("--execution_log_json_file={}/scratch/{STEPS}", s.root()));
    let home = Home::new("large");
    let (dir, mut m) = named_library(&home, &toolchain, |source| source.replace("seven() == 8", "seven() == 7"));
    // A store of proof results with none in it, and results that are gathered, so that each step packs its own.
    let none = home.path().join("none");
    fs::create_dir(&none).unwrap();
    let mut proofs = |large: bool, out: &str| {
        m.large = large;
        fs::write(dir.join(rack_project::MANIFEST_FILE), m.text()).unwrap();
        write_build(&dir, &m);
        let st = staged(&dir, &m, &toolchain_dir, &toolchain, vec![], None);
        let out = home.path().join(out);
        let results = [STEPS.to_string()];
        let kept = rack_bazel::KeptResults { folders: vec![("none".into(), none.clone())], gather: true };
        // One step at a time: the proofs of a crate alone need little memory.
        let ws = rack_bazel::Workspace { results: Some(kept), jobs: 1, ..workspace(&s, &st) };
        let (ran, err) = rack_bazel::build(&Cancel::new(), &s, &ws, &["//:example".into()], &results, &out);
        if let Err(e) = err {
            panic!("large = {large}: {e}\n{}", ran.map(|o| o.diagnostics).unwrap_or_default());
        }
        let steps = fs::read(out.join("results").join(STEPS)).unwrap();
        let mut steps: Vec<_> = serde_json::Deserializer::from_slice(&steps)
            .into_iter::<serde_json::Value>()
            .map(Result::unwrap)
            .filter(|step| rack_bazel::PROOF_MNEMONICS.iter().any(|m| step["mnemonic"] == *m))
            .collect();
        steps.sort_by_key(|step| step["listedOutputs"].to_string());
        steps
    };
    let (usual, large) = (proofs(false, "out-usual"), proofs(true, "out-large"));
    let threads = |step: &serde_json::Value| {
        let words: Vec<_> = step["commandArgs"].as_array().unwrap().iter().map(|w| w.as_str().unwrap().to_string()).collect();
        let at = words.iter().position(|w| w == "--threads").unwrap_or_else(|| panic!("no --threads: {words:?}"));
        (words[at + 1].clone(), [&words[..at + 1], &words[at + 2..]].concat())
    };
    // What a step made, but for the record of it, and the key in that record's name.
    let made = |step: &serde_json::Value| -> (Vec<serde_json::Value>, Vec<String>) {
        let (records, others): (Vec<_>, Vec<_>) = step["actualOutputs"].as_array().unwrap().iter().cloned().partition(|o| o["path"].as_str().unwrap().contains(".record/"));
        (others, records.iter().map(|o| o["path"].as_str().unwrap().to_string()).collect())
    };
    assert_eq!(usual.len(), large.len());
    let mut theorems = 0;
    for (a, b) in usual.iter().zip(&large) {
        let outputs = a["listedOutputs"].to_string();
        for same in ["mnemonic", "listedOutputs", "environmentVariables", "inputs"] {
            assert_eq!(a[same], b[same], "{same} of {outputs}");
        }
        let ((bytes, key), (large_bytes, large_key)) = (made(a), made(b));
        assert_eq!(bytes, large_bytes, "what {outputs} gave");
        if a["mnemonic"] == "RattleTheorem" {
            theorems += 1;
            let ((usual, others), (large, same)) = (threads(a), threads(b));
            println!("{outputs}: {usual} threads, and {large} with large");
            assert_eq!((usual.as_str(), large.as_str()), ("12", "4"), "{outputs}");
            assert_eq!(others, same, "{outputs}");
            assert!(key.len() == 1 && large_key.len() == 1 && key != large_key, "{key:?} {large_key:?}");
        } else {
            assert_eq!(a["commandArgs"], b["commandArgs"], "{outputs}");
            assert_eq!(key, large_key, "{outputs}");
        }
    }
    assert!(theorems > 0, "no theorem of the crate among {} steps", usual.len());
    Ok(())
}

// Rattle's rule refuses a test target for a crate without tests. With none, the crate is built with
// every proof checked, and Bazel builds all that its BUILD.bazel has; the compiler leaves an empty
// theorem for its tests. It leaves another when a can's macro writes a test, which the crate's
// sources do not show: that crate is refused.
fn a_library_without_tests_is_built_as_one() -> Outcome {
    let (s, toolchain_dir, toolchain) = real_toolchain()?;
    let home = Home::new("untested");
    let cancel = Cancel::new();
    let (dir, m) = new_project(&home, &toolchain, "seven", "lib", &BTreeMap::new(), SEVEN);
    for tree in ["specs", "proofs", "lemmas"] {
        let _ = fs::remove_dir_all(dir.join(tree));
    }
    let st = staged(&dir, &m, &toolchain_dir, &toolchain, vec![], None);
    let (run, err) = test_staged(&cancel, &s, &st, &home.path().join("out"));
    if let Err(e) = err {
        panic!("a library without tests: {e}\n{}", diagnostics(&run));
    }
    assert_eq!(run.unwrap().untested, ["seven"]);
    // The test target that rack wrote for every crate before.
    fs::write(dir.join(rack_project::BUILD_FILE), rack_project::generate_build(&m, rack_project::Shown { tests: true, ..rack_project::Shown::default() }).unwrap()).unwrap();
    let (outcome, err) = build_all(&s, &st, &home.path().join("out-with"));
    let said = outcome.map(|o| o.diagnostics).unwrap_or_default();
    assert!(err.is_err() && said.contains("`seven` has no tests"), "Rattle's rule takes a crate without tests: {err:?}\n{said}");
    write_build(&dir, &m);
    build_all(&s, &st, &home.path().join("out-all")).1.expect("all that a library without tests has");

    let cas = home.path().join("cas");
    fs::create_dir_all(cas.join("sha256")).unwrap();
    let cases = Library::new("cases", "1.0.0", &[], CASES.into(), &[&toolchain.id]);
    let archive = cases.archive().unwrap();
    let record = cases.record(&archive, Time::now());
    fs::write(cas.join("sha256").join(&record.archive.sha256), archive).unwrap();
    let hidden = format!("{SEVEN}\ncases::case!(hidden);\n");
    let (dir, m) = new_project(&home, &toolchain, "hides", "lib", &BTreeMap::from([("cases".to_string(), "1.0.0".to_string())]), &hidden);
    for tree in ["specs", "proofs", "lemmas"] {
        let _ = fs::remove_dir_all(dir.join(tree));
    }
    let releases = vec![rack_registry::Release { record, yanked: false }];
    let (run, err) = test_staged(&cancel, &s, &staged(&dir, &m, &toolchain_dir, &toolchain, releases, Some(cas)), &home.path().join("out-hidden"));
    let e = err.expect_err("a test that a can's macro writes");
    assert!(e.code == Code::TestFailed && e.to_string().contains("hides has code for its tests"), "{e}\n{}", diagnostics(&run));
    Ok(())
}

/// The proof steps that a run left under its export folder, each with the file that its record holds: KEY.tar of one that ran, or
/// KEY.taken of one whose result was taken.
fn gathered(export: &Path) -> BTreeMap<String, PathBuf> {
    fn into(dir: &Path, out: &mut BTreeMap<String, PathBuf>) {
        for e in fs::read_dir(dir).unwrap().flatten() {
            let name = e.file_name().into_string().unwrap();
            match name.strip_suffix(rack_bazel::RECORD_SUFFIX) {
                Some(step) => {
                    let files: Vec<PathBuf> = fs::read_dir(e.path()).unwrap().flatten().map(|e| e.path()).collect();
                    let [file] = &files[..] else { panic!("{name} holds {files:?}") };
                    assert!(out.insert(step.to_string(), file.clone()).is_none(), "{step} ran twice");
                }
                None if e.path().is_dir() => into(&e.path(), out),
                None => {}
            }
        }
    }
    let mut out = BTreeMap::new();
    into(&export.join(rack_bazel::GATHERED), &mut out);
    out
}

// Three members: mid uses floor, whose tests alone use gauge. A build and a test of mid prove floor and nothing of its tests, which do
// not even compile here, nor gauge; the test takes all that the build proved; a false contract of floor is refused through mid; and
// a run for all of them proves the tests of each.
fn a_member_is_proved_without_the_tests_below() -> Outcome {
    let (s, toolchain_dir, toolchain) = real_toolchain()?;
    let home = Home::new("below");
    let cancel = Cancel::new();
    let level = |body: &str, test: &str| format!("//! A level.\n\n/// Its level.\n#[total]\npub fn level() -> u8\n    ensures {{ result ≡ 7 }}\n{{\n    {body}\n}}\n\n#[test]\nfn is_seven() {{\n    assert!({test} == 7);\n}}\n");
    let top = home.path().join("ws");
    fs::create_dir_all(&top).unwrap();
    for (name, deps, test_deps, source) in [("gauge", vec![], vec![], level("7", "level()")), ("floor", vec![], vec!["gauge"], level("7", "gauge::missing()")), ("mid", vec!["floor"], vec![], level("floor::level()", "level()"))] {
        let of = |names: Vec<&str>| names.into_iter().map(|n| (n.to_string(), "0.1.0".to_string())).collect::<BTreeMap<_, _>>();
        let (made, mut m) = new_project(&home, &toolchain, name, "lib", &of(deps), &source);
        fs::remove_dir_all(made.join("specs")).unwrap();
        m.test_dependencies = of(test_deps);
        fs::write(made.join(rack_project::MANIFEST_FILE), m.text()).unwrap();
        fs::write(made.join(rack_project::MODULE_FILE), rack_project::generate_module(&m, &toolchain).unwrap()).unwrap();
        write_build(&made, &m);
        fs::rename(made, top.join(name)).unwrap();
    }
    fs::write(top.join(rack_project::WORKSPACE_FILE), "schema = 1\nmembers = [\"floor\", \"gauge\", \"mid\"]\n").unwrap();
    let workspace = rack_project::locate(&top).unwrap().read().unwrap();
    let floor = workspace.by_name("floor").unwrap().manifest.clone();
    let run = |targets: &[&str], given: &Path| Staged {
        workspace: workspace.clone(),
        targets: targets.iter().map(|t| t.to_string()).collect(),
        without_tests_below: true,
        results: Some(rack_bazel::KeptResults { folders: vec![("own".into(), given.to_path_buf())], gather: true }),
        ..staged(&top, &floor, &toolchain_dir, &toolchain, vec![], None)
    };
    let (none, own) = (home.path().join("none"), home.path().join("own"));
    fs::create_dir_all(&none).unwrap();
    fs::create_dir_all(&own).unwrap();
    let names = |steps: &BTreeMap<String, PathBuf>, ending: &str| steps.iter().filter(|(_, file)| file.to_string_lossy().ends_with(ending)).map(|(step, _)| step.clone()).collect::<Vec<_>>();

    let out = home.path().join("built");
    let (r, err) = build_staged(&cancel, &s, &run(&["mid"], &none), &out);
    err.unwrap_or_else(|e| panic!("a build of mid: {e}\n{}", diagnostics(&r)));
    let built = gathered(&out);
    let proved = ["floor.contracts", "floor.theorem", "floor.typing", "mid.contracts", "mid.tests.theorem", "mid.theorem", "mid.typing"];
    assert_eq!(names(&built, ".tar"), proved);
    for file in built.values() {
        fs::copy(file, own.join(file.file_name().unwrap())).unwrap();
    }

    let out = home.path().join("tested");
    let (r, err) = test_staged(&cancel, &s, &run(&["mid"], &own), &out);
    err.unwrap_or_else(|e| panic!("a test of mid: {e}\n{}", diagnostics(&r)));
    let tested = gathered(&out);
    assert_eq!(names(&tested, ".taken"), proved);
    let ran = names(&tested, ".tar");
    assert!(ran.contains(&"mid.tests.linked-theorem".to_string()) && ran.iter().all(|step| step.starts_with("mid.tests.") || step.starts_with("mid_test_")), "what the harness adds: {ran:?}");

    // All of them, with a test of floor's that compiles.
    let source = top.join("floor/src/lib.rt");
    fs::write(&source, level("7", "gauge::level()")).unwrap();
    let out = home.path().join("all");
    let (r, err) = check_staged(&cancel, &s, &run(&["gauge", "floor", "mid"], &none), &out);
    err.unwrap_or_else(|e| panic!("all of them: {e}\n{}", diagnostics(&r)));
    let all = names(&gathered(&out), ".tar");
    for step in ["gauge.tests.theorem", "floor.tests.theorem", "mid.tests.theorem"] {
        assert!(all.contains(&step.to_string()), "{all:?}");
    }

    fs::write(&source, level("8", "level()")).unwrap();
    let e = build_staged(&cancel, &s, &run(&["mid"], &none), &home.path().join("false")).1.expect_err("a build above a false contract");
    assert!(e.code == Code::ProofFailed && format!("{e:?}").contains("floor/src/lib.rt"), "{e:?}");
    Ok(())
}

/// Runs the quick check of a staged project as rack check does, with its lines.
/// Whether a process is this one or below it: another's sandbox may run the same on this machine.
fn is_ours(pid: u32) -> bool {
    let parent = |pid: u32| -> Option<u32> {
        let stat = fs::read_to_string(format!("/proc/{pid}/stat")).ok()?;
        stat.rsplit_once(") ")?.1.split(' ').nth(1)?.parse().ok()
    };
    std::iter::successors(Some(pid), |p| parent(*p)).take_while(|p| *p > 1).any(|p| p == std::process::id())
}

/// Ends the first process of the toolchain's compiler that this process has below it, that runs `step` of the crate `name`, with
/// `signal`. It says whether there was one before `done`.
fn end_step(step: &'static str, name: &'static str, signal: i32, done: std::sync::Arc<std::sync::atomic::AtomicBool>) -> std::thread::JoinHandle<bool> {
    let runs_it = move |pid: u32| {
        let line = fs::read(format!("/proc/{pid}/cmdline")).unwrap_or_default();
        let words: Vec<String> = line.split(|b| *b == 0).map(|w| String::from_utf8_lossy(w).into_owned()).collect();
        words[0].rsplit('/').next() == Some("rattle") && words.get(1).is_some_and(|w| w == step) && words.iter().any(|w| w.contains(name))
            && is_ours(pid)
    };
    std::thread::spawn(move || {
        while !done.load(std::sync::atomic::Ordering::Relaxed) {
            for pid in fs::read_dir("/proc").unwrap().flatten().filter_map(|e| e.file_name().to_str()?.parse::<u32>().ok()) {
                if runs_it(pid) {
                    // SAFETY: a signal to a process of this test's own sandbox.
                    return unsafe { libc::kill(pid as i32, signal) } == 0;
                }
            }
            std::thread::sleep(Duration::from_millis(1));
        }
        false
    })
}

// The compiler or the prover that a signal ends, whoever sent it, has no answer: the build is not finished, names the step and
// the signal, and leaves nothing of that step for a later build to take. A check says the same of its trial.
fn a_step_that_a_signal_ended_decides_nothing() -> Outcome {
    let (s, toolchain_dir, toolchain) = real_toolchain()?;
    let home = Home::new("ended");
    let (dir, m) = new_project(&home, &toolchain, "example", "lib", &BTreeMap::new(), "");
    let own = home.path().join("own");
    fs::create_dir_all(&own).unwrap();
    let st = staged(&dir, &m, &toolchain_dir, &toolchain, vec![], None);
    // As a build that keeps what it proves: the rules run its proof steps under a script of theirs.
    let keeping = Staged { results: Some(rack_bazel::KeptResults { folders: vec![("own".into(), own)], gather: true }), ..st.clone() };
    let ending = |step: &'static str, signal: i32, run: &dyn Fn() -> Option<rack_failure::Error>| {
        let done = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        let ender = end_step(step, "example", signal, done.clone());
        let err = run();
        done.store(true, std::sync::atomic::Ordering::Relaxed);
        assert!(ender.join().unwrap(), "no {step} step ran: {err:?}");
        err.unwrap_or_else(|| panic!("{step} was ended, and the run passed"))
    };
    let undecided = |e: &rack_failure::Error, says: &str| {
        assert!(e.code == Code::Unfinished && e.to_string().contains(says) && e.to_string().contains("that decides nothing") && !e.to_string().contains("does not check"), "{says}: {e}");
    };
    for (step, mnemonic, signal, name, st) in [
        ("contracts", "RattleContracts", libc::SIGTERM, "SIGTERM", &st),
        ("typing", "RattleTyping", libc::SIGKILL, "SIGKILL", &st),
        ("theorem", "RattleTheorem", libc::SIGSEGV, "SIGSEGV", &keeping),
        ("object", "RattleObject", libc::SIGTERM, "SIGTERM", &st),
    ] {
        let out = home.path().join(format!("out-{step}"));
        let e = ending(step, signal, &|| build_staged(&Cancel::new(), &s, st, &out).1.err());
        undecided(&e, &format!("({mnemonic}) was ended by {name}"));
        let kept = std::process::Command::new("find").arg(out.join(rack_bazel::GATHERED)).args(["-name", &format!("*.{step}.record")]).output().unwrap().stdout;
        assert!(kept.is_empty(), "{step}: {}", String::from_utf8_lossy(&kept));
    }
    // The prover's own no is one still.
    let good = fs::read_to_string(dir.join("src/lib.rt")).unwrap();
    edit(&dir.join("src/lib.rt"), "ensures { result ≡ specs.clamped value low high }", "ensures { result ≡ value }");
    let e = build_staged(&Cancel::new(), &s, &st, &home.path().join("out-false")).1.unwrap_err();
    // The crate's theorem and the one with its tests both rest on the contract, and Bazel stops at whichever of the two fails first.
    let refused = ["//:example", "//:example.tests"].map(|target| format!("a proof does not check: {target} (RattleTheorem)"));
    assert!(e.code == Code::ProofFailed && refused.iter().any(|says| e.to_string().contains(says)) && !e.failures.is_empty(), "{e}");
    fs::write(dir.join("src/lib.rt"), good).unwrap();
    let prepared = home.path().join("prepared");
    assert_eq!(quick(&s, &st, &prepared, None).0.unwrap(), Trial::Passed);
    edit(&dir.join("src/lib.rt"), "assert!(clamp(42, 10, 100) == 42);", "assert!(clamp(43, 10, 100) == 43);");
    let e = ending("theorem", libc::SIGTERM, &|| quick(&s, &st, &prepared, None).0.err());
    undecided(&e, "the check was ended by SIGTERM");
    assert_eq!(quick(&s, &st, &prepared, None).0.unwrap(), Trial::Passed, "after a check that was ended");
    Ok(())
}

fn quick(s: &dyn Confine, st: &Staged, prepared: &Path, only: Option<&str>) -> (Result<Trial, rack_failure::Error>, Vec<String>) {
    let inventory = rack_toolchain::parse_inventory(&fs::read(st.toolchain_dir.join(rack_schema::TOOLCHAIN_INVENTORY_NAME)).unwrap()).unwrap();
    let said = std::cell::RefCell::new(Vec::new());
    let say = |line: &str| said.borrow_mut().push(line.to_string());
    let cancel = Cancel::new();
    let result = (|| {
        let q = Quick::new(st, &inventory, &|| Ok(()), prepared, "the-toolchain", b"the lock", &say)?;
        let _held = q.prepare(&cancel, s, prepared, rack_project::Wait { limit: Duration::from_secs(60), progress: &Default::default(), stop: &|| false })?;
        q.trial(&cancel, s, only)
    })();
    (result, said.into_inner())
}

fn edit(file: &Path, old: &str, new: &str) {
    let text = fs::read_to_string(file).unwrap();
    assert_eq!(text.matches(old).count(), 1, "{} does not hold {old:?} exactly once", file.display());
    fs::write(file, text.replacen(old, new, 1)).unwrap();
}

/// The one error that rack reads in a check's report: its message, its line in src/lib.rt and what
/// its goals state.
fn one_error(report: &str) -> (String, usize, Vec<String>) {
    let err = rack_bazel::compiler_error(rack_failure::Error::new(Code::BuildFailed, "x"), report);
    match &err.failures[..] {
        [rack_failure::Failure::Compiler { message, place: Some(p), goals, .. }] if p.file == "src/lib.rt" => (message.clone(), p.line as usize, goals.iter().map(|g| g.text.clone()).collect()),
        other => panic!("{other:?} in {report}"),
    }
}

const PROVED: &str = "ensures { result ≡ specs.clamped value low high }";

// The edit loop on the real toolchain: a crate and its tests pass; a false contract is an open goal, by
// file and line, and only of the function named; an error in the source or in a test does not
// compile; a new source file and a new proof file need no new preparation.
fn quick_check_finds_what_a_build_would() -> Outcome {
    let (s, toolchain_dir, toolchain) = real_toolchain()?;
    let home = Home::new("quick");
    let (dir, m) = new_project(&home, &toolchain, "example", "lib", &BTreeMap::new(), "");
    let st = staged(&dir, &m, &toolchain_dir, &toolchain, vec![], None);
    let prepared = home.path().join("prepared");
    let check = |only: Option<&str>| quick(&s, &st, &prepared, only);

    let (first, said) = check(None);
    assert_eq!(first.unwrap(), Trial::Passed);
    assert!(said.len() == 2 && said[0].starts_with("preparing toolchain ") && said[1].starts_with("preparing example "), "{said:?}");
    let (again, said) = check(None);
    assert_eq!((again.unwrap(), said), (Trial::Passed, vec![]), "a second check prepared something");

    let lib = dir.join("src/lib.rt");
    let good = fs::read_to_string(&lib).unwrap();
    edit(&lib, PROVED, "ensures { result ≡ value }");
    match check(None).0.unwrap() {
        Trial::DoesNotProve(report) => {
            let (message, line, goals) = one_error(&report);
            assert!(message.contains("`clamp` has goals") && good.lines().nth(line - 1).is_some_and(|l| l.contains("fn clamp")), "line {line}: {report}");
            assert!(goals.iter().any(|g| g.contains("result ≡ value")), "{goals:?}");
        }
        other => panic!("a false contract: {other:?}"),
    }
    assert!(matches!(check(Some("clamp")).0.unwrap(), Trial::DoesNotProve(_)));
    let e = check(Some("no_such_function")).0.unwrap_err();
    assert_eq!(e.code, Code::InvalidArgument, "{e}");
    fs::write(&lib, &good).unwrap();

    fs::write(&lib, format!("{good}\nfn broken(x: u8) -> u8 {{ \"no\" }}\n")).unwrap();
    match check(None).0.unwrap() {
        Trial::DoesNotCompile(report) => {
            let (message, line, _) = one_error(&report);
            assert_eq!((message.as_str(), line), ("expected `u8`, found `&str`", good.lines().count() + 2), "{report}");
        }
        other => panic!("a type error: {other:?}"),
    }
    fs::write(&lib, format!("{good}\n#[test]\nfn wrong() {{ let x: u8 = \"no\"; }}\n")).unwrap();
    assert!(matches!(check(None).0.unwrap(), Trial::DoesNotCompile(_)), "a type error in a test");

    fs::write(&lib, format!("mod more;\n{good}")).unwrap();
    fs::write(dir.join("src/more.rt"), "#[total]\npub fn id(value: u8) -> u8\n    ensures { result ≡ value }\n{ value }\n").unwrap();
    fs::write(dir.join("proofs/More.antt"), "nonsense\n").unwrap();
    let (broken, said) = check(None);
    match broken.unwrap() {
        Trial::DoesNotProve(report) => assert!(report.contains("proofs/More.antt"), "{report}"),
        other => panic!("a broken proof file: {other:?}"),
    }
    assert_eq!(said, Vec::<String>::new(), "a new file prepared something");
    fs::remove_file(dir.join("proofs/More.antt")).unwrap();
    assert_eq!(check(None).0.unwrap(), Trial::Passed);
    Ok(())
}

// The trial of a crate with its tests proves nothing when it has none, and nothing that the tests
// replace: the crate as it ships is checked too, whatever tests it has.
fn quick_check_of_a_crate_without_tests() -> Outcome {
    let (s, toolchain_dir, toolchain) = real_toolchain()?;
    let home = Home::new("quick-no-tests");
    let (dir, m) = new_project(&home, &toolchain, "kindcheck", "lib", &BTreeMap::new(), "");
    for tree in ["specs", "proofs", "lemmas"] {
        let _ = fs::remove_dir_all(dir.join(tree));
    }
    let st = staged(&dir, &m, &toolchain_dir, &toolchain, vec![], None);
    let prepared = home.path().join("prepared");
    let lib = dir.join("src/lib.rt");
    let check = |source: &str, only: Option<&str>| {
        fs::write(&lib, source).unwrap();
        let started = std::time::Instant::now();
        let got = quick(&s, &st, &prepared, only).0;
        println!("{:?} for {only:?} of {source:?}", started.elapsed());
        got
    };
    let open = |got: Result<Trial, rack_failure::Error>, what: &str| match got.unwrap() {
        Trial::DoesNotProve(report) => assert!(report.contains("overflow_add-result") && report.contains("`next` has goals"), "{what}: {report}"),
        other => panic!("{what}: {other:?}"),
    };

    const OPEN: &str = "#![total]\npub fn next(x: u8) -> u8 { x + 1 }\n";
    const EMPTY: &str = "\n#[cfg(test)]\nmod tests {}\n";
    const ONE: &str = "\n#[test]\nfn one() { let _ = next(1); }\n";
    const GOOD: &str = "#![total]\npub fn next(x: u8) -> u8 { x }\n";
    open(check(OPEN, None), "no test module");
    open(check(&format!("{OPEN}{EMPTY}"), None), "an empty test module");
    open(check(&format!("{OPEN}{ONE}"), None), "one test");
    open(check(OPEN, Some("next")), "no test module, by name");

    // A pass, by a name too, and with tests again after a check that found none.
    assert_eq!(check(GOOD, None).unwrap(), Trial::Passed);
    assert_eq!(check(GOOD, Some("next")).unwrap(), Trial::Passed);
    assert_eq!(check(&format!("{GOOD}{ONE}"), None).unwrap(), Trial::Passed);
    assert_eq!(check(&format!("{GOOD}{ONE}"), Some("one")).unwrap(), Trial::Passed, "a name that only the tests have");
    for source in [GOOD.to_string(), format!("{GOOD}{ONE}")] {
        let e = check(&source, Some("no_such_function")).unwrap_err();
        assert_eq!(e.code, Code::InvalidArgument, "{e}");
    }
    assert!(matches!(check("#![total]\npub fn next(x: u8) -> u8 { \"no\" }\n", None).unwrap(), Trial::DoesNotCompile(_)), "a type error without tests");

    // What a Rust file ships and its tests replace.
    fs::remove_file(&lib).unwrap();
    let rust = |body: &str| fs::write(dir.join("src/lib.rs"), format!("#[cfg(not(test))]\npub fn at(p: *const u8) -> u8 {{ {body} }}\n\n#[test]\nfn one() {{}}\n")).unwrap();
    rust("unsafe { *p }");
    match quick(&s, &st, &prepared, None).0.unwrap() {
        Trial::DoesNotProve(report) => assert!(report.contains("`at` has goals"), "{report}"),
        other => panic!("what the tests replace: {other:?}"),
    }
    rust("let _ = p; 0");
    assert_eq!(quick(&s, &st, &prepared, None).0.unwrap(), Trial::Passed);
    Ok(())
}

// The tests rest on the crate with its tests, where a Rust file may leave out what it ships: that
// has to be proved before rack says that every proof was checked.
fn tests_pass_only_with_the_shipped_crate_proved() -> Outcome {
    let (s, toolchain_dir, toolchain) = real_toolchain()?;
    let home = Home::new("tests-shipped");
    let (dir, m) = new_project(&home, &toolchain, "shipped", "lib", &BTreeMap::new(), "");
    for tree in ["specs", "proofs"] {
        fs::remove_dir_all(dir.join(tree)).unwrap();
    }
    fs::remove_file(dir.join("src/lib.rt")).unwrap();
    let st = staged(&dir, &m, &toolchain_dir, &toolchain, vec![], None);
    let run = |body: &str, out: &str| {
        fs::write(dir.join("src/lib.rs"), format!("#[cfg(not(test))]\npub fn at(p: *const u8) -> u8 {{ {body} }}\n\n#[test]\nfn one() {{}}\n")).unwrap();
        test_staged(&Cancel::new(), &s, &st, &home.path().join(out))
    };
    let (ran, err) = run("unsafe { *p }", "out-open");
    assert_eq!(err.as_ref().err().map(|e| e.code), Some(Code::ProofFailed), "an open goal of what ships: {err:?}\n{}", diagnostics(&ran));
    let (ran, err) = run("let _ = p; 0", "out-proved");
    if let Err(e) = err {
        panic!("test: {e}\n{}", diagnostics(&ran));
    }
    let tests = ran.unwrap().outcome.unwrap().tests;
    assert_eq!(tests, BTreeMap::from([("//:shipped_test".to_string(), "PASSED".to_string())]));
    Ok(())
}

// A check takes none of the toolchain's files that changed, says when it makes a damaged part again, and
// goes on.
fn quick_check_reads_only_what_it_checked() -> Outcome {
    let (s, toolchain_dir, toolchain) = real_toolchain()?;
    let home = Home::new("quick-harm");
    let (dir, m) = new_project(&home, &toolchain, "example", "lib", &BTreeMap::new(), "");
    let prepared = home.path().join("prepared");
    let st = staged(&dir, &m, &toolchain_dir, &toolchain, vec![], None);
    assert_eq!(quick(&s, &st, &prepared, None).0.unwrap(), Trial::Passed);

    // The same toolchain with one file changed, of links to the installed one.
    let changed = home.path().join("toolchain");
    let out = std::process::Command::new("cp").args(["-Rs", "--no-preserve=mode"]).arg(&toolchain_dir).arg(&changed).output().unwrap();
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    let read = "rattle/logic/specs/src/Lib.antt";
    let text = fs::read_to_string(toolchain_dir.join(read)).unwrap();
    fs::remove_file(changed.join(read)).unwrap();
    fs::write(changed.join(read), format!("{text}\n")).unwrap();
    let e = quick(&s, &staged(&dir, &m, &changed, &toolchain, vec![], None), &prepared, None).0.unwrap_err();
    assert!(e.code == Code::Integrity && e.to_string().contains(read), "{e}");

    let cache = dir.join(".rack/check/cache/files/logic");
    fs::write(&cache, "x").unwrap();
    let (got, said) = quick(&s, &st, &prepared, None);
    assert_eq!(got.unwrap(), Trial::Passed);
    assert_eq!(said, ["starting the quick check's cache again: what is there is damaged"]);
    let script = dir.join(".rack/check/project/files/trial.sh");
    fs::write(&script, "exit 0\n").unwrap();
    let (got, said) = quick(&s, &st, &prepared, None);
    assert_eq!(got.unwrap(), Trial::Passed);
    assert_eq!(said, ["preparing example for quick checks: what is there is damaged"]);
    Ok(())
}

/// The argument that makes this test binary check the project of its second argument, with the
/// shared parts in its third: a check that a test can kill.
const PREPARE_HERE: &str = "check-here";

// A check killed while the shared part is made, and again while it is put in place, leaves no part
// at its place, and the next check makes it as if none had run.
fn quick_check_survives_a_kill() -> Outcome {
    let (s, toolchain_dir, toolchain) = real_toolchain()?;
    let home = Home::new("quick-kill");
    let (dir, m) = new_project(&home, &toolchain, "example", "lib", &BTreeMap::new(), "");
    let prepared = home.path().join("prepared");
    let temps = || -> Vec<PathBuf> { fs::read_dir(&prepared).map(|d| d.flatten().map(|e| e.path()).filter(|p| p.file_name().unwrap().to_string_lossy().starts_with(".rack-tmp-")).collect()).unwrap_or_default() };
    // Bazel is at work; then the files are in the new part, which has no record yet.
    let making = || temps().iter().any(|t| t.join("seed/.rack").exists());
    let putting = || temps().iter().any(|t| t.join("files").exists());
    for (at, reached) in [("making", &making as &dyn Fn() -> bool), ("putting", &putting)] {
        let mut check = std::process::Command::new("systemd-run")
            .args(["--user", "--scope", "--quiet", "-p", "Delegate=yes", "--"])
            .arg(std::env::current_exe().unwrap())
            .arg(PREPARE_HERE)
            .args([&dir, &prepared])
            .spawn()
            .unwrap();
        let started = std::time::Instant::now();
        while !reached() {
            assert!(check.try_wait().unwrap().is_none() && started.elapsed() < Duration::from_secs(120), "the check never came to {at}");
            std::thread::sleep(Duration::from_millis(2));
        }
        check.kill().unwrap();
        check.wait().unwrap();
        assert!(!prepared.join("the-toolchain").exists(), "killed while {at}, the check left a part");
        assert!(!temps().is_empty(), "killed while {at}, the check left nothing to clear, so it was not {at}");
    }
    let (got, said) = quick(&s, &staged(&dir, &m, &toolchain_dir, &toolchain, vec![], None), &prepared, None);
    assert_eq!(got.unwrap(), Trial::Passed);
    assert_eq!(said, [format!("preparing toolchain {} for quick checks, once for all projects", toolchain.id), "preparing example for quick checks".into()]);
    assert_eq!(temps(), Vec::<PathBuf>::new(), "what the killed checks left is still there");
    Ok(())
}

/// Compiles sum.c by the computer's C compiler.
const COMPILES: &str = r#"#![dialect(Rust)]
use process::Command;
use std::env;

fn run(command: &mut Command) {
    assert!(command.status().unwrap().success());
}

fn main() {
    let out = env::var("OUT_DIR").unwrap();
    let object = format!("{out}/sum.o");
    run(Command::new("cc").args(["-O2", "-c", "sum.c", "-o", object.as_str()]));
    run(Command::new("ar").args(["crs", format!("{out}/libsum.a").as_str(), object.as_str()]));
    println!("cargo::rustc-link-search=native={out}");
    println!("cargo::rustc-link-lib=static=sum");
    println!("cargo::rerun-if-changed=sum.c");
}
"#;
const SUM: &str = "#include <stddef.h>\nunsigned sum(const unsigned char *all, size_t n) {\n    unsigned s = 0;\n    while (n--) s += all[n];\n    return s;\n}\n";
const CALLS_C: &str = "//! Ends with a sum that C makes.\n\nmod ffi {\n    unsafe extern \"C\" {\n        #[total]\n        pub safe fn sum(all: &[u8]) -> u32;\n    }\n}\n\nfn main() -> u8 {\n    if ffi::sum(&[20, 20, 2]) == 42 { 42 } else { 1 }\n}\n\n#[test]\nfn sums() {\n    assert!(ffi::sum(&[1, 2]) == 3);\n}\n";

// What the end-to-end gate of the same shows through rack's command line, which runs on Linux alone: a toolchain is installed from its archive, and
// a project's build script compiles C, which the program then calls. On a Mac such a program gets no verdict, and its foreign code is beside it.
fn a_program_calls_the_c_that_its_build_script_compiled() -> Outcome {
    use rack_registrytest::{Catalog, Origin, platform_record, record, root};
    if std::env::var("RACK_SUPPORTED_HOST").as_deref() != Ok("1") {
        return Err("needs a supported host: run with RACK_SUPPORTED_HOST=1".into());
    }
    let Some(archive) = std::env::var_os("RACK_TEST_ARCHIVE") else {
        return Err("needs a toolchain's archive for this platform: set RACK_TEST_ARCHIVE to it".into());
    };
    let archive = fs::read(archive).unwrap();
    let top = tar::Archive::new(flate2::read::GzDecoder::new(&archive[..])).entries().unwrap().next().unwrap().unwrap().path().unwrap().components().next().unwrap().as_os_str().to_str().unwrap().to_string();
    let manifest = rack_transport::read_member(&archive[..], &format!("{top}/{}", rack_schema::TOOLCHAIN_MANIFEST_NAME), 1 << 20).unwrap().unwrap();
    let manifest = ToolchainManifest::parse(&manifest).unwrap();

    let (home, origin, issued) = (Home::new("staged-c"), Origin::new(), Time::now().add(-60));
    let on_mac = manifest.target == rack_schema::MACOS_ARM64;
    // The catalog names Linux's file, and the list beside it a Mac's.
    let linux = ToolchainManifest { target: rack_schema::platform(rack_schema::LINUX_X86_64).unwrap().target.clone(), ..manifest.clone() };
    let r = record(&linux, &archive, rack_schema::Status::Active, issued);
    let files = if on_mac { vec![platform_record(&manifest, &archive, rack_schema::MACOS_ARM64, issued)] } else { vec![] };
    files.iter().for_each(|f| origin.put_file(f, archive.clone()));
    // It is large, and what this process holds counts against what a build may have.
    origin.put_toolchain(&r, archive);
    Catalog { sequence: 1, issued, previous: None, toolchains: vec![r], cans: vec![], files, before: None, before_cans: None }.serve(&origin);
    let (catalog_policy, archive_policy, toolchain_policy, recorded_policy) = origin.policies();
    let at = home.path().join("home");
    let manager = rack_toolchain::Manager {
        dirs: rack_toolchain::Dirs::from_env(|k| (k == "HOME").then(|| at.clone().into_os_string())).unwrap(),
        root: root(),
        catalog_policy,
        archive_policy,
        toolchain_policy,
        recorded_policy,
        host: rack_toolchain::Host::system(),
        now: None,
        lock_wait: Duration::from_secs(10),
        progress: Default::default(),
        told_old: Default::default(),
    };
    let cancel = Cancel::new();
    manager.install(&cancel, &manifest.id).unwrap();

    let sandbox = || Sandbox::new(&manager.dirs.scratches()).map(|s| Box::new(s) as Box<dyn Confine>);
    let e = rack_workflow::Env {
        manager: &manager,
        sandbox: &sandbox,
        jobs: 4,
        memory_mb: manager.host.memory_to_plan(&rack_bazel::NO_LIMITS, None).unwrap(),
        limits: manager.host.bounds(rack_bazel::NO_LIMITS).unwrap(),
        progress: Default::default(),
        lock_wait: Duration::from_secs(10),
        downloads: None,
        with: None,
        cancel: &cancel,
    };
    let dir = rack_project::init(home.path(), "app", "bin", &manifest).unwrap().path;
    for (file, text) in [("build.rt", COMPILES), ("sum.c", SUM), ("src/main.rt", CALLS_C)] {
        fs::write(dir.join(file), text).unwrap();
    }
    let here = rack_workflow::Pick::Here;
    rack_workflow::lock(&e, &dir, &rack_workflow::LockOptions { regenerate: false, update: vec![], offline: false }).unwrap();
    rack_workflow::check(&e, &dir, &here, false, None).unwrap();
    let built = rack_workflow::build(&e, &dir, &here, false).unwrap();
    assert!(built.proofs_checked, "{built:?}");
    let ran = rack_workflow::run(&e, &dir, &here, false, &|program| Ok(Command::new(program).output().unwrap())).unwrap();
    assert_eq!(ran.status.code(), Some(42), "{ran:?}");
    let verified = rack_workflow::verify(&e, &dir, &here, false, None).unwrap();
    assert_eq!((verified.scripts.clone(), verified.over_foreign.is_empty()), (vec!["app".to_string()], !on_mac), "{verified:?}");
    if !on_mac {
        let assumed: Vec<_> = verified.assumed["app"].iter().map(|a| (a.krate.as_str(), a.symbol.as_str())).collect();
        assert_eq!(assumed, [("app", "sum")]);
    }
    Ok(())
}

/// A library that calls C, and has no test.
const SIZE_BY_C: &str = "//! A size that C tells.\n\nmod ffi {\n    unsafe extern \"C\" {\n        #[total]\n        pub safe fn abs(n: i32) -> i32;\n    }\n}\n\n/// Its size.\n#[total]\npub fn size(n: i32) -> i32 {\n    ffi::abs(n)\n}\n";

// Nothing in a build links a library. Before one is published, a program of rack's own is linked over it.
fn a_library_over_c_is_linked_without_a_test() -> Outcome {
    let (s, toolchain_dir, toolchain) = real_toolchain()?;
    let home = Home::new("linked");
    let cancel = Cancel::new();
    let (dir, m) = new_project(&home, &toolchain, "sums", "lib", &BTreeMap::new(), SIZE_BY_C);
    for tree in ["specs", "proofs", "lemmas"] {
        let _ = fs::remove_dir_all(dir.join(tree));
    }
    let st = staged(&dir, &m, &toolchain_dir, &toolchain, vec![], None);
    let code = st.workspace.code(&st.top, &Default::default()).unwrap();
    let st = Staged { code, links: true, ..st };
    let (run, err) = build_staged(&cancel, &s, &st, &home.path().join("out"));
    if let Err(e) = err {
        panic!("a library over the C library: {e}\n{}", diagnostics(&run));
    }
    let linked = |out: &str| fs::read_to_string(home.path().join(out).join("logs").join(rack_bazel::EVENTS_LOG)).unwrap().contains("sums_linked_test");
    assert!(linked("out"), "the program over the library is not among what was built");
    let (run, err) = build_staged(&cancel, &s, &Staged { links: false, ..st }, &home.path().join("out-alone"));
    err.unwrap_or_else(|e| panic!("the library alone: {e}\n{}", diagnostics(&run)));
    assert!(!linked("out-alone"), "a build for its own sake links a program of rack's");
    Ok(())
}

/// The real sandbox for a build script, and Bazel played: it gives a build.rt itself for the program that it compiles it to, and of a build it keeps
/// what it was given to read of the script, and goes no further.
struct ScriptsOnly {
    /// Made for the first script that runs confined.
    sandbox: std::sync::OnceLock<Sandbox>,
    left: Arc<Mutex<BTreeMap<String, Vec<u8>>>>,
}

impl ScriptsOnly {
    fn sandbox(&self) -> &Sandbox {
        self.sandbox.get_or_init(|| Sandbox::new(&std::env::temp_dir().join("rack-scratches")).unwrap_or_else(|e| panic!("the supported host cannot make a sandbox: {e}")))
    }
}

const NO_FURTHER: &str = "the script's part is done";

impl Confine for ScriptsOnly {
    fn root(&self) -> &str {
        // Linux's sandbox has its paths at the root, whichever it is.
        if cfg!(target_os = "linux") { "" } else { self.sandbox().root() }
    }

    fn run(&self, cancel: &Cancel, spec: &rack_bazel::Spec) -> rack_failure::Result<rack_bazel::RunResult> {
        let Some(program) = spec.results.iter().find(|r| r.ends_with(".build_script.program")) else {
            if spec.export_bytes.is_some() {
                return self.sandbox().run(cancel, spec);
            }
            let left = tree(&spec.input.as_ref().unwrap().join(".rack/ran"));
            // Bazel is asked for its graph before it compiles the script.
            if left.is_empty() && spec.command.iter().any(|w| w == "mod") {
                let graph = r#"{"key":"<root>","name":"","dependencies":[{"key":"rattle@_","name":"rattle","dependencies":[]}]}"#;
                spec.stdout.as_ref().unwrap().lock().unwrap().write_all(graph.as_bytes()).unwrap();
                return Ok(rack_bazel::RunResult::default());
            }
            *self.left.lock().unwrap() = left;
            return Err(rack_failure::Error::new(Code::Internal, NO_FURTHER));
        };
        let (stage, out) = (spec.input.as_ref().unwrap(), spec.export_dir.as_ref().unwrap());
        for file in &spec.results {
            let to = out.join("results").join(file);
            fs::create_dir_all(to.parent().unwrap()).unwrap();
            if file == program { let _ = fs::copy(stage.join("build.rt"), to).unwrap(); } else { fs::write(to, "a library").unwrap() }
        }
        fs::create_dir_all(out.join("logs")).unwrap();
        fs::write(out.join("logs").join(rack_bazel::EVENTS_LOG), "{\"id\":{},\"finished\":{}}\n").unwrap();
        Ok(rack_bazel::RunResult::default())
    }
}

/// Every file below a folder, by its path there, with what it holds; none of a folder that is not there.
fn tree(top: &Path) -> BTreeMap<String, Vec<u8>> {
    fn walk(top: &Path, dir: &Path, all: &mut BTreeMap<String, Vec<u8>>) {
        for e in fs::read_dir(dir).into_iter().flatten().map(|e| e.unwrap()) {
            if e.file_type().unwrap().is_dir() { walk(top, &e.path(), all) } else { drop(all.insert(e.path().strip_prefix(top).unwrap().to_string_lossy().into_owned(), fs::read(e.path()).unwrap())) }
        }
    }
    let mut all = BTreeMap::new();
    walk(top, top, &mut all);
    all
}

/// What the registry's build and its tests make of a crate with this script, each with what was left for a build to read. `script` is given the folder that the
/// test has for itself, the installed toolchain and the downloaded archives, each of whose files is compared before and after.
fn at_the_registry(script: &dyn Fn(&Path, &Path, &Path) -> String) -> Result<Vec<(rack_failure::Error, BTreeMap<String, Vec<u8>>)>, String> {
    use rack_registrytest::{Catalog, Origin, SyntheticToolchain, record, root};
    if std::env::var("RACK_SUPPORTED_HOST").as_deref() != Ok("1") {
        return Err("needs a supported host: run with RACK_SUPPORTED_HOST=1".into());
    }
    let (home, origin, issued) = (Home::new("staged-script"), Origin::new(), Time::now().add(-60));
    let mut made = SyntheticToolchain::new("0.1.0");
    made.manifest.compiler_sha256 = rack_registrytest::digest(&made.entries["bin/rattle"].body);
    let archive = made.archive();
    let r = record(&made.manifest, &archive, rack_schema::Status::Active, issued);
    origin.put_toolchain(&r, archive);
    Catalog { sequence: 1, issued, previous: None, toolchains: vec![r], cans: vec![], files: vec![], before: None, before_cans: None }.serve(&origin);
    // Linux's computer, whose toolchain this is, on a Mac too: only the sandbox is the real one.
    let mut host = rack_toolchain::Host::system();
    host.root = home.path().join("host");
    for (file, text) in [("proc/cpuinfo", "processor\t: 0\nflags\t\t: fpu sse2 avx avx2\n"), ("proc/meminfo", "MemTotal:       32809472 kB\n"), ("etc/os-release", "ID=ubuntu\nVERSION_ID=\"24.04\"\n")] {
        fs::create_dir_all(host.root.join(file).parent().unwrap()).unwrap();
        fs::write(host.root.join(file), text).unwrap();
    }
    (host.os, host.arch, host.free_bytes) = ("linux".into(), "amd64".into(), Box::new(|_: &Path| Ok(1 << 40)));
    let (catalog_policy, archive_policy, toolchain_policy, recorded_policy) = origin.policies();
    let at = home.path().join("home");
    let manager = rack_toolchain::Manager {
        dirs: rack_toolchain::Dirs::from_env(|k| (k == "HOME").then(|| at.clone().into_os_string())).unwrap(),
        root: root(),
        catalog_policy,
        archive_policy,
        toolchain_policy,
        recorded_policy,
        host,
        now: None,
        lock_wait: Duration::from_secs(10),
        progress: Default::default(),
        told_old: Default::default(),
    };
    let cancel = Cancel::new();
    manager.install(&cancel, "0.1.0").unwrap();
    let left = Arc::new(Mutex::new(BTreeMap::new()));
    let sandbox = || Ok(Box::new(ScriptsOnly { sandbox: Default::default(), left: left.clone() }) as Box<dyn Confine>);
    let e = rack_workflow::Env {
        manager: &manager,
        sandbox: &sandbox,
        jobs: 2,
        memory_mb: 2048,
        // The scratch has room for more than a script may leave.
        limits: Limits { memory_bytes: Some(4 << 30), scratch_bytes: Some(2 << 30), timeout: Some(Duration::from_secs(60)), ..REGISTRY_LIMITS },
        progress: Default::default(),
        lock_wait: Duration::from_secs(10),
        downloads: None,
        with: None,
        cancel: &cancel,
    };
    let inst = manager.use_toolchain(&cancel, "0.1.0").unwrap();
    let dir = rack_project::init(home.path(), "app", "bin", &inst.manifest).unwrap().path;
    let (own, cas) = (home.path().join("own"), manager.dirs.cas());
    for (file, text) in [("login", "a secret"), ("results/proved", "what was proved"), ("other/src/lib.rt", "another author's")] {
        fs::create_dir_all(own.join(file).parent().unwrap()).unwrap();
        fs::write(own.join(file), text).unwrap();
    }
    fs::write(dir.join("build.rt"), script(&own, &inst.dir, &cas)).unwrap();
    let m = rack_project::read_manifest(&dir).unwrap();
    fs::write(dir.join("BUILD.bazel"), rack_project::generate_build(&m, rack_project::project_shows(&dir).unwrap()).unwrap()).unwrap();
    let there = || [&own, &inst.dir, &cas, &dir.join("src")].map(|top| tree(top));
    let (before, req) = (there(), rack_publish::CheckRequest { dir: dir.clone(), toolchain: inst.manifest.clone(), releases: vec![], cas: cas.clone() });
    assert!(before.iter().all(|files| !files.is_empty()));
    let mut ends = vec![];
    for build in [true, false] {
        let end = if build { rack_workflow::registry_prove(&e, &inst, None, None, &req).map(drop) } else { rack_workflow::registry_test(&e, &inst, None, None, &req).map(drop) };
        assert!(there() == before, "a script changed what the toolchain, the archives, the results or another can has");
        ends.push((end.unwrap_err(), std::mem::take(&mut *left.lock().unwrap())));
    }
    inst.release().unwrap();
    Ok(ends)
}

// A script tries what one that means harm would, and says what it could do. Started outside the sandbox, by whoever runs this, it can do every one.
fn a_build_script_reaches_nothing_at_the_registry() -> Outcome {
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    // SAFETY: this binary runs its tests one after another, and nothing else of it runs now.
    unsafe { std::env::set_var("RACK_TEST_SECRET", "a secret") };
    let home = std::env::var("HOME").unwrap();
    let ends = at_the_registry(&|own, toolchain, cas| {
        let (own, toolchain, cas) = (own.display(), toolchain.display(), cas.display());
        format!(r#"#!/bin/bash
could=
try() {{ what=$1; shift; if ("$@") > /dev/null 2>&1; then could="$could $what"; fi; }}
adds() {{ echo changed >> "$1"; }}
connects() {{ exec 3<> "/dev/tcp/127.0.0.1/{port}"; }}
try read-a-login cat '{own}/login'
try read-a-variable test -n "$RACK_TEST_SECRET"
try read-the-home ls '{home}'
try read-another-can cat '{own}/other/src/lib.rt'
try change-another-can adds '{own}/other/src/lib.rt'
try change-the-results adds '{own}/results/proved'
try change-the-toolchain adds '{toolchain}/bin/rattle'
try add-an-archive adds '{cas}/new'
try reach-the-network connects
try signal-rack kill -0 {pid}
echo "cargo::error=it could:$could."
"#, pid = std::process::id())
    })?;
    for (e, _) in &ends {
        assert!(e.code == Code::BuildFailed && e.message.contains(" says that it cannot go on: it could:. It ran in rack's sandbox"), "{e}");
    }
    // rack itself copies a library that a script names: not from where the script could not read.
    let ends = at_the_registry(&|own, _, _| format!("#!/bin/sh\necho cargo::rustc-link-search={}\necho cargo::rustc-link-lib=login\n", own.display()))?;
    for (e, left) in &ends {
        assert!(e.code == Code::BuildFailed && e.message.contains(" has libraries looked for in ") && left.is_empty(), "{e}");
    }
    Ok(())
}

fn a_build_script_leaves_plain_files_and_no_more_than_so_many() -> Outcome {
    // What it leaves reaches the build, a link among its own files as the file, and C is compiled by the computer's own tools.
    let ends = at_the_registry(&|_, _, _| "#!/bin/sh\nset -e\nprintf 'int one(void) { return 1; }' > one.c\ncc -c one.c -o \"$OUT_DIR/one.o\"\nar crs \"$OUT_DIR/libone.a\" \"$OUT_DIR/one.o\"\nmkdir \"$OUT_DIR/deep\"; echo made > \"$OUT_DIR/deep/made.rt\"; ln -s deep/made.rt \"$OUT_DIR/link.rt\"\nls \"$FETCH_DIR\"\necho cargo::rustc-env=BY=$OUT_DIR\n".into())?;
    for (e, left) in &ends {
        assert!(e.message.contains(NO_FURTHER), "{e}");
        assert_eq!(left.keys().map(String::as_str).collect::<Vec<_>>(), ["out/deep/made.rt", "out/libone.a", "out/link.rt", "out/one.o", "said"]);
        assert_eq!((&left["out/link.rt"][..], &left["said"][..]), (&b"made\n"[..], &b"cargo::rustc-env=BY=@OUT_DIR@\n"[..]));
    }
    // A Mac's sandbox does not let the file be looked up that the link leads to.
    let outside = if cfg!(target_os = "macos") { ", a link to /etc/passwd, cannot be resolved: Operation not permitted" } else { " resolves to /etc/passwd, outside /scratch" };
    let outside = format!("left files that rack does not take: trees/script-out/x{outside}");
    for (what, script, why) in [
        ("a link to the system's", "ln -s /etc/passwd \"$OUT_DIR/x\"", outside.as_str()),
        ("a link to its crate's files", "ln -s \"$PWD/src\" \"$OUT_DIR/x\"", "left a link in OUT_DIR that leads out of it: x"),
        ("a pipe", "mkfifo \"$OUT_DIR/x\"", "left files that rack does not take: trees/script-out/x is not a regular file"),
        ("two names that a Mac takes for one", "echo > \"$OUT_DIR/x\"; echo > \"$OUT_DIR/X\"", "left files that rack does not take"),
        ("too much", "head -c 1200000000 /dev/zero > \"$OUT_DIR/x\"", "left files that rack does not take"),
        ("too many", "cd \"$OUT_DIR\"; seq 17000 | xargs touch", "left files that rack does not take: trees/script-out holds more than 16384 files"),
        // Its own status, and words like the sandbox's.
        ("a failure of its own", "echo 'rack sandbox: cannot export: x' >&2; exit 125", "failed, with status 125"),
    ] {
        for (e, left) in at_the_registry(&|_, _, _| format!("#!/bin/sh\n{script}\n"))? {
            assert!(e.code == Code::BuildFailed && e.message.contains(why) && left.is_empty(), "{what}: {e}");
        }
    }
    Ok(())
}
