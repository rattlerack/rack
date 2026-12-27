//! The workflow's checks that run without a sandbox: can archives, staging, the consumer
//! commands up to the sandbox, and can prepare's checks before its build.

use std::collections::BTreeMap;
use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use rack_failure::{Code, Error, code_of};
use rack_registrytest::{Catalog, Entry, Home, Origin, SyntheticToolchain, fixtures, record, root};
use rack_schema::{LockedCan, Manifest, CanRecord, Status, Time};
use rack_toolchain::{Dirs, Host, Manager};
use rack_transport::Cancel;

use crate::*;

/// A host with the files rack reads of the machine, AVX2 among its CPU's flags, and no sandbox.
fn fake_host(root: &Path) -> Host {
    let write = |p: &str, content: &str| {
        let path = root.join(p);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, content).unwrap();
    };
    write("proc/cpuinfo", "processor\t: 0\nflags\t\t: fpu sse2 avx avx2\n");
    write("proc/meminfo", "MemTotal:       32809472 kB\n");
    write("etc/os-release", "NAME=\"Ubuntu\"\nVERSION_ID=\"24.04\"\nID=ubuntu\n");
    let mut h = Host::system();
    h.root = root.into();
    h.os = "linux".into();
    h.arch = "amd64".into();
    h.cgroups = Box::new(|| Err(Error::new(Code::UnsupportedHost, "this fake host's cgroup is not delegated to this user")));
    h.sandbox = Box::new(|| Err(Error::new(Code::Internal, "this fake host has no sandbox")));
    // Not what the computer that runs the tests has: proof results are kept only where there is room.
    h.free_bytes = Box::new(|_| Ok(1 << 40));
    h
}

fn no_sandbox() -> rack_failure::Result<Box<dyn rack_bazel::Confine>> {
    Err(Error::new(Code::UnsupportedHost, "no sandbox in this test"))
}

/// A registry serving the fixture libraries and the synthetic toolchains 0.1.0 and 0.9.0, and a user
/// whose store has toolchain 0.1.0 installed.
pub(crate) struct Fixture {
    pub origin: Origin,
    home: Home,
    /// What it serves.
    catalog: Catalog,
    pub manager: Manager,
    pub cancel: Cancel,
    pub(crate) progress: Arc<Mutex<Vec<u8>>>,
}

/// Progress written to `out` as lines, each thing worked on told.
fn told(out: &Arc<Mutex<Vec<u8>>>) -> rack_progress::Progress {
    rack_progress::Progress::to(rack_terminal::Lines::new(out.clone(), rack_terminal::Style::default(), true, &[]))
}

impl Fixture {
    pub fn new() -> Fixture {
        Fixture::issued(Time::now().add(-60))
    }

    /// The fixture with a catalog issued at this time.
    fn issued(issued: Time) -> Fixture {
        let origin = Origin::new();
        let home = Home::new("workflow");
        let progress = Arc::new(Mutex::new(Vec::new()));
        let mut cat = Catalog { sequence: 1, issued, previous: None, toolchains: vec![], cans: vec![], files: vec![], before: None };
        for id in ["0.1.0", "0.9.0"] {
            let mut syn = SyntheticToolchain::new(id);
            if id == "0.9.0" {
                // Its rules are from before they could leave a crate's tests out.
                syn.entries.insert("rattle/bazel/rules.bzl".into(), Entry::file("\ndef rattle_library(name, deps = [], test_deps = [], **kwargs):\n    pass\n"));
            }
            let archive = syn.archive();
            let r = record(&syn.manifest, &archive, Status::Active, issued);
            origin.put_toolchain(&r, archive);
            cat.toolchains.push(r);
        }
        cat.cans = rack_registrytest::publish(Some(&origin), &fixtures("0.1.0", "0.9.0"), issued).unwrap();
        cat.serve(&origin);
        let h: PathBuf = home.path().join("home");
        let dirs = Dirs::from_env(|k| (k == "HOME").then(|| OsString::from(&h))).unwrap();
        let (catalog_policy, archive_policy, toolchain_policy, recorded_policy) = origin.policies();
        let manager = Manager {
            dirs,
            root: root(),
            catalog_policy,
            archive_policy,
            toolchain_policy,
            recorded_policy,
            host: fake_host(&home.path().join("host")),
            now: None,
            lock_wait: Duration::from_secs(2),
            progress: told(&progress),
            told_old: Default::default(),
        };
        let cancel = Cancel::new();
        manager.install(&cancel, "0.1.0").unwrap();
        Fixture { origin, home, catalog: cat, manager, cancel, progress }
    }

    pub fn env(&self) -> Env<'_> {
        Env {
            manager: &self.manager,
            sandbox: &no_sandbox,
            jobs: 1,
            memory_mb: 1024,
            limits: rack_bazel::BUILD_LIMITS,
            run_limits: rack_bazel::RUN_LIMITS,
            progress: self.manager.progress.clone(),
            lock_wait: Duration::from_secs(2),
            cancel: &self.cancel,
        }
    }

    /// All that rack has said.
    pub fn said(&self) -> String {
        String::from_utf8(self.progress.lock().unwrap().clone()).unwrap()
    }

    pub fn temp(&self, stem: &str) -> PathBuf {
        (0..).map(|n| self.home.path().join(format!("{stem}-{n}"))).find(|p| !p.exists()).unwrap()
    }

    /// A Mac with nothing installed, and the catalog that is served from now on, whose list has Linux's file of
    /// toolchain 0.1.0 and then the Mac's. It is the registry's first list: the catalog before it was signed with none.
    pub fn mac(&self) -> (Manager, Catalog) {
        use rack_schema::{LINUX_X86_64, MACOS_ARM64};
        self.origin.remove(&format!("{}/catalog/platforms/1.json", rack_registrytest::ORIGIN));
        std::fs::remove_file(self.manager.dirs.cache.join("platforms/1.json")).unwrap();
        // The Mac's toolchain has another compiler and other bundled inputs than Linux's.
        let (linux, mut own) = (SyntheticToolchain::new("0.1.0"), SyntheticToolchain::new("0.1.0"));
        own.entries.insert("bin/rattle".into(), Entry::exe("#!/bin/sh\necho 'usage: rattle STEP (a Mac)'\n"));
        own.entries.insert("distfiles/rules.tar.gz".into(), Entry::file("a Mac's"));
        own.manifest.compiler_sha256 = rack_registrytest::digest(&own.entries["bin/rattle"].body);
        own.manifest.target = MACOS_ARM64.into();
        let file = |s: &SyntheticToolchain, platform| rack_registrytest::platform_record(&s.manifest, &s.archive(), platform, self.catalog.issued);
        let (of_linux, of_mac) = (file(&linux, LINUX_X86_64), file(&own, MACOS_ARM64));
        self.origin.put_file(&of_mac, own.archive());
        let next = Catalog { files: vec![of_linux, of_mac], before: None, ..self.catalog.next() };
        next.serve(&self.origin);

        let (home, mut host) = (self.temp("mac"), fake_host(&self.temp("mac-host")));
        (host.os, host.arch) = ("macos".into(), "arm64".into());
        let (catalog_policy, archive_policy, toolchain_policy, recorded_policy) = self.origin.policies();
        let manager = Manager {
            dirs: Dirs::from_env(|k| (k == "HOME").then(|| OsString::from(&home))).unwrap(),
            root: root(),
            catalog_policy,
            archive_policy,
            toolchain_policy,
            recorded_policy,
            host,
            now: None,
            lock_wait: Duration::from_secs(2),
            progress: Default::default(),
            told_old: Default::default(),
        };
        (manager, next)
    }

    /// A project of this kind made with the templates.
    pub fn project(&self, name: &str, kind: &str) -> PathBuf {
        let parent = self.temp("projects");
        std::fs::create_dir_all(&parent).unwrap();
        rack_project::init(&parent, name, kind, &generation_toolchain("0.1.0")).unwrap().path
    }
}

#[track_caller]
pub(crate) fn want_code<T: std::fmt::Debug>(what: &str, res: rack_failure::Result<T>, code: Code, mention: &str) {
    match res {
        Ok(v) => panic!("{what}: accepted ({v:?}), want {code}"),
        Err(e) => assert!(code_of(&e) == code && e.to_string().contains(mention), "{what}: {e} ({}), want {code} mentioning {mention:?}", code_of(&e)),
    }
}

// T04: add validates the exact release against the signed catalog and the project's toolchain, and
// edits only rack.toml; remove is idempotent.
#[test]
fn test_add_and_remove() {
    let f = Fixture::new();
    let e = f.env();
    let dir = f.project("app", "bin");
    let before = std::fs::read(dir.join(rack_project::MODULE_FILE)).unwrap();
    let r = add(&e, &dir, &["left@1.0.0".into()], false).unwrap();
    assert_eq!(r, AddResult { cans: vec![("left".into(), "1.0.0".into())], lock_stale: true });
    assert_eq!(rack_project::read_manifest(&dir).unwrap().dependencies.get("left").map(String::as_str), Some("1.0.0"));
    assert_eq!(std::fs::read(dir.join(rack_project::MODULE_FILE)).unwrap(), before, "add changed MODULE.bazel: it resolves and generates nothing");
    add(&e, &dir, &["left@1.0.0".into()], false).expect("the same minimum again");
    add(&e, &dir, &["base@1.2.0".into()], false).expect("another can");
    for (req, code, mention) in [
        ("yanked@1.0.0", Code::Yanked, "superseded"),
        ("revoked@1.0.0", Code::Revoked, "a defect"),
        ("base@1.3.0", Code::Resolution, "no release base@1.3.0"),
        ("other_toolchain@1.0.0", Code::Resolution, "not checked with toolchain 0.1.0"),
        ("left", Code::InvalidArgument, "NAME@MINIMUM"),
        ("Left@1.0.0", Code::InvalidArgument, "NAME@MINIMUM"),
        ("left@1.0", Code::InvalidArgument, "NAME@MINIMUM"),
        ("left@^1.0.0", Code::InvalidArgument, "NAME@MINIMUM"),
    ] {
        want_code(&format!("add {req}"), add(&e, &dir, &[req.to_string()], false), code, mention);
    }
    assert_eq!(rack_project::read_manifest(&dir).unwrap().dependencies.len(), 2, "refused adds changed rack.toml");

    let res = remove(&e, &dir, &["base".into()]).unwrap();
    assert!(res.cans == [("base".to_string(), true)] && res.lock_stale, "remove: {res:?}");
    assert!(!remove(&e, &dir, &["base".into()]).unwrap().cans[0].1, "remove again");
    want_code("remove no-name", remove(&e, &dir, &["no-name".into()]), Code::InvalidArgument, "");
}

// add --test puts a can in the table of the tests, remove and update find it in either, and a can is in one of the two.
#[test]
fn test_add_for_the_tests() {
    let f = Fixture::new();
    let e = f.env();
    let dir = f.project("mine", "lib");
    let tables = || {
        let m = rack_project::read_manifest(&dir).unwrap();
        (m.dependencies.into_keys().collect::<Vec<_>>(), m.test_dependencies.into_iter().map(|(n, v)| format!("{n}@{v}")).collect::<Vec<_>>())
    };
    assert!(add(&e, &dir, &["base@1.0.0".into()], true).unwrap().lock_stale);
    add(&e, &dir, &["left@1.0.0".into()], false).unwrap();
    assert_eq!(tables(), (vec!["left".to_string()], vec!["base@1.0.0".to_string()]));
    want_code("the tests' own among the others", add(&e, &dir, &["base@1.0.0".into()], false), Code::InvalidArgument, "base is in rack.toml's [test-dependencies] already");
    want_code("another among the tests'", add(&e, &dir, &["left@1.0.0".into()], true), Code::InvalidArgument, "left is in rack.toml's [dependencies] already");
    want_code("a release that is not there", add(&e, &dir, &["base@1.3.0".into()], true), Code::Resolution, "no release base@1.3.0");
    // An update finds it, and goes on to the resolution, which needs a sandbox and changes nothing here.
    let update = |r: &str| lock(&e, &dir, &LockOptions { regenerate: false, update: vec![r.into()] });
    want_code("an update of the tests' own", update("base@1.2.0"), Code::UnsupportedHost, "");
    want_code("an update of none", update("right@1.0.0"), Code::InvalidArgument, "right is not a direct dependency");
    assert_eq!(remove(&e, &dir, &["base".into()]).unwrap().cans, [("base".to_string(), true)]);
    assert_eq!(tables(), (vec!["left".to_string()], vec![]));
}

// A library with test-only cans needs a toolchain that spares its users the tests; a program has no users.
#[test]
fn test_a_lock_for_tests_needs_a_toolchain_that_can_leave_them_out() {
    let f = Fixture::new();
    let e = f.env();
    f.manager.install(&f.cancel, "0.9.0").unwrap();
    for (kind, name) in [("lib", "mine"), ("bin", "app")] {
        let dir = f.project(name, kind);
        let set = |toolchain: &str, tests: &[(&str, &str)]| {
            let mut m = rack_project::read_manifest(&dir).unwrap();
            m.toolchain = toolchain.into();
            m.test_dependencies = tests.iter().map(|(n, v)| (n.to_string(), v.to_string())).collect();
            std::fs::write(dir.join(rack_project::MANIFEST_FILE), m.text()).unwrap();
            lock(&e, &dir, &LockOptions::default())
        };
        let old = set("0.9.0", &[("other_toolchain", "1.0.0")]);
        if kind == "lib" {
            want_code("a toolchain that cannot", old, Code::InvalidManifest, "rack.toml: [test-dependencies] needs a toolchain that can leave a crate's tests out, and 0.9.0 cannot");
        } else {
            want_code("a program", old, Code::UnsupportedHost, "");
        }
        want_code("without the table", set("0.9.0", &[]), Code::UnsupportedHost, "");
        want_code("a toolchain that can", set("0.1.0", &[("base", "1.0.0")]), Code::UnsupportedHost, "");
    }
}

// Of a locked graph, deps tells the cans that only the tests need: a direct one, and one that it brings, but not one that the crate reaches as well.
#[test]
fn test_deps_tells_the_cans_of_the_tests() {
    let f = Fixture::new();
    let e = f.env();
    let dir = f.project("mine", "lib");
    let labels = |own: &[(&str, &str)], tests: &[(&str, &str)]| {
        let map = |l: &[(&str, &str)]| l.iter().map(|(n, v)| (n.to_string(), v.to_string())).collect();
        let mut m = rack_project::read_manifest(&dir).unwrap();
        (m.dependencies, m.test_dependencies) = (map(own), map(tests));
        std::fs::write(dir.join(rack_project::MANIFEST_FILE), m.text()).unwrap();
        std::fs::write(dir.join(rack_project::MODULE_FILE), rack_project::generate_module(&m, &generation_toolchain("0.1.0")).unwrap()).unwrap();
        std::fs::write(dir.join(rack_project::BUILD_FILE), rack_project::generate_build(&m, rack_project::project_shows_tests(&dir).unwrap()).unwrap()).unwrap();
        lock_by_hand(&f, &dir);
        deps(&e, &dir).unwrap().cans.into_iter().map(|c| format!("{} {}", c.name, c.label)).collect::<Vec<_>>()
    };
    assert_eq!(labels(&[], &[("left", "1.0.0")]), ["base test", "left test"]);
    assert_eq!(labels(&[("left", "1.0.0")], &[("yanked", "1.1.0")]), ["base transitive", "left direct", "yanked test"]);
    assert_eq!(labels(&[("left", "1.0.0")], &[("base", "1.0.0")]), ["base transitive", "left direct"]);
    assert_eq!(labels(&[("base", "1.0.0")], &[("left", "1.0.0")]), ["base direct", "left test"]);
}

// add, remove and toolchain use change their own entry of rack.toml and leave the rest of it, the
// author's layout and comments, as it was; so does an edit that changes nothing.
#[test]
fn test_edits_keep_the_authors_manifest() {
    let f = Fixture::new();
    let e = f.env();
    f.manager.install(&f.cancel, "0.9.0").unwrap();
    let dir = f.project("app", "bin");
    let manifest = dir.join(rack_project::MANIFEST_FILE);
    let read = || std::fs::read_to_string(&manifest).unwrap();
    let mine = "# My program.\nname = 'app'\nschema = 1\nkind = \"bin\" # it runs\nversion = \"0.1.0\"\ntoolchain    = \"0.1.0\" # tested\n\n[dependencies]\n# levels\n  base = \"1.0.0\" # enough\n";
    std::fs::write(&manifest, mine).unwrap();
    add(&e, &dir, &["base@1.0.0".into()], false).unwrap();
    assert_eq!(read(), mine);
    add(&e, &dir, &["left@1.0.0".into()], false).unwrap();
    assert_eq!(read(), format!("{mine}  left = \"1.0.0\"\n"));
    add(&e, &dir, &["base@1.2.0".into()], false).unwrap();
    remove(&e, &dir, &["left".into()]).unwrap();
    use_toolchain(&e, &dir, "0.9.0").unwrap();
    assert_eq!(read(), mine.replace("\"1.0.0\"", "\"1.2.0\"").replace("toolchain    = \"0.1.0\"", "toolchain    = \"0.9.0\""));
}

// add and the like refuse an invalid manifest, naming the field.
#[test]
fn test_commands_refuse_an_invalid_manifest() {
    let f = Fixture::new();
    let e = f.env();
    let dir = f.project("app", "bin");
    let manifest = dir.join(rack_project::MANIFEST_FILE);
    std::fs::write(&manifest, "schema = 1\nname = \"app\"\nregistry = \"https://elsewhere\"\n").unwrap();
    want_code("unknown field", add(&e, &dir, &["left@1.0.0".into()], false), Code::InvalidManifest, "line 3: registry: ");
    std::fs::write(&manifest, "schema = 1\nname = \"app\"\nname = \"other\"\n").unwrap();
    want_code("duplicate key", deps(&e, &dir), Code::InvalidManifest, "line 3: duplicate key name");
}

#[test]
fn test_use_toolchain() {
    let f = Fixture::new();
    let e = f.env();
    let dir = f.project("app", "bin");
    let r = use_toolchain(&e, &dir, "0.1.0").unwrap();
    assert!(r.id == "0.1.0" && r.lock_stale, "the same toolchain: {r:?}");
    assert!(f.manager.store().unwrap().lookup("0.9.0").is_none());
    assert_eq!(use_toolchain(&e, &dir, "0.9.0").unwrap().id, "0.9.0");
    assert!(f.manager.store().unwrap().lookup("0.9.0").is_some(), "a toolchain in use is not installed");
    want_code("not in the catalog", use_toolchain(&e, &dir, "7.0.0"), Code::ToolchainMissing, "");
    want_code("not an id", use_toolchain(&e, &dir, "latest"), Code::InvalidArgument, "");
}

// The frozen commands never re-lock: without a fresh lock they fail with STALE_LOCK, and deps
// reads only the project.
#[test]
fn test_no_lock_means_stale_lock() {
    let f = Fixture::new();
    let e = f.env();
    let dir = f.project("app", "bin");
    want_code("deps", deps(&e, &dir), Code::StaleLock, "rack lock");
    want_code("build", build(&e, &dir, &Pick::Here, false), Code::StaleLock, "rack lock");
    want_code("fetch", fetch(&e, &dir), Code::StaleLock, "rack lock");
    assert!(!dir.join(rack_project::LOCK_FILE).exists(), "a frozen command made a lock");
}

// A project named like a crate of its toolchain's Rattle library could not be built.
#[test]
fn test_lock_refuses_a_crates_name() {
    let f = Fixture::new();
    let dir = f.project("json", "bin");
    want_code("lock", lock(&f.env(), &dir, &LockOptions::default()), Code::InvalidManifest, "rack.toml: name: \"json\" is a crate of the Rattle library in toolchain 0.1.0");
}

// F07: rack lock refuses hand-edited generated files without --regenerate, and a failed lock
// leaves the project's files as they were.
#[test]
fn test_lock_refuses_hand_edits_and_leaves_files_on_failure() {
    let f = Fixture::new();
    let e = f.env();
    let dir = f.project("app", "bin");
    add(&e, &dir, &["left@1.0.0".into()], false).unwrap();
    let module = dir.join(rack_project::MODULE_FILE);
    let original = std::fs::read(&module).unwrap();
    let edited = [original.as_slice(), b"bazel_dep(name = \"rules_go\", version = \"0.50.0\")\n"].concat();
    std::fs::write(&module, &edited).unwrap();
    let snapshot = || -> BTreeMap<&str, Option<Vec<u8>>> { rack_project::TRANSACTED.iter().map(|n| (*n, std::fs::read(dir.join(n)).ok())).collect() };
    let before = snapshot();
    let err = lock(&e, &dir, &LockOptions::default()).unwrap_err();
    assert_eq!(err.details.get("files").map(String::as_str), Some("MODULE.bazel"), "{err}");
    want_code::<()>("a hand edit", Err(err), Code::InvalidManifest, "MODULE.bazel was edited by hand");
    // With --regenerate the lock goes on, keeps a copy, and here fails at the sandbox: nothing
    // is written.
    want_code("no sandbox", lock(&e, &dir, &LockOptions { regenerate: true, update: vec![] }), Code::UnsupportedHost, "");
    let reports = dir.join(rack_project::REPORTS_DIR);
    let backups: Vec<PathBuf> = std::fs::read_dir(&reports)
        .unwrap()
        .map(|e| e.unwrap().path())
        .filter(|p| p.file_name().unwrap().to_string_lossy().starts_with("MODULE.bazel.hand-edited-"))
        .collect();
    assert_eq!(backups.len(), 1, "backups {backups:?}");
    assert_eq!(std::fs::read(&backups[0]).unwrap(), edited, "the backup is not the hand-edited file");
    assert_eq!(snapshot(), before, "a failed lock changed the project's files");
    // An update to a minimum that does not exist, or of a can that is not a dependency,
    // leaves rack.toml as it was.
    std::fs::write(&module, &original).unwrap();
    want_code("update to a missing release", lock(&e, &dir, &LockOptions { regenerate: false, update: vec!["left@9.0.0".into()] }), Code::Resolution, "");
    want_code(
        "update of a can that is not a dependency",
        lock(&e, &dir, &LockOptions { regenerate: false, update: vec!["right@1.0.0".into()] }),
        Code::InvalidArgument,
        "rack add",
    );
    let m = rack_project::read_manifest(&dir).unwrap();
    assert!(m.dependencies.len() == 1 && m.dependencies["left"] == "1.0.0", "a failed update changed rack.toml: {:?}", m.dependencies);
}

// rack says it is fetching a can only when it downloads it: a can the cache already
// holds is checked there, with no "fetching" line.
#[test]
fn test_fetch_says_fetching_only_what_it_downloads() {
    let f = Fixture::new();
    let e = f.env();
    let dir = f.project("app", "bin");
    let cat = f.manager.catalog(&f.cancel, false).unwrap();
    let r = crate::consumer::record_of(&cat, "base", "1.0.0").cloned().expect("the fixture catalog lists base 1.0.0");
    let graph = vec![LockedCan { name: "base".into(), version: "1.0.0".into(), archive_sha256: r.archive.sha256.clone(), dependencies: r.dependencies.clone() }];
    let p = rack_project::Project::open(&dir, e.lock_wait).unwrap();
    for (i, want) in [true, false].into_iter().enumerate() {
        f.progress.lock().unwrap().clear();
        crate::consumer::fetch_and_check(&e, &p, &cat, &graph, false).unwrap().release();
        let said = String::from_utf8(f.progress.lock().unwrap().clone()).unwrap();
        assert_eq!(said.contains("fetching base@1.0.0"), want, "fetch {} said {said:?}", i + 1);
    }
    p.close().unwrap();
}

// A can recorded before the registry moved names the host it had then: its archive is fetched from the registry's own.
#[test]
fn test_fetch_takes_a_can_from_the_registrys_own_host() {
    let f = Fixture::new();
    let e = f.env();
    let mut cat = f.manager.catalog(&f.cancel, false).unwrap();
    let r = cat.parsed.cans.iter_mut().find(|r| r.name == "base" && r.version == "1.0.0").expect("the fixture catalog lists base 1.0.0");
    let served = r.archive.url.clone();
    r.archive.url = served.replace(rack_registrytest::REGISTRY_HOST, "before.rattlerack.test");
    let graph = vec![LockedCan { name: "base".into(), version: "1.0.0".into(), archive_sha256: r.archive.sha256.clone(), dependencies: r.dependencies.clone() }];
    let p = rack_project::Project::open(&f.project("app", "bin"), e.lock_wait).unwrap();
    crate::consumer::fetch_and_check(&e, &p, &cat, &graph, false).unwrap().release();
    assert_eq!(f.origin.hits(&served), 1);
    p.close().unwrap();
}

/// Writes the lock rack lock writes from the fixture's catalog, so that the frozen checks pass in a test with no sandbox: for a
/// project with no dependency, or whose graph asks for one version of each can, which is then the one that Bazel would choose.
pub(crate) fn lock_by_hand(f: &Fixture, dir: &Path) {
    let m = rack_project::read_manifest(dir).unwrap();
    let cat = f.manager.catalog(&f.cancel, false).unwrap();
    let mut cans: BTreeMap<String, LockedCan> = BTreeMap::new();
    let mut asked: Vec<(String, String)> = m.asks(rack_schema::ReadFrom::Folder).into_iter().collect();
    while let Some((name, version)) = asked.pop() {
        if let Some(c) = cans.get(&name) {
            assert_eq!(c.version, version, "lock_by_hand locks a graph that asks for one version of {name}");
            continue;
        }
        let r = crate::consumer::record_of(&cat, &name, &version).unwrap();
        asked.extend(r.dependencies.clone());
        cans.insert(name.clone(), LockedCan { name, version, archive_sha256: r.archive.sha256.clone(), dependencies: r.dependencies.clone() });
    }
    let inst = f.manager.use_toolchain(&m.toolchain).unwrap();
    let p = rack_project::Project::open(dir, Duration::from_secs(2)).unwrap();
    let w = rack_project::Workspace::alone(m.clone(), vec![]).unwrap();
    let g = p.read_generated(&w, &generation_toolchain(&m.toolchain)).unwrap().remove(0);
    let l = rack_schema::Lock {
        members: vec![rack_schema::LockedMember {
            folder: ".".into(),
            name: m.name.clone(),
            manifest_sha256: rack_project::manifest_sha256(&m).unwrap(),
            generated_module_sha256: rack_project::sha256(&g.want_module),
            generated_build_sha256: rack_project::sha256(&g.want_build),
        }],
        registry_id: cat.parsed.registry_id.clone(),
        catalog_sequence: cat.parsed.sequence,
        catalog_payload_sha256: rack_trust::payload_hash(&cat.payload),
        toolchain_id: m.toolchain.clone(),
        toolchain_archive_sha256: crate::consumer::toolchain_record_of(&cat, &m.toolchain).unwrap().archive.sha256.clone(),
        bazel_version: inst.manifest.bazel_version.clone(),
        cans: cans.into_values().collect(),
        upstream_inputs_sha256: rack_toolchain::upstream_inputs_sha256(&inst.dir, &inst.manifest).unwrap(),
    };
    p.commit(&[(rack_project::LOCK_FILE.to_string(), rack_project::encode_lock(&l).unwrap())].into()).unwrap();
    p.close().unwrap();
    inst.release().unwrap();
}

// One rack.lock serves every platform: it names Linux's file, and a Mac takes its own by the platform list. A lock
// made before the registry had such a list is served by the first one, since a published file never changes.
#[test]
fn test_a_lock_is_one_for_every_platform() {
    let f = Fixture::new();
    let dir = f.project("app", "bin");
    lock_by_hand(&f, &dir);
    let lock = std::fs::read(dir.join(rack_project::LOCK_FILE)).unwrap();
    let written = rack_schema::Lock::parse(&lock).unwrap();

    // Another person's computer, a Mac, with nothing installed. The catalog that the lock names had no list beside it.
    let (mac, next) = f.mac();
    let of_mac = next.files[1].clone();
    let e = Env { manager: &mac, progress: Default::default(), ..f.env() };
    fetch(&e, &dir).expect("the lock on a Mac");
    let inst = mac.use_toolchain("0.1.0").unwrap();
    assert_eq!(inst.record.archive_sha256, of_mac.archive.sha256);
    // A lock that is made there names what one made on Linux does.
    let cat = mac.catalog(&f.cancel, false).unwrap();
    assert_ne!(rack_toolchain::upstream_inputs_sha256(&inst.dir, &inst.manifest).unwrap(), written.upstream_inputs_sha256);
    assert_eq!(crate::consumer::locked_inputs(&e, &cat, &inst).unwrap(), written.upstream_inputs_sha256);
    inst.release().unwrap();
    // On Linux it goes on as it was.
    fetch(&f.env(), &dir).expect("the lock on Linux");
    assert_eq!(std::fs::read(dir.join(rack_project::LOCK_FILE)).unwrap(), lock);

    // The Mac's file alone, once revoked, is refused there and not on Linux; and a list that changes a published
    // file is refused.
    let mut revoked = next.next();
    revoked.files[1].status = Status::Revoked;
    revoked.serve(&f.origin);
    want_code("the Mac's file revoked", fetch(&e, &dir), Code::Revoked, "macos-arm64");
    fetch(&f.env(), &dir).expect("Linux's file is not revoked");
    let mut wrong = revoked.next();
    wrong.files[0].upstream_inputs_sha256 = "9".repeat(64);
    wrong.serve(&f.origin);
    want_code("a changed file", fetch(&e, &dir), Code::Integrity, "refused");
}

// F13: rack can prepare checks the lock, the project's kind, where its output goes and
// the publication policy before the costly checked build, and writes nothing until that build
// has passed: here the fixture has no sandbox, so a can that passes every check stops at it.
#[test]
fn test_can_prepare_checks_before_the_build() {
    let f = Fixture::new();
    let e = f.env();
    let dir = f.project("demo_can", "lib");
    let out = f.temp("prepared");
    want_code("no lock", can_prepare(&e, &dir, &out), Code::StaleLock, "rack lock");
    lock_by_hand(&f, &dir);
    want_code("--out in the project", can_prepare(&e, &dir, &dir.join("prepared")), Code::InvalidArgument, "inside the project");
    want_code("--out the project itself", can_prepare(&e, &dir, &dir), Code::InvalidArgument, "inside the project");

    let license = dir.join(rack_publish::LICENSE_FILE);
    let original = std::fs::read(&license).unwrap();
    std::fs::write(&license, "All rights reserved.\n").unwrap();
    let err = can_prepare(&e, &dir, &out).unwrap_err();
    assert_eq!(err.details.get("rule").map(String::as_str), Some(rack_publish::RULE_LICENSE), "the refusal names no licence rule: {err}");
    want_code::<()>("a licence rack.toml does not declare", Err(err), Code::Policy, "LICENSE");
    std::fs::write(&license, original).unwrap();

    want_code("a can that passes every check, with no sandbox", can_prepare(&e, &dir, &out), Code::UnsupportedHost, "no sandbox");
    let said = String::from_utf8(f.progress.lock().unwrap().clone()).unwrap();
    assert!(said.contains("in no git repository") && said.contains("not in the can: .gitignore, rack.lock"), "{said}");
    assert!(!said.contains("Allows.antt"), "a new library declares its allowances: {said}");

    // In a repository, the can's files must be the commit's.
    let git = |args: &[&str]| {
        let run = std::process::Command::new("git")
            .arg("-C")
            .arg(&dir)
            .args(["-c", "user.name=rack test", "-c", "user.email=test@rattlerack.test", "-c", "commit.gpgsign=false"])
            .args(args)
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .status();
        assert!(run.expect("git runs").success(), "git {args:?}");
    };
    git(&["init", "-q"]);
    want_code("a repository with no commit", can_prepare(&e, &dir, &out), Code::Policy, "no commit yet");
    git(&["add", "-A"]);
    git(&["commit", "-q", "-m", "can"]);
    want_code("a committed can, with no sandbox", can_prepare(&e, &dir, &out), Code::UnsupportedHost, "no sandbox");
    std::fs::write(dir.join("src/more.rt"), "// more\n").unwrap();
    want_code("a file not committed", can_prepare(&e, &dir, &out), Code::Policy, "src/more.rt is not committed");
    let listed = can_list(&dir).expect("can list marks what is not committed, and refuses nothing for it");
    assert!(matches!(&listed.compared, rack_publish::Compared::Commit { differences, .. } if differences.len() == 1), "{listed:?}");
    assert!(!out.exists(), "prepare wrote {} before the checked build passed", out.display());

    let zlib = f.project("zlib", "lib");
    lock_by_hand(&f, &zlib);
    want_code("a name the toolchain has for a module", can_prepare(&e, &zlib, &out), Code::Policy, "zlib is a Bazel module bundled in toolchain 0.1.0");

    let bin = f.project("app", "bin");
    lock_by_hand(&f, &bin);
    want_code("a program", can_prepare(&e, &bin, &out), Code::InvalidArgument, "only a library");
    want_code("a program's can", can_list(&bin), Code::InvalidArgument, "only a library");
}

// The library rack init makes is a can at its folder's root, and stays that can with programs and
// tools beside it. A file it needs and does not have is refused by name.
#[test]
fn test_a_new_library_is_a_can_at_its_root() {
    let home = Home::new("can-list");
    let toolchain = generation_toolchain("0.1.0");
    let dir = rack_project::init(home.path(), "example", "lib", &toolchain).unwrap().path;
    let new = can_list(&dir).unwrap();
    rack_publish::check_can(&new.tree, &toolchain).unwrap();
    for p in ["conformance/run.sh", "examples/demo/rack.toml", "tools/bazel.sh"] {
        let p = dir.join(p);
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(p, "not the can's\n").unwrap();
    }
    let list = can_list(&dir).unwrap();
    assert_eq!(list.tree, new.tree);
    assert_eq!(list.left_out, [".gitignore", "conformance/", "examples/", "tools/"]);
    for (path, mention) in [("src/lib.rt", "src/lib.rt"), ("LICENSE", "no LICENSE"), ("BUILD.bazel", "no BUILD.bazel")] {
        let data = std::fs::read(dir.join(path)).unwrap();
        std::fs::remove_file(dir.join(path)).unwrap();
        want_code(path, can_list(&dir), Code::Policy, mention);
        std::fs::write(dir.join(path), data).unwrap();
    }
}

// A catalog's age stops nothing (S03): on one a year old, every command that reads it goes as far as
// it does on a new one, online and offline, and says once how old it is. The builds stop at this
// test's missing sandbox, past every check of the catalog; tests/e2e runs them whole.
#[test]
fn test_an_old_catalog_warns_and_stops_nothing() {
    const DAY: i64 = 24 * 60 * 60;
    for (days, warns) in [(89, false), (365, true)] {
        let f = Fixture::issued(Time::now().add(-days * DAY - 60));
        let e = f.env();
        let (lib, bin) = (f.project("demo_lib", "lib"), f.project("app", "bin"));
        lock_by_hand(&f, &lib);
        lock_by_hand(&f, &bin);
        let out = f.temp("prepared");
        let said = |what: &str| {
            let said = String::from_utf8(std::mem::take(&mut *f.progress.lock().unwrap())).unwrap();
            let lines: Vec<&str> = said.lines().filter(|l| l.contains(" days old")).collect();
            assert_eq!(lines.len(), usize::from(warns), "{what} on a catalog {days} days old said {said:?}");
            if warns {
                assert!(lines[0].starts_with("warning: catalog 1 is 365 days old") && lines[0].contains("revoked or yanked since"), "{what}: {lines:?}");
            }
        };
        said("toolchain install, and reading the catalog twice more");
        for offline in [false, true] {
            // Each of these is a rack run of its own.
            let run = |what: &str, go: &dyn Fn() -> rack_failure::Result<()>| {
                f.manager.told_old.store(false, std::sync::atomic::Ordering::Relaxed);
                want_code(what, go(), Code::UnsupportedHost, "no sandbox");
                said(what);
            };
            run("build", &|| build(&e, &lib, &Pick::Here, offline).map(drop));
            run("test", &|| test(&e, &lib, &Pick::Here, offline, None).map(drop));
            run("verify", &|| verify(&e, &lib, &Pick::Here, offline).map(drop));
            run("check", &|| check(&e, &lib, &Pick::Here, offline, None).map(drop));
            run("run", &|| {
                let sink: Arc<Mutex<Vec<u8>>> = Default::default();
                crate::run(&e, &bin, &Pick::Here, offline, &[], sink.clone(), sink).map(drop)
            });
            if !offline {
                run("lock", &|| lock(&e, &bin, &LockOptions::default()).map(drop));
                run("can prepare", &|| can_prepare(&e, &lib, &out).map(drop));
            }
        }
        let fresh = || f.manager.told_old.store(false, std::sync::atomic::Ordering::Relaxed);
        fresh();
        fetch(&e, &bin).unwrap();
        said("fetch");
        fresh();
        use_toolchain(&e, &bin, "0.1.0").unwrap();
        said("toolchain use");
        fresh();
        add(&e, &bin, &["left@1.0.0".into()], false).unwrap();
        said("add");
        for offline in [false, true] {
            fresh();
            f.manager.list(&f.cancel, offline).unwrap();
            said("toolchain list");
        }
    }
}

// S04: every command that gives a verdict or packs a can refuses a toolchain with any file changed. The
// quick check alone goes on past one that it does not read, here to the sandbox this host lacks.
#[test]
fn test_only_the_quick_check_goes_on_past_a_changed_toolchain_file() {
    use std::os::unix::fs::PermissionsExt;
    let f = Fixture::new();
    let e = f.env();
    let dir = f.project("demo_can", "lib");
    lock_by_hand(&f, &dir);
    let license = f.manager.dirs.toolchain("0.1.0").join("LICENSE");
    std::fs::set_permissions(&license, std::fs::Permissions::from_mode(0o644)).unwrap();
    std::fs::write(&license, "changed\n").unwrap();
    want_code("build", build(&e, &dir, &Pick::Here, false), Code::Integrity, "damaged");
    want_code("test", test(&e, &dir, &Pick::Here, false, None), Code::Integrity, "damaged");
    want_code("verify", verify(&e, &dir, &Pick::Here, false), Code::Integrity, "damaged");
    want_code("can prepare", can_prepare(&e, &dir, &f.temp("prepared")), Code::Integrity, "damaged");
    want_code("check", check(&e, &dir, &Pick::Here, false, None), Code::UnsupportedHost, "no sandbox in this test");
}

// A quick check uses the frozen inputs as a build does.
#[test]
fn test_quick_check_needs_a_fresh_lock() {
    let f = Fixture::new();
    let e = f.env();
    let dir = f.project("demo_can", "lib");
    want_code("no lock", check(&e, &dir, &Pick::Here, false, None), Code::StaleLock, "rack lock");
}

// A can archive is checked against its signed record before Bazel reads it: its files, its
// manifest and its generated rules.
#[test]
fn test_check_can_archive() {
    let home = Home::new("archive");
    let lib = fixtures("0.1.0", "0.9.0").swap_remove(4); // left, which asks for base 1.0.0
    let good = lib.files().unwrap();
    let r: CanRecord = lib.record(&lib.archive().unwrap(), Time::now());
    let scratch = home.path().join("scratch");
    std::fs::create_dir_all(&scratch).unwrap();
    let open = |entries: &BTreeMap<String, Entry>, top: &str| rack_registrytest::pack(top, entries);
    check_can_archive(open(&good, "left-1.0.0").as_slice(), &r, &scratch).expect("a good can");
    let with = |path: &str, body: &str| {
        let mut out = good.clone();
        out.insert(path.into(), Entry::file(body));
        out
    };
    let without = |path: &str| {
        let mut out = good.clone();
        out.remove(path);
        out
    };
    let other_manifest = |change: &dyn Fn(&mut Manifest)| {
        let mut m = Manifest::parse(&good["rack.toml"].body).unwrap();
        change(&mut m);
        m.text()
    };
    let build = String::from_utf8(good["BUILD.bazel"].body.clone()).unwrap().replacen("rattle_library", "cc_library", 1);
    let cases: Vec<(&str, BTreeMap<String, Entry>, &str, &str)> = vec![
        ("another root folder", good.clone(), "left-1.0.1", "does not unpack"),
        ("a BUILD file in a subfolder", with("src/BUILD.bazel", "genrule()"), "left-1.0.0", "holds src/BUILD.bazel"),
        ("a .bzl file", with("defs.bzl", ""), "left-1.0.0", "holds defs.bzl"),
        ("a build script", with("build.sh", "#!/bin/sh"), "left-1.0.0", "holds build.sh"),
        ("a binary in src", with("src/lib.o", "\x7fELF"), "left-1.0.0", "holds src/lib.o"),
        ("no rack.toml", without("rack.toml"), "left-1.0.0", "has no rack.toml"),
        ("edited rules", with("BUILD.bazel", &build), "left-1.0.0", "BUILD.bazel that is not what rack generates"),
        ("another dependency", with("rack.toml", &other_manifest(&|m| { m.dependencies.insert("base".into(), "1.1.0".into()); })), "left-1.0.0", "declares dependencies"),
        ("another version, whose module file is the same", with("rack.toml", &other_manifest(&|m| m.version = "1.0.1".into())), "left-1.0.0", "calls itself left@1.0.1"),
        ("a program", with("rack.toml", &other_manifest(&|m| m.kind = "bin".into())), "left-1.0.0", "not a library"),
        ("an unlisted toolchain", with("rack.toml", &other_manifest(&|m| m.toolchain = "0.9.0".into())), "left-1.0.0", "toolchain 0.9.0"),
    ];
    for (name, entries, top, mention) in cases {
        let err = check_can_archive(open(&entries, top).as_slice(), &r, &scratch).err().unwrap_or_else(|| panic!("{name}: accepted"));
        assert!(code_of(&err) == Code::Integrity && err.to_string().contains(mention), "{name}: {err}");
    }
    // Its record says nothing of what its tests need, and a can that says so in its rack.toml is a good one.
    let mut tested = lib;
    tested.test_deps = [("right".to_string(), "1.0.0".to_string())].into();
    let r = tested.record(&tested.archive().unwrap(), Time::now());
    assert_eq!(r.dependencies.keys().collect::<Vec<_>>(), ["base"]);
    check_can_archive(open(&tested.files().unwrap(), "left-1.0.0").as_slice(), &r, &scratch).expect("a can with test-only cans");
    assert_eq!(std::fs::read_dir(&scratch).unwrap().count(), 0, "the checks left files behind");
}

const DIAMOND_APP: &str = "//! Exits with the level of the base that the graph selected.\n\n#[total]\nfn main() -> u8 {\n    left::left()\n}\n\n#[test]\nfn both_sides_agree() {\n    assert!(left::left() == right::right());\n}\n";

// What the sandbox reads: the project's managed files and the registry, nothing else of the
// project.
#[test]
fn test_stage_copies_the_managed_files_and_the_registry() {
    let home = Home::new("stage");
    let toolchain = generation_toolchain("0.1.0");
    let records = rack_registrytest::publish(None, &fixtures("0.1.0", "0.9.0"), Time::now()).unwrap();
    let deps: BTreeMap<String, String> = [("left", "1.0.0"), ("right", "1.0.0")].iter().map(|(n, v)| (n.to_string(), v.to_string())).collect();
    let dir = rack_project::init(home.path(), "app", "bin", &toolchain).unwrap().path;
    let mut m = rack_project::read_manifest(&dir).unwrap();
    m.dependencies = deps.clone();
    std::fs::write(dir.join(rack_project::MANIFEST_FILE), m.text()).unwrap();
    std::fs::write(dir.join(rack_project::MODULE_FILE), rack_project::generate_module(&m, &toolchain).unwrap()).unwrap();
    std::fs::write(dir.join("src/main.rt"), DIAMOND_APP).unwrap();
    std::fs::write(dir.join(rack_project::BUILD_FILE), rack_project::generate_build(&m, true).unwrap()).unwrap();
    std::fs::create_dir_all(dir.join(".rack/out")).unwrap();
    std::fs::write(dir.join(".rack/out/app"), "old").unwrap();
    std::fs::write(dir.join("notes.txt"), "mine").unwrap();
    let d = rack_registry::walk(&records, &rack_registry::Roots::Project(deps.clone()), None).unwrap();
    let releases = d.releases.values().map(|r| rack_registry::Release { record: r.clone(), yanked: false }).collect();
    let st = Staged {
        top: dir.clone(),
        state: dir.join(".rack"),
        workspace: rack_project::Workspace::alone(m, vec![]).unwrap(),
        targets: vec!["app".into()],
        toolchain_dir: "/toolchain".into(),
        toolchain,
        releases,
        cas_dir: None,
        jobs: 1,
        memory_mb: 1024,
        limits: rack_bazel::BUILD_LIMITS,
        overrides: BTreeMap::new(),
        expect: None,
        progress: Default::default(),
        results: None,
        only: None,
    };
    let staged = st.stage("").unwrap();
    let mut files = Vec::new();
    fn walk(root: &Path, dir: &Path, out: &mut Vec<String>) {
        for e in std::fs::read_dir(dir).unwrap() {
            let p = e.unwrap().path();
            if p.is_dir() {
                walk(root, &p, out);
            } else {
                let rel = p.strip_prefix(root).unwrap().to_string_lossy().into_owned();
                if !rel.starts_with(".rack/registry/modules/") {
                    out.push(rel);
                }
            }
        }
    }
    walk(&staged, &staged, &mut files);
    files.sort();
    assert_eq!(files.join(" "), ".rack/registry/bazel_registry.json BUILD.bazel MODULE.bazel proofs/Lib.antt rack.toml specs/Lib.antt src/main.rt");
    assert!(staged.join(".rack/registry/modules/can.base/1.1.0/source.json").exists());
    rack_project::remove_tree(&staged).unwrap();

    // A link among the sources is refused, and the failed stage removes what it made.
    std::os::unix::fs::symlink("/etc/passwd", dir.join("src/secret.rt")).unwrap();
    assert_eq!(st.stage("").map_err(|e| e.code).err(), Some(Code::Io), "a link");
    let leftovers: Vec<_> = std::fs::read_dir(dir.join(".rack")).unwrap().map(|e| e.unwrap().file_name()).filter(|n| n.to_string_lossy().starts_with(rack_project::TEMP_PREFIX)).collect();
    assert!(leftovers.is_empty(), "a failed stage left {leftovers:?}");
}

// A temporary folder is private to the user whatever the umask: rack refuses to keep state in one
// that others can write, which a umask of 0002 would make it.
#[test]
fn temporary_folders_are_private() {
    use std::os::unix::fs::PermissionsExt;
    let home = Home::new("workflow-private");
    let dir = crate::archive::temp_dir(home.path(), "private-").unwrap();
    assert_eq!(std::fs::metadata(&dir).unwrap().permissions().mode() & 0o777, 0o700);
}
