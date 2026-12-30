//! Workspaces (specification section 7.1): where the project or the workspace of a folder is, and
//! its members, read from their manifests and decided on as a whole. A project in no workspace is
//! read as a workspace of itself alone, in folder `.`.

use std::collections::BTreeMap;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use rack_failure::{Code, Error, Result};
use rack_schema::{Beside, MAX_MANIFEST_BYTES, Manifest, ReadFrom, Stands, ToolchainManifest, WorkspaceFile, stands};

use crate::init::{InitResult, init, new_manifest};
use crate::manifest::{MANIFEST_FILE, read_bounded, read_manifest_file};
use crate::txn::Project;
use crate::generate::{Foreign, Linked};
use crate::source::{Shown, project_shows};
use crate::{Homes, Wait};
use crate::skills::Skills;
use crate::members::{MemberInfo, Refusal, decide_workspace};

/// The foreign code of each can of a graph, and of those that it is made of, by the can's name.
pub type CanCode = BTreeMap<String, Foreign>;

/// What the files of each crate show, by its name, and the foreign code that it is linked with.
pub type CrateCode = BTreeMap<String, (Shown, Linked)>;

/// The workspace's file, at its top.
pub const WORKSPACE_FILE: &str = "rack-workspace.toml";

/// The folders whose files a build reads and a can holds.
pub const SOURCE_FOLDERS: [&str; 4] = ["src", "specs", "proofs", "lemmas"];

/// Where a folder's project or workspace is.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Place {
    /// The folder of the lock and of rack's state: the workspace's top, or the project's own.
    pub top: PathBuf,
    /// Whether the top has a rack-workspace.toml.
    pub listed: bool,
    /// The member whose folder this is, by folder. `None` at the top of a workspace that is no
    /// member itself.
    pub here: Option<String>,
}

/// One member, with its rack.toml as it is written.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Member {
    /// Its folder, relative to the top.
    pub folder: String,
    pub manifest: Manifest,
    pub text: Vec<u8>,
}

/// The members of a workspace, sorted by folder, and the order that has each after those it
/// depends on.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Workspace {
    pub listed: bool,
    pub members: Vec<Member>,
    /// The members' names, dependencies first.
    pub order: Vec<String>,
}

/// The path of a member's file from the top.
pub fn member_path(folder: &str, name: &str) -> String {
    if folder == "." { name.to_string() } else { format!("{folder}/{name}") }
}

fn exists(path: &Path) -> Result<bool> {
    match fs::symlink_metadata(path) {
        Ok(_) => Ok(true),
        Err(e) if matches!(e.kind(), io::ErrorKind::NotFound | io::ErrorKind::NotADirectory) => Ok(false),
        Err(e) => Err(Error::wrap(Code::Io, e, format!("cannot read {}", path.display()))),
    }
}

fn read_list(top: &Path) -> Result<WorkspaceFile> {
    let path = top.join(WORKSPACE_FILE);
    let data = read_bounded(&path, MAX_MANIFEST_BYTES as u64)?.ok_or_else(|| Error::new(Code::Io, format!("{} is gone", path.display())))?;
    WorkspaceFile::parse(&data).map_err(|e| Error::wrap(Code::InvalidManifest, e, format!("{} is invalid", path.display())).with("file", WORKSPACE_FILE))
}

/// Finds the project or workspace of `dir`: the nearest rack-workspace.toml in it or in a folder
/// above it, or else `dir` alone. A project below a workspace that does not list it is refused.
pub fn locate(dir: &Path) -> Result<Place> {
    let dir = std::path::absolute(dir).map_err(|e| Error::wrap(Code::Io, e, "cannot resolve the project folder"))?;
    let project = exists(&dir.join(MANIFEST_FILE))?;
    if let Some(top) = workspace_above(&dir)? {
        let top = top.as_path();
        let folder = dir.strip_prefix(top).expect("an ancestor is a prefix").to_string_lossy().into_owned();
        let folder = if folder.is_empty() { ".".to_string() } else { folder };
        let listed = read_list(top)?.members.contains(&folder);
        if !listed && project {
            return Err(Error::new(
                Code::InvalidManifest,
                format!("{folder} is a project below the workspace {}, which does not list it: add {folder:?} to its members", top.join(WORKSPACE_FILE).display()),
            )
            .with("file", WORKSPACE_FILE)
            .with("folder", folder));
        }
        if !listed && folder != "." {
            // No project's folder: reading its manifest says so.
            read_manifest_file(&dir)?;
        }
        return Ok(Place { top: top.to_path_buf(), listed: true, here: listed.then_some(folder) });
    }
    Ok(Place { top: dir, listed: false, here: Some(".".into()) })
}

/// The top of the workspace that `dir` is in or below, if any.
pub fn workspace_above(dir: &Path) -> Result<Option<PathBuf>> {
    let dir = std::path::absolute(dir).map_err(|e| Error::wrap(Code::Io, e, "cannot resolve the project folder"))?;
    for top in dir.ancestors() {
        if exists(&top.join(WORKSPACE_FILE))? {
            return Ok(Some(top.to_path_buf()));
        }
    }
    Ok(None)
}

/// Whether the workspace at `top` lists no member yet.
pub fn lists_none(top: &Path) -> Result<bool> {
    Ok(read_list(top)?.members.is_empty())
}

/// The workspace's file at `top` with the new project `m` in `parent` listed last, once the
/// members are found to be a workspace with it; the rest of the file stays as its author wrote it.
fn listing(top: &Path, parent: &Path, m: &Manifest) -> Result<Vec<u8>> {
    let dir = parent.join(&m.name);
    let folder = dir.strip_prefix(top).map_err(|e| Error::wrap(Code::Internal, e, "a new member lies below its workspace"))?;
    let shown = folder.display();
    let cannot = |e: &str| Error::new(Code::InvalidManifest, format!("cannot add {shown} to {WORKSPACE_FILE}: {e}")).with("file", WORKSPACE_FILE);
    let folder = folder.to_str().ok_or_else(|| cannot("its path is not UTF-8"))?;
    let path = top.join(WORKSPACE_FILE);
    let data = read_bounded(&path, MAX_MANIFEST_BYTES as u64)?.ok_or_else(|| Error::new(Code::Io, format!("{} is gone", path.display())))?;
    let listed = WorkspaceFile::with_member(&data, folder).map_err(|e| cannot(&e.to_string()))?;
    check_no_link(top, folder)?;
    let mut members = read_members(top)?;
    members.push(Member { folder: folder.into(), manifest: m.clone(), text: vec![] });
    Workspace::new(true, members)?;
    Ok(listed)
}

/// Makes the project `name` in a new folder in `parent`, as [`init`] does, as a member of the
/// workspace at `top`. The members are decided on with it first, and the list written with it: what
/// is refused leaves the workspace as it was, with nothing made. An agent's skills, when they are given, go to the top, where one set is for
/// every member.
#[allow(clippy::too_many_arguments)]
pub fn init_member(top: &Path, parent: &Path, name: &str, kind: &str, toolchain: &ToolchainManifest, skills: Option<&Skills>, homes: &Homes, wait: Wait) -> Result<InitResult> {
    let parent = std::path::absolute(parent).map_err(|e| Error::wrap(Code::Io, e, "cannot resolve the current folder"))?;
    let m = new_manifest(name, kind, &toolchain.id)?;
    listing(top, &parent, &m)?;
    let p = Project::open(top, homes, wait)?;
    let result = (|| {
        // Again, now that no other operation changes the workspace.
        let listed = listing(top, &parent, &m)?;
        if let Some(skills) = skills {
            skills.plan(top)?;
        }
        let mut made = init(&parent, name, kind, toolchain)?;
        p.commit(&[(WORKSPACE_FILE.to_string(), listed)].into()).map_err(|e| {
            let code = e.code;
            Error::wrap(code, e, format!("made {}, and could not list it: add its folder to {WORKSPACE_FILE}", made.path.display()))
        })?;
        if let Some(skills) = skills {
            made.skills = p.write_skills(skills)?.written.iter().map(|path| top.join(path)).collect();
        }
        Ok(made)
    })();
    p.close()?;
    result
}

/// Refuses a member's folder that is reached through a link, which could be another member's.
fn check_no_link(top: &Path, folder: &str) -> Result<()> {
    let mut path = top.to_path_buf();
    for name in folder.split('/').filter(|n| *n != ".") {
        path.push(name);
        let is_link = fs::symlink_metadata(&path).is_ok_and(|m| m.file_type().is_symlink());
        if is_link {
            return Err(Error::new(Code::InvalidManifest, format!("{WORKSPACE_FILE} lists {folder}, but {} is a link: list the folder itself", path.display())).with("folder", folder));
        }
    }
    Ok(())
}

/// Reads the members that the workspace at `top` lists, in its order.
fn read_members(top: &Path) -> Result<Vec<Member>> {
    let mut members: Vec<Member> = Vec::new();
    for folder in read_list(top)?.members {
        check_no_link(top, &folder)?;
        let dir = top.join(&folder);
        if !exists(&dir.join(MANIFEST_FILE))? {
            return Err(Error::new(Code::InvalidManifest, format!("{WORKSPACE_FILE} lists {folder}, which has no {MANIFEST_FILE}")).with("folder", folder));
        }
        let (manifest, text) = read_manifest_file(&dir)?;
        members.push(Member { folder, manifest, text });
    }
    Ok(members)
}

impl Place {
    /// Reads the members and decides whether they are a workspace.
    pub fn read(&self) -> Result<Workspace> {
        if !self.listed {
            let (manifest, text) = read_manifest_file(&self.top)?;
            return Workspace::alone(manifest, text);
        }
        Workspace::new(true, read_members(&self.top)?)
    }
}

/// The folder of the member whose sources hold `folder`, if one does.
fn inside(folders: &[&str], folder: &str) -> Option<String> {
    let holds = |outer: &str| SOURCE_FOLDERS.iter().any(|s| folder == member_path(outer, s) || folder.starts_with(&format!("{}/", member_path(outer, s))));
    folders.iter().find(|outer| holds(outer)).map(|outer| outer.to_string())
}

impl Workspace {
    /// The workspace of these members, in the order given; INVALID_MANIFEST, naming the members
    /// concerned, when they are none.
    pub fn new(listed: bool, mut members: Vec<Member>) -> Result<Workspace> {
        let infos = infos(&members);
        let order = decide_workspace(&infos).map_err(|why| refusal(&members, why))?;
        members.iter().try_for_each(|m| check_programs(&members, m))?;
        members.sort_by(|a, b| a.folder.cmp(&b.folder));
        Ok(Workspace { listed, members, order })
    }

    /// A project in no workspace, as the one member of its own.
    pub fn alone(manifest: Manifest, text: Vec<u8>) -> Result<Workspace> {
        Workspace::new(false, vec![Member { folder: ".".into(), manifest, text }])
    }

    /// The toolchain, which every member selects.
    pub fn toolchain(&self) -> &str {
        &self.members[0].manifest.toolchain
    }

    pub fn infos(&self) -> Vec<MemberInfo> {
        infos(&self.members)
    }

    pub fn by_name(&self, name: &str) -> Option<&Member> {
        self.members.iter().find(|m| m.manifest.name == name)
    }

    pub fn by_folder(&self, folder: &str) -> Option<&Member> {
        self.members.iter().find(|m| m.folder == folder)
    }

    /// The members in the order that has dependencies first.
    pub fn ordered(&self) -> impl Iterator<Item = &Member> {
        self.order.iter().map(|n| self.by_name(n).expect("the order holds the members' names"))
    }

    /// These members with what they and their tests depend on, however far below, dependencies first. What only the tests of
    /// a member below need is not among them.
    pub fn closure(&self, names: &[String]) -> Vec<&Member> {
        self.closure_of(names, ReadFrom::Folder)
    }

    /// These members and those that they themselves depend on, whatever their tests need.
    pub fn closure_without_tests(&self, names: &[String]) -> Vec<&Member> {
        self.closure_of(names, ReadFrom::Registry)
    }

    /// The foreign code that this member is linked with, and the harness of its tests: its own, and that of the members and cans that it is made of.
    /// `shown` says what each member shows. A build script is a program apart, and what it is made of is no part of either.
    fn linked(&self, name: &str, shown: &BTreeMap<String, Shown>, cans: &CanCode) -> Linked {
        let reach = |place: ReadFrom| {
            let (mut found, mut met, mut next) = (Foreign::default(), std::collections::BTreeSet::new(), vec![name.to_string()]);
            while let Some(m) = next.pop().and_then(|n| self.by_name(&n)) {
                if met.insert(m.manifest.name.clone()) {
                    found.add(&m.manifest.name, shown[&m.manifest.name]);
                    let place = if m.manifest.name == name { place } else { ReadFrom::Registry };
                    for used in m.manifest.is_made_of(place) {
                        if self.by_name(used).is_some() { next.push(used.clone()) } else if let Some(code) = cans.get(used) { found.extend(code) }
                    }
                }
            }
            found
        };
        Linked { program: reach(ReadFrom::Registry), tests: reach(ReadFrom::Folder) }
    }

    /// What the files of each member show, by its name, and the foreign code that it is linked with. `top` is the workspace's folder, and `cans` what
    /// is known of the cans.
    pub fn code(&self, top: &Path, cans: &CanCode) -> Result<CrateCode> {
        let shown: BTreeMap<String, Shown> = self.members.iter().map(|m| Ok((m.manifest.name.clone(), project_shows(&top.join(&m.folder))?))).collect::<Result<_>>()?;
        Ok(shown.iter().map(|(name, s)| (name.clone(), (*s, self.linked(name, &shown, cans)))).collect())
    }

    /// `asked` is what is read of the members named; of those below them, what a reader of their cans is given.
    fn closure_of(&self, names: &[String], asked: ReadFrom) -> Vec<&Member> {
        let mut wanted: std::collections::BTreeSet<&str> = names.iter().map(String::as_str).collect();
        for name in self.order.iter().rev().filter(|n| self.by_name(n).is_some()) {
            if wanted.contains(name.as_str()) {
                let m = self.by_name(name).expect("a name of the order");
                let place = if names.contains(name) { asked } else { ReadFrom::Registry };
                wanted.extend(m.manifest.asks(place).keys().filter_map(|n| self.by_name(n)).map(|m| m.manifest.name.as_str()));
            }
        }
        self.ordered().filter(|m| wanted.contains(m.manifest.name.as_str())).collect()
    }
}

/// Refuses a member that names a program which cannot be a part of it.
fn check_programs(members: &[Member], m: &Member) -> Result<()> {
    for (name, asked) in &m.manifest.several.programs {
        let found = members.iter().find(|o| o.manifest.name == *name);
        let beside = found.map(|o| Beside { is_program: o.manifest.kind == "bin", version: o.manifest.version.clone(), several: !o.manifest.several.files.is_empty() });
        let folder = found.map(|o| o.folder.as_str()).unwrap_or_default();
        let why = match stands(asked, beside.as_ref()) {
            Stands::Fits => continue,
            Stands::NotThere => format!("the workspace has no member {name}: a program that belongs to another is a member of the same workspace"),
            Stands::ALibrary => format!("{folder} is a library: what a program is made of goes in its [dependencies]"),
            Stands::OtherVersion => format!("{folder} is {}, and {asked} is asked for, exactly", found.expect("it has a version").manifest.version),
            Stands::OfSeveral => format!("{folder} is made of several files itself, and its executable alone would not run"),
        };
        return Err(Error::new(Code::InvalidManifest, format!("{} names the program {name} in its {MANIFEST_FILE}: {why}", m.manifest.name)).with("members", format!("{},{name}", m.manifest.name)));
    }
    Ok(())
}

fn infos(members: &[Member]) -> Vec<MemberInfo> {
    let folders: Vec<&str> = members.iter().map(|m| m.folder.as_str()).collect();
    members
        .iter()
        .map(|m| MemberInfo {
            folder: m.folder.clone(),
            name: m.manifest.name.clone(),
            is_program: m.manifest.kind == "bin",
            version: m.manifest.version.clone(),
            toolchain: m.manifest.toolchain.clone(),
            inside: inside(&folders, &m.folder),
            dependencies: m.manifest.asks(ReadFrom::Folder),
        })
        .collect()
}

fn refusal(members: &[Member], why: Refusal) -> Error {
    let named = |name: &str| members.iter().find(|m| m.manifest.name == name).expect("a refusal names members");
    let (msg, who) = match why {
        Refusal::Empty => (format!("{WORKSPACE_FILE} lists no member"), vec![]),
        Refusal::FolderTwice { folder } => (format!("{WORKSPACE_FILE} lists {folder} twice"), vec![folder]),
        Refusal::NameTwice { name, first, second } => (format!("{first} and {second} are both named {name}: a workspace has one member of a name"), vec![first, second]),
        Refusal::InsideSources { folder, outer } => (format!("{folder} lies in the sources of {outer}, which would build it as a part of itself: move it"), vec![folder, outer]),
        Refusal::ToolchainDiffers { first, second } => {
            let (a, b) = (named(&first), named(&second));
            (
                format!("{first} ({}) selects toolchain {}, and {second} ({}) toolchain {}: the members of a workspace share one", a.folder, a.manifest.toolchain, b.folder, b.manifest.toolchain),
                vec![first, second],
            )
        }
        Refusal::OnProgram { member, dependency } => (format!("{member} depends on {dependency}, which is a program: only a library crate can be used"), vec![member, dependency]),
        Refusal::NotGiven { member, dependency } => {
            let (asked, own) = (&named(&member).manifest.asks(ReadFrom::Folder)[&dependency], named(&dependency));
            (format!("{member} asks for {dependency} {asked}, and {} is {}", own.folder, own.manifest.version), vec![member, dependency])
        }
        Refusal::Cycle(path) => (format!("members depend on each other in a cycle: {} → {}", path.join(" → "), path[0]), path),
    };
    Error::new(Code::InvalidManifest, msg).with("members", who.join(","))
}

#[cfg(test)]
#[path = "workspace_test.rs"]
mod workspace_test;
