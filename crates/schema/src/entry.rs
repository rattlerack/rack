//! A can's entry in the index of cans (specification section 8.4): cans/NAME.toml, which says who
//! owns the can and, for each version, where its source is and what its archive's digest is.

use std::collections::BTreeMap;

use toml_edit::{Document, Item, Table, Value as Toml};

use crate::Error;
use crate::documents::{MAX_REASON_CHARACTERS, Status};
use crate::fields::*;
use crate::libraries::Libraries;
use crate::publish::check_repo;

/// The most bytes of an entry.
pub const MAX_ENTRY_BYTES: usize = 256 << 10;

/// The folder a version gives when its can is its repository's root.
pub const ROOT_FOLDER: &str = ".";

const FIELDS: [&str; 5] = ["schema", "owner", "owner-id", "bot", "version"];
const VERSION_FIELDS: [&str; 12] = ["version", "repository", "folder", "commit", "sha256", "recipe", "foreign", GIVEN, "packages", LEFT_OUT, "yanked", "revoked"];
/// The field that has the libraries of the toolchain that the crates of the package are given.
const GIVEN: &str = "libraries";
/// The field that names the licence files of the author's that are not known texts and not in the can.
const LEFT_OUT: &str = "licences-left-out";
/// The most files that it names.
const MAX_LEFT_OUT: usize = 32;

/// What the index says of a can.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Entry {
    /// The can's name, which is the file's.
    pub name: String,
    /// The owner's GitHub login.
    pub owner: String,
    /// The owner's numeric GitHub id, which stays theirs when a login is given up and taken by
    /// someone else.
    pub owner_id: u64,
    /// The registry looks for new versions of the can, where a recipe packages its newest one: true
    /// unless the entry says otherwise.
    pub bot: bool,
    pub versions: Vec<EntryVersion>,
}

/// One version of a can: its source, exactly, and whether it is withdrawn.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EntryVersion {
    pub version: String,
    /// `https://github.com/OWNER/REPO`.
    pub repository: String,
    /// The can's folder from the repository's root, or [`ROOT_FOLDER`].
    pub folder: String,
    /// The full commit the source is at.
    pub commit: String,
    /// The SHA-256 of the can's archive.
    pub sha256: String,
    /// The SHA-256 of the index's recipe that packages it, or none when its author does.
    pub recipe: Option<String>,
    /// The cans below it that call C, sorted, of a version that a recipe packages: its BUILD.bazel names them, and neither the recipe nor the
    /// author's source tells which they are.
    pub foreign: Vec<String>,
    /// The libraries of the toolchain that the crates of a version which a recipe packages are given beside std, by the name of the crate, with
    /// `.tests` for what its tests alone are given and `.build` for its build script: its BUILD.bazel gives them, as the compiler asked for them when it was prepared.
    pub libraries: BTreeMap<String, Libraries>,
    /// The packages of Ubuntu that a build of it needs beside those that rack does, sorted: what its build script, and those of the cans below it,
    /// look for on the computer. The registry installs them where it builds the version.
    pub packages: Vec<String>,
    /// The author's licence files, by their paths from the repository's root, that are not made of known licence texts
    /// alone and that whoever submitted the version left out of the can knowingly.
    pub left_out: Vec<String>,
    pub state: Status,
    /// Why it is yanked or revoked.
    pub reason: Option<String>,
}

/// A can's folder: a path in its repository, or [`ROOT_FOLDER`].
pub(crate) fn check_source_folder(s: &str, path: &str) -> Result<(), Error> {
    if s == ROOT_FOLDER { Ok(()) } else { check_relative_path(s, path) }
}

/// A package's name, as Debian's policy has it: at least two of small letters, digits, `+`, `-` and `.`, the first a letter or a digit.
fn check_package(s: &str, path: &str) -> Result<(), Error> {
    let b = s.as_bytes();
    let good = (2..=128).contains(&b.len()) && (b[0].is_ascii_lowercase() || b[0].is_ascii_digit()) && b.iter().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || matches!(c, b'+' | b'-' | b'.'));
    if good { Ok(()) } else { Err(Error::Field(FieldError { path: path.into(), msg: format!("{s:?} is not the name of a package"), line: None })) }
}

/// The fields of one table of the file.
pub(crate) struct Fields<'a> {
    pub text: &'a str,
    pub table: &'a Table,
    pub path: String,
}

impl Fields<'_> {
    /// An error about a field, with its line, or the table's when the field is not there.
    pub(crate) fn error(&self, name: &str, msg: impl Into<String>) -> Error {
        let at = self.table.key(name).and_then(|k| k.span()).or_else(|| self.table.span());
        let line = at.map(|at| 1 + self.text[..at.start].matches('\n').count());
        Error::Field(FieldError { path: join(&self.path, name), msg: msg.into(), line })
    }

    pub(crate) fn known(&self, names: &[&str]) -> Result<(), Error> {
        match self.table.iter().find(|(name, _)| !names.contains(name)) {
            Some((name, _)) => Err(self.error(name, UNKNOWN)),
            None => Ok(()),
        }
    }

    pub(crate) fn optional(&self, name: &str, check: Check) -> Result<Option<String>, Error> {
        let Some(item) = self.table.get(name) else { return Ok(None) };
        let s = item.as_str().ok_or_else(|| self.error(name, format!("must be a string, not {}", item.type_name())))?;
        check(s, name).map_err(|e| match e {
            Error::Field(f) => self.error(name, f.msg),
            e => e,
        })?;
        Ok(Some(s.to_string()))
    }

    /// A list of names of `what`, each once and in their order, or nothing where there is no such field.
    fn names(&self, name: &str, what: &str, check: Check) -> Result<Vec<String>, Error> {
        let Some(item) = self.table.get(name) else { return Ok(vec![]) };
        let list = item.as_array().ok_or_else(|| self.error(name, format!("must be an array, not {}", item.type_name())))?;
        let names: Vec<String> = list.iter().map(|item| item.as_str().map(String::from)).collect::<Option<_>>().ok_or_else(|| self.error(name, "must hold strings alone"))?;
        if names.is_empty() || !names.is_sorted_by(|a, b| a < b) {
            return Err(self.error(name, format!("must name at least one {what}, each once and in the order of the alphabet")));
        }
        for one in &names {
            check(one, name).map_err(|e| match e {
                Error::Field(f) => self.error(name, f.msg),
                e => e,
            })?;
        }
        Ok(names)
    }

    /// The libraries of each crate, or nothing where there is no such field.
    fn libraries(&self) -> Result<BTreeMap<String, Libraries>, Error> {
        let Some(item) = self.table.get(GIVEN) else { return Ok(BTreeMap::new()) };
        let table = item.as_inline_table().ok_or_else(|| self.error(GIVEN, format!("must be an inline table, not {}", item.type_name())))?;
        let mut all = BTreeMap::new();
        for (key, value) in table.iter() {
            let (name, _) = [".tests", ".build"].iter().find_map(|end| key.strip_suffix(end).map(|name| (name, *end))).unwrap_or((key, ""));
            check_project_name(name, GIVEN).map_err(|_| self.error(GIVEN, format!("has {key:?}, which is no crate's name, alone or with .tests or .build")))?;
            let names: Option<Vec<&str>> = value.as_array().and_then(|list| list.iter().map(Toml::as_str).collect());
            let names = names.filter(|names| !names.is_empty() && names.is_sorted_by(|a, b| a < b)).ok_or_else(|| self.error(GIVEN, format!("of {key} must name at least one library, each once and in the order of the alphabet")))?;
            let given = names.iter().map(|n| Libraries::named(n).ok_or_else(|| self.error(GIVEN, format!("of {key} has {n:?}, which is no library of the toolchain that this rack knows, or one that every crate has")))).collect::<Result<_, _>>()?;
            all.insert(key.to_string(), given);
        }
        if all.is_empty() {
            return Err(self.error(GIVEN, "must name at least one crate"));
        }
        Ok(all)
    }

    pub(crate) fn string(&self, name: &str, check: Check) -> Result<String, Error> {
        self.optional(name, check)?.ok_or_else(|| self.error(name, "is required"))
    }

    /// A list of strings, each once, or none when the field is not there. An empty one is left away, not written.
    fn each_once(&self, name: &str, max: usize, check: Check) -> Result<Vec<String>, Error> {
        let Some(item) = self.table.get(name) else { return Ok(vec![]) };
        let items = item.as_array().ok_or_else(|| self.error(name, format!("must be a list of strings, not {}", item.type_name())))?;
        if items.is_empty() || items.len() > max {
            return Err(self.error(name, format!("must name 1 to {max}, not {}", items.len())));
        }
        let mut out: Vec<String> = Vec::new();
        for v in items {
            let s = v.as_str().ok_or_else(|| self.error(name, format!("must be a list of strings, and has {}", v.type_name())))?;
            check(s, name).map_err(|e| match e {
                Error::Field(f) => self.error(name, f.msg),
                e => e,
            })?;
            if out.iter().any(|o| o == s) {
                return Err(self.error(name, format!("names {s:?} twice")));
            }
            out.push(s.to_string());
        }
        Ok(out)
    }

    pub(crate) fn integer(&self, name: &str) -> Result<i64, Error> {
        let item = self.table.get(name).ok_or_else(|| self.error(name, "is required"))?;
        item.as_integer().ok_or_else(|| self.error(name, format!("must be an integer, not {}", item.type_name())))
    }
}

/// The TOML document of a file of the index, and its text.
pub(crate) fn toml(data: &[u8]) -> Result<(&str, Document<&str>), Error> {
    let line_at = |offset: usize| 1 + data[..offset.min(data.len())].iter().filter(|b| **b == b'\n').count();
    let text = std::str::from_utf8(data).map_err(|e| Error::Toml { line: line_at(e.valid_up_to()), msg: "invalid UTF-8".into() })?;
    let doc = Document::parse(text).map_err(|e| Error::Toml { line: line_at(e.span().map_or(text.len(), |at| at.start)), msg: e.message().to_string() })?;
    Ok((text, doc))
}

impl Entry {
    /// Reads and validates the entry of the can `name`. An error names the field and its line.
    pub fn parse(name: &str, data: &[u8]) -> Result<Entry, Error> {
        check_project_name(name, "")?;
        if data.len() > MAX_ENTRY_BYTES {
            return Err(Error::TooLarge { size: data.len(), limit: MAX_ENTRY_BYTES });
        }
        let (text, doc) = toml(data)?;
        let top = Fields { text, table: doc.as_table(), path: String::new() };
        top.known(&FIELDS)?;
        match top.integer("schema")? {
            1 => {}
            n => return Err(top.error("schema", format!("must be 1, not {n}"))),
        }
        let owner = top.string("owner", &check_login)?;
        let owner_id = top.integer("owner-id")?;
        let owner_id = u64::try_from(owner_id).ok().filter(|n| *n > 0).ok_or_else(|| top.error("owner-id", format!("must be a GitHub account's id, not {owner_id}")))?;
        let bot = match top.table.get("bot") {
            None => true,
            Some(item) => item.as_bool().ok_or_else(|| top.error("bot", format!("must be a boolean, not {}", item.type_name())))?,
        };
        let tables = match top.table.get("version") {
            Some(Item::ArrayOfTables(tables)) => tables,
            Some(_) => return Err(top.error("version", "must be a [[version]] table for each version")),
            None => return Err(top.error("version", "is required: a [[version]] table for each version")),
        };
        let mut versions = Vec::new();
        for (i, table) in tables.iter().enumerate() {
            versions.push(EntryVersion::read(&Fields { text, table, path: index("version", i) })?);
        }
        Ok(Entry { name: name.to_string(), owner, owner_id, bot, versions })
    }

    /// The version of this can, if the entry lists it.
    pub fn version(&self, version: &str) -> Option<&EntryVersion> {
        self.versions.iter().find(|v| v.version == version)
    }
}

impl EntryVersion {
    fn read(f: &Fields) -> Result<EntryVersion, Error> {
        f.known(&VERSION_FIELDS)?;
        let version = f.string("version", &check_can_version)?;
        let repository = f.string("repository", &check_repo)?;
        let folder = f.string("folder", &check_source_folder)?;
        let commit = f.string("commit", &check_commit)?;
        let sha256 = f.string("sha256", &check_digest)?;
        let recipe = f.optional("recipe", &check_digest)?;
        let foreign = f.names("foreign", "can", &check_project_name)?;
        let packages = f.names("packages", "package", &check_package)?;
        if recipe.is_none() && !foreign.is_empty() {
            return Err(f.error("foreign", "is for a version that a recipe packages: the author's own BUILD.bazel names these cans"));
        }
        let libraries = f.libraries()?;
        if recipe.is_none() && !libraries.is_empty() {
            return Err(f.error(GIVEN, "is for a version that a recipe packages: the author's own BUILD.bazel gives them"));
        }
        let left_out = f.each_once(LEFT_OUT, MAX_LEFT_OUT, &check_relative_path)?;
        let reason = bounded_text(1, MAX_REASON_CHARACTERS);
        let (state, reason) = match (f.optional("yanked", &reason)?, f.optional("revoked", &reason)?) {
            (None, None) => (Status::Active, None),
            (Some(why), None) => (Status::Yanked, Some(why)),
            (None, Some(why)) => (Status::Revoked, Some(why)),
            (Some(_), Some(_)) => return Err(f.error("yanked", "is given with revoked: a revoked version is not yanked too")),
        };
        Ok(EntryVersion { version, repository, folder, commit, sha256, recipe, foreign, libraries, packages, left_out, state, reason })
    }

    /// The `[[version]]` table as an author adds it to the entry.
    pub fn text(&self) -> String {
        let mut out = String::from("[[version]]\n");
        let fields = [("version", &self.version), ("repository", &self.repository), ("folder", &self.folder), ("commit", &self.commit), ("sha256", &self.sha256)];
        for (name, value) in fields {
            out.push_str(&format!("{name} = {}\n", Toml::from(value.as_str())));
        }
        if let Some(recipe) = &self.recipe {
            out.push_str(&format!("recipe = {}\n", Toml::from(recipe.as_str())));
        }
        if !self.libraries.is_empty() {
            let of = |(name, given): (&String, &Libraries)| {
                let name = if name.contains('.') { Toml::from(name.as_str()).to_string() } else { name.clone() };
                format!("{name} = [{}]", given.iter().map(|l| format!("\"{}\"", l.name)).collect::<Vec<_>>().join(", "))
            };
            out.push_str(&format!("{GIVEN} = {{ {} }}\n", self.libraries.iter().map(of).collect::<Vec<_>>().join(", ")));
        }
        for (name, list) in [("foreign", &self.foreign), ("packages", &self.packages)] {
            if !list.is_empty() {
                out.push_str(&format!("{name} = [{}]\n", list.iter().map(|one| Toml::from(one.as_str()).to_string()).collect::<Vec<_>>().join(", ")));
            }
        }
        if !self.left_out.is_empty() {
            out.push_str(&format!("{LEFT_OUT} = {}\n", Toml::from_iter(self.left_out.iter().map(String::as_str))));
        }
        if let Some(why) = &self.reason {
            out.push_str(&format!("{} = {}\n", self.state.as_str(), Toml::from(why.as_str())));
        }
        out
    }
}
