//! A crate's build script, build.rt, run as Cargo runs build.rs (sections 8.2 and 8.3): outside the sandbox, in the crate's folder, with
//! the rights of the user, their variables and the network. This is the run itself, what is kept of it, and whether it still
//! holds; [`crate::scripts`] has the scripts of a command run in their order, and `rack_project::decide_script` decides when.
//!
//! What a script wrote and said is kept in the project's home, never in the project. A build in the sandbox reads a copy.

use std::collections::BTreeMap;
use std::fs;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::process::{CommandExt, ExitStatusExt};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, SystemTime};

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
        let m = self.manifest;
        let (arch, os, vendor, env, triple) = match self.target {
            MACOS_ARM64 => ("aarch64", "macos", "apple", "", "aarch64-apple-darwin"),
            _ => ("x86_64", "linux", "unknown", "gnu", "x86_64-unknown-linux-gnu"),
        };
        let version = rack_schema::Version::of(&m.version);
        // Cargo has the numbers apart, and what makes a version a pre-release.
        let pre = rack_schema::version::bare(&m.version).split_once('-').map_or("", |(_, pre)| pre);
        let folder = self.folder.to_string_lossy();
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
            ("CARGO_MANIFEST_DIR", &folder),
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
        fixed.map(|(n, v)| (n.to_string(), v.to_string())).into_iter().chain(numbers.map(|(n, v)| (n.to_string(), v))).chain(links).chain(self.told.clone()).collect()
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
        self.at("source")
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
        let Some(r) = self.record() else {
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
        // Its real path, since a script may print that.
        let out = fs::canonicalize(self.at(OUT)).map_err(io_err("cannot read", &self.at(OUT)))?;
        let (crate_files, started) = (crate_files(&place.folder)?, SystemTime::now());
        let said = self.start(cancel, place, program, &out)?;
        files_below(&self.name, "OUT_DIR", &out)?;
        self.installs()?;
        let said = self.find_libraries(place, &in_plain_words(place.manifest, &place.programs, &said)?)?;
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
        };
        let data = serde_json::to_vec(&record).map_err(|e| Error::wrap(Code::Internal, e, "cannot write what a build script ran with"))?;
        rack_project::write_file_atomic(&self.at(RECORD), &data, 0o600)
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
        let (printed, errors) = (read(&printed)?, read(&errors)?);
        let said = printed.replace(&*out.to_string_lossy(), OUT_DIR);
        let how = match (status.code(), status.signal()) {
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
    /// has what it said lead to the copies. Those of the system are there too.
    fn find_libraries(&self, place: &Place, said: &str) -> Result<String> {
        let wanted = libraries(said);
        let mut lines = Vec::new();
        for (i, line) in said.lines().enumerate() {
            let Some((_, value)) = word(line).filter(|(key, _)| *key == "rustc-link-search") else {
                lines.push(line.to_string());
                continue;
            };
            let (kind, folder) = value.split_once('=').unwrap_or(("all", value));
            let there = if folder.starts_with(OUT_DIR) || matches!(kind, "framework" | "crate" | "dependency") { None } else { fs::canonicalize(place.path(folder)).ok() };
            let Some(there) = there.filter(|dir| !lies_in_the_system(dir, place.target)) else {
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
        let said = self.said()?;
        let out = fs::canonicalize(self.at(OUT)).map_err(io_err("cannot read", &self.at(OUT)))?;
        Ok(said.lines().filter_map(metadata).map(|(key, value)| (key.to_string(), value.replace(OUT_DIR, &out.to_string_lossy()))).collect())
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
