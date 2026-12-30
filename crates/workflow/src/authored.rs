//! What an author's own BUILD.bazel says that rack does not take over, told to whoever locks the project or packages the crate by a recipe.

use rack_failure::{Error, Result};
use rack_progress::Progress;
use rack_project::{BUILD_FILE, Fate, Generated, GeneratedState, MANIFEST_FILE, NotTaken, Project, Workspace, member_path, settled};

/// The most lines that a message has of a file. A stranger's may say any number of things.
const MAX_LINES: usize = 100;

/// These lines below what they are of.
fn listed(lines: &[String]) -> String {
    let shown: String = lines.iter().take(MAX_LINES).map(|line| format!("\n  {line}")).collect();
    match lines.len().saturating_sub(MAX_LINES) {
        0 => shown,
        more => format!("{shown}\n  and {more} more"),
    }
}

/// Which of the names given to `--leave-out` are of licence files, by their paths, and which of what an author's BUILD.bazel says.
pub(crate) fn left_out(names: &[String]) -> (Vec<String>, Vec<String>) {
    names.iter().cloned().partition(|name| name.contains('/') || rack_publish::is_licence_file(name))
}

/// The refusal of names that the author's BUILD.bazel does not say.
fn unsaid(names: &[String]) -> Vec<String> {
    names.iter().map(|name| format!("{name} is named as left out, and the author's {BUILD_FILE} does not say it, nor is it a licence file: do not name it")).collect()
}

/// Refuses names that the author's BUILD.bazel does not say.
pub(crate) fn check_named(found: &[NotTaken], names: &[String]) -> Result<()> {
    let unknown: Vec<String> = names.iter().filter(|name| !found.iter().any(|n| n.name.as_ref() == Some(name))).cloned().collect();
    if unknown.is_empty() {
        return Ok(());
    }
    Err(rack_publish::policy_error(rack_publish::RULE_RECIPE, BUILD_FILE, unsaid(&unknown).join("\n")).with("attributes", unknown.join(",")))
}

/// Tells what a recipe's can does not take over of what the crate's author says, and gives it back. It is refused where that has to be
/// settled first: by a line of the recipe, or by naming it among `names` as left out. `given` is all that `--leave-out` has.
pub(crate) fn settle(progress: &Progress, found: Vec<NotTaken>, names: &[String], given: &[String]) -> Result<Vec<NotTaken>> {
    let tell = |found: &[NotTaken]| {
        for n in found.iter().take(MAX_LINES) {
            let left = if n.fate == Fate::Named { ". It is left out, as you say" } else { "" };
            progress.note(format!("{}{left}", n.told()));
        }
    };
    let why = match settled(found, names) {
        Ok(found) => {
            tell(&found);
            return Ok(found);
        }
        Err(why) => why,
    };
    tell(&why.notes);
    let can_go: Vec<&str> = why.stopping.iter().filter(|n| n.fate == Fate::Named).filter_map(|n| n.name.as_deref()).collect();
    let mut lines: Vec<String> = why
        .stopping
        .iter()
        .map(|n| match (&n.name, n.fate) {
            (Some(name), Fate::Named) => format!("{}. If the can is right without it, leave it out by name: `--leave-out {name}`", n.told()),
            _ => n.told(),
        })
        .collect();
    lines.extend(unsaid(&why.unknown));
    let file = why.stopping.first().map_or(BUILD_FILE, |n| &n.file).to_string();
    let e = rack_publish::policy_error(rack_publish::RULE_RECIPE, &file, format!("the crate's author says in {file} what the recipe does not take over, and each of these has to be settled first:{}", listed(&lines)))
        .with("attributes", why.names.join(","));
    if can_go.is_empty() {
        return Err(e);
    }
    let mut all: Vec<&str> = given.iter().map(String::as_str).filter(|name| !why.unknown.iter().any(|u| u == name)).chain(can_go).collect();
    let mut met = std::collections::HashSet::new();
    all.retain(|name| met.insert(*name));
    Err(e.hint(format!("once you know that the can is right without them: `--leave-out {}`", all.join(","))))
}

/// What the build files that somebody edited by hand say of the members' crates, and rack's own do not.
pub(crate) fn not_taken(p: &Project, w: &Workspace, generated: &[Generated]) -> Result<Vec<NotTaken>> {
    let mut all = vec![];
    for (m, g) in w.members.iter().zip(generated) {
        if let (GeneratedState::Modified, Some(build)) = (g.states().1, &g.build) {
            let of = |name: &str| member_path(&m.folder, name);
            all.extend(rack_project::not_taken(&m.manifest, &p.dir.join(&m.folder), (&of(BUILD_FILE), build), &of(MANIFEST_FILE))?);
        }
    }
    Ok(all)
}

/// What the refusal to replace such files adds of them.
pub(crate) fn told_of(found: &[NotTaken]) -> String {
    if found.is_empty() {
        return String::new();
    }
    format!(". What it says and rack does not take over:{}", listed(&found.iter().map(NotTaken::told).collect::<Vec<_>>()))
}

/// The attributes in these, each once, as a failure's details have them.
pub(crate) fn named(found: &[NotTaken]) -> String {
    let names: std::collections::BTreeSet<&str> = found.iter().filter_map(|n| n.name.as_deref()).collect();
    names.into_iter().collect::<Vec<_>>().join(",")
}

/// A failure with the attributes that it is about, where there are any.
pub(crate) fn about(e: Error, found: &[NotTaken]) -> Error {
    match named(found) {
        names if names.is_empty() => e,
        names => e.with("attributes", names),
    }
}

/// Tells what goes with the files that `rack lock --regenerate` replaces.
pub(crate) fn tell(progress: &Progress, found: &[NotTaken]) {
    for n in found.iter().take(MAX_LINES) {
        progress.note(format!("not taken over: {}", n.told()));
    }
}
