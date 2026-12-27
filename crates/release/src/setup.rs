//! Installing rack for a user (`rack setup`), updating it in place (`rack self update`) and
//! removing it (`rack self uninstall`).
//!
//! Setup puts rack in `bin/` of its data folder and that folder first on `PATH`, in the shell's
//! startup files; setup.json records what it did. Run again, it repairs what is missing. Started
//! from a package manager's install (see [`Package`]) it copies nothing: `bin/rack` is a link to
//! the package's, which its manager updates and removes.
//!
//! Adapted from QuickRust's src/setup.rs; NOTICE records the copy.

use std::ffi::OsString;
use std::fs;
use std::io;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;

use rack_failure::{Code, Error, Result};
use rack_project::{Asker, Cleared, Lock, StaysWhy, TEMP_PREFIX};
use rack_schema::Time;
use rack_toolchain::{Check, Dirs, FAIL, NOT_APPLICABLE, PASS};
use rack_transport::{Cancel, Cas, Limits};
use serde::{Deserialize, Serialize};

use crate::check::load;
use crate::decide::{UpdateVerdict, Version, decide_update};
use crate::package::Package;
use crate::published::{ARCHIVE_ROOT, Release, Source};

/// Marks the lines setup adds to a shell startup file.
const MARK: &str = "# Added by `rack setup`: rack's folder first on PATH";
const FORMAT: u32 = 1;
/// What a CLI archive may unpack to.
const ARCHIVE_LIMITS: Limits = Limits { files: 10_000, bytes: 256 << 20, file_bytes: 128 << 20 };

/// What setup did, as setup.json records it.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Record {
    format: u32,
    version: String,
    set_up_at: String,
    /// The startup files setup changed.
    path_edits: Vec<PathBuf>,
}

/// One user's rack: where it is installed, and the user's home and PATH.
pub struct Installation {
    pub dirs: Dirs,
    pub home: PathBuf,
    pub path: OsString,
    /// The rack that runs.
    pub running: PathBuf,
}

/// What setup did, for its report.
#[derive(Debug)]
pub struct Done {
    pub program: PathBuf,
    /// The startup files this run changed.
    pub path_edits: Vec<PathBuf>,
    /// The package manager's install `program` links to.
    pub package: Option<Package>,
}

/// What an uninstall did.
#[derive(Debug)]
pub struct Uninstalled {
    /// What was removed, each in words.
    pub removed: Vec<String>,
    /// What stays, since nobody can make it again or an editor has it open, each with why.
    pub left: Vec<(PathBuf, String)>,
    /// The package manager's install that is left, for its manager to remove.
    pub package: Option<Package>,
}

/// What an update did: the version before and the one now, equal when rack was current.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Updated {
    pub from: Version,
    pub to: Version,
}

fn io_err(what: impl Into<String>) -> impl FnOnce(io::Error) -> Error {
    let what = what.into();
    move |e| Error::wrap(Code::Io, e, what)
}

impl Installation {
    /// The installed rack.
    pub fn program(&self) -> PathBuf {
        self.dirs.bin().join("rack")
    }

    fn lock(&self) -> Result<Lock> {
        rack_project::ensure_private_dir(&self.dirs.data)?;
        rack_project::ensure_private_dir(&self.dirs.locks())?;
        let lock = rack_project::acquire(&self.dirs.setup_lock(), Some(Duration::ZERO))
            .map_err(|e| if e.code == Code::Locked { Error::new(Code::Locked, "another rack is setting rack up, updating it or removing it") } else { e })?;
        rack_project::ensure_private_dir(&self.dirs.bin())?;
        // What an interrupted setup or update left is never installed state.
        rack_project::clean_temp(&self.dirs.bin())?;
        Ok(lock)
    }

    fn record(&self) -> Result<Option<Record>> {
        let path = self.dirs.setup_record();
        let data = match fs::read(&path) {
            Ok(d) => d,
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
            Err(e) => return Err(io_err(format!("cannot read {}", path.display()))(e)),
        };
        let bad = |why: String| Error::new(Code::Io, format!("{} is damaged ({why}): remove it and run `rack setup` again", path.display()));
        let record: Record = serde_json::from_slice(&data).map_err(|e| bad(e.to_string()))?;
        if record.format != FORMAT {
            return Err(bad(format!("its format is {}, not {FORMAT}", record.format)));
        }
        Ok(Some(record))
    }

    fn write_record(&self, record: &Record) -> Result<()> {
        let data = serde_json::to_vec(record).map_err(|e| Error::wrap(Code::Internal, e, "cannot write the setup record"))?;
        rack_project::write_file_atomic(&self.dirs.setup_record(), &data, 0o600)
    }

    /// The package manager's install this rack is, if it is one: the running executable's, or the
    /// one `bin/rack` links to.
    pub fn package(&self) -> Result<Option<Package>> {
        if let Some(p) = Package::of(&self.running)? {
            return Ok(Some(p));
        }
        if self.program().exists() { Package::of(&self.program()) } else { Ok(None) }
    }

    /// The command that updates this rack.
    pub fn update_command(&self) -> Result<String> {
        Ok(self.package()?.map_or_else(|| "rack self update".to_string(), |p| p.update))
    }

    /// Installs the running rack, of version `version`.
    pub fn setup(&self, version: &str, modify_path: bool, now: Time) -> Result<Done> {
        let _lock = self.lock()?;
        let previous = self.record()?;
        let program = self.program();
        let package = Package::of(&self.running)?;
        match &package {
            Some(p) => self.link(&p.program)?,
            None => {
                // The package's own rack stays the one rack of this user while it is installed.
                if program.exists()
                    && let Some(p) = Package::of(&program)?
                {
                    return Err(Error::new(
                        Code::InvalidArgument,
                        format!("{} is the rack {} installed, which `{}` keeps current: to set up this rack instead, first run `{}`", program.display(), p.manager, p.update, p.uninstall),
                    ));
                }
                let running = self.running.canonicalize().map_err(io_err(format!("cannot find the running rack {}", self.running.display())))?;
                if program.canonicalize().ok().as_ref() != Some(&running) {
                    self.install(&running)?;
                }
            }
        }
        let path_edits = if modify_path { self.put_on_path()? } else { vec![] };
        let mut all = previous.map(|r| r.path_edits).unwrap_or_default();
        all.extend(path_edits.iter().filter(|f| !all.contains(f)).cloned().collect::<Vec<_>>());
        self.write_record(&Record { format: FORMAT, version: version.into(), set_up_at: rack_schema::format_time(now), path_edits: all })?;
        Ok(Done { program, path_edits, package })
    }

    /// Puts the executable `from` in place of the installed rack, whole or not at all.
    fn install(&self, from: &Path) -> Result<()> {
        let data = fs::read(from).map_err(io_err(format!("cannot read {}", from.display())))?;
        rack_project::write_file_atomic(&self.program(), &data, 0o755)
    }

    fn link(&self, to: &Path) -> Result<()> {
        let staged = self.dirs.bin().join(format!("{TEMP_PREFIX}rack"));
        std::os::unix::fs::symlink(to, &staged)
            .and_then(|()| fs::rename(&staged, self.program()))
            .map_err(io_err(format!("cannot link {} to {}", self.program().display(), to.display())))?;
        rack_project::sync_dir(&self.dirs.bin())
    }

    /// The shell line that sources `file`, an environment file of rack's.
    pub fn source_line(&self, file: &Path) -> String {
        let command = if file.extension().is_some_and(|e| e == "fish") { "source" } else { "." };
        format!("{command} {}", self.shell_path(file))
    }

    /// A path as a double-quoted shell word, sh's and fish's, through `$HOME` when it is under it.
    fn shell_path(&self, p: &Path) -> String {
        let quoted = |p: &Path| {
            let mut out = String::new();
            for c in p.to_string_lossy().chars() {
                if matches!(c, '"' | '\\' | '$') {
                    out.push('\\');
                }
                out.push(c);
            }
            out
        };
        match p.strip_prefix(&self.home) {
            Ok(rel) => format!("\"$HOME/{}\"", quoted(rel)),
            Err(_) => format!("\"{}\"", quoted(p)),
        }
    }

    /// Writes the environment files and sources them from the shell's startup files that exist
    /// (`.profile` always); returns the files it changed.
    fn put_on_path(&self) -> Result<Vec<PathBuf>> {
        let bin = self.shell_path(&self.dirs.bin());
        if self.dirs.bin().to_string_lossy().contains(['`', ':', '\n']) {
            return Err(Error::new(Code::InvalidArgument, format!("{} cannot be put on PATH: run `rack setup --no-modify-path`", self.dirs.bin().display())));
        }
        let (sh, fish) = (self.dirs.data.join("env"), self.dirs.data.join("env.fish"));
        let text = format!("# rack's folder first on PATH.\ncase \"$PATH\" in\n    {bin} | {bin}:*) ;;\n    *) export PATH={bin}:\"$PATH\" ;;\nesac\n");
        rack_project::write_file_atomic(&sh, text.as_bytes(), 0o600)?;
        let text = format!("# rack's folder first on PATH.\nif test \"$PATH[1]\" != {bin}\n    set -gx PATH {bin} $PATH\nend\n");
        rack_project::write_file_atomic(&fish, text.as_bytes(), 0o600)?;

        let line = self.source_line(&sh);
        let mut changed = vec![];
        let zsh = rack_bazel::look_path("zsh", &self.path).is_some();
        for (name, always) in [(".profile", true), (".bash_profile", false), (".bashrc", false), (".zshenv", zsh)] {
            let file = self.home.join(name);
            let text = match fs::read_to_string(&file) {
                Ok(t) => t,
                Err(e) if e.kind() == io::ErrorKind::NotFound && !always => continue,
                Err(e) if e.kind() == io::ErrorKind::NotFound => String::new(),
                Err(e) => return Err(io_err(format!("cannot read {}", file.display()))(e)),
            };
            if text.lines().any(|l| l.trim() == line) {
                continue;
            }
            let end = if text.is_empty() || text.ends_with('\n') { "" } else { "\n" };
            write_startup(&file, &format!("{text}{end}\n{MARK}\n{line}\n"))?;
            changed.push(file);
        }
        let fish_dir = self.home.join(".config/fish");
        if fish_dir.is_dir() {
            let conf = fish_dir.join("conf.d/rack.fish");
            let wanted = format!("{MARK}\n{}\n", self.source_line(&fish));
            if fs::read_to_string(&conf).ok().as_deref() != Some(wanted.as_str()) {
                fs::create_dir_all(fish_dir.join("conf.d")).map_err(io_err(format!("cannot make {}", fish_dir.join("conf.d").display())))?;
                write_startup(&conf, &wanted)?;
                changed.push(conf);
            }
        }
        Ok(changed)
    }

    /// Replaces the installed rack, of version `current`, by the newest release of `source` when
    /// that is newer. The release's manifest is trusted only through its signatures, its archive
    /// only as the file the manifest describes, and the rack in it only once it runs and says it
    /// is the release it was published as.
    pub fn update(&self, source: &Source, current: Version, cancel: &Cancel, now: Time) -> Result<Updated> {
        if let Some(p) = self.package()? {
            return Err(Error::new(Code::InvalidArgument, format!("rack was installed with {}, which updates it: `{}`", p.manager, p.update)));
        }
        if !self.program().is_file() {
            return Err(Error::new(Code::InvalidArgument, format!("rack is not set up ({} does not exist): run `rack setup`, and `rack self update` then keeps it current", self.program().display())));
        }
        let _lock = self.lock()?;
        let Some(release) = source.newest(cancel, now)? else {
            return Err(Error::new(Code::Network, format!("no rack release is published on the {} channel at {} yet", source.line.channel, source.line.registry)));
        };
        if decide_update(current, release.version) == UpdateVerdict::Keep {
            return Ok(Updated { from: current, to: current });
        }
        let work = self.dirs.bin().join(format!("{TEMP_PREFIX}update"));
        rack_project::ensure_private_dir(&work)?;
        let installed = fetch_release(&release, source, &work, cancel).and_then(|new| self.install(&new));
        let removed = rack_project::remove_tree(&work).map_err(io_err(format!("cannot remove {}", work.display())));
        installed?;
        removed?;
        if let Some(record) = self.record()? {
            self.write_record(&Record { version: release.version.to_string(), ..record })?;
        }
        Ok(Updated { from: current, to: release.version })
    }

    /// Removes what setup added to the startup files, then rack's folders with everything in them. A
    /// rack that a package manager installed stays, since only its manager removes that. So do the copies of files that
    /// were edited by hand, and a change of a project's files that was cut off and cannot be finished now. Refused
    /// while another rack operation runs.
    pub fn uninstall(&self) -> Result<Uninstalled> {
        // The link that tells whose rack this is goes with the folders.
        let package = self.package()?;
        let _held = self.hold_everything()?;
        let homes = self.dirs.homes();
        let kept = homes.all()?;
        for k in &kept {
            if k.is_held()? {
                return Err(running());
            }
        }
        let (mut removed, mut left) = (vec![], vec![]);
        for k in &kept {
            match k.clear(Asker::Named, Time::now())? {
                Cleared::Left(StaysWhy::InUse) => return Err(running()),
                Cleared::Left(why) => return Err(Error::new(Code::Internal, format!("{} is not cleared: {why:?}", k.home.dir.display()))),
                Cleared::Gone { change, editor, .. } => {
                    left.extend(change.map(|c| (c.at, format!("a change of {} that rack was cut off in, and cannot finish: {}", c.files.join(" and "), c.why))));
                    left.extend(editor.map(|at| (at, "an editor has files in it open".into())));
                }
            }
        }
        if rack_project::bytes_under(&homes.replaced).map_err(io_err(format!("cannot read {}", homes.replaced.display())))? > 0 {
            left.push((homes.replaced.clone(), "copies of files that you edited by hand".into()));
        }
        let line = self.source_line(&self.dirs.data.join("env"));
        for file in self.record()?.map(|r| r.path_edits).unwrap_or_default() {
            let text = match fs::read_to_string(&file) {
                Ok(t) => t,
                Err(e) if e.kind() == io::ErrorKind::NotFound => continue,
                Err(e) => return Err(io_err(format!("cannot read {}", file.display()))(e)),
            };
            if file.extension().is_some_and(|e| e == "fish") {
                if text.starts_with(MARK) {
                    fs::remove_file(&file).map_err(io_err(format!("cannot remove {}", file.display())))?;
                    removed.push(file.display().to_string());
                }
            } else if let Some(restored) = without_setup_lines(&text, &line) {
                write_startup(&file, &restored)?;
                removed.push(format!("the PATH lines in {}", file.display()));
            }
        }
        // The data folder goes last: it holds the record a second run would need.
        for dir in [&self.dirs.config, &self.dirs.cache, &self.dirs.data] {
            if fs::symlink_metadata(dir).is_err() {
                continue;
            }
            let stays: Vec<&Path> = left.iter().map(|(path, _)| path.as_path()).filter(|p| p.starts_with(dir)).collect();
            if stays.is_empty() {
                rack_project::remove_tree(dir).map_err(io_err(format!("cannot remove {}", dir.display())))?;
                removed.push(dir.display().to_string());
            } else {
                remove_around(dir, &stays)?;
                removed.push(format!("{}, but what stays in it", dir.display()));
            }
        }
        Ok(Uninstalled { removed, left, package })
    }

    /// Takes every lock an operation on this user's toolchains or on rack itself holds.
    fn hold_everything(&self) -> Result<Vec<Lock>> {
        let entries = match fs::read_dir(self.dirs.locks()) {
            Ok(e) => e,
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(vec![]),
            Err(e) => return Err(io_err(format!("cannot read {}", self.dirs.locks().display()))(e)),
        };
        let mut held = vec![];
        for e in entries {
            let path = e.map_err(io_err(format!("cannot read {}", self.dirs.locks().display())))?.path();
            held.push(
                rack_project::acquire(&path, Some(Duration::ZERO))
                    .map_err(|e| if e.code == Code::Locked { running() } else { e })?,
            );
        }
        Ok(held)
    }

    /// rack doctor's checks of rack itself: its release line, the newest release the checks found,
    /// and its installation.
    pub fn checks(&self, source: Option<&Source>, now: Time) -> Vec<Check> {
        let check = |name: &str, status: &str, message: String| Check { name: name.into(), status: status.into(), message };
        let mut out = vec![];
        match source.map(|s| &s.line) {
            None => out.push(check("release-line", NOT_APPLICABLE, "none: this rack was built from source, so it looks for no newer release".into())),
            Some(l) => {
                out.push(check(
                    "release-line",
                    PASS,
                    format!("the {} channel of {} ({}; {} release roots, {} charter roots)", l.channel, l.registry, l.environment, l.roots.len(), l.charter_roots.len()),
                ));
                let state = load(&self.dirs.update_state());
                let ago = now.unix().saturating_sub(i64::try_from(state.checked_at).unwrap_or(i64::MAX)).max(0) / 3600;
                out.push(match (&state.latest, &state.failed) {
                    _ if state.checked_at == 0 || state.registry != l.registry || state.channel != l.channel => check("newest-rack", NOT_APPLICABLE, "not checked yet: run `rack self check`".into()),
                    (_, Some(why)) => check("newest-rack", NOT_APPLICABLE, format!("the check {ago} hours ago did not finish: {why}")),
                    (Some(v), None) => check("newest-rack", PASS, format!("rack {v}, checked {ago} hours ago")),
                    (None, None) => check("newest-rack", NOT_APPLICABLE, format!("none was published when checked {ago} hours ago")),
                });
            }
        }
        out.push(match self.installed() {
            Err(e) => check("setup", FAIL, e.to_string()),
            Ok(None) => check("setup", NOT_APPLICABLE, "rack is not set up for this user: run `rack setup`".into()),
            Ok(Some(message)) => check("setup", PASS, message),
        });
        out
    }

    /// How rack is installed, `None` when setup has not run; an error when another `rack` comes
    /// before it on PATH.
    fn installed(&self) -> Result<Option<String>> {
        if self.record()?.is_none() {
            return Ok(None);
        }
        let program = self.program();
        let ours = program.canonicalize().map_err(io_err(format!("the installed rack {} is missing: run `rack setup` again", program.display())))?;
        let updated_by = self.update_command()?;
        let shown = format!("{}, updated by `{updated_by}`", program.display());
        match rack_bazel::look_path("rack", &self.path) {
            Some(found) if found.canonicalize().ok().as_ref() == Some(&ours) => Ok(Some(shown)),
            Some(found) => Err(Error::new(Code::Io, format!("{} comes before the installed rack {} on PATH: remove it, or put {} first", found.display(), program.display(), self.dirs.bin().display()))),
            None => Ok(Some(format!("{shown}; not on this shell's PATH yet: open a new shell"))),
        }
    }
}

fn running() -> Error {
    Error::new(Code::Locked, "another rack operation is running: remove rack when it has ended")
}

/// Removes everything in `dir` but the paths that stay, and what a project's home says of itself beside them.
fn remove_around(dir: &Path, stays: &[&Path]) -> Result<()> {
    let cannot = || io_err(format!("cannot remove what is in {}", dir.display()));
    for e in fs::read_dir(dir).map_err(cannot())? {
        let path = e.map_err(cannot())?.path();
        if stays.contains(&path.as_path()) || path.file_name().is_some_and(|n| n == rack_project::PROJECT_NAME) {
            continue;
        }
        if stays.iter().any(|s| s.starts_with(&path)) {
            remove_around(&path, stays)?;
        } else {
            rack_project::remove_tree(&path).map_err(cannot())?;
        }
    }
    Ok(())
}

/// Fetches, checks and unpacks a release into `work`; returns its executable, which ran and said
/// it is that release.
fn fetch_release(release: &Release, source: &Source, work: &Path, cancel: &Cancel) -> Result<PathBuf> {
    let version = release.version;
    let refused = |e: Error| {
        let what = if e.code == Code::Integrity { format!("rack {version} was refused") } else { format!("cannot fetch rack {version}") };
        Error { details: e.details.clone(), ..Error::wrap(e.code, e, what) }
    };
    let cas = Cas::new(work.join("cas"));
    cas.fetch(cancel, &source.archives, &release.url, &release.sha256, release.size).map_err(refused)?;
    let archive = cas.open(&release.sha256, release.size).map_err(refused)?;
    let unpacked = work.join("rack");
    rack_transport::extract(archive, &unpacked, ARCHIVE_LIMITS, ARCHIVE_ROOT).map_err(refused)?;
    let new = unpacked.join("rack");
    let says = Command::new(&new).arg("--version").output().map_err(|e| Error::wrap(Code::Integrity, e, format!("rack {version} was refused: its executable does not run")))?;
    let says = String::from_utf8_lossy(&says.stdout).trim().to_string();
    if says != format!("rack {version}") {
        return Err(Error::new(Code::Integrity, format!("rack {version} was refused: its executable says {says:?}")));
    }
    Ok(new)
}

/// Writes a startup file, through a link to the file it leads to, keeping its mode.
fn write_startup(file: &Path, text: &str) -> Result<()> {
    let (target, mode) = match file.canonicalize() {
        Ok(t) => {
            let mode = fs::metadata(&t).map_err(io_err(format!("cannot read {}", t.display())))?.permissions().mode() & 0o777;
            (t, mode)
        }
        Err(e) if e.kind() == io::ErrorKind::NotFound => (file.to_path_buf(), 0o644),
        Err(e) => return Err(io_err(format!("cannot read {}", file.display()))(e)),
    };
    rack_project::write_file_atomic(&target, text.as_bytes(), mode)
}

/// `text` without what setup appended (a blank line, [`MARK`] and the source line), or `None` when
/// it holds none of it.
fn without_setup_lines(text: &str, source_line: &str) -> Option<String> {
    let added = format!("\n{MARK}\n{source_line}\n");
    text.contains(&added).then(|| text.replace(&added, ""))
}
