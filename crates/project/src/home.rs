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
use crate::{STATE_DIR, ensure_private_dir, write_file_atomic};

/// Which project a home is of, in the home.
const PROJECT_NAME: &str = "project.json";
/// Which of the logs is the one to read, in the home.
const LOG_NAME: &str = "log.json";
/// The folder of the logs and reports, in a home.
pub const REPORTS: &str = "reports";
/// The folder of what was built, in a home.
pub const OUT: &str = "out";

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
        let Some(path) = project.to_str() else {
            return Err(Error::new(Code::InvalidArgument, format!("the path of the project, {}, is not UTF-8: rack keeps what it builds by that path", project.display())));
        };
        let own = project.file_name().map_or("root".into(), |n| n.to_string_lossy());
        let end = (0..=own.len().min(NAME_BYTES)).rev().find(|n| own.is_char_boundary(*n)).unwrap_or(0);
        let name = format!("{}-{}", &own[..end], &sha256(path.as_bytes())[..16]);
        Ok(Home { dir: self.projects.join(&name), lock: self.projects.join(format!("{name}.lock")), replaced: self.replaced.join(name), within: false, project })
    }

    /// The project whose home has this file, and the file's path in the home. A home that does not say whose it is has none.
    pub fn whose(&self, file: &Path) -> Option<(PathBuf, PathBuf)> {
        let rest = file.strip_prefix(&self.projects).ok()?;
        let name = rest.components().next()?;
        let project = read_project(&self.projects.join(name)).ok()??;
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

/// The project that the home `dir` says it is of, if it says so yet.
fn read_project(dir: &Path) -> Result<Option<PathBuf>> {
    let at = dir.join(PROJECT_NAME);
    let Some(v) = parsed(&at)? else { return Ok(None) };
    text(&v, "path").map(|p| Some(p.into())).ok_or_else(|| Error::new(Code::Io, format!("{} is damaged: it names no project", at.display())))
}

impl Home {
    /// The home of a project that rack made for itself for a while: in its own folder, with which it goes.
    pub(crate) fn within(dir: &Path) -> Home {
        let state = dir.join(STATE_DIR);
        Home { project: dir.into(), lock: state.join("project.lock"), replaced: state.join("replaced"), dir: state, within: true }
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
        match read_project(&self.dir).map_err(|e| self.with_hint(e))? {
            Some(other) if other != self.project => Err(self.with_hint(Error::new(Code::Io, format!("{} is the folder of {}, and not of {}", self.dir.display(), other.display(), self.project.display())))),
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
