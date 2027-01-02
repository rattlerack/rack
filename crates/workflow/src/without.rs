//! Libraries that a project uses and whose proofs are left out of a run, since neither the registry has them for this
//! platform nor this computer proved them (sections 7.6 and 8.2; `rack_project::library` decides it). The project's own
//! code is proved against what such a library promises. A program above one gets no verdict: Rattle gives it to a program
//! as a whole alone, so the program is then built unproved, beside the proofs of its own code.

use std::collections::BTreeSet;
use std::path::Path;

use rack_bazel::can_repo;
use rack_failure::{Code, Error, Result};
use rack_publish::{LIBRARY_ROOTS, archive_root, other_targets, target_of};
use rack_schema::LockedCan;

use crate::staged::Staged;

/// A library whose proofs a run left out.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NotProved {
    pub name: String,
    pub version: String,
    /// The other platforms that its proofs are published for, as the platform list names them.
    pub platforms: Vec<String>,
    /// Only the project's tests use it: what is built does not have it, and is proved without its proofs.
    pub tests_alone: bool,
    /// The other toolchain that the registry checked it with, where it did not check it with the one that runs.
    pub checked_with: Option<String>,
}

/// A can that the registry checked with another toolchain than the one that runs. That is news, and no reason for concern.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CheckedWith {
    pub name: String,
    pub version: String,
    /// The nearest toolchain that it was checked with.
    pub toolchain: String,
}

impl CheckedWith {
    /// That of a can of the catalog, if it is one.
    pub(crate) fn of(cat: &rack_trust::Catalog, r: &rack_schema::CanRecord, running: &rack_registry::Running) -> Option<CheckedWith> {
        running.fit(cat, r).other().map(|t| CheckedWith { name: r.name.clone(), version: r.version.clone(), toolchain: t.to_string() })
    }

    /// What a person is told of such cans, with the toolchain that runs: a line for each toolchain that checked some of them.
    pub fn notes(all: &[CheckedWith], running: &str) -> Vec<String> {
        let mut by_toolchain: Vec<(&str, Vec<&CheckedWith>)> = vec![];
        for can in all {
            match by_toolchain.iter_mut().find(|(t, _)| *t == can.toolchain) {
                Some((_, cans)) => cans.push(can),
                None => by_toolchain.push((&can.toolchain, vec![can])),
            }
        }
        let told = |(toolchain, cans): (&str, Vec<&CheckedWith>)| match cans[..] {
            [can] => format!("{} {} was checked with toolchain {toolchain}, and you're running {running}", can.name, can.version),
            _ => format!("{} crates were checked with toolchain {toolchain}, and you're running {running}: {}", cans.len(), cans.iter().map(|c| c.name.as_str()).collect::<Vec<_>>().join(", ")),
        };
        by_toolchain.into_iter().map(told).collect()
    }
}

impl NotProved {
    /// It as a can that another toolchain checked, if it is one.
    pub fn as_checked_with(&self) -> Option<CheckedWith> {
        Some(CheckedWith { name: self.name.clone(), version: self.version.clone(), toolchain: self.checked_with.clone()? })
    }

    /// What a person is told of it, on `platform`, where the registry checked it with the toolchain that runs, but not there.
    pub fn warning(&self, platform: &str) -> String {
        let can = format!("{} {}", self.name, self.version);
        let tests = if self.tests_alone { ". Only your tests use it" } else { "" };
        if self.platforms.is_empty() {
            return format!("{can}: nobody has published a proof of it, for any platform{tests}");
        }
        let elsewhere: Vec<&str> = self.platforms.iter().map(|p| rack_schema::people_say(p)).collect();
        format!("{can}: proved on {}, not yet on {}{tests}", elsewhere.join(" and "), rack_schema::people_say(platform))
    }
}

/// How a project's program comes to be proved as a whole.
pub const PROVE_WHOLE: &str = "`rack verify` proves everything here, and then `rack build` proves the whole";

/// What a person is told of a program that uses these and was built with no verdict, `how` saying what proves it whole. The
/// cans of the tests alone are no reason for that.
pub fn not_whole(program: &str, cans: &[NotProved], how: &str) -> String {
    let names: Vec<&str> = cans.iter().filter(|c| !c.tests_alone).map(|c| c.name.as_str()).collect();
    format!("{program} as a whole is not proved, since {} {} not: {how}", names.join(", "), if names.len() == 1 { "is" } else { "are" })
}

/// What a person is told of a build, by `how` and with the toolchain `running`, whose cans without proofs are all of those that another toolchain
/// checked: that their proofs were no part of it, and what checks them. None where that is not all there is to say.
pub fn no_part_of_it(cans: &[NotProved], running: &str, how: &str) -> Option<String> {
    let names: Vec<&str> = cans.iter().filter(|c| !c.tests_alone).map(|c| c.name.as_str()).collect();
    let all = cans.iter().filter(|c| !c.tests_alone).all(|c| c.checked_with.is_some());
    (all && !names.is_empty()).then(|| format!("the proofs of {} were no part of it: {how} checks them with toolchain {running}", names.join(", ")))
}

/// Refuses a can of programs, unpacked in `dir`, where the source of one leaves this platform out.
pub(crate) fn check_program(m: &rack_schema::Manifest, dir: &Path, platform: &str) -> Result<()> {
    let (target, name, version) = (target_of(platform)?, &m.name, &m.version);
    let mut others = vec![];
    for path in rack_publish::roots(m, dir)? {
        let root = std::fs::read(dir.join(&path)).map_err(|e| Error::wrap(Code::Io, e, format!("cannot read {path} of {name}")))?;
        others.extend(other_targets(target, &path, &root));
    }
    let Some(other) = others.first() else { return Ok(()) };
    Err(Error::new(Code::Resolution, format!("{name} {version} does not support {target}: {other}. Its author has to add \"{target}\" to that line, in a new version")).with("cans", rack_registry::key(name, version)).with("target", target))
}

/// A can of a graph and every one below it, by name.
fn reached<'a>(name: &str, graph: &'a [LockedCan]) -> BTreeSet<&'a str> {
    let mut found = BTreeSet::new();
    let mut next = vec![name];
    while let Some(name) = next.pop() {
        if let Some(can) = graph.iter().find(|c| c.name == name)
            && found.insert(can.name.as_str())
        {
            next.extend(can.dependencies.keys().map(String::as_str));
        }
    }
    found
}

/// What stands for the proofs of a can in this graph: its archive and those of all below it, whose contracts its proofs
/// read. With others below it, its proofs are others.
pub(crate) fn proofs_of(name: &str, graph: &[LockedCan]) -> String {
    let below = reached(name, graph);
    let text: String = graph.iter().filter(|c| below.contains(c.name.as_str())).map(|c| format!("{} {}\n", c.name, c.archive_sha256)).collect();
    rack_project::sha256(format!("{name}\n{text}").as_bytes())
}

/// The cans that these direct dependencies reach.
pub(crate) fn reached_from<'n, 'a>(direct: impl Iterator<Item = &'n String>, graph: &'a [LockedCan]) -> BTreeSet<&'a str> {
    direct.filter_map(|name| graph.iter().find(|c| c.name == *name)).flat_map(|can| reached(&can.name, graph)).collect()
}

/// Refuses a run that builds a can without proofs on a platform that the can's own source leaves out, naming every such can and
/// those that need it.
pub(crate) fn check_targets(st: &Staged, platform: &str) -> Result<()> {
    let used = st.cans_built_unproved();
    if used.is_empty() {
        return Ok(());
    }
    let target = target_of(platform)?;
    let (graph, archives) = match (&st.expect, &st.cas_dir) {
        (Some(graph), Some(cas)) => (graph, cas.join("sha256")),
        _ => return Err(Error::new(Code::Internal, "a build that leaves out proofs needs the locked graph and its archives")),
    };
    let (mut refused, mut keys) = (Vec::new(), Vec::new());
    for can in graph.iter().filter(|c| used.contains(&c.name)) {
        let key = rack_registry::key(&can.name, &can.version);
        let read = |path: &str| -> Result<Option<Vec<u8>>> {
            let archive = std::fs::File::open(archives.join(&can.archive_sha256)).map_err(|e| Error::wrap(Code::Io, e, format!("cannot open the archive of {key}")))?;
            rack_transport::read_member(archive, &format!("{}/{path}", archive_root(&can.name, &can.version)), rack_transport::CAN_LIMITS.file_bytes)
        };
        let mut root = None;
        for path in LIBRARY_ROOTS {
            if root.is_none() {
                root = read(path)?.map(|data| (path, data));
            }
        }
        if let Some(other) = root.and_then(|(path, data)| other_targets(target, path, &data)) {
            let above: Vec<String> = graph.iter().filter(|c| c.name != can.name && used.contains(&c.name) && reached(&c.name, graph).contains(can.name.as_str())).map(|c| format!("{} {}", c.name, c.version)).collect();
            let needed = if above.is_empty() { String::new() } else { format!(", which {} needs", above.join(" and ")) };
            refused.push(format!("{} {}{needed}: {other}", can.name, can.version));
            keys.push(key);
        }
    }
    if refused.is_empty() {
        return Ok(());
    }
    let (what, who) = if refused.len() == 1 { ("a can that does", "Its author has") } else { ("cans that do", "The author of each has") };
    Err(Error::new(Code::Resolution, format!("your project uses {what} not support {target}. {}. {who} to add \"{target}\" to that line, in a new version", refused.join("; "))).with("cans", keys.join(",")).with("target", target))
}

/// The package of the stage that asks for the proofs of the project's own crates, and of cans whose proofs are part of the
/// run, and for no other's: the target of a crate asks for those of all below it.
pub(crate) const PACKAGE: &str = ".rack/own";

/// The rule of that package. A library's proofs are its theorem, checked with its types; a program's, without its
/// verdict, are its theorem alone.
const RULE: &str = r#"load("@rattle//bazel:proofs.bzl", "ProofInfo")

def _own_proofs_impl(ctx):
    files = []
    for crate in ctx.attr.crates:
        if ProofInfo in crate:
            files += [depset([crate[ProofInfo].theorem]), crate[OutputGroupInfo].code]
        else:
            files.append(crate[OutputGroupInfo].theorem)
    return [DefaultInfo(files = depset(transitive = files))]

own_proofs = rule(implementation = _own_proofs_impl, attrs = {"crates": attr.label_list()})
"#;

/// The target of that package for a member.
pub(crate) fn own_target(name: &str) -> String {
    format!("//{PACKAGE}:{name}")
}

/// A can's crate, as any module's files name it.
pub(crate) fn can_crate(name: &str) -> String {
    format!("@@{}//:{name}", can_repo(name))
}

/// The files of the package, by name: `targets` are the crates whose proofs each member's target asks for.
pub(crate) fn package(targets: &[(String, Vec<String>)]) -> [(&'static str, String); 2] {
    let mut build = "load(\":own.bzl\", \"own_proofs\")\n".to_string();
    for (name, crates) in targets {
        let crates: String = crates.iter().map(|c| format!("        \"{c}\",\n")).collect();
        build.push_str(&format!("\nown_proofs(\n    name = \"{name}\",\n    crates = [\n{crates}    ],\n)\n"));
    }
    [("own.bzl", RULE.to_string()), ("BUILD.bazel", build)]
}

#[cfg(test)]
mod tests {
    use super::*;

    fn can(name: &str, archive: &str, below: &[&str]) -> LockedCan {
        LockedCan { name: name.into(), version: "1.0.0".into(), archive_sha256: archive.into(), dependencies: below.iter().map(|b| (b.to_string(), "1.0.0".to_string())).collect() }
    }

    #[test]
    fn a_warning_says_where_a_library_is_proved() {
        let on = |platforms: &[&str]| NotProved { name: "tincan".into(), version: "0.4.35".into(), platforms: platforms.iter().map(|p| p.to_string()).collect(), tests_alone: false, checked_with: None };
        assert_eq!(on(&["linux-x86_64"]).warning("macos-arm64"), "tincan 0.4.35: proved on Linux, not yet on macOS");
        assert_eq!(on(&["macos-arm64"]).warning("linux-x86_64"), "tincan 0.4.35: proved on macOS, not yet on Linux");
        assert_eq!(on(&["linux-x86_64", "macos-arm64"]).warning("linux-arm64"), "tincan 0.4.35: proved on Linux and macOS, not yet on linux-arm64");
        assert_eq!(on(&[]).warning("linux-x86_64"), "tincan 0.4.35: nobody has published a proof of it, for any platform");
        let of_tests = |platforms: &[&str]| NotProved { tests_alone: true, ..on(platforms) }.warning("macos-arm64");
        assert_eq!(of_tests(&["linux-x86_64"]), "tincan 0.4.35: proved on Linux, not yet on macOS. Only your tests use it");
        assert_eq!(of_tests(&[]), "tincan 0.4.35: nobody has published a proof of it, for any platform. Only your tests use it");
    }

    #[test]
    fn cans_that_another_toolchain_checked_share_a_note() {
        let can = |name: &str, toolchain: &str| CheckedWith { name: name.into(), version: "0.5.92".into(), toolchain: toolchain.into() };
        let notes = |all: &[CheckedWith], running: &str| CheckedWith::notes(all, running);
        assert_eq!(notes(&[can("almanac", "0.33.440")], "0.40.2"), ["almanac 0.5.92 was checked with toolchain 0.33.440, and you're running 0.40.2"]);
        // The same words whichever is newer.
        assert_eq!(notes(&[can("almanac", "0.40.2")], "0.33.440"), ["almanac 0.5.92 was checked with toolchain 0.40.2, and you're running 0.33.440"]);
        assert_eq!(
            notes(&[can("almanac", "0.33.440"), can("tincan", "0.27.376"), can("basilisk", "0.33.440")], "0.40.2"),
            ["2 crates were checked with toolchain 0.33.440, and you're running 0.40.2: almanac, basilisk", "tincan 0.5.92 was checked with toolchain 0.27.376, and you're running 0.40.2"]
        );
        assert!(notes(&[], "0.40.2").is_empty());
    }

    // What this computer proved of a can counts only for the very graph below it.
    #[test]
    fn a_cans_proofs_are_of_all_below_it() {
        let graph = |base: &str, aside: &str| [can("aside", aside, &[]), can("base", base, &[]), can("top", "t", &["base"])];
        let of = |name: &str, base: &str, aside: &str| proofs_of(name, &graph(base, aside));
        assert_eq!(of("top", "b", "a"), of("top", "b", "other"), "a can that it does not use");
        assert_ne!(of("top", "b", "a"), of("top", "other", "a"));
        assert_ne!(of("top", "b", "a"), of("base", "b", "a"));
        assert_eq!(reached_from(["top".to_string()].iter(), &graph("b", "a")), ["base", "top"].into());
        // A graph that goes in a circle ends.
        let circle = [can("one", "1", &["two"]), can("two", "2", &["one"])];
        assert_eq!(reached("one", &circle), ["one", "two"].into());
    }
}
