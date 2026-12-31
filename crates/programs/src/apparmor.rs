//! The leave that Ubuntu's AppArmor gives a program to make user namespaces (specification section 7.6): a profile that names the command of an
//! installed program, in every version. rack writes it, and nobody but rack: a can says only that its program needs the namespaces.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use rack_failure::{Code, Error, Result};

/// The first line of each profile that rack wrote, by which it knows its own.
const MARK: &str = "# rack wrote this, and removes it with the program.";

/// The setting by which Linux keeps user namespaces from programs that no profile names. It is there where it can be set.
const SETTING: &str = "proc/sys/kernel/apparmor_restrict_unprivileged_userns";

/// The AppArmor of this computer.
#[derive(Debug, Clone)]
pub struct AppArmor {
    root: PathBuf,
    parser: PathBuf,
}

/// A profile that rack writes for a program.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Profile {
    pub file: PathBuf,
    pub text: String,
}

fn io_err(what: &str, path: &Path) -> impl FnOnce(io::Error) -> Error {
    let what = format!("{what} {}", path.display());
    move |e| Error::wrap(Code::Io, e, what)
}

impl AppArmor {
    /// That of a computer whose files lie below `root`.
    pub fn new(root: &Path) -> AppArmor {
        let parser = root.join("usr/sbin/apparmor_parser");
        AppArmor { root: root.into(), parser: if parser.exists() { parser } else { root.join("sbin/apparmor_parser") } }
    }

    /// Whether this Linux can keep user namespaces from programs that no profile names, whether or not it does now.
    pub fn restricts(&self) -> bool {
        self.root.join(SETTING).exists()
    }

    /// Whether it keeps them from such programs now.
    pub fn restricts_now(&self) -> bool {
        fs::read_to_string(self.root.join(SETTING)).is_ok_and(|set| set.trim() != "0")
    }

    /// Whether the program `name` has a profile that rack wrote.
    pub fn gives(&self, name: &str) -> bool {
        fs::read(self.file(name)).is_ok_and(|text| text.starts_with(MARK.as_bytes()))
    }

    fn file(&self, name: &str) -> PathBuf {
        self.folder().join(format!("rack-{name}"))
    }

    fn folder(&self) -> PathBuf {
        self.root.join("etc/apparmor.d")
    }

    /// The profile of the program `name`, whose command lies at one of the paths that `attachment` names.
    pub fn profile(&self, name: &str, attachment: &str) -> Profile {
        let text = format!("{MARK}\nabi <abi/4.0>,\ninclude <tunables/global>\n\nprofile rack-{name} {attachment} flags=(unconfined) {{\n  userns,\n}}\n");
        Profile { file: self.file(name), text }
    }

    fn parse(&self, option: &str, file: &Path) -> Result<()> {
        let ran = Command::new(&self.parser).arg(option).arg(file).env_clear().stdin(Stdio::null()).output().map_err(io_err("cannot start", &self.parser))?;
        if ran.status.success() {
            return Ok(());
        }
        let said = String::from_utf8_lossy(&ran.stderr).trim().to_string();
        Err(Error::new(Code::Io, format!("AppArmor does not take {}: {}", file.display(), if said.is_empty() { ran.status.to_string() } else { said })))
    }

    /// Writes a profile and has it hold from now on. Where AppArmor refuses it, what was there is there again.
    pub fn give(&self, p: &Profile) -> Result<()> {
        let before = match fs::read(&p.file) {
            Err(e) if e.kind() == io::ErrorKind::NotFound => None,
            read => Some(read.map_err(io_err("cannot read", &p.file))?),
        };
        if before.as_ref().is_some_and(|was| !was.starts_with(MARK.as_bytes())) {
            return Err(Error::new(Code::InvalidArgument, format!("{} is there, and rack did not write it: move it away, then install again", p.file.display())));
        }
        rack_project::write_file_atomic(&p.file, p.text.as_bytes(), 0o644)?;
        self.parse("--replace", &p.file).inspect_err(|_| {
            let _ = match &before {
                Some(was) => rack_project::write_file_atomic(&p.file, was, 0o644),
                None => fs::remove_file(&p.file).map_err(io_err("cannot remove", &p.file)),
            };
        })
    }

    /// Takes the profiles away of the programs that `gone` says are, and returns their names.
    pub fn take_away(&self, gone: impl Fn(&str) -> bool) -> Result<Vec<String>> {
        let folder = self.folder();
        let entries = match fs::read_dir(&folder) {
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(vec![]),
            entries => entries.and_then(|d| d.collect::<io::Result<Vec<_>>>()).map_err(io_err("cannot read", &folder))?,
        };
        let mut taken = vec![];
        for e in entries {
            let (at, file) = (e.path(), e.file_name().to_string_lossy().into_owned());
            let Some(name) = file.strip_prefix("rack-").filter(|n| rack_schema::names::is_name(n) && gone(n)) else { continue };
            if !fs::read(&at).map_err(io_err("cannot read", &at))?.starts_with(MARK.as_bytes()) {
                continue;
            }
            self.parse("--remove", &at)?;
            fs::remove_file(&at).map_err(io_err("cannot remove", &at))?;
            taken.push(name.to_string());
        }
        taken.sort();
        Ok(taken)
    }
}
