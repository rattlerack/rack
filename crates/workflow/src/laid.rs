//! The folder of an installed package (section 7.6): at its top the programs that a build of it made, and beside them all that its build script left
//! in the folder that RACK_INSTALL_DIR names.

use std::collections::BTreeMap;
use std::fs;
use std::os::unix::fs::PermissionsExt;

use rack_failure::{Code, Error, Result};
use rack_programs::{File, commands};
use rack_project::SCRIPT_FILE;

use crate::frozen::Files;
use crate::kept::io_err;
use crate::script::{INSTALL_DIR, Script};
use crate::staged::{Staged, StagedRun};

/// The most that is installed of one package.
pub(crate) const MAX_BYTES: u64 = 2 << 30;
pub(crate) const MAX_FILES: usize = 20_000;

/// The files of an installed package, by their paths there.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub(crate) struct Laid {
    pub files: BTreeMap<String, File>,
    /// Those of them, at the top, that are its commands.
    pub commands: Vec<String>,
    /// Those that can be started and that Rattle did not make.
    pub foreign: Vec<String>,
}

/// Whether a path leads to a file in the folder that it is taken from, whatever its names are.
pub(crate) fn stays_inside(path: &str) -> bool {
    !path.contains('\0') && path.split('/').all(|name| !matches!(name, "" | "." | ".."))
}

fn refused(why: String) -> Error {
    Error::new(Code::BuildFailed, format!("{SCRIPT_FILE}: {why}")).with("file", SCRIPT_FILE)
}

/// The path, or a folder on the way to it, and the one in `spelled` that differs from it only by upper and lower case, if there is one. A Mac's disk and
/// Windows' take the two for one, so that one would be written over the other. `spelled` has each path that was here before by its lower case.
fn other_case(spelled: &mut BTreeMap<String, String>, path: &str) -> Option<(String, String)> {
    let ends = path.match_indices('/').map(|(at, _)| at).chain([path.len()]);
    ends.map(|end| &path[..end]).find_map(|part| {
        let there = spelled.entry(part.to_lowercase()).or_insert_with(|| part.to_string());
        (there != part).then(|| (part.to_string(), there.clone()))
    })
}

/// Puts the files together of the package `name`, whose programs are these, each with the files that it starts with, and whose build script left the
/// rest.
pub(crate) fn lay(name: &str, programs: &BTreeMap<String, Files>, script: Option<&Script>) -> Result<Laid> {
    let (mut laid, mut spelled) = (Laid::default(), BTreeMap::new());
    for (file, data) in programs.values().flatten() {
        // No two of them differ so: the name of a crate has no capital.
        other_case(&mut spelled, file);
        laid.files.insert(file.clone(), File { data: data.clone(), executable: true });
    }
    let left = script.map(Script::installs).transpose()?.unwrap_or_default();
    let mut bytes = 0;
    if left.len() > MAX_FILES {
        return Err(refused(format!("it left {} files in {INSTALL_DIR}, and at most {MAX_FILES} are installed", left.len())));
    }
    for (path, from) in left {
        let meta = fs::metadata(&from).map_err(io_err("cannot read", &from))?;
        bytes += meta.len();
        if bytes > MAX_BYTES {
            return Err(refused(format!("it left more than {} GiB in {INSTALL_DIR}, which is the most that is installed", MAX_BYTES >> 30)));
        }
        let top = path.split('/').next().unwrap_or_default();
        if laid.files.contains_key(top) && programs.values().any(|files| files.contains_key(top)) {
            return Err(refused(format!("it left {path} in {INSTALL_DIR}, where the program {top} of the package goes: give it another name")));
        }
        if let Some((new, old)) = other_case(&mut spelled, &path) {
            return Err(refused(format!("{new} and {old} would be installed together, and differ only in upper and lower case, which a Mac takes for one name: give what it leaves in {INSTALL_DIR} another")));
        }
        let executable = meta.permissions().mode() & 0o111 != 0;
        if executable {
            laid.foreign.push(path.clone());
        }
        laid.files.insert(path, File { data: fs::read(&from).map_err(io_err("cannot read", &from))?, executable });
    }
    let started: Vec<&str> = laid.files.iter().filter(|(path, f)| f.executable && !path.contains('/')).map(|(path, _)| path.as_str()).collect();
    laid.commands = commands(name, &started, &programs.keys().map(String::as_str).collect::<Vec<_>>());
    if let Some(refuse) = laid.commands.iter().find(|c| *c != name && rack_schema::names::standard_command(c)) {
        return Err(Error::new(Code::InvalidManifest, format!("the program {refuse} would hide the standard command of that name: give it another name")));
    }
    Ok(laid)
}

/// The folder of the package that `st` stages alone, with all that `run`, a build of it, made.
pub(crate) fn laid_of(st: &Staged, run: &StagedRun) -> Result<Laid> {
    let mut programs: BTreeMap<String, Files> = BTreeMap::new();
    for (name, at) in &run.artifacts {
        let file = at.file_name().unwrap_or_default().to_string_lossy().into_owned();
        // Bazel names a program by its crate.
        let file = if file == *name { st.first_artifact(name) } else { file };
        programs.entry(st.member(name).program().into()).or_default().insert(file, fs::read(at).map_err(io_err("cannot read", at))?);
    }
    if programs.is_empty() {
        return Err(Error::new(Code::Internal, "the build left no program"));
    }
    let package = st.member(&st.targets[0]).package();
    lay(package, &programs, st.scripts.get(package))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_that_differ_only_by_case_are_found_in_every_folder() {
        for (paths, want) in [
            (&["viewer", "share/a.ttf", "share/b.ttf", "a.ttf"][..], None),
            (&["viewer", "Viewer"], Some(("Viewer", "viewer"))),
            (&["share/a.ttf", "share/A.ttf"], Some(("share/A.ttf", "share/a.ttf"))),
            // One folder on such a disk, and two on another.
            (&["share/a.ttf", "Share/b.ttf"], Some(("Share", "share"))),
            (&["share", "Share/b.ttf"], Some(("Share", "share"))),
            (&["\u{e9}t\u{e9}", "\u{c9}T\u{c9}"], Some(("\u{c9}T\u{c9}", "\u{e9}t\u{e9}"))),
        ] {
            let mut spelled = BTreeMap::new();
            let found = paths.iter().find_map(|path| other_case(&mut spelled, path));
            assert_eq!(found, want.map(|(new, old)| (new.to_string(), old.to_string())), "{paths:?}");
        }
    }
}
