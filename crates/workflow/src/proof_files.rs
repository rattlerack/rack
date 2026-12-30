//! The proof files that rack verify keeps on request: of every step, all that AnTT checked in it, by which a program that
//! does not trust the compiler can check it again. They are laid out by crate, under the names that Rattle's rules give
//! them, and beside them a list for each member says in which order Rattle's own recheck takes them.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use rack_bazel::{GATHERED, LINUX_LOGIC, PROOF_FILES_SUFFIX};
use rack_failure::{Code, Error, Result};
use rack_schema::names::can_of_module;

use crate::consumer::Env;
use crate::kept::io_err;
use crate::staged::Staged;

/// The package of the stage that lists the crates of each member asked for.
pub(crate) const PACKAGE: &str = ".rack/proof-files";

/// What the name of a member's list ends with.
const LIST: &str = ".order";

/// Rattle's module, as Bazel names its folder, and the steps of a crate that a recheck reads, in their order. A verdict
/// checks the types of what it uses of Rattle's own library itself, so a recheck reads no typing step of that.
const RATTLE: &str = "rattle+";
const STEPS: [&str; 4] = ["contracts", "theorem", "typing", "verdict"];
const LIBRARY_STEPS: [&str; 2] = ["contracts", "theorem"];

/// The rule of that package: a line for each crate that a member is made of, those below it first, in the order that they
/// are linked. What only the tests use is not among them.
const RULE: &str = r#"_Crates = provider(fields = ["lines"])

def _crates_impl(target, ctx):
    below = []
    for name in ["deps", "crate"]:
        value = getattr(ctx.rule.attr, name, None)
        for dep in value if type(value) == "list" else [value]:
            if type(dep) == "Target" and _Crates in dep:
                below.append(dep[_Crates].lines)
    line = "\t".join([target.label.repo_name, target.label.package, target.label.name])
    return [_Crates(lines = depset([line], transitive = below, order = "postorder"))]

_crates = aspect(implementation = _crates_impl, attr_aspects = ["deps", "crate"])

def _crate_list_impl(ctx):
    output = ctx.actions.declare_file(ctx.label.name)
    ctx.actions.write(output, "".join([line + "\n" for line in ctx.attr.of[_Crates].lines.to_list()]))
    return [DefaultInfo(files = depset([output]))]

crate_list = rule(implementation = _crate_list_impl, attrs = {"of": attr.label(mandatory = True, aspects = [_crates])})
"#;

/// The room that the files take at the least while they are written: nearly twice the 4.4 GB of the logic's and the library's with
/// toolchain 0.27.376, since the sandbox sends them as one file, which goes once they are unpacked.
const LEAST_ROOM: u64 = 8 << 30;

/// What a run that keeps them has in its scratch beside a build's: the logic's and the library's proof files are 4.4 GB with
/// toolchain 0.27.376. So a project has the room there that it has in any other run.
pub(crate) const SCRATCH: i64 = 6 << 30;

/// The target of that package for a member.
pub(crate) fn target(name: &str) -> String {
    format!("//{PACKAGE}:{name}{LIST}")
}

/// What that target writes, under /scratch.
pub(crate) fn listed(name: &str) -> String {
    format!("workspace/bazel-bin/{PACKAGE}/{name}{LIST}")
}

/// The files of the package, by name: `crates` are the members asked for, each with its label.
pub(crate) fn package(crates: &[(String, String)]) -> [(&'static str, String); 2] {
    let mut build = "load(\":list.bzl\", \"crate_list\")\n".to_string();
    for (name, label) in crates {
        build.push_str(&format!("\ncrate_list(\n    name = \"{name}{LIST}\",\n    of = \"{label}\",\n)\n"));
    }
    [("list.bzl", RULE.to_string()), ("BUILD.bazel", build)]
}

/// Checks, before anything is proved, that the files can be kept in `out`.
pub(crate) fn check(e: &Env, out: &Path) -> Result<()> {
    let bad = |why: String| Err(Error::new(Code::InvalidArgument, format!("--proof-files {} {why}", out.display())));
    if e.manager.host.platform() == rack_schema::MACOS_ARM64 {
        return Err(Error::new(Code::InvalidArgument, "rack keeps proof files on Linux alone: Rattle's recheck, which reads them, knows no proof for macOS"));
    }
    match fs::read_dir(out) {
        Err(err) if err.kind() == io::ErrorKind::NotFound => {}
        Err(err) => return Err(Error::wrap(Code::Io, err, format!("cannot read --proof-files {}", out.display()))),
        Ok(mut entries) => {
            if entries.next().is_some() {
                return bad("is not empty: name a new folder or an empty one".into());
            }
        }
    }
    let parent = beside(out)?;
    if !parent.is_dir() {
        return bad(format!("is to be made in {}, which is no folder", parent.display()));
    }
    let free = (e.manager.host.free_bytes)(parent).map_err(io_err("cannot measure the free space at", parent))?;
    if free < LEAST_ROOM {
        let gib = |bytes: u64| bytes as f64 / (1u64 << 30) as f64;
        return Err(Error::new(Code::Io, format!("--proof-files {} needs at least {:.0} GiB while it is written, and {:.1} GiB are free there", out.display(), gib(LEAST_ROOM), gib(free))));
    }
    Ok(())
}

/// The folder that `out` is in: what is kept there is made beside it, and takes its name once it is whole.
pub(crate) fn beside(out: &Path) -> Result<&Path> {
    out.parent().ok_or_else(|| Error::new(Code::InvalidArgument, format!("--proof-files {} is no folder that rack can make", out.display())))
}

/// Where a folder of Bazel's outputs belongs: by its crate's project, can or, for Rattle's library and logic, `rattle`.
fn place(at: &str, project: &str) -> PathBuf {
    let (owner, rest) = match at.strip_prefix("external/").and_then(|rest| rest.split_once('/')) {
        Some((repo, rest)) => {
            let module = repo.trim_end_matches('+');
            (can_of_module(module).unwrap_or(module), rest)
        }
        None => (project, at),
    };
    Path::new(owner).join(rest)
}

/// Moves the proof files that a run of `st` left under its export folder to the new folder `to`, on the same disk, and
/// writes the members' lists there. A step that a list needs and that left no file is an error.
pub(crate) fn lay_out(st: &Staged, export_dir: &Path, to: &Path) -> Result<()> {
    fn folders(dir: &Path, rel: &str, out: &mut Vec<String>) -> io::Result<()> {
        for e in fs::read_dir(dir)? {
            let e = e?;
            let name = e.file_name().to_string_lossy().into_owned();
            let at = if rel.is_empty() { name } else { format!("{rel}/{name}") };
            if at.ends_with(PROOF_FILES_SUFFIX) || at.ends_with(LINUX_LOGIC) {
                out.push(at);
            } else if !at.ends_with(rack_bazel::RECORD_SUFFIX) {
                folders(&e.path(), &at, out)?;
            }
        }
        Ok(())
    }
    // A workspace's own root module has no crate.
    let project = &st.workspace.members[0].manifest.name;
    let gathered = export_dir.join(GATHERED);
    let mut found = Vec::new();
    if gathered.exists() {
        folders(&gathered, "", &mut found).map_err(io_err("cannot read", &gathered))?;
    }
    fs::create_dir(to).map_err(io_err("cannot make", to))?;
    for at in &found {
        let there = to.join(place(at, project));
        let parent = there.parent().expect("a folder of a crate");
        fs::create_dir_all(parent).map_err(io_err("cannot make", parent))?;
        fs::rename(gathered.join(at), &there).map_err(io_err("cannot write", &there))?;
    }
    for name in &st.targets {
        let crates = export_dir.join("results").join(listed(name));
        let crates = fs::read_to_string(&crates).map_err(io_err("cannot read", &crates))?;
        let list = order(name, (st.member(name).manifest.kind == "bin", !st.no_verdict_over_foreign(name)), &crates, project, |at| to.join(at).is_dir())?;
        let file = to.join(format!("{name}{LIST}"));
        fs::write(&file, list).map_err(io_err("cannot write", &file))?;
    }
    Ok(())
}

/// A member's list, a folder on each line, from the lines of its crates. A program may have no `verdict`, for its foreign code.
fn order(name: &str, (program, verdict): (bool, bool), crates: &str, project: &str, there: impl Fn(&Path) -> bool) -> Result<String> {
    let missing = |what: &str| Error::new(Code::Internal, format!("the run left no proof files of {what}, so those of {name} are not whole"));
    let logic = place(&format!("external/{RATTLE}/{LINUX_LOGIC}"), project);
    if !there(&logic) {
        return Err(missing("the logic"));
    }
    let mut list = vec![logic];
    let mut last_line = None;
    for line in crates.lines() {
        let [repo, package, name] = line.split('\t').collect::<Vec<_>>()[..] else {
            return Err(Error::new(Code::Internal, format!("{line:?} names no crate")));
        };
        let folder = [if repo.is_empty() { String::new() } else { format!("external/{repo}/") }, if package.is_empty() { String::new() } else { format!("{package}/") }].concat();
        let library = repo == RATTLE;
        // A program with foreign code is made of a crate beside it, which has its theorem.
        let beside_its_crate = last_line == Some(format!("{repo}\t{package}\t{name}.crate"));
        last_line = Some(line.to_string());
        let last = list.len();
        for step in if library { &LIBRARY_STEPS[..] } else { &STEPS[..] } {
            let at = place(&format!("{folder}{name}.{step}{PROOF_FILES_SUFFIX}"), project);
            if there(&at) {
                list.push(at);
            } else if (*step == "theorem" && !beside_its_crate) || (library && *step == "contracts") {
                return Err(missing(&format!("the {step} of {name}")));
            }
        }
        // Whoever uses a crate reads its contracts and its types; a program has neither step, and a verdict.
        let whole = library || list[last..].iter().any(|at| at.to_string_lossy().ends_with(&format!(".verdict{PROOF_FILES_SUFFIX}"))) || list.len() - last == 3 || (beside_its_crate && !verdict);
        if !whole {
            return Err(missing(&format!("a step of {name}")));
        }
    }
    if program && verdict && !list.last().is_some_and(|at| at.to_string_lossy().ends_with(&format!(".verdict{PROOF_FILES_SUFFIX}"))) {
        return Err(missing(&format!("the verdict of {name}")));
    }
    Ok(list.iter().map(|at| format!("{}\n", at.display())).collect())
}

/// Gives the finished folder `made` the name `out`, which is not there or an empty folder.
pub(crate) fn put(made: &Path, out: &Path) -> Result<()> {
    fs::rename(made, out).map_err(|err| match err.kind() {
        io::ErrorKind::DirectoryNotEmpty | io::ErrorKind::AlreadyExists => Error::new(Code::InvalidArgument, format!("--proof-files {} is no longer empty: name a new folder or an empty one", out.display())),
        _ => Error::wrap(Code::Io, err, format!("cannot write --proof-files {}", out.display())),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const LINES: &str = "rattle+\tlibrary/core\tcore\ncan.wire+\t\twire\n\t\tapp\n";

    fn list(program: bool, gone: &str) -> Result<String> {
        order("app", (program, true), LINES, "app", |at| {
            let at = at.to_string_lossy();
            let made = if at.starts_with("app/") { at.ends_with("app.theorem.cache") || at.ends_with("app.verdict.cache") } else { !at.contains(".verdict.") };
            made && at != gone
        })
    }

    // What Rattle's recheck is given: the logic, then of each crate the steps it reads, those below first, the verdict last.
    #[test]
    fn a_list_has_each_step_after_those_it_uses() {
        let want = "rattle/bazel/checked_linux_logic rattle/library/core/core.contracts.cache rattle/library/core/core.theorem.cache wire/wire.contracts.cache wire/wire.theorem.cache wire/wire.typing.cache app/app.theorem.cache app/app.verdict.cache";
        assert_eq!(list(true, "").unwrap().lines().collect::<Vec<_>>().join(" "), want);
    }

    // A program with foreign code: its crate has the theorem, and the program itself the verdict, or nothing where it gets none.
    #[test]
    fn a_program_with_foreign_code_is_listed_after_its_crate() {
        let lines = LINES.replace("\t\tapp\n", "\t\tapp.crate\n\t\tapp\n");
        let list = |verdict: bool, gone: &str| {
            order("app", (true, verdict), &lines, "app", |at| {
                let at = at.to_string_lossy();
                let made = if at.starts_with("app/app.crate.") { !at.contains(".verdict.") } else if at.starts_with("app/") { verdict && at.ends_with("app.verdict.cache") } else { !at.contains(".verdict.") };
                made && at != gone
            })
        };
        let of_app = |list: Result<String>| list.unwrap().lines().filter(|l| l.starts_with("app/")).collect::<Vec<_>>().join(" ");
        assert_eq!(of_app(list(true, "")), "app/app.crate.contracts.cache app/app.crate.theorem.cache app/app.crate.typing.cache app/app.verdict.cache");
        assert_eq!(of_app(list(false, "")), "app/app.crate.contracts.cache app/app.crate.theorem.cache app/app.crate.typing.cache");
        for gone in ["app/app.crate.theorem.cache", "app/app.verdict.cache"] {
            assert!(list(true, gone).is_err(), "{gone}");
        }
    }

    #[test]
    fn a_list_is_whole_or_an_error() {
        for (at, says) in list(true, "").unwrap().lines().map(|at| (at.to_string(), if at.contains("logic") { "the logic" } else { at.split('/').next_back().unwrap().split('.').next().unwrap() }.to_string())).collect::<Vec<_>>() {
            let err = list(true, &at).expect_err(&at);
            assert!(err.message.contains(&says) && err.message.contains("no proof files"), "{at}: {}", err.message);
        }
    }

    #[test]
    fn a_folder_goes_to_its_crates_owner() {
        for (at, to) in [("external/rattle+/library/std/std.theorem.cache", "rattle/library/std/std.theorem.cache"), ("external/can.wire+/wire.typing.cache", "wire/wire.typing.cache"), ("app.verdict.cache", "app/app.verdict.cache")] {
            assert_eq!(place(at, "app"), Path::new(to));
        }
    }
}
