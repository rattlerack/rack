//! The T03 to T06 gates on the real toolchain, through the CLI: projects made from the templates,
//! resolved and locked through Bazel against the signed fixture catalog, built, tested, verified
//! and run frozen from their lock, online and offline, and from a fresh path. Each rack command
//! runs as the only process of a delegated scope of its own, as the sandbox requires.

use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::Command;

use rack_e2e::*;
use rack_registrytest::{Catalog, Library, Origin, Outcome, REGISTRY_ID, SyntheticToolchain, digest, fixtures, publish, record};
use rack_schema::{Lock, ToolchainRecord, Status};
use serde_json::Value;

use crate::proof_results::{records, store};

const DIAMOND_PROGRAM: &str = "//! Exits with the level of the base that the graph selected.

#[total]
fn main() -> u8 {
    left::left()
}

#[test]
fn both_sides_agree() {
    assert!(left::left() == right::right());
}
";

/// What the gates share.
struct Gate {
    rack: PathBuf,
    origin: Origin,
    site: Site,
    /// The place the projects are at.
    a: Place,
    /// Its work folder.
    work: PathBuf,
    catalog: Catalog,
    toolchain: ToolchainRecord,
}

pub fn t03_to_t06_projects() -> Outcome {
    let (rack, archive) = real_toolchain()?;
    let origin = public_origin()?;
    let manifest = manifest_of(&archive);
    let issued = a_minute_ago();
    let toolchain = publish_toolchain(&origin, &manifest, &archive, issued);
    // A toolchain the catalog lists and no place installs.
    let other = SyntheticToolchain::new("0.9.0");
    let other = record(&other.manifest, &other.archive(), Status::Active, issued);
    let mut libraries = fixtures(&manifest.id, "0.9.0");
    libraries.extend(many_libraries(&manifest.id));
    let cans = publish(Some(&origin), &libraries, issued).unwrap();
    let catalog = Catalog { sequence: 1, issued, previous: None, toolchains: vec![toolchain.clone(), other], cans, files: vec![], before: None, before_cans: None };
    deploy(&origin, &catalog);
    let site = Site::new("e2e-projects", &origin);
    let a = site.place("a");
    a.rack(&rack, 0, &["toolchain", "install", &manifest.id]);
    a.rack(&rack, 0, &["toolchain", "default", &manifest.id]);
    let work = a.work();
    let mut gate = Gate { rack, origin, site, a, work, catalog, toolchain };
    t03(&gate);
    the_manifest(&gate);
    let lock = t04(&gate);
    t05(&mut gate, &lock);
    t06(&gate, &lock);
    Ok(())
}

impl Gate {
    fn cli(&self, dir: &Path, want: impl Into<Want>, args: &[&str]) -> Value {
        self.a.cli(&self.rack, dir, want, args)
    }

    /// rack from `dir` fails with this exit status and error code; returns its message.
    fn refused(&self, dir: &Path, exit: i32, code: &str, args: &[&str]) -> Value {
        let e = self.cli(dir, exit, args);
        assert_eq!(e["code"], code, "rack {args:?}: {e}");
        e
    }
}

fn read(p: &Path) -> Vec<u8> {
    fs::read(p).unwrap_or_else(|e| panic!("{}: {e}", p.display()))
}

/// Projects made from the templates, their lock, and what a hand edit does.
fn t03(g: &Gate) {
    let demo = g.work.join("demo");
    let made = g.cli(&g.work, 0, &["init", "demo", "--kind", "bin"]);
    assert!(made["path"] == demo.to_str().unwrap() && made["name"] == "demo" && made["toolchain"] == g.toolchain.id.as_str(), "init bin: {made}");
    g.cli(&g.work, 0, &["init", "example", "--kind", "lib"]);
    // The same name, kind and toolchain give the same files anywhere.
    let elsewhere = g.a.home.join("elsewhere");
    fs::create_dir_all(&elsewhere).unwrap();
    g.cli(&elsewhere, 0, &["init", "demo", "--kind", "bin"]);
    assert_eq!(files(&demo), files(&elsewhere.join("demo")), "two inits differ");
    for (exit, code, args) in [
        (2, "INVALID_ARGUMENT", &["init", "Demo", "--kind", "bin"][..]),
        (2, "INVALID_ARGUMENT", &["init", "rattle", "--kind", "lib"]),
        (2, "INVALID_ARGUMENT", &["init", "demo", "--kind", "bin"]),
        (2, "INVALID_ARGUMENT", &["init", "other", "--kind", "tool"]),
        (3, "TOOLCHAIN_MISSING", &["init", "other", "--kind", "bin", "--toolchain", "9.9.9"]),
    ] {
        g.refused(&g.work, exit, code, args);
    }

    let manifest_file = demo.join("rack.toml");
    let good = read(&manifest_file);
    for bad in [
        "schema = 1\nname = \"demo\"\nkind = \"bin\"\nversion = \"0.1.0\"\ntoolchain = \"0.1.0\"\nregistry = \"https://elsewhere.test\"\n",
        "schema = 1\nname = \"demo\"\nname = \"demo\"\nkind = \"bin\"\nversion = \"0.1.0\"\ntoolchain = \"0.1.0\"\n",
        "schema = 1\nname = \"demo\"\nkind = \"bin\"\nversion = \"0.1.0\"\ntoolchain = \"0.1.0\"\n\n[dependencies]\nhex_ = \"1.0.0\"\n",
    ] {
        fs::write(&manifest_file, bad).unwrap();
        g.refused(&demo, 2, "INVALID_MANIFEST", &["lock"]);
    }
    fs::write(&manifest_file, good).unwrap();

    let lock_file = demo.join("rack.lock");
    let first = g.cli(&demo, 0, &["lock"]);
    let lock = read(&lock_file);
    assert!(first["lockSha256"] == digest(&lock).as_str() && first["catalogSequence"] == 1 && cans(&first).is_empty(), "lock: {first}");
    // A hand edit of a generated file: build refuses the stale lock, lock refuses to overwrite, and
    // --regenerate replaces it, keeping a copy.
    let module = demo.join("MODULE.bazel");
    let generated = read(&module);
    fs::write(&module, [&generated[..], b"bazel_dep(name = \"rules_cc\", version = \"0.1.1\")\n"].concat()).unwrap();
    let e = g.refused(&demo, 5, "STALE_LOCK", &["build"]);
    assert!(text(&e["message"]).contains("--regenerate"), "build with a hand edit: {e}");
    let e = g.refused(&demo, 2, "INVALID_MANIFEST", &["lock"]);
    assert_eq!(e["details"]["files"], "MODULE.bazel", "lock with a hand edit: {e}");
    let second = g.cli(&demo, 0, &["lock", "--regenerate"]);
    assert_eq!(read(&module), generated, "--regenerate did not restore the generated MODULE.bazel");
    let kept = files(&g.a.home.join("data/rattlerack/replaced")).keys().filter(|p| p.file_name().unwrap().to_string_lossy().starts_with("MODULE.bazel.hand-edited-")).count();
    assert_eq!(kept, 1, "copies of the hand-edited MODULE.bazel");
    // The same manifest and snapshot give the same lock bytes.
    assert!(read(&lock_file) == lock && second["lockSha256"] == first["lockSha256"], "a second lock of the same manifest and snapshot differs");
}

/// The forty libraries of section 11's synthetic catalog that depend on nothing, one release each.
fn many_libraries(toolchain: &str) -> Vec<Library> {
    let many: Vec<Library> = scale_libraries(toolchain).into_iter().filter(|l| l.deps.is_empty() && l.version == "1.0.4").skip(1).take(40).collect();
    assert_eq!(many.len(), 40);
    many
}

/// A fresh library from its one manifest to its can: rack.toml keeps its author's comments
/// and layout through rack's edits, neither makes the lock stale, more dependencies than thirty-two
/// lock and build, and publishing needs the fields only publishing needs.
fn the_manifest(g: &Gate) {
    g.cli(&g.work, 0, &["init", "fresh", "--kind", "lib"]);
    let fresh = g.work.join("fresh");
    rack_registrytest::fill_in(&fresh);
    let manifest_file = fresh.join("rack.toml");
    let mut mine = String::from_utf8(read(&manifest_file)).unwrap().replace("[dependencies]\n", "[dependencies] # many\n");
    for l in many_libraries(&g.toolchain.id) {
        mine.push_str(&format!("  {} = '{}'\n", l.name, l.version));
    }
    fs::write(&manifest_file, &mine).unwrap();
    g.cli(&fresh, 0, &["add", "base@1.1.0"]);
    mine = mine.replace("# many\n", "# many\n  base = \"1.1.0\"\n");
    assert_eq!(String::from_utf8(read(&manifest_file)).unwrap(), mine, "add changed more than its own entry");
    let locked = g.cli(&fresh, 0, &["lock"]);
    assert_eq!(cans(&locked).len(), 41, "lock: {locked}");
    fs::write(&manifest_file, format!("# My library.\n\n{}", mine.replace('\'', "\""))).unwrap();
    g.cli(&fresh, 0, &["deps"]);
    assert_eq!(g.cli(&fresh, 0, &["build"])["proofsChecked"], true);
    let out = g.work.join("fresh-prepared");
    let p = g.cli(&fresh, 0, &["can", "prepare", "--out", out.to_str().unwrap()]);
    let tree = rack_publish::read_project(&fresh, &[]).unwrap();
    assert!(tree.get("rack.toml").unwrap() == read(&manifest_file), "the can's rack.toml is not its author's");
    assert_eq!(p["sha256"], digest(&rack_publish::pack("fresh", "0.1.0", &tree).unwrap()).as_str(), "the archive is not of those files");
    assert!(p["versionPath"].is_null(), "a project in no repository has a table for the index: {p}");

    edit(&manifest_file, "homepage = ", "# homepage = ");
    g.cli(&fresh, 0, &["lock"]);
    let e = g.refused(&fresh, 8, "POLICY", &["can", "prepare", "--out", g.work.join("no-homepage").to_str().unwrap()]);
    assert!(text(&e["message"]).contains("homepage: is required to publish"), "prepare with no homepage: {e}");
}

/// Dependencies resolved through Bazel. Returns the diamond's lock.
fn t04(g: &Gate) -> Vec<u8> {
    let app = g.work.join("app");
    g.cli(&g.work, 0, &["init", "app", "--kind", "bin"]);
    fs::write(app.join("src/main.rt"), DIAMOND_PROGRAM).unwrap();
    let added = g.cli(&app, 0, &["add", "left@1.0.0"]);
    assert!(added["lockStale"] == true && added["minimum"] == "1.0.0", "add: {added}");
    g.cli(&app, 0, &["add", "right@1.0.0"]);
    for (exit, code, requested) in
        [(5, "RESOLUTION", "base@1.3.0"), (5, "YANKED", "yanked@1.0.0"), (4, "REVOKED", "revoked@1.0.0"), (5, "RESOLUTION", "other_toolchain@1.0.0")]
    {
        g.refused(&app, exit, code, &["add", requested]);
    }
    // base 1.1.0 is the largest requested minimum, not the newest 1.2.0.
    let locked = g.cli(&app, 0, &["lock"]);
    assert_eq!(cans(&locked), ["base@1.1.0", "left@1.0.0", "right@1.0.0"]);
    let lock_file = app.join("rack.lock");
    let lock = read(&lock_file);
    check_lock(&lock, &g.toolchain, &g.catalog);
    let deps = g.cli(&app, 0, &["deps"]);
    let labels: Vec<(&str, &str)> = deps["cans"].as_array().unwrap().iter().map(|p| (text(&p["name"]), text(&p["label"]))).collect();
    assert_eq!(labels, [("base", "transitive"), ("left", "direct"), ("right", "direct")]);

    // Each failure leaves rack.lock as it was.
    let unchanged = |what: &str| assert!(read(&lock_file) == lock, "{what} changed rack.lock");
    for (requested, code, mention) in [
        ("major@1.0.0", "RESOLUTION", "one major version"),
        ("cycle_a@1.0.0", "RESOLUTION", "cycle"),
        ("on_missing@1.0.0", "RESOLUTION", "phantom"),
        ("on_yanked@1.0.0", "YANKED", "yanked@1.0.0"),
    ] {
        g.cli(&app, 0, &["add", requested]);
        let e = g.refused(&app, 5, code, &["lock"]);
        assert!(text(&e["message"]).contains(mention), "lock with {requested}: {e}");
        unchanged(&format!("a failed lock with {requested}"));
        g.cli(&app, 0, &["remove", requested.split('@').next().unwrap()]);
    }
    g.refused(&app, 5, "RESOLUTION", &["update", "left@1.0.1"]);
    unchanged("a failed update");
    // The manifest is back as it was locked: the lock is fresh again.
    g.cli(&app, 0, &["deps"]);

    // Tampering is caught, and nothing re-locks.
    let manifest_file = app.join("rack.toml");
    let good = read(&manifest_file);
    edit(&manifest_file, "right = \"1.0.0\"", "right = \"1.0.1\"");
    g.refused(&app, 5, "STALE_LOCK", &["deps"]);
    g.refused(&app, 5, "STALE_LOCK", &["build"]);
    unchanged("a build with a tampered manifest");
    fs::write(&manifest_file, good).unwrap();
    let tampered = |change: &dyn Fn(&mut rack_schema::LockedCan), name: &str| {
        let mut l = Lock::parse(&lock).unwrap();
        change(l.cans.iter_mut().find(|p| p.name == name).unwrap());
        rack_schema::canonical(&l.value()).unwrap()
    };
    for (what, bytes) in
        [("a version", tampered(&|p| p.version = "1.2.0".into(), "base")), ("a digest", tampered(&|p| p.archive_sha256 = digest(b"another archive"), "left"))]
    {
        assert!(bytes != lock, "tampering {what} changed nothing");
        fs::write(&lock_file, &bytes).unwrap();
        let e = g.cli(&app, Want::AnyFailure, &["build"]);
        assert!(e["code"] == "STALE_LOCK" || e["code"] == "INTEGRITY", "a lock with {what} tampered: {e}");
        assert!(read(&lock_file) == bytes, "rack rewrote a lock with {what} tampered");
    }
    fs::write(&lock_file, &lock).unwrap();
    let again = g.cli(&app, 0, &["lock"]);
    unchanged("locking the same manifest and snapshot again");
    assert_eq!(again["lockSha256"], digest(&lock).as_str());
    lock
}

/// Frozen builds, the cache and offline.
fn t05(g: &mut Gate, lock: &[u8]) {
    let app = g.work.join("app");
    let fetched = g.cli(&app, 0, &["fetch"]);
    assert!(fetched["prepared"] == true && cans(&fetched).len() == 3, "fetch: {fetched}");
    let toolchain = g.a.raw(&g.rack, &app, &["path", "toolchain"]).stdout;
    assert!(Path::new(toolchain.trim_end()).join("rattle/library").is_dir() && toolchain.starts_with(g.a.home.to_str().unwrap()), "rack path toolchain: {toolchain:?}");
    let built = g.cli(&app, 0, &["build"]);
    let program = g.a.kept(&app, "out/app");
    assert!(built["artifactPath"] == program.to_str().unwrap() && built["proofsChecked"] == true && built["target"] == "//:app", "build: {built}");
    assert_eq!(fs::metadata(&program).unwrap().permissions().mode() & 0o7777, 0o755, "the program's mode");
    assert_eq!(Command::new(&program).status().unwrap().code(), Some(11), "the program's exit status, base 1.1.0's level");
    let program_sha256 = file_sha256(&program);

    // No registry: online fails, offline works from the warm cache.
    g.origin.server.stop();
    g.refused(&app, 4, "NETWORK", &["build"]);
    fs::remove_file(&program).unwrap();
    g.cli(&app, 0, &["--offline", "build"]);
    assert_eq!(file_sha256(&program), program_sha256, "the offline build made another program");
    assert_eq!(g.cli(&app, 0, &["--offline", "test"])["passed"], true);
    // Prune keeps the archive of the installed toolchain and the proof results that the builds here left of it, and what is kept
    // for projects that are there, and drops the cans' archives, which the offline build then misses; a fetch brings them back.
    let archives = || -> Vec<String> {
        let mut names: Vec<String> = fs::read_dir(g.a.home.join("cache/rattlerack/cas/sha256")).unwrap().map(|e| e.unwrap().file_name().into_string().unwrap()).collect();
        names.sort();
        names
    };
    let toolchain = &g.toolchain.archive;
    assert!(archives().len() > 1 && archives().contains(&toolchain.sha256), "the cached archives: {:?}", archives());
    let results = records(&g.a);
    assert!(!results.is_empty() && results.keys().all(|p| p.starts_with(&toolchain.sha256)), "the proof results kept: {results:?}");
    let of_results: u64 = results.keys().map(|p| fs::metadata(store(&g.a).join(p)).unwrap().len()).sum();
    let pruned = g.cli(&app, 0, &["cache", "prune"]);
    assert!(pruned["removedBytes"].as_i64().unwrap() > 0, "prune: {pruned}");
    let of_projects = rack_project::bytes_under(&g.a.home.join("cache/rattlerack/projects")).unwrap();
    assert_eq!(pruned["retainedBytes"], toolchain.size_bytes as u64 + of_results + of_projects, "the toolchain's archive, {} proof results of {of_results} bytes, and what is kept for projects, of {of_projects}", results.len());
    assert_eq!(pruned["projects"], serde_json::json!([]), "a project that is there was cleared");
    assert_eq!(archives(), [toolchain.sha256.as_str()], "the archives that prune left");
    assert_eq!(records(&g.a), results, "prune changed the proof results of an installed toolchain");
    g.refused(&app, 3, "CACHE_MISS", &["--offline", "build"]);
    g.origin.server.resume().unwrap();
    g.cli(&app, 0, &["fetch"]);

    // A fresh path: a new home, deeper, with only the project's committed files.
    let b = g.site.place("b/deeper/still");
    b.rack(&g.rack, 0, &["toolchain", "install", &g.toolchain.id]);
    let copy = b.work().join("app");
    for f in ["rack.toml", "rack.lock", "MODULE.bazel", "BUILD.bazel", "src/main.rt", "proofs/Lib.antt", "specs/Lib.antt"] {
        let to = copy.join(f);
        fs::create_dir_all(to.parent().unwrap()).unwrap();
        fs::write(to, read(&app.join(f))).unwrap();
    }
    b.cli(&g.rack, &copy, 0, &["fetch"]);
    g.origin.server.stop();
    let elsewhere = b.cli(&g.rack, &copy, 0, &["--offline", "build"]);
    assert_eq!(file_sha256(text(&elsewhere["artifactPath"])), program_sha256, "the build from a fresh path made another program");
    b.cli(&g.rack, &copy, 0, &["--offline", "test"]);
    assert!(read(&copy.join("rack.lock")) == lock, "the fresh path's build changed the lock");
    g.origin.server.resume().unwrap();
}

/// Proofs, tests, verification and runs.
fn t06(g: &Gate, lock: &[u8]) {
    let app = g.work.join("app");
    let verified = g.cli(&app, 0, &["verify"]);
    assert!(verified["proofsChecked"] == true && verified["lockSha256"] == digest(lock).as_str(), "verify: {verified}");
    let report = fs::read_to_string(text(&verified["trustReportPath"])).unwrap();
    assert!(report.contains("not a production-safety guarantee") && report.contains("base@1.1.0"), "the trust report:\n{report}");
    // rack run passes the program's status through.
    let ran = g.a.raw(&g.rack, &app, &["run"]);
    assert!(ran.code == 11 && ran.stderr.contains("exited with status 11"), "run: {ran:?}");
    // Once it is built, it is started without a build, until a source changes.
    let ran = g.a.raw(&g.rack, &app, &["run"]);
    assert!(ran.code == 11 && ran.stderr.contains("uses the program built at "), "a second run: {ran:?}");
    let main = app.join("src/main.rt");
    let source = fs::read_to_string(&main).unwrap();
    fs::write(&main, format!("{source}\n")).unwrap();
    let ran = g.a.raw(&g.rack, &app, &["run"]);
    assert!(ran.code == 11 && ran.stderr.contains("builds again: src/main.rt has changed"), "a run after a change: {ran:?}");
    fs::write(&main, source).unwrap();
    // A real proved program that prints its arguments.
    g.cli(&g.work, 0, &["init", "echo", "--kind", "bin"]);
    let echo = g.work.join("echo");
    let fixture = Path::new(env!("CARGO_MANIFEST_DIR")).join("testdata/echo");
    let parts = ["src", "specs", "proofs"];
    for dir in parts {
        fs::remove_dir_all(echo.join(dir)).unwrap();
    }
    copy_into(&parts.map(|dir| fixture.join(dir)), &echo);
    g.cli(&echo, 0, &["lock"]);
    let ran = g.a.raw(&g.rack, &echo, &["run", "--", "one", "", "two words"]);
    assert!(ran.code == 0 && ran.stdout == "one\n\ntwo words\n", "echo: {ran:?}");
    g.refused(&echo, 2, "INVALID_ARGUMENT", &["run"]);

    let lib = g.work.join("example");
    g.cli(&lib, 0, &["lock"]);
    let tested = g.cli(&lib, 0, &["test"]);
    assert!(tested["passed"] == true && tested["target"] == "//:example_test" && tested["tests"] == serde_json::json!(["example::clamps_into_the_range"]), "library test: {tested}");
    g.refused(&lib, 2, "INVALID_ARGUMENT", &["run"]);
    // Through all of this, nothing of rack's was put into any of them.
    for project in [&app, &echo, &lib] {
        let not_committed: Vec<_> = files(project).into_keys().filter(|p| !["src", "specs", "proofs", "tests", "lemmas"].iter().any(|d| p.starts_with(d))).map(|p| p.to_string_lossy().into_owned()).collect();
        let known = ["rack.toml", "rack.lock", "MODULE.bazel", "BUILD.bazel", ".gitignore", "README.md", "LICENSE"];
        assert!(not_committed.iter().all(|p| known.contains(&p.as_str())), "{}: {not_committed:?}", project.display());
    }
}

/// Checks rack.lock against section 7.5: exactly its fields, in canonical form, pinned to the
/// signed records, with nothing of the machine.
fn check_lock(data: &[u8], toolchain: &ToolchainRecord, catalog: &Catalog) {
    let l = Lock::parse(data).unwrap_or_else(|e| panic!("rack.lock: {e}"));
    assert_eq!(rack_schema::canonical(&l.value()).unwrap(), data, "rack.lock is not in canonical form");
    assert!(
        l.registry_id == REGISTRY_ID
            && l.catalog_sequence == 1
            && l.catalog_payload_sha256 == digest(&catalog.payload())
            && l.toolchain_id == toolchain.id
            && l.toolchain_archive_sha256 == toolchain.archive.sha256
            && l.bazel_version == toolchain.bazel_version,
        "rack.lock's catalog or toolchain fields: {l:?}"
    );
    for p in &l.cans {
        let signed = catalog.cans.iter().find(|r| r.name == p.name && r.version == p.version);
        assert!(signed.is_some_and(|r| r.archive.sha256 == p.archive_sha256 && r.dependencies == p.dependencies), "rack.lock's {}@{} is not its signed record's", p.name, p.version);
    }
    let lock = String::from_utf8_lossy(data);
    for leak in ["/home", "/tmp", "/root"] {
        assert!(!lock.contains(leak), "rack.lock holds {leak:?}");
    }
}
