//! Clearing the homes of projects: what rack finds of each, and doing what [`decide_clear`] says.
//!
//! Copies of files that somebody edited by hand are not in a home, so nothing here removes one.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use rack_failure::{Code, Error, Result};
use rack_schema::Time;

use crate::clearing::{Asker, Change, Checks, ClearAction, HomeFacts, StaysWhy, checks_kept, decide_clear};
use crate::folders::is_folder;
use crate::home::{EDITOR, PROJECT_NAME};
use crate::manifest::MANIFEST_FILE;
use crate::txn::{JOURNAL_NAME, TXN_NAME};
use crate::workspace::WORKSPACE_FILE;
use crate::{Home, Homes, Lock, Project, acquire, remove_tree};

/// The folder of what quick checks keep, in a home. That of a project alone holds these parts, and a workspace's a folder of
/// each member with them.
const CHECKS: &str = "check";
/// The file that each part of it has.
const PART_RECORD: &str = "record.json";

fn io_err(what: &str, path: &Path) -> impl FnOnce(io::Error) -> Error {
    let what = format!("{what} {}", path.display());
    move |e| Error::wrap(Code::Io, e, what)
}

/// The bytes of every file under `root`, without following a link; none when it does not exist, or goes meanwhile.
pub fn bytes_under(root: &Path) -> io::Result<u64> {
    let gone = |e: io::Error| if e.kind() == io::ErrorKind::NotFound { Ok(0) } else { Err(e) };
    let info = match fs::symlink_metadata(root) {
        Err(e) => return gone(e),
        Ok(info) => info,
    };
    if !info.is_dir() {
        return Ok(if info.is_file() { info.len() } else { 0 });
    }
    match fs::read_dir(root) {
        Err(e) => gone(e),
        Ok(entries) => entries.map(|e| bytes_under(&e?.path())).sum(),
    }
}

/// A home that is in the cache.
#[derive(Debug, Clone)]
pub struct Kept {
    pub home: Home,
    /// The project that it is of, where its record says so and the home is that project's.
    pub project: Option<PathBuf>,
    /// When a command last used it.
    pub used: Option<Time>,
}

/// A change of a project's files that was cut off and cannot be finished.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Unfinished {
    /// Where its files are.
    pub at: PathBuf,
    pub files: Vec<String>,
    pub why: String,
}

/// What came of clearing a home.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Cleared {
    /// All of it stays.
    Left(StaysWhy),
    Gone {
        /// None where only what stays was in it.
        bytes: u64,
        /// The files of the project that a change was finished in first.
        finished: Vec<String>,
        /// What stays: a change that cannot be finished, and the files that an editor has open.
        change: Option<Unfinished>,
        editor: Option<PathBuf>,
    },
}

/// Whether a project is in the folder. Where it cannot be told, it counts as there.
fn is_there(project: &Path) -> bool {
    [MANIFEST_FILE, WORKSPACE_FILE].iter().any(|name| match fs::symlink_metadata(project.join(name)) {
        Ok(_) => true,
        Err(e) => !matches!(e.kind(), io::ErrorKind::NotFound | io::ErrorKind::NotADirectory),
    })
}

impl Homes {
    /// Every home that there is, by its project's path; those of no known project last.
    pub fn all(&self) -> Result<Vec<Kept>> {
        let entries = match fs::read_dir(&self.projects) {
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(vec![]),
            entries => entries.map_err(io_err("cannot read", &self.projects))?,
        };
        let mut all = vec![];
        for e in entries {
            let e = e.map_err(io_err("cannot read", &self.projects))?;
            if e.file_type().is_ok_and(|t| t.is_dir()) {
                all.push(self.kept(&e.file_name().to_string_lossy()));
            }
        }
        all.sort_by(|a, b| (a.project.is_none(), &a.project, &a.home.dir).cmp(&(b.project.is_none(), &b.project, &b.home.dir)));
        Ok(all)
    }

    /// The home of the project at `path`, if there is one. The project itself may be gone.
    pub fn find(&self, path: &Path) -> Result<Option<Kept>> {
        let path = fs::canonicalize(path).or_else(|_| std::path::absolute(path)).map_err(io_err("cannot resolve", path))?;
        let Some(name) = Homes::name_of(&path) else { return Ok(None) };
        Ok(is_folder(&self.projects.join(&name)).then(|| self.kept(&name)))
    }

    fn kept(&self, name: &str) -> Kept {
        let dir = self.projects.join(name);
        let (project, used) = Home::read_record(&dir).ok().flatten().unzip();
        let project = project.filter(|p| Homes::name_of(p).as_deref() == Some(name));
        Kept { home: self.home(name, project.clone().unwrap_or_default()), used: used.flatten(), project }
    }

    /// Clears what quick checks keep, that of the least recently used first, until it fits `budget`, which is asked for only
    /// where it may matter: `budget` is given how much there is of it. What a command is using stays. It gives each project
    /// or member's folder that went, and its size.
    pub fn trim_checks(&self, budget: impl FnOnce(u64) -> Result<u64>) -> Result<Vec<(PathBuf, u64)>> {
        let mut all = vec![];
        for kept in self.all()? {
            for checks in kept.home.each(CHECKS)? {
                for (dir, used) in units(&checks)? {
                    all.push((kept.home.clone(), bytes_under(&dir).map_err(io_err("cannot measure", &dir))?, dir, used));
                }
            }
        }
        let budget = budget(all.iter().map(|(_, size, ..)| size).sum())?;
        if all.iter().map(|(_, size, ..)| size).sum::<u64>() <= budget {
            return Ok(vec![]);
        }
        all.sort_by_key(|(.., used)| std::cmp::Reverse(*used));
        // Each is held from before it is decided on until it is gone.
        let mut locks: Vec<(PathBuf, Option<Lock>)> = vec![];
        for (home, ..) in &all {
            if !locks.iter().any(|(lock, _)| *lock == home.lock) {
                locks.push((home.lock.clone(), try_lock(&home.lock)?));
            }
        }
        let held = |home: &Home| locks.iter().any(|(lock, l)| *lock == home.lock && l.is_none());
        let checks: Vec<Checks> = all.iter().map(|(home, size, ..)| Checks { size: *size, held: held(home) }).collect();
        let stay = checks_kept(budget, &checks);
        let mut gone = vec![];
        for (_, size, dir, _) in all.iter().filter(|(home, ..)| !held(home)).skip(stay) {
            remove_tree(dir).map_err(io_err("cannot remove", dir))?;
            gone.push((dir.clone(), *size));
        }
        Ok(gone)
    }
}

/// What came of clearing what projects have of one toolchain.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ClearedWith {
    pub bytes: u64,
    /// The folders that stay, since a command is using the home they are in, with the project where its home names one.
    pub held: Vec<(Option<PathBuf>, PathBuf)>,
}

impl Homes {
    /// Clears what commands with `toolchain`, which is not the project's own, left in every home. A command that is using a home is not waited for.
    pub fn clear_with(&self, toolchain: &str) -> Result<ClearedWith> {
        let mut all = ClearedWith::default();
        for kept in self.all()? {
            let dir = kept.home.with(toolchain).dir;
            if !is_folder(&dir) {
                continue;
            }
            let Some(_lock) = try_lock(&kept.home.lock)? else {
                all.held.push((kept.project, dir));
                continue;
            };
            all.bytes += bytes_under(&dir).map_err(io_err("cannot measure", &dir))?;
            remove_tree(&dir).map_err(io_err("cannot remove", &dir))?;
        }
        Ok(all)
    }
}

/// The folders in `checks` that each hold what checks of one project or member keep, and when each was last written.
fn units(checks: &Path) -> Result<Vec<(PathBuf, SystemTime)>> {
    if !is_folder(checks) {
        return Ok(vec![]);
    }
    let mut folders = vec![];
    for e in fs::read_dir(checks).map_err(io_err("cannot read", checks))? {
        let path = e.map_err(io_err("cannot read", checks))?.path();
        if is_folder(&path) {
            folders.push(path);
        }
    }
    // A check puts its parts in place by a rename, which the folder around them shows.
    let written = |dir: &Path| fs::symlink_metadata(dir).and_then(|m| m.modified()).unwrap_or(SystemTime::UNIX_EPOCH);
    if folders.iter().any(|d| d.join(PART_RECORD).exists()) {
        return Ok(vec![(checks.to_path_buf(), written(checks))]);
    }
    Ok(folders.into_iter().map(|d| (d.clone(), written(&d))).collect())
}

/// The lock, or none where another holds it.
fn try_lock(path: &Path) -> Result<Option<Lock>> {
    match acquire(path, Some(Duration::ZERO)) {
        Ok(lock) => Ok(Some(lock)),
        Err(e) if e.code == Code::Locked => Ok(None),
        Err(e) => Err(e),
    }
}

impl Kept {
    /// Whether its project is where the home's record says.
    pub fn is_there(&self) -> bool {
        self.project.as_deref().is_none_or(is_there)
    }

    /// Whether a command is using it now.
    pub fn is_held(&self) -> Result<bool> {
        try_lock(&self.home.lock).map(|l| l.is_none())
    }

    fn facts(&self) -> HomeFacts {
        HomeFacts {
            known: self.project.is_some(),
            there: self.is_there(),
            used: self.used.and_then(|t| u64::try_from(t.unix()).ok()).unwrap_or(0),
            held: false,
            change: Change::None,
            editor: false,
            more: true,
        }
    }

    /// Clears the home for `asker`, if it may go, but what has to stay. A command that is using it is not waited for.
    pub fn clear(&self, asker: Asker, now: Time) -> Result<Cleared> {
        let now = u64::try_from(now.unix()).unwrap_or(0);
        // What stays whoever uses it is not even locked.
        if let ClearAction::Leave(why) = decide_clear(asker, now, &self.facts()) {
            return Ok(Cleared::Left(why));
        }
        let Some(lock) = try_lock(&self.home.lock)? else {
            return Ok(match decide_clear(asker, now, &HomeFacts { held: true, ..self.facts() }) {
                ClearAction::Leave(why) => Cleared::Left(why),
                ClearAction::Clear(_) => unreachable!("what is in use is never cleared"),
            });
        };
        // It may have been used, or cleared, since it was read.
        let (project, used) = Home::read_record(&self.home.dir).ok().flatten().unzip();
        let seen = Kept { project: project.filter(|p| Some(p) == self.project.as_ref()), used: used.flatten(), home: self.home.clone() };
        if !is_folder(&self.home.dir) {
            lock.remove()?;
            return Ok(Cleared::Gone { bytes: 0, finished: vec![], change: None, editor: None });
        }
        seen.clear_held(asker, now, lock)
    }

    fn clear_held(&self, asker: Asker, now: u64, lock: Lock) -> Result<Cleared> {
        let dir = &self.home.dir;
        let editor = dir.join(EDITOR);
        let (open, _editor_locks) = opened(&editor)?;
        let p = Project::of_home(self.home.clone(), lock);
        let txn = dir.join(TXN_NAME);
        let (mut change, mut why) = (Change::None, String::new());
        if fs::symlink_metadata(&txn).is_ok() {
            change = Change::CannotFinish;
            match (self.is_there() && self.project.is_some()).then(|| p.can_finish()) {
                None => why = "its project is gone".into(),
                Some(Ok(())) => change = Change::CanFinish,
                Some(Err(e)) => why = e.to_string(),
            }
        }
        let names = || -> Result<Vec<String>> {
            let entries = fs::read_dir(dir).map_err(io_err("cannot read", dir))?;
            entries.map(|e| e.map(|e| e.file_name().to_string_lossy().into_owned()).map_err(io_err("cannot read", dir))).collect()
        };
        let stays = [TXN_NAME, EDITOR, PROJECT_NAME];
        let facts = HomeFacts { change, editor: open, more: names()?.iter().any(|n| !stays.contains(&n.as_str())), ..self.facts() };
        let left = |change: Change, why: String| -> Result<(Option<Unfinished>, Option<PathBuf>)> {
            let change = if change == Change::None { None } else { Some(Unfinished { files: unfinished_files(&txn)?, at: txn.clone(), why }) };
            Ok((change, open.then(|| editor.clone())))
        };
        let mut how = match decide_clear(asker, now, &facts) {
            // What has to stay is named each time, also where it is all that there is.
            ClearAction::Leave(StaysWhy::NothingMore) => {
                let (change, editor) = left(change, why)?;
                p.close()?;
                return Ok(Cleared::Gone { bytes: 0, finished: vec![], change, editor });
            }
            ClearAction::Leave(why) => {
                p.close()?;
                return Ok(Cleared::Left(why));
            }
            ClearAction::Clear(how) => how,
        };
        let mut finished = vec![];
        if how.finish {
            let files = unfinished_files(&txn)?;
            match p.finish() {
                Ok(()) => finished = files,
                // Part of it may be done. The rest stays, as for a change that could never be finished.
                Err(e) => {
                    why = e.to_string();
                    change = Change::CannotFinish;
                    how = match decide_clear(asker, now, &HomeFacts { change, ..facts }) {
                        ClearAction::Clear(how) => how,
                        ClearAction::Leave(why) => {
                            p.close()?;
                            return Ok(Cleared::Left(why));
                        }
                    };
                }
            }
        }
        let (change, editor) = left(if how.leave_change { change } else { Change::None }, why)?;
        let stays = |name: &str| name == TXN_NAME && how.leave_change || name == EDITOR && how.leave_editor || name == PROJECT_NAME && (how.leave_change || how.leave_editor);
        let mut bytes = 0;
        for name in names()?.iter().filter(|n| !stays(n)) {
            let path = dir.join(name);
            bytes += bytes_under(&path).map_err(io_err("cannot measure", &path))?;
            remove_tree(&path).map_err(io_err("cannot remove", &path))?;
        }
        if how.leave_change || how.leave_editor {
            p.close()?;
        } else {
            fs::remove_dir(dir).map_err(io_err("cannot remove", dir))?;
            p.into_lock().remove()?;
        }
        Ok(Cleared::Gone { bytes, finished, change, editor })
    }
}

/// The files of a change that was cut off, by path from the project.
fn unfinished_files(txn: &Path) -> Result<Vec<String>> {
    let mut files: Vec<String> = crate::old::files(txn)?.into_iter().map(|f| f.to_string_lossy().into_owned()).filter(|f| f != JOURNAL_NAME).collect();
    files.sort();
    Ok(files)
}

/// Whether an editor has files open that rack lsp wrote in its folder, with the locks of those that none has: until they are
/// dropped, none opens there anew.
fn opened(editor: &Path) -> Result<(bool, Vec<Lock>)> {
    let mut locks = vec![];
    if !is_folder(editor) {
        return Ok((false, locks));
    }
    let mut each = vec![editor.join(crate::home::OPEN)];
    for e in fs::read_dir(editor).map_err(io_err("cannot read", editor))? {
        each.push(e.map_err(io_err("cannot read", editor))?.path().join(crate::home::HELD));
    }
    for path in each.into_iter().filter(|p| p.is_file()) {
        match try_lock(&path)? {
            Some(lock) => locks.push(lock),
            None => return Ok((true, locks)),
        }
    }
    Ok((false, locks))
}

#[cfg(test)]
#[path = "clear_test.rs"]
mod clear_test;
