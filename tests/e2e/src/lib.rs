//! What the end-to-end gates share: the places a rack is installed at, the runs of the rack
//! executable under test, the fixture registry's origin at the public port, and the synthetic
//! catalog of specification section 11.
//!
//! The environment says what a run can do:
//!
//! | Variable | Names |
//! |---|---|
//! | `RACK_E2E_RACK` | the rack executable under test, built with the fixture registry's trust root and release line |
//! | `RACK_SUPPORTED_HOST` | `1` on a supported host (section 1.3), as the only process of a delegated cgroup scope |
//! | `RACK_E2E_ARCHIVE` | the toolchain archive the gates install |
//! | `RACK_E2E_ARCHIVE_BEFORE` | the archive of an older toolchain, for the gate that checks published cans with another one |
//! | `RACK_E2E_RATTLE` | the folder `rattle` of the source that the toolchain is built from, which may be written in, for the gate that has Rattle check kept proof files again |
//! | `RACK_E2E_ANTT_CORE` | the `antt-core` built from that source, for the same gate |
//! | `RACK_E2E_RACK_BEFORE` | a rack from before programs were published, with the same trust root, for what it makes of a catalog with one |
//! | `RACK_E2E_OLDER_RACKS` | racks of earlier releases, parted by colons, with the same trust root, for what they make of a registry with a list of cans |
//! | `RACK_E2E_LOCK` | a file that is locked while a rack runs in a scope of its own, where others build on the host too |
//! | `RACK_E2E_SLICE` | a slice of systemd's for every rack that is started, for a limit on the memory of all together; without it, the user's own |
//! | `XDG_RUNTIME_DIR` | the user's runtime folder, for the scopes `systemd-run --user` makes |
//! | `RACK_MEASURES_OUT` | a folder for the raw times of section 11's measurements |

use std::collections::BTreeMap;
use std::fs;
use std::io::Read;
use std::net::{SocketAddr, ToSocketAddrs};
use std::os::unix::fs::{DirBuilderExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::time::{Duration, Instant};

use rack_registrytest::{Catalog, Home, Library, Origin, REGISTRY_HOST, TOOLCHAIN_HOST};
use rack_schema::{ToolchainManifest, ToolchainRecord, Status, Time};
use serde_json::Value;

pub mod rules;

/// The repository's root.
pub fn repository() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..").canonicalize().expect("the repository's root")
}

/// The rack executable under test, or why there is none.
pub fn rack_under_test() -> Result<PathBuf, String> {
    let path = std::env::var_os("RACK_E2E_RACK").ok_or("needs RACK_E2E_RACK, a rack built with the fixture registry's trust root")?;
    let path = PathBuf::from(path).canonicalize().expect("RACK_E2E_RACK names no file");
    Ok(path)
}

/// Whether this is a supported host, which RACK_SUPPORTED_HOST=1 says.
pub fn on_supported_host() -> bool {
    std::env::var("RACK_SUPPORTED_HOST").as_deref() == Ok("1")
}

/// The rack executable and the real toolchain's archive, on a supported host; elsewhere, why the gate
/// is skipped. On a supported host both must be given.
pub fn real_toolchain() -> Result<(PathBuf, Vec<u8>), String> {
    if !on_supported_host() {
        return Err("needs a supported host: run with RACK_SUPPORTED_HOST=1 in a delegated scope (systemd-run --user --scope -p Delegate=yes)".into());
    }
    let rack = rack_under_test().unwrap_or_else(|why| panic!("{why}"));
    let archive = std::env::var_os("RACK_E2E_ARCHIVE").expect("RACK_E2E_ARCHIVE must name the toolchain archive");
    Ok((rack, fs::read(&archive).unwrap_or_else(|e| panic!("{}: {e}", archive.display()))))
}

/// The address a rack reaches the fixture origin at: HTTPS's port on the loopback.
pub const PUBLIC_ADDRESS: SocketAddr = SocketAddr::new(std::net::IpAddr::V4(std::net::Ipv4Addr::LOCALHOST), 443);

/// Starts the fixture origin where a rack looks for the registry and its releases. This
/// needs the origin's names ([`REGISTRY_HOST`] and [`TOOLCHAIN_HOST`]) mapped to the loopback, whose port 443 this user may
/// bind; a supported host must allow both, and elsewhere the reason is why the test is skipped.
pub fn public_origin() -> Result<Origin, String> {
    let started = name_on_loopback().and_then(|()| Origin::at(PUBLIC_ADDRESS).map_err(|e| format!("cannot listen on {PUBLIC_ADDRESS}: {e}")));
    match started {
        Err(why) if on_supported_host() => panic!("{why}"),
        other => other,
    }
}

fn name_on_loopback() -> Result<(), String> {
    for host in [REGISTRY_HOST, TOOLCHAIN_HOST] {
        let found: Vec<SocketAddr> = (host, 443).to_socket_addrs().map(Iterator::collect).unwrap_or_default();
        if found.is_empty() || found.iter().any(|a| !a.ip().is_loopback()) {
            return Err(format!("needs {host} mapped to the loopback, in /etc/hosts"));
        }
    }
    Ok(())
}

/// The version of the checkout's rack, which version.txt holds.
pub fn rack_version() -> String {
    recorded("version.txt")
}

/// The id of the toolchain the checkout's rack ships with.
pub fn shipped_toolchain() -> String {
    rack_cli::TOOLCHAIN.id.into()
}

fn recorded(name: &str) -> String {
    let file = repository().join(name);
    fs::read_to_string(&file).unwrap_or_else(|e| panic!("{}: {e}", file.display())).trim_end().to_string()
}

/// Serves the signed `catalog` as the registry's latest and as its own snapshot, with its platform list.
pub fn deploy(origin: &Origin, catalog: &Catalog) {
    catalog.serve(origin);
}

/// A toolchain archive's toolchain.json.
pub fn manifest_of(archive: &[u8]) -> ToolchainManifest {
    let mut tar = tar::Archive::new(flate2::read::GzDecoder::new(archive));
    for entry in tar.entries().expect("the toolchain archive is a tar.gz") {
        let mut entry = entry.expect("the toolchain archive has no toolchain.json");
        let path = entry.path().expect("a member's path").into_owned();
        let parts: Vec<_> = path.iter().map(|p| p.to_string_lossy().into_owned()).collect();
        if parts.len() == 2 && parts[0].starts_with(rack_schema::TOOLCHAIN_ARCHIVE_TOP_PREFIX) && parts[1] == rack_schema::TOOLCHAIN_MANIFEST_NAME {
            let mut data = Vec::new();
            entry.read_to_end(&mut data).expect("toolchain.json");
            return ToolchainManifest::parse(&data).expect("a valid toolchain.json");
        }
    }
    panic!("the toolchain archive has no toolchain.json");
}

/// The paths of the files in a toolchain archive.
pub fn members_of(archive: &[u8]) -> Vec<String> {
    let mut tar = tar::Archive::new(flate2::read::GzDecoder::new(archive));
    let entries = tar.entries().expect("the toolchain archive is a tar.gz").map(|entry| entry.expect("a member of the toolchain archive"));
    entries.filter(|entry| entry.header().entry_type().is_file()).map(|entry| entry.path().expect("a member's path").to_string_lossy().into_owned()).collect()
}

/// A minute ago, when the fixture catalogs were issued.
pub fn a_minute_ago() -> Time {
    Time::now().add(-60)
}

/// Puts a toolchain's archive on the origin and returns its active catalog record.
pub fn publish_toolchain(origin: &Origin, manifest: &ToolchainManifest, archive: &[u8], issued: Time) -> ToolchainRecord {
    let record = rack_registrytest::record(manifest, archive, Status::Active, issued);
    origin.put_toolchain(&record, archive.to_vec());
    record
}

/// A fresh folder for one gate, removed with everything under it when dropped, and the file
/// that holds the fixture origin's authority.
///
/// A toolchain comes from GitHub, whose names a test host has to resolve as they are: each place has the
/// origin's toolchains in its cache, and rack installs them from there. That it downloads them from GitHub's
/// two hosts, and what it does with other bytes, crates/toolchain's tests show.
pub struct Site {
    home: Home,
    ca_file: PathBuf,
}

impl Site {
    pub fn new(name: &str, origin: &Origin) -> Site {
        let home = Home::new(name);
        let ca_file = home.path().join("ca.pem");
        fs::write(&ca_file, origin.server.certs.ca_pem()).unwrap();
        let toolchains = home.path().join("toolchains");
        fs::create_dir(&toolchains).unwrap();
        for (digest, archive) in origin.toolchains() {
            let file = toolchains.join(digest);
            fs::write(&file, archive).unwrap();
            // As rack keeps it: every place has the same file.
            fs::set_permissions(&file, fs::Permissions::from_mode(0o444)).unwrap();
        }
        Site { home, ca_file }
    }

    pub fn path(&self) -> &Path {
        self.home.path()
    }

    /// A place of its own at `name` under the site: a home with its own XDG folders.
    pub fn place(&self, name: &str) -> Place {
        let place = Place::new(self.path().join(name), &self.ca_file);
        let cached = place.home.join("cache/rattlerack/cas/sha256");
        fs::DirBuilder::new().recursive(true).mode(0o700).create(&cached).unwrap();
        for archive in fs::read_dir(self.path().join("toolchains")).unwrap() {
            let archive = archive.unwrap();
            fs::hard_link(archive.path(), cached.join(archive.file_name())).unwrap();
        }
        place
    }
}

/// One place rack is used at.
pub struct Place {
    pub home: PathBuf,
    env: Vec<(String, String)>,
}

/// How a rack invocation ended.
#[derive(Debug)]
pub struct Ran {
    pub code: i32,
    pub stdout: String,
    pub stderr: String,
}

impl From<Output> for Ran {
    fn from(o: Output) -> Ran {
        // A rack that a signal ended has no exit status: -1 is none that rack gives.
        Ran { code: o.status.code().unwrap_or(-1), stdout: String::from_utf8_lossy(&o.stdout).into_owned(), stderr: String::from_utf8_lossy(&o.stderr).into_owned() }
    }
}

/// The exit status a gate expects.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Want {
    Exit(i32),
    AnyFailure,
}

impl From<i32> for Want {
    fn from(code: i32) -> Want {
        Want::Exit(code)
    }
}

impl Place {
    fn new(home: PathBuf, ca_file: &Path) -> Place {
        let text = |p: PathBuf| p.to_str().expect("a test's path is text").to_string();
        let mut env = vec![("HOME".to_string(), text(home.clone()))];
        for (variable, folder) in [("XDG_DATA_HOME", "data"), ("XDG_CACHE_HOME", "cache"), ("XDG_CONFIG_HOME", "config")] {
            let dir = home.join(folder);
            fs::create_dir_all(&dir).unwrap();
            fs::set_permissions(&dir, fs::Permissions::from_mode(0o700)).unwrap();
            env.push((variable.into(), text(dir)));
        }
        env.push(("PATH".into(), "/usr/bin:/bin".into()));
        env.push(("SSL_CERT_FILE".into(), text(ca_file.to_path_buf())));
        env.push(("LANG".into(), "C.UTF-8".into()));
        // The gates remove their places while a background check might still write there: only the
        // gate of rack's own updates turns it on.
        env.push(("RACK_SELF_UPDATE_CHECK".into(), "off".into()));
        Place { home, env }
    }

    /// A path in what rack keeps here of the project in `dir`.
    pub fn kept(&self, dir: &Path, rel: &str) -> PathBuf {
        let homes = rack_project::Homes { projects: self.home.join("cache/rattlerack/projects"), replaced: self.home.join("data/rattlerack/replaced") };
        homes.of(dir).unwrap().at(rel)
    }

    /// Sets a variable of the place's environment.
    pub fn set(&mut self, name: &str, value: &str) {
        self.env.retain(|(k, _)| k != name);
        self.env.push((name.into(), value.into()));
    }

    /// The value of a variable of the place's environment.
    pub fn getenv(&self, name: &str) -> Option<std::ffi::OsString> {
        self.env.iter().find(|(k, _)| k == name).map(|(_, v)| v.into())
    }

    /// The place's work folder, made when missing.
    pub fn work(&self) -> PathBuf {
        let dir = self.home.join("work");
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    /// The command line of rack at this place, from `dir`.
    pub fn command(&self, rack: &Path, dir: &Path, args: &[&str]) -> Command {
        let mut c = Command::new(rack);
        c.args(args).env_clear().envs(self.env.iter().map(|(k, v)| (k, v))).current_dir(dir);
        c
    }

    /// The command line of rack as the only process of a delegated scope of its own, as the
    /// sandbox requires.
    pub fn scoped(&self, rack: &Path, dir: &Path, args: &[&str]) -> Command {
        let runtime = std::env::var_os("XDG_RUNTIME_DIR").expect("XDG_RUNTIME_DIR must name the user's runtime folder, for systemd-run --user");
        // Another process of the scope would keep rack from it, so the lock is held from outside.
        let mut c = match std::env::var_os("RACK_E2E_LOCK") {
            None => Command::new("systemd-run"),
            Some(lock) => {
                let mut c = Command::new("flock");
                c.arg(lock).arg("systemd-run");
                c
            }
        };
        c.args(["--user", "--scope", "-p", "Delegate=yes", "--quiet"]);
        // A scope is beside the one that this runs in, and not under its limits.
        c.args(std::env::var("RACK_E2E_SLICE").ok().map(|slice| format!("--slice={slice}")));
        c.args(["--", "env", "-i"]);
        c.args(self.env.iter().map(|(k, v)| format!("{k}={v}"))).arg(rack).args(args);
        c.env_clear().env("PATH", "/usr/bin:/bin").env("XDG_RUNTIME_DIR", runtime).current_dir(dir);
        c
    }

    /// Runs rack --json outside any scope and returns its result or its error.
    pub fn rack(&self, rack: &Path, want: impl Into<Want>, args: &[&str]) -> Value {
        envelope(self.command(rack, &self.home, &json_args(args)), want.into(), args)
    }

    /// Runs rack --json from `dir` in a delegated scope of its own and returns its result or its
    /// error.
    pub fn cli(&self, rack: &Path, dir: &Path, want: impl Into<Want>, args: &[&str]) -> Value {
        envelope(self.scoped(rack, dir, &json_args(args)), want.into(), args)
    }

    /// Runs rack without --json from `dir` in a delegated scope of its own.
    pub fn raw(&self, rack: &Path, dir: &Path, args: &[&str]) -> Ran {
        self.scoped(rack, dir, args).output().expect("systemd-run").into()
    }
}

fn json_args<'a>(args: &[&'a str]) -> Vec<&'a str> {
    std::iter::once("--json").chain(args.iter().copied()).collect()
}

/// Runs a rack --json command: it must end as wanted and write records, the last of them its answer,
/// whose result or error this returns. It says nothing on stderr.
fn envelope(mut command: Command, want: Want, args: &[&str]) -> Value {
    let started = Instant::now();
    let ran: Ran = command.output().unwrap_or_else(|e| panic!("rack {args:?}: {e}")).into();
    let tail = last_lines(&ran.stderr, 30);
    let records: Vec<Value> =
        ran.stdout.lines().map(|l| serde_json::from_str(l).unwrap_or_else(|e| panic!("rack {args:?}: {l:?} is no record ({e}), exit {}\n{tail}", ran.code))).collect();
    let out = records.last().filter(|r| r["type"] == "result").unwrap_or_else(|| panic!("rack {args:?}: no answer, exit {}: {:?}\n{tail}", ran.code, ran.stdout));
    assert!(ran.stderr.is_empty(), "rack {args:?} said beside its records: {tail}");
    let ended_as_wanted = match want {
        Want::Exit(code) => ran.code == code,
        Want::AnyFailure => ran.code != 0,
    };
    assert!(ended_as_wanted, "rack {args:?}: exit {}, want {want:?}: {}\n{tail}", ran.code, ran.stdout);
    println!("rack {}: exit {} in {:.1?}", args.join(" "), ran.code, started.elapsed());
    let ok = out["ok"].as_bool().expect("an answer says whether it is ok");
    assert_eq!(ok, ran.code == 0, "rack {args:?}: exit {} with {}", ran.code, ran.stdout);
    out[if ok { "result" } else { "error" }].clone()
}

/// Checks that a message names no path of the sandbox, whose folder is /scratch. The path of the place, which has the project and
/// what rack keeps of it, may hold that word.
#[track_caller]
pub fn names_nothing_inside(place: &Path, told: &str) {
    assert!(!told.replace(place.to_str().unwrap(), "").contains("/scratch"), "a path inside the sandbox:\n{told}");
}

/// The last `n` lines of a text.
pub fn last_lines(s: &str, n: usize) -> String {
    let lines: Vec<&str> = s.trim_end_matches('\n').split('\n').collect();
    lines[lines.len().saturating_sub(n)..].join("\n")
}

/// A result's cans as NAME@VERSION, in its order.
pub fn cans(result: &Value) -> Vec<String> {
    let list = result["cans"].as_array().unwrap_or_else(|| panic!("no cans in {result}"));
    list.iter().map(|p| format!("{}@{}", text(&p["name"]), text(&p["version"]))).collect()
}

/// A JSON string's text.
pub fn text(v: &Value) -> &str {
    v.as_str().unwrap_or_else(|| panic!("{v} is not a string"))
}

/// The lowercase hex SHA-256 of a file.
pub fn file_sha256(path: impl AsRef<Path>) -> String {
    let path = path.as_ref();
    rack_registrytest::digest(&fs::read(path).unwrap_or_else(|e| panic!("{}: {e}", path.display())))
}

/// Every file under `dir`, by path: what Git keeps of its mode, its type and whether its owner may execute
/// it, and its SHA-256. The other bits are the umask's.
pub fn files(dir: &Path) -> BTreeMap<PathBuf, (u32, String)> {
    fn walk(root: &Path, dir: &Path, out: &mut BTreeMap<PathBuf, (u32, String)>) {
        use std::os::unix::fs::PermissionsExt;
        for entry in fs::read_dir(dir).unwrap_or_else(|e| panic!("{}: {e}", dir.display())) {
            let path = entry.unwrap().path();
            let meta = fs::symlink_metadata(&path).unwrap();
            if meta.is_dir() {
                walk(root, &path, out);
            } else {
                out.insert(path.strip_prefix(root).unwrap().to_path_buf(), (meta.permissions().mode() & 0o170100, file_sha256(&path)));
            }
        }
    }
    let mut out = BTreeMap::new();
    walk(dir, dir, &mut out);
    out
}

/// Copies files and folders into the folder `to`, which it makes.
pub fn copy_into(from: &[PathBuf], to: &Path) {
    fs::create_dir_all(to).unwrap();
    let out = Command::new("cp").arg("-R").args(from).arg(to).output().expect("cp");
    assert!(out.status.success(), "cp: {}", String::from_utf8_lossy(&out.stderr));
}

/// Replaces the one occurrence of a text in a file.
pub fn edit(file: &Path, old: &str, new: &str) {
    let data = fs::read_to_string(file).unwrap_or_else(|e| panic!("{}: {e}", file.display()));
    assert_eq!(data.matches(old).count(), 1, "{} does not hold {old:?} exactly once", file.display());
    fs::write(file, data.replacen(old, new, 1)).unwrap();
}

/// Runs git in the repository `dir`, with an identity and no configuration of the user's.
pub fn git(dir: &Path, args: &[&str]) {
    let out = Command::new("git")
        .arg("-C")
        .arg(dir)
        .args(["-c", "user.name=rack test", "-c", "user.email=test@rattlerack.test", "-c", "commit.gpgsign=false"])
        .args(args)
        .env_clear()
        .envs([("PATH", "/usr/bin:/bin"), ("HOME", "/nonexistent"), ("GIT_CONFIG_NOSYSTEM", "1"), ("GIT_CONFIG_GLOBAL", "/dev/null")])
        .output()
        .expect("git");
    assert!(out.status.success(), "git {args:?}: {}{}", String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr));
}

/// Section 11's number of repetitions of a local operation.
pub const REPETITIONS: usize = 10;

/// The 95th percentile of times by nearest rank: the ceil(0.95 n)-th smallest.
pub fn percentile95(times: &[Duration]) -> Duration {
    let mut sorted = times.to_vec();
    sorted.sort();
    sorted[(95 * sorted.len()).div_ceil(100) - 1]
}

/// Section 11's synthetic catalog: 100 cans of five releases each, scale_000 to
/// scale_099 at 1.0.0 to 1.0.4. Every release of scale_N, for N from 1 to 49, needs
/// scale_N-1 at 1.0.4, so that the graph of scale_049 is 50 cans.
pub fn scale_libraries(toolchain: &str) -> Vec<Library> {
    let mut libraries = Vec::new();
    for n in 0..100 {
        for patch in 0..5 {
            let (deps, body) = if (1..=49).contains(&n) {
                let dep = format!("scale_{:03}", n - 1);
                (BTreeMap::from([(dep.clone(), "1.0.4".to_string())]), format!("{dep}::level()"))
            } else {
                (BTreeMap::new(), patch.to_string())
            };
            libraries.push(Library {
                given: vec![],
                large: false,
                build_deps: Default::default(),
                more: Default::default(),
                name: format!("scale_{n:03}"),
                version: format!("1.0.{patch}"),
                deps,
                test_deps: Default::default(),
                const_eval: false,
                links: None,
                source: format!("//! A library of section 11's synthetic catalog.\n\n/// Its level.\n#[total]\npub fn level() -> u8 {{\n    {body}\n}}\n"),
                toolchains: vec![toolchain.into()],
                state: Status::Active,
                reason: String::new(),
                program: false,
            });
        }
    }
    libraries
}

#[cfg(test)]
mod tests {
    use super::*;

    // A gate's project may lie below a folder of the name scratch. Its own path is then no path of the sandbox, and one of the
    // sandbox's is still found, beside the project's own too.
    #[test]
    fn only_the_sandboxs_own_paths_are_named_inside() {
        let refused = |project: &str, told: &str| std::panic::catch_unwind(|| names_nothing_inside(Path::new(project), told)).is_err();
        for project in ["/home/a/wire", "/var/tmp/run/scratch/tmp/a/wire", "/scratch/a/wire"] {
            for told in ["src/lib.rt:19:1", &format!("log: {project}/cache/reports/build.log"), &format!("{project} and {project}/src/lib.rt")] {
                assert!(!refused(project, told), "{project}: {told}");
            }
            for told in ["/scratch/workspace/BUILD.bazel:9:15", &format!("{project}/src/lib.rt, see /scratch/workspace/src/lib.rt"), "--> /scratch/bazel/x"] {
                assert!(refused(project, told), "{project}: {told}");
            }
        }
    }

    #[test]
    fn percentile95_is_by_nearest_rank() {
        let ms = |n| Duration::from_millis(n);
        let ten: Vec<Duration> = (1..=10).rev().map(ms).collect();
        assert_eq!(percentile95(&ten), ms(10));
        let twenty: Vec<Duration> = (1..=20).rev().map(ms).collect();
        assert_eq!(percentile95(&twenty), ms(19));
        assert_eq!(percentile95(&[ms(7)]), ms(7));
    }

    // Section 11's envelope: 100 cans, 500 releases, and a graph of 50 cans.
    #[test]
    fn scale_catalog_has_section_11s_size() {
        let libraries = scale_libraries("0.1.0");
        let names: std::collections::BTreeSet<&str> = libraries.iter().map(|l| l.name.as_str()).collect();
        assert_eq!((names.len(), libraries.len()), (100, 500));
        let release = |name: &str, version: &str| libraries.iter().find(|l| l.name == name && l.version == version).unwrap_or_else(|| panic!("no {name}@{version}"));
        let (mut graph, mut next) = (1, release("scale_049", "1.0.4"));
        while let Some((name, version)) = next.deps.iter().next() {
            assert_eq!(next.deps.len(), 1);
            next = release(name, version);
            graph += 1;
        }
        assert_eq!(graph, 50);
    }

    #[test]
    fn a_toolchain_archives_manifest_is_read_from_its_top_folder() {
        let toolchain = rack_registrytest::SyntheticToolchain::new("0.1.0");
        assert_eq!(manifest_of(&toolchain.archive()), toolchain.manifest);
    }
}
