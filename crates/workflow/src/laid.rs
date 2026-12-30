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

/// Puts the files together of the package `name`, whose programs are these, each with the files that it starts with, and whose build script left the
/// rest.
pub(crate) fn lay(name: &str, programs: &BTreeMap<String, Files>, script: Option<&Script>) -> Result<Laid> {
    let mut laid = Laid::default();
    for (file, data) in programs.values().flatten() {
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
