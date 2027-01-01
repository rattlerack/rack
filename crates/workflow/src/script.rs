//! A crate's build script, build.rt, run as Cargo runs build.rs (sections 8.2 and 8.3): outside the sandbox, in the crate's folder, with
//! the rights of the user, their variables and the network. What is checked for the registry has its scripts run in the sandbox instead ([`How`]).
//! This is the run itself, what is kept of it, and whether it still holds; [`crate::scripts`] has the scripts of a command run in their order, and `rack_project::decide_script` decides when.
//!
//! What a script wrote and said is kept in the project's home, never in the project. A build in the sandbox reads a copy.

use std::collections::BTreeMap;
use std::fs;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::process::{CommandExt, ExitStatusExt};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::{Arc, Mutex};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, SystemTime};

use rack_bazel::{Confine, GIVEN_PATH, INIT_SAID, Limits, SCRATCH_PATH, Sink, Spec, Tree, WORKSPACE_PATH, env_name, read_links};
use rack_failure::{Code, Error, Result};
use rack_project::{MANIFEST_FILE, RAN_OUT, RAN_SAID, SCRIPT_FILE, ScriptFacts, sha256};
use rack_schema::{MACOS_ARM64, Manifest};
use rack_transport::{Cancel, Running};
use serde::{Deserialize, Serialize};

use crate::kept::io_err;

/// The version of rack that runs it, which every crate of it has.
const RACK: &str = env!("CARGO_PKG_VERSION");

/// The variable that names the folder whose files are installed beside the package's programs.
pub(crate) const INSTALL_DIR: &str = "RACK_INSTALL_DIR";

/// Stands for the path of OUT_DIR in what a script said, as Rattle's rule reads it.
const OUT_DIR: &str = "@OUT_DIR@";

/// Where the libraries that a script found elsewhere on the computer lie in what a build reads as its OUT_DIR.
const LIBRARIES: &str = ".rack-libraries";

/// The names of what is kept of a script, in its folder.
const OUT: &str = "out";
const INSTALLS: &str = "install";
const FOUND: &str = "libraries";
const SAID: &str = "said";
const RECORD: &str = "record.json";
const PROGRAM: &str = "program";
const SOURCE: &str = "source";

/// The folders of the scratch that a confined script is given, beside the workspace, which has its crate's files.
const ITS_PROGRAM: &str = "script";
const ITS_OUT: &str = "script-out";
const ITS_INSTALLS: &str = "script-install";
const ITS_DOWNLOADS: &str = "script-downloads";

/// The variables by which a confined script finds what was downloaded for it, and that nothing more can be: those of the can `fetch`.
const DOWNLOADS: &str = "FETCH_DIR";
const OFFLINE: &str = "FETCH_OFFLINE";

/// The most that a confined script may leave, in all its files together. How many they may be, the sandbox bounds.
const MOST_LEFT: i64 = 1 << 30;

/// The most that the variables of a confined script may take together: the sandbox is given them in one argument, which Linux bounds at 128 KiB.
const MOST_TOLD: usize = 48 << 10;

/// The longest that a confined script may run.
const LONGEST: Duration = Duration::from_secs(2 * 60 * 60);

/// What is said of every confined script that fails, since its author has seen it pass without the sandbox.
const CONFINED: &str = "It ran in rack's sandbox, without a network and without your files, as it does at the registry";

/// How the build scripts of a command run.
#[derive(Clone, Copy)]
pub(crate) enum How<'a> {
    /// As under Cargo, with all that the user may do: for whoever builds, tests, runs or installs.
    AsTheUser,
    /// In rack's sandbox: for all that is checked for the registry, where a script is not to reach a login, another crate's files or what is
    /// said of any crate.
    Confined {
        /// The files that the crate's own script gets, where they are not all that lie in its folder.
        files: Option<&'a rack_publish::Tree>,
    },
}

/// A script's folder in the project's home, with what its last run left.
#[derive(Debug, Clone)]
pub struct Script {
    /// The crate's name.
    pub(crate) name: String,
    dir: PathBuf,
}

/// What a script was run with, as it is compared: `None` for what cannot be, which is never the same.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Record {
    rack: String,
    /// What the script is made from.
    program: String,
    /// The variables that rack set, but for how many jobs there may be.
    environment: String,
    /// Each file and folder that it named, as it named it, with a digest of what that holds.
    files: BTreeMap<String, Option<String>>,
    /// Each variable that it named, with a digest of its value. The value itself may be a secret.
    variables: BTreeMap<String, Option<String>>,
    /// The digest of all the crate's files as it started.
    crate_files: String,
    /// The digest of what it wrote and said.
    left: String,
    /// That of what it left to be installed, which no build reads.
    installs: String,
    /// It ran in the sandbox. Outside it, it may do something else, so no other command takes what it left.
    confined: bool,
}

/// Where a script runs, and with what.
pub(crate) struct Place<'a> {
    pub manifest: &'a Manifest,
    /// The programs of the package that lie in `src/bin`, by the names that they are started by.
    pub programs: Vec<String>,
    /// The crate's folder.
    pub folder: PathBuf,
    /// The toolchain's target.
    pub target: &'a str,
    pub jobs: i32,
    /// What the scripts of the crates that its own crate uses said for it, each as the variable that it finds, `DEP_Z_INCLUDE`.
    pub told: BTreeMap<String, String>,
    /// What stands for all that those scripts left: a word may be a path, whose files are not in it.
    pub rests_on: String,
    /// The folder is a can's, which rack unpacks for each run: its files are its archive's, by which the script itself is told.
    pub unpacked: bool,
}

impl Place<'_> {
    /// What Cargo sets for a build script, but for OUT_DIR.
    fn variables(&self) -> BTreeMap<String, String> {
        self.variables_in(&self.folder.to_string_lossy())
    }

    /// Those of a script that finds the crate in `folder`.
    fn variables_in(&self, folder: &str) -> BTreeMap<String, String> {
        let m = self.manifest;
        let (arch, os, vendor, env, triple) = match self.target {
            MACOS_ARM64 => ("aarch64", "macos", "apple", "", "aarch64-apple-darwin"),
            _ => ("x86_64", "linux", "unknown", "gnu", "x86_64-unknown-linux-gnu"),
        };
        let version = rack_schema::Version::of(&m.version);
        // Cargo has the numbers apart, and what makes a version a pre-release.
        let pre = rack_schema::version::bare(&m.version).split_once('-').map_or("", |(_, pre)| pre);
        let fixed = [
            ("CARGO_CFG_PANIC", "abort"),
            ("CARGO_CFG_TARGET_ARCH", arch),
            ("CARGO_CFG_TARGET_ENDIAN", "little"),
            ("CARGO_CFG_TARGET_ENV", env),
            ("CARGO_CFG_TARGET_FAMILY", "unix"),
            ("CARGO_CFG_TARGET_OS", os),
            ("CARGO_CFG_TARGET_POINTER_WIDTH", "64"),
            ("CARGO_CFG_TARGET_VENDOR", vendor),
            ("CARGO_CFG_UNIX", ""),
            ("CARGO_MANIFEST_DIR", folder),
            ("CARGO_PKG_NAME", &m.name),
            ("CARGO_PKG_VERSION", &m.version),
            ("CARGO_PKG_VERSION_PRE", pre),
            ("DEBUG", "false"),
            ("HOST", triple),
            ("OPT_LEVEL", "3"),
            ("PROFILE", "release"),
            ("TARGET", triple),
        ];
        let numbers = [("CARGO_PKG_VERSION_MAJOR", version.major), ("CARGO_PKG_VERSION_MINOR", version.minor), ("CARGO_PKG_VERSION_PATCH", version.patch)].map(|(name, n)| (name, n.to_string()));
        let links = m.links.iter().map(|library| ("CARGO_MANIFEST_LINKS".to_string(), library.clone()));
        let features = m.crate_features.iter().map(|f| (format!("CARGO_FEATURE_{}", rack_schema::in_variable(f)), "1".to_string()));
        fixed.map(|(n, v)| (n.to_string(), v.to_string())).into_iter().chain(features).chain(numbers.map(|(n, v)| (n.to_string(), v))).chain(links).chain(self.told.clone()).collect()
    }

    /// The digest of the value that a script finds in a variable, or of there being none.
    fn variable(&self, name: &str) -> Option<String> {
        let value = self.variables().remove(name).map(Into::into).or_else(|| std::env::var_os(name));
        Some(value.map_or("none".into(), |value| sha256(value.as_bytes())))
    }

    /// The path that a script means by one that it names, from the crate's folder.
    fn path(&self, named: &str) -> PathBuf {
        self.folder.join(named)
    }
}

/// A line that a script printed for rack: cargo::KEY=VALUE, or as Cargo first had it with one colon.
fn word(line: &str) -> Option<(&str, &str)> {
    line.strip_prefix("cargo::").or_else(|| line.strip_prefix("cargo:"))?.split_once('=')
}

/// The keys of `cargo::`. With one colon, a key that is none of these is the script's own.
const KEYS: [&str; 19] = [
    "rustc-link-lib", "rustc-link-search", "rustc-flags", "rustc-link-arg", "rustc-link-arg-bins", "rustc-link-arg-tests", "rustc-link-arg-examples", "rustc-link-arg-benches",
    "rustc-link-arg-bin", "rustc-link-arg-cdylib", "rustc-cdylib-link-arg",
    "rustc-env", "rustc-cfg", "rustc-check-cfg", "metadata", "rerun-if-changed", "rerun-if-env-changed", "warning", "error",
];

/// The values that a script gave a key, in their order.
fn values<'a>(said: &'a str, key: &'a str) -> impl Iterator<Item = &'a str> {
    said.lines().filter_map(word).filter(move |(k, _)| *k == key).map(|(_, value)| value)
}

/// The first line with two colons that no key begins.
fn unknown(said: &str) -> Option<&str> {
    said.lines().find(|line| line.starts_with("cargo::") && !word(line).is_some_and(|(key, value)| KEYS.contains(&key) && (!matches!(key, "metadata" | "rustc-env" | "rustc-link-arg-bin") || value.contains('='))))
}

/// What a script said for the scripts above its crate: a key and a value by `cargo::metadata=KEY=VALUE`, or as Cargo first had it, by
/// `cargo:KEY=VALUE` with a key of its own.
fn metadata(line: &str) -> Option<(&str, &str)> {
    match word(line)? {
        ("metadata", said) => said.split_once('='),
        (key, value) => (!line.starts_with("cargo::") && !KEYS.contains(&key)).then_some((key, value)),
    }
}

/// A library that `rustc-link-lib` names, KIND:MODIFIERS=NAME:RENAME: its name, and whether that is the whole name of its file, if it is a static one.
fn static_library(value: &str) -> Option<(&str, bool)> {
    let (kind, name) = value.split_once('=')?;
    let (kind, modifiers) = kind.split_once(':').unwrap_or((kind, ""));
    (kind == "static").then(|| (name.split(':').next().unwrap_or(name), modifiers.split(',').any(|m| m == "+verbatim")))
}

/// What a script said, with the words that Rattle's rules do not have put in those that they do.
fn in_plain_words(m: &Manifest, programs: &[String], said: &str) -> Result<String> {
    let mut lines = Vec::new();
    for line in said.lines() {
        match word(line) {
            Some(("rustc-flags", flags)) => {
                let mut words = flags.split_whitespace();
                while let Some(flag) = words.next() {
                    let key = match flag.get(..2) {
                        Some("-l") => "rustc-link-lib",
                        Some("-L") => "rustc-link-search",
                        _ => return Err(refused(&m.name, format!("gives an option in `rustc-flags` that is neither -l nor -L: {flag}"))),
                    };
                    let value = Some(&flag[2..]).filter(|v| !v.is_empty()).or_else(|| words.next()).ok_or_else(|| refused(&m.name, format!("gives {flag} in `rustc-flags` and nothing after it")))?;
                    lines.push(format!("cargo::{key}={value}"));
                }
            }
            Some(("rustc-link-arg-bin", value)) => match value.split_once('=') {
                // Which of the programs takes it is told as each is built, by the name of its crate.
                Some((program, _)) if !programs.is_empty() && (program == m.name || programs.iter().any(|p| p == program)) => lines.push(format!("cargo::rustc-link-arg-bin={}", value.replacen(program, &program.replace('-', "_"), 1))),
                Some((program, option)) if m.kind == "bin" && program == m.name => lines.push(format!("cargo::rustc-link-arg-bins={option}")),
                Some((program, _)) => {
                    let kind = if m.kind == "bin" { "program" } else { "library" };
                    return Err(refused(&m.name, format!("gives an option to the program `{program}` ({line}), and its crate is the {kind} `{}`", m.name)));
                }
                None => return Err(refused(&m.name, format!("printed a line that rack does not know: {line}"))),
            },
            Some(("rustc-link-arg-cdylib" | "rustc-cdylib-link-arg", _)) => lines.push(format!("cargo::warning=rack makes no shared library, so this changes nothing: {line}")),
            Some(("metadata", _)) if m.links.is_none() => {
                lines.push(line.to_string());
                lines.push(format!("cargo::warning=no other script is told of this, since rack.toml has no `links` with the library that the crate brings: {line}"));
            }
            Some(("rustc-link-arg-tests", option)) => lines.push(format!("cargo::warning=rack cannot give the tests alone an option for the linker, so this changes nothing: {line}. The program and the tests both take `cargo::rustc-link-arg={option}`")),
            _ => lines.push(line.to_string()),
        }
    }
    Ok(lines.iter().map(|line| format!("{line}\n")).collect())
}

/// Whether a folder is of the system's, which a build in the sandbox sees where it is. Of /usr and /Library a Mac's shows only what is Apple's.
pub(crate) fn lies_in_the_system(folder: &Path, target: &str) -> bool {
    let system: &[&str] = if target == MACOS_ARM64 { &["/usr/lib", "/System", "/Library/Developer/CommandLineTools"] } else { &["/usr", "/lib", "/lib64"] };
    system.iter().any(|of| folder.starts_with(of))
}

/// The names of the libraries that a script asks for, but for a Mac's frameworks.
fn libraries(said: &str) -> Vec<&str> {
    let name = |word: &'_ str| -> usize { word.split_once('=').map_or(0, |(kind, _)| kind.len() + 1) };
    values(said, "rustc-link-lib").filter(|word| !word.starts_with("framework=")).map(|word| &word[name(word)..]).map(|name| name.split_once(':').map_or(name, |(name, _)| name)).collect()
}

fn refused(name: &str, why: impl std::fmt::Display) -> Error {
    Error::new(Code::BuildFailed, format!("the build script of {name} {why}")).with("file", SCRIPT_FILE)
}

/// Every file below `top`, by its path there, with its real path: a link in it is followed as long as it stays inside. One that
/// leads out would have a build read what nothing says has changed.
fn files_below(name: &str, place: &str, top: &Path) -> Result<BTreeMap<String, PathBuf>> {
    fn walk((name, place): (&str, &str), top: &Path, dir: &Path, rel: &str, open: &mut Vec<PathBuf>, out: &mut BTreeMap<String, PathBuf>) -> Result<()> {
        for e in fs::read_dir(dir).map_err(io_err("cannot read", dir))? {
            let e = e.map_err(io_err("cannot read", dir))?;
            let Ok(file) = e.file_name().into_string() else { return Err(refused(name, format!("left a file in {place} whose name is not UTF-8: {}", e.path().display()))) };
            let at = if rel.is_empty() { file.clone() } else { format!("{rel}/{file}") };
            // What is to be installed is nothing to Bazel, and may have any name.
            if place == "OUT_DIR" && (file.contains([':', '\\']) || file.chars().any(char::is_control)) {
                return Err(refused(name, format!("left a file in {place} whose name Bazel cannot read, since it has a colon, a backslash or a control character: {at:?}")));
            }
            let link = e.file_type().map_err(io_err("cannot read", &e.path()))?.is_symlink();
            let real = fs::canonicalize(e.path()).map_err(|_| refused(name, format!("left a link in {place} that leads nowhere: {at}")))?;
            if link && !real.starts_with(top) {
                return Err(refused(name, format!("left a link in {place} that leads out of it: {at} leads to {}. Copy the file instead", real.display())));
            }
            let kind = fs::metadata(&real).map_err(io_err("cannot read", &real))?;
            if kind.is_dir() {
                if open.contains(&real) {
                    return Err(refused(name, format!("left a link in {place} that leads to a folder that it lies in: {at}")));
                }
                open.push(real.clone());
                walk((name, place), top, &real, &at, open, out)?;
                open.pop();
            } else if kind.is_file() {
                out.insert(at, real);
            } else {
                return Err(refused(name, format!("left something in {place} that is no file: {at}")));
            }
        }
        Ok(())
    }
    let mut out = BTreeMap::new();
    walk((name, place), top, top, "", &mut vec![top.to_path_buf()], &mut out)?;
    Ok(out)
}

/// A digest of what a file or a whole folder holds, with the time of the last change in it. None where it is not there, or is
/// neither.
pub(crate) fn digest(path: &Path) -> Option<(String, SystemTime)> {
    fn walk(path: &Path, open: &mut Vec<PathBuf>) -> Option<(String, SystemTime)> {
        let meta = fs::metadata(path).ok()?;
        let mut newest = meta.modified().ok()?;
        if meta.is_file() {
            return Some((crate::kept::hash(path).ok()?, newest));
        }
        let real = fs::canonicalize(path).ok().filter(|real| meta.is_dir() && !open.contains(real))?;
        open.push(real);
        let mut entries: Vec<_> = fs::read_dir(path).ok()?.collect::<std::io::Result<_>>().ok()?;
        entries.sort_by_key(|e| e.file_name());
        let mut text = String::from("folder\n");
        for e in entries {
            // A link that leads nowhere is known by where it leads.
            let (held, changed) = match (walk(&e.path(), open), fs::read_link(e.path())) {
                (Some(held), _) => held,
                (None, Ok(to)) => (format!("link {}", sha256(to.as_os_str().as_bytes())), newest),
                (None, Err(_)) => return None,
            };
            newest = newest.max(changed);
            text.push_str(&format!("{} {held}\n", sha256(e.file_name().as_bytes())));
        }
        open.pop();
        Some((sha256(text.as_bytes()), newest))
    }
    walk(path, &mut vec![])
}

/// A digest of all the files of the crate in `dir`: not of what is hidden, such as .git, nor of a folder with a rack.toml of its
/// own, which is another crate.
fn crate_files(dir: &Path) -> Result<String> {
    fn walk(top: &Path, dir: &Path, text: &mut String) -> Result<()> {
        let mut entries: Vec<_> = fs::read_dir(dir).and_then(|d| d.collect::<std::io::Result<_>>()).map_err(io_err("cannot read", dir))?;
        entries.sort_by_key(|e: &fs::DirEntry| e.file_name());
        for e in entries.iter().filter(|e| !e.file_name().as_bytes().starts_with(b".")) {
            let (path, kind) = (e.path(), e.file_type().map_err(io_err("cannot read", &e.path()))?);
            let held = if kind.is_dir() {
                if !path.join(MANIFEST_FILE).exists() {
                    walk(top, &path, text)?;
                }
                continue;
            } else if kind.is_file() {
                crate::kept::hash(&path).map_err(io_err("cannot read", &path))?
            } else if kind.is_symlink() {
                sha256(fs::read_link(&path).map_err(io_err("cannot read", &path))?.as_os_str().as_bytes())
            } else {
                continue;
            };
            let rel = path.strip_prefix(top).expect("a walked path lies under its top");
            text.push_str(&format!("{} {held}\n", sha256(rel.as_os_str().as_bytes())));
        }
        Ok(())
    }
    let mut text = String::new();
    walk(dir, dir, &mut text)?;
    Ok(sha256(text.as_bytes()))
}

/// What a script runs as: a process group of its own, so that ending it ends all that it started.
struct Group {
    id: i32,
    ended: AtomicBool,
}

impl Group {
    fn signal(&self, signal: i32) {
        if !self.ended.load(Ordering::SeqCst) {
            // SAFETY: kill reads no memory. The group is this script's own: its leader is a child that is not waited for yet, so
            // no other process can have the number.
            unsafe { libc::kill(-self.id, signal) };
        }
    }
}

impl Running for Group {
    fn interrupt(&self) -> bool {
        false
    }

    fn freeze(&self, frozen: bool) {
        self.signal(if frozen { libc::SIGSTOP } else { libc::SIGCONT });
    }
}

/// More than a tick of the clock by which file systems mark changes, which is at most 10 ms.
const TICK: Duration = Duration::from_millis(20);

/// How long a script that is told to end has for it.
const GRACE: Duration = Duration::from_secs(2);

impl Script {
    fn at(&self, name: &str) -> PathBuf {
        self.dir.join(name)
    }

    /// Where the files of a can lie for its script: always the same path, since a script may print it.
    pub(crate) fn source(&self) -> PathBuf {
        self.at(SOURCE)
    }

    pub(crate) fn clear_source(&self) -> Result<()> {
        rack_project::ensure_private_dir(&self.dir)?;
        rack_project::remove_tree(&self.source()).map_err(io_err("cannot replace", &self.source()))
    }

    /// Whether what it left is there.
    pub(crate) fn has_run(&self) -> bool {
        self.record().is_some()
    }

    fn record(&self) -> Option<Record> {
        serde_json::from_slice(&fs::read(self.at(RECORD)).ok()?).ok()
    }

    /// What it said, for a build to read.
    fn said(&self) -> Result<String> {
        fs::read_to_string(self.at(SAID)).map_err(io_err("cannot read", &self.at(SAID)))
    }

    /// The files that a build reads as its OUT_DIR, by path there: those that it wrote, and the libraries that it found.
    fn files(&self) -> Result<BTreeMap<String, PathBuf>> {
        let real = |path: PathBuf| fs::canonicalize(&path).map_err(io_err("cannot read", &path));
        let mut files = files_below(&self.name, "OUT_DIR", &real(self.at(OUT))?)?;
        files.extend(files_below(&self.name, "OUT_DIR", &real(self.at(FOUND))?)?.into_iter().map(|(at, path)| (format!("{LIBRARIES}/{at}"), path)));
        Ok(files)
    }

    /// Gives `each` all that a crate's source may take of what it left: what it said, and the files that it wrote, by path.
    pub(crate) fn each_left(&self, each: &mut dyn FnMut(&[u8])) -> Result<()> {
        each(self.said()?.as_bytes());
        for (at, path) in self.files()? {
            each(at.as_bytes());
            each(&fs::read(&path).map_err(io_err("cannot read", &path))?);
        }
        Ok(())
    }

    /// The files that it left to be installed, by path there.
    pub(crate) fn installs(&self) -> Result<BTreeMap<String, PathBuf>> {
        let at = self.at(INSTALLS);
        files_below(&self.name, INSTALL_DIR, &fs::canonicalize(&at).map_err(io_err("cannot read", &at))?)
    }

    /// A digest of those, and of which can be started.
    fn installs_digest(&self) -> Result<String> {
        use std::os::unix::fs::PermissionsExt;
        let mut text = String::new();
        for (at, path) in self.installs()? {
            let mode = fs::metadata(&path).map_err(io_err("cannot read", &path))?.permissions().mode();
            text.push_str(&format!("{at} {} {}\n", mode & 0o111 != 0, crate::kept::hash(&path).map_err(io_err("cannot read", &path))?));
        }
        Ok(sha256(text.as_bytes()))
    }

    /// A digest of what it wrote and said, which stands for that in what a build is made from.
    pub(crate) fn left(&self) -> Result<String> {
        let mut text = format!("{}\n", sha256(self.said()?.as_bytes()));
        for (at, path) in self.files()? {
            text.push_str(&format!("{at} {}\n", crate::kept::hash(&path).map_err(io_err("cannot read", &path))?));
        }
        Ok(sha256(text.as_bytes()))
    }

    /// The program of the script, if the one that is there was made from `program`. Beside it lies a library on a Mac.
    pub(crate) fn program(&self, program: &str) -> Option<PathBuf> {
        let at = self.at(PROGRAM);
        (fs::read_to_string(at.join("made-from")).ok()? == program).then(|| at.join(PROGRAM)).filter(|p| p.is_file())
    }

    /// Keeps the program that was made from `program`: these files, the first of them the program itself.
    pub(crate) fn keep_program(&self, program: &str, files: &[PathBuf]) -> Result<()> {
        let at = self.at(PROGRAM);
        rack_project::remove_tree(&at).map_err(io_err("cannot replace", &at))?;
        rack_project::ensure_private_dir(&at)?;
        for (i, from) in files.iter().enumerate() {
            let data = fs::read(from).map_err(io_err("cannot read", from))?;
            let name = if i == 0 { PROGRAM.into() } else { from.file_name().unwrap_or_default().to_string_lossy().into_owned() };
            rack_project::write_file_atomic(&at.join(name), &data, 0o700)?;
        }
        rack_project::write_file_atomic(&at.join("made-from"), program.as_bytes(), 0o600)
    }

    /// How its last run compares with one now, of a script that is made from `program`.
    pub(crate) fn facts(&self, place: &Place, program: &str) -> Result<ScriptFacts> {
        let Some(r) = self.record().filter(|r| !r.confined) else {
            return Ok(ScriptFacts { recorded: false, rack: false, program: false, environment: false, named: false, files: false, variables: false, crate_files: false, intact: false });
        };
        let named = !r.files.is_empty() || !r.variables.is_empty();
        Ok(ScriptFacts {
            recorded: true,
            rack: r.rack == RACK,
            program: r.program == program,
            environment: r.environment == environment(place),
            named,
            files: r.files.iter().all(|(file, was)| was.is_some() && digest(&place.path(file)).map(|(now, _)| now) == *was),
            variables: r.variables.iter().all(|(name, was)| was.is_some() && place.variable(name) == *was),
            // It rests on all of them only where it named nothing, and there may be many.
            crate_files: named || place.unpacked || r.crate_files == crate_files(&place.folder)?,
            intact: self.left().is_ok_and(|now| now == r.left) && self.installs_digest().is_ok_and(|now| now == r.installs),
        })
    }

    /// Runs the script `program` here, and keeps what it wrote and said. What was on record of it is gone before it starts, so
    /// that a run which fails or is ended leaves none.
    pub(crate) fn run(&self, cancel: &Cancel, place: &Place, made_from: &str, program: &Path, empties: bool) -> Result<()> {
        self.clear(empties)?;
        // Its real path, since a script may print that.
        let out = fs::canonicalize(self.at(OUT)).map_err(io_err("cannot read", &self.at(OUT)))?;
        let (crate_files, started) = (crate_files(&place.folder)?, SystemTime::now());
        let said = self.start(cancel, place, program, &out)?;
        files_below(&self.name, "OUT_DIR", &out)?;
        self.installs()?;
        let elsewhere = |folder: &str| Ok(fs::canonicalize(place.path(folder)).ok().filter(|dir| !lies_in_the_system(dir, place.target)));
        let said = self.find_libraries(&elsewhere, &in_plain_words(place.manifest, &place.programs, &said)?)?;
        rack_project::write_file_atomic(&self.at(SAID), said.as_bytes(), 0o600)?;
        // What changed while it ran may have changed after it was read. A file system marks changes by a clock that runs behind by up to
        // a tick, so what seems to have changed within one before the start may have changed after it.
        let before = started - TICK;
        let files = values(&said, "rerun-if-changed").map(|file| {
            let file = file.replace(OUT_DIR, &out.to_string_lossy());
            // What rack unpacked for this run is new, and is the archive's.
            let is_new = place.unpacked && place.path(&file).starts_with(&place.folder);
            let held = digest(&place.path(&file)).filter(|(_, changed)| is_new || *changed < before);
            (file, held.map(|(held, _)| held))
        });
        let record = Record {
            rack: RACK.into(),
            program: made_from.into(),
            environment: environment(place),
            files: files.collect(),
            variables: values(&said, "rerun-if-env-changed").map(|name| (name.to_string(), place.variable(name))).collect(),
            crate_files,
            left: self.left()?,
            installs: self.installs_digest()?,
            confined: false,
        };
        self.keep_record(&record)
    }

    fn keep_record(&self, record: &Record) -> Result<()> {
        let data = serde_json::to_vec(record).map_err(|e| Error::wrap(Code::Internal, e, "cannot write what a build script ran with"))?;
        rack_project::write_file_atomic(&self.at(RECORD), &data, 0o600)
    }

    /// Takes away what the last run left, before another: what is in OUT_DIR only where that is to be emptied.
    fn clear(&self, empties: bool) -> Result<()> {
        rack_project::ensure_private_dir(&self.dir)?;
        let gone = |path: PathBuf| rack_project::remove_tree(&path).map_err(io_err("cannot replace", &path));
        gone(self.at(RECORD))?;
        gone(self.at(FOUND))?;
        // All that is in it is installed: a file of an earlier run is not to be.
        gone(self.at(INSTALLS))?;
        if empties {
            gone(self.at(OUT))?;
        }
        for dir in [OUT, FOUND, INSTALLS] {
            rack_project::ensure_private_dir(&self.at(dir))?;
        }
        Ok(())
    }

    /// Lays the crate's files where a confined script takes them from: those of `files`, or all of the crate in `folder`, but for what is hidden
    /// and other crates.
    pub(crate) fn lay_source(&self, folder: &Path, files: Option<&rack_publish::Tree>) -> Result<()> {
        fn copy(from: &Path, to: &Path) -> Result<()> {
            fs::create_dir_all(to).map_err(io_err("cannot make", to))?;
            for e in fs::read_dir(from).map_err(io_err("cannot read", from))? {
                let e = e.map_err(io_err("cannot read", from))?;
                let (path, kind) = (e.path(), e.file_type().map_err(io_err("cannot read", &e.path()))?);
                if e.file_name().as_bytes().starts_with(b".") || kind.is_dir() && path.join(MANIFEST_FILE).exists() {
                    continue;
                }
                if kind.is_dir() {
                    copy(&path, &to.join(e.file_name()))?;
                } else if kind.is_file() {
                    fs::copy(&path, to.join(e.file_name())).map_err(io_err("cannot copy", &path))?;
                }
            }
            Ok(())
        }
        self.clear_source()?;
        let Some(tree) = files else { return copy(folder, &self.source()) };
        for f in &tree.files {
            let to = self.source().join(&f.path);
            let parent = to.parent().expect("a file lies in a folder");
            fs::create_dir_all(parent).map_err(io_err("cannot make", parent))?;
            fs::write(&to, &f.data).map_err(io_err("cannot write", &to))?;
        }
        Ok(())
    }

    /// Runs the script `program` in the sandbox `s`, among the files that lie in [`Script::source`], and keeps what it wrote and said as
    /// [`Script::run`] does. It sees the system's programs and libraries, those files, what was downloaded for it, and what the scripts `below` left,
    /// whose crates its own uses. It writes to the sandbox's scratch alone, of which its OUT_DIR and what is to be installed are taken: plain files, so
    /// many and so large at the most.
    pub(crate) fn run_confined(&self, e: &crate::Env, s: &dyn Confine, place: &Place, made_from: &str, program: &Path, below: &[&Script]) -> Result<()> {
        self.clear(true)?;
        let work = crate::archive::temp_dir(&self.dir, "confined-")?;
        let ran = self.run_in(e, s, place, made_from, program, below, &work);
        rack_project::remove_tree(&work).map_err(io_err("cannot remove", &work))?;
        ran
    }

    /// [`Script::run_confined`], with a new folder for what is there only while it runs.
    #[allow(clippy::too_many_arguments)]
    fn run_in(&self, e: &crate::Env, s: &dyn Confine, place: &Place, made_from: &str, program: &Path, below: &[&Script], work: &Path) -> Result<()> {
        let inside = |path: &str| format!("{}{path}", s.root());
        let (its_crate, out) = (inside(WORKSPACE_PATH), inside(&format!("{SCRATCH_PATH}/{ITS_OUT}")));
        let (empty, export) = (work.join("empty"), work.join("export"));
        rack_project::ensure_private_dir(&empty)?;
        let whole = |path: &Path| fs::canonicalize(path).map_err(io_err("cannot read", path));

        let mut env = place.variables_in(&its_crate);
        env.extend([
            ("NUM_JOBS".to_string(), place.jobs.to_string()),
            ("OUT_DIR".into(), out.clone()),
            (INSTALL_DIR.into(), inside(&format!("{SCRATCH_PATH}/{ITS_INSTALLS}"))),
            (DOWNLOADS.into(), inside(&format!("{SCRATCH_PATH}/{ITS_DOWNLOADS}"))),
            (OFFLINE.into(), "1".into()),
        ]);
        if let Some(name) = env.keys().find(|name| !env_name(name)) {
            return Err(self.refused_confined(format!("cannot be given the variable {name:?}, by which a script below tells it something: a name has at most 64 characters, of A to Z, 0 to 9 and _")));
        }
        if serde_json::to_string(&env).map_or(usize::MAX, |text| text.len()) > MOST_TOLD {
            return Err(self.refused_confined(format!("is told more than {} KiB by the scripts below it", MOST_TOLD >> 10)));
        }
        let given = |name: &str| format!("{GIVEN_PATH}/{name}");
        let mut folders = BTreeMap::from([
            ("empty".to_string(), whole(&empty)?),
            ("program".into(), whole(program.parent().expect("a program lies in a folder"))?),
        ]);
        let mut copies = BTreeMap::from([(ITS_PROGRAM, "program"), (ITS_OUT, "empty"), (ITS_INSTALLS, "empty"), (ITS_DOWNLOADS, "empty")]);
        if let Some(dir) = e.downloads {
            folders.insert("downloads".into(), whole(dir)?);
            copies.insert(ITS_DOWNLOADS, "downloads");
        }
        // Where a path of the script's leads on this computer.
        let mut hosts = vec![(its_crate, whole(&self.source())?)];
        for other in below {
            for (name, dir) in [(other.left_given(), other.at(OUT)), (other.source_given(), other.source())] {
                hosts.push((inside(&given(&name)), whole(&dir)?));
                folders.insert(name, whole(&dir)?);
            }
        }
        let (printed, errors) = (Arc::new(Mutex::new(Vec::<u8>::new())), Arc::new(Mutex::new(Vec::<u8>::new())));
        let limits = Limits { timeout: Some(e.limits.timeout.map_or(LONGEST, |most| most.min(LONGEST))), ..e.limits };
        let spec = Spec {
            input: Some(whole(&self.source())?),
            given: folders,
            copies: copies.into_iter().map(|(to, from)| (to.to_string(), given(from))).collect(),
            command: vec![inside(&format!("{SCRATCH_PATH}/{ITS_PROGRAM}/{PROGRAM}"))],
            env,
            trees: [ITS_OUT, ITS_INSTALLS].map(|path| Tree { path: path.into(), always: false }).into(),
            export_dir: Some(export.clone()),
            export_bytes: Some(MOST_LEFT),
            stdout: Some(printed.clone() as Sink),
            stderr: Some(errors.clone() as Sink),
            limits,
            watch_room: true,
            ..Spec::default()
        };
        let ran = s.run(e.cancel, &spec);
        let text = |sink: &Arc<Mutex<Vec<u8>>>| String::from_utf8_lossy(&sink.lock().expect("a sink never panics")).into_owned();
        let (printed, errors) = (text(&printed), text(&errors));
        let ran = match ran {
            Err(why) if why.code == Code::Integrity => return Err(self.refused_confined(format!("left files that rack does not take: {why}"))),
            ran => ran?,
        };
        let what = format!("the build script of {}", self.name);
        if ran.cancelled {
            return Err(Error::new(Code::Cancelled, format!("{what} was cancelled")));
        }
        // How long it runs and how much it prints is its own; what memory there is, is the computer's.
        if ran.timed_out || ran.output_exceeded {
            return Err(self.refused_confined(format!("was ended: {}", ran.ended().unwrap_or_default())));
        }
        if let Some(err) = ran.watchdog_ended(&what, &limits).or_else(|| ran.limit_reached(&what, &limits, place.jobs, &errors)) {
            return Err(err);
        }
        if ran.init_failed {
            let why = errors.lines().rev().find_map(|line| line.strip_prefix(INIT_SAID)).unwrap_or("its sandbox does not say why");
            return Err(match why.strip_prefix("cannot export: ") {
                Some(why) => self.refused_confined(format!("left files that rack does not take: {why}")),
                None => Error::new(Code::Io, format!("{what} was not run: {why}")),
            });
        }
        let end = if ran.exit_code > 128 { (None, Some(ran.exit_code - 128)) } else { (Some(ran.exit_code), None) };
        let said = self.judged(end, &printed, &errors, &out).map_err(|err| Error { message: format!("{}. {CONFINED}", err.message.trim_end_matches('.')), ..err })?;
        for (from, to, place) in [(ITS_OUT, OUT, "OUT_DIR"), (ITS_INSTALLS, INSTALLS, INSTALL_DIR)] {
            // In the scratch a link is followed as rack takes the files. One to the crate's own files is told apart, and is none that it wrote.
            if let Some(at) = read_links(&export, from)?.keys().next() {
                return Err(self.refused_confined(format!("left a link in {place} that leads out of it: {at}. Copy the file instead")));
            }
            let (left, to) = (export.join("trees").join(from), self.at(to));
            if left.exists() {
                rack_project::remove_tree(&to).map_err(io_err("cannot replace", &to))?;
                fs::rename(&left, &to).map_err(io_err("cannot keep", &to))?;
            }
        }
        files_below(&self.name, "OUT_DIR", &whole(&self.at(OUT))?)?;
        self.installs()?;
        let said = self.find_libraries(&|folder| self.within(&hosts, place, folder), &in_plain_words(place.manifest, &place.programs, &said)?)?;
        rack_project::write_file_atomic(&self.at(SAID), said.as_bytes(), 0o600)?;
        // No later run is spared by this one, so what it named is not compared.
        self.keep_record(&Record {
            rack: RACK.into(),
            program: made_from.into(),
            environment: environment(place),
            files: BTreeMap::new(),
            variables: BTreeMap::new(),
            crate_files: String::new(),
            left: self.left()?,
            installs: self.installs_digest()?,
            confined: true,
        })
    }

    /// The folder of this computer that a confined script means by one that it has libraries looked for in; none where a build finds it itself.
    /// rack copies from there with the user's rights, so it takes only what the script itself could read: any other is refused.
    fn within(&self, hosts: &[(String, PathBuf)], place: &Place, folder: &str) -> Result<Option<PathBuf>> {
        let refuse = || self.refused_confined(format!("has libraries looked for in {folder}, which is no folder of its crate, of its OUT_DIR or of the system"));
        // Relative to the crate's own folder, which is the first.
        let named = Path::new(&hosts[0].0).join(folder);
        let climbs = named.components().any(|c| c == std::path::Component::ParentDir);
        for (its, host) in hosts {
            let Ok(rest) = named.strip_prefix(its) else { continue };
            return match fs::canonicalize(host.join(rest)) {
                Ok(real) if real.starts_with(host) => Ok(Some(real)),
                Err(_) if !climbs => Ok(None),
                _ => Err(refuse()),
            };
        }
        let real = fs::canonicalize(&named).ok();
        let in_the_system = real.as_deref().map_or(!climbs && lies_in_the_system(&named, place.target), |real| lies_in_the_system(real, place.target));
        if in_the_system { Ok(None) } else { Err(refuse()) }
    }

    /// Why a confined script is refused.
    fn refused_confined(&self, why: impl std::fmt::Display) -> Error {
        refused(&self.name, format!("{why}. {CONFINED}"))
    }

    /// The name of the folder by which a confined script above finds this one's OUT_DIR, and of that with its crate's files.
    fn left_given(&self) -> String {
        format!("left-{}", self.name)
    }

    fn source_given(&self) -> String {
        format!("crate-{}", self.name)
    }

    /// What it said for the scripts above its crate, which run confined in a sandbox with this root as it did: each path as they find it.
    pub(crate) fn words_confined(&self, root: &str) -> Result<Vec<(String, String)>> {
        let given = |name: String| format!("{root}{GIVEN_PATH}/{name}");
        let of_crate = format!("{root}{WORKSPACE_PATH}");
        Ok(self.words_with(&given(self.left_given()))?.into_iter().map(|(key, value)| (key, value.replace(&of_crate, &given(self.source_given())))).collect())
    }

    /// Starts it and waits for its end. It returns what it said, with [`OUT_DIR`] for the path of `out`. Its output goes to files,
    /// since a program that it leaves running may keep a pipe open.
    fn start(&self, cancel: &Cancel, place: &Place, program: &Path, out: &Path) -> Result<String> {
        let output = |name: &str| {
            let at = self.at(name);
            fs::File::create(&at).map_err(io_err("cannot write", &at)).map(|file| (at, file))
        };
        let ((printed, stdout), (errors, stderr)) = (output("printed")?, output("errors")?);
        let installs = fs::canonicalize(self.at(INSTALLS)).map_err(io_err("cannot read", &self.at(INSTALLS)))?;
        let mut command = Command::new(program);
        command.current_dir(&place.folder).envs(place.variables()).env("NUM_JOBS", place.jobs.to_string()).env("OUT_DIR", out).env(INSTALL_DIR, installs);
        command.stdin(Stdio::null()).stdout(stdout).stderr(stderr).process_group(0);
        let cancelled = || Error::new(Code::Cancelled, format!("the build script of {} was cancelled", self.name));
        if cancel.is_cancelled() {
            return Err(cancelled());
        }
        let mut tries = 0;
        let mut child = loop {
            match command.spawn() {
                // Another program that this process starts at the same moment holds the file open, as it was written, until it has begun.
                Err(e) if e.kind() == std::io::ErrorKind::ExecutableFileBusy && tries < 100 => tries += 1,
                started => break started.map_err(|e| Error::wrap(Code::Io, e, format!("cannot start the build script of {}", self.name)))?,
            }
            std::thread::sleep(Duration::from_millis(10));
        };
        let group = Arc::new(Group { id: child.id() as i32, ended: AtomicBool::new(false) });
        let known = cancel.runs(group.clone());
        let mut told: Option<std::time::Instant> = None;
        let status = loop {
            // Looked at, not waited for: until it is, its number is nobody else's.
            if has_ended(group.id) {
                if told.is_some() {
                    group.signal(libc::SIGKILL);
                }
                group.ended.store(true, Ordering::SeqCst);
                break child.wait().map_err(|e| Error::wrap(Code::Io, e, format!("cannot wait for the build script of {}", self.name)))?;
            }
            match told {
                None if cancel.is_cancelled() => {
                    group.signal(libc::SIGTERM);
                    group.signal(libc::SIGCONT);
                    told = Some(std::time::Instant::now());
                }
                Some(at) if at.elapsed() > GRACE => group.signal(libc::SIGKILL),
                _ => {}
            }
            std::thread::sleep(Duration::from_millis(10));
        };
        drop(known);
        if cancel.is_cancelled() {
            return Err(cancelled());
        }
        let read = |at: &Path| fs::read(at).map_err(io_err("cannot read", at)).map(|data| String::from_utf8_lossy(&data).into_owned());
        self.judged((status.code(), status.signal()), &read(&printed)?, &read(&errors)?, &out.to_string_lossy())
    }

    /// What a script said, with [`OUT_DIR`] for the path `out`, if it ended well: with this status, or by this signal.
    fn judged(&self, end: (Option<i32>, Option<i32>), printed: &str, errors: &str, out: &str) -> Result<String> {
        let said = printed.replace(out, OUT_DIR);
        let how = match end {
            (Some(0), _) => values(&said, "error").next().map(|_| "says that it cannot go on".to_string()).or_else(|| unknown(&said).map(|line| format!("printed a line that rack does not know: {line}"))),
            (Some(code), _) => Some(format!("failed, with status {code}")),
            // How a program of Rattle's ends itself: Rattle's runner of tests has the same words for these.
            (None, Some(libc::SIGILL)) => Some("panicked".to_string()),
            (None, Some(libc::SIGTRAP)) => Some("ran out of room".to_string()),
            (None, signal) => Some(format!("was ended by signal {}", signal.unwrap_or_default())),
        };
        let Some(how) = how else { return Ok(said) };
        let told: Vec<&str> = values(&said, "error").collect();
        let e = refused(&self.name, if told.is_empty() { how } else { format!("{how}: {}", told.join("; ")) });
        let all: Vec<&str> = [printed.trim_end(), errors.trim_end()].into_iter().filter(|text| !text.is_empty()).collect();
        Err(if all.is_empty() { e.hint("it printed nothing") } else { e.with("diagnostics", rack_bazel::excerpt(&all.join("\n"))) })
    }

    /// Copies the libraries that it names and that lie elsewhere on the computer, where a build in the sandbox does not see them, and
    /// has what it said lead to the copies. Those of the system are there too. `elsewhere` gives the folder to copy from by the one that it named, or
    /// none where the build is to look for itself.
    fn find_libraries(&self, elsewhere: &dyn Fn(&str) -> Result<Option<PathBuf>>, said: &str) -> Result<String> {
        let wanted = libraries(said);
        let mut lines = Vec::new();
        for (i, line) in said.lines().enumerate() {
            let Some((_, value)) = word(line).filter(|(key, _)| *key == "rustc-link-search") else {
                lines.push(line.to_string());
                continue;
            };
            let (kind, folder) = value.split_once('=').unwrap_or(("all", value));
            let there = if folder.starts_with(OUT_DIR) || matches!(kind, "framework" | "crate" | "dependency") { None } else { elsewhere(folder)? };
            let Some(there) = there else {
                lines.push(line.to_string());
                continue;
            };
            let copies = self.at(FOUND).join(i.to_string());
            for file in wanted.iter().flat_map(|name| [name.to_string(), format!("lib{name}.a"), format!("lib{name}.so"), format!("lib{name}.dylib"), format!("lib{name}.tbd")]) {
                let from = there.join(&file);
                if !file.contains('/') && from.is_file() {
                    rack_project::ensure_private_dir(&copies)?;
                    fs::copy(&from, copies.join(&file)).map_err(io_err("cannot copy", &from))?;
                }
            }
            lines.push(format!("cargo::rustc-link-search={kind}={OUT_DIR}/{LIBRARIES}/{i}"));
        }
        Ok(lines.iter().map(|line| format!("{line}\n")).collect())
    }

    /// What it said for the crate `name` of its package: the options for the linker that are this program's, and, where the crate has no foreign
    /// code, none and no library, which are for the others.
    fn said_for(&self, name: &str, calls_foreign: bool) -> Result<String> {
        let mut lines = Vec::new();
        for line in self.said()?.lines() {
            match word(line) {
                Some(("rustc-link-lib" | "rustc-link-arg" | "rustc-link-arg-bins" | "rustc-link-arg-bin", _)) if !calls_foreign => {}
                Some(("rustc-link-arg-bin", value)) => lines.extend(value.split_once('=').filter(|(program, _)| *program == name).map(|(_, option)| format!("cargo::rustc-link-arg-bins={option}"))),
                _ => lines.push(line.to_string()),
            }
        }
        Ok(lines.iter().map(|line| format!("{line}\n")).collect())
    }

    /// Lays what it wrote and said in the staged folder `to` of the crate `name` of its package, for Rattle's rule to take.
    pub(crate) fn lay(&self, to: &Path, name: &str, calls_foreign: bool) -> Result<()> {
        let out = to.join(RAN_OUT);
        fs::create_dir_all(&out).map_err(io_err("cannot make", &out))?;
        for (at, from) in self.files()? {
            let file = out.join(at);
            let parent = file.parent().expect("a file lies in a folder");
            fs::create_dir_all(parent).map_err(io_err("cannot make", parent))?;
            fs::copy(&from, &file).map_err(io_err("cannot copy", &from))?;
            // A build changes none, and a later one may have to remove it.
            fs::set_permissions(&file, std::os::unix::fs::PermissionsExt::from_mode(0o644)).map_err(io_err("cannot copy", &from))?;
        }
        let said = to.join(RAN_SAID);
        fs::write(&said, self.said_for(name, calls_foreign)?).map_err(io_err("cannot write", &said))
    }

    /// The libraries that it has linked, by the names that a linker is given.
    pub(crate) fn libraries(&self) -> Result<Vec<String>> {
        Ok(libraries(&self.said()?).into_iter().map(String::from).collect())
    }

    /// The first line by which it has something linked.
    pub(crate) fn links(&self) -> Result<Option<String>> {
        let said = self.said()?;
        Ok(said.lines().find(|line| word(line).is_some_and(|(key, _)| matches!(key, "rustc-link-lib" | "rustc-link-arg" | "rustc-link-arg-bins" | "rustc-link-arg-bin"))).map(String::from))
    }

    /// What its last run said for the scripts above its crate.
    pub(crate) fn words(&self) -> Result<Vec<(String, String)>> {
        self.words_with(&fs::canonicalize(self.at(OUT)).map_err(io_err("cannot read", &self.at(OUT)))?.to_string_lossy())
    }

    /// Those, with `out` for the path of its OUT_DIR.
    fn words_with(&self, out: &str) -> Result<Vec<(String, String)>> {
        Ok(self.said()?.lines().filter_map(metadata).map(|(key, value)| (key.to_string(), value.replace(OUT_DIR, out))).collect())
    }

    /// The static libraries that it has linked, by name, each with the digest of its file. One that is nowhere is left to the build, which says so.
    pub(crate) fn static_libraries(&self) -> Result<BTreeMap<String, String>> {
        let said = self.said()?;
        let named: Vec<(&str, bool)> = values(&said, "rustc-link-lib").filter_map(static_library).collect();
        if named.is_empty() {
            return Ok(BTreeMap::new());
        }
        let folders: Vec<&str> = values(&said, "rustc-link-search").filter_map(|value| match value.split_once('=') {
            Some(("native" | "all", folder)) => Some(folder),
            Some(("framework" | "crate" | "dependency", _)) => None,
            _ => Some(value),
        }).chain([OUT_DIR]).collect();
        let files = self.files()?;
        let mut found = BTreeMap::new();
        for (name, is_whole) in named {
            let file = if is_whole { name.to_string() } else { format!("lib{name}.a") };
            let path = folders.iter().find_map(|folder| match folder.strip_prefix(OUT_DIR) {
                Some(below) => files.get(Path::new(below.trim_matches('/')).join(&file).to_str()?).cloned(),
                None => Some(Path::new(folder).join(&file)).filter(|path| path.is_file()),
            });
            if let Some(path) = path {
                found.insert(name.to_string(), crate::kept::hash(&path).map_err(io_err("cannot read", &path))?);
            }
        }
        Ok(found)
    }

    /// The warnings that its last run gave.
    pub(crate) fn warnings(&self) -> Result<Vec<String>> {
        Ok(values(&self.said()?, "warning").map(String::from).collect())
    }
}

/// The digest of what rack sets for a script, and of what left that which it is told, but for how many jobs there may be, which changes nothing
/// of what it makes.
fn environment(place: &Place) -> String {
    let all: String = place.rests_on.clone() + &place.variables().iter().map(|(name, value)| format!("{name}={value}\n")).collect::<String>();
    sha256(all.as_bytes())
}

/// Whether the child of this number has ended. It is not waited for by this.
fn has_ended(id: i32) -> bool {
    // SAFETY: a zeroed siginfo_t is a valid one to fill, and waitid writes no more than it.
    unsafe {
        let mut info = std::mem::zeroed::<libc::siginfo_t>();
        libc::waitid(libc::P_PID, id as libc::id_t, &mut info, libc::WEXITED | libc::WNOHANG | libc::WNOWAIT) == 0 && info.si_pid() == id
    }
}

/// The record of the last run of the script of the crate `name`, in the home of its project. It is there while what the run left is good, and
/// each run writes another.
pub fn script_record(home: &rack_project::Home, name: &str) -> PathBuf {
    of(&home.at(""), name).at(RECORD)
}

/// Where a crate's script is kept in the home of a project.
pub(crate) fn of(state: &Path, name: &str) -> Script {
    Script { name: name.into(), dir: state.join("scripts").join(name) }
}
