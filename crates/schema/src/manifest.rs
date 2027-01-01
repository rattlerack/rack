//! The project manifest, rack.toml (specification section 7.1): read from TOML with the line of
//! each field, written anew, and edited in place, so that an edit leaves the author's own layout
//! and comments as they were.

use std::collections::{BTreeMap, BTreeSet};
use std::ops::Range;

use toml_edit::{Document, Item, Key, TableLike, Value as Toml};

use crate::documents::MAX_MANIFEST_BYTES;
use crate::licence::check_licence;
use crate::encode::{m, string_map};
use crate::fields::*;
use crate::json::Value;
use crate::publish::{AuthorMetadata, MAX_DESCRIPTION};
use crate::version::compare_versions;
use crate::Error;

const DEPENDENCIES: &str = "dependencies";
const BUILD_DEPENDENCIES: &str = "build-dependencies";
const TEST_DEPENDENCIES: &str = "test-dependencies";
const CONST_EVAL: &str = "const-eval";
const LARGE: &str = "large";
pub const LINKS: &str = "links";
pub const LICENSE_FILES: &str = "license-files";
pub const CRATE_FEATURES: &str = "crate-features";
pub const CRATE_EDITION: &str = "crate-edition";
pub const CRATE_ENV: &str = "crate-env";

/// The longest name of a library.
const MAX_LINKS: usize = 64;

/// The editions whose rules the compiler has for `.rs` files.
const EDITIONS: [&str; 4] = ["2015", "2018", "2021", "2024"];

/// The most features that a crate may have, and variables, and the longest name of either.
const MAX_SETTINGS: usize = 64;
const MAX_SETTING_NAME: usize = 64;
/// The longest value of a variable, in bytes.
const MAX_SETTING_VALUE: usize = 1024;

/// The variables that the compiler, rack or Bazel gives a value itself, for a crate, its build script or the programs of a build, by their names and by
/// how their names begin. No rack.toml has a value for one.
const GIVEN_VARIABLES: [&str; 17] = [
    "CARGO_MANIFEST_DIR", "CARGO_MANIFEST_LINKS", "CARGO_MANIFEST_PATH", "CC", "DEBUG", "HOME", "HOST", "NUM_JOBS", "OPT_LEVEL", "OUT_DIR", "PATH", "PROFILE", "RUSTC", "RUSTFLAGS", "TARGET", "TEST_TMPDIR", "TMPDIR",
];
const GIVEN_PREFIXES: [&str; 10] = ["ANTT_", "BAZEL_", "CARGO_CFG_", "CARGO_FEATURE_", "DEP_", "DYLD_", "LD_", "RACK_", "RATTLE_", "XDG_"];

/// Every field a manifest may have.
const FIELDS: [&str; 18] = ["schema", "name", "kind", "version", "toolchain", "description", "homepage", "license", LICENSE_FILES, CONST_EVAL, LARGE, LINKS, CRATE_FEATURES, CRATE_EDITION, CRATE_ENV, DEPENDENCIES, BUILD_DEPENDENCIES, TEST_DEPENDENCIES];

/// Where a build reads a crate from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReadFrom {
    /// Its own folder: a project, or a member of a workspace.
    Folder,
    /// The registry, for a project that uses it or a user who installs it.
    Registry,
}

/// Whether a crate is built, and proved, with its tests.
pub fn with_tests(place: ReadFrom) -> bool {
    match place {
        ReadFrom::Folder => true,
        ReadFrom::Registry => false,
    }
}

/// A project's rack.toml. The description, homepage and licence are what publishing needs: a
/// project that is not published may leave them out.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Manifest {
    pub name: String,
    pub kind: String,
    pub version: String,
    pub toolchain: String,
    pub description: Option<String>,
    pub homepage: Option<String>,
    pub license: Option<String>,
    /// Licences, notices and the like that lie in other folders of the repository than those that a can has them from by their names, by their paths
    /// from its root.
    pub license_files: BTreeSet<String>,
    /// Whether computing the crate's constants takes another crate's code or the layout of its
    /// types, Rattle's own library among them.
    pub const_eval: bool,
    /// Whether proving the crate takes much memory: its theorem then runs with few threads, and no other beside it.
    /// It changes nothing of what is proved.
    pub large: bool,
    /// The C library that the crate alone brings, as Cargo's `links`: no other crate of a graph says the same, and what its build script says of
    /// the library reaches the scripts of the crates that use this one. A crate without a build script has none.
    pub links: Option<String>,
    /// The features for `cfg` in the crate's `.rs` files, which its build script finds too.
    pub crate_features: BTreeSet<String>,
    /// The edition that its `.rs` files were written for. Without one they have the rules of 2024.
    pub crate_edition: Option<String>,
    /// What `env!` and `option_env!` find in it.
    pub crate_env: BTreeMap<String, String>,
    /// The cans that the crate itself uses, each with its minimum version.
    pub dependencies: BTreeMap<String, String>,
    /// Those that its build script uses. The crate itself has none of them unless its own table names it too.
    pub build_dependencies: BTreeMap<String, String>,
    /// Those that only its tests use. No can is here and among those of the crate itself.
    pub test_dependencies: BTreeMap<String, String>,
}

impl Manifest {
    /// A manifest with no dependency and nothing of what publishing needs.
    pub fn new(name: &str, kind: &str, version: &str, toolchain: &str) -> Manifest {
        Manifest {
            name: name.into(),
            kind: kind.into(),
            version: version.into(),
            toolchain: toolchain.into(),
            description: None,
            homepage: None,
            license: None,
            license_files: BTreeSet::new(),
            const_eval: false,
            large: false,
            links: None,
            crate_features: BTreeSet::new(),
            crate_edition: None,
            crate_env: BTreeMap::new(),
            dependencies: BTreeMap::new(),
            build_dependencies: BTreeMap::new(),
            test_dependencies: BTreeMap::new(),
        }
    }

    /// What the crate asks for where it is read, by name: its test-only cans are asked for exactly where it is built
    /// with its tests, and those of its build script everywhere. Of two versions of one can the greater is asked for. It follows
    /// formal/RackFormal/Dependencies.lean.
    pub fn asks(&self, place: ReadFrom) -> BTreeMap<String, String> {
        let mut asked = self.dependencies.clone();
        let tests = with_tests(place).then_some(&self.test_dependencies);
        for (name, version) in [Some(&self.build_dependencies), tests].into_iter().flatten().flatten() {
            let greatest = asked.entry(name.clone()).or_insert_with(|| version.clone());
            if compare_versions(greatest, version).is_lt() {
                *greatest = version.clone();
            }
        }
        asked
    }

    /// The cans that the crate itself is built with where it is read, those of its tests among them where it is built with those. What
    /// its build script uses is no part of either.
    pub fn is_made_of(&self, place: ReadFrom) -> impl Iterator<Item = &String> {
        self.dependencies.keys().chain(self.test_dependencies.keys().filter(move |_| with_tests(place)))
    }

    /// Whether it has a line of how the crate is compiled, or of its licence files, that a rack from before [`crate::SETTINGS_RACK`] does not know.
    pub fn has_settings(&self) -> bool {
        !self.license_files.is_empty() || !self.crate_features.is_empty() || self.crate_edition.is_some() || !self.crate_env.is_empty()
    }

    /// The tables of cans, in the order in which rack writes them.
    fn tables(&self) -> [(&'static str, &BTreeMap<String, String>); 3] {
        [(DEPENDENCIES, &self.dependencies), (BUILD_DEPENDENCIES, &self.build_dependencies), (TEST_DEPENDENCIES, &self.test_dependencies)]
    }

    /// Reads and validates rack.toml. An error names the field and its line.
    pub fn parse(data: &[u8]) -> Result<Manifest, Error> {
        let file = File::read(data)?;
        let manifest = file.manifest()?;
        manifest.check().map_err(|e| file.locate(e))?;
        Ok(manifest)
    }

    /// Whether a rack.toml has a line for const-eval, whichever way it says.
    pub fn says_const_eval(data: &[u8]) -> Result<bool, Error> {
        Ok(File::read(data)?.item(CONST_EVAL).is_some())
    }

    /// Checks every field's value, as [`Manifest::parse`] does.
    pub fn check(&self) -> Result<(), Error> {
        check_project_name(&self.name, "name")?;
        one_of(&["bin", "lib"])(&self.kind, "kind")?;
        check_can_version(&self.version, "version")?;
        check_version(&self.toolchain, "toolchain")?;
        if let Some(s) = &self.description {
            bounded_text(1, MAX_DESCRIPTION)(s, "description")?;
        }
        if let Some(s) = &self.homepage {
            check_https_url(s, "homepage")?;
        }
        if let Some(s) = &self.license {
            check_licence(s, "license")?;
        }
        if let Some(links) = &self.links {
            let is_name = (1..=MAX_LINKS).contains(&links.len()) && links.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-'));
            if !is_name {
                return Err(field_error(LINKS, format!("must be the name of a library as the linker knows it, 1 to {MAX_LINKS} of a-z, A-Z, 0-9, _ and -, such as \"z\" for libz, not {links:?}")));
            }
        }
        self.check_settings()?;
        for (table, cans) in self.tables() {
            for (name, version) in cans {
                let path = join(table, name);
                check_can_name(name, &path)?;
                check_can_version(version, &path)?;
            }
        }
        if let Some(name) = self.test_dependencies.keys().find(|name| self.dependencies.contains_key(*name)) {
            return Err(field_error(&join(TEST_DEPENDENCIES, name), format!("is in [{DEPENDENCIES}] too, which the tests can use as well: name it in one of the two")));
        }
        if self.asks(ReadFrom::Folder).contains_key(&self.name) {
            return Err(field_error("name", format!("{:?} is also the name of a dependency", self.name)));
        }
        Ok(())
    }

    fn check_settings(&self) -> Result<(), Error> {
        // Whether a can holds such a file is told where it is read.
        let is_path = |p: &str| !p.is_empty() && p.split('/').all(|s| !matches!(s, "" | "." | ".."));
        if let Some(path) = self.license_files.iter().find(|p| !is_path(p)) {
            return Err(field_error(LICENSE_FILES, format!("{path:?} is not a file's path from the repository's root, such as \"third_party/zlib-LICENSE\"")));
        }
        for (field, n) in [(LICENSE_FILES, self.license_files.len()), (CRATE_FEATURES, self.crate_features.len()), (CRATE_ENV, self.crate_env.len())] {
            if n > MAX_SETTINGS {
                return Err(field_error(field, format!("has {n} entries, more than {MAX_SETTINGS}")));
            }
        }
        let is_feature = |f: &str| (1..=MAX_SETTING_NAME).contains(&f.len()) && f.starts_with(|c: char| c.is_ascii_alphanumeric() || c == '_') && f.bytes().all(|b| b.is_ascii_alphanumeric() || b"_-+.".contains(&b));
        if let Some(feature) = self.crate_features.iter().find(|f| !is_feature(f)) {
            return Err(field_error(CRATE_FEATURES, format!("{feature:?} is not a feature's name: 1 to {MAX_SETTING_NAME} of a-z, A-Z, 0-9, _, -, + and ., the first a letter, a digit or _")));
        }
        if let Some(edition) = &self.crate_edition {
            one_of(&EDITIONS)(edition, CRATE_EDITION)?;
        }
        for (name, value) in &self.crate_env {
            let path = join(CRATE_ENV, name);
            let is_name = (1..=MAX_SETTING_NAME).contains(&name.len()) && !name.starts_with(|c: char| c.is_ascii_digit()) && name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_');
            if !is_name {
                return Err(field_error(&path, format!("{name:?} is not a variable's name: 1 to {MAX_SETTING_NAME} of a-z, A-Z, 0-9 and _, the first no digit")));
            }
            if GIVEN_VARIABLES.contains(&name.as_str()) || GIVEN_PREFIXES.iter().any(|p| name.starts_with(p)) {
                return Err(field_error(&path, "is a variable that the compiler, rack or Bazel sets itself, and rack.toml has no value for it"));
            }
            if value.len() > MAX_SETTING_VALUE || value.contains(|c: char| c.is_control() || matches!(c, '"' | '\\')) {
                return Err(field_error(&path, format!("must be at most {MAX_SETTING_VALUE} bytes on one line, without \" and \\")));
            }
        }
        Ok(())
    }

    /// What a lock rests on of the manifest, as a JSON value, whose RFC 8785 canonical form is what
    /// manifestSha256 hashes: every field the manifest has but its version, const-eval and large only when
    /// they are on, links, its licence files and each line of how the crate is compiled only when it has one, its build-dependencies and test-dependencies each only when it names one, and always its dependencies, which are an empty object when it names none. Nothing a
    /// lock pins depends on the project's own version, so a new one leaves the lock fresh.
    pub fn value(&self) -> Value {
        let mut members = vec![
            m("schema", Value::int(1)),
            m("name", Value::str(&self.name)),
            m("kind", Value::str(&self.kind)),
            m("toolchain", Value::str(&self.toolchain)),
            m(DEPENDENCIES, string_map(&self.dependencies)),
        ];
        for (name, value) in [("description", &self.description), ("homepage", &self.homepage), ("license", &self.license)] {
            if let Some(s) = value {
                members.push(m(name, Value::str(s)));
            }
        }
        if self.const_eval {
            members.push(m(CONST_EVAL, Value::Bool(true)));
        }
        if self.large {
            members.push(m(LARGE, Value::Bool(true)));
        }
        if let Some(links) = &self.links {
            members.push(m(LINKS, Value::str(links)));
        }
        for (name, all) in [(LICENSE_FILES, &self.license_files), (CRATE_FEATURES, &self.crate_features)] {
            if !all.is_empty() {
                members.push(m(name, Value::Array(all.iter().map(Value::str).collect())));
            }
        }
        if let Some(edition) = &self.crate_edition {
            members.push(m(CRATE_EDITION, Value::str(edition)));
        }
        if !self.crate_env.is_empty() {
            members.push(m(CRATE_ENV, string_map(&self.crate_env)));
        }
        for (table, cans) in self.tables() {
            if table != DEPENDENCIES && !cans.is_empty() {
                members.push(m(table, string_map(cans)));
            }
        }
        Value::obj(members)
    }

    /// What publishing needs of the manifest: a field it lacks is an error that names it.
    pub fn author_metadata(&self) -> Result<AuthorMetadata, Error> {
        let need = |name: &str, value: &Option<String>| value.clone().ok_or_else(|| field_error(name, "is required to publish"));
        Ok(AuthorMetadata {
            description: need("description", &self.description)?,
            homepage: need("homepage", &self.homepage)?,
            license: need("license", &self.license)?,
        })
    }

    /// The manifest as rack writes a new rack.toml.
    pub fn text(&self) -> String {
        let mut out = String::from("schema = 1\n");
        let fields = [
            ("name", Some(&self.name)),
            ("kind", Some(&self.kind)),
            ("version", Some(&self.version)),
            ("toolchain", Some(&self.toolchain)),
            ("description", self.description.as_ref()),
            ("homepage", self.homepage.as_ref()),
            ("license", self.license.as_ref()),
        ];
        for (name, value) in fields {
            if let Some(s) = value {
                out.push_str(&format!("{name} = {}\n", quoted(s)));
            }
        }
        for (name, on) in [(CONST_EVAL, self.const_eval), (LARGE, self.large)] {
            if on {
                out.push_str(&format!("{name} = true\n"));
            }
        }
        if let Some(links) = &self.links {
            out.push_str(&format!("{LINKS} = {}\n", quoted(links)));
        }
        for (name, all) in [(LICENSE_FILES, &self.license_files), (CRATE_FEATURES, &self.crate_features)] {
            if !all.is_empty() {
                out.push_str(&format!("{name} = [{}]\n", all.iter().map(|t| quoted(t)).collect::<Vec<_>>().join(", ")));
            }
        }
        if let Some(edition) = &self.crate_edition {
            out.push_str(&format!("{CRATE_EDITION} = {}\n", quoted(edition)));
        }
        if !self.crate_env.is_empty() {
            out.push_str(&format!("\n[{CRATE_ENV}]\n"));
            for (name, value) in &self.crate_env {
                out.push_str(&format!("{name} = {}\n", quoted(value)));
            }
        }
        for (table, cans) in self.tables() {
            if table != DEPENDENCIES && cans.is_empty() {
                continue;
            }
            out.push_str(&format!("\n[{table}]\n"));
            for (name, version) in cans {
                out.push_str(&format!("{name} = {}\n", quoted(version)));
            }
        }
        out
    }

    /// Edits the rack.toml `data` so that it declares this manifest, which may differ from it in
    /// its version, its toolchain and its dependencies. Only the text of what differs changes.
    pub fn edit(&self, data: &[u8]) -> Result<Vec<u8>, Error> {
        self.check()?;
        let old = Manifest::parse(data)?;
        let mut text = File::read(data)?.text.to_string();
        for (name, was, now) in [("version", &old.version, &self.version), ("toolchain", &old.toolchain, &self.toolchain)] {
            if was != now {
                let at = File::read(text.as_bytes())?.item(name).and_then(Item::span).expect("a parsed value has its place");
                text.replace_range(at, &quoted(now));
            }
        }
        if self.const_eval && !Manifest::says_const_eval(text.as_bytes())? {
            let at = File::read(text.as_bytes())?.item("toolchain").and_then(Item::span).expect("a parsed value has its place").end;
            let line = text[at..].find('\n').map_or(text.len(), |end| at + end);
            text.insert_str(line, &format!("\n{CONST_EVAL} = true"));
        }
        for ((table, was), (_, now)) in old.tables().into_iter().zip(self.tables()) {
            for name in was.keys().filter(|name| !now.contains_key(*name)) {
                text = File::read(text.as_bytes())?.without_dependency(table, name);
            }
            for (name, version) in now.iter().filter(|(name, version)| was.get(*name) != Some(version)) {
                text = File::read(text.as_bytes())?.with_dependency(table, name, version);
            }
        }
        if Manifest::parse(text.as_bytes())? != *self {
            return Err(field_error("", "the edit would change more than the version, the toolchain, the dependencies and a const-eval that is not there"));
        }
        Ok(text.into_bytes())
    }
}

/// How a name is spelled in a variable that a build script finds, as Cargo has it: `git-2` is GIT_2. Two spellings that give one there are one library.
pub fn in_variable(name: &str) -> String {
    name.to_ascii_uppercase().replace('-', "_")
}

/// `s` as a TOML string.
pub(crate) fn quoted(s: &str) -> String {
    Toml::from(s).to_string()
}

/// A key's place in the text.
fn key_span(key: &Key) -> Range<usize> {
    key.span().expect("a parsed key has its place")
}

/// The text of a rack.toml or a rack-workspace.toml, and what the TOML parser read from it.
pub(crate) struct File<'a> {
    pub text: &'a str,
    pub doc: Document<&'a str>,
}

impl<'a> File<'a> {
    pub fn read(data: &'a [u8]) -> Result<File<'a>, Error> {
        if data.len() > MAX_MANIFEST_BYTES {
            return Err(Error::TooLarge { size: data.len(), limit: MAX_MANIFEST_BYTES });
        }
        let line_at = |offset: usize| 1 + data[..offset.min(data.len())].iter().filter(|b| **b == b'\n').count();
        let text = std::str::from_utf8(data).map_err(|e| Error::Toml { line: line_at(e.valid_up_to()), msg: "invalid UTF-8".into() })?;
        let doc = Document::parse(text).map_err(|e| {
            let at = e.span().unwrap_or(text.len()..text.len());
            let named = if e.message() == "duplicate key" { text.get(at.clone()).map(|key| format!(" {key}")) } else { None };
            Error::Toml { line: line_at(at.start), msg: format!("{}{}", e.message(), named.unwrap_or_default()) }
        })?;
        Ok(File { text, doc })
    }

    pub fn item(&self, name: &str) -> Option<&Item> {
        self.doc.as_table().get(name)
    }

    /// The table of cans of that name.
    fn cans(&self, table: &str) -> Option<&dyn TableLike> {
        self.item(table).and_then(Item::as_table_like)
    }

    /// The line of the field at `path`, when the file has it.
    fn line(&self, path: &str) -> Option<usize> {
        let key = match path.split_once('.') {
            None => self.doc.as_table().key(path),
            Some((table, name)) => self.cans(table).and_then(|t| t.key(name)),
        }?;
        Some(self.line_of(key_span(key).start))
    }

    /// The line of a place in the text.
    pub fn line_of(&self, at: usize) -> usize {
        1 + self.text[..at].matches('\n').count()
    }

    /// `e` with the line of the field it names.
    fn locate(&self, e: Error) -> Error {
        match e {
            Error::Field(f) => Error::Field(FieldError { line: self.line(&f.path), ..f }),
            e => e,
        }
    }

    pub fn error(&self, path: &str, msg: impl Into<String>) -> Error {
        self.locate(field_error(path, msg))
    }

    /// Checks the file's schema version.
    pub fn schema(&self) -> Result<(), Error> {
        let schema = self.item("schema").ok_or_else(|| self.error("schema", "is required"))?;
        match schema.as_integer() {
            Some(1) => Ok(()),
            Some(n) => Err(self.error("schema", format!("must be 1, not {n}"))),
            None => Err(self.error("schema", format!("must be an integer, not {}", schema.type_name()))),
        }
    }

    /// The manifest the file declares: every field known, of its type and, when the manifest
    /// needs it, present. The values are still to be checked.
    fn manifest(&self) -> Result<Manifest, Error> {
        if let Some((name, _)) = self.doc.as_table().iter().find(|(name, _)| !FIELDS.contains(name)) {
            return Err(self.error(name, UNKNOWN));
        }
        let string = |path: &str, item: &Item| match item.as_str() {
            Some(s) => Ok(s.to_string()),
            None => Err(self.error(path, format!("must be a string, not {}", item.type_name()))),
        };
        let optional = |name: &str| self.item(name).map(|item| string(name, item)).transpose();
        let required = |name: &str| optional(name)?.ok_or_else(|| self.error(name, "is required"));
        self.schema()?;
        let flag = |name: &str| match self.item(name) {
            None => Ok(false),
            Some(item) => item.as_bool().ok_or_else(|| self.error(name, format!("must be a boolean, not {}", item.type_name()))),
        };
        let texts = |name: &str| {
            let Some(item) = self.item(name) else { return Ok(BTreeSet::new()) };
            let wrong = |what: &str| self.error(name, format!("must be an array of strings, not {what}"));
            let mut texts = BTreeSet::new();
            for value in item.as_array().ok_or_else(|| wrong(item.type_name()))? {
                let text = value.as_str().ok_or_else(|| wrong(&format!("one with {}", value.type_name())))?;
                if !texts.insert(text.to_string()) {
                    return Err(self.error(name, format!("names {text:?} twice")));
                }
            }
            Ok(texts)
        };
        // A table of texts: the cans, or the variables.
        let cans = |table: &str| {
            let mut cans = BTreeMap::new();
            if let Some(item) = self.item(table) {
                let entries = item.as_table_like().ok_or_else(|| self.error(table, format!("must be a table, not {}", item.type_name())))?;
                for (name, version) in entries.iter() {
                    cans.insert(name.to_string(), string(&join(table, name), version)?);
                }
            }
            Ok::<_, Error>(cans)
        };
        Ok(Manifest {
            name: required("name")?,
            kind: required("kind")?,
            version: required("version")?,
            toolchain: required("toolchain")?,
            description: optional("description")?,
            homepage: optional("homepage")?,
            license: optional("license")?,
            license_files: texts(LICENSE_FILES)?,
            const_eval: flag(CONST_EVAL)?,
            large: flag(LARGE)?,
            links: optional(LINKS)?,
            crate_features: texts(CRATE_FEATURES)?,
            crate_edition: optional(CRATE_EDITION)?,
            crate_env: cans(CRATE_ENV)?,
            dependencies: cans(DEPENDENCIES)?,
            build_dependencies: cans(BUILD_DEPENDENCIES)?,
            test_dependencies: cans(TEST_DEPENDENCIES)?,
        })
    }

    // --- Edits --------------------------------------------------------------------------

    /// The keys and values of a table of cans by place, in the file's order.
    fn entries(&self, table: &str) -> Vec<(String, Range<usize>, Range<usize>)> {
        let Some(table) = self.cans(table) else { return vec![] };
        let mut out: Vec<_> = table
            .iter()
            .map(|(name, item)| {
                let key = table.key(name).expect("an entry has its key");
                (name.to_string(), key_span(key), item.span().expect("a parsed value has its place"))
            })
            .collect();
        out.sort_by_key(|(_, key, _)| key.start);
        out
    }

    /// Where the line that holds `at` starts.
    pub fn line_start(&self, at: usize) -> usize {
        self.text[..at].rfind('\n').map_or(0, |i| i + 1)
    }

    /// Where the line that holds `at` ends, past its newline.
    fn line_end(&self, at: usize) -> usize {
        self.text[at..].find('\n').map_or(self.text.len(), |i| at + i + 1)
    }

    /// The file's line ending: its first line's.
    pub fn newline(&self) -> &'static str {
        match self.text.split_once('\n') {
            Some((first, _)) if first.ends_with('\r') => "\r\n",
            _ => "\n",
        }
    }

    /// The text with `insert` in place of `at`.
    pub fn spliced(&self, at: Range<usize>, insert: &str) -> String {
        format!("{}{insert}{}", &self.text[..at.start], &self.text[at.end..])
    }

    /// The place of the comma that follows `from` in an inline table or a list, past any comment.
    pub fn comma(&self, from: usize) -> Option<usize> {
        let mut comment = false;
        for (i, c) in self.text[from..].char_indices() {
            match c {
                '\n' => comment = false,
                _ if comment => {}
                '#' => comment = true,
                ',' => return Some(from + i),
                c if c.is_whitespace() => {}
                _ => return None,
            }
        }
        None
    }

    /// Whether a table of cans is an inline one, `dependencies = { ... }`.
    fn inline(&self, table: &str) -> bool {
        self.item(table).is_some_and(Item::is_inline_table)
    }

    /// The text with the can `name` of a table at `version`: its value replaced, or an entry added
    /// after the one whose name comes before it.
    fn with_dependency(&self, table: &str, name: &str, version: &str) -> String {
        let entries = self.entries(table);
        if let Some((_, _, value)) = entries.iter().find(|(n, ..)| n == name) {
            return self.spliced(value.clone(), &quoted(version));
        }
        let entry = format!("{name} = {}", quoted(version));
        let newline = self.newline();
        let before = entries.iter().filter(|(n, ..)| n.as_str() < name).max_by(|a, b| a.0.cmp(&b.0));
        let Some(item) = self.item(table) else {
            let end = if self.text.is_empty() || self.text.ends_with('\n') { "" } else { newline };
            return format!("{}{end}{newline}[{table}]{newline}{entry}{newline}", self.text);
        };
        if self.inline(table) {
            if let Some((_, _, value)) = before {
                return self.spliced(value.end..value.end, &format!(", {entry}"));
            }
            if let Some((_, key, _)) = entries.first() {
                return self.spliced(key.start..key.start, &format!("{entry}, "));
            }
            let open = item.span().expect("a parsed value has its place").start + 1;
            let close = if self.text[open..].starts_with('}') { " " } else { "" };
            return self.spliced(open..open, &format!(" {entry}{close}"));
        }
        // An entry on a line of its own, laid out as the entry it follows: its indent, and
        // `dependencies.` where the entries are dotted keys.
        let dotted = item.as_table().is_some_and(|t| t.is_dotted());
        let (after, lead) = match before.or(if dotted { entries.first() } else { None }) {
            Some((_, key, value)) => (value.end, &self.text[self.line_start(key.start)..key.start]),
            None => {
                let header = key_span(self.doc.as_table().key(table).expect("the table has its key"));
                let lead = entries.first().map_or("", |(_, key, _)| &self.text[self.line_start(key.start)..key.start]);
                (header.end, lead)
            }
        };
        let at = self.line_end(after);
        let start = if self.text[..at].ends_with('\n') { "" } else { newline };
        self.spliced(at..at, &format!("{start}{lead}{entry}{newline}"))
    }

    /// The text without the can `name` of a table, which has it: its line, or its entry of an inline
    /// table with one comma. Comments on other lines stay.
    fn without_dependency(&self, table: &str, name: &str) -> String {
        let entries = self.entries(table);
        let i = entries.iter().position(|(n, ..)| n == name).expect("the dependency to remove is there");
        let (_, key, value) = &entries[i];
        if !self.inline(table) {
            return self.spliced(self.line_start(key.start)..self.line_end(value.end), "");
        }
        let blanks = |from: usize| from + self.text[from..].bytes().take_while(|b| matches!(b, b' ' | b'\t')).count();
        if let Some(comma) = self.comma(value.end) {
            let kept = &self.text[value.end..comma];
            return self.spliced(key.start..blanks(comma + 1), kept);
        }
        let mut text = self.spliced(key.start..blanks(value.end), "");
        if i > 0 {
            let comma = self.comma(entries[i - 1].2.end).expect("a comma parts two entries");
            text.remove(comma);
        }
        text
    }
}
