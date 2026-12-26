//! Whether a project shows a test, which decides the test target of its BUILD.bazel.

use std::path::Path;

use rack_failure::{Code, Error, Result};

/// Whether any source of the project in `dir` shows a test ([`rack_source::shows_tests`]): every file under its
/// src/, whatever its name, since a module's path may give any. One that cannot be read is an
/// error, and never a crate without tests.
pub fn project_shows_tests(dir: &Path) -> Result<bool> {
    fn walk(path: &Path, shown: &str) -> Result<bool> {
        let cannot = |e| Error::wrap(Code::Io, e, format!("cannot read {shown}, to see whether the crate has tests")).with("file", shown);
        let meta = std::fs::symlink_metadata(path).map_err(cannot)?;
        if meta.is_dir() {
            for e in std::fs::read_dir(path).map_err(cannot)? {
                let e = e.map_err(cannot)?;
                if walk(&e.path(), &format!("{shown}/{}", e.file_name().to_string_lossy()))? {
                    return Ok(true);
                }
            }
            return Ok(false);
        }
        if !meta.is_file() {
            return Err(Error::new(Code::Io, format!("{shown} is not a regular file or folder: a project's sources are its own files")).with("file", shown));
        }
        Ok(rack_source::shows_tests(&std::fs::read(path).map_err(cannot)?))
    }
    let src = dir.join("src");
    match std::fs::symlink_metadata(&src) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(false),
        _ => walk(&src, "src"),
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
}
