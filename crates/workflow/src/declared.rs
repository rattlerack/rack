//! Where a project declares a test, for a failure of it: outside an unconfined crate, Rattle's
//! assertions print no message or line, and the test's own place is the nearest there is.

use std::path::Path;

use rack_failure::{Failure, Place};

/// Gives each failed test of the crate `name` the place in `project`'s sources that declares it.
pub(crate) fn place_tests(project: &Path, name: &str, failures: &mut [Failure]) {
    let of_crate = |test: &str| test.split("::").next() == Some(name);
    if !failures.iter().any(|f| matches!(f, Failure::Test { name, .. } if of_crate(name))) {
        return;
    }
    let mut tests = Vec::new();
    collect(project, Path::new("src"), &mut tests);
    for f in failures {
        if let Failure::Test { name, declared, .. } = f
            && of_crate(name)
        {
            *declared = find(&tests, name);
        }
    }
}

/// A `#[test]` function: the modules its file is, its name and its place.
struct Declared {
    modules: Vec<String>,
    name: String,
    place: Place,
}

fn collect(project: &Path, dir: &Path, tests: &mut Vec<Declared>) {
    let Ok(entries) = std::fs::read_dir(project.join(dir)) else { return };
    for e in entries.flatten() {
        let rel = dir.join(e.file_name());
        if e.file_type().is_ok_and(|t| t.is_dir()) {
            collect(project, &rel, tests);
        } else if rel.extension().is_some_and(|x| x == "rt" || x == "rs")
            && let Ok(source) = std::fs::read_to_string(project.join(&rel))
        {
            declared_in(&rel, &source, tests);
        }
    }
}

/// The modules a file under src is: none for the crate's root, the folder's for its mod.rt.
fn modules_of(file: &Path) -> Vec<String> {
    let inside = file.strip_prefix("src").unwrap_or(file).with_extension("");
    let mut modules: Vec<String> = inside.iter().map(|s| s.to_string_lossy().into_owned()).collect();
    let root = modules.len() == 1 && ["lib", "main"].contains(&modules[0].as_str());
    if root || modules.last().is_some_and(|m| m == "mod") {
        modules.pop();
    }
    modules
}

fn declared_in(file: &Path, source: &str, tests: &mut Vec<Declared>) {
    let mut is_test = false;
    for (i, line) in source.lines().enumerate() {
        let mut code = line.trim();
        if let Some(rest) = code.strip_prefix("#[test]") {
            is_test = true;
            code = rest.trim_start();
        }
        // Other attributes, comments and blank lines may stand between the attribute and the
        // function.
        if code.is_empty() || code.starts_with("#[") || code.starts_with("//") {
            continue;
        }
        if is_test && let Some(at) = code.split_whitespace().position(|w| w == "fn") {
            let after = code.split_whitespace().nth(at + 1).unwrap_or("");
            let name: String = after.chars().take_while(|c| c.is_alphanumeric() || *c == '_').collect();
            tests.push(Declared { modules: modules_of(file), name, place: Place { file: file.to_string_lossy().into_owned(), line: i as u32 + 1, column: None } });
        }
        is_test = false;
    }
}

/// The one declaration of the test the runner calls `CRATE::MODULE::..::NAME`, or none when the
/// sources leave it open.
fn find(tests: &[Declared], name: &str) -> Option<Place> {
    let path: Vec<&str> = name.split("::").collect();
    let [_, modules @ .., name] = &path[..] else { return None };
    // A file's own modules come first in the path; the rest are modules written inside it.
    let fits = |t: &&Declared| t.name == *name && t.modules.len() <= modules.len() && t.modules.iter().zip(modules).all(|(a, b)| a == b);
    let deepest = tests.iter().filter(fits).map(|t| t.modules.len()).max()?;
    let mut found = tests.iter().filter(fits).filter(|t| t.modules.len() == deepest);
    match (found.next(), found.next()) {
        (Some(t), None) => Some(t.place.clone()),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_test_is_placed_where_its_module_declares_it() {
        let mut tests = Vec::new();
        for (file, source) in [
            ("src/lib.rt", "mod tests;\n#[test]\nfn adds() {}\nfn helper() {}\n#[cfg(test)]\nmod inner {\n    #[test]\n    #[should_panic]\n    // why\n    pub fn twice() {}\n}\nmod other {\n    #[test] fn twice() {}\n}\n"),
            ("src/tests.rt", "#[test]\nfn adds()\n{\n}\n"),
            ("src/deep/mod.rt", "#[test]\nfn sinks() {}\n"),
        ] {
            declared_in(Path::new(file), source, &mut tests);
        }
        let at = |name: &str| find(&tests, name).map(|p| p.to_string());
        assert_eq!(at("wire::adds").as_deref(), Some("src/lib.rt:3"));
        assert_eq!(at("wire::tests::adds").as_deref(), Some("src/tests.rt:2"));
        assert_eq!(at("wire::deep::sinks").as_deref(), Some("src/deep/mod.rt:2"));
        assert_eq!(at("wire::inner::twice"), None, "two modules of one file declare it");
        assert_eq!(at("wire::helper"), None, "not a test");
        assert_eq!(at("wire::other::sinks"), None, "in another module");
    }
}
