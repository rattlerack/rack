//! The decision whether a list of members is a workspace. It follows the Lean model in
//! formal/RackFormal/Workspace.lean: [`decide_workspace`] is its decide, [`turn`] its turn, and [`unpublished`] its
//! unpublished, check for check in the same order. tests/model checks the two against each other;
//! a defect is fixed in the model first.

use std::collections::BTreeMap;

use rack_schema::Version;

/// One member as the decision reads it: its folder, as the list gives it, what its rack.toml
/// says, and the folder of the member, if any, whose sources hold this one's folder.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MemberInfo {
    pub folder: String,
    pub name: String,
    pub is_program: bool,
    pub version: String,
    pub toolchain: String,
    pub inside: Option<String>,
    /// Its direct dependencies' minimum versions, members and cans alike, and its tests' too: each member is built
    /// with its tests.
    pub dependencies: BTreeMap<String, String>,
}

/// Why a list of members is no workspace.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Refusal {
    Empty,
    FolderTwice { folder: String },
    NameTwice { name: String, first: String, second: String },
    /// The folder lies in the sources of the member in `outer`.
    InsideSources { folder: String, outer: String },
    ToolchainDiffers { first: String, second: String },
    OnProgram { member: String, dependency: String },
    /// A member asks for a later version of another than its folder has, another major one, or a release where the folder has a
    /// pre-release of other numbers.
    NotGiven { member: String, dependency: String },
    /// Each of these depends on the next, and the last on the first.
    Cycle(Vec<String>),
}

fn find<'a>(ms: &'a [MemberInfo], name: &str) -> Option<&'a MemberInfo> {
    ms.iter().find(|m| m.name == name)
}

/// The members that `m` depends on, by name. Its other dependencies are cans.
pub fn below<'a>(ms: &[MemberInfo], m: &'a MemberInfo) -> Vec<&'a str> {
    m.dependencies.keys().map(String::as_str).filter(|n| find(ms, n).is_some()).collect()
}

/// Says whether these are a workspace: the members' names, each after those it depends on, or why
/// they are not one.
pub fn decide_workspace(ms: &[MemberInfo]) -> Result<Vec<String>, Refusal> {
    if ms.is_empty() {
        return Err(Refusal::Empty);
    }
    for (i, m) in ms.iter().enumerate() {
        if ms[i + 1..].iter().any(|o| o.folder == m.folder) {
            return Err(Refusal::FolderTwice { folder: m.folder.clone() });
        }
    }
    for (i, m) in ms.iter().enumerate() {
        if let Some(o) = find(&ms[i + 1..], &m.name) {
            return Err(Refusal::NameTwice { name: m.name.clone(), first: m.folder.clone(), second: o.folder.clone() });
        }
    }
    for m in ms {
        if let Some(outer) = &m.inside {
            return Err(Refusal::InsideSources { folder: m.folder.clone(), outer: outer.clone() });
        }
    }
    if let Some(o) = ms.iter().find(|o| o.toolchain != ms[0].toolchain) {
        return Err(Refusal::ToolchainDiffers { first: ms[0].name.clone(), second: o.name.clone() });
    }
    for m in ms {
        for (name, asked) in &m.dependencies {
            let Some(o) = find(ms, name) else { continue };
            if o.is_program {
                return Err(Refusal::OnProgram { member: m.name.clone(), dependency: o.name.clone() });
            }
            if !Version::of(&o.version).gives(&Version::of(asked)) {
                return Err(Refusal::NotGiven { member: m.name.clone(), dependency: o.name.clone() });
            }
        }
    }
    order(ms)
}

/// Takes the members one at a time, the first in the list whose dependencies are all taken. When
/// none is, those left hold a cycle.
fn order(ms: &[MemberInfo]) -> Result<Vec<String>, Refusal> {
    let mut done: Vec<String> = Vec::new();
    let mut left: Vec<&MemberInfo> = ms.iter().collect();
    while let Some(i) = left.iter().position(|m| below(ms, m).iter().all(|n| done.iter().any(|d| d == n))) {
        done.push(left.remove(i).name.clone());
    }
    if left.is_empty() { Ok(done) } else { Err(Refusal::Cycle(cycle(ms, &left))) }
}

/// Follows, from the first member left, the first dependency that is left too, until it comes to
/// a member already passed.
fn cycle(ms: &[MemberInfo], left: &[&MemberInfo]) -> Vec<String> {
    let mut m = left[0];
    let mut path = vec![m.name.clone()];
    loop {
        let next = below(ms, m).into_iter().find_map(|n| left.iter().find(|o| o.name == n)).expect("a member left depends on another left");
        if let Some(at) = path.iter().position(|n| *n == next.name) {
            return path.split_off(at);
        }
        path.push(next.name.clone());
        m = next;
    }
}

/// What a command that prepares several members for the registry does with one of them, when it comes to it in the order that has
/// dependencies first (the model's Turn).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Turn {
    /// The registry has it in this version: there is nothing to prepare.
    Published,
    /// It is left out: each of these members, in the version that it asks for, is neither published nor prepared by this command.
    Waits(Vec<(String, String)>),
    /// It is checked now, against what is published and what this command has prepared.
    Check,
}

/// The turn of `m`. `prepared` says which members this command has prepared so far: the registry takes them before this one, so to it
/// they are as good as published. It follows the model's turn.
pub fn turn(ms: &[MemberInfo], published: &dyn Fn(&str, &str) -> bool, prepared: &dyn Fn(&str, &str) -> bool, m: &MemberInfo) -> Turn {
    if published(&m.name, &m.version) {
        return Turn::Published;
    }
    let awaited = unpublished(ms, &|name, version| published(name, version) || prepared(name, version), m);
    if awaited.is_empty() { Turn::Check } else { Turn::Waits(awaited) }
}

/// The requests, by name and version, for members whose version is not `published`: what a
/// member's publication waits for.
pub fn unpublished(ms: &[MemberInfo], published: &dyn Fn(&str, &str) -> bool, m: &MemberInfo) -> Vec<(String, String)> {
    m.dependencies.iter().filter(|(name, version)| find(ms, name).is_some() && !published(name, version)).map(|(n, v)| (n.clone(), v.clone())).collect()
}
