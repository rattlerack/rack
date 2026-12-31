//! A program published as a can, on the real toolchain, through the CLI: a program that uses a can and has a test of
//! its own is installed from its project and prepared by its author, and reviewed, built, published and signed by the
//! maintainer as a library is; a fresh user installs it by name, runs it, updates it and uninstalls it. The registry's proof
//! results of the program and of its can are taken, and with --verify none is; whatever is changed on the way is refused, and
//! what was installed stays.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use rack_e2e::*;
use rack_publish::Built;
use rack_registrytest::{Origin, Outcome};
use serde_json::Value;

use crate::build_scripts::{COMPILES, SUM};
use crate::publication::{Registry, commit_project};
use crate::several;

/// The program: its test is of the can's function, and its exit status tells its version.
fn source(status: u8) -> String {
    format!(
        "//! Ends with the status {status}.\n\n/// 200, lowered to 100.\n#[total]\nfn lowered() -> u8 {{\n    ranges::clamp(200, 10, 100)\n}}\n\nfn main() -> u8 {{\n    if lowered() == 100 {{ {status} }} else {{ 1 }}\n}}\n\n#[test]\nfn is_lowered() {{\n    assert!(lowered() == 100);\n}}\n"
    )
}

/// The status that the installed command ends with, or none where it is not there.
fn status(user: &Place, name: &str) -> Option<i32> {
    Command::new(command(user, name)).env_clear().status().ok()?.code()
}

fn command(user: &Place, name: &str) -> PathBuf {
    user.home.join("data/rattlerack/bin").join(name)
}

/// An author and the maintainer, who are at one place here.
struct Maker<'a> {
    rack: &'a Path,
    a: Place,
    site: &'a Site,
    origin: &'a Origin,
    toolchain: String,
    registry: Registry,
    /// The number of the catalog that is served.
    catalog: i64,
}

impl Maker<'_> {
    /// Has the author prepare the committed project, and the maintainer publish it in a new catalog. `before` are the tables of the
    /// can's earlier versions; it returns them with this one's, and the checked build.
    fn publish(&mut self, project: &Path, version: &str, before: &str) -> (String, Built) {
        let name = project.file_name().unwrap().to_str().unwrap();
        let prepared = self.a.cli(self.rack, project, 0, &["can", "prepare", "--out", self.a.work().join(format!("{name}-{version}")).to_str().unwrap()]);
        let table = format!("{before}{}\n", fs::read_to_string(text(&prepared["versionPath"])).unwrap());
        let listed = self.registry.list(&self.a, project, version, &table);
        let out = self.site.path().join(format!("build-{name}-{version}"));
        let b = self.registry.build(&self.a, &listed, &self.toolchain, &out, text(&prepared["sha256"]));
        self.registry.publish(&self.a, self.origin, &listed, &self.toolchain, &out, &b);
        self.catalog += 1;
        self.registry.deploy(&self.a, self.origin, self.catalog);
        (table, b)
    }
}

/// Every record of a published can that a user fetches, each with its bytes: the archive, the proof report and its results.
fn assets(b: &Built, toolchain: &str) -> Vec<(&'static str, String, Vec<u8>)> {
    let results = b.parsed.results.as_ref().expect("the release's proof results");
    vec![
        ("archive", b.record.archive.url.clone(), b.archive.clone()),
        ("proof report", b.record.proof_report_url_by_toolchain[toolchain].clone(), b.report.clone()),
        ("proof results", results.url.clone(), b.results.clone().expect("the release's proof results")),
    ]
}

/// Starts a registry with the real toolchain, and gives the one who makes its cans, who has rack and the toolchain, to `run` with rack and the
/// toolchain's id.
fn with_maker(name: &str, run: impl FnOnce(&Path, &str, &mut Maker)) -> Outcome {
    let (rack, archive) = real_toolchain()?;
    let manifest = manifest_of(&archive);
    if !manifest.bazel.build_flags.iter().any(|f| f == "--define=reuse=off") {
        return Err(format!("needs a toolchain that takes proof results, and {} takes none", manifest.id));
    }
    let origin = public_origin()?;
    let issued = a_minute_ago();
    let toolchain = publish_toolchain(&origin, &manifest, &archive, issued);
    let site = Site::new(name, &origin);
    let a = site.place("a");
    // Every catalog is the registry's own: rack refuses another one with the number of one that it trusts.
    let registry = Registry::start(&rack, &site, &a, &toolchain);
    registry.deploy(&a, &origin, 1);
    a.rack(&rack, 0, &["toolchain", "install", &manifest.id]);
    a.rack(&rack, 0, &["toolchain", "default", &manifest.id]);
    let mut maker = Maker { rack: &rack, a, site: &site, origin: &origin, toolchain: manifest.id.clone(), registry, catalog: 1 };
    run(&rack, &manifest.id, &mut maker);
    Ok(())
}

/// Makes and publishes the library ranges, which clamps.
fn publish_ranges(rack: &Path, maker: &mut Maker) -> Built {
    let work = maker.a.work();
    maker.a.cli(rack, &work, 0, &["init", "ranges", "--kind", "lib"]);
    let ranges = work.join("ranges");
    rack_registrytest::fill_in(&ranges);
    // Its functions do nothing beside giving their results: a program that is held to that can call only a library that says so.
    fs::write(ranges.join("specs/Allows.antt"), several::allows("  (\"\", no_more),\n")).unwrap();
    edit(&ranges.join("specs/Lib.antt"), "from Prim.Native.Nat use ℕ\n", "pub mod Allows\nfrom Prim.Native.Nat use ℕ\n");
    maker.a.cli(rack, &ranges, 0, &["lock"]);
    commit_project(&ranges);
    maker.publish(&ranges, "0.1.0", "").1
}

/// Fills in what publishing the program `name` asks of its author.
fn fill_in(project: &Path, name: &str) {
    fs::copy(repository().join("LICENSE"), project.join("LICENSE")).unwrap();
    let fields = format!("description = \"Ends with a status\"\nhomepage = \"https://cans.test/{name}\"\nlicense = \"Apache-2.0\"\n\n[dependencies]\n");
    edit(&project.join("rack.toml"), "\n[dependencies]\n", &fields);
}

pub fn a_program_is_published_and_installed() -> Outcome {
    with_maker("e2e-programs", one_program)
}

fn one_program(rack: &Path, id: &str, maker: &mut Maker) {
    let (site, origin) = (maker.site, maker.origin);
    // A library, and the program that uses it.
    let work = maker.a.work();
    let of_can = publish_ranges(rack, maker);
    maker.a.cli(rack, &work, 0, &["init", "framed", "--kind", "bin"]);
    let framed = work.join("framed");
    fs::remove_dir_all(framed.join("specs")).unwrap();
    fs::write(framed.join("src/main.rt"), source(0)).unwrap();
    fill_in(&framed, "framed");
    maker.a.cli(rack, &framed, 0, &["add", "ranges@0.1.0"]);
    maker.a.cli(rack, &framed, 0, &["lock"]);
    commit_project(&framed);
    // Its author has it as a command before it is published.
    let own = maker.a.cli(rack, &work, 0, &["install", "--path", framed.to_str().unwrap()]);
    assert!(own["version"] == "0.1.0" && own["installed"] == true && own["notProved"] == Value::Array(vec![]), "the project's program: {own}");
    assert_eq!(status(&maker.a, "framed"), Some(0));
    let own = || maker.a.rack(rack, 0, &["install", "--list"])["programs"].clone();
    assert!(own().as_array().unwrap().len() == 1 && own()[0]["name"] == "framed" && own()[0]["state"] == "installed" && own()[0]["project"] == framed.to_str().unwrap(), "{}", own());
    maker.a.rack(rack, 0, &["uninstall", "framed"]);
    assert!(own() == Value::Array(vec![]) && fs::symlink_metadata(command(&maker.a, "framed")).is_err());
    let (tables, first) = maker.publish(&framed, "0.1.0", "");
    let r = &first.parsed;
    assert!(r.graph.len() == 1 && r.graph[0].name == "ranges" && r.build.targets[0] == "//:framed" && r.test.as_ref().unwrap().targets[0] == "//:framed_test", "the program's proof report: {r:?}");

    // A fresh user, who has nothing of rack's yet: the toolchain comes with the first program.
    let user = site.place("user");
    let home = user.home.clone();
    let install = |want: i32, args: &[&str]| user.cli(rack, &home, want, &[&["install"], args].concat());
    let installed = install(0, &["framed"]);
    assert!(installed["version"] == "0.1.0" && installed["installed"] == true && installed["toolchain"] == id, "{installed}");
    let counts = &installed["proofResults"];
    assert!(counts["published"].as_u64() >= Some(6) && counts["taken"] == counts["published"] && counts["proved"] == 0 && installed["provedHere"] == false, "each result of the program and its can is the registry's: {installed}");
    assert_eq!(status(&user, "framed"), Some(0));
    assert_eq!(install(0, &["framed"])["installed"], false);

    // Changed on the way: whichever of the six files it is, the install is refused, and what is there stays.
    let cache = home.join("cache/rattlerack");
    let forget = |b: &Built| {
        let archive = cache.join("cas/sha256").join(&b.record.archive.sha256);
        if archive.exists() {
            fs::remove_file(archive).unwrap();
        }
        rack_project::remove_tree(&cache.join("proofs")).unwrap();
    };
    for (whose, b) in [("ranges", &of_can), ("framed", &first)] {
        for (what, url, bytes) in assets(b, id) {
            forget(&of_can);
            forget(&first);
            let mut changed = bytes.clone();
            let middle = changed.len() / 2;
            changed[middle] ^= 1;
            origin.put(&url, changed);
            let refused = install(4, &["framed", "--force"]);
            origin.put(&url, bytes);
            assert_eq!(refused["code"], "INTEGRITY", "the {what} of {whose} with one bit changed: {refused}");
            assert_eq!(status(&user, "framed"), Some(0), "after the changed {what} of {whose}");
        }
    }

    // With --verify every proof is checked here, though the results are at hand.
    assert!(install(0, &["framed", "--force"])["proofResults"]["taken"].as_u64() > Some(0));
    let proved = install(0, &["framed", "--verify"]);
    assert!(proved["installed"] == true && proved["provedHere"] == true && proved["proofResults"].is_null(), "{proved}");
    assert_eq!(status(&user, "framed"), Some(0));

    // The next version, which the same command installs.
    fs::write(framed.join("src/main.rt"), source(7)).unwrap();
    edit(&framed.join("rack.toml"), "version = \"0.1.0\"", "version = \"0.2.0\"");
    maker.a.cli(rack, &framed, 0, &["lock"]);
    git(&framed, &["add", "-A"]);
    git(&framed, &["commit", "-q", "-m", "framed 0.2.0"]);
    maker.publish(&framed, "0.2.0", &tables);
    user.rack(rack, 0, &["search", "framed"]);
    let list = || user.rack(rack, 0, &["install", "--list"])["programs"].clone();
    assert!(list()[0]["version"] == "0.1.0" && list()[0]["newer"] == "0.2.0", "{}", list());
    let updated = install(0, &["framed"]);
    assert!(updated["version"] == "0.2.0" && updated["replaced"] == "0.1.0", "{updated}");
    assert_eq!(status(&user, "framed"), Some(7));

    user.rack(rack, 0, &["uninstall", "framed"]);
    assert!(list() == Value::Array(vec![]) && fs::symlink_metadata(command(&user, "framed")).is_err());
    let left: Vec<_> = fs::read_dir(home.join("data/rattlerack/programs")).unwrap().map(|e| e.unwrap().path()).collect();
    assert!(left.is_empty(), "an uninstall left {left:?}");

    released_rack_goes_on(site, &framed);
}

/// A rack from before programs takes the catalog that lists one, and adds the library that stands beside it.
fn released_rack_goes_on(site: &Site, project: &Path) {
    let Some(old) = std::env::var_os("RACK_E2E_RACK_BEFORE").map(PathBuf::from) else {
        println!("without RACK_E2E_RACK_BEFORE, what an older rack makes of the catalog is not checked");
        return;
    };
    let place = site.place("before");
    let found = place.rack(&old, 0, &["search", ""]);
    let names: Vec<&str> = found["cans"].as_array().unwrap().iter().map(|c| text(&c["name"])).collect();
    assert_eq!(names, ["framed", "ranges"]);
    assert_eq!(place.rack(&old, 0, &["info", "framed"])["version"], "0.2.0");
    // A project of the author's that does not use the library yet, which an old rack can read.
    let plain = place.work().join("plain");
    copy_into(&[project.join("src"), project.join("proofs")], &plain);
    let toolchain = rack_project::read_manifest(project).unwrap().toolchain;
    fs::write(plain.join("rack.toml"), rack_schema::Manifest::new("plain", "bin", "0.1.0", &toolchain).text()).unwrap();
    assert_eq!(place.cli(&old, &plain, 0, &["add", "ranges@0.1.0"])["name"], "ranges");
}

/// Two programs, of which one uses a can, has a test and a limit on what its functions do, and starts nothing; beside them two in C, one the command, and
/// a file. All of it is one can.
pub fn a_package_of_several_programs_is_published_and_installed() -> Outcome {
    with_maker("e2e-several-published", |rack, id, maker| {
        publish_ranges(rack, maker);
        let work = maker.a.work();
        maker.a.cli(rack, &work, 0, &["init", "viewer", "--kind", "bin"]);
        let viewer = work.join("viewer");
        several::lay_viewer(&viewer);
        let worker = |status: u8| {
            for folder in ["specs", "proofs"] {
                fs::create_dir_all(viewer.join("src/bin/page-worker").join(folder)).unwrap();
            }
            // As rack init writes it for the program of src/main.rt: the tactic that answers what the call of the can asks for.
            fs::copy(repository().join("templates/bin/proofs/Lib.antt"), viewer.join("src/bin/page-worker/proofs/Lib.antt")).unwrap();
            fs::write(viewer.join("src/bin/page-worker/main.rt"), source(status)).unwrap();
            fs::write(viewer.join("src/bin/page-worker/specs/Lib.antt"), "pub mod Allows\n").unwrap();
            fs::write(viewer.join("src/bin/page-worker/specs/Allows.antt"), several::allows("  (\"\", no_more),\n")).unwrap();
        };
        worker(5);
        fill_in(&viewer, "viewer");
        maker.a.cli(rack, &viewer, 0, &["add", "ranges@0.1.0"]);
        maker.a.cli(rack, &viewer, 0, &["lock"]);
        commit_project(&viewer);
        let (tables, b) = maker.publish(&viewer, "0.1.0", "");
        assert_eq!(b.record.kinds.iter().map(|k| k.word()).collect::<Vec<_>>(), ["installed-files", "programs"]);
        let (r, tests) = (&b.parsed, b.parsed.test.as_ref().unwrap());
        assert_eq!((r.build.targets.join(" "), tests.targets.join(" ")), ("@a_helper//:a_helper @idle//:idle @page_worker//:page_worker".into(), "@page_worker//:page_worker_test".into()));
        assert!(r.graph.len() == 1 && r.tests.len() == 1 && r.results.is_some(), "{r:?}");

        // By its name, for somebody who has nothing: every result is the registry's.
        let user = maker.site.place("user");
        let home = user.home.clone();
        let install = |args: &[&str]| user.cli(rack, &home, 0, &[&["install"], args].concat());
        let installed = install(&["viewer"]);
        let counts = &installed["proofResults"];
        assert!(installed["toolchain"] == id && installed["provedHere"] == false && counts["proved"] == 0 && counts["published"].as_u64() > Some(6), "{installed}");
        assert_eq!((status(&user, "viewer"), &installed["foreign"]), (Some(42), &serde_json::json!(["counts", "viewer"])));
        let there = |version: &str| -> std::collections::BTreeSet<String> {
            ["viewer", "counts", "a-helper", "idle", "page-worker", "share/words.txt"].iter().map(|f| format!("viewer/{version}/{f}")).chain([format!("viewer/{version}.json")]).collect()
        };
        let programs = home.join("data/rattlerack/programs");
        assert_eq!(several::files(&programs), there("0.1.0"));
        assert_eq!(Command::new(programs.join("viewer/0.1.0/page-worker")).env_clear().status().unwrap().code(), Some(5));
        let proved = install(&["viewer", "--verify"]);
        assert!(proved["provedHere"] == true && proved["proofResults"].is_null() && status(&user, "viewer") == Some(42), "{proved}");

        // The next version takes the place of the whole folder.
        worker(6);
        edit(&viewer.join("rack.toml"), "version = \"0.1.0\"", "version = \"0.2.0\"");
        maker.a.cli(rack, &viewer, 0, &["lock"]);
        git(&viewer, &["add", "-A"]);
        git(&viewer, &["commit", "-q", "-m", "viewer 0.2.0"]);
        maker.publish(&viewer, "0.2.0", &tables);
        user.rack(rack, 0, &["search", "viewer"]);
        assert_eq!(install(&["viewer"])["replaced"], "0.1.0");
        assert_eq!((several::files(&programs), Command::new(programs.join("viewer/0.2.0/page-worker")).env_clear().status().unwrap().code()), (there("0.2.0"), Some(6)));
        user.rack(rack, 0, &["uninstall", "viewer"]);
        assert!(several::files(&programs).is_empty() && fs::symlink_metadata(command(&user, "viewer")).is_err());
    })
}

/// A sum that C makes, which the build script compiles, and a test of it.
const SUMS: &str = "\nmod ffi {\n    unsafe extern \"C\" {\n        #[total]\n        pub safe fn sum(all: &[u8]) -> u32;\n    }\n}\n\n/// The sum of these bytes.\n#[total]\npub fn sum(all: &[u8]) -> u32 {\n    ffi::sum(all)\n}\n\n#[test]\nfn sums() {\n    assert!(sum(&[1, 2]) == 3);\n}\n";

/// A library that brings C and the build script that compiles it goes the whole way: its author prepares it, the maintainer reviews, builds, tests,
/// publishes and signs it, and somebody who has neither its source nor a build of it uses it in a program, which calls the C.
pub fn a_library_with_c_is_published_and_used() -> Outcome {
    with_maker("e2e-published-c", |rack, id, maker| {
        let work = maker.a.work();
        maker.a.cli(rack, &work, 0, &["init", "sums", "--kind", "lib"]);
        let sums = work.join("sums");
        rack_registrytest::fill_in(&sums);
        for (file, text) in [("build.rt", COMPILES), ("sum.c", SUM)] {
            fs::write(sums.join(file), text).unwrap();
        }
        let source = fs::read_to_string(sums.join("src/lib.rt")).unwrap();
        fs::write(sums.join("src/lib.rt"), source + SUMS).unwrap();
        maker.a.cli(rack, &sums, 0, &["lock"]);
        commit_project(&sums);
        let (_, b) = maker.publish(&sums, "0.1.0", "");
        assert!(b.parsed.tests.len() == 1 && b.parsed.graph.is_empty(), "{:?}", b.parsed);

        let user = maker.site.place("user");
        user.rack(rack, 0, &["toolchain", "install", id]);
        user.rack(rack, 0, &["toolchain", "default", id]);
        user.cli(rack, &user.work(), 0, &["init", "app", "--kind", "bin"]);
        let app = user.work().join("app");
        fs::write(app.join("src/main.rt"), "//! Ends with a sum that the C of a can makes.\n\nfn main() -> u8 {\n    if sums::sum(&[20, 20, 2]) == 42 { 42 } else { 1 }\n}\n").unwrap();
        user.cli(rack, &app, 0, &["add", "sums@0.1.0"]);
        user.cli(rack, &app, 0, &["lock"]);
        let built = user.cli(rack, &app, 0, &["build"]);
        assert!(built["verdict"] == true && built["proofsChecked"] == true && built["proofResults"]["published"].as_u64() > Some(0), "{built}");
        assert_eq!(user.raw(rack, &app, &["run"]).code, 42);
        let verified = user.cli(rack, &app, 0, &["verify"]);
        assert!(verified["buildScripts"] == serde_json::json!(["sums"]) && verified["assumed"][0]["function"] == "sums::ffi::sum", "{verified}");
    })
}
