//! The tables of a rack.toml that make a program of several programs and files (specification section 7.1): `programs`, the other
//! Rattle programs that belong to it; `downloads`, what rack fetches for its build script and its files, each pinned by its digest;
//! and `files`, the folder that is installed.

use std::collections::BTreeMap;

use toml_edit::Item;

use crate::Error;
use crate::encode::{m, string_map};
use crate::fields::{UNKNOWN, bounded_text, check_digest, check_https_url, check_version, field_error, join, one_of};
use crate::json::Value;
use crate::layout::{LaidFrom, LaidPath, Layout, NotLaid, decide_layout};
use crate::manifest::{File, quoted};
use crate::names::{NAME_RULE, is_name};

pub(crate) const NOTICE: &str = "notice";
pub(crate) const PROGRAMS: &str = "programs";
pub(crate) const DOWNLOADS: &str = "downloads";
pub(crate) const FILES: &str = "files";

const URL: &str = "url";
const SHA256: &str = "sha256";
const LICENSE: &str = "license";
const UNPACK: &str = "unpack";
const SYSTEM: &str = "system";

const PROGRAM: &str = "program";
const SCRIPT: &str = "script";

/// The archives that rack unpacks, by the ending of their address.
pub const ARCHIVES: [&str; 3] = [".tar.gz", ".tgz", ".tar.xz"];

/// Something that rack fetches from its maker, and takes only with this digest.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Download {
    pub url: String,
    pub sha256: String,
    /// Its maker's licence, as they name it.
    pub license: String,
    /// Whether it is an archive that is unpacked, and else it is one file as it came.
    pub unpack: bool,
    /// The one system that it is for, `linux` or `macos`; without it, for every one.
    pub system: Option<String>,
}

impl Download {
    /// The name of the file, the last part of its address.
    pub fn file_name(&self) -> &str {
        let path = self.url.split(['?', '#']).next().unwrap_or_default();
        path.rsplit('/').next().unwrap_or_default()
    }
}

/// Where a file or folder that is installed is from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FileSource {
    /// `program:NAME`: the executable of the project's own program, or of one that it names.
    Program(String),
    /// `script:PATH`: what the build script wrote there in its OUT_DIR.
    Script(String),
    /// `DOWNLOAD:PATH`: what lies there in a download.
    Download(String, String),
    /// `PATH`: what lies there in the project's own folder.
    Own(String),
}

/// What makes a program one of several programs and files. Each part may be empty.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Several {
    /// What whoever installs the program is told of it.
    pub notice: Option<String>,
    /// The other programs, each with its exact version.
    pub programs: BTreeMap<String, String>,
    pub downloads: BTreeMap<String, Download>,
    /// The installed folder: what lies at each path of it. Empty, the program is its own executable alone.
    pub files: BTreeMap<String, FileSource>,
}

/// Whether every part of a relative path is a plain name: ASCII letters, digits, `.`, `_`, `-` and `+`, and no `.` first, so that none leads out of
/// its folder, is hidden, or is rack's own.
pub fn is_plain_path(s: &str) -> bool {
    let part = |p: &str| !p.is_empty() && !p.starts_with('.') && p.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-' | b'+'));
    s.len() <= 240 && s.split('/').all(part)
}

const PATH_RULE: &str = "a relative path of plain names: letters, digits, '.', '_', '-' and '+', and none starts with '.'";

impl FileSource {
    fn read(s: &str) -> FileSource {
        match s.split_once(':') {
            None => FileSource::Own(s.into()),
            Some((PROGRAM, name)) => FileSource::Program(name.into()),
            Some((SCRIPT, path)) => FileSource::Script(path.into()),
            Some((download, path)) => FileSource::Download(download.into(), path.into()),
        }
    }

    /// As rack.toml has it.
    pub fn text(&self) -> String {
        match self {
            FileSource::Program(name) => format!("{PROGRAM}:{name}"),
            FileSource::Script(path) => format!("{SCRIPT}:{path}"),
            FileSource::Download(download, path) => format!("{download}:{path}"),
            FileSource::Own(path) => path.clone(),
        }
    }

    fn path(&self) -> Option<&str> {
        match self {
            FileSource::Program(_) => None,
            FileSource::Script(path) | FileSource::Download(_, path) | FileSource::Own(path) => Some(path),
        }
    }

    fn laid(&self) -> LaidFrom {
        match self {
            FileSource::Program(name) => LaidFrom::Program(name.clone()),
            FileSource::Script(_) => LaidFrom::Script,
            FileSource::Download(name, _) => LaidFrom::Download(name.clone()),
            FileSource::Own(_) => LaidFrom::Own,
        }
    }
}

/// A path as a disk has it that does not tell upper from lower case.
fn laid_path(path: &str) -> LaidPath {
    path.split('/').map(str::to_ascii_lowercase).collect()
}

impl Several {
    pub fn is_empty(&self) -> bool {
        *self == Several::default()
    }

    /// The fields that are there, in the order in which rack writes them.
    fn given(&self) -> impl Iterator<Item = &'static str> {
        let all = [(NOTICE, self.notice.is_some()), (PROGRAMS, !self.programs.is_empty()), (DOWNLOADS, !self.downloads.is_empty()), (FILES, !self.files.is_empty())];
        all.into_iter().filter(|(_, given)| *given).map(|(name, _)| name)
    }

    /// The first field that is there.
    pub fn first(&self) -> Option<&'static str> {
        self.given().next()
    }

    pub(crate) fn read(file: &File) -> Result<Several, Error> {
        let string = |path: &str, item: &Item| item.as_str().map(str::to_string).ok_or_else(|| file.error(path, format!("must be a string, not {}", item.type_name())));
        let entries = |name: &str| match file.item(name) {
            None => Ok::<_, Error>(vec![]),
            Some(item) => {
                let table = item.as_table_like().ok_or_else(|| file.error(name, format!("must be a table, not {}", item.type_name())))?;
                Ok(table.iter().map(|(key, item)| (key.to_string(), item)).collect::<Vec<_>>())
            }
        };
        let mut several = Several { notice: file.item(NOTICE).map(|item| string(NOTICE, item)).transpose()?, ..Several::default() };
        for (name, item) in entries(PROGRAMS)? {
            let path = join(PROGRAMS, &name);
            let asked = string(&path, item)?;
            let version = asked.strip_prefix('=').ok_or_else(|| file.error(&path, format!("{asked:?} is not an exact version, such as \"=1.2.3\": programs that belong together are installed at one version of each")))?;
            several.programs.insert(name, version.into());
        }
        for (name, item) in entries(DOWNLOADS)? {
            let at = join(DOWNLOADS, &name);
            let table = item.as_table_like().ok_or_else(|| file.error(&at, format!("must be a table, not {}", item.type_name())))?;
            if let Some((field, _)) = table.iter().find(|(field, _)| ![URL, SHA256, LICENSE, UNPACK, SYSTEM].contains(field)) {
                return Err(file.error(&join(&at, field), UNKNOWN));
            }
            let optional = |field: &str| table.get(field).map(|item| string(&join(&at, field), item)).transpose();
            let required = |field: &str| optional(field)?.ok_or_else(|| file.error(&at, format!("has no {field}")));
            let unpack = match table.get(UNPACK) {
                None => false,
                Some(item) => item.as_bool().ok_or_else(|| file.error(&join(&at, UNPACK), format!("must be a boolean, not {}", item.type_name())))?,
            };
            several.downloads.insert(name, Download { url: required(URL)?, sha256: required(SHA256)?, license: required(LICENSE)?, unpack, system: optional(SYSTEM)? });
        }
        for (path, item) in entries(FILES)? {
            let from = string(&join(FILES, &path), item)?;
            several.files.insert(path, FileSource::read(&from));
        }
        Ok(several)
    }

    /// Checks every value, and that they are of one program, which is the project's own, `name`.
    pub(crate) fn check(&self, name: &str) -> Result<(), Error> {
        if let Some(s) = &self.notice {
            bounded_text(1, 120)(s, NOTICE)?;
        }
        for (program, version) in &self.programs {
            let path = join(PROGRAMS, program);
            if !is_name(program) {
                return Err(field_error(&path, format!("{program:?} is not {NAME_RULE}")));
            }
            if program == name {
                return Err(field_error(&path, "is the project itself, whose own program needs no line here"));
            }
            check_version(version, &path)?;
        }
        for (download, d) in &self.downloads {
            let path = join(DOWNLOADS, download);
            if !is_name(download) || [PROGRAM, SCRIPT].contains(&download.as_str()) {
                return Err(field_error(&path, format!("{download:?} is not {NAME_RULE}, other than {PROGRAM} and {SCRIPT}")));
            }
            check_https_url(&d.url, &join(&path, URL))?;
            check_digest(&d.sha256, &join(&path, SHA256))?;
            bounded_text(1, 200)(&d.license, &join(&path, LICENSE))?;
            if let Some(s) = &d.system {
                one_of(&["linux", "macos"])(s, &join(&path, SYSTEM))?;
            }
            if d.unpack && !ARCHIVES.iter().any(|ending| d.file_name().ends_with(ending)) {
                return Err(field_error(&join(&path, UNPACK), format!("{:?} is no archive that rack unpacks: its address ends with none of {}", d.file_name(), ARCHIVES.join(", "))));
            }
            if !d.unpack && !is_plain_path(d.file_name()) {
                return Err(field_error(&join(&path, URL), "ends with no plain file name, which the file is kept by"));
            }
        }
        for (path, from) in &self.files {
            let at = join(FILES, path);
            if !is_plain_path(path) {
                return Err(field_error(&at, format!("{path:?} is not {PATH_RULE}")));
            }
            if let Some(s) = from.path().filter(|s| !is_plain_path(s)) {
                return Err(field_error(&at, format!("{s:?} is not {PATH_RULE}")));
            }
        }
        self.check_layout(name)
    }

    fn check_layout(&self, name: &str) -> Result<(), Error> {
        if self.files.is_empty() {
            return match self.programs.keys().next() {
                Some(program) => Err(field_error(&join(PROGRAMS, program), format!("is installed nowhere: [{FILES}] has to name every file of the installed folder"))),
                None => Ok(()),
            };
        }
        let files = self.files.iter().map(|(path, from)| (laid_path(path), from.laid())).collect();
        let layout = Layout { name: name.into(), programs: self.programs.keys().cloned().collect(), downloads: self.downloads.keys().cloned().collect(), files };
        let Err(why) = decide_layout(&layout) else { return Ok(()) };
        let written = |laid: &LaidPath| self.files.keys().find(|p| laid_path(p) == *laid).expect("a path of the table").clone();
        let of = |from: LaidFrom| join(FILES, self.files.iter().find(|(_, f)| f.laid() == from).expect("a source of the table").0);
        Err(match why {
            NotLaid::NoCommand => field_error(FILES, format!("has no {name:?}: the file with the project's name is the command")),
            NotLaid::Inside { outer, inner } if outer == inner => {
                let both: Vec<&String> = self.files.keys().filter(|p| laid_path(p) == outer).collect();
                field_error(&join(FILES, both[1]), format!("differs from {:?} only in case, and some disks take the two for one", both[0]))
            }
            NotLaid::Inside { outer, inner } => field_error(&join(FILES, &written(&inner)), format!("lies inside {:?}, which another line fills", written(&outer))),
            NotLaid::UnknownProgram(n) => field_error(&of(LaidFrom::Program(n.clone())), format!("{n} is neither this project nor in [{PROGRAMS}]")),
            NotLaid::UnknownDownload(n) => field_error(&of(LaidFrom::Download(n.clone())), format!("{n} is not in [{DOWNLOADS}]")),
            NotLaid::Unplaced(n) => field_error(FILES, format!("has no \"{PROGRAM}:{n}\": every program has to lie in the installed folder")),
        })
    }

    /// What a lock rests on of it.
    pub(crate) fn members(&self) -> Vec<crate::json::Member> {
        let mut members = vec![];
        if let Some(s) = &self.notice {
            members.push(m(NOTICE, Value::str(s)));
        }
        if !self.programs.is_empty() {
            members.push(m(PROGRAMS, string_map(&self.programs)));
        }
        if !self.downloads.is_empty() {
            let of = |d: &Download| {
                let mut fields = vec![m(URL, Value::str(&d.url)), m(SHA256, Value::str(&d.sha256)), m(LICENSE, Value::str(&d.license))];
                fields.extend(d.unpack.then(|| m(UNPACK, Value::Bool(true))));
                fields.extend(d.system.as_ref().map(|s| m(SYSTEM, Value::str(s))));
                Value::obj(fields)
            };
            members.push(m(DOWNLOADS, Value::obj(self.downloads.iter().map(|(name, d)| m(name, of(d))).collect::<Vec<_>>())));
        }
        if !self.files.is_empty() {
            members.push(m(FILES, string_map(&self.files.iter().map(|(path, from)| (path.clone(), from.text())).collect())));
        }
        members
    }

    /// The tables as rack writes them in a new rack.toml.
    pub(crate) fn text(&self) -> String {
        let mut out = String::new();
        if !self.programs.is_empty() {
            out.push_str(&format!("\n[{PROGRAMS}]\n"));
            self.programs.iter().for_each(|(name, version)| out.push_str(&format!("{name} = {}\n", quoted(&format!("={version}")))));
        }
        for (name, d) in &self.downloads {
            out.push_str(&format!("\n[{DOWNLOADS}.{name}]\n"));
            for (field, value) in [(URL, Some(&d.url)), (SHA256, Some(&d.sha256)), (LICENSE, Some(&d.license)), (SYSTEM, d.system.as_ref())] {
                if let Some(s) = value {
                    out.push_str(&format!("{field} = {}\n", quoted(s)));
                }
            }
            if d.unpack {
                out.push_str(&format!("{UNPACK} = true\n"));
            }
        }
        if !self.files.is_empty() {
            out.push_str(&format!("\n[{FILES}]\n"));
            self.files.iter().for_each(|(path, from)| out.push_str(&format!("\"{path}\" = {}\n", quoted(&from.text()))));
        }
        out
    }
}
