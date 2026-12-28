//! The `.rack/` that earlier racks kept in every project. Nothing in it is read as a result: a project can come from
//! somebody else, with a `.rack/` of theirs. What cannot be made again is moved out, what rack made is removed, and what
//! rack did not make stays.

use std::fs;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::time::Duration;

use rack_failure::{Code, Error, Result};

use crate::folders::is_folder;
use crate::home::{EDITOR, HELD, REPORTS};
use crate::manifest::sha256;
use crate::{Project, STATE_DIR, TEMP_PREFIX, Wait, acquire, acquire_telling, bytes_under, ensure_private_dir, remove_tree, user_name, write_file_atomic};

const LOCK: &str = "project.lock";
const TXN: &str = "txn";
/// All that a rack ever kept there, by name.
const MADE: [&str; 11] = ["out", REPORTS, "check", "doc", EDITOR, TXN, "toolchain", "sdk", "registry", "bazel", LOCK];
/// What the name of a copy of a file that was edited by hand has in it.
const EDITED: &str = ".hand-edited-";

fn io_err(what: &str, path: &Path) -> impl FnOnce(std::io::Error) -> Error {
    let what = format!("{what} {}", path.display());
    move |e| Error::wrap(Code::Io, e, what)
}

fn names(dir: &Path) -> Result<Vec<String>> {
    let mut names = vec![];
    for e in fs::read_dir(dir).map_err(io_err("cannot read", dir))? {
        names.push(e.map_err(io_err("cannot read", dir))?.file_name().to_string_lossy().into_owned());
    }
    names.sort();
    Ok(names)
}

/// Every regular file below a folder, by path from it. No link is followed.
pub(crate) fn files(dir: &Path) -> Result<Vec<PathBuf>> {
    fn walk(dir: &Path, rel: &Path, out: &mut Vec<PathBuf>) -> Result<()> {
        for name in names(&dir.join(rel))? {
            let rel = rel.join(name);
            let info = fs::symlink_metadata(dir.join(&rel)).map_err(io_err("cannot read", &dir.join(&rel)))?;
            if info.is_dir() {
                walk(dir, &rel, out)?;
            } else if info.is_file() {
                out.push(rel);
            }
        }
        Ok(())
    }
    let mut out = vec![];
    walk(dir, Path::new(""), &mut out)?;
    Ok(out)
}

/// A size for a person.
fn shown(bytes: u64) -> String {
    match bytes {
        0..=1023 => format!("{bytes} bytes"),
        1024..=1_048_575 => format!("{} KiB", bytes / 1024),
        _ => format!("{} MiB", bytes / 1_048_576),
    }
}

/// Copies a file, and reads the copy again: the file is about to be removed, and may be on another disk.
fn copy(from: &Path, to: &Path) -> Result<()> {
    let data = fs::read(from).map_err(io_err("cannot read", from))?;
    ensure_private_dir(to.parent().expect("a copy lies in a folder"))?;
    write_file_atomic(to, &data, 0o600)?;
    if fs::read(to).map_err(io_err("cannot read", to))? != data {
        return Err(Error::new(Code::Io, format!("{} is not the copy of {} that was written", to.display(), from.display())));
    }
    Ok(())
}

/// Whose the folder is and what to do about it, where it is another user's: root's, once root built the project.
fn whose(old: &Path) -> String {
    // SAFETY: getuid has no preconditions and cannot fail.
    let me = unsafe { libc::getuid() };
    match fs::symlink_metadata(old) {
        Ok(m) if m.uid() != me => format!(". It belongs to {}: with sudo, remove it or give it back to the project's owner", user_name(m.uid())),
        _ => String::new(),
    }
}

impl Project {
    /// Ends the `.rack/` that an earlier rack left in `folder`, the project's or a member's, and says so. Where it cannot, as in
    /// a project that nobody may write to, it warns, once: nothing there is read. A rack or an editor that still works there is
    /// waited for or left alone.
    pub fn end_old_state(&self, folder: &Path, wait: Wait) -> Result<()> {
        let old = folder.join(STATE_DIR);
        if self.state("") == old {
            return Ok(());
        }
        match fs::symlink_metadata(&old) {
            Ok(m) if m.is_dir() => {}
            Ok(m) if m.is_symlink() => {
                let text = format!("{} is a link, which rack leaves as it is: it keeps nothing there any more, so remove it when you like", old.display());
                if self.home().tells_first(&text) {
                    wait.progress.note(text);
                }
                return Ok(());
            }
            _ => return Ok(()),
        }
        match self.end_in(&old, wait) {
            Err(e) if e.code != Code::Locked => {
                let text = format!("{} is of an earlier rack and cannot be removed: {e}. rack reads nothing there{}", old.display(), whose(&old));
                if self.home().tells_first(&text) {
                    wait.progress.warning(text);
                }
                Ok(())
            }
            ended => ended,
        }
    }

    fn end_in(&self, old: &Path, wait: Wait) -> Result<()> {
        let made = |name: &String| MADE.contains(&name.as_str()) || name.starts_with(TEMP_PREFIX);
        if !names(old)?.iter().any(made) {
            return Ok(());
        }
        // An earlier rack that works there holds this.
        let lock = old.join(LOCK);
        let held = if lock.is_file() { Some(acquire_telling(&lock, wait)?) } else { None };
        let editing = self.is_edited(&old.join(EDITOR))?;

        let reports = old.join(REPORTS);
        for name in if is_folder(&reports) { names(&reports)? } else { vec![] } {
            if name.contains(EDITED) && reports.join(&name).is_file() {
                let to = self.home().replaced.join(&name);
                copy(&reports.join(&name), &to)?;
                wait.progress.note(format!("the copy of a file that was edited by hand is now {}", to.display()));
            }
        }
        self.keep_unfinished(&old.join(TXN), wait)?;

        let (mut bytes, mut left) = (0, vec![]);
        for name in names(old)? {
            if !made(&name) {
                left.push(name);
            } else if editing && name == EDITOR {
                wait.progress.note(format!("an editor still uses {}: it goes once that editor is closed", old.join(&name).display()));
            } else if name != LOCK {
                bytes += bytes_under(&old.join(&name)).unwrap_or(0);
                remove_tree(&old.join(&name)).map_err(io_err("cannot remove", &old.join(&name)))?;
            }
        }
        if editing {
            return Ok(());
        }
        if let Some(held) = held {
            fs::remove_file(&lock).map_err(io_err("cannot remove", &lock))?;
            held.release()?;
        }
        let shown = shown(bytes);
        if left.is_empty() {
            fs::remove_dir(old).map_err(io_err("cannot remove", old))?;
            wait.progress.note(format!("removed {} ({shown}): rack now keeps this in its cache, and `rack path` says where", old.display()));
        } else {
            wait.progress.note(format!("removed what rack kept in {} ({shown}): it is in rack's cache now, and `rack path` says where. Left there, as rack did not make it: {}", old.display(), left.join(", ")));
        }
        Ok(())
    }

    /// Whether an editor's server works in the folder.
    fn is_edited(&self, editor: &Path) -> Result<bool> {
        for name in if is_folder(editor) { names(editor)? } else { vec![] } {
            let held = editor.join(name).join(HELD);
            if held.is_file() {
                match acquire(&held, Some(Duration::ZERO)) {
                    Ok(free) => free.release()?,
                    Err(e) if e.code == Code::Locked => return Ok(true),
                    Err(e) => return Err(e),
                }
            }
        }
        Ok(false)
    }

    /// Keeps the files of a change that an earlier rack was cut off in. The check of the lock then says what to do.
    fn keep_unfinished(&self, txn: &Path, wait: Wait) -> Result<()> {
        if !is_folder(txn) {
            return Ok(());
        }
        let files = files(txn)?;
        if files.is_empty() {
            return Ok(());
        }
        let mut all = String::new();
        for f in &files {
            let data = fs::read(txn.join(f)).map_err(io_err("cannot read", &txn.join(f)))?;
            all.push_str(&format!("{}  {}\n", sha256(&data), f.display()));
        }
        let to = self.home().replaced.join(format!("unfinished-{}", &sha256(all.as_bytes())[..16]));
        files.iter().try_for_each(|f| copy(&txn.join(f), &to.join(f)))?;
        wait.progress.warning(format!("an earlier rack was cut off while it changed this project's files. What it would have written is in {}, and the project's files are as they were found", to.display()));
        Ok(())
    }
}

#[cfg(test)]
#[path = "old_test.rs"]
mod old_test;
