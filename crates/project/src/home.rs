//! Where rack keeps what it makes for a project (specification section 8.3): in a folder of that project's own in rack's
//! cache, found by the project's real path. The project itself holds nothing of rack's but the files that are committed.
//!
//! Two worktrees, or a project and a copy of it, have two paths and so two homes: what one built, checked or logged is
//! never taken for the other's.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use rack_failure::{Code, Error, Result};
use rack_schema::{Mode, Time, Value, m};

use crate::manifest::{read_bounded, sha256};
use crate::{Lock, STATE_DIR, acquire_shared, ensure_private_dir, write_file_atomic};

/// Which project a home is of, in the home.
pub const PROJECT_NAME: &str = "project.json";
/// Which of the logs is the one to read, in the home.
const LOG_NAME: &str = "log.json";
/// What a person was told of once for all, in the home, each a line.
const TOLD_NAME: &str = "told.txt";
/// The folder of the logs and reports, in a home.
pub const REPORTS: &str = "reports";
/// The folder of what was built, in a home.
pub const OUT: &str = "out";

/// The folder of what rack lsp writes for an editor, in a home.
pub const EDITOR: &str = "editor";
/// In that folder, held by whoever has files of it open.
pub(crate) const OPEN: &str = "open.lock";
/// In the folder there of one server of AnTT, held by that.
pub const HELD: &str = "held.lock";

/// The folder of a home with what commands with another toolchain than the project's made, each toolchain's in one of its own.
const WITH: &str = "with";

/// The bound on each of the two files.
const LIMIT: u64 = 1 << 20;
/// How much of a project's folder's name the name of its home has: a file system's limit leaves room for the rest.
const NAME_BYTES: usize = 100;

/// Where the homes of all projects are.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Homes {
    /// In rack's cache: a folder for each project.
    pub projects: PathBuf,
    /// In rack's data, which nothing clears: for each project a folder with the copies of files that were edited by hand
    /// and that rack replaced.
    pub replaced: PathBuf,
}

/// One project's home. Of a workspace there is one, its top's.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Home {
    /// The real path of the project's folder.
    project: PathBuf,
    /// The home itself, all of it on one disk.
    pub dir: PathBuf,
    /// Beside the home, so that it is not cleared with it.
    pub(crate) lock: PathBuf,
    /// Where copies of the project's files go that cannot be made again.
    pub replaced: PathBuf,
    /// It is in the project's own folder, so it need not say whose it is.
    within: bool,
}

fn io_err(what: &str, path: &Path) -> impl FnOnce(io::Error) -> Error {
    let what = format!("{what} {}", path.display());
    move |e| Error::wrap(Code::Io, e, what)
}

impl Homes {
    /// The home of the project or workspace in the folder `top`. Nothing is made.
    pub fn of(&self, top: &Path) -> Result<Home> {
        let project = fs::canonicalize(top).map_err(io_err("cannot find the real path of", top))?;
        let Some(name) = Homes::name_of(&project) else {
            return Err(Error::new(Code::InvalidArgument, format!("the path of the project, {}, is not UTF-8: rack keeps what it builds by that path", project.display())));
        };
        Ok(self.home(&name, project))
    }

    /// The name of the home of the project at this real path; none where the path is not UTF-8.
    pub(crate) fn name_of(project: &Path) -> Option<String> {
        let path = project.to_str()?;
        let own = project.file_name().map_or("root".into(), |n| n.to_string_lossy());
        let end = (0..=own.len().min(NAME_BYTES)).rev().find(|n| own.is_char_boundary(*n)).unwrap_or(0);
        Some(format!("{}-{}", &own[..end], &sha256(path.as_bytes())[..16]))
    }

    pub(crate) fn home(&self, name: &str, project: PathBuf) -> Home {
        Home { dir: self.projects.join(name), lock: self.projects.join(format!("{name}.lock")), replaced: self.replaced.join(name), within: false, project }
    }

    /// The project whose home has this file, and the file's path in the home. A home that does not say whose it is has none.
    pub fn whose(&self, file: &Path) -> Option<(PathBuf, PathBuf)> {
        let rest = file.strip_prefix(&self.projects).ok()?;
        let name = rest.components().next()?;
        let (project, _) = Home::read_record(&self.projects.join(name)).ok()??;
        Some((project, rest.strip_prefix(name).expect("it starts so").to_path_buf()))
    }
}

fn text(v: &Value, name: &str) -> Option<String> {
    let Value::Object(members) = v else { return None };
    match &members.iter().find(|m| m.name == name)?.value {
        Value::String(s) => Some(s.clone()),
        _ => None,
    }
}

fn parsed(path: &Path) -> Result<Option<Value>> {
    let Some(data) = read_bounded(path, LIMIT)? else { return Ok(None) };
    rack_schema::parse(&data, Mode::IJson, 0).map(Some).map_err(|e| Error::wrap(Code::Io, io::Error::other(e.to_string()), format!("{} is damaged", path.display())))
}

fn written(v: &Value) -> Vec<u8> {
    rack_schema::canonical(v).expect("texts encode")
}

impl Home {
    /// The project that the home `dir` says it is of, and when that was last used, if it says so yet.
    pub(crate) fn read_record(dir: &Path) -> Result<Option<(PathBuf, Option<Time>)>> {
        let at = dir.join(PROJECT_NAME);
        let Some(v) = parsed(&at)? else { return Ok(None) };
        let Some(project) = text(&v, "path") else { return Err(Error::new(Code::Io, format!("{} is damaged: it names no project", at.display()))) };
        Ok(Some((project.into(), text(&v, "used").and_then(|t| rack_schema::parse_time(&t).ok()))))
    }

    /// Makes the folder for what rack lsp writes for an editor, and keeps it from being cleared until the lock is dropped.
    pub fn open_editor(&self) -> Result<(PathBuf, Lock)> {
        let dir = self.at(EDITOR);
        let mut tries = 0;
        loop {
            self.make()?;
            ensure_private_dir(&dir)?;
            match acquire_shared(&dir.join(OPEN), Some(std::time::Duration::from_secs(30))) {
                Ok(lock) => return Ok((dir, lock)),
                // The home was cleared between the two.
                Err(_) if tries < 10 && !dir.exists() => tries += 1,
                Err(e) => return Err(e),
            }
        }
    }

    /// The home of a project that rack made for itself for a while: in its own folder, with which it goes.
    pub(crate) fn within(dir: &Path) -> Home {
        let state = dir.join(STATE_DIR);
        Home { project: dir.into(), lock: state.join("project.lock"), replaced: state.join("replaced"), dir: state, within: true }
    }

    /// The home of what is made with another toolchain than the project's: in this one, with which it goes, and held by the same lock.
    pub(crate) fn with(&self, toolchain: &str) -> Home {
        Home { dir: self.dir.join(WITH).join(toolchain), ..self.clone() }
    }

    /// The folders `rel` of the home that are there: its own, and those of what was made with other toolchains.
    pub fn each(&self, rel: &str) -> Result<Vec<PathBuf>> {
        let with = self.dir.join(WITH);
        let mut all = vec![self.at(rel)];
        if crate::folders::is_folder(&with) {
            for e in fs::read_dir(&with).map_err(io_err("cannot read", &with))? {
                all.push(e.map_err(io_err("cannot read", &with))?.path().join(rel));
            }
        }
        Ok(all)
    }

    /// The real path of the project's folder.
    pub fn project(&self) -> &Path {
        &self.project
    }

    /// A path in the home.
    pub fn at(&self, rel: &str) -> PathBuf {
        if rel.is_empty() { self.dir.clone() } else { self.dir.join(rel) }
    }

    /// Refuses a home that is another project's, as only a digest that two paths share could make it.
    pub fn check(&self) -> Result<()> {
        match Home::read_record(&self.dir).map_err(|e| self.with_hint(e))? {
            Some((other, _)) if other != self.project => Err(self.with_hint(Error::new(Code::Io, format!("{} is the folder of {}, and not of {}", self.dir.display(), other.display(), self.project.display())))),
            _ => Ok(()),
        }
    }

    fn with_hint(&self, e: Error) -> Error {
        e.hint(format!("remove {}: rack makes again what it needs of it", self.dir.display()))
    }

    /// Makes the home where there is none, and notes that the project is used now.
    pub fn make(&self) -> Result<()> {
        for dir in [self.lock.parent().expect("a lock lies in a folder"), &self.dir] {
            ensure_private_dir(dir)?;
        }
        if self.within {
            return Ok(());
        }
        self.check()?;
        let path = self.project.to_string_lossy();
        write_file_atomic(&self.dir.join(PROJECT_NAME), &written(&Value::obj(vec![m("path", Value::str(path)), m("used", Value::str(rack_schema::format_time(Time::now())))])), 0o600)
    }

    /// Whether a person has yet to be told this: it is noted that they are now.
    pub(crate) fn tells_first(&self, text: &str) -> bool {
        let at = self.dir.join(TOLD_NAME);
        let told = read_bounded(&at, LIMIT).ok().flatten().map(|t| String::from_utf8_lossy(&t).into_owned()).unwrap_or_default();
        let text = text.replace('\n', " ");
        if told.lines().any(|l| l == text) {
            return false;
        }
        // Where it cannot be noted, it is told again.
        let _ = write_file_atomic(&at, format!("{told}{text}\n").as_bytes(), 0o600);
        true
    }

    /// Notes what the `command` left: the log to read, if it wrote one, and whether it failed. A failure stands until the
    /// same command passes.
    pub fn logged(&self, command: &str, log: Option<&Path>, failed: bool) -> Result<()> {
        let at = self.dir.join(LOG_NAME);
        let before = parsed(&at).ok().flatten().unwrap_or(Value::Null);
        let name = log.and_then(Path::file_name).map(|n| n.to_string_lossy().into_owned());
        let mut now: Vec<(&str, Option<String>)> = ["failed", "failedCommand", "last"].map(|k| (k, text(&before, k))).into();
        if failed {
            (now[0].1, now[1].1) = (name.clone(), Some(command.into()));
        } else if now[1].1.as_deref() == Some(command) {
            (now[0].1, now[1].1) = (None, None);
        }
        if name.is_some() {
            now[2].1 = name;
        }
        write_file_atomic(&at, &written(&Value::obj(now.into_iter().filter_map(|(k, v)| Some(m(k, Value::str(v?)))).collect())), 0o600)
    }

    /// The log of the last command that failed, or of the last one that left a log where none stands failed.
    pub fn log(&self) -> Result<Option<PathBuf>> {
        let Some(v) = parsed(&self.dir.join(LOG_NAME))? else { return Ok(None) };
        let there = |k| text(&v, k).map(|name| self.dir.join(REPORTS).join(name)).filter(|p| p.is_file());
        Ok(there("failed").or_else(|| there("last")))
    }
}

#[cfg(test)]
#[path = "home_test.rs"]
mod home_test;
