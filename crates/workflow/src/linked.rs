//! What a crate with foreign code is linked with (sections 8.2 to 8.4). A library is linked only in the programs above it: so where one is
//! checked before it is published and has no test, whose harness would be linked, rack has a program linked that only uses it. And of a link
//! that failed for a library that is not there, the library and the crate that asked for it are told in place of what else was missing for it.

use std::collections::BTreeSet;

use rack_failure::{Code, Error, Result};

use crate::staged::Staged;

/// The package of that program in the stage.
pub(crate) const PACKAGE: &str = ".rack/linked";

/// What ends the program's name, which is a crate's of its own: no can or project may have a name that ends in `_test`.
const PROGRAM: &str = "_linked_test";

/// It is compiled and linked, never run, and nothing of it is proved: what it uses is proved by itself.
const SOURCE: &str = "#![dialect(Rust)]\n\nfn main() {}\n";

fn program(name: &str) -> String {
    format!("{name}{PROGRAM}")
}

/// The label of the program over the crate `name`.
pub(crate) fn target(name: &str) -> String {
    format!("//{PACKAGE}:{}", program(name))
}

/// The files of the package, by name: `crates` are the libraries to link, each with its label.
pub(crate) fn package(crates: &[(String, String)]) -> [(&'static str, String); 2] {
    let mut build = "load(\"@rattle//bazel:rules.bzl\", \"rattle_binary\")\n".to_string();
    for (name, label) in crates {
        build.push_str(&format!(
            "\nrattle_binary(\n    name = \"{}\",\n    root = \"main.rt\",\n    srcs = [\"main.rt\"],\n    specs = [],\n    proofs = [],\n    deps = [\n        \"{}\",\n        \"{label}\",\n    ],\n    cc_deps = [],\n    proved = False,\n)\n",
            program(name),
            rack_project::STD_LABEL,
        ));
    }
    [("main.rt", SOURCE.to_string()), ("BUILD.bazel", build)]
}

/// The libraries that a linker says it did not find, by name and in its order: GNU's, LLVM's and Apple's.
fn not_found(said: &str) -> Vec<String> {
    let name = |line: &str| {
        let after = |mark: &str| line.split_once(mark).map(|(_, rest)| rest);
        let flag = after("cannot find -l").or_else(|| after("unable to find library -l")).map(|rest| rest.split([' ', ':']).next().unwrap_or(rest));
        let quoted = || after("library '").and_then(|rest| rest.strip_suffix("' not found"));
        flag.or_else(quoted).filter(|name| !name.is_empty()).map(String::from)
    };
    let mut seen = BTreeSet::new();
    said.lines().filter_map(|line| name(line.trim_end())).filter(|name| seen.insert(name.clone())).collect()
}

/// A line that only follows from a library that is not there.
fn follows(line: &str) -> bool {
    ["undefined reference to", "undefined symbol", "Undefined symbols for architecture", "referenced from:"].iter().any(|words| line.contains(words))
}

/// `err`, the failure of a run that said `said`, with the libraries that its link did not find and the crates whose scripts asked for them, if
/// that is why it failed.
pub(crate) fn told(st: &Staged, err: Error, said: &str) -> Error {
    let missing = not_found(said);
    if err.code != Code::BuildFailed || missing.is_empty() {
        return err;
    }
    match with_names(st, &err, said, &missing) {
        Ok(told) => told,
        // What a script said cannot be read any more: the linker's own words stand.
        Err(_) => err,
    }
}

fn with_names(st: &Staged, err: &Error, said: &str, missing: &[String]) -> Result<Error> {
    let mut asked: Vec<(String, Vec<&str>)> = vec![];
    for (name, script) in &st.scripts {
        let named = script.libraries()?;
        let its: Vec<&str> = missing.iter().filter(|library| named.contains(*library)).map(String::as_str).collect();
        if !its.is_empty() {
            asked.push((crate::scripts::file_of(st, name), its));
        }
    }
    let list = missing.join(", ");
    let (library, is, it) = if missing.len() == 1 { ("library", "is", "it") } else { ("libraries", "are", "them") };
    let by = match &asked[..] {
        [] => String::new(),
        all => format!(": {}", all.iter().map(|(file, its)| format!("{file} asks for {}", its.join(" and "))).collect::<Vec<_>>().join(", and ")),
    };
    let mut e = Error::new(Code::BuildFailed, format!("the C {library} {list} {is} not on this computer, or not where the linker looks{by}"))
        .with("libraries", missing.join(","))
        .hint(format!("install the package that has {it} for compiling: on Ubuntu and Debian its name ends in -dev, and `apt-cache search` finds it. If {it} should be here, look at how the script spells the name"));
    for (key, value) in &err.details {
        e.details.insert(key.clone(), value.clone());
    }
    let rest: Vec<&str> = said.lines().filter(|line| !follows(line)).collect();
    Ok(e.with("diagnostics", rack_bazel::excerpt(&rest.join("\n"))))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_linkers_words_for_a_library_that_is_not_there_are_read() {
        for (said, want) in [
            ("/usr/bin/ld.gold: error: cannot find -lssl\n/usr/bin/ld.gold: error: cannot find -lcrypto\n", &["ssl", "crypto"][..]),
            ("/usr/bin/ld: cannot find -lssl: No such file or directory\n/usr/bin/ld: cannot find -lssl: No such file or directory\n", &["ssl"]),
            ("ld.lld: error: unable to find library -lssl\n", &["ssl"]),
            ("ld: library 'ssl' not found\nclang: error: linker command failed\n", &["ssl"]),
            ("x.c:1: undefined reference to 'SSL_new'\n", &[]),
            ("cannot find -l\n", &[]),
        ] {
            assert_eq!(not_found(said), want, "{said}");
        }
    }
}
