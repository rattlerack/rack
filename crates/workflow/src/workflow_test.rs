//! The workflow's checks that run without a sandbox: can archives, staging, the consumer
//! commands up to the sandbox, and can prepare's checks before its build.

use std::collections::BTreeMap;
use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use rack_failure::{Code, Error, code_of};
use rack_registrytest::{Catalog, Entry, Home, Origin, SyntheticToolchain, fill_in, fixtures, record, root};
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
    h.sandbox = Box::new(|_| Err(Error::new(Code::Internal, "this fake host has no sandbox")));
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
    pub(crate) catalog: Catalog,
    pub manager: Manager,
    pub cancel: Cancel,
    pub(crate) progress: Arc<Mutex<Vec<u8>>>,
}

/// Progress written to `out` as lines, each thing worked on told.
pub(crate) fn told(out: &Arc<Mutex<Vec<u8>>>) -> rack_progress::Progress {
    rack_progress::Progress::to(rack_terminal::Lines::new(out.clone(), rack_terminal::Style::default(), true, &[]))
}

impl Fixture {
    pub fn new() -> Fixture {
        Fixture::issued(Time::now().add(-60), &[])
    }

    /// The fixture with a toolchain 0.1.0 whose rules can take proof results.
    pub fn that_takes_results() -> Fixture {
        Fixture::issued(Time::now().add(-60), &["--define=reuse=off"])
    }

    /// The fixture with a toolchain 0.1.0 whose rules can take the library's results too and keep the proof files of what a build proves.
    pub fn that_keeps_proof_files() -> Fixture {
        Fixture::issued(Time::now().add(-60), &["--define=reuse=off", rack_bazel::KEEPS_PROOF_FILES])
    }

    /// The fixture with a toolchain 0.1.0 that has these files too, its compiler among them.
    pub fn with_files(files: &[(String, Entry)]) -> Fixture {
        Fixture::made(Time::now().add(-60), &[], files, &["0.1.0"])
    }

    /// The same, where toolchain 0.9.0 has them as well.
    pub fn with_files_in_both(files: &[(String, Entry)]) -> Fixture {
        Fixture::made(Time::now().add(-60), &[], files, &["0.1.0", "0.9.0"])
    }

    /// The fixture whose two toolchains both take proof results.
    pub fn with_two_that_take_results() -> Fixture {
        Fixture::made(Time::now().add(-60), &["--define=reuse=off"], &[], &["0.1.0", "0.9.0"])
    }

    /// The fixture with a catalog issued at this time, whose toolchain 0.1.0 has these flags too.
    fn issued(issued: Time, flags: &[&str]) -> Fixture {
        Fixture::made(issued, flags, &[], &[])
    }

    /// The fixture whose toolchain 0.1.0 has a tracer; 0.9.0, as those before there was one, has none.
    pub fn that_traces() -> Fixture {
        Fixture::with_files(&[(crate::TRACER.into(), Entry::exe("#!/bin/sh\nexit 1\n"))])
    }

    fn made(issued: Time, flags: &[&str], files: &[(String, Entry)], with: &[&str]) -> Fixture {
        let origin = Origin::new();
        let home = Home::new("workflow");
        let progress = Arc::new(Mutex::new(Vec::new()));
        let mut cat = Catalog { sequence: 1, issued, previous: None, toolchains: vec![], cans: vec![], files: vec![], before: None, before_cans: None };
        for id in ["0.1.0", "0.9.0"] {
            let mut syn = SyntheticToolchain::new(id);
            if id == "0.9.0" {
                // It has no crate `process`, and its rules are from before they could leave a crate's tests out.
                syn.entries.remove("rattle/library/process/BUILD.bazel");
                syn.entries.insert("rattle/bazel/rules.bzl".into(), Entry::file("\ndef rattle_library(name, deps = [], test_deps = [], **kwargs):\n    pass\n"));
            }
            if id == "0.1.0" || with.contains(&id) {
                syn.manifest.bazel.build_flags.extend(flags.iter().map(|f| f.to_string()));
            }
            if with.contains(&id) {
                syn.entries.extend(files.iter().cloned());
                syn.manifest.compiler_sha256 = rack_registrytest::digest(&syn.entries["bin/rattle"].body);
            }
            let archive = syn.archive();
            let r = record(&syn.manifest, &archive, Status::Active, issued);
            origin.put_toolchain(&r, archive);
            cat.toolchains.push(r);
        }
        cat.cans = rack_registrytest::publish(Some(&origin), &fixtures("0.1.0", "0.9.0"), issued).unwrap();
        cat.serve(&origin);
        // For each platform the one that the fixture's programs are checked with.
        rack_registrytest::serve_promotions(&origin, &cat.promotions(&[(rack_schema::LINUX_X86_64, "0.1.0", "0.1.0"), (rack_schema::MACOS_ARM64, "0.1.0", "0.1.0")]));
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

    /// Opens a project as a command does.
    pub fn open(&self, dir: &Path) -> rack_project::Project {
        let wait = rack_project::Wait { limit: Duration::from_secs(2), progress: &Default::default(), stop: &|| false };
        rack_project::Project::open(dir, &self.manager.dirs.homes(), wait).unwrap()
    }

    /// A path in the home of the project in `dir`.
    pub fn at(&self, dir: &Path, rel: &str) -> PathBuf {
        self.manager.dirs.homes().of(dir).unwrap().at(rel)
    }

    pub fn env(&self) -> Env<'_> {
        Env {
            manager: &self.manager,
            sandbox: &no_sandbox,
            jobs: 1,
            memory_mb: 1024,
            limits: rack_bazel::REGISTRY_LIMITS,
            progress: self.manager.progress.clone(),
            lock_wait: Duration::from_secs(2),
            downloads: None,
            with: None,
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

    /// Publishes these cans too, in a catalog after the one that was served.
    pub fn publish(&self, cans: &[rack_registrytest::Library]) {
        self.published(cans);
    }

    /// The same, and the catalog that is served then.
    pub fn published(&self, cans: &[rack_registrytest::Library]) -> Catalog {
        let mut next = self.catalog.next();
        next.cans.extend(rack_registrytest::publish(Some(&self.origin), cans, next.issued).unwrap());
        next.serve(&self.origin);
        next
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
        own.manifest.bazel.build_flags.push("--define=reuse=off".into());
        let file = |s: &SyntheticToolchain, platform| rack_registrytest::platform_record(&s.manifest, &s.archive(), platform, self.catalog.issued);
        let (of_linux, of_mac) = (file(&linux, LINUX_X86_64), file(&own, MACOS_ARM64));
        self.origin.put_file(&of_mac, own.archive());
        let next = Catalog { files: vec![of_linux, of_mac], before: None, before_cans: None, ..self.catalog.next() };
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
        self.project_with(name, kind, "0.1.0")
    }

    /// The same, for this toolchain.
    pub fn project_with(&self, name: &str, kind: &str, toolchain: &str) -> PathBuf {
        let parent = self.temp("projects");
        std::fs::create_dir_all(&parent).unwrap();
        let dir = rack_project::init(&parent, name, kind, &generation_toolchain(toolchain)).unwrap().path;
        fill_in(&dir);
        dir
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
    let r = add(&e, &dir, &["left@1.0.0".into()], Table::Crate).unwrap();
    let of = |r: &AddResult| r.brought.iter().map(|b| format!("{}@{} {}", b.name, b.version, b.license)).collect::<Vec<_>>();
    assert!(r.cans == [("left".to_string(), "1.0.0".to_string())] && r.lock_stale, "{r:?}");
    assert_eq!(of(&r), ["base@1.0.0 Apache-2.0", "left@1.0.0 Apache-2.0"]);
    assert_eq!(rack_project::read_manifest(&dir).unwrap().dependencies.get("left").map(String::as_str), Some("1.0.0"));
    assert_eq!(std::fs::read(dir.join(rack_project::MODULE_FILE)).unwrap(), before, "add changed MODULE.bazel: it resolves and generates nothing");
    add(&e, &dir, &["left@1.0.0".into()], Table::Crate).expect("the same minimum again");
    add(&e, &dir, &["base@1.2.0".into()], Table::Crate).expect("another can");
    for (req, code, mention) in [
        ("yanked@1.0.0", Code::Yanked, "superseded"),
        ("revoked@1.0.0", Code::Revoked, "a defect"),
        ("base@1.3.0", Code::Resolution, "no release base@1.3.0"),
        ("left", Code::InvalidArgument, "NAME@MINIMUM"),
        ("Left@1.0.0", Code::InvalidArgument, "NAME@MINIMUM"),
        ("left@1.0", Code::InvalidArgument, "NAME@MINIMUM"),
        ("left@^1.0.0", Code::InvalidArgument, "NAME@MINIMUM"),
    ] {
        want_code(&format!("add {req}"), add(&e, &dir, &[req.to_string()], Table::Crate), code, mention);
    }
    assert_eq!(rack_project::read_manifest(&dir).unwrap().dependencies.len(), 2, "refused adds changed rack.toml");

    let res = remove(&e, &dir, &["base".into()]).unwrap();
    assert!(res.cans == [("base".to_string(), true)] && res.lock_stale, "remove: {res:?}");
    assert!(!remove(&e, &dir, &["base".into()]).unwrap().cans[0].1, "remove again");
    want_code("remove no-name", remove(&e, &dir, &["no-name".into()]), Code::InvalidArgument, "");
}

// What an addition brings is named with its licence, a can that the added one needs too; what the project has already is not.
#[test]
fn test_add_names_the_licences_that_it_brings() {
    let f = Fixture::new();
    let mut next = f.catalog.next();
    let base = fixtures("0.1.0", "0.9.0").into_iter().find(|l| l.name == "base" && l.version == "1.0.0").unwrap();
    let lib = |name: &str, deps: &[(&str, &str)]| rack_registrytest::Library { name: name.into(), deps: deps.iter().map(|(n, v)| (n.to_string(), v.to_string())).collect(), ..base.clone() };
    let mut new = rack_registrytest::publish(Some(&f.origin), &[lib("gnu", &[]), lib("on_gnu", &[("gnu", "1.0.0")]), lib("too", &[("gnu", "1.0.0")])], next.issued).unwrap();
    new[0].license = "GPL-3.0-or-later".into();
    next.cans.extend(new);
    next.serve(&f.origin);
    let e = f.env();
    let of = |r: AddResult| r.brought.into_iter().map(|b| format!("{} {}", b.name, b.license)).collect::<Vec<_>>();
    let dir = f.project("app", "bin");
    // The tests have it first, which brings nothing to the program.
    assert_eq!(of(add(&e, &dir, &["gnu@1.0.0".into()], Table::Tests).unwrap()), ["gnu GPL-3.0-or-later"]);
    assert_eq!(of(add(&e, &dir, &["on_gnu@1.0.0".into()], Table::Crate).unwrap()), ["gnu GPL-3.0-or-later", "on_gnu Apache-2.0"]);
    assert_eq!(of(add(&e, &dir, &["too@1.0.0".into()], Table::Crate).unwrap()), ["too Apache-2.0"]);
}

// A pre-release, and a version with build metadata, are added by what names them; what is no version is refused with what is wrong.
#[test]
fn test_add_takes_the_versions_that_cargo_has() {
    let f = Fixture::new();
    let mut next = f.catalog.next();
    let base = fixtures("0.1.0", "0.9.0").into_iter().find(|l| l.name == "base" && l.version == "1.0.0").unwrap();
    let lib = |name: &str, version: &str| rack_registrytest::Library { name: name.into(), version: version.into(), ..base.clone() };
    next.cans.extend(rack_registrytest::publish(Some(&f.origin), &[lib("prism", "0.1.0-preview.23"), lib("zlib", "1.1.23+zlib.1.3.1")], next.issued).unwrap());
    next.serve(&f.origin);
    let e = f.env();
    let dir = f.project("app", "bin");
    let r = add(&e, &dir, &["prism@0.1.0-preview.23".into(), "zlib@1.1.23".into()], Table::Crate).unwrap();
    assert_eq!(r.brought.iter().map(|b| (b.name.as_str(), b.version.as_str())).collect::<Vec<_>>(), [("prism", "0.1.0-preview.23"), ("zlib", "1.1.23+zlib.1.3.1")]);
    let m = rack_project::read_manifest(&dir).unwrap();
    assert_eq!((m.dependencies["prism"].as_str(), m.dependencies["zlib"].as_str()), ("0.1.0-preview.23", "1.1.23"));
    want_code("one that is not there", add(&e, &dir, &["prism@0.1.0-preview.24".into()], Table::Crate), Code::Resolution, "no release prism@0.1.0-preview.24");
    want_code("its release, which is not there yet", add(&e, &dir, &["prism@0.1.0".into()], Table::Crate), Code::Resolution, "no release prism@0.1.0");
    want_code("no version", add(&e, &dir, &["prism@0.1.0-preview.023".into()], Table::Crate), Code::InvalidArgument, "its pre-release number, 023, begins with a zero");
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
    assert!(add(&e, &dir, &["base@1.0.0".into()], Table::Tests).unwrap().lock_stale);
    add(&e, &dir, &["left@1.0.0".into()], Table::Crate).unwrap();
    assert_eq!(tables(), (vec!["left".to_string()], vec!["base@1.0.0".to_string()]));
    want_code("the tests' own among the others", add(&e, &dir, &["base@1.0.0".into()], Table::Crate), Code::InvalidArgument, "base is in rack.toml's [test-dependencies] already");
    want_code("another among the tests'", add(&e, &dir, &["left@1.0.0".into()], Table::Tests), Code::InvalidArgument, "left is in rack.toml's [dependencies] already");
    want_code("a release that is not there", add(&e, &dir, &["base@1.3.0".into()], Table::Tests), Code::Resolution, "no release base@1.3.0");
    // An update finds it, and locks.
    let update = |r: &str| lock(&e, &dir, &LockOptions { regenerate: false, update: vec![r.into()], offline: false });
    assert_eq!(update("base@1.2.0").unwrap().cans.iter().map(|c| format!("{}@{}", c.name, c.version)).collect::<Vec<_>>(), ["base@1.2.0", "left@1.0.0"]);
    assert_eq!(tables(), (vec!["left".to_string()], vec!["base@1.2.0".to_string()]));
    want_code("an update of none", update("right@1.0.0"), Code::InvalidArgument, "right is not a direct dependency");
    assert_eq!(remove(&e, &dir, &["base".into()]).unwrap().cans, [("base".to_string(), true)]);
    assert_eq!(tables(), (vec!["left".to_string()], vec![]));
}

// add --build puts a can in the table of the build script, where one of the crate's own may be too. update and remove reach both.
#[test]
fn test_add_for_the_build_script() {
    let f = Fixture::new();
    let e = f.env();
    let dir = f.project("mine", "lib");
    let tables = || {
        let m = rack_project::read_manifest(&dir).unwrap();
        [m.dependencies, m.build_dependencies].map(|cans| cans.into_iter().map(|(n, v)| format!("{n}@{v}")).collect::<Vec<_>>().join(" "))
    };
    add(&e, &dir, &["base@1.0.0".into(), "left@1.0.0".into()], Table::Build).unwrap();
    add(&e, &dir, &["base@1.2.0".into()], Table::Crate).unwrap();
    assert_eq!(tables(), ["base@1.2.0", "base@1.0.0 left@1.0.0"]);
    want_code("a release that is not there", add(&e, &dir, &["base@1.3.0".into()], Table::Build), Code::Resolution, "no release base@1.3.0");
    let update = lock(&e, &dir, &LockOptions { regenerate: false, update: vec!["left@1.0.0".into()], offline: false });
    assert_eq!(update.unwrap().cans.iter().map(|c| format!("{}@{}", c.name, c.version)).collect::<Vec<_>>(), ["base@1.2.0", "left@1.0.0"]);
    assert_eq!(remove(&e, &dir, &["base".into()]).unwrap().cans, [("base".to_string(), true)]);
    assert_eq!(tables(), ["", "left@1.0.0"]);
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
            old.expect("a program");
        }
        set("0.9.0", &[]).expect("without the table");
        set("0.1.0", &[("base", "1.0.0")]).expect("a toolchain that can");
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
        std::fs::write(dir.join(rack_project::BUILD_FILE), rack_project::generate_build(&m, rack_project::project_shows(&dir).unwrap()).unwrap()).unwrap();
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
    add(&e, &dir, &["base@1.0.0".into()], Table::Crate).unwrap();
    assert_eq!(read(), mine);
    add(&e, &dir, &["left@1.0.0".into()], Table::Crate).unwrap();
    assert_eq!(read(), format!("{mine}  left = \"1.0.0\"\n"));
    add(&e, &dir, &["base@1.2.0".into()], Table::Crate).unwrap();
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
    want_code("unknown field", add(&e, &dir, &["left@1.0.0".into()], Table::Crate), Code::InvalidManifest, "line 3: registry: ");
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
    add(&e, &dir, &["left@1.0.0".into()], Table::Crate).unwrap();
    let module = dir.join(rack_project::MODULE_FILE);
    let original = std::fs::read(&module).unwrap();
    let edited = [original.as_slice(), b"bazel_dep(name = \"rules_go\", version = \"0.50.0\")\n"].concat();
    std::fs::write(&module, &edited).unwrap();
    let snapshot = || -> BTreeMap<&str, Option<Vec<u8>>> { rack_project::TRANSACTED.iter().map(|n| (*n, std::fs::read(dir.join(n)).ok())).collect() };
    let err = lock(&e, &dir, &LockOptions::default()).unwrap_err();
    assert_eq!(err.text("files"), Some("MODULE.bazel"), "{err}");
    want_code::<()>("a hand edit", Err(err), Code::InvalidManifest, "MODULE.bazel was edited by hand");
    // With --regenerate the lock goes on, keeps a copy, and here fails at a release that is not there: nothing
    // is written.
    let manifest = dir.join(rack_project::MANIFEST_FILE);
    let (had, before) = (std::fs::read_to_string(&manifest).unwrap(), {
        std::fs::write(&manifest, std::fs::read_to_string(&manifest).unwrap().replace("left = \"1.0.0\"", "left = \"9.0.0\"")).unwrap();
        snapshot()
    });
    want_code("a release that is not there", lock(&e, &dir, &LockOptions { regenerate: true, update: vec![], offline: false }), Code::Resolution, "rack.toml asks for left@9.0.0");
    let backups: Vec<PathBuf> = std::fs::read_dir(f.manager.dirs.homes().of(&dir).unwrap().replaced)
        .unwrap()
        .map(|e| e.unwrap().path())
        .filter(|p| p.file_name().unwrap().to_string_lossy().starts_with("MODULE.bazel.hand-edited-"))
        .collect();
    assert_eq!(backups.len(), 1, "backups {backups:?}");
    assert_eq!(std::fs::read(&backups[0]).unwrap(), edited, "the backup is not the hand-edited file");
    assert_eq!(snapshot(), before, "a failed lock changed the project's files");
    std::fs::write(&manifest, had).unwrap();
    // An update to a minimum that does not exist, or of a can that is not a dependency,
    // leaves rack.toml as it was.
    std::fs::write(&module, &original).unwrap();
    want_code("update to a missing release", lock(&e, &dir, &LockOptions { regenerate: false, update: vec!["left@9.0.0".into()], offline: false }), Code::Resolution, "");
    want_code(
        "update of a can that is not a dependency",
        lock(&e, &dir, &LockOptions { regenerate: false, update: vec!["right@1.0.0".into()], offline: false }),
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
    let p = f.open(&dir);
    for (i, want) in [true, false].into_iter().enumerate() {
        f.progress.lock().unwrap().clear();
        crate::consumer::fetch_and_check(&e, &p, &cat, &graph, false).unwrap().0.release();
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
    let p = f.open(&f.project("app", "bin"));
    crate::consumer::fetch_and_check(&e, &p, &cat, &graph, false).unwrap().0.release();
    assert_eq!(f.origin.hits(&served), 1);
    p.close().unwrap();
}

/// Writes the lock rack lock writes from the fixture's catalog, so that the frozen checks pass in a test that has no sandbox to ask the compiler in: for a
/// project with no dependency, or whose graph asks for one version of each can, which is then the one that is selected.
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
    let inst = f.manager.use_toolchain(&Cancel::new(), &m.toolchain).unwrap();
    let p = f.open(dir);
    let w = rack_project::Workspace::alone(m.clone(), vec![]).unwrap();
    let g = p.read_generated(&w, &generation_toolchain(&m.toolchain), None).unwrap().remove(0);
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

// A lock has the whole graph, and is the same each time. Nothing is started for it: this host has no sandbox.
#[test]
fn a_lock_selects_the_cans_and_starts_nothing() {
    let f = Fixture::new();
    let (e, dir) = (f.env(), f.project("app", "bin"));
    add(&e, &dir, &["left@1.0.0".into(), "right@1.0.0".into()], Table::Crate).unwrap();
    let r = lock(&e, &dir, &LockOptions::default()).unwrap();
    assert_eq!(r.cans.iter().map(|c| rack_registry::key(&c.name, &c.version)).collect::<Vec<_>>(), ["base@1.1.0", "left@1.0.0", "right@1.0.0"]);
    let files = || rack_project::TRANSACTED.map(|n| std::fs::read(dir.join(n)).ok());
    let first = files();
    lock(&e, &dir, &LockOptions::default()).unwrap();
    assert_eq!(files(), first);
    want_code("a build, which has Bazel resolve the graph", build(&e, &dir, &Pick::Here, false), Code::UnsupportedHost, "no sandbox in this test");
    // What keeps a graph from being selected is said of the lock, and nothing is written.
    add(&e, &dir, &["cycle_a@1.0.0".into()], Table::Crate).unwrap();
    want_code("a circle", lock(&e, &dir, &LockOptions::default()), Code::Resolution, "cycle: rack.toml → cycle_a@1.0.0 → cycle_b@1.0.0 → cycle_a@1.0.0");
    assert_eq!(files()[1..], first[1..]);
}

// S04: a lock runs nothing of the toolchain, so it checks the files that it reads and no other. A build checks them all.
#[test]
fn a_lock_checks_what_it_reads_of_the_toolchain() {
    use std::os::unix::fs::PermissionsExt;
    let f = Fixture::new();
    let (e, dir) = (f.env(), f.project("app", "bin"));
    let toolchain = f.manager.dirs.toolchain("0.1.0");
    let rules = rack_schema::names::rules_file(&f.manager.use_toolchain(&f.cancel, "0.1.0").unwrap().manifest.bazel);
    for (name, more, read) in [("LICENSE", "changed\n", false), (rules.as_str(), "# changed\n", true), (rack_schema::TOOLCHAIN_MANIFEST_NAME, " ", true)] {
        let file = toolchain.join(name);
        let own = std::fs::read(&file).unwrap();
        std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o644)).unwrap();
        std::fs::write(&file, [own.as_slice(), more.as_bytes()].concat()).unwrap();
        let locked = lock(&e, &dir, &LockOptions::default());
        if read { want_code(name, locked, Code::Integrity, "run `rack toolchain install 0.1.0`") } else { locked.map(drop).unwrap() }
        if !read { want_code(name, build(&e, &dir, &Pick::Here, false), Code::Integrity, "damaged") }
        std::fs::write(&file, own).unwrap();
        lock(&e, &dir, &LockOptions::default()).unwrap();
    }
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
    let inst = mac.use_toolchain(&Cancel::new(), "0.1.0").unwrap();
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

/// A Mac, and a project there that is locked with the can wire, whose proofs the registry has for Linux.
pub(crate) struct MacProject {
    pub f: Fixture,
    pub mac: Manager,
    /// What is served, whose platform list has no proofs yet.
    pub catalog: Catalog,
    /// The report of wire's proofs on Linux.
    linux: rack_schema::ProofReport,
    pub dir: PathBuf,
    pub said: Arc<Mutex<Vec<u8>>>,
}

impl MacProject {
    pub fn new() -> MacProject {
        MacProject::of("pub fn f() {}\n", &[])
    }

    /// The same, whose can wire has this source, and which uses these cans too.
    pub fn of(source: &str, others: &[rack_registrytest::Library]) -> MacProject {
        MacProject::with(source, others, false)
    }

    /// The same, whose tests alone use wire.
    pub fn of_tests(source: &str, others: &[rack_registrytest::Library]) -> MacProject {
        MacProject::with(source, others, true)
    }

    fn with(source: &str, others: &[rack_registrytest::Library], tests: bool) -> MacProject {
        let f = Fixture::new();
        let (mac, before) = f.mac();
        let library = rack_registrytest::Library::new("wire", "1.0.0", &[], source.into(), &["0.1.0"]);
        let archive = library.archive().unwrap();
        let mut can = library.record(&archive, before.issued);
        let toolchain = &before.toolchains[0];
        let step = |name: &str| rack_schema::ProofReportStep { targets: vec![name.into()], exit_code: 0, events_sha256: rack_registrytest::digest(b"events") };
        let linux = rack_schema::ProofReport {
            name: can.name.clone(),
            version: can.version.clone(),
            archive_sha256: can.archive.sha256.clone(),
            source_repo: can.source_repo.clone(),
            source_commit: can.source_commit.clone(),
            source_path: can.source_path.clone(),
            toolchain: rack_schema::ProofReportToolchain {
                id: toolchain.id.clone(),
                archive_sha256: toolchain.archive.sha256.clone(),
                compiler_sha256: toolchain.compiler_sha256.clone(),
                proof_report_sha256: toolchain.proof_report_sha256.clone(),
            },
            graph: vec![],
            build: step("//:wire"),
            test: None,
            tests: BTreeMap::new(),
            assumptions: rack_schema::PROOF_TRUST_STATEMENT.into(),
            checked_at: before.issued,
            results: None,
        };
        let report = rack_schema::canonical(&linux.value()).unwrap();
        can.proof_report_sha256_by_toolchain.insert("0.1.0".into(), rack_registrytest::digest(&report));
        f.origin.put(&can.proof_report_url_by_toolchain["0.1.0"], report);
        f.origin.put(&can.archive.url, archive);
        let mut catalog = before.next();
        for other in others {
            let archive = other.archive().unwrap();
            let can = other.record(&archive, before.issued);
            f.origin.put(&can.archive.url, archive);
            catalog.cans.push(can);
        }
        catalog.cans.push(can);
        catalog.serve(&f.origin);

        let dir = f.project("app", "bin");
        let mut m = rack_project::read_manifest(&dir).unwrap();
        if tests { &mut m.test_dependencies } else { &mut m.dependencies }.insert("wire".into(), "1.0.0".into());
        m.dependencies.extend(others.iter().map(|o| (o.name.clone(), o.version.clone())));
        std::fs::write(dir.join(rack_project::MANIFEST_FILE), m.text()).unwrap();
        std::fs::write(dir.join(rack_project::MODULE_FILE), rack_project::generate_module(&m, &generation_toolchain(&m.toolchain)).unwrap()).unwrap();
        std::fs::write(dir.join(rack_project::BUILD_FILE), rack_project::generate_build(&m, rack_project::project_shows(&dir).unwrap()).unwrap()).unwrap();
        lock_by_hand(&f, &dir);
        MacProject { f, mac, catalog, linux, dir, said: Default::default() }
    }

    fn fetch(&self) -> rack_failure::Result<FetchResult> {
        fetch(&Env { manager: &self.mac, progress: told(&self.said), ..self.f.env() }, &self.dir)
    }

    /// The Mac's report, with these results.
    pub fn report(&self, results: &[u8]) -> rack_schema::ProofReport {
        let of_mac = &self.catalog.files[1];
        let url = format!("{}/wire/release/1.0.0/results-macos-arm64.tar.gz", rack_registrytest::RELEASES);
        self.f.origin.put(&url, results.to_vec());
        rack_schema::ProofReport {
            toolchain: rack_schema::ProofReportToolchain { archive_sha256: of_mac.archive.sha256.clone(), compiler_sha256: of_mac.compiler_sha256.clone(), ..self.linux.toolchain.clone() },
            results: Some(rack_schema::Archive { url, sha256: rack_registrytest::digest(results), size_bytes: results.len() as i64 }),
            ..self.linux.clone()
        }
    }

    /// Serves the next catalog, whose platform list names this report as that of wire's proofs on a Mac.
    pub fn prove(&self, report: &rack_schema::ProofReport) -> String {
        let (next, url) = (self.catalog.next(), format!("{}/wire/release/1.0.0/report-macos-arm64.json", rack_registrytest::RELEASES));
        let report = rack_schema::canonical(&report.value()).unwrap();
        let mut list = next.platforms();
        list.proofs.push(rack_schema::PlatformProof {
            name: "wire".into(),
            version: "1.0.0".into(),
            toolchain: "0.1.0".into(),
            platform: rack_schema::MACOS_ARM64.into(),
            report_sha256: rack_registrytest::digest(&report),
            report_url: url.clone(),
        });
        self.f.origin.put(&url, report);
        let list = rack_registrytest::sign(rack_schema::canonical(&list.value()).unwrap());
        rack_registrytest::serve_envelopes(&self.f.origin, next.sequence, next.envelope(), list, next.cans_envelope());
        url
    }

    fn of_linux(&self) -> &str {
        &self.catalog.cans.last().unwrap().proof_report_url_by_toolchain["0.1.0"]
    }

    /// The published results that the Mac keeps.
    fn kept(&self) -> std::collections::BTreeSet<String> {
        let dir = self.mac.dirs.proofs().join(&self.catalog.files[1].archive.sha256).join("published");
        std::fs::read_dir(dir).map_or(Default::default(), |d| d.flatten().map(|e| e.file_name().to_string_lossy().into_owned()).filter(|n| n.ends_with(".tar")).collect())
    }
}

// The catalog's own record of a can has its report on Linux, whose toolchain has another archive than a Mac's: a Mac does
// not ask for it. When the platform list has the Mac's own, that one is taken, for a
// lock made before it too.
#[test]
fn a_mac_takes_the_published_results_of_its_own_platform_alone() {
    let p = MacProject::new();
    let told = |p: &MacProject| String::from_utf8(p.said.lock().unwrap().clone()).unwrap();
    for _ in 0..2 {
        p.fetch().expect("a can with Linux's proof results, on a Mac");
    }
    let said = told(&p);
    assert!(p.kept().is_empty() && said.contains("those for this platform are not published yet"), "{said}");

    let (results, names) = crate::proofs_test::results_with(&p.catalog.files[1].archive.sha256);
    let url = p.prove(&p.report(&results));
    p.said.lock().unwrap().clear();
    for _ in 0..2 {
        p.fetch().expect("a can with a Mac's proof results, on a Mac");
    }
    let said = told(&p);
    assert_eq!((p.kept(), p.f.origin.hits(&url)), (names, 1), "{said}");
    assert!(!said.contains("not published yet"), "{said}");
    assert_eq!(p.f.origin.hits(p.of_linux()), 0, "a Mac asked for Linux's proof report");
    // Linux goes on with its own.
    fetch(&p.f.env(), &p.dir).unwrap();
    assert_eq!(p.f.origin.hits(&url), 1, "Linux asked for a Mac's proof report");
}

// What the platform list names is held to be this release's, made with this platform's toolchain.
#[test]
fn a_mac_refuses_a_proof_report_that_is_not_its_cans() {
    let refused = |what: &str, change: &dyn Fn(&MacProject, &mut rack_schema::ProofReport), after: &dyn Fn(&MacProject, &str), why: &str| {
        let p = MacProject::new();
        let (results, _) = crate::proofs_test::results_with(&p.catalog.files[1].archive.sha256);
        let mut report = p.report(&results);
        change(&p, &mut report);
        let url = p.prove(&report);
        after(&p, &url);
        let e = p.fetch().expect_err(what);
        assert!(e.code == Code::Integrity && e.to_string().contains("wire@1.0.0") && e.to_string().contains(why), "{what}: {e}");
        assert!(p.kept().is_empty(), "{what}: something was taken");
    };
    let nothing = |_: &MacProject, _: &str| ();
    refused("Linux's report as a Mac's", &|p, r| *r = p.linux.clone(), &nothing, "with another toolchain");
    refused("another release's report", &|_, r| r.version = "2.0.0".into(), &nothing, "wire@2.0.0");
    refused("a changed report", &|_, _| (), &|p, url| p.f.origin.put(url, b"{}".to_vec()), "that the registry signed");
    refused("changed results", &|_, _| (), &|p, _| drop(p.report(b"others")), "");
    refused("Linux's results in a Mac's report", &|p, r| *r = p.report(&crate::proofs_test::results_with(&p.linux.toolchain.archive_sha256).0), &nothing, "");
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

    let manifest = dir.join(rack_project::MANIFEST_FILE);
    let original = std::fs::read_to_string(&manifest).unwrap();
    std::fs::write(&manifest, original.replace("\"Apache-2.0\"", "\"Mine-1.0\"")).unwrap();
    lock_by_hand(&f, &dir);
    let err = can_prepare(&e, &dir, &out).unwrap_err();
    assert_eq!(err.text("rule"), Some(rack_publish::RULE_LICENSE), "the refusal names no licence rule: {err}");
    std::fs::write(&manifest, original).unwrap();
    lock_by_hand(&f, &dir);

    want_code("a can that passes every check, with no sandbox", can_prepare(&e, &dir, &out), Code::UnsupportedHost, "no sandbox");
    let said = String::from_utf8(f.progress.lock().unwrap().clone()).unwrap();
    assert!(said.contains("in no git repository") && said.contains("not in the can: .gitignore, rack.lock"), "{said}");
    assert!(said.contains("warning: demo_can has no specs/Allows.antt"), "a new library is not asked for its allowances: {said}");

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
    want_code("a program whose rack.toml declares no licence", can_prepare(&e, &bin, &out), Code::Policy, "rack.toml lacks what publishing needs");
}

// A program is prepared as a library is, once it has what publishing needs.
#[test]
fn test_can_prepare_takes_a_program() {
    let f = Fixture::new();
    let e = f.env();
    let (dir, out) = (f.project("framed", "bin"), f.temp("prepared"));
    std::fs::copy(concat!(env!("CARGO_MANIFEST_DIR"), "/../../LICENSE"), dir.join("LICENSE")).unwrap();
    let mut m = rack_project::read_manifest(&dir).unwrap();
    (m.description, m.homepage, m.license) = (Some("Frames".into()), Some("https://cans.test/framed".into()), Some("Apache-2.0".into()));
    std::fs::write(dir.join("rack.toml"), m.text()).unwrap();
    lock_by_hand(&f, &dir);
    let list = can_list(&dir).unwrap();
    assert!(list.tree.get("src/main.rt").is_some() && list.left_out == [".gitignore", "rack.lock"], "{list:?}");
    want_code("a program that every check passes, with no sandbox", can_prepare(&e, &dir, &out), Code::UnsupportedHost, "no sandbox");
    assert!(!f.said().contains("Allows.antt"), "{}", f.said());
}

// What rack init wrote for the author to replace is not published: the refusal names each field that still has it, and what to
// write there. It is known in a project that has another name since, too.
#[test]
fn test_can_prepare_refuses_what_init_wrote() {
    let f = Fixture::new();
    let e = f.env();
    let (projects, out) = (f.temp("projects"), f.temp("prepared"));
    std::fs::create_dir_all(&projects).unwrap();
    let dir = rack_project::init(&projects, "demo_can", "lib", &generation_toolchain("0.1.0")).unwrap().path;
    let made = rack_project::read_manifest(&dir).unwrap();
    let with = |change: &dyn Fn(&mut rack_schema::Manifest)| {
        let mut m = made.clone();
        change(&mut m);
        std::fs::write(dir.join("rack.toml"), m.text()).unwrap();
        lock_by_hand(&f, &dir);
        can_prepare(&e, &dir, &out).unwrap_err()
    };
    let (description, homepage) = ("in `description`, what the can does", "in `homepage`, the can's own https address");
    let described = |m: &mut rack_schema::Manifest| m.description = Some("Describe a shape in words".into());
    let housed = |m: &mut rack_schema::Manifest| m.homepage = Some("https://github.com/alice/demo_can".into());
    let refused = [
        ("both", with(&|_| {}), true, true),
        ("the homepage", with(&described), false, true),
        ("the description", with(&housed), true, false),
        ("those of an earlier name", with(&|m| (m.description, m.homepage) = (Some("Describe old here, in 1 to 256 characters".into()), Some("https://example.test/old".into()))), true, true),
    ];
    for (what, err, of_description, of_homepage) in refused {
        let said = err.to_string();
        assert_eq!((err.code, err.text("rule"), err.text("file")), (Code::Policy, Some(rack_publish::RULE_MANIFEST), Some("rack.toml")), "{what}: {said}");
        assert_eq!((said.contains(description), said.contains(homepage)), (of_description, of_homepage), "{what}: {said}");
    }
    let passed = with(&|m| {
        described(m);
        housed(m);
    });
    assert_eq!(passed.code, Code::UnsupportedHost, "a can that says its own stops only at the sandbox: {passed}");
    assert!(!out.exists());
}

// The library rack init makes is a can at its folder's root, and stays that can with programs and
// tools beside it. A file it needs and does not have is refused by name.
#[test]
fn test_a_new_library_is_a_can_at_its_root() {
    let home = Home::new("can-list");
    let toolchain = generation_toolchain("0.1.0");
    let dir = rack_project::init(home.path(), "example", "lib", &toolchain).unwrap().path;
    fill_in(&dir);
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
    for (path, mention) in [("src/lib.rt", "src/lib.rt"), ("BUILD.bazel", "no BUILD.bazel")] {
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
        let f = Fixture::issued(Time::now().add(-days * DAY - 60), &[]);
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
            run("test", &|| test(&e, &lib, &Pick::Here, offline, None, false).map(drop));
            run("verify", &|| verify(&e, &lib, &Pick::Here, offline, None).map(drop));
            run("check", &|| check(&e, &lib, &Pick::Here, offline, None).map(drop));
            run("run", &|| crate::run(&e, &bin, &Pick::Here, offline, &|_| Ok(())));
            if !offline {
                f.manager.told_old.store(false, std::sync::atomic::Ordering::Relaxed);
                lock(&e, &bin, &LockOptions::default()).unwrap();
                said("lock");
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
        add(&e, &bin, &["left@1.0.0".into()], Table::Crate).unwrap();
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
    want_code("test", test(&e, &dir, &Pick::Here, false, None, false), Code::Integrity, "damaged");
    want_code("verify", verify(&e, &dir, &Pick::Here, false, None), Code::Integrity, "damaged");
    want_code("can prepare", can_prepare(&e, &dir, &f.temp("prepared")), Code::Integrity, "damaged");
    want_code("check", check(&e, &dir, &Pick::Here, false, None), Code::UnsupportedHost, "no sandbox in this test");
}

// A build takes the library's compiled interfaces from the toolchain, so one that was changed is refused, by its name,
// before anything is built; also one of the same size, and one that lies beside them and is no part of the toolchain.
#[test]
fn a_changed_interface_of_the_library_is_refused_by_name() {
    use rack_registrytest::LIBRARY_INTERFACE;
    use std::os::unix::fs::PermissionsExt;
    let f = Fixture::new();
    let e = f.env();
    let dir = f.project("demo_can", "lib");
    lock_by_hand(&f, &dir);
    let file = f.manager.dirs.toolchain("0.1.0").join(LIBRARY_INTERFACE);
    let refused = |name: &str| {
        want_code("build", build(&e, &dir, &Pick::Here, false), Code::Integrity, name);
        want_code("test", test(&e, &dir, &Pick::Here, false, None, false), Code::Integrity, name);
        want_code("verify", verify(&e, &dir, &Pick::Here, false, None), Code::Integrity, name);
    };
    want_code("as it was installed", build(&e, &dir, &Pick::Here, false), Code::UnsupportedHost, "no sandbox in this test");

    let own = std::fs::read(&file).unwrap();
    let mut other = own.clone();
    other[0] ^= 1;
    std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o644)).unwrap();
    std::fs::write(&file, other).unwrap();
    refused(LIBRARY_INTERFACE);

    std::fs::write(&file, own).unwrap();
    let folder = file.parent().unwrap();
    std::fs::set_permissions(folder, std::fs::Permissions::from_mode(0o755)).unwrap();
    std::fs::write(folder.join("another.rti"), "an interface\n").unwrap();
    refused("another.rti");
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
        ("an unlisted toolchain", with("rack.toml", &other_manifest(&|m| m.toolchain = "0.9.0".into())), "left-1.0.0", "toolchain 0.9.0"),
    ];
    for (name, entries, top, mention) in cases {
        let err = check_can_archive(open(&entries, top).as_slice(), &r, &scratch).err().unwrap_or_else(|| panic!("{name}: accepted"));
        assert!(code_of(&err) == Code::Integrity && err.to_string().contains(mention), "{name}: {err}");
    }
    // A program is a can as good as any other, but no dependency.
    let program = rack_registrytest::Library::new("left", "1.0.0", &[("base", "1.0.0")], "fn main() {}\n".into(), &["0.1.0"]).as_program();
    let err = check_can_archive(open(&program.files().unwrap(), "left-1.0.0").as_slice(), &r, &scratch).unwrap_err();
    assert!(code_of(&err) == Code::Resolution && err.to_string().contains("left@1.0.0 is a program") && err.hinted() == Some("`rack install left` installs it"), "{err}");
    // Its record says nothing of what its tests need, and a can that says so in its rack.toml is a good one.
    let mut tested = lib;
    tested.test_deps = [("right".to_string(), "1.0.0".to_string())].into();
    let r = tested.record(&tested.archive().unwrap(), Time::now());
    assert_eq!(r.dependencies.keys().collect::<Vec<_>>(), ["base"]);
    check_can_archive(open(&tested.files().unwrap(), "left-1.0.0").as_slice(), &r, &scratch).expect("a can with test-only cans");
    // One whose rack.toml says large is a good one too.
    let mut m = Manifest::parse(&good["rack.toml"].body).unwrap();
    m.large = true;
    let mut large = with("rack.toml", &m.text());
    large.insert("BUILD.bazel".into(), Entry::file(rack_project::generate_build(&m, rack_project::Shown { tests: rack_source::shows_tests(&good["src/lib.rt"].body), ..rack_project::Shown::default() }).unwrap()));
    check_can_archive(open(&large, "left-1.0.0").as_slice(), &r, &scratch).expect("a large can");
    // A key that this rack does not know may be a newer one's, and the refusal says so. Any other fault gets no such hint.
    let hint = "a newer rack may know that key: update rack with apt or Homebrew if one of them installed it, and otherwise with `rack self update`";
    let text = String::from_utf8(good["rack.toml"].body.clone()).unwrap();
    for (what, manifest, mention, want) in [
        ("an unknown key", text.replacen("schema = 1\n", "schema = 1\nhuge = true\n", 1), "can left@1.0.0 has an invalid rack.toml: line 2: huge: is not a known field", Some(hint)),
        ("a wrong value", text.replacen("schema = 1\n", "schema = 1\nlarge = 4\n", 1), "can left@1.0.0 has an invalid rack.toml: line 2: large: must be a boolean, not integer", None),
    ] {
        let archive = open(&with("rack.toml", &manifest), "left-1.0.0");
        for err in [check_can_archive(archive.as_slice(), &r, &scratch).unwrap_err(), crate::archive::kind_of(archive.as_slice(), &r).unwrap_err()] {
            assert!(code_of(&err) == Code::Integrity && err.to_string() == mention && err.hinted() == want, "{what}: {err} {:?}", err.hinted());
        }
    }
    let archive = open(&with("rack.toml", &text.replacen("schema = 1\n", "schema = 1\nlinks = \"z\"\n", 1)), "left-1.0.0");
    want_code("a library's name with no build script", check_can_archive(archive.as_slice(), &r, &scratch), Code::Integrity, "can left@1.0.0 has an invalid rack.toml: links: says that left brings the library \"z\", and it has no build.rt that would link it");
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
    std::fs::write(dir.join(rack_project::BUILD_FILE), rack_project::generate_build(&m, rack_project::Shown { tests: true, ..rack_project::Shown::default() }).unwrap()).unwrap();
    std::fs::create_dir_all(dir.join(".rack/out")).unwrap();
    std::fs::write(dir.join(".rack/out/app"), "old").unwrap();
    std::fs::write(dir.join("notes.txt"), "mine").unwrap();
    let d = rack_registry::walk(&records, &rack_registry::Roots::project("app", deps.clone()), None).unwrap();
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
