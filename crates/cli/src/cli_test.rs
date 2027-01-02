//! The rack command's invocations, help, --json results and exit statuses.

use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use rack_failure::{Code, Error};
use rack_registrytest::{Catalog, Home, ORIGIN, Origin, SyntheticToolchain, record, root};
use rack_schema::{ReviewPolicy, Status, Time};
use rack_toolchain::{Dirs, Host, Manager};
use rack_transport::Cancel;

use crate::*;

/// What one invocation wrote and how it ended.
struct Ran {
    code: i32,
    stdout: String,
    stderr: String,
}

impl Ran {
    /// The answer of a command run with --json: the last record, each of the others being one of
    /// progress. Nothing is said on stderr.
    #[track_caller]
    fn answer(&self) -> &str {
        assert!(self.stdout.ends_with('\n') && self.stderr.is_empty(), "{:?} {:?}", self.stdout, self.stderr);
        let records: Vec<serde_json::Value> = self.stdout.lines().map(|l| serde_json::from_str(l).unwrap_or_else(|e| panic!("{l:?} is no record: {e}"))).collect();
        let answers = records.iter().filter(|r| r["type"] == "result").count();
        assert!(answers == 1 && records.last().unwrap()["type"] == "result", "{}", self.stdout);
        assert_eq!(records.last().unwrap()["ok"].as_bool(), Some(self.code == 0), "{}", self.stdout);
        self.stdout.trim_end().rsplit('\n').next().unwrap()
    }
}

fn no_env(_: Getenv, _: &Progress) -> rack_failure::Result<Manager> {
    Err(Error::new(Code::Internal, "this invocation reached the environment"))
}

fn refused_sandbox() -> rack_failure::Result<Box<dyn rack_bazel::Confine>> {
    Err(Error::new(Code::UnsupportedHost, "no sandbox in this test"))
}

/// The rack an invocation runs: its release line, environment and terminal, and how many
/// background checks it started.
#[derive(Default)]
struct Rack {
    releases: Option<ReleaseSource>,
    /// The toolchain it ships with, by id and archive digest; `None` for the one this build names.
    toolchain: Option<(String, String)>,
    env: std::collections::BTreeMap<&'static str, OsString>,
    /// Whether stderr is a terminal, and no other stream.
    terminal: bool,
    program: PathBuf,
    started: std::cell::Cell<usize>,
    /// The page it showed, and whether there is no browser to show one.
    browsed: std::cell::RefCell<Option<PathBuf>>,
    no_browser: bool,
    /// The snap that its browser is, which may not read the page.
    snap: Option<&'static str>,
}

/// Runs rack in-process with `environment`, in `cwd`, as a build from source with no environment.
fn invoke_in(environment: Environment, cwd: &Path, args: &[&str]) -> Ran {
    invoke_as(&Rack::default(), environment, cwd, args)
}

fn invoke_as(rack: &Rack, environment: Environment, cwd: &Path, args: &[&str]) -> Ran {
    let stdout = Arc::new(Mutex::new(Vec::<u8>::new()));
    let stderr = Arc::new(Mutex::new(Vec::<u8>::new()));
    let cancel = Cancel::new();
    let getenv = |k: &str| rack.env.get(k).cloned();
    let background = |_: &Path| {
        rack.started.set(rack.started.get() + 1);
        Ok(())
    };
    let ctx = Context {
        stdout: stdout.clone(),
        stderr: stderr.clone(),
        getenv: &getenv,
        environment,
        sandbox: &refused_sandbox,
        cancel: &cancel,
        cwd: Ok(cwd.to_path_buf()),
        program: Ok(rack.program.clone()),
        releases: rack.releases.clone(),
        toolchain: rack.toolchain.as_ref().map_or(TOOLCHAIN, |(id, sha256)| ShippedToolchain { id, sha256 }),
        attached: Attached { stderr: rack.terminal, ..Attached::default() },
        background: &background,
        browse: &|page| {
            rack.browsed.replace(Some(page.to_path_buf()));
            match rack.snap {
                Some(snap) => Err(crate::Unshown::Closed(snap.into())),
                None if rack.no_browser => Err(crate::Unshown::Failed(std::io::Error::other("no browser in this test"))),
                None => Ok(()),
            }
        },
    };
    let args: Vec<String> = args.iter().map(|a| a.to_string()).collect();
    let code = run(&ctx, &args);
    let text = |b: &Arc<Mutex<Vec<u8>>>| String::from_utf8(b.lock().unwrap().clone()).unwrap();
    Ran { code, stdout: text(&stdout), stderr: text(&stderr) }
}

fn invoke(args: &[&str]) -> Ran {
    invoke_in(&no_env, Path::new("/nonexistent"), args)
}

fn testdata() -> PathBuf {
    PathBuf::from(concat!(env!("CARGO_MANIFEST_DIR"), "/../../testdata"))
}

// Every recorded invocation (testdata/cli: each command's help, and its invalid invocations with
// and without --json) gives the same exit status, standard output
// and standard error, byte for byte.
#[test]
fn test_help_flags_and_exit_statuses_are_the_recorded_ones() {
    let dir = testdata().join("cli");
    let cases = std::fs::read_to_string(dir.join("cases")).unwrap();
    let mut seen = std::collections::BTreeSet::new();
    for (i, line) in cases.lines().enumerate() {
        let id = format!("{:03}", i + 1);
        let args: Vec<&str> = if line == "(none)" { vec![] } else { line.split(' ').collect() };
        if let Some(command) = args.iter().find(|a| !a.starts_with('-')) {
            seen.insert(command.to_string());
        }
        let ran = invoke(&args);
        let want = |ext: &str| std::fs::read_to_string(dir.join(format!("{id}.{ext}"))).unwrap();
        assert_eq!(ran.code.to_string(), want("exit").trim(), "rack {line}: exit status");
        assert_eq!(ran.stdout, want("stdout"), "rack {line}: stdout");
        assert_eq!(ran.stderr, want("stderr"), "rack {line}: stderr");
    }
    // Every command of the command reference is among them.
    for command in [
        "init", "skills", "doctor", "toolchain", "add", "remove", "update", "lock", "deps", "fetch", "check", "build", "test", "verify", "run", "trace", "doc", "path", "lsp", "cache", "proofs", "can", "search", "info", "registry", "setup", "self", "install", "uninstall",
    ] {
        assert!(seen.contains(command), "no recorded invocation of rack {command}");
    }
}

// --version prints this rack's version, the one version.txt gives its commit, and with --json the commit that a release was
// built from too. This rack is built from source, and names none.
#[test]
fn test_version_prints_the_version() {
    let version = std::fs::read_to_string(testdata().join("../version.txt")).unwrap();
    let version = version.trim_end();
    let ran = invoke(&["--version"]);
    assert!(ran.code == 0 && ran.stdout == format!("rack {version}\n") && ran.stderr.is_empty(), "{} {:?} {:?}", ran.code, ran.stdout, ran.stderr);
    let ran = invoke(&["--json", "--version"]);
    assert_eq!(ran.stdout, format!("{{\"type\":\"result\",\"ok\":true,\"result\":{{\"version\":\"{version}\",\"commit\":null}}}}\n"));
}

#[test]
fn test_invalid_invocation_exits_two() {
    for args in [
        &[][..],
        &["--bogus"],
        &["--version", "--help"],
        &["frobnicate"],
        &["toolchain"],
        &["toolchain", "install"],
        &["toolchain", "install", "0.1.0", "0.2.0"],
        &["toolchain", "upgrade", "0.1.0"],
        &["doctor", "now"],
        &["--offline", "toolchain", "install", "0.1.0"],
        &["toolchain", "remove", "0.1.0", "--offline"],
    ] {
        let ran = invoke(args);
        assert!(ran.code == 2 && ran.stdout.is_empty() && ran.stderr.starts_with("error: ") && ran.stderr.contains("\nhint: "), "{args:?}: {} {:?} {:?}", ran.code, ran.stdout, ran.stderr);
    }
    let ran = invoke(&["--json", "--offline", "toolchain", "default", "0.1.0"]);
    assert!(ran.code == 2 && ran.answer().starts_with("{\"type\":\"result\",\"ok\":false,\"error\":{\"code\":\"INVALID_ARGUMENT\""), "{:?}", ran.stdout);
}

#[test]
fn test_help_lists_commands() {
    for (args, want) in [
        ("--help", "can prepare "),
        ("--help", "--no-input"),
        ("registry --help", "registry add-toolchain"),
        ("registry build --help", "rack registry build --repo DIR --index INDEX --name NAME --version V --source CLONE --toolchain ID --out DIR [--shared DIR] [--downloads DIR] [--results DIR]"),
        ("toolchain --help", "toolchain remove   remove"),
        ("doctor --help", "delegated"),
        ("lock --help", "--regenerate"),
        ("cache --help", "prune"),
        ("proofs import --help", "cannot tell whether it is true"),
        ("run --help", "becomes the program"),
        ("can prepare --help", "version.toml"),
        ("can prepare --help", "[--all] [--member NAMES]"),
        ("can prepare --help", "--leave-out processor,crate_features"),
        ("lock --help", "A BUILD.bazel that was edited by hand is not replaced"),
        ("can --help", "can list"),
        ("info --help", "[--version V]"),
    ] {
        let args: Vec<&str> = args.split(' ').collect();
        let ran = invoke(&args);
        assert!(ran.code == 0 && ran.stdout.contains(want), "{args:?}: {} {:?}", ran.code, ran.stdout);
    }
}

// A build with no embedded trust root refuses to reach a registry.
#[test]
fn test_no_trust_root_fails_closed() {
    if REGISTRY_ORIGIN.is_some() || REGISTRY_ID.is_some() || REGISTRY_KEY.is_some() || REGISTRY_REVIEW.is_some() {
        panic!("this test build embeds a trust root; build the tests without RACK_REGISTRY_*");
    }
    let home = Home::new("cli-no-root");
    let h = home.path().to_path_buf();
    let getenv = move |k: &str| (k == "HOME").then(|| OsString::from(&h));
    let stdout = Arc::new(Mutex::new(Vec::<u8>::new()));
    let cancel = Cancel::new();
    let ctx = Context {
        stdout: stdout.clone(),
        stderr: Arc::new(Mutex::new(Vec::<u8>::new())),
        getenv: &getenv,
        environment: &system_manager,
        sandbox: &refused_sandbox,
        cancel: &cancel,
        cwd: Ok(home.path().to_path_buf()),
        program: Err("not run".into()),
        releases: None,
        toolchain: TOOLCHAIN,
        attached: Attached::default(),
        background: &|_| Ok(()),
        browse: &|_| Ok(()),
    };
    let code = run(&ctx, &["--json".into(), "toolchain".into(), "install".into(), "0.1.0".into()]);
    let out = String::from_utf8(stdout.lock().unwrap().clone()).unwrap();
    assert!(code == 4 && out.contains("\"code\":\"SIGNATURE\"") && out.contains("trust root"), "{code} {out}");
}

/// A host with the files rack reads of the machine, AVX2 among its CPU's flags, no delegated
/// cgroup and no sandbox.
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
    h.cgroups = Box::new(|| Err(Error::new(Code::UnsupportedHost, "no delegated cgroup here")));
    h.sandbox = Box::new(|_| Err(Error::new(Code::Internal, "no sandbox here")));
    h
}

/// A user of a fresh home whose rack reaches the fixture origin.
struct Fixture {
    origin: Origin,
    home: Home,
    /// What the rack's trust root says of its registry's review.
    review: rack_schema::ReviewPolicy,
}

impl Fixture {
    fn new(name: &str) -> Fixture {
        Fixture { origin: Origin::new(), home: Home::new(name), review: rack_schema::ReviewPolicy::Required }
    }

    /// Serves a catalog of the synthetic toolchains given, with their states.
    fn serve(&self, toolchains: &[(&str, Status)]) -> Catalog {
        let issued = Time::now().add(-60);
        let mut cat = Catalog { sequence: 1, issued, previous: None, toolchains: vec![], cans: vec![], files: vec![], before: None, before_cans: None };
        for (id, status) in toolchains {
            let syn = SyntheticToolchain::new(id);
            let archive = syn.archive();
            let r = record(&syn.manifest, &archive, *status, issued);
            self.origin.put_toolchain(&r, archive);
            cat.toolchains.push(r);
        }
        cat.serve(&self.origin);
        cat
    }

    /// Where rack keeps what it makes for the project in `dir`.
    fn home_of(&self, dir: &std::path::Path) -> rack_project::Home {
        self.manager(&Progress::default()).unwrap().dirs.homes().of(dir).unwrap()
    }

    fn manager(&self, progress: &Progress) -> rack_failure::Result<Manager> {
        let h = self.home.path().join("home");
        let dirs = Dirs::from_env(|k| (k == "HOME").then(|| OsString::from(&h)))?;
        let (catalog_policy, archive_policy, toolchain_policy, recorded_policy) = self.origin.policies();
        Ok(Manager {
            dirs,
            root: rack_trust::Root { review: self.review, ..root() },
            catalog_policy,
            archive_policy,
            toolchain_policy,
            recorded_policy,
            host: fake_host(&self.home.path().join("host")),
            now: None,
            lock_wait: Duration::from_secs(5),
            told_old: Default::default(),
            progress: progress.clone(),
        })
    }

    /// Runs rack with --json in `cwd`, checks its exit status, and returns its answer.
    /// A rack started from this user's shell.
    fn rack(&self) -> Rack {
        Rack { env: [("HOME", self.home.path().join("home").into())].into(), ..Rack::default() }
    }

    fn cli_in(&self, cwd: &Path, want: i32, args: &[&str]) -> String {
        let env = |_: Getenv, progress: &Progress| self.manager(progress);
        let mut all = vec!["--json"];
        all.extend_from_slice(args);
        let ran = invoke_as(&self.rack(), &env, cwd, &all);
        assert_eq!(ran.code, want, "{args:?}: {} {}", ran.stdout, ran.stderr);
        ran.answer().to_string()
    }

    fn cli(&self, want: i32, args: &[&str]) -> String {
        self.cli_in(self.home.path(), want, args)
    }
}

#[test]
fn test_toolchain_commands_json_and_exit_statuses() {
    let f = Fixture::new("cli-toolchain");
    f.serve(&[("0.1.0", Status::Active), ("0.2.0", Status::Yanked), ("0.3.0", Status::Revoked)]);
    let out = f.cli(0, &["toolchain", "install", "0.1.0"]);
    assert!(out.starts_with("{\"type\":\"result\",\"ok\":true,\"result\":{\"id\":\"0.1.0\",\"sha256\":\"") && out.ends_with("\",\"installed\":true}}"), "install: {out}");
    assert!(f.cli(5, &["toolchain", "install", "0.2.0"]).contains("\"code\":\"YANKED\""));
    assert!(f.cli(4, &["toolchain", "install", "0.3.0"]).contains("\"code\":\"REVOKED\""));
    assert!(f.cli(3, &["toolchain", "install", "9.9.9"]).contains("\"code\":\"TOOLCHAIN_MISSING\""));
    assert_eq!(f.cli(0, &["toolchain", "default", "0.1.0"]), "{\"type\":\"result\",\"ok\":true,\"result\":{\"id\":\"0.1.0\"}}");
    let out = f.cli(2, &["toolchain", "remove", "0.1.0"]);
    assert!(out.contains("\"code\":\"INVALID_ARGUMENT\"") && out.contains("\"toolchain\":\"0.1.0\""), "remove default: {out}");
    let out = f.cli(0, &["--offline", "toolchain", "list"]);
    assert!(out.contains("\"default\":true") && !out.contains("available"), "offline list: {out}");
    assert_eq!(f.cli(0, &["toolchain", "remove", "0.4.0"]), "{\"type\":\"result\",\"ok\":true,\"result\":{\"id\":\"0.4.0\",\"removed\":false}}");
    // The doctor's host checks fail here (no delegated cgroup), so it exits with 3 and names
    // each failed check.
    let out = f.cli(3, &["doctor"]);
    assert!(out.contains("\"code\":\"UNSUPPORTED_HOST\"") && out.contains("\"cgroups\":") && out.contains("\"sandbox\":"), "doctor: {out}");
}

/// Writes the lock of a project with no dependency, as rack lock does from the fixture's catalog.
fn lock_by_hand(f: &Fixture, dir: &Path) {
    let cancel = Cancel::new();
    let manager = f.manager(&Progress::default()).unwrap();
    let cat = manager.catalog(&cancel, false).unwrap();
    let inst = manager.use_toolchain(&Cancel::new(), "0.1.0").unwrap();
    let m = rack_project::read_manifest(dir).unwrap();
    let generated = |file: &str| rack_project::sha256(&std::fs::read(dir.join(file)).unwrap());
    let l = rack_schema::Lock {
        members: vec![rack_schema::LockedMember {
            folder: ".".into(),
            name: m.name.clone(),
            manifest_sha256: rack_project::manifest_sha256(&m).unwrap(),
            generated_module_sha256: generated(rack_project::MODULE_FILE),
            generated_build_sha256: generated(rack_project::BUILD_FILE),
        }],
        registry_id: cat.parsed.registry_id.clone(),
        catalog_sequence: cat.parsed.sequence,
        catalog_payload_sha256: rack_trust::payload_hash(&cat.payload),
        toolchain_id: m.toolchain.clone(),
        toolchain_archive_sha256: cat.parsed.toolchains[0].archive.sha256.clone(),
        bazel_version: inst.manifest.bazel_version.clone(),
        cans: vec![],
        upstream_inputs_sha256: rack_toolchain::upstream_inputs_sha256(&inst.dir, &inst.manifest).unwrap(),
    };
    std::fs::write(dir.join(rack_project::LOCK_FILE), rack_project::encode_lock(&l).unwrap()).unwrap();
    inst.release().unwrap();
}

// rack doc says where its pages are, shows them when asked to, and says so when no browser can.
#[test]
fn test_doc_command() {
    let f = Fixture::new("cli-doc");
    f.serve(&[("0.1.0", Status::Active)]);
    f.cli(0, &["toolchain", "install", "0.1.0"]);
    f.cli(0, &["init", "mine", "--kind", "lib", "--toolchain", "0.1.0"]);
    let dir = f.home.path().join("mine");
    assert!(f.cli_in(&dir, 5, &["doc"]).contains("\"code\":\"STALE_LOCK\""), "no lock");
    lock_by_hand(&f, &dir);
    let pages = f.home_of(&dir).at("doc");
    let index = pages.join("index.html");
    let version = rack_project::read_manifest(&dir).unwrap().version;
    let want = format!("{{\"type\":\"result\",\"ok\":true,\"result\":{{\"path\":\"{}\",\"crates\":[{{\"name\":\"mine\",\"version\":\"{version}\",\"own\":true,\"tests\":false,\"path\":\"{}\"}}]}}}}", index.display(), pages.join("crates/mine/docs.html").display());
    assert_eq!(f.cli_in(&dir, 0, &["doc"]), want);

    let env = |_: Getenv, progress: &Progress| f.manager(progress);
    let mut rack = Rack::default();
    assert_eq!(invoke_as(&rack, &env, &dir, &["doc"]).code, 0);
    assert_eq!(rack.browsed.take(), None);
    let ran = invoke_as(&rack, &env, &dir, &["doc", "--open"]);
    assert_eq!((ran.code, rack.browsed.take()), (0, Some(index.clone())), "{}", ran.stderr);
    rack.no_browser = true;
    let ran = invoke_as(&rack, &env, &dir, &["doc", "--open"]);
    assert!(ran.code == 7 && ran.stderr.contains(&format!("open {} in one", index.display())), "{} {}", ran.code, ran.stderr);
    rack.snap = Some("firefox");
    let ran = invoke_as(&rack, &env, &dir, &["doc", "--open"]);
    assert!(ran.code == 7 && ran.stderr.contains("the snap firefox, may not read") && ran.stderr.contains("rack doc --open --out ~/NAME-pages"), "{} {}", ran.code, ran.stderr);
    // Where they are written is read against the folder that rack runs in.
    let out = f.home.path().join("pages/index.html");
    assert!(f.cli_in(&dir, 0, &["doc", "--out", "../pages"]).contains(&format!("\"path\":\"{}\"", out.display())) && out.is_file());
}

// The toolchain that this rack ships with has its skills: what they say is compared with what it was made from when it changes,
// as skills/README.md says.
#[test]
fn test_the_shipped_toolchain_has_skills() {
    rack_project::Skills::of(TOOLCHAIN.id).unwrap();
}

// rack skills in a new and an old project and in a workspace, and what the other commands say of them.
#[test]
fn test_skills_command() {
    let f = Fixture::new("cli-skills");
    f.serve(&[("0.3.58", Status::Active), ("0.1.0", Status::Active)]);
    for id in ["0.3.58", "0.1.0"] {
        f.cli(0, &["toolchain", "install", id]);
    }
    let answer = |cwd: &Path, code: i32, args: &[&str]| serde_json::from_str::<serde_json::Value>(&f.cli_in(cwd, code, args)).unwrap();
    let listed = |v: &serde_json::Value| -> Vec<PathBuf> { v.as_array().unwrap().iter().map(|p| p.as_str().unwrap().into()).collect() };
    let home = f.home.path();

    let old = home.join("old");
    f.cli(0, &["init", "old", "--kind", "bin", "--toolchain", "0.3.58"]);
    assert!(!old.join(".agents").exists());
    // It needs no registry, so a rack that knows none writes them too.
    let bare = invoke_as(&f.rack(), &no_env, &old, &["--json", "skills"]);
    assert_eq!(bare.code, 0, "{}", bare.stdout);
    for made in [".agents", ".claude"] {
        std::fs::remove_dir_all(old.join(made)).unwrap();
    }
    let r = answer(&old, 0, &["skills"]);
    let written = listed(&r["result"]["written"]);
    assert!(r["result"]["toolchain"] == "0.3.58" && written.contains(&old.join(".agents/skills/rattle/SKILL.md")) && written.contains(&old.join(".claude/skills/rattle")), "{r}");
    assert!(written.iter().all(|p| p.exists()), "{r}");
    let r = answer(&old, 0, &["skills"]);
    assert!(listed(&r["result"]["written"]).is_empty() && listed(&r["result"]["unchanged"]).len() == written.len() - 1, "{r}");

    let r = answer(home, 0, &["init", "new", "--kind", "lib", "--toolchain", "0.3.58", "--skills"]);
    let moved: Vec<PathBuf> = written.iter().map(|p| home.join("new").join(p.strip_prefix(&old).unwrap())).collect();
    let mut made = listed(&r["result"]["skills"]);
    made.sort();
    assert_eq!(made, moved, "{r}");

    // Another toolchain, which the skills are not for, and one that has none.
    assert_eq!(answer(&old, 0, &["toolchain", "use", "0.3.58"])["result"]["skillsStale"], false);
    assert_eq!(answer(&old, 0, &["toolchain", "use", "0.1.0"])["result"]["skillsStale"], true);
    assert!(answer(&old, 2, &["skills"])["error"]["message"].as_str().unwrap().contains("no skills for toolchain 0.1.0"));
    let e = answer(home, 2, &["init", "none", "--kind", "lib", "--toolchain", "0.1.0", "--skills"]);
    assert!(e["error"]["message"].as_str().unwrap().contains("no skills for toolchain 0.1.0") && !home.join("none").exists(), "{e}");

    // A changed file stays, and a person is told what to do about it.
    let new = home.join("new");
    std::fs::write(new.join(".agents/skills/rack/SKILL.md"), "mine").unwrap();
    let env = |_: Getenv, progress: &Progress| f.manager(progress);
    let ran = invoke_as(&f.rack(), &env, &new, &["skills"]);
    assert!(ran.code == 2 && ran.stderr.contains(".agents/skills/rack/SKILL.md is not as rack wrote it") && ran.stderr.contains("to keep your text") && ran.stderr.contains("to have rack's"), "{}", ran.stderr);
    assert_eq!(std::fs::read_to_string(new.join(".agents/skills/rack/SKILL.md")).unwrap(), "mine");

    // From a member's folder they go to the workspace's top.
    let top = home.join("workspace");
    std::fs::create_dir(&top).unwrap();
    std::fs::write(top.join("rack-workspace.toml"), "schema = 1\nmembers = []\n").unwrap();
    f.cli_in(&top, 0, &["init", "one", "--kind", "lib", "--toolchain", "0.3.58"]);
    let r = answer(&top.join("one"), 0, &["skills"]);
    assert!(listed(&r["result"]["written"]).contains(&top.join(".agents/skills/rack/SKILL.md")) && !top.join("one/.agents").exists(), "{r}");
    // No project, and nothing made there.
    let bare = home.join("bare");
    std::fs::create_dir(&bare).unwrap();
    f.cli_in(&bare, 2, &["skills"]);
    assert_eq!(std::fs::read_dir(&bare).unwrap().count(), 0);
}

// T03: rack init's JSON results and exit statuses.
#[test]
fn test_init_command() {
    let f = Fixture::new("cli-init");
    f.serve(&[("0.1.0", Status::Active), ("0.2.0", Status::Active)]);
    let cwd = f.home.path().join("work");
    std::fs::create_dir_all(&cwd).unwrap();
    assert!(f.cli_in(&cwd, 3, &["init", "demo", "--kind", "bin"]).contains("\"code\":\"TOOLCHAIN_MISSING\""), "no toolchain");
    f.cli(0, &["toolchain", "install", "0.1.0"]);
    f.cli(0, &["toolchain", "install", "0.2.0"]);
    assert!(f.cli_in(&cwd, 3, &["init", "demo", "--kind", "bin"]).contains("\"code\":\"TOOLCHAIN_MISSING\""), "no default toolchain");
    f.cli(0, &["toolchain", "default", "0.1.0"]);
    let out = f.cli_in(&cwd, 0, &["init", "demo", "--kind", "bin"]);
    assert_eq!(out, format!("{{\"type\":\"result\",\"ok\":true,\"result\":{{\"path\":\"{}\",\"name\":\"demo\",\"toolchain\":\"0.1.0\"}}}}", cwd.join("demo").display()));
    let out = f.cli_in(&cwd, 0, &["init", "example", "--kind=lib", "--toolchain", "0.2.0"]);
    assert!(out.contains("\"toolchain\":\"0.2.0\""), "init --toolchain: {out}");
    let data = std::fs::read_to_string(cwd.join("example/rack.toml")).unwrap();
    assert!(data.contains("kind = \"lib\"\n") && data.contains("toolchain = \"0.2.0\"\n"), "rack.toml {data}");
    for (code, err, args) in [
        (2, "INVALID_ARGUMENT", &["init", "demo", "--kind", "bin"][..]),
        (2, "INVALID_ARGUMENT", &["init", "Demo", "--kind", "bin"]),
        (2, "INVALID_ARGUMENT", &["init", "rattle", "--kind", "lib"]),
        (2, "INVALID_ARGUMENT", &["init", "my-app", "--kind", "bin"]),
        (2, "INVALID_ARGUMENT", &["init", "other", "--kind", "tool"]),
        (2, "INVALID_ARGUMENT", &["init", "other"]),
        (2, "INVALID_ARGUMENT", &["init", "other", "--kind"]),
        (2, "INVALID_ARGUMENT", &["init", "other", "--kind", "bin", "--kind", "lib"]),
        (2, "INVALID_ARGUMENT", &["init", "other", "--kind", "bin", "--force"]),
        (2, "INVALID_ARGUMENT", &["init", "a", "b", "--kind", "bin"]),
        (2, "INVALID_ARGUMENT", &["--offline", "init", "other", "--kind", "bin"]),
        (2, "INVALID_ARGUMENT", &["init", "other", "--kind", "bin", "--", "x"]),
        (2, "INVALID_ARGUMENT", &["init", "other", "--kind", "bin", "--toolchain", "latest"]),
        (3, "TOOLCHAIN_MISSING", &["init", "other", "--kind", "bin", "--toolchain", "9.9.9"]),
    ] {
        let out = f.cli_in(&cwd, code, args);
        assert!(out.contains(&format!("\"code\":\"{err}\"")), "{args:?}: {out}");
    }
    // A name the installed toolchain takes, or rack does, is refused with whose it is.
    for (name, why) in [("zlib", "is a Bazel module bundled in toolchain 0.1.0"), ("json", "is a crate of the Rattle library in toolchain 0.1.0"), ("arena", "is a crate of Rattle's library"), ("catalog", "rack and its registries")] {
        let out = f.cli_in(&cwd, 2, &["init", name, "--kind", "lib"]);
        assert!(out.contains(why) && !cwd.join(name).exists(), "{name}: {out}");
    }
    assert!(!cwd.join("other").exists(), "a refused init made a project");
}

// The project commands' invalid invocations exit with 2 before touching anything.
#[test]
fn test_project_commands_reject_invalid_invocations() {
    for args in [
        &["add"][..],
        &["remove"],
        &["update"],
        &["deps", "extra"],
        &["--offline", "add", "a@1.0.0"],
        &["--offline", "lock"],
        &["--offline", "fetch"],
        &["--offline", "update", "a@1.0.0"],
        &["lock", "--force"],
        &["lock", "--regenerate", "--regenerate"],
        &["build", "--", "x"],
        &["test", "now", "then"],
        &["--json", "run"],
        &["trace", "x"],
        &["trace", "--rows", "0"],
        &["trace", "--rows", "many"],
        &["--json", "lsp"],
        &["cache"],
        &["cache", "clean"],
        &["--offline", "cache", "prune"],
        &["proofs"],
        &["proofs", "list"],
        &["proofs", "export"],
        &["proofs", "export", "x", "--out", "y"],
        &["proofs", "import"],
        &["proofs", "import", "x", "--out", "y"],
        &["proofs", "import", "x", "--sha256", "abc"],
        &["proofs", "remove"],
        &["proofs", "remove", "--imported", "--all"],
        &["--offline", "proofs", "remove", "--all"],
        &["toolchain", "use"],
        &["--offline", "toolchain", "use", "0.1.0"],
        &["can"],
        &["can", "publish", "--out", "x"],
        &["can", "prepare"],
        &["can", "prepare", "--out"],
        &["can", "prepare", "extra", "--out", "x"],
        &["--offline", "can", "prepare", "--out", "x"],
        &["can", "list", "extra"],
        &["can", "list", "--out", "x"],
        &["--offline", "can", "list"],
    ] {
        let mut all = vec!["--json"];
        all.extend_from_slice(args);
        let ran = invoke(&all);
        assert!(ran.code == 2 && ran.answer().starts_with("{\"type\":\"result\",\"ok\":false,\"error\":{\"code\":\"INVALID_ARGUMENT\""), "{args:?}: {} {:?} {:?}", ran.code, ran.stdout, ran.stderr);
    }
}

// info's --version is its own, not rack's, and info refuses any other flag before it reaches the
// catalog.
#[test]
fn test_info_flags() {
    for args in [
        &["info", "hexbite", "--other", "x"][..],
        &["info", "hexbite", "--version"],
        &["info", "hexbite", "--version", "1.0.0", "--version", "1.0.1"],
        &["info"],
        &["info", "hexbite", "--", "x"],
        &["search", "a", "b"],
    ] {
        let mut all = vec!["--json"];
        all.extend_from_slice(args);
        let ran = invoke(&all);
        assert!(ran.code == 2 && ran.stdout.contains("\"code\":\"INVALID_ARGUMENT\""), "{args:?}: {:?}", ran.stdout);
    }
}

fn git(dir: &Path, args: &[&str]) {
    let out = std::process::Command::new("git")
        .arg("-C")
        .arg(dir)
        .args(["-c", "user.name=rack test", "-c", "user.email=test@rattlerack.test", "-c", "commit.gpgsign=false"])
        .args(args)
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .output()
        .unwrap();
    assert!(out.status.success(), "git {args:?}: {}", String::from_utf8_lossy(&out.stderr));
}

// The maintainer's commands take a registry from nothing to a published, yanked can, in the
// order a real registry starts: the toolchain is added and published in snapshot 1, installed from that
// signed catalog, a library is reviewed, published and catalogued in snapshot 2, and yanked in
// snapshot 3; a consumer then finds it with search and info, online and offline.
#[test]
fn test_registry_commands_from_nothing_to_yank() {
    registry_from_nothing_to_yank(ReviewPolicy::Required);
}

// The same commands take a registry whose review is optional and whose can no second person
// reviewed: info says that it is not reviewed.
#[test]
fn test_registry_commands_with_optional_review() {
    registry_from_nothing_to_yank(ReviewPolicy::Optional);
}

// A rack built for a registry that asks for the review neither makes nor works on one whose
// registry.json says that it is optional.
#[test]
fn test_a_rack_that_asks_for_the_review_refuses_an_optional_one() {
    let mut f = Fixture::new("cli-registry-review");
    let repo = f.home.path().join("registries/prod");
    let repo_s = repo.to_string_lossy().into_owned();
    let public = rack_schema::base64::encode(&rack_registrytest::key().verifying_key().to_bytes());
    let init = |review: &'static str| {
        ["registry", "init", "--repo", &repo_s, "--registry-id", rack_registrytest::REGISTRY_ID, "--origin", ORIGIN, "--release-registry", rack_registrytest::RELEASES, "--public-key", &public, "--review", review].map(str::to_string)
    };
    let run = |f: &Fixture, want: i32, args: &[String]| f.cli(want, &args.iter().map(String::as_str).collect::<Vec<_>>());
    assert!(run(&f, 8, &init("optional")).contains("\"rule\":\"review\"") && !repo.exists(), "init");
    run(&f, 2, &init("some"));
    f.review = ReviewPolicy::Optional;
    run(&f, 0, &init("optional"));
    f.review = ReviewPolicy::Required;
    let out = f.home.path().join("out").to_string_lossy().into_owned();
    for args in [
        &["registry", "snapshot", "--repo", &repo_s, "--sequence", "1", "--out", &out][..],
        &["registry", "validate", "--repo", &repo_s, "--index", &repo_s, "--name", "hexbite", "--version", "1.0.0", "--source", &repo_s],
        &["registry", "publish", "--repo", &repo_s, "--index", &repo_s, "--source", &repo_s, "--build", &out, "--review", &out],
        &["registry", "update", "--repo", &repo_s, "--index", &repo_s],
    ] {
        assert!(f.cli(8, args).contains("\"rule\":\"review\""), "{args:?}");
    }
}

fn registry_from_nothing_to_yank(review: ReviewPolicy) {
    use std::os::unix::fs::PermissionsExt;
    let mut f = Fixture::new(&format!("cli-registry-{}", review.as_str()));
    f.review = review;
    let repo = f.home.path().join("registry");
    let key = rack_registrytest::key();
    let key_file = f.home.path().join("signing.key");
    std::fs::write(&key_file, key.to_bytes()).unwrap();
    std::fs::set_permissions(&key_file, std::fs::Permissions::from_mode(0o600)).unwrap();
    let public = rack_schema::base64::encode(&key.verifying_key().to_bytes());
    let repo_s = repo.to_string_lossy().into_owned();
    f.cli(0, &["registry", "init", "--repo", &repo_s, "--registry-id", rack_registrytest::REGISTRY_ID, "--origin", ORIGIN, "--release-registry", rack_registrytest::RELEASES, "--public-key", &public, "--review", review.as_str()]);

    // The toolchain release, uploaded and added.
    let syn = SyntheticToolchain::new("0.1.0");
    let archive = syn.archive();
    let rec = record(&syn.manifest, &archive, Status::Active, Time::now().add(-3600));
    let record_file = f.home.path().join("toolchain.json");
    std::fs::write(&record_file, rack_schema::canonical(&rec.value()).unwrap()).unwrap();
    let record_s = record_file.to_string_lossy().into_owned();
    assert!(f.cli(8, &["registry", "add-toolchain", "--repo", &repo_s, "--record", &record_s]).contains("\"rule\":\"upload\""), "a toolchain that is not uploaded");
    f.origin.put(&rec.archive.url, archive);
    f.cli(0, &["registry", "add-toolchain", "--repo", &repo_s, "--record", &record_s]);
    let on_github = rack_registrytest::platform_record(&syn.manifest, &syn.archive(), rack_schema::LINUX_X86_64, Time::now().add(-3600));
    f.origin.put(&on_github.archive.url, syn.archive());
    std::fs::write(&record_file, rack_schema::canonical(&on_github.value()).unwrap()).unwrap();
    assert!(f.cli(0, &["registry", "add-platform", "--repo", &repo_s, "--record", &record_s]).contains("\"change\":\"add-platform-file\""));

    // deploy signs the next snapshot and the lists beside it, and serves the snapshot as the origin's latest.
    let [snapshots, lists, cans_lists] = [rack_publish::SNAPSHOTS_DIR, rack_publish::PLATFORMS_DIR, rack_publish::CAN_LISTS_DIR].map(|of| repo.join(rack_publish::STATE_DIR).join(of));
    let mut sequence = 0;
    let mut deploy = || {
        sequence += 1;
        let out = f.home.path().join(format!("snapshot-{sequence}"));
        let seq = sequence.to_string();
        f.cli(0, &["registry", "snapshot", "--repo", &repo_s, "--sequence", &seq, "--out", &out.to_string_lossy()]);
        let signed = snapshots.join(format!("{seq}.json")).to_string_lossy().into_owned();
        let payload = out.join(rack_publish::PAYLOAD_FILE).to_string_lossy().into_owned();
        let previous = snapshots.join(format!("{}.json", sequence - 1)).to_string_lossy().into_owned();
        let mut args = vec!["registry", "sign", "--payload", &payload, "--key", key_file.to_str().unwrap(), "--out", &signed];
        if sequence > 1 {
            args.extend(["--previous", &previous]);
        }
        f.cli(0, &args);
        let of = |n: i64| lists.join(format!("{n}.json")).to_string_lossy().into_owned();
        let (list, list_signed, before) = (out.join(rack_publish::PLATFORMS_FILE).to_string_lossy().into_owned(), of(sequence), of(sequence - 1));
        let mut args = vec!["registry", "sign", "--payload", &list, "--catalog", &signed, "--key", key_file.to_str().unwrap(), "--out", &list_signed];
        if sequence > 1 {
            assert!(f.cli(2, &args).contains("give the signed one it follows"));
            args.extend(["--previous", &before]);
        }
        f.cli(0, &args);
        let of = |n: i64| cans_lists.join(format!("{n}.json")).to_string_lossy().into_owned();
        let (cans, cans_signed, before) = (out.join(rack_publish::CANS_FILE).to_string_lossy().into_owned(), of(sequence), of(sequence - 1));
        let mut args = vec!["registry", "sign", "--payload", &cans, "--catalog", &signed, "--platforms", &list_signed, "--key", key_file.to_str().unwrap(), "--out", &cans_signed];
        if sequence > 1 {
            assert!(f.cli(2, &args).contains("give the signed one it follows"));
            args.extend(["--previous", &before]);
        }
        f.cli(0, &args);
        rack_registrytest::serve_envelopes(&f.origin, sequence, std::fs::read(&signed).unwrap(), std::fs::read(&list_signed).unwrap(), std::fs::read(&cans_signed).unwrap());
    };
    deploy();
    f.cli(0, &["toolchain", "install", "0.1.0"]);

    // A library, in a repository of its own, that its owner lists in the index.
    let lib = rack_registrytest::Library { build_deps: Default::default(), more: Default::default(), given: vec![], large: false,
        name: "hexbite".into(),
        version: "1.0.0".into(),
        deps: Default::default(),
        test_deps: Default::default(),
        const_eval: false,
        links: None,
        source: "#[total]\npub fn id(value: u8) -> u8 { value }\n\n#[test]\nfn is_itself() {\n    assert!(id(7) == 7);\n}\n".into(),
        toolchains: vec!["0.1.0".into()],
        state: Status::Active,
        reason: String::new(),
        program: false,
    };
    let tree = rack_publish::Tree::new(lib.files().unwrap().into_iter().map(|(path, e)| rack_publish::File { path, data: e.body }).collect());
    let clone = f.home.path().join("hexbite");
    for file in &tree.files {
        let to = clone.join(&file.path);
        std::fs::create_dir_all(to.parent().unwrap()).unwrap();
        std::fs::write(to, &file.data).unwrap();
    }
    git(&clone, &["init", "-q", "-b", "main"]);
    git(&clone, &["remote", "add", "origin", "https://github.com/alice/hexbite"]);
    git(&clone, &["add", "-A"]);
    git(&clone, &["commit", "-q", "-m", "hexbite 1.0.0"]);
    let source = rack_publish::source_of(&clone, &rack_publish::compare_with_commit(&clone, &tree).unwrap()).unwrap().unwrap();
    let prepared = rack_publish::prepare(&tree, &syn.manifest, Some(&source), &f.home.path().join("prepared")).unwrap();
    let index = f.home.path().join("index");
    std::fs::create_dir_all(index.join(rack_publish::CANS_DIR)).unwrap();
    let entry_file = index.join(rack_publish::CANS_DIR).join("hexbite.toml");
    let entry = format!("schema = 1\nowner = \"alice\"\nowner-id = 11\n\n{}", prepared.version.unwrap().1);
    std::fs::write(&entry_file, &entry).unwrap();
    let (index_s, clone_s) = (index.to_string_lossy().into_owned(), clone.to_string_lossy().into_owned());
    let registry = |f: &Fixture, want: i32, sub: &str, rest: &[&str]| f.cli(want, &[&["registry", sub, "--repo", &repo_s, "--index", &index_s], rest].concat());
    let version = ["--name", "hexbite", "--version", "1.0.0", "--source", &clone_s];
    assert!(registry(&f, 0, "plan", &[]).contains("\"step\":\"publish\""), "plan");
    assert!(registry(&f, 0, "validate", &version).contains("\"change\":\"publish\""), "validate");

    // rack registry build reviews the version again, for the toolchain it names, then runs the check
    // in the sandbox, which this test's host refuses: the output folder is left with nothing in it.
    let b = f.home.path().join("b").to_string_lossy().into_owned();
    assert!(registry(&f, 8, "build", &[&version[..], &["--toolchain", "0.9.0", "--out", &b]].concat()).contains("\"rule\":\"toolchain\""));
    let refused = f.home.path().join("refused");
    let refused_s = refused.to_string_lossy().into_owned();
    assert!(registry(&f, 3, "build", &[&version[..], &["--toolchain", "0.1.0", "--out", &refused_s]].concat()).contains("\"code\":\"UNSUPPORTED_HOST\""));
    assert_eq!(std::fs::read_dir(&refused).unwrap().count(), 0, "a build that never ran left files behind");
    registry(&f, 2, "build", &[&version[..], &["--out", &refused_s]].concat());

    // The checked build's output, as rack registry build writes it, uploaded.
    let m = f.manager(&Progress::default()).unwrap();
    let state = rack_publish::State::open(&repo).unwrap();
    let inst = m.use_toolchain(&Cancel::new(), "0.1.0").unwrap();
    let manifest = inst.manifest.clone();
    let toolchains = move |id: &str| if id == manifest.id { Ok((manifest.clone(), Default::default())) } else { Err(Error::new(Code::ToolchainMissing, id.to_string())) };
    let c = rack_publish::review(&state, rack_publish::Listed { index: &rack_publish::Index::read(&index).unwrap(), name: "hexbite", version: "1.0.0", clone: &clone }, "", &toolchains, &rack_publish::Uploads { policy: m.archive_policy.clone(), scratch: f.home.path().to_path_buf(), cancel: &Cancel::new() }, Time::now()).unwrap();
    let report = rack_schema::ProofReport {
        name: "hexbite".into(),
        version: "1.0.0".into(),
        archive_sha256: c.record.archive.sha256.clone(),
        source_repo: c.record.source_repo.clone(),
        source_commit: c.record.source_commit.clone(),
        source_path: c.record.source_path.clone(),
        toolchain: rack_schema::ProofReportToolchain {
            id: "0.1.0".into(),
            archive_sha256: rec.archive.sha256.clone(),
            compiler_sha256: syn.manifest.compiler_sha256.clone(),
            proof_report_sha256: syn.manifest.proof_report_sha256.clone(),
        },
        graph: vec![],
        build: rack_schema::ProofReportStep { targets: vec!["//:hexbite".into()], exit_code: 0, events_sha256: rack_project::sha256(b"b") },
        test: Some(rack_schema::ProofReportStep { targets: vec!["//:hexbite_test".into()], exit_code: 0, events_sha256: rack_project::sha256(b"t") }),
        tests: [("//:hexbite_test".to_string(), "PASSED".to_string())].into(),
        assumptions: rack_schema::PROOF_TRUST_STATEMENT.into(),
        checked_at: Time::now(),
        results: None,
    };
    let report = rack_schema::canonical(&report.value()).unwrap();
    let build = f.home.path().join("build");
    std::fs::create_dir_all(&build).unwrap();
    let built = rack_publish::write_built(&state, &c, &report, &build).unwrap();
    inst.release().unwrap();
    f.origin.put(&built.archive.url, c.archive.clone());
    f.origin.put(&built.proof_report_url_by_toolchain["0.1.0"], report);
    let given = rack_schema::Review {
        name: "hexbite".into(),
        version: "1.0.0".into(),
        submitter: "alice".into(),
        index_commit: "3333333333333333333333333333333333333333".into(),
        reviewer: (review == ReviewPolicy::Required).then(|| "reviewer".into()),
        recipe: None,
    };
    let review_file = f.home.path().join("review.json");
    std::fs::write(&review_file, rack_schema::canonical(&given.value()).unwrap()).unwrap();
    registry(&f, 0, "publish", &["--source", &clone_s, "--build", &build.to_string_lossy(), "--review", &review_file.to_string_lossy()]);
    assert!(registry(&f, 0, "plan", &[]).contains("\"steps\":[]"), "a published version is still to do");
    deploy();

    // A consumer finds it.
    let out = f.cli(0, &["search", "HEX"]);
    assert!(out.contains("\"name\":\"hexbite\"") && out.contains("\"latest\":\"1.0.0\""), "search: {out}");
    let out = f.cli(0, &["info", "hexbite", "--version", "1.0.0"]);
    assert!(out.contains("\"owner\":\"alice\"") && out.contains("\"sourceRepo\":\"https://github.com/alice/hexbite\"") && out.contains(&built.archive.sha256), "info: {out}");
    assert!(out.contains(&format!("\"reviewed\":{}", review == ReviewPolicy::Required)), "info: {out}");

    assert!(out.contains("\"license\":\"Apache-2.0\",\"licenseAsks\":[],\"licenseUnknown\":[]"), "info: {out}");
    assert!(out.contains("\"docs\":\"https://rattlerack.com/cans/hexbite/1.0.0/docs\""), "info: {out}");
    // Without a version it names the address that stays the same through every version.
    assert!(f.cli(0, &["info", "hexbite"]).contains("\"docs\":\"https://rattlerack.com/cans/hexbite/docs\""));

    // Yanked, it leaves search but keeps its record.
    std::fs::write(&entry_file, format!("{entry}yanked = \"a bug in decode\"\n")).unwrap();
    assert!(registry(&f, 0, "update", &[]).contains("\"change\":\"set-release\""), "update");
    assert!(registry(&f, 0, "update", &[]).contains("\"events\":[]"), "a second update recorded something");
    deploy();
    assert!(!f.cli(0, &["search"]).contains("hexbite"), "a yanked can is listed");
    assert!(f.cli(5, &["info", "hexbite"]).contains("\"code\":\"RESOLUTION\""));
    assert!(f.cli(0, &["--offline", "info", "hexbite", "--version", "1.0.0"]).contains("\"state\":\"yanked\""));
    let env = |_: Getenv, progress: &Progress| f.manager(progress);
    let ran = invoke_in(&env, f.home.path(), &["--offline", "info", "hexbite", "--version", "1.0.0"]);
    assert!(ran.stdout.contains("\n  docs:         https://rattlerack.com/cans/hexbite/1.0.0/docs\n"), "{}", ran.stdout);
    assert_eq!(ran.stdout.contains("review:       not reviewed"), review == ReviewPolicy::Optional, "{}", ran.stdout);
    assert!(ran.code == 0 && ran.stdout.contains("a bug in decode") && ran.stderr.contains("cannot learn of later yanks or revocations"), "{} {:?} {:?}", ran.code, ran.stdout, ran.stderr);

    // Revocation is final.
    std::fs::write(&entry_file, format!("{entry}revoked = \"malicious\"\n")).unwrap();
    registry(&f, 0, "update", &[]);
    std::fs::write(&entry_file, &entry).unwrap();
    assert!(registry(&f, 8, "update", &[]).contains("\"rule\":\"index\""), "a revocation taken back");
    // Nothing in the registry commands takes --offline, and a snapshot out of sequence is refused.
    f.cli(2, &["--offline", "registry", "plan", "--repo", &repo_s, "--index", &index_s]);
    f.cli(2, &["registry", "snapshot", "--repo", &repo_s, "--sequence", "9", "--out", &f.home.path().join("x").to_string_lossy()]);
    f.cli(2, &["registry", "validate", "--repo", &repo_s, "--name", "hexbite"]);
    f.cli(2, &["registry", "yank", "--repo", &repo_s, "--name", "hexbite", "--version", "1.0.0", "--reason", "x"]);
}

/// A released rack of the fixture release line, run by the fixture's user.
fn released(f: &Fixture) -> Rack {
    let inputs = rack_registrytest::ReleaseLine::new().build_inputs();
    let baked = rack_release::bake(&|name| inputs.get(name).cloned().unwrap_or_default()).unwrap().unwrap();
    let mut source = ReleaseSource::new(rack_release::parse_baked(&baked)).unwrap();
    source.documents.transport = Some(f.origin.server.transport());
    source.archives.transport = Some(f.origin.server.transport());
    let program = f.home.path().join("download/rack");
    std::fs::create_dir_all(program.parent().unwrap()).unwrap();
    std::fs::write(&program, "this rack").unwrap();
    Rack { releases: Some(source), env: [("HOME", f.home.path().join("home").into())].into(), program, ..Rack::default() }
}

/// Runs rack as the fixture's user.
fn run_as(f: &Fixture, rack: &Rack, args: &[&str]) -> Ran {
    invoke_as(rack, &|_, progress| f.manager(progress), f.home.path(), args)
}

// Once a day, after a command, a released rack starts a check in the background: not in CI, not
// when it is turned off, not offline, and not a rack built from source.
#[test]
fn test_a_command_starts_the_daily_check_only_where_it_may() {
    let f = Fixture::new("cli-check");
    f.serve(&[("0.1.0", Status::Active)]);
    let state = f.home.path().join("home/.cache/rattlerack/self-update.json");
    let list = ["toolchain", "list"];
    for (why, variable, value) in [("CI", "CI", "true"), ("GitHub's CI", "GITHUB_ACTIONS", "true"), ("turned off", "RACK_SELF_UPDATE_CHECK", "off")] {
        let mut rack = released(&f);
        rack.env.insert(variable, value.into());
        assert_eq!(run_as(&f, &rack, &list).code, 0);
        assert!(rack.started.get() == 0 && !state.exists(), "{why}: a check started");
    }
    let source = Rack { releases: None, ..released(&f) };
    assert_eq!(run_as(&f, &source, &list).code, 0);
    let rack = released(&f);
    for args in [&["--offline", "toolchain", "list"][..], &["run"], &["self", "check", "--bogus"], &["--version"], &["toolchain", "--help"]] {
        run_as(&f, &rack, args);
    }
    assert!(source.started.get() == 0 && rack.started.get() == 0 && !state.exists(), "a check started where none may");

    let mut bad = released(&f);
    bad.env.insert("RACK_SELF_UPDATE_CHECK", "never".into());
    let ran = run_as(&f, &bad, &list);
    assert!(ran.code == 2 && ran.stderr.contains("RACK_SELF_UPDATE_CHECK is \"never\": it is on or off"), "{} {}", ran.code, ran.stderr);

    // "CI=false" is no CI.
    let mut rack = rack;
    rack.env.insert("CI", "false".into());
    for _ in 0..3 {
        assert_eq!(run_as(&f, &rack, &list).code, 0);
    }
    assert_eq!(rack.started.get(), 1, "three commands of one day");
}

// What a check recorded, a later command in a terminal tells once, naming rack self update; its
// result on stdout is untouched, and a script is told nothing.
#[test]
fn test_a_later_command_tells_a_newer_release_once() {
    let f = Fixture::new("cli-note");
    f.serve(&[("0.1.0", Status::Active)]);
    rack_registrytest::ReleaseLine::new().publish(&f.origin, "999.0.0", rack_registrytest::stand_in("999.0.0"));
    let mut rack = released(&f);
    let note = format!("hint: rack 999.0.0 is available (this is {VERSION}): run `rack self update` to update\n");
    let list = ["toolchain", "list"];
    rack.terminal = true;
    assert!(!run_as(&f, &rack, &list).stderr.contains("available"), "nothing was found yet");
    let checked = run_as(&f, &rack, &["self", "check", "--background"]);
    assert!(checked.code == 0 && checked.stdout.contains("rack 999.0.0 is available"), "{} {}", checked.stdout, checked.stderr);
    // It is what was asked for: one who wants to hear of errors only still has it.
    assert!(run_as(&f, &rack, &["-q", "self", "check"]).stdout.contains("rack 999.0.0 is available"));

    rack.terminal = false;
    assert!(!run_as(&f, &rack, &list).stderr.contains("available"), "a script was told");
    rack.terminal = true;
    rack.env.insert("CI", "true".into());
    assert!(!run_as(&f, &rack, &list).stderr.contains("available"), "told in CI");
    rack.env.remove("CI");
    assert_eq!(run_as(&f, &rack, &["--json", "toolchain", "list"]).stderr, "", "told a program");
    assert!(!run_as(&f, &rack, &["-q", "toolchain", "list"]).stderr.contains("available"), "told one who asked for errors only");
    let told = run_as(&f, &rack, &list);
    assert!(told.stderr.ends_with(&note), "{:?}", told.stderr);
    assert!(!told.stdout.contains("999"), "{:?}", told.stdout);
    assert!(!run_as(&f, &rack, &list).stderr.contains("available"), "told twice in one day");
}

// rack setup installs the one archive this rack was built for: a catalog that lists its version with another
// digest is refused, with nothing fetched or installed. A toolchain the user names goes by the catalog.
#[test]
fn test_setup_refuses_a_catalog_with_another_archive_for_the_shipped_toolchain() {
    let f = Fixture::new("cli-setup-toolchain");
    let served = f.serve(&[("0.1.0", Status::Active)]);
    let listed = &served.toolchains[0].archive.sha256;
    let shipped = "5".repeat(64);
    std::fs::create_dir_all(f.home.path().join("home")).unwrap();
    let rack = Rack { toolchain: Some(("0.1.0".into(), shipped.clone())), ..released(&f) };
    let ran = |code: i32, args: &[&str]| -> serde_json::Value {
        let r = run_as(&f, &rack, &[&["--json"], args].concat());
        assert_eq!(r.code, code, "{args:?}: {} {}", r.stdout, r.stderr);
        serde_json::from_str(r.answer()).unwrap()
    };
    let installed = || !ran(0, &["toolchain", "list"])["result"]["installed"].as_array().unwrap().is_empty();

    let error = &ran(4, &["setup"])["error"];
    assert_eq!(error["code"], "INTEGRITY");
    assert_eq!(error["details"], serde_json::json!({ "toolchain": "0.1.0", "shipped": shipped, "catalog": listed }));
    let message = error["message"].as_str().unwrap();
    assert!(message.contains("another toolchain 0.1.0 than the one this rack ships with") && message.contains("report this to the registry's maintainers"), "{message}");
    assert!(!installed(), "a refused toolchain was installed");

    assert_eq!(ran(0, &["setup", "--toolchain", "0.1.0"])["result"]["toolchain"], "0.1.0");
    assert!(installed());
    assert_eq!(ran(4, &["setup"])["error"]["code"], "INTEGRITY", "an installed toolchain of another archive passed for the shipped one");
}

mod toolchain_name {
    include!("toolchain_name.rs");

    // The build takes the toolchain's version and digest from the published archive's name, and from no other form.
    #[test]
    fn test_only_a_published_toolchains_file_name_names_a_toolchain() {
        let digest = "0123456789abcdef".repeat(4);
        let name = |id: &str, digest: &str| format!("toolchain-{id}-linux-x86_64-avx2-{digest}.tar.gz");
        assert_eq!(parse(&name("0.12.345", &digest)), Some(("0.12.345", digest.as_str())));
        for bad in [
            "0.1.0".to_string(),
            name("0.1", &digest),
            name("0.1.0.0", &digest),
            name("0.01.0", &digest),
            name("0.1.x", &digest),
            name("0.1.0", &digest[1..]),
            name("0.1.0", &digest.to_uppercase()),
            name("0.1.0", &digest).replace("avx2", "avx512"),
            name("0.1.0", &digest).replace(".tar.gz", ".zip"),
            format!("{} ", name("0.1.0", &digest)),
        ] {
            assert_eq!(parse(&bad), None, "{bad:?}");
        }
    }
}

#[test]
fn test_setup_update_and_uninstall_commands() {
    let f = Fixture::new("cli-setup");
    let served = f.serve(&[("0.1.0", Status::Active)]);
    let rack = Rack { toolchain: Some(("0.1.0".into(), served.toolchains[0].archive.sha256.clone())), ..released(&f) };
    let home = f.home.path().join("home");
    std::fs::create_dir_all(&home).unwrap();
    let installed = home.join(".local/share/rattlerack/bin/rack");
    let ran = |rack: &Rack, code: i32, args: &[&str]| -> serde_json::Value {
        let r = run_as(&f, rack, &[&["--json"], args].concat());
        assert_eq!(r.code, code, "{args:?}: {} {}", r.stdout, r.stderr);
        serde_json::from_str(r.answer()).unwrap()
    };
    let done = ran(&rack, 0, &["setup"]);
    assert_eq!(done["result"], serde_json::json!({ "version": VERSION, "program": installed, "manager": null, "pathEdits": done["result"]["pathEdits"], "toolchain": "0.1.0" }));
    assert_eq!(done["result"]["pathEdits"][0], home.join(".profile").to_str().unwrap());
    assert_eq!(std::fs::read_to_string(&installed).unwrap(), "this rack");
    assert!(f.cli(0, &["toolchain", "list"]).contains("\"default\":true"), "the toolchain rack ships with is not the default");
    assert_eq!(ran(&rack, 0, &["setup", "--toolchain", "none"])["result"]["toolchain"], serde_json::Value::Null);

    rack_registrytest::ReleaseLine::new().publish(&f.origin, "999.0.0", rack_registrytest::stand_in("999.0.0"));
    assert_eq!(ran(&rack, 0, &["self", "check"])["result"], serde_json::json!({ "version": VERSION, "newest": "999.0.0", "update": "rack self update" }));
    assert_eq!(ran(&rack, 0, &["self", "update"])["result"], serde_json::json!({ "from": VERSION, "to": "999.0.0" }));
    assert_eq!(std::fs::read(&installed).unwrap(), rack_registrytest::stand_in("999.0.0"));

    // A rack built from source has no release line, says so, and checks nothing.
    let source = Rack { releases: None, ..released(&f) };
    let before = f.origin.server.hits();
    for sub in ["check", "update"] {
        assert!(ran(&source, 2, &["self", sub])["error"]["message"].as_str().unwrap().contains("built from source, so it has no release line"));
    }
    assert_eq!(f.origin.server.hits(), before);
    assert!(run_as(&f, &source, &["doctor"]).stdout.contains("release-line   not-applicable none: this rack was built from source"));
    let doctor = run_as(&f, &rack, &["doctor"]).stdout;
    assert!(doctor.contains("the nightly channel of https://registry.rattlerack.test/releases (staging; 3 release roots, 3 charter roots)") && doctor.contains("rack 999.0.0, checked 0 hours ago"), "{doctor}");

    let asked = ran(&rack, 2, &["self", "uninstall"]);
    assert!(asked["error"]["message"].as_str().unwrap().contains("rack self uninstall --yes"), "{asked}");
    assert!(installed.is_file(), "removed without --yes");
    assert_eq!(ran(&rack, 0, &["self", "uninstall", "--yes"])["result"]["uninstall"], serde_json::Value::Null);
    assert!(!home.join(".local/share/rattlerack").exists() && !home.join(".cache/rattlerack").exists());

    // Of a rack that apt installed, only apt removes the rest: the question, the answer and its last line say how.
    let marker = serde_json::json!({ "format": 1, "manager": "apt", "program": rack.program, "update": "sudo apt install --only-upgrade rack", "uninstall": "sudo apt remove rack" });
    std::fs::write(rack.program.with_file_name(rack_release::MARKER), marker.to_string()).unwrap();
    ran(&rack, 0, &["setup", "--toolchain", "none"]);
    let asked = ran(&rack, 2, &["self", "uninstall"]);
    assert!(asked["error"]["message"].as_str().unwrap().contains("the rack apt installed stays until `sudo apt remove rack`"), "{asked}");
    let r = run_as(&f, &rack, &["self", "uninstall", "--yes"]);
    assert!(r.code == 0 && r.stderr.trim_end().ends_with("rack itself is still installed: remove it with `sudo apt remove rack`"), "{} {}", r.stdout, r.stderr);
    assert!(rack.program.is_file() && !home.join(".local/share/rattlerack").exists());
    assert_eq!(ran(&rack, 0, &["self", "uninstall", "--yes"])["result"], serde_json::json!({ "removed": [], "programs": [], "left": [], "uninstall": "sudo apt remove rack" }));
}

// can list shows a new library's can and what it leaves out, with no lock, toolchain or catalog, and
// writes nothing.
#[test]
fn test_can_list() {
    let home = Home::new("cli-can-list");
    let toolchain = rack_workflow::generation_toolchain("0.1.0");
    let dir = rack_project::init(home.path(), "example", "lib", &toolchain).unwrap().path;
    std::fs::create_dir(dir.join("tools")).unwrap();
    std::fs::write(dir.join("tools/check.sh"), "#!/bin/sh\n").unwrap();
    let ran = invoke_in(&no_env, &dir, &["can", "list"]);
    let want = "example@0.1.0 holds:\n  BUILD.bazel\n  LICENSE\n  MODULE.bazel\n  README.md\n  proofs/Lib.antt\n  rack.toml\n  specs/Lib.antt\n  src/lib.rt\nnot in the can:\n  .gitignore\n  tools/\nThe project is in no git repository: rack can prepare packs the files as they are here.\n";
    assert_eq!((ran.code, ran.stdout.as_str(), ran.stderr.as_str()), (0, want, ""));
    assert!(!dir.join(".rack").exists(), "can list wrote to the project");

    let ran = invoke_in(&no_env, &dir, &["--json", "can", "list"]);
    let v: serde_json::Value = serde_json::from_str(&ran.stdout).unwrap();
    let r = &v["result"];
    assert_eq!(r["files"][7]["path"], "src/lib.rt", "{r}");
    assert_eq!(r["files"][7]["sizeBytes"], std::fs::metadata(dir.join("src/lib.rt")).unwrap().len(), "{r}");
    assert_eq!(r["leftOut"], serde_json::json!([".gitignore", "tools/"]), "{r}");
    assert!(r["repository"] == false && r["commit"].is_null() && r["notAsCommitted"] == serde_json::json!([]), "{r}");
    assert!(r["notHeld"] == serde_json::json!([]) && r["fromRoot"] == serde_json::json!([]), "{r}");

    // The can is in a folder of a repository whose NOTICE covers it, and has a hidden file and a link that it cannot hold.
    std::fs::create_dir(home.path().join(".git")).unwrap();
    std::fs::write(home.path().join(".git/HEAD"), "ref: refs/heads/main\n").unwrap();
    std::fs::create_dir(home.path().join(".git/objects")).unwrap();
    std::fs::create_dir(home.path().join(".git/refs")).unwrap();
    std::fs::write(home.path().join("NOTICE"), "Notice\n").unwrap();
    std::fs::write(dir.join("src/.gitkeep"), "").unwrap();
    std::fs::remove_file(dir.join("LICENSE")).unwrap();
    std::os::unix::fs::symlink("README.md", dir.join("LICENSE")).unwrap();
    let ran = invoke_in(&no_env, &dir, &["can", "list"]);
    for line in ["  NOTICE  (from the root of the repository)\n", "  LICENSE is a link\n", "  src/.gitkeep is hidden\n", "the can has no licence file: whoever takes it has the licence as rack.toml declares it alone\n", "no commit yet"] {
        assert!(ran.code == 0 && ran.stdout.contains(line), "{line:?}: {} {}", ran.stdout, ran.stderr);
    }
    let ran = invoke_in(&no_env, &dir, &["--json", "can", "list"]);
    let v: serde_json::Value = serde_json::from_str(&ran.stdout).unwrap();
    assert_eq!(v["result"]["notHeld"], serde_json::json!([{"path": "LICENSE", "atRoot": false, "why": "is a link"}, {"path": "src/.gitkeep", "atRoot": false, "why": "is hidden"}]), "{v}");
    // It names what a recipe does not take over, and there is none here.
    let ran = invoke_in(&no_env, &dir, &["can", "list", "--leave-out", "LICENSE"]);
    assert!(ran.code == 2 && ran.stderr.contains("--leave-out is for --recipe"), "{} {}", ran.stdout, ran.stderr);
}

// With a recipe, can list tells the author's own Bazel file, which is left out, from the one that rack makes, and
// which files are the root's.
#[test]
fn test_can_list_by_a_recipe() {
    let home = Home::new("cli-can-list-recipe");
    let toolchain = rack_workflow::generation_toolchain("0.1.0");
    let made = rack_project::init(home.path(), "example", "lib", &toolchain).unwrap().path;
    let (clone, recipe) = (home.path().join("clone"), home.path().join("0.1.0.toml"));
    let lib = clone.join("lib");
    std::fs::create_dir(&clone).unwrap();
    std::fs::rename(&made, &lib).unwrap();
    std::fs::rename(lib.join("rack.toml"), &recipe).unwrap();
    std::fs::rename(lib.join("LICENSE"), clone.join("LICENSE")).unwrap();
    std::fs::remove_file(lib.join("MODULE.bazel")).unwrap();
    std::fs::write(lib.join("BUILD.bazel"), "# the author's\n").unwrap();
    for args in [&["init", "-q"][..], &["add", "-A"], &["-c", "user.name=t", "-c", "user.email=t@t", "-c", "commit.gpgsign=false", "commit", "-qm", "one"]] {
        let run = std::process::Command::new("git").arg("-C").arg(&clone).args(args).env("GIT_CONFIG_NOSYSTEM", "1").env("GIT_CONFIG_GLOBAL", "/dev/null").status();
        assert!(run.unwrap().success(), "git {args:?}");
    }
    let ran = invoke_in(&no_env, &lib, &["can", "list", "--recipe", "../../0.1.0.toml"]);
    let want = "example@0.1.0 holds:\n  BUILD.bazel\n  LICENSE  (from the root of the repository)\n  MODULE.bazel\n  README.md\n  proofs/Lib.antt\n  rack.toml\n  specs/Lib.antt\n  src/lib.rt\nnot in the can:\n  .gitignore\n  BUILD.bazel  (the author's own)\n";
    assert_eq!((ran.code, ran.stdout.as_str(), ran.stderr.as_str()), (0, want, ""));
    let ran = invoke_in(&no_env, &lib, &["--json", "can", "list", "--recipe", "../../0.1.0.toml"]);
    let v: serde_json::Value = serde_json::from_str(&ran.stdout).unwrap();
    assert_eq!(v["result"]["fromRoot"], serde_json::json!(["LICENSE"]), "{v}");
}

// registry news lists the cans to look at, and then says of each what is to be brought, with the recipe for it.
#[test]
fn test_registry_news() {
    let home = Home::new("cli-registry-news");
    let index = home.path().join("index");
    let recipe = "schema = 1\nname = \"wire\"\nkind = \"lib\"\nversion = \"1.0.0\"\ntoolchain = \"0.1.0\"\n";
    std::fs::create_dir_all(index.join("cans")).unwrap();
    std::fs::create_dir_all(index.join("recipes/wire")).unwrap();
    std::fs::write(index.join("recipes/wire/1.0.0.toml"), recipe).unwrap();
    let entry = format!(
        "schema = 1\nowner = \"alice\"\nowner-id = 5\n\n[[version]]\nversion = \"1.0.0\"\nrepository = \"https://github.com/alice/wire\"\nfolder = \"lib\"\ncommit = \"{}\"\nsha256 = \"{}\"\nrecipe = \"{}\"\n",
        "a".repeat(40),
        "0".repeat(64),
        rack_project::sha256(recipe.as_bytes())
    );
    std::fs::write(index.join("cans/wire.toml"), &entry).unwrap();
    let ran = |args: &[&str]| {
        let r = invoke_in(&no_env, home.path(), &[&["--json", "registry", "news", "--index", "index"], args].concat());
        (r.code, serde_json::from_str::<serde_json::Value>(&r.stdout).unwrap())
    };
    let (code, v) = ran(&[]);
    assert_eq!((code, &v["result"]["cans"]), (0, &serde_json::json!([{"name": "wire", "version": "1.0.0", "repository": "https://github.com/alice/wire", "folder": "lib"}])));
    let tag = |name: &str, c: &str| serde_json::json!({"name": name, "commit": c.repeat(40)});
    let seen = serde_json::json!({"schema": 1, "cans": [{"name": "wire", "tags": [tag("v1.0.0", "a"), tag("v1.1.0", "b")], "preReleases": [], "pulls": []}]});
    std::fs::write(home.path().join("seen.json"), seen.to_string()).unwrap();
    let (code, v) = ran(&["--seen", "seen.json"]);
    let can = &v["result"]["cans"][0];
    assert_eq!((code, &can["answer"]), (0, &"bring".into()), "{v}");
    assert_eq!(can["next"], serde_json::json!({"version": "1.1.0", "commit": "b".repeat(40), "tag": "v1.1.0", "recipe": recipe.replace("1.0.0", "1.1.0"), "script": null, "recipeSha256": rack_project::sha256(recipe.replace("1.0.0", "1.1.0").as_bytes())}));
    // One that says stop is not looked at, and is told of.
    std::fs::write(index.join("cans/wire.toml"), entry.replace("owner-id = 5\n", "owner-id = 5\nbot = false\n")).unwrap();
    assert_eq!(ran(&[]).1["result"]["cans"], serde_json::json!([]));
    assert_eq!(ran(&["--seen", "seen.json"]).1["result"]["cans"][0]["answer"], "stopped");
    std::fs::write(home.path().join("seen.json"), "{}").unwrap();
    let (code, v) = ran(&["--seen", "seen.json"]);
    assert!(code == 2 && v["error"]["message"].as_str().unwrap().contains("--seen"), "{v}");
}

// On a catalog a year old the commands that read it succeed, and say once how old it is: on stderr,
// or with --json in a record of its own.
#[test]
fn test_an_old_catalog_warns_and_succeeds() {
    let f = Fixture::new("cli-old-catalog");
    f.serve(&[("0.1.0", Status::Active)]);
    let year_on = |_: Getenv, progress: &Progress| {
        let mut m = f.manager(progress)?;
        m.now = Some(Box::new(|| Time::now().add(365 * 24 * 60 * 60)));
        Ok(m)
    };
    for args in [
        &["--json", "toolchain", "install", "0.1.0"][..],
        &["--json", "toolchain", "default", "0.1.0"],
        &["toolchain", "list"],
        &["--offline", "toolchain", "list"],
        &["search"],
        &["--json", "--offline", "search"],
    ] {
        let ran = invoke_in(&year_on, f.home.path(), args);
        assert_eq!(ran.code, 0, "{args:?}: {} {}", ran.stdout, ran.stderr);
        if args[0] == "--json" {
            assert_eq!(ran.stdout.matches("{\"type\":\"warning\",\"message\":\"catalog 1 is 365 days old").count(), 1, "{args:?}: {}", ran.stdout);
            assert!(!ran.answer().contains("days old"), "{args:?}: {}", ran.stdout);
        } else {
            assert_eq!(ran.stderr.matches("warning: catalog 1 is 365 days old").count(), 1, "{args:?}: {}", ran.stderr);
            assert!(!ran.stdout.contains("days old"), "{args:?}: {}", ran.stdout);
        }
    }
    let ran = invoke_in(&year_on, f.home.path(), &["doctor"]);
    let trust = ran.stdout.lines().find(|l| l.starts_with("trust-state")).unwrap_or_else(|| panic!("doctor names no trust state: {}", ran.stdout));
    assert!(trust.split_whitespace().nth(1) == Some("warning") && trust.contains("catalog 1 is 365 days old"), "{trust}");
    assert!(!ran.stderr.contains("trust-state"), "doctor failed for the catalog's age: {}", ran.stderr);
}

#[test]
fn test_only_the_commands_that_run_something_confined_ask_for_a_scope() {
    let asks = |line: &str| crate::confines(&line.split(' ').map(String::from).collect::<Vec<_>>());
    for line in ["doctor", "lock", "update hexbite@1.0.0", "check", "--json build", "test --all", "verify", "run -- x", "trace --rows 5 -- x", "can prepare --out d", "lsp --antt", "lsp --types"] {
        assert!(asks(line), "{line}");
    }
    for line in ["lsp", "search", "info hexbite", "fetch", "deps", "can list", "self check", "--version", "build --help", "build --nonsense", "nonsense"] {
        assert!(!asks(line), "{line}");
    }
}

// The catalog and the cans come from the registry's host and the toolchains from GitHub, whichever registry a rack was
// built for. The addresses that the catalog gives of the toolchains are at the host that the build names.
#[test]
fn test_a_catalog_without_a_toolchain_for_this_computer_says_so() {
    let mut res = rack_toolchain::ListResult { installed: vec![], available: Some(vec![]), catalog_sequence: 10 };
    assert_eq!(available_text(&res), "catalog 10 lists no toolchain for this computer\n");
    let json = |res: &rack_toolchain::ListResult| String::from_utf8(list_json(res).encode()).unwrap();
    assert_eq!(json(&res), "{\"installed\":[],\"available\":[],\"catalogSequence\":10}\n");
    res.available = Some(vec![rack_toolchain::AvailableToolchain { id: "0.1.0".into(), status: "active".into() }]);
    assert_eq!(available_text(&res), "catalog 10 lists: 0.1.0 (active)\n");
    res.available = None;
    assert_eq!(json(&res), "{\"installed\":[],\"catalogSequence\":10}\n", "offline");
}

#[test]
fn test_the_catalog_and_the_cans_come_from_the_registrys_host_and_the_toolchains_from_github() {
    let home = rack_registrytest::Home::new("cli-hosts");
    let path = home.path().to_str().unwrap().to_string();
    let dirs = rack_toolchain::Dirs::from_env(|name: &str| (name == "HOME").then(|| path.clone().into())).unwrap();
    let made = |toolchains: &str| manager(rack_registrytest::root(), toolchains, dirs.clone(), &rack_progress::Progress::default());
    let m = made("https://toolchains.rattlerack.test").unwrap();
    let (registry, toolchains) = ([rack_registrytest::REGISTRY_HOST], [rack_registrytest::TOOLCHAIN_HOST]);
    assert_eq!((&m.catalog_policy.hosts[..], &m.archive_policy.hosts[..], &m.recorded_policy.hosts[..]), (&registry.map(String::from)[..], &registry.map(String::from)[..], &toolchains.map(String::from)[..]));
    assert_eq!(m.toolchain_policy.hosts, ["github.com", "release-assets.githubusercontent.com"]);
    let e = made("").err().expect("a rack that says no toolchain host is refused");
    assert!(e.code == Code::Signature && e.to_string().contains("toolchain origin"), "{e}");
}

// rack registry proved gives whoever writes a statement what there is to put in words, and the site the whole of it, or the reason why there is none.
#[test]
fn what_is_proved_is_shown_with_a_statement_that_holds_and_no_other() {
    let at = |name: &str| testdata().join("proved").join(name).to_str().unwrap().to_string();
    let run = |statement: Option<&str>, json: bool| {
        let (archive, report) = (at("crumbs.tar.gz"), at("crumbs.json"));
        let mut args = vec!["registry", "proved", "--archive", &archive, "--report", &report];
        args.extend(statement.iter().flat_map(|s| ["--statement", s]));
        args.extend(json.then_some("--json"));
        invoke(&args)
    };
    let alone = run(None, false);
    assert!(alone.code == 0 && alone.stdout.contains("To put in words: these have a contract on their result\n- Options::max_cookies (src/jar.rt:33)\n") && alone.stdout.contains("- Jar (src/jar.rt:103)"), "{} {}", alone.stdout, alone.stderr);
    let with = run(Some(&at("crumbs.toml")), false);
    assert!(with.code == 0 && with.stdout.starts_with("crumbs 0.4.91\n\nIn short\n- Every function of crumbs 0.4.91 ends") && !with.stdout.contains("To put in words"), "{} {}", with.stdout, with.stderr);
    let json = run(Some(&at("crumbs.toml")), true);
    assert!(json.stdout.contains("\"statement\":{\"summary\":\"Every function of crumbs") && json.stdout.contains("\"unsettled\":[]"), "{}", json.stdout);
    // The statement of another can is of another archive.
    let other = run(Some(&at("hexbite.toml")), false);
    assert!(other.code == 8 && other.stdout.is_empty() && other.stderr.contains("the statement is of the archive 46b71bd6"), "{} {}", other.code, other.stderr);
}

// Whoever adds a can sees its licence, and in a line whether it asks something of whoever passes on a program.
#[test]
fn test_a_licence_that_asks_something_is_said() {
    let f = Fixture::new("cli-licences");
    let syn = SyntheticToolchain::new("0.1.0");
    let (archive, issued) = (syn.archive(), Time::now().add(-60));
    let toolchain = record(&syn.manifest, &archive, Status::Active, issued);
    f.origin.put_toolchain(&toolchain, archive);
    let mut cans = rack_registrytest::publish(Some(&f.origin), &rack_registrytest::fixtures("0.1.0", "0.1.0"), issued).unwrap();
    cans.iter_mut().filter(|r| r.name == "base").for_each(|r| r.license = "GPL-3.0-or-later".into());
    cans.iter_mut().filter(|r| r.name == "right").for_each(|r| r.license = "Later-1.0".into());
    Catalog { sequence: 1, issued, previous: None, toolchains: vec![toolchain], cans, files: vec![], before: None, before_cans: None }.serve(&f.origin);
    f.cli(0, &["toolchain", "install", "0.1.0"]);
    let env = |_: Getenv, progress: &Progress| f.manager(progress);
    let say = |dir: &Path, args: &[&str]| {
        let ran = invoke_in(&env, dir, args);
        assert_eq!(ran.code, 0, "{args:?}: {}", ran.stderr);
        ran.stdout + &ran.stderr
    };
    let shown = say(f.home.path(), &["info", "base", "--version", "1.0.0"]);
    assert!(shown.contains("licence:      GPL-3.0-or-later\n                it asks something of whoever passes on a program"), "{shown}");
    assert!(say(f.home.path(), &["info", "right", "--version", "1.0.0"]).contains("this rack does not know what Later-1.0 asks"));
    let left = say(f.home.path(), &["info", "left", "--version", "1.0.0"]);
    assert!(left.contains("licence:      Apache-2.0\n  dependencies:"), "{left}");

    say(f.home.path(), &["init", "app", "--kind", "bin"]);
    let app = f.home.path().join("app");
    // The can that is added asks nothing, and one that it needs does.
    let added = say(&app, &["add", "left@1.0.0"]);
    assert!(added.contains("left 1.0.0 or later, under Apache-2.0") && added.contains("base 1.0.0 is under GPL-3.0-or-later, which asks something"), "{added}");
    say(&app, &["remove", "left"]);
    let tests = say(&app, &["add", "--test", "left@1.0.0"]);
    assert!(!tests.contains("asks something"), "a program has nothing of what its tests alone use: {tests}");
}

// What rack add and rack update offer first is what `cargo add` and `cargo update` of cargo 1.100.1 take with these versions in the registry.
#[test]
fn the_versions_to_choose_from_begin_with_the_one_that_cargo_takes() {
    let f = Fixture::new("cli-versions");
    let mut cat = f.serve(&[("0.1.0", Status::Active), ("0.0.9", Status::Active), ("0.3.0", Status::Active)]);
    let base = rack_registrytest::fixtures("0.1.0", "0.1.0").remove(0);
    // A version, and the toolchain that checked it, where that is not 0.1.0.
    let offered = |cat: &mut Catalog, versions: &[&str], current: Option<&str>| {
        let of = |v: &&str| v.split_once(' ').map_or((v.to_string(), "0.1.0".to_string()), |(v, t)| (v.into(), t.into()));
        let libraries: Vec<_> = versions.iter().map(of).map(|(version, t)| rack_registrytest::Library { name: "wire".into(), version, toolchains: vec![t], ..base.clone() }).collect();
        cat.cans = rack_registrytest::publish(None, &libraries, cat.issued).unwrap();
        let mut parsed = rack_schema::Payload::parse(&Catalog { cans: vec![], ..cat.clone() }.payload()).unwrap();
        parsed.cans = cat.cans.clone();
        let cat = rack_trust::Catalog { envelope: vec![], payload: vec![], parsed, platforms: None, later: vec![] };
        crate::discover::versions(&cat, "wire", &rack_registry::Running::for_user("0.1.0", "linux-x86_64"), current).into_iter().map(|c| format!("{} {}", c.value, c.what).trim().to_string()).collect::<Vec<_>>()
    };
    let all = ["1.0.0", "1.1.0-rc.1", "1.1.0-rc.2", "0.9.0"];
    assert_eq!(offered(&mut cat, &all, None), ["1.0.0 the newest", "0.9.0", "1.1.0-rc.2 a pre-release", "1.1.0-rc.1 a pre-release"]);
    assert_eq!(offered(&mut cat, &all, Some("0.9.0")), ["0.9.0 the newest", "1.0.0", "1.1.0-rc.2 a pre-release", "1.1.0-rc.1 a pre-release"]);
    assert_eq!(offered(&mut cat, &all, Some("1.1.0-rc.1")), ["1.1.0-rc.2 the newest, a pre-release", "1.0.0", "0.9.0", "1.1.0-rc.1 a pre-release"]);
    assert_eq!(offered(&mut cat, &["0.1.0-preview.9", "0.1.0-preview.23"], None), ["0.1.0-preview.23 the newest, a pre-release", "0.1.0-preview.9 a pre-release"]);
    // One that an older toolchain or this one checked comes before one of a newer, and each says which toolchain that was.
    assert_eq!(offered(&mut cat, &["1.0.0", "1.1.0 0.0.9", "1.2.0 0.3.0"], None), ["1.1.0 the newest that toolchain 0.1.0 or an older one checked, checked with toolchain 0.0.9", "1.2.0 checked with toolchain 0.3.0", "1.0.0"]);
    assert_eq!(offered(&mut cat, &["1.1.0 0.3.0", "1.2.0 0.3.0"], None), ["1.2.0 the newest, checked with toolchain 0.3.0", "1.1.0 checked with toolchain 0.3.0"]);
}

// A can of a later kind is told of by the rack that it needs, by whichever command meets it, and nothing is made or changed for it.
#[test]
fn a_can_that_needs_a_later_rack_says_so() {
    let f = Fixture::new("cli-later-cans");
    let mut cat = f.serve(&[("0.1.0", Status::Active)]);
    cat.cans = rack_registrytest::publish(Some(&f.origin), &rack_registrytest::fixtures("0.1.0", "0.1.0"), cat.issued).unwrap();
    let base = r#"{"name":"base","version":"9.0.0","rack":"999.1.0","kinds":3}"#;
    let records = [(rack_registrytest::LATER_RECORD, "somebody"), (base, rack_registrytest::OWNER)];
    rack_registrytest::serve_envelopes(&f.origin, 1, cat.envelope(), cat.platforms_envelope(), cat.cans_envelope_with(&records, &[rack_registrytest::LATER_PROOF]));
    f.cli(0, &["toolchain", "install", "0.1.0"]);
    f.cli(0, &["init", "app", "--kind", "bin", "--toolchain", "0.1.0"]);
    let app = f.home.path().join("app");
    let told = "tools 3.0.0 needs rack 999.0.0 or newer: update rack";
    for args in [&["info", "tools"][..], &["info", "tools", "--version", "3.0.0"], &["install", "tools"], &["install", "tools@3.0.0"], &["add", "tools@3.0.0"]] {
        let out = f.cli_in(&app, 5, args);
        assert!(out.contains("\"code\":\"RESOLUTION\"") && out.contains(told), "{args:?}: {out}");
    }
    // One that asks for it already, as a project that somebody with a later rack made.
    let manifest = std::fs::read_to_string(app.join("rack.toml")).unwrap();
    std::fs::write(app.join("rack.toml"), manifest.replace("[dependencies]\n", "[dependencies]\ntools = \"3.0.0\"\n")).unwrap();
    let out = f.cli_in(&app, 5, &["lock"]);
    assert!(out.contains(&format!("rack.toml asks for tools@3.0.0, and {told}")), "{out}");
    std::fs::write(app.join("rack.toml"), manifest).unwrap();
    // The others are as they were, and a can with a later release too says what that needs.
    f.cli_in(&app, 0, &["add", "left@1.0.0"]);
    let out = f.cli(0, &["info", "base"]);
    assert!(out.contains("\"version\":\"2.0.0\"") && out.contains("\"needLaterRack\":[{\"version\":\"9.0.0\",\"rack\":\"999.1.0\"}]"), "{out}");
    assert!(!f.cli(0, &["search", ""]).contains("tools"));
}

// What only a workspace has is refused elsewhere, and what cannot go together is said before anything is read.
#[test]
fn test_several_members_are_prepared_only_where_it_makes_sense() {
    for (args, says) in [(&["--all", "--member", "a"][..], "--all is every member: leave --member out"), (&["--all", "--recipe", "r.toml"], "a recipe packages one crate"), (&["--member", "a", "--recipe", "r.toml"], "a recipe packages one crate")] {
        let ran = invoke(&[&["can", "prepare", "--out", "nowhere"][..], args].concat());
        assert!(ran.code == 2 && ran.stderr.contains(says), "{args:?}: {} {}", ran.code, ran.stderr);
    }
}
