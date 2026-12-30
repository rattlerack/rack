//! Workspaces (specification section 7.1): where the project or the workspace of a folder is, and
//! its members, read from their manifests and decided on as a whole. A project in no workspace is
//! read as a workspace of itself alone, in folder `.`.

use std::collections::BTreeMap;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use rack_failure::{Code, Error, Result};
use rack_schema::{MAX_MANIFEST_BYTES, Manifest, ReadFrom, ToolchainManifest, WorkspaceFile};

use crate::init::{InitResult, init, new_manifest};
use crate::manifest::{MANIFEST_FILE, read_bounded, read_manifest_file};
use crate::txn::Project;
use crate::generate::{Foreign, Linked, generate_build_of_script, generate_build_over, with_programs};
use crate::given::Given;
use crate::bins::{BINS, PROOF_FOLDERS, decide_bins, named_by, read_bins, refused};
use crate::source::{Files, Shown, files_of, names_crates, shows};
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
    /// Where its files are, if it is not a package but one program of it, or the package less its other programs.
    pub part: Part,
}

/// What of a package a member is.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub enum Part {
    /// All of it, as its rack.toml has it.
    #[default]
    Whole,
    /// A package with programs in `src/bin`, without those: its `src/main.rt`, if it has one, its build script and its generated files. The manifest
    /// has the cans that its own program names, and `whole` is the one that its rack.toml has, which its MODULE.bazel and its build script go by.
    Rest { main: bool, whole: Box<Manifest> },
    /// The program of `src/bin/` whose root is this file, from the package's folder, in the package of this name.
    Bin { package: String, root: String },
}

/// Files of a member: a file or a folder from the workspace's top, where it lies in the crate that is built, and what in that folder is not the
/// crate's.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Source {
    pub from: String,
    pub to: String,
    pub without: Vec<String>,
}

impl Member {
    /// A package.
    pub fn new(folder: String, manifest: Manifest, text: Vec<u8>) -> Member {
        Member { folder, manifest, text, part: Part::Whole }
    }

    /// Whether it is a crate that is built, and not only what its programs in `src/bin` share.
    pub fn is_built(&self) -> bool {
        !matches!(self.part, Part::Rest { main: false, .. })
    }

    /// The name of its package, whose build script is its own.
    pub fn package(&self) -> &str {
        if let Part::Bin { package, .. } = &self.part { package } else { &self.manifest.name }
    }

    /// The name by which a program is asked for, started and installed: that of a program of `src/bin` is its file's or folder's, whose hyphens are
    /// underscores in the name of the crate, as with Cargo.
    pub fn program(&self) -> &str {
        if let Part::Bin { root, .. } = &self.part { named_by(root) } else { &self.manifest.name }
    }

    /// Whether it is a program of `src/bin`, which has no rack.toml and no generated files of its own.
    pub fn is_bin(&self) -> bool {
        matches!(self.part, Part::Bin { .. })
    }

    /// What its module asks for: the cans and members of each table that a build of it reads.
    pub fn asks(&self) -> BTreeMap<String, String> {
        self.whole().asks(ReadFrom::Folder)
    }

    /// What its rack.toml says, of a package with several programs too.
    pub fn whole(&self) -> &Manifest {
        if let Part::Rest { whole, .. } = &self.part { whole } else { &self.manifest }
    }

    /// The files that a build of it reads, but for its manifest, its generated files and its build script. Some may not be there.
    pub fn sources(&self) -> Vec<Source> {
        let of = |name: &str| Source { from: member_path(&self.folder, name), to: name.into(), without: vec![] };
        match &self.part {
            Part::Whole => SOURCE_FOLDERS.map(of).into(),
            Part::Rest { .. } => SOURCE_FOLDERS.map(|name| Source { without: if name == "src" { vec!["bin".into()] } else { vec![] }, ..of(name) }).into(),
            Part::Bin { root, .. } => {
                let Some(folder) = self.folder_of_its_own() else {
                    let file = root.rsplit('.').next().unwrap_or_default();
                    return vec![Source { from: member_path(&self.folder, root), to: format!("src/main.{file}"), without: vec![] }];
                };
                let own = PROOF_FOLDERS.map(|name| Source { from: format!("{folder}/{name}"), to: name.into(), without: vec![] });
                [Source { from: folder, to: "src".into(), without: PROOF_FOLDERS.map(String::from).into() }].into_iter().chain(own).collect()
            }
        }
    }

    /// The folder of a program of `src/bin` that has one, from the top.
    fn folder_of_its_own(&self) -> Option<String> {
        let Part::Bin { root, .. } = &self.part else { return None };
        let (folder, _) = root.rsplit_once('/')?;
        (folder != BINS).then(|| member_path(&self.folder, folder))
    }

    /// Where a file of the crate that is built is in the workspace, as its author knows it.
    pub fn authors_path(&self, file: &str) -> String {
        if self.is_bin() {
            for s in self.sources() {
                if let Some(rest) = file.strip_prefix(&s.to).filter(|rest| rest.is_empty() || rest.starts_with('/')) {
                    return format!("{}{rest}", s.from);
                }
            }
        }
        member_path(&self.folder, file)
    }

    /// The place of its root in the crate that is built. `top` is the workspace's folder.
    pub fn root<'a>(&self, top: impl Into<Files<'a>>) -> String {
        let top = top.into();
        let base = if self.manifest.kind == "bin" { "src/main" } else { "src/lib" };
        let is_rs = match &self.part {
            Part::Bin { root, .. } => root.ends_with(".rs"),
            _ => !top.has(&member_path(&self.folder, &format!("{base}.rt"))) && top.has(&member_path(&self.folder, &format!("{base}.rs"))),
        };
        format!("{base}.{}", if is_rs { "rs" } else { "rt" })
    }

    /// The folder in which its author looks for it: that of a program of `src/bin`, if it has one, or its package's.
    pub fn own_folder(&self) -> String {
        self.folder_of_its_own().unwrap_or_else(|| self.folder.clone())
    }

    /// What its files show. `top` is the workspace.
    pub fn shows<'a>(&self, top: impl Into<Files<'a>>) -> Result<Shown> {
        let top = top.into();
        let build = top.build_file(&self.folder)?;
        let given = if self.is_bin() { Given::of_program(&build, &self.manifest.name) } else { Given::on_record(&build) };
        Ok(Shown { script: top.has_script(&self.folder)?, given, ..shows(top, &self.sources())? })
    }

    /// The files that a build of it reads, by the places that they have in its crate. `top` is the workspace.
    pub fn files<'a>(&self, top: impl Into<Files<'a>>) -> Result<BTreeMap<String, Vec<u8>>> {
        files_of(top.into(), &self.sources())
    }

    /// The BUILD.bazel of its package, where it shows this and is linked with that: it has the crate of `src/main.rt`, if there is one, and on record what
    /// each of the package's `programs` in `src/bin` is given ([`Workspace::programs_given`]).
    pub fn build_file(&self, shown: Shown, linked: &Linked, programs: &[(String, Given)]) -> Result<Vec<u8>> {
        let build = if self.is_built() { generate_build_over(&self.manifest, shown, linked)? } else { generate_build_of_script(self.whole(), shown, false)? };
        Ok(with_programs(build, programs))
    }

    /// Whether its sources show a test.
    pub fn shows_tests<'a>(&self, top: impl Into<Files<'a>>) -> Result<bool> {
        crate::source::show_tests(top.into(), &self.sources())
    }

    /// Has its manifest name only the cans and members that its own files name, of those that its package's does. What it does not name it is
    /// neither built with nor proved with.
    fn names_its_own(&mut self, top: Files) -> Result<()> {
        let all: Vec<String> = self.manifest.dependencies.keys().chain(self.manifest.test_dependencies.keys()).cloned().collect();
        let named = names_crates(top, &self.sources(), &all)?;
        self.manifest.dependencies.retain(|name, _| named.contains(name));
        self.manifest.test_dependencies.retain(|name, _| named.contains(name));
        Ok(())
    }
}

/// The members of a workspace, sorted by folder, and the order that has each after those it
/// depends on.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Workspace {
    pub listed: bool,
    /// The packages; of an unrolled workspace, each of their programs too ([`Workspace::unrolled`]).
    pub members: Vec<Member>,
    /// The members' names, dependencies first.
    pub order: Vec<String>,
    /// What the compiler was just asked that each crate is given, by its name. It stands in for what their BUILD.bazel files have on record.
    pub asked: BTreeMap<String, Given>,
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
    members.push(Member::new(folder.into(), m.clone(), vec![]));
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
        members.push(Member::new(folder, manifest, text));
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
        members.sort_by(|a, b| a.folder.cmp(&b.folder));
        Ok(Workspace { listed, members, order, asked: BTreeMap::new() })
    }

    /// A project in no workspace, as the one member of its own.
    pub fn alone(manifest: Manifest, text: Vec<u8>) -> Result<Workspace> {
        Workspace::new(false, vec![Member::new(".".into(), manifest, text)])
    }

    /// The workspace as a build has it: each program of a package's `src/bin` is a member beside the package, after what it depends on. `top` is the
    /// workspace's folder. A package without any is as it was.
    pub fn unrolled<'a>(&self, top: impl Into<Files<'a>>) -> Result<Workspace> {
        let top = top.into();
        let mut members = Vec::new();
        let mut order = Vec::new();
        for name in &self.order {
            let m = self.by_name(name).expect("the order holds the members' names");
            let has = |name: &str| top.has(&member_path(&m.folder, name));
            let bins = if m.manifest.kind == "bin" { read_bins(top, &m.folder)? } else { vec![] };
            let main = ["src/main.rt", "src/main.rs"].iter().any(|root| has(root));
            if bins.is_empty() {
                members.push(m.clone());
                order.push(name.clone());
                continue;
            }
            let file = |name: &str| member_path(&m.folder, name);
            let named = self.members.iter().chain(&members).flat_map(|o| [o].into_iter().filter(|o| o.manifest.name != *name)).flat_map(|o| o.manifest.asks(ReadFrom::Folder).into_keys().chain([o.manifest.name.clone()]));
            let others: Vec<String> = named.chain(m.manifest.asks(ReadFrom::Folder).into_keys()).collect();
            let others: Vec<&str> = others.iter().map(String::as_str).collect();
            decide_bins(name, main, PROOF_FOLDERS.iter().any(|folder| has(folder)), &bins, &others).map_err(|why| refused(why, name, &file, &bins))?;
            let mut rest = Member { part: Part::Rest { main, whole: Box::new(m.manifest.clone()) }, ..m.clone() };
            rest.names_its_own(top)?;
            members.push(rest);
            order.push(name.clone());
            for b in &bins {
                let root = &b.roots[0];
                let mut manifest = m.manifest.clone();
                (manifest.name, manifest.links) = (b.name.clone(), None);
                manifest.build_dependencies.clear();
                manifest.check().map_err(|e| Error::wrap(Code::InvalidManifest, e, format!("{} cannot be a program of this name", file(root))).with("file", file(root)))?;
                let mut bin = Member { folder: m.folder.clone(), manifest, text: vec![], part: Part::Bin { package: name.clone(), root: root.clone() } };
                bin.names_its_own(top)?;
                bin.text = bin.manifest.text().into_bytes();
                order.push(b.name.clone());
                members.push(bin);
            }
        }
        members.sort_by(|a, b| (&a.folder, a.is_bin(), &a.manifest.name).cmp(&(&b.folder, b.is_bin(), &b.manifest.name)));
        Ok(Workspace { listed: self.listed, members, order, asked: self.asked.clone() })
    }

    /// The BUILD.bazel that rack writes for the package of this manifest, alone, with these files. `below` adds the foreign code of the crates below it.
    /// `asked` is what its crates are given, where the files do not have that on record.
    pub fn build_of_package<'a>(manifest: &Manifest, files: impl Into<Files<'a>>, asked: &BTreeMap<String, Given>, below: impl FnOnce(&mut Linked)) -> Result<Vec<u8>> {
        let files = files.into();
        let w = Workspace { asked: asked.clone(), ..Workspace::alone(manifest.clone(), vec![])? }.unrolled(files)?;
        let m = w.by_name(&manifest.name).expect("an unrolled workspace has its packages");
        let code = w.code(files, &CanCode::new())?;
        let shown = code[&manifest.name].0;
        let mut linked = Linked::alone(&manifest.name, shown);
        below(&mut linked);
        m.build_file(shown, &linked, &w.programs_given(&manifest.name, &code))
    }

    /// Whether a build has the members as modules below a root of rack's own: those of a listed workspace, and the programs of a package that has
    /// several. A project of one crate is the root itself.
    pub fn is_apart(&self) -> bool {
        self.listed || self.members.len() > 1
    }

    /// Whether the package of this manifest, alone, with these files, has a library on record that not every crate is given.
    pub fn package_has_libraries<'a>(manifest: &Manifest, files: impl Into<Files<'a>>) -> Result<bool> {
        let files = files.into();
        let code = Workspace::alone(manifest.clone(), vec![])?.unrolled(files)?.code(files, &CanCode::new())?;
        Ok(code.values().any(|(shown, _)| {
            let of_script = if shown.script { shown.given.script.without(Given::every_scripts()) } else { Default::default() };
            !shown.given.own.and(shown.given.tests).and(of_script).is_empty()
        }))
    }

    /// What each program of `src/bin` in the package `name` is given, by its crate's name. The workspace is unrolled, and `code` says what its members show.
    pub fn programs_given(&self, name: &str, code: &CrateCode) -> Vec<(String, Given)> {
        let mut given: Vec<_> = self.members.iter().filter(|m| m.is_bin() && m.package() == name).map(|m| (m.manifest.name.clone(), code[&m.manifest.name].0.given)).collect();
        given.sort_by(|a, b| a.0.cmp(&b.0));
        given
    }

    /// The programs of the package `name`, or the library that it is, which a build of the package makes. The workspace is unrolled.
    pub fn crates_of(&self, name: &str) -> Vec<String> {
        self.order.iter().filter(|n| self.by_name(n).is_some_and(|m| m.package() == name && m.is_built())).cloned().collect()
    }

    /// These crates with all that the build scripts of their packages rest on: the packages themselves, and the members that those name.
    pub fn with_packages(&self, names: &[String]) -> Vec<String> {
        let packages = names.iter().filter_map(|n| self.by_name(n)?.package().to_string().into()).filter_map(|p: String| self.by_name(&p));
        let more = packages.flat_map(|p| [p.manifest.name.clone()].into_iter().chain(p.asks().into_keys().filter(|n| self.by_name(n).is_some())));
        let all: std::collections::BTreeSet<String> = names.iter().cloned().chain(more).collect();
        all.into_iter().collect()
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
        self.members.iter().find(|m| m.folder == folder && !m.is_bin())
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
        Linked { program: reach(ReadFrom::Registry), tests: reach(ReadFrom::Folder) }.with_tests_of(shown[name])
    }

    /// What the files of each member show, by its name, and the foreign code that it is linked with. `top` is the workspace's folder, and `cans` what
    /// is known of the cans.
    pub fn code<'a>(&self, top: impl Into<Files<'a>>, cans: &CanCode) -> Result<CrateCode> {
        let top = top.into();
        let mut shown: BTreeMap<String, Shown> = self.members.iter().map(|m| Ok((m.manifest.name.clone(), m.shows(top)?))).collect::<Result<_>>()?;
        for (name, given) in &self.asked {
            shown.entry(name.clone()).and_modify(|s| s.given = *given);
        }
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
