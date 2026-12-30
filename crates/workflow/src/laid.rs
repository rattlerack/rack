//! The folder of a program of several programs and files, put together from what a build of its project left (sections 7.1 and 7.6): each
//! line of [files] with what lies where it names it.

use std::collections::BTreeMap;
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};

use rack_failure::{Code, Error, Result};
use rack_programs::File;
use rack_project::{MANIFEST_FILE, SCRIPT_FILE};
use rack_schema::{FileSource, Manifest};

use crate::consumer::Env;
use crate::frozen::Files;
use crate::kept::io_err;
use crate::script::Script;

/// The most that is installed of one program.
pub(crate) const MAX_BYTES: u64 = 2 << 30;
pub(crate) const MAX_FILES: usize = 20_000;

/// What a program is put together from.
pub(crate) struct From<'a> {
    pub manifest: &'a Manifest,
    /// The project's folder.
    pub folder: PathBuf,
    /// The files of each program, its own and those that it names, by the program's name.
    pub programs: &'a BTreeMap<String, Files>,
    /// Its build script, once that has run.
    pub script: Option<&'a Script>,
}

/// The files of an installed program, by their paths there.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub(crate) struct Laid {
    pub files: BTreeMap<String, File>,
    /// Those that can be started and that Rattle did not make.
    pub foreign: Vec<String>,
}

fn refused(path: &str, why: impl std::fmt::Display) -> Error {
    Error::new(Code::InvalidManifest, format!("{MANIFEST_FILE}: files.{path}: {why}")).with("file", MANIFEST_FILE)
}

/// The files at `from`, which is one or a folder of some, each by the path that it is to have, from `to` on. A link is followed as long as it
/// stays in `root`. Hidden files are none of them.
fn below(root: &Path, from: &Path, line: &str, to: &str, open: &mut Vec<PathBuf>, out: &mut Vec<(String, PathBuf)>) -> Result<()> {
    let real = fs::canonicalize(from).map_err(io_err("cannot read", from))?;
    if !real.starts_with(root) {
        return Err(refused(line, format!("{} is a link that leads out of {}", from.display(), root.display())));
    }
    let meta = fs::metadata(&real).map_err(io_err("cannot read", &real))?;
    if meta.is_file() {
        out.push((to.into(), real));
        return if out.len() > MAX_FILES { Err(refused(line, format!("more than {MAX_FILES} files would be installed"))) } else { Ok(()) };
    }
    if !meta.is_dir() || open.contains(&real) {
        return Err(refused(line, format!("{} is neither a file nor a folder of files", from.display())));
    }
    open.push(real.clone());
    let mut entries = fs::read_dir(&real).and_then(|d| d.collect::<std::io::Result<Vec<_>>>()).map_err(io_err("cannot read", &real))?;
    entries.sort_by_key(|e| e.file_name());
    for e in entries {
        let Ok(name) = e.file_name().into_string() else { return Err(refused(line, format!("the name of {} is not UTF-8", e.path().display()))) };
        if !name.starts_with('.') {
            below(root, &e.path(), line, &format!("{to}/{name}"), open, out)?;
        }
    }
    open.pop();
    Ok(())
}

/// Puts the files together. The downloads that it takes some from are held until then.
pub(crate) fn lay(e: &Env, from: &From, offline: bool) -> Result<Laid> {
    let m = from.manifest;
    let mut laid = Laid::default();
    let mut total = 0;
    let mut put = |line: &str, path: String, file: File, rattle: bool| {
        total += file.data.len() as u64;
        if total > MAX_BYTES {
            return Err(refused(line, format!("more than {MAX_BYTES} bytes would be installed")));
        }
        if file.executable && !rattle {
            laid.foreign.push(path.clone());
        }
        match laid.files.insert(path.clone(), file) {
            Some(_) => Err(refused(line, format!("{path} is there from another line"))),
            None => Ok(()),
        }
    };
    if m.several.files.is_empty() {
        for (name, data) in &from.programs[&m.name] {
            put(name, name.clone(), File { data: data.clone(), executable: true }, true)?;
        }
        return Ok(laid);
    }
    let takes_downloads = m.several.files.values().any(|s| matches!(s, FileSource::Download(..)));
    let _in_use = if takes_downloads { crate::downloads::ready(e, m, offline)? } else { vec![] };
    for (path, source) in &m.several.files {
        let (root, rel, missing) = match source {
            FileSource::Program(name) => {
                // Beside the program, on macOS, the library with its foreign code.
                for (file, data) in &from.programs[name] {
                    let to = if file == name { path.clone() } else { path.rsplit_once('/').map_or(file.clone(), |(folder, _)| format!("{folder}/{file}")) };
                    put(path, to, File { data: data.clone(), executable: true }, true)?;
                }
                continue;
            }
            FileSource::Script(rel) => {
                let script = from.script.ok_or_else(|| refused(path, format!("{} is what a build script leaves, and {} has no {SCRIPT_FILE}", source.text(), m.name)))?;
                (script.out(), rel, format!("{SCRIPT_FILE} left no {rel} in its OUT_DIR"))
            }
            FileSource::Download(name, rel) => {
                let (_, d) = crate::downloads::here(e, m).find(|(n, _)| *n == name).ok_or_else(|| refused(path, format!("the download {name} is for another system")).with("check", "host"))?;
                (crate::downloads::folder(e, d), rel, format!("the download {name} has no {rel}"))
            }
            FileSource::Own(rel) => (from.folder.clone(), rel, format!("{} has no {rel}", from.folder.display())),
        };
        let at = root.join(rel);
        if fs::symlink_metadata(&at).is_err() {
            return Err(refused(path, missing));
        }
        let mut found = vec![];
        below(&fs::canonicalize(&root).map_err(io_err("cannot read", &root))?, &at, path, path, &mut vec![], &mut found)?;
        if found.is_empty() {
            return Err(refused(path, format!("{} has no file", at.display())));
        }
        for (to, from) in found {
            let started = fs::metadata(&from).map_err(io_err("cannot read", &from))?.permissions().mode() & 0o111 != 0;
            let data = fs::read(&from).map_err(io_err("cannot read", &from))?;
            put(path, to, File { data, executable: started }, false)?;
        }
    }
    match laid.files.get(&m.name) {
        Some(command) if command.executable => Ok(laid),
        Some(_) => Err(refused(&m.name, "it is the command, and is no file that can be started: give it the right to be, as chmod +x does")),
        None => Err(refused(&m.name, "it is the command, and is a folder")),
    }
}
