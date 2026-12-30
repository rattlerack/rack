//! The proof files that rack verify keeps on request: of every step, all that AnTT checked in it, by which a program that
//! does not trust the compiler can check it again. They are laid out by crate, under the names that Rattle's rules give
//! them, and beside them a list for each member says in which order Rattle's own recheck takes them.

use std::collections::BTreeMap;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use rack_bazel::{GATHERED, LINUX_LOGIC, LibraryProofs, PROOF_FILES_SUFFIX};
use rack_failure::{Code, Error, Result};
use rack_schema::ToolchainManifest;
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

/// The same where several builds make them: the results of the library, 3.2 GB, stay beside them until the last build has taken them.
const LEAST_ROOM_OF_SEVERAL: u64 = 12 << 30;

/// What a run that proves the logic and the library for their proof files has in its scratch beside a build's: those files are 4.4 GB with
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
    check_room(e, out, false)
}

/// Checks that the disk of `out` has the room for the files while one build makes them, or `several`.
pub(crate) fn check_room(e: &Env, out: &Path, several: bool) -> Result<()> {
    let (parent, least) = (beside(out)?, if several { LEAST_ROOM_OF_SEVERAL } else { LEAST_ROOM });
    let free = (e.manager.host.free_bytes)(parent).map_err(io_err("cannot measure the free space at", parent))?;
    if free < least {
        let gib = |bytes: u64| bytes as f64 / (1u64 << 30) as f64;
        return Err(Error::new(Code::Io, format!("--proof-files {} needs at least {:.0} GiB while it is written, and {:.1} GiB are free there", out.display(), gib(least), gib(free))));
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

/// The proof files of a command, as its builds leave them, in a folder that gets its name once they are whole.
pub(crate) struct Kept {
    to: PathBuf,
    /// The project whose crate Bazel has in no module of its own. A workspace's own root module has no crate.
    project: String,
    /// What each member is made of, by its name, in the lines of its list's rule.
    crates: BTreeMap<String, String>,
}

/// Whether a folder is there and holds a file, however deep. A step whose result was taken leaves an empty one.
fn holds_a_file(dir: &Path) -> io::Result<bool> {
    let entries = match fs::read_dir(dir) {
        Err(e) if matches!(e.kind(), io::ErrorKind::NotFound | io::ErrorKind::NotADirectory) => return Ok(false),
        entries => entries?,
    };
    for e in entries {
        let e = e?;
        if !e.file_type()?.is_dir() || holds_a_file(&e.path())? {
            return Ok(true);
        }
    }
    Ok(false)
}

impl Kept {
    /// None yet, for the new folder `to`, which has to be on the disk of the builds' export folders.
    pub fn new(st: &Staged, to: PathBuf) -> Result<Kept> {
        fs::create_dir(&to).map_err(io_err("cannot make", &to))?;
        Ok(Kept { to, project: st.workspace.members[0].manifest.name.clone(), crates: BTreeMap::new() })
    }

    /// Moves in the proof files of the steps that a build which passed ran itself, from its export folder. A step that an earlier build ran too is an error: nothing says then whose files the others rest on.
    pub fn take_in(&mut self, st: &Staged, export_dir: &Path) -> Result<()> {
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
        let gathered = export_dir.join(GATHERED);
        let mut found = Vec::new();
        if gathered.exists() {
            folders(&gathered, "", &mut found).map_err(io_err("cannot read", &gathered))?;
        }
        let others = matches!(st.proof_files, Some(LibraryProofs::Given(_)));
        for at in &found {
            let from = gathered.join(at);
            if others && !holds_a_file(&from).map_err(io_err("cannot read", &from))? {
                continue;
            }
            let there = self.to.join(place(at, &self.project));
            if there.exists() {
                return Err(Error::new(Code::Internal, format!("two builds left proof files of the step {at}")));
            }
            let parent = there.parent().expect("a folder of a crate");
            fs::create_dir_all(parent).map_err(io_err("cannot make", parent))?;
            fs::rename(&from, &there).map_err(io_err("cannot write", &there))?;
        }
        Ok(())
    }

    /// Reads what each member that a build which passed was for is made of.
    pub fn read_crates(&mut self, st: &Staged, export_dir: &Path) -> Result<()> {
        for name in &st.targets {
            let crates = export_dir.join("results").join(listed(name));
            self.crates.insert(name.clone(), fs::read_to_string(&crates).map_err(io_err("cannot read", &crates))?);
        }
        Ok(())
    }

    /// Writes the lists of the members that `st` is for, once every build has passed. A step that a list needs and of which there are
    /// no files is an error.
    pub fn finish(&self, st: &Staged) -> Result<()> {
        for name in &st.targets {
            let crates = self.crates.get(name).ok_or_else(|| Error::new(Code::Internal, format!("no build said what {name} is made of")))?;
            let there = |at: &Path| holds_a_file(&self.to.join(at)).unwrap_or(false);
            let list = order(name, (st.member(name).manifest.kind == "bin", !st.no_verdict_over_foreign(name)), crates, &self.project, there)?;
            let file = self.to.join(format!("{name}{LIST}"));
            fs::write(&file, list).map_err(io_err("cannot write", &file))?;
        }
        Ok(())
    }
}

/// Whether a toolchain's rules let a build take the library's results and keep the proof files of its own steps: then its build flags
/// have the option, as a build that asks for none has it. With another, one build proves all.
pub(crate) fn takes_several_builds(toolchain: &ToolchainManifest) -> bool {
    toolchain.bazel.build_flags.iter().any(|f| f == rack_bazel::KEEPS_PROOF_FILES)
}

/// The results of the toolchain's logic and library that a build recorded, from its export folder, laid out in the new folder `to` as the
/// toolchain has its own: those of each step in a folder named by its key.
pub(crate) fn lay_library(export_dir: &Path, to: &Path) -> Result<()> {
    fn records(dir: &Path, out: &mut Vec<PathBuf>) -> io::Result<()> {
        for e in fs::read_dir(dir)? {
            let e = e?;
            if !e.file_type()?.is_dir() {
                continue;
            }
            if e.file_name().to_string_lossy().ends_with(rack_bazel::RECORD_SUFFIX) {
                for file in fs::read_dir(e.path())? {
                    out.push(file?.path());
                }
            } else {
                records(&e.path(), out)?;
            }
        }
        Ok(())
    }
    let from = export_dir.join(GATHERED);
    let bad = |file: &Path, why: &str| Error::new(Code::Integrity, format!("a proof step of the toolchain's library left {}, {why}", file.file_name().unwrap_or_default().to_string_lossy()));
    let mut found = Vec::new();
    records(&from, &mut found).map_err(io_err("cannot read", &from))?;
    fs::create_dir(to).map_err(io_err("cannot make", to))?;
    if found.is_empty() {
        return Err(Error::new(Code::Internal, "the build of the toolchain's library recorded no result"));
    }
    for file in found {
        let key = file.file_stem().unwrap_or_default().to_string_lossy().into_owned();
        if !rack_transport::is_digest(&key) || file.extension().is_none_or(|e| e != "tar") {
            return Err(bad(&file, "which is no result"));
        }
        let open = || fs::File::open(&file).map(io::BufReader::new).map_err(io_err("cannot read", &file));
        // This refuses links, special files and names that leave their folder.
        let (held, _) = rack_transport::read_plain_tar(open()?, "key", 128)?;
        if held.as_deref() != Some(format!("{key}\n").as_bytes()) {
            return Err(bad(&file, "which does not end with its own key"));
        }
        let into = to.join(&key);
        fs::create_dir(&into).map_err(io_err("cannot make", &into))?;
        for entry in tar::Archive::new(open()?).entries().map_err(io_err("cannot read", &file))? {
            let mut entry = entry.map_err(io_err("cannot read", &file))?;
            let at = into.join(entry.path().map_err(io_err("cannot read", &file))?);
            let folder = if entry.header().entry_type().is_dir() { &at } else { at.parent().expect("a file of a record lies in a folder") };
            fs::create_dir_all(folder).map_err(io_err("cannot make", folder))?;
            if !entry.header().entry_type().is_dir() {
                fs::File::create_new(&at).and_then(|mut f| io::copy(&mut entry, &mut f)).map_err(io_err("cannot write", &at))?;
            }
        }
        fs::remove_file(&file).map_err(io_err("cannot remove", &file))?;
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
