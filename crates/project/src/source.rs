//! What a project's own files show, which decides what its BUILD.bazel has.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use rack_failure::{Code, Error, Result};

use rack_source::ForeignCode;

use crate::generate::{BUILD_FILE, SCRIPT_FILE};
use crate::given::Given;
use crate::workspace::{SOURCE_FOLDERS, Source};

/// Where the files of a project or workspace are: in its folder, or held here, each by its path from the top, as those of a can's archive are.
#[derive(Debug, Clone, Copy)]
pub enum Files<'a> {
    Folder(&'a Path),
    Held(&'a BTreeMap<String, &'a [u8]>),
}

impl<'a> From<&'a Path> for Files<'a> {
    fn from(dir: &'a Path) -> Files<'a> {
        Files::Folder(dir)
    }
}

impl<'a> From<&'a PathBuf> for Files<'a> {
    fn from(dir: &'a PathBuf) -> Files<'a> {
        Files::Folder(dir)
    }
}

impl<'a> From<&'a BTreeMap<String, &'a [u8]>> for Files<'a> {
    fn from(files: &'a BTreeMap<String, &'a [u8]>) -> Files<'a> {
        Files::Held(files)
    }
}

/// Those of these files that lie in the folder `at`, by their paths from it.
pub(crate) fn within<'a>(files: &'a BTreeMap<String, &'a [u8]>, at: &str) -> impl Iterator<Item = (&'a str, &'a [u8])> {
    let folder = format!("{at}/");
    let from = folder.clone();
    files.range(from..).map_while(move |(path, data)| Some((path.strip_prefix(&folder)?, *data)))
}

impl Files<'_> {
    /// Whether there is a file or folder of this path.
    pub(crate) fn has(&self, path: &str) -> bool {
        match self {
            Files::Folder(top) => std::fs::symlink_metadata(top.join(path)).is_ok(),
            Files::Held(files) => files.contains_key(path) || within(files, path).next().is_some(),
        }
    }

    /// The BUILD.bazel of the package in this folder, or nothing where there is none.
    pub(crate) fn build_file(&self, folder: &str) -> Result<std::borrow::Cow<'_, [u8]>> {
        let path = crate::workspace::member_path(folder, BUILD_FILE);
        match self {
            Files::Folder(top) => match std::fs::read(top.join(&path)) {
                Ok(data) => Ok(data.into()),
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Default::default()),
                Err(e) => Err(Error::wrap(Code::Io, e, format!("cannot read {path}")).with("file", path)),
            },
            Files::Held(files) => Ok(files.get(&path).copied().unwrap_or_default().into()),
        }
    }

    /// Whether the package in this folder has a build script.
    pub(crate) fn has_script(&self, folder: &str) -> Result<bool> {
        match self {
            Files::Folder(top) => project_has_script(&top.join(folder)),
            Files::Held(files) => Ok(files.contains_key(&crate::workspace::member_path(folder, SCRIPT_FILE))),
        }
    }
}

/// What a crate's own files show of it, beside its rack.toml: its sources, and its BUILD.bazel, which has on record what the compiler asked for.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Shown {
    /// A source shows a test.
    pub tests: bool,
    /// It has a build.rt.
    pub script: bool,
    /// The libraries of the toolchain that it is given beside `std`.
    pub given: Given,
    /// What its sources have of foreign code.
    pub foreign: ForeignCode,
}

impl Shown {
    /// What a crate shows whose sources, each by its path from the crate's folder, are these.
    pub fn of<'a>(files: impl IntoIterator<Item = (&'a str, &'a [u8])>) -> Shown {
        let mut shown = Shown::default();
        for (path, data) in files {
            shown.script |= path == SCRIPT_FILE;
            if path == BUILD_FILE {
                shown.given = Given::on_record(data);
            }
            if path.starts_with("src/") {
                shown.add(data);
            }
        }
        shown
    }

    fn add(&mut self, source: &[u8]) {
        self.tests |= rack_source::shows_tests(source);
        let found = rack_source::foreign_code(source);
        self.foreign = ForeignCode { calls: self.foreign.calls || found.calls, called: self.foreign.called || found.called, rust: self.foreign.rust.or(found.rust) };
    }

    /// Whether the crate has foreign code, for which it is linked by the C compiler.
    pub fn calls_foreign(&self) -> bool {
        self.foreign.calls || self.foreign.called
    }
}

/// What the project in `dir` shows, as one crate of all its sources.
pub fn project_shows(dir: &Path) -> Result<Shown> {
    let files = Files::Folder(dir);
    Ok(Shown { script: project_has_script(dir)?, given: Given::on_record(&files.build_file(".")?), ..shows(files, &whole())? })
}

/// The sources of a project of one crate, from its own folder.
fn whole() -> Vec<Source> {
    SOURCE_FOLDERS.map(|name| Source { from: name.into(), to: name.into(), without: vec![] }).into()
}

/// What these sources show, but for a build script.
pub(crate) fn shows(top: Files, sources: &[Source]) -> Result<Shown> {
    let mut shown = Shown::default();
    walk_sources(top, sources, &mut |_, source| {
        shown.add(source);
        true
    })?;
    Ok(shown)
}

/// Those of these crates that the files name: a source by its paths, and a file of specifications or proofs by its imports, `Rattle.NAME`.
pub(crate) fn names_crates(top: Files, sources: &[Source], crates: &[String]) -> Result<std::collections::BTreeSet<String>> {
    let mut named = std::collections::BTreeSet::new();
    walk(top, sources, &|_| true, &mut |file, text| {
        let in_proofs = file.ends_with(".antt").then(|| String::from_utf8_lossy(text));
        for name in crates.iter().filter(|name| !named.contains(*name)).cloned().collect::<Vec<_>>() {
            let names = match &in_proofs {
                Some(text) => imports(text, &name),
                None => rack_source::names_crate(text, &name),
            };
            if names {
                named.insert(name);
            }
        }
        named.len() < crates.len()
    })?;
    Ok(named)
}

/// Whether a file of AnTT names something of this crate: `Rattle.NAME` and no longer name.
pub(crate) fn imports(text: &str, name: &str) -> bool {
    let path = format!("Rattle.{name}");
    text.match_indices(&path).any(|(at, _)| !text[at + path.len()..].starts_with(|c: char| c.is_alphanumeric() || matches!(c, '_' | '-' | '\'')))
}

/// The first `extern "Rust"` block of the project in `dir`, by its file and line.
pub fn project_calls_rust(dir: &Path) -> Result<Option<(String, usize)>> {
    let mut found = None;
    walk_sources(dir.into(), &whole(), &mut |file, source| {
        found = rack_source::foreign_code(source).rust.map(|line| (file.to_string(), line));
        found.is_none()
    })?;
    Ok(found)
}

/// The first condition on a feature in the `.rs` files of the project in `dir`, by its file, its line and the feature's name. The compiler takes none in
/// any other.
pub fn project_asks_for_feature(dir: &Path) -> Result<Option<(String, usize, String)>> {
    let mut found = None;
    walk_sources(dir.into(), &whole(), &mut |file, source| {
        found = rack_source::written_feature(source).filter(|_| file.ends_with(".rs")).map(|(line, name)| (file.to_string(), line, name));
        found.is_none()
    })?;
    Ok(found)
}

/// Whether the project in `dir` has a build script. What has its name and is no file is an error, and never a crate without one.
pub fn project_has_script(dir: &Path) -> Result<bool> {
    let cannot = |why: String| Error::new(Code::Io, format!("{SCRIPT_FILE} {why}")).with("file", SCRIPT_FILE);
    match std::fs::symlink_metadata(dir.join(SCRIPT_FILE)) {
        Ok(meta) if meta.is_file() => Ok(true),
        Ok(_) => Err(cannot("is not a regular file: a project's build script is its own file".into())),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(false),
        Err(e) => Err(cannot(format!("cannot be read: {e}"))),
    }
}

/// Whether any source of the project in `dir` shows a test ([`rack_source::shows_tests`]): every file under its
/// src/, whatever its name, since a module's path may give any. One that cannot be read is an
/// error, and never a crate without tests.
pub fn project_shows_tests(dir: &Path) -> Result<bool> {
    show_tests(dir.into(), &whole())
}

/// The same of these sources.
pub(crate) fn show_tests(top: Files, sources: &[Source]) -> Result<bool> {
    let mut shows = false;
    walk_sources(top, sources, &mut |_, source| {
        shows = rack_source::shows_tests(source);
        !shows
    })?;
    Ok(shows)
}

/// Calls `each` with every file that is the crate's own Rattle or Rust, whatever its name, by its path from `top`, for as long as that gives true.
fn walk_sources(top: Files, sources: &[Source], each: &mut dyn FnMut(&str, &[u8]) -> bool) -> Result<()> {
    walk(top, sources, &|to| to == "src" || to.starts_with("src/"), each)
}

/// Calls `each` with every file of those sources whose place in the crate `takes` has, for as long as that gives true.
fn walk(top: Files, sources: &[Source], takes: &dyn Fn(&str) -> bool, each: &mut dyn FnMut(&str, &[u8]) -> bool) -> Result<()> {
    fn below(path: &Path, shown: &str, without: &[String], each: &mut dyn FnMut(&str, &[u8]) -> bool) -> Result<bool> {
        let cannot = |e| Error::wrap(Code::Io, e, format!("cannot read {shown}, to see what the crate has")).with("file", shown);
        let meta = std::fs::symlink_metadata(path).map_err(cannot)?;
        if meta.is_dir() {
            let mut entries: Vec<_> = std::fs::read_dir(path).and_then(|d| d.collect::<std::io::Result<_>>()).map_err(cannot)?;
            entries.sort_by_key(|e: &std::fs::DirEntry| e.file_name());
            for e in entries {
                let name = e.file_name().to_string_lossy().into_owned();
                if !without.contains(&name) && !below(&e.path(), &format!("{shown}/{name}"), &[], each)? {
                    return Ok(false);
                }
            }
            return Ok(true);
        }
        if !meta.is_file() {
            return Err(Error::new(Code::Io, format!("{shown} is not a regular file or folder: a project's sources are its own files")).with("file", shown));
        }
        Ok(each(shown, &std::fs::read(path).map_err(cannot)?))
    }
    for s in sources.iter().filter(|s| takes(&s.to)) {
        let top = match top {
            Files::Folder(top) => top,
            Files::Held(files) => {
                let itself = files.get(&s.from).map(|data| (s.from.clone(), *data));
                let below = within(files, &s.from).filter(|(path, _)| !s.without.iter().any(|w| path.split('/').next() == Some(w))).map(|(path, data)| (format!("{}/{path}", s.from), data));
                if itself.into_iter().chain(below).any(|(path, data)| !each(&path, data)) {
                    break;
                }
                continue;
            }
        };
        let at = top.join(&s.from);
        let there = !matches!(std::fs::symlink_metadata(&at), Err(e) if e.kind() == std::io::ErrorKind::NotFound);
        if there && !below(&at, &s.from, &s.without, each)? {
            break;
        }
    }
    Ok(())
}

/// The files of a crate of these sources, by the places that they have in it.
pub(crate) fn files_of(top: Files, sources: &[Source]) -> Result<BTreeMap<String, Vec<u8>>> {
    let mut found = BTreeMap::new();
    for s in sources {
        walk(top, std::slice::from_ref(s), &|_| true, &mut |path, data| {
            found.insert(format!("{}{}", s.to, &path[s.from.len()..]), data.to_vec());
            true
        })?;
    }
    Ok(found)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_projects_tests_are_found_in_any_file_of_its_sources() {
        let dir = std::env::temp_dir().join(format!("rack-shows-tests-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("src/deep/er")).unwrap();
        assert!(!project_shows_tests(&dir).unwrap());
        std::fs::write(dir.join("src/lib.rs"), "#[path = \"deep/er/t.inc\"] mod t;").unwrap();
        // Outside src/, nothing is the crate's.
        std::fs::create_dir_all(dir.join("tests")).unwrap();
        std::fs::write(dir.join("tests/a.rt"), "#[test] fn a() {}").unwrap();
        assert!(!project_shows_tests(&dir).unwrap());
        std::fs::write(dir.join("src/deep/er/t.inc"), "#[test] fn a() {}").unwrap();
        assert!(project_shows_tests(&dir).unwrap());
        std::fs::remove_file(dir.join("src/deep/er/t.inc")).unwrap();
        std::os::unix::fs::symlink("/nowhere", dir.join("src/deep/er/t.rt")).unwrap();
        let e = project_shows_tests(&dir).unwrap_err();
        assert!(e.code == Code::Io && e.to_string().contains("src/deep/er/t.rt"), "{e}");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_projects_build_script_is_the_file_of_that_name_beside_its_manifest() {
        let dir = std::env::temp_dir().join(format!("rack-shows-script-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("src")).unwrap();
        std::fs::write(dir.join("src/build.rt"), "").unwrap();
        assert_eq!(project_shows(&dir).unwrap(), Shown::default());
        std::fs::write(dir.join(SCRIPT_FILE), "fn main() {}").unwrap();
        assert_eq!(project_shows(&dir).unwrap(), Shown { script: true, ..Shown::default() });
        std::fs::remove_file(dir.join(SCRIPT_FILE)).unwrap();
        std::os::unix::fs::symlink("src/build.rt", dir.join(SCRIPT_FILE)).unwrap();
        let e = project_shows(&dir).unwrap_err();
        assert!(e.code == Code::Io && e.to_string().contains("build.rt is not a regular file"), "{e}");
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
