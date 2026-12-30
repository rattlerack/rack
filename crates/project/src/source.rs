//! What a project's own files show, which decides what its BUILD.bazel has.

use std::path::Path;

use rack_failure::{Code, Error, Result};

use rack_source::ForeignCode;

use crate::generate::{PROCESS, SCRIPT_FILE};

/// What a crate's own files show of it, beside its rack.toml.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Shown {
    /// A source shows a test.
    pub tests: bool,
    /// It has a build.rt.
    pub script: bool,
    /// A source names the crate `process` of Rattle's library, which is given to those crates alone: it starts programs by C.
    pub process: bool,
    /// What its sources have of foreign code.
    pub foreign: ForeignCode,
}

impl Shown {
    /// What a crate shows whose sources, each by its path from the crate's folder, are these.
    pub fn of<'a>(files: impl IntoIterator<Item = (&'a str, &'a [u8])>) -> Shown {
        let mut shown = Shown::default();
        for (path, data) in files {
            shown.script |= path == SCRIPT_FILE;
            if path.starts_with("src/") {
                shown.add(data);
            }
        }
        shown
    }

    fn add(&mut self, source: &[u8]) {
        self.tests |= rack_source::shows_tests(source);
        self.process |= rack_source::names_crate(source, PROCESS);
        let found = rack_source::foreign_code(source);
        self.foreign = ForeignCode { calls: self.foreign.calls || found.calls, called: self.foreign.called || found.called, rust: self.foreign.rust.or(found.rust) };
    }

    /// Whether the crate has foreign code, for which it is linked by the C compiler.
    pub fn calls_foreign(&self) -> bool {
        self.foreign.calls || self.foreign.called
    }
}

/// What the project in `dir` shows.
pub fn project_shows(dir: &Path) -> Result<Shown> {
    let mut shown = Shown { script: project_has_script(dir)?, ..Shown::default() };
    each_source(dir, &mut |source| {
        shown.add(source);
        true
    })?;
    Ok(shown)
}

/// The first `extern "Rust"` block of the project in `dir`, by its file and line.
pub fn project_calls_rust(dir: &Path) -> Result<Option<(String, usize)>> {
    let mut found = None;
    walk_sources(dir, &mut |file, source| {
        found = rack_source::foreign_code(source).rust.map(|line| (file.to_string(), line));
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
    let mut shows = false;
    each_source(dir, &mut |source| {
        shows = rack_source::shows_tests(source);
        !shows
    })?;
    Ok(shows)
}

fn each_source(dir: &Path, each: &mut dyn FnMut(&[u8]) -> bool) -> Result<()> {
    walk_sources(dir, &mut |_, source| each(source))
}

/// Calls `each` with every file of the project's src/, by its path from the project's folder, for as long as that gives true.
fn walk_sources(dir: &Path, each: &mut dyn FnMut(&str, &[u8]) -> bool) -> Result<()> {
    fn walk(path: &Path, shown: &str, each: &mut dyn FnMut(&str, &[u8]) -> bool) -> Result<bool> {
        let cannot = |e| Error::wrap(Code::Io, e, format!("cannot read {shown}, to see what the crate has")).with("file", shown);
        let meta = std::fs::symlink_metadata(path).map_err(cannot)?;
        if meta.is_dir() {
            let mut entries: Vec<_> = std::fs::read_dir(path).and_then(|d| d.collect::<std::io::Result<_>>()).map_err(cannot)?;
            entries.sort_by_key(|e: &std::fs::DirEntry| e.file_name());
            for e in entries {
                if !walk(&e.path(), &format!("{shown}/{}", e.file_name().to_string_lossy()), each)? {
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
    let src = dir.join("src");
    match std::fs::symlink_metadata(&src) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
        _ => walk(&src, "src", each).map(drop),
    }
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
    fn a_project_shows_that_a_source_of_it_names_process() {
        let of = |files: &[(&str, &str)]| Shown::of(files.iter().map(|(path, text)| (*path, text.as_bytes()))).process;
        assert!(of(&[("src/lib.rt", "mod run;"), ("src/run.rt", "use process::Command;")]));
        // A build script is a program apart, which has it in any case.
        assert!(!of(&[("src/lib.rt", "use std::process;"), ("build.rt", "use process::Command;")]));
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
