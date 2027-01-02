//! A project's builds and tests in the sandbox (sections 8.2, 8.3 and S05): Bazel resolves, builds
//! and checks proofs; rack decides what Bazel may read, and refuses a graph that is not the one it
//! selects.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};

use rack_bazel::{Confine, LibraryProofs, Limits, Outcome, can_repo};
use rack_progress::Progress;
use rack_failure::{Code, Detail, Error, Failure, Place, Result};
use rack_project::{BUILD_FILE, CrateCode, Foreign, Linked, Shown, Staging, Ended, LOCK_FILE, MANIFEST_FILE, MODULE_FILE, RAN_OUT, RAN_SAID, SCRIPT_FILE, Member, NoVerdict, STATE_DIR, Workspace, member_path};
use rack_registry::{Release, RootMember, Roots};
use rack_schema::{LockedCan, ReadFrom, ToolchainManifest};
use rack_transport::Cancel;

use crate::archive::temp_dir;
use crate::reach::Reach;
use crate::proof_files;
use crate::without;

/// The digest of each file under `dir`, by path from the stage, but not of the registry, nor of the name of the tests to run.
fn digests(dir: &Path, rel: &str, out: &mut Vec<(String, String)>) -> Result<()> {
    let failed = |e| Error::wrap(Code::Io, e, format!("cannot read the staged {}", if rel.is_empty() { "project" } else { rel }));
    for e in fs::read_dir(dir).map_err(failed)? {
        let e = e.map_err(failed)?;
        let name = e.file_name().into_string().map_err(|name| Error::new(Code::Io, format!("{rel}/{} has a name that is not UTF-8", name.to_string_lossy())))?;
        let at = if rel.is_empty() { name } else { format!("{rel}/{name}") };
        if at == REGISTRY_REL || at == crate::named::FOLDER {
            continue;
        }
        if e.file_type().map_err(failed)?.is_dir() {
            digests(&e.path(), &at, out)?;
        } else {
            let sha256 = crate::kept::hash(&e.path()).map_err(failed)?;
            out.push((at, sha256));
        }
    }
    Ok(())
}

/// A project, or members of a workspace, to resolve, build or test in the sandbox: the workspace
/// with its folder, which of its members are asked for, the installed toolchain, the registry of can releases Bazel may read, and the folder that holds their
/// archives.
#[derive(Debug, Clone)]
pub struct Staged {
    /// The folder of the workspace, or of the project alone, on the host.
    pub top: PathBuf,
    /// Where the stage is made: rack's state folder.
    pub state: PathBuf,
    pub workspace: Workspace,
    /// The members to build or test, by name.
    pub targets: Vec<String>,
    /// The installed toolchain's folder, and its toolchain.json.
    pub toolchain_dir: PathBuf,
    pub toolchain: ToolchainManifest,
    /// The registry's releases. Resolution checks Bazel's graph against them; the caller has
    /// already applied its policy to them.
    pub releases: Vec<Release>,
    /// Holds sha256/DIGEST for each release's archive, bound read-only at /cas. It may be absent
    /// when no release has an archive to read, as for a resolution, which reads none.
    pub cas_dir: Option<PathBuf>,
    /// Bazel's sizing, and the sandbox's bounds.
    pub jobs: i32,
    pub memory_mb: i64,
    pub limits: Limits,
    /// Replace managed files (rack.toml, rack.lock, MODULE.bazel, BUILD.bazel), by path from the
    /// top, with
    /// new bytes not yet committed, as rack lock stages the files it is about to write.
    pub overrides: BTreeMap<String, Vec<u8>>,
    /// The graph the lock pins: a build or test fails with STALE_LOCK before Bazel builds
    /// anything if the resolution differs (section 8.3).
    pub expect: Option<Vec<LockedCan>>,
    /// Where a build reports how far it is.
    pub progress: Progress,
    /// The kept proof results that a build may take: none, unless the caller asked for them.
    pub results: Option<rack_bazel::KeptResults>,
    /// The toolchain's own compiled code, which registry checks share.
    pub shared: Option<rack_bazel::Shared>,
    /// The name of the tests that a test runs, or none for all: [`crate::named`]. Whatever it is, the same is built
    /// and proved.
    pub only: Option<String>,
    /// The cans whose proofs are left out, by name: only a run that is told the graph may have any ([`Staged::expect`]).
    pub without: BTreeSet<String>,
    /// The tests of the project's own crate are no part of the run, neither built nor proved: of a program that is installed
    /// from its can.
    pub without_tests: bool,
    /// The tests of the members below those asked for are no part of the run either, neither built nor proved, nor is what only
    /// they need: nothing above a library rests on its tests. The toolchain has to be able to leave them out.
    pub without_tests_below: bool,
    /// The members asked for are themselves below others, for which their proofs are made: without their tests, as
    /// [`Staged::without_tests_below`] leaves out those below them.
    pub proofs_alone: bool,
    /// Each library asked for that has foreign code in it or below it, and no test whose harness is linked, is linked with a program of rack's own,
    /// which is not run: [`crate::linked`].
    pub links: bool,
    /// Every step's proof files are exported, with the crates of each member asked for: [`crate::proof_files`]. The toolchain's
    /// logic and library are proved in the run too.
    pub proof_files: Option<LibraryProofs>,
    /// The run compiles the toolchain's library itself, and takes none of its interfaces from the toolchain.
    pub compiles_library: bool,
    /// The members whose build scripts ran, by name, with what those left. A build takes that in place of the script; of a member that
    /// is not among them, only the script itself can be built.
    pub scripts: crate::scripts::Ran,
    /// What the files of each member show, and the foreign code that it is linked with. A crate that is not among them is taken to be linked
    /// with its own alone.
    pub code: CrateCode,
    /// What was read of the cans, by name. One whose build script ran stands in `scripts` as a member does.
    pub cans: crate::archive::Cans,
    /// The programs asked for are built for a trace ([`crate::trace`]): with no proof, and with these files in place of the project's, by path from
    /// the top.
    pub traced: Option<BTreeMap<String, Vec<u8>>>,
    /// Whose the crate asked for is: rack says of a can that it is broken, and of the user's own what to do.
    pub whose: crate::explain::Whose,
}

/// The registry's place in the project's state folder, and inside the sandbox.
const REGISTRY_REL: &str = ".rack/registry";

fn registry_in() -> String {
    format!("{}/{REGISTRY_REL}", rack_bazel::WORKSPACE_PATH)
}

/// Holds a workspace's members in the stage, each by its name: in rack's own folder, where no
/// project has a source file, so that a path there is never an author's.
const MEMBERS: &str = ".rack/members";

/// Holds the unpacked cans in the stage, each by its name.
const CANS: &str = ".rack/cans";

/// The project files a build reads.
const MANAGED_FILES: [&str; 4] = [MANIFEST_FILE, LOCK_FILE, MODULE_FILE, BUILD_FILE];

/// Copies a regular file, mode 0644; a missing optional file is skipped.
pub(crate) fn copy_regular(from: &Path, to: &Path, required: bool) -> Result<()> {
    let meta = match fs::symlink_metadata(from) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound && !required => return Ok(()),
        Err(e) => return Err(Error::wrap(Code::Io, e, format!("cannot read {}", from.display()))),
        Ok(m) => m,
    };
    if !meta.file_type().is_file() {
        return Err(Error::new(Code::Io, format!("{} is not a regular file", from.display())));
    }
    let data = fs::read(from).map_err(|e| Error::wrap(Code::Io, e, format!("cannot read {}", from.display())))?;
    let parent = to.parent().unwrap_or(Path::new("."));
    fs::create_dir_all(parent).map_err(|e| Error::wrap(Code::Io, e, format!("cannot stage {}", from.display())))?;
    use std::io::Write;
    use std::os::unix::fs::OpenOptionsExt;
    let mut dst = fs::OpenOptions::new().write(true).create_new(true).mode(0o644).open(to).map_err(|e| Error::wrap(Code::Io, e, format!("cannot stage {}", from.display())))?;
    dst.write_all(&data).map_err(|e| Error::wrap(Code::Io, e, format!("cannot stage {}", from.display())))
}

/// What a resolution starts from: the project's own dependencies, or every member of the workspace.
pub(crate) fn roots(workspace: &Workspace) -> Roots {
    if !workspace.is_apart() {
        return Roots::project(&workspace.members[0].manifest.name, workspace.members[0].asks());
    }
    let member = |m: &Member| {
        let (file, version, dependencies) = (member_path(&m.folder, MANIFEST_FILE), m.manifest.version.clone(), m.asks());
        (m.manifest.name.clone(), RootMember { file, version, dependencies })
    };
    Roots::Members(workspace.members.iter().map(member).collect())
}

/// The name of the first file that a build of this leaves: the program, or the library's interface.
pub(crate) fn first_artifact(m: &Member) -> String {
    if m.manifest.kind == "bin" { m.program().into() } else { format!("{}{}", m.manifest.name, LIBRARY_OUTPUTS[0]) }
}

/// What a file in a crate's staged folder is called to the user, if the crate's build script left it.
fn left_by_script(at: &str) -> Option<String> {
    if at == RAN_SAID {
        return Some(format!("{SCRIPT_FILE}'s output"));
    }
    at.strip_prefix(RAN_OUT)?.strip_prefix('/').map(|file| format!("{SCRIPT_FILE}'s OUT_DIR/{file}"))
}

impl Staged {
    pub(crate) fn roots(&self) -> Roots {
        roots(&self.workspace)
    }

    pub(crate) fn member(&self, name: &str) -> &Member {
        self.workspace.by_name(name).expect("a staged target is a member")
    }

    /// A target of a member, as Bazel is asked for it: the project alone is the root module, and a
    /// workspace's members are modules below rack's own.
    pub(crate) fn label(&self, name: &str, target: &str) -> String {
        if self.workspace.is_apart() { rack_project::member_target(name, target) } else { rack_project::root_target(target) }
    }

    /// Where Bazel puts what it builds of a member, under /scratch.
    pub(crate) fn built(&self, name: &str) -> String {
        if self.workspace.is_apart() { format!("workspace/bazel-bin/external/{}", can_repo(name)) } else { "workspace/bazel-bin".into() }
    }

    /// A member's folder in the stage: each has one of its own, whatever its folder on the host.
    pub(crate) fn staged_folder(&self, name: &str) -> String {
        if self.workspace.is_apart() { format!("{MEMBERS}/{name}") } else { ".".into() }
    }

    /// Copies the managed files into a new folder under the state folder, with the registry at
    /// .rack/registry, and returns it: a project's at its root; or, of a workspace, rack's root
    /// module, every member's manifest and generated files, from which Bazel resolves the graph
    /// that the lock pins, and the sources of the members asked for and of those below them. Only
    /// regular files and folders are copied: a link is refused. The registry names the archives as
    /// the sandbox with this root has them.
    pub fn stage(&self, root: &str) -> Result<PathBuf> {
        let state = &self.state;
        fs::create_dir_all(state).map_err(|e| Error::wrap(Code::Io, e, format!("cannot make {}", state.display())))?;
        let dir = temp_dir(state, "stage-").map_err(|e| Error::wrap(Code::Io, e, "cannot stage the project"))?;
        match self.stage_into(&dir, root) {
            Ok(()) => Ok(dir),
            Err(e) => {
                let _ = rack_project::remove_tree(&dir);
                Err(e)
            }
        }
    }

    fn stage_into(&self, dir: &Path, root: &str) -> Result<()> {
        if self.workspace.is_apart() {
            let module = rack_project::generate_root_module(&self.workspace, &self.toolchain, &|m| self.staged_folder(&m.manifest.name));
            for (name, data) in [(MODULE_FILE, module), (BUILD_FILE, vec![])] {
                fs::write(dir.join(name), data).map_err(|e| Error::wrap(Code::Io, e, "cannot stage the workspace"))?;
            }
        }
        let with_sources: Vec<&str> = self.made_of(&if self.is_for_scripts(&self.targets) { self.workspace.with_packages(&self.targets) } else { self.targets.clone() }).iter().map(|m| m.manifest.name.as_str()).collect();
        for m in &self.workspace.members {
            let to = dir.join(self.staged_folder(&m.manifest.name));
            fs::create_dir_all(&to).map_err(|e| Error::wrap(Code::Io, e, format!("cannot stage {}", m.folder)))?;
            for name in MANAGED_FILES {
                if name == LOCK_FILE && self.workspace.is_apart() {
                    continue;
                }
                let from = member_path(&m.folder, name);
                if m.is_bin() && name != BUILD_FILE {
                    let data = if name == MANIFEST_FILE { m.text.clone() } else { rack_project::generate_module(&m.manifest, &self.toolchain)? };
                    fs::write(to.join(name), data).map_err(|e| Error::wrap(Code::Io, e, format!("cannot stage {}", m.own_folder())))?;
                    continue;
                }
                if name == BUILD_FILE && self.written_anew(m)? {
                    let build = if m.is_built() { rack_project::generate_build_staged(&m.manifest, &self.staging(m)?)? } else { rack_project::generate_build_of_script(&m.manifest, self.code_of(m)?.0, self.script_of(m).is_some())? };
                    fs::write(to.join(name), build).map_err(|e| Error::wrap(Code::Io, e, format!("cannot stage {from}")))?;
                    continue;
                }
                match self.overrides.get(&from) {
                    Some(data) => fs::write(to.join(name), data).map_err(|e| Error::wrap(Code::Io, e, format!("cannot stage {from}")))?,
                    None => copy_regular(&self.top.join(&from), &to.join(name), name != LOCK_FILE)?,
                }
            }
            if with_sources.contains(&m.manifest.name.as_str()) {
                self.copy_sources(m, &to)?;
                match self.script_of(m) {
                    Some(script) => script.lay(&to, &m.manifest.name, self.code_of(m)?.0.calls_foreign())?,
                    None if m.is_bin() => {}
                    None => copy_regular(&self.top.join(&m.folder).join(SCRIPT_FILE), &to.join(SCRIPT_FILE), false)?,
                }
            }
        }
        fs::create_dir_all(dir.join(STATE_DIR)).map_err(|e| Error::wrap(Code::Io, e, "cannot stage the registry"))?;
        if let Some(only) = &self.only {
            crate::named::stage(dir, Some(only))?;
        } else if self.watches_tests() {
            crate::named::stage(dir, None)?;
        }
        if self.leaves_out() {
            let package = dir.join(without::PACKAGE);
            fs::create_dir_all(&package).map_err(|e| Error::wrap(Code::Io, e, "cannot stage the project's proofs"))?;
            let targets: Vec<_> = self.targets.iter().map(|n| (n.clone(), self.crates_to_prove(n))).collect();
            for (name, text) in without::package(&targets) {
                fs::write(package.join(name), text).map_err(|e| Error::wrap(Code::Io, e, "cannot stage the project's proofs"))?;
            }
        }
        if self.proof_files.is_some() {
            let package = dir.join(proof_files::PACKAGE);
            fs::create_dir_all(&package).map_err(|e| Error::wrap(Code::Io, e, "cannot stage the list of the crates"))?;
            let crates: Vec<_> = self.targets.iter().map(|n| (n.clone(), self.label(n, n))).collect();
            for (name, text) in proof_files::package(&crates) {
                fs::write(package.join(name), text).map_err(|e| Error::wrap(Code::Io, e, "cannot stage the list of the crates"))?;
            }
        }
        let linked: Vec<_> = self.linked_alone(dir)?.into_iter().map(|n| (n.clone(), self.label(n, n))).collect();
        if !linked.is_empty() {
            let package = dir.join(crate::linked::PACKAGE);
            fs::create_dir_all(&package).map_err(|e| Error::wrap(Code::Io, e, "cannot stage the program that is linked"))?;
            for (name, text) in crate::linked::package(&linked) {
                fs::write(package.join(name), text).map_err(|e| Error::wrap(Code::Io, e, "cannot stage the program that is linked"))?;
            }
        }
        let mut unpacked = BTreeMap::new();
        for (name, script) in self.scripts.iter().filter(|(name, _)| self.workspace.by_name(name).is_none()) {
            let r = self.release(name)?;
            let at = format!("{CANS}/{}", r.name);
            let to = dir.join(&at);
            self.unpack(r, &to)?;
            let can = self.can(&r.name)?;
            let mut linked = Linked::alone(&r.name, can.shown);
            linked.extend_beyond(&|name| name == r.name, &can.named);
            let staging = Staging { shown: can.shown, linked, script_ran: true, tests_left_out: false, no_verdict: None, loads_foreign_code: self.on_macos() };
            fs::write(to.join(BUILD_FILE), rack_project::generate_build_staged(&can.manifest, &staging)?).map_err(|e| Error::wrap(Code::Io, e, format!("cannot stage {}", r.name)))?;
            script.lay(&to, &r.name, can.shown.calls_foreign())?;
            unpacked.insert(rack_registry::key(&r.name, &r.version), format!("{root}{}/{at}", rack_bazel::WORKSPACE_PATH));
        }
        rack_registry::materialize(&dir.join(REGISTRY_REL), &self.releases, &self.toolchain, &rack_registry::Sources { cas_dir: &format!("{root}{}", rack_bazel::CAS_PATH), unpacked })
    }

    pub(crate) fn can(&self, name: &str) -> Result<&crate::archive::CanFacts> {
        self.cans.get(name).ok_or_else(|| Error::new(Code::Internal, format!("nothing was read of the can {name}")))
    }

    /// The release of a can that the graph has. The registry may have others of it, among which Bazel chooses.
    pub(crate) fn release(&self, name: &str) -> Result<&rack_schema::CanRecord> {
        let version = self.expect.iter().flatten().find(|c| c.name == name).map(|c| &c.version);
        let found = self.releases.iter().map(|r| &r.record).find(|r| r.name == name && Some(&r.version) == version);
        found.ok_or_else(|| Error::new(Code::Internal, format!("the locked graph has no release of {name} that is at hand")))
    }

    /// Unpacks a can into the new folder `to`. Its archive was checked against its record when it was fetched.
    pub(crate) fn unpack(&self, r: &rack_schema::CanRecord, to: &Path) -> Result<()> {
        let key = rack_registry::key(&r.name, &r.version);
        let cas = self.cas_dir.as_ref().ok_or_else(|| Error::new(Code::Internal, format!("a build that unpacks {key} needs the folder of the archives")))?;
        let archive = fs::File::open(cas.join("sha256").join(&r.archive.sha256)).map_err(|e| Error::wrap(Code::Io, e, format!("cannot open the archive of {key}")))?;
        fs::create_dir_all(to.parent().expect("a can lies in a folder")).map_err(|e| Error::wrap(Code::Io, e, format!("cannot unpack {key}")))?;
        rack_transport::extract(archive, to, rack_transport::CAN_LIMITS, &rack_publish::archive_root(&r.name, &r.version)).map(drop).map_err(|e| Error::wrap(e.code, e, format!("can {key} does not unpack safely")))
    }

    /// What the build script of this member's package left, if rack ran it. The programs of a package share it.
    pub(crate) fn script_of(&self, m: &Member) -> Option<&crate::script::Script> {
        self.scripts.get(m.package())
    }

    /// Whether a build script of the packages of these crates is still to be compiled in this stage, by what its package names.
    fn is_for_scripts(&self, names: &[String]) -> bool {
        names.iter().filter_map(|n| self.workspace.by_name(n)).any(|m| m.is_bin() && self.script_of(m).is_none() && self.top.join(&m.folder).join(SCRIPT_FILE).exists())
    }

    /// Whether what the build script of this crate's package left is at hand.
    pub(crate) fn has_script_of(&self, name: &str) -> bool {
        self.workspace.by_name(name).is_some_and(|m| self.script_of(m).is_some())
    }

    /// Copies a member's sources, those it has, into `to`, where each has its place in a crate.
    pub(crate) fn copy_sources(&self, m: &Member, to: &Path) -> Result<()> {
        for source in m.sources() {
            let from = self.top.join(&source.from);
            match fs::symlink_metadata(&from) {
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
                _ => self.copy_tree(&from, &to.join(&source.to), &source.from, &source.without)?,
            }
        }
        Ok(())
    }

    /// Copies a file or a folder; `shown` is its path from the top, and `without` is what in it is not copied.
    fn copy_tree(&self, from: &Path, to: &Path, shown: &str, without: &[String]) -> Result<()> {
        let meta = fs::symlink_metadata(from).map_err(|e| Error::wrap(Code::Io, e, format!("cannot read {}", from.display())))?;
        if meta.is_dir() {
            fs::create_dir_all(to).map_err(|e| Error::wrap(Code::Io, e, format!("cannot stage {shown}")))?;
            let mut entries: Vec<_> = fs::read_dir(from)
                .and_then(|d| d.collect::<std::io::Result<Vec<_>>>())
                .map_err(|e| Error::wrap(Code::Io, e, format!("cannot read {}", from.display())))?;
            entries.sort_by_key(|e| e.file_name());
            for e in entries.iter().filter(|e| !without.iter().any(|name| e.file_name() == name.as_str())) {
                self.copy_tree(&e.path(), &to.join(e.file_name()), &format!("{shown}/{}", e.file_name().to_string_lossy()), &[])?;
            }
            return Ok(());
        }
        if meta.file_type().is_file() {
            if let Some(data) = self.traced.as_ref().and_then(|files| files.get(shown)) {
                // A program of src/bin that is one file comes with no folder.
                return fs::create_dir_all(to.parent().expect("a file is staged in a folder")).and_then(|()| fs::write(to, data)).map_err(|e| Error::wrap(Code::Io, e, format!("cannot stage {shown}")));
            }
            return copy_regular(from, to, true);
        }
        Err(Error::new(Code::Io, format!("{shown} is not a regular file or folder: a project's sources are its own files")).with("file", shown))
    }

    /// These members with all that a run for them builds: what their tests use too, unless those are no part of it.
    fn made_of(&self, names: &[String]) -> Vec<&Member> {
        if self.proofs_alone { self.workspace.closure_without_tests(names) } else { self.workspace.closure(names) }
    }

    /// The cans that a member or its tests use, those that members below it use themselves, and those below them. Those that build
    /// scripts alone use are not among them, since no proof is asked of a script.
    fn cans_below(&self, name: &str) -> BTreeSet<&str> {
        let graph = self.expect.as_deref().unwrap_or_default();
        let members = self.made_of(std::slice::from_ref(&name.to_string()));
        let of = |m: &&'_ Member| if m.manifest.name == name && !self.proofs_alone { ReadFrom::Folder } else { ReadFrom::Registry };
        members.iter().flat_map(|m| without::reached_from(m.manifest.is_made_of(of(m)), graph)).collect()
    }

    /// Those of them that the member is made of itself: a can that the tests alone use is not among them.
    fn cans_within(&self, name: &str) -> BTreeSet<&str> {
        let graph = self.expect.as_deref().unwrap_or_default();
        let members = self.workspace.closure_without_tests(std::slice::from_ref(&name.to_string()));
        without::reached_from(members.iter().flat_map(|m| m.manifest.dependencies.keys()), graph)
    }

    /// The cans that the members asked for are made of themselves, and those below them.
    pub(crate) fn cans_made_of(&self) -> BTreeSet<String> {
        self.targets.iter().flat_map(|n| self.cans_within(n)).map(String::from).collect()
    }

    /// The cans that the members asked for or their tests use, and those below them.
    pub(crate) fn cans_used(&self) -> BTreeSet<String> {
        self.targets.iter().flat_map(|n| self.cans_below(n)).map(String::from).collect()
    }

    /// Whether the members asked for are made of this can themselves, and not their tests alone.
    pub(crate) fn within_targets(&self, can: &str) -> bool {
        self.targets.iter().any(|n| self.cans_within(n).contains(can))
    }

    /// Whether the proofs of a library that this member is made of are left out, or its own as for a trace, so that it gets no verdict.
    pub(crate) fn lacks_proofs(&self, name: &str) -> bool {
        self.is_traced(name) || self.lacks_any(name, &self.without)
    }

    /// Whether this member is made of any of these cans, whose proofs a build left out.
    pub(crate) fn lacks_any(&self, name: &str, without: &BTreeSet<String>) -> bool {
        !without.is_empty() && self.cans_within(name).into_iter().any(|can| without.contains(can))
    }

    /// Whether the proofs of a library that this member or its tests use are left out, so that the harness of its tests gets no
    /// verdict. It holds wherever [`Staged::lacks_proofs`] does.
    fn tests_lack_proofs(&self, name: &str) -> bool {
        self.is_traced(name) || !self.without_below(name).is_empty()
    }

    fn is_traced(&self, name: &str) -> bool {
        self.traced.is_some() && self.targets.iter().any(|n| n == name)
    }

    /// The cans that this member or its tests reach and whose proofs are left out.
    pub(crate) fn without_below(&self, name: &str) -> BTreeSet<String> {
        if self.without.is_empty() { BTreeSet::new() } else { self.cans_below(name).into_iter().filter(|can| self.without.contains(*can)).map(String::from).collect() }
    }

    /// Whether a build proves this member as a whole, if it is a program.
    pub(crate) fn verdict(&self, name: &str) -> Option<bool> {
        (self.member(name).manifest.kind == "bin").then(|| !self.lacks_proofs(name) && !self.no_verdict_over_foreign(name))
    }

    /// The cans that must build with no proof: those below a member or a harness that gets no verdict, proved or not, since
    /// Rattle compiles the whole of such a program unproved.
    pub(crate) fn cans_built_unproved(&self) -> BTreeSet<String> {
        self.targets.iter().filter(|n| self.tests_lack_proofs(n)).flat_map(|n| self.cans_below(n)).map(String::from).collect()
    }

    /// What this member's files show, and the foreign code that it is linked with.
    fn code_of(&self, m: &Member) -> Result<(Shown, Linked)> {
        if let Some(code) = self.code.get(&m.manifest.name) {
            return Ok(code.clone());
        }
        let shown = m.shows(&self.top)?;
        Ok((shown, Linked::alone(&m.manifest.name, shown)))
    }

    /// The foreign code that the program of this member is linked with, or the library itself.
    fn foreign_code(&self, name: &str) -> Foreign {
        self.code.get(name).map(|(_, linked)| linked.program.clone()).unwrap_or_default()
    }

    fn on_macos(&self) -> bool {
        self.toolchain.target == rack_schema::MACOS_ARM64
    }

    /// Whether Rattle can give this program no verdict, for its foreign code.
    pub(crate) fn no_verdict_over_foreign(&self, name: &str) -> bool {
        let foreign = self.foreign_code(name);
        self.member(name).manifest.kind == "bin" && !foreign.crates.is_empty() && (foreign.called || self.on_macos())
    }

    /// Whether rack stages another BUILD.bazel for this member than its own.
    fn written_anew(&self, m: &Member) -> Result<bool> {
        let name = &m.manifest.name;
        if m.is_bin() || !m.is_built() || self.leaves_tests_of(m) || self.tests_lack_proofs(name) || self.script_of(m).is_some() || self.workspace.asked.contains_key(name) {
            return Ok(true);
        }
        // A project has one file for all systems, and it is Linux's.
        Ok(self.on_macos() && !self.code_of(m)?.1.tests.crates.is_empty())
    }

    /// What stands for what rack generates for a program of `src/bin`, which has no such file of its own.
    pub(crate) fn generated_for(&self, m: &Member) -> Result<String> {
        let (shown, linked) = self.code_of(m)?;
        Ok(rack_project::sha256(&rack_project::generate_build_over(&m.manifest, shown, &linked)?))
    }

    /// The BUILD.bazel that says which libraries a member is given: that of its folder, or the one that rack makes of a program of `src/bin`.
    pub(crate) fn build_text(&self, m: &Member) -> Option<String> {
        if m.is_bin() {
            return String::from_utf8(rack_project::generate_build_staged(&m.manifest, &self.staging(m).ok()?).ok()?).ok();
        }
        let file = member_path(&m.folder, BUILD_FILE);
        match self.overrides.get(&file) {
            Some(data) => String::from_utf8(data.clone()).ok(),
            None => fs::read_to_string(self.top.join(file)).ok(),
        }
    }

    /// Whether the toolchain's library has this crate. One whose list of files cannot be read is taken to have it.
    pub(crate) fn toolchain_has(&self, name: &str) -> bool {
        let inventory = fs::read(self.toolchain_dir.join(rack_schema::TOOLCHAIN_INVENTORY_NAME));
        inventory.map_or(true, |i| rack_schema::names::ToolchainNames::read(&i, &self.toolchain.bazel).crates.contains(name))
    }

    /// How this member stands in the stage.
    fn staging(&self, m: &Member) -> Result<Staging> {
        let name = &m.manifest.name;
        let (shown, linked) = self.code_of(m)?;
        let left_out = self.leaves_tests_of(m);
        let no_verdict = (!left_out && self.tests_lack_proofs(name)).then(|| if self.lacks_proofs(name) { NoVerdict::Crate } else { NoVerdict::Tests });
        Ok(Staging { shown, linked, script_ran: self.script_of(m).is_some(), tests_left_out: left_out, no_verdict, loads_foreign_code: self.on_macos() })
    }

    /// Refuses a run that links by the computer's C compiler where there is none: a build script's program, or one with foreign code.
    pub(crate) fn check_c_compiler(&self, find: impl Fn(&str) -> bool) -> Result<()> {
        let needs = |m: &Member| self.script_of(m).is_some() || self.top.join(&m.folder).join(SCRIPT_FILE).exists() || self.code.get(&m.manifest.name).is_some_and(|(_, linked)| !linked.tests.crates.is_empty());
        // macOS's compiler is looked for by the sandbox itself, which has none without it.
        let member = self.made_of(&self.targets).into_iter().find(|m| needs(m)).map(|m| m.manifest.name.as_str());
        let can = || self.cans.iter().find(|(_, can)| can.shown.script).map(|(name, _)| name.as_str());
        let Some(name) = member.or_else(can).filter(|_| !self.on_macos() && !find("gcc")) else { return Ok(()) };
        Err(Error::new(Code::UnsupportedHost, format!("{} is linked by the C compiler, and there is no gcc in {}, where a build finds it: install the gcc package", name, rack_bazel::PROGRAMS_PATH.replace(':', " or "))).with("program", "gcc").hint("`rack doctor` says all that a build needs of this computer"))
    }

    /// Refuses a program for macOS whose C code calls back into it: Rattle has no way there for that, and would say so late.
    fn check_callbacks(&self) -> Result<()> {
        let Some(name) = self.targets.iter().find(|n| self.on_macos() && self.code.get(*n).is_some_and(|(_, linked)| linked.program.called || linked.tests.called)) else { return Ok(()) };
        Err(Error::new(Code::BuildFailed, format!("{name} has a function that C can call, `extern \"C\" fn`, and on macOS Rattle cannot build that: C cannot call into a Rattle program there. This is a limit of Rattle on macOS and no mistake in your code; on Linux it builds")).with("program", name))
    }

    /// The members that the build script of this one is compiled with, dependencies first.
    fn script_members(&self, m: &Member) -> Vec<&Member> {
        let direct: Vec<String> = m.manifest.build_dependencies.keys().filter(|n| self.workspace.by_name(n).is_some()).cloned().collect();
        self.workspace.closure_without_tests(&direct)
    }

    /// The cans that the build script of this member or can is compiled with.
    fn script_cans(&self, name: &str) -> Result<BTreeSet<&str>> {
        let asked: Vec<String> = match self.workspace.by_name(name) {
            Some(m) => m.manifest.build_dependencies.keys().cloned().chain(self.script_members(m).iter().flat_map(|m| m.manifest.asks(ReadFrom::Registry).into_keys())).collect(),
            None => self.can(name)?.manifest.build_dependencies.keys().cloned().collect(),
        };
        Ok(without::reached_from(asked.iter(), self.expect.as_deref().unwrap_or_default()))
    }

    /// The names of all the crates that the build script of this member or can is compiled with.
    pub(crate) fn script_uses(&self, name: &str) -> Result<BTreeSet<String>> {
        let members = self.workspace.by_name(name).map(|m| self.script_members(m)).unwrap_or_default();
        Ok(members.iter().map(|m| m.manifest.name.clone()).chain(self.script_cans(name)?.into_iter().map(String::from)).collect())
    }

    /// What stands for all that the build script of this member or can is compiled from: its source, the members and cans that it uses,
    /// with what the scripts of those members left, and the toolchain, by its archive's digest.
    pub(crate) fn script_made_from(&self, name: &str, toolchain: &str) -> Result<String> {
        let digest = |folder: &str, file: &str| {
            let at = member_path(folder, file);
            crate::script::digest(&self.top.join(&at)).map(|(held, _)| held).ok_or_else(|| Error::new(Code::Io, format!("cannot read {at}")))
        };
        let graph = self.expect.as_deref().unwrap_or_default();
        let mut text = format!("{toolchain}\n{name}\n");
        let left = |name: &str| self.scripts.get(name).map_or(Ok(String::new()), |script| Ok::<_, Error>(format!("{name} left {}\n", script.left()?)));
        if let Some(m) = self.workspace.by_name(name) {
            text.push_str(&format!("{}\n", digest(&m.folder, SCRIPT_FILE)?));
            for used in self.script_members(m) {
                for file in [MANIFEST_FILE, BUILD_FILE].into_iter().chain(rack_project::SOURCE_FOLDERS).filter(|file| self.top.join(&used.folder).join(file).exists()) {
                    text.push_str(&format!("{}/{file} {}\n", used.manifest.name, digest(&used.folder, file)?));
                }
                text.push_str(&left(&used.manifest.name)?);
            }
        }
        let cans = self.script_cans(name)?;
        for can in graph.iter().filter(|c| c.name == name || cans.contains(c.name.as_str())) {
            text.push_str(&format!("{} {}\n", can.name, can.archive_sha256));
            if can.name != name {
                text.push_str(&left(&can.name)?);
            }
        }
        Ok(rack_project::sha256(text.as_bytes()))
    }

    /// Whether the program of this member loads its foreign code from a library beside it, as on macOS.
    fn loads_foreign_code(&self, name: &str) -> bool {
        self.on_macos() && self.member(name).manifest.kind == "bin" && !self.foreign_code(name).crates.is_empty()
    }

    /// The members asked for whose proofs take foreign contracts on trust, each with the file in which the compiler lists them: that of a program,
    /// or that of the harness of a library's tests, which `tested` have.
    fn assuming<'a>(&'a self, tested: &'a [&String]) -> impl Iterator<Item = (&'a String, String)> {
        self.targets.iter().filter(|n| !self.lacks_proofs(n)).filter_map(move |n| {
            let (_, linked) = self.code.get(n)?;
            let program = self.member(n).manifest.kind == "bin";
            let (foreign, target) = if program { (&linked.program, n.clone()) } else { (&linked.tests, format!("{}_harness", rack_project::test_target(n))) };
            let listed = !foreign.crates.is_empty() && !foreign.called && !self.on_macos() && (program || tested.contains(&n));
            listed.then(|| (n, format!("{}/{}", self.built(n), crate::foreign::file_name(&target))))
        })
    }

    /// The files, under /scratch, of the program of a member's build script: on a Mac it loads a library beside it.
    pub(crate) fn script_results(&self, name: &str) -> Vec<String> {
        let program = format!("{}{}", rack_project::script_target(name), rack_project::SCRIPT_PROGRAM);
        let library = self.on_macos().then(|| foreign_library(&program));
        [Some(program), library].into_iter().flatten().map(|file| format!("{}/{file}", if self.workspace.by_name(name).is_some() { self.built(name) } else { format!("workspace/bazel-bin/external/{}", can_repo(name)) })).collect()
    }

    /// Has Bazel compile the build scripts of these members and cans, and exports their programs to `export_dir`. No proof is asked of them.
    pub(crate) fn compile_scripts(&self, cancel: &Cancel, s: &dyn Confine, names: &[&str], export_dir: &Path) -> (Option<StagedRun>, Result<()>) {
        let programs: Vec<String> = names.iter().map(|n| self.script_label(n)).collect();
        let results: Vec<String> = names.iter().flat_map(|n| self.script_results(n)).collect();
        self.build_these(cancel, s, |w| rack_bazel::Workspace { validations: false, results: None, ..w }, &programs, &results, export_dir)
    }

    /// Has Bazel build the program of a member for a trace ([`Staged::traced`]), and exports it to `export_dir`. No proof is asked of anything.
    pub(crate) fn build_traced(&self, cancel: &Cancel, s: &dyn Confine, name: &str, export_dir: &Path) -> (Option<StagedRun>, Result<PathBuf>) {
        let results = self.results(name);
        let (run, built) = self.build_these(cancel, s, |w| rack_bazel::Workspace { validations: false, results: None, ..w }, &[self.label(name, &self.program_target(name))], &results, export_dir);
        (run, built.map(|()| export_dir.join("results").join(&results[0])))
    }

    /// Has Bazel prove these cans, and what they use, as whoever uses them builds them: without their tests.
    pub(crate) fn prove_cans(&self, cancel: &Cancel, s: &dyn Confine, names: &[String], export_dir: &Path) -> (Option<StagedRun>, Result<()>) {
        let crates: Vec<String> = names.iter().map(|n| without::can_crate(n)).collect();
        self.build_these(cancel, s, |w| rack_bazel::Workspace { validations: true, ..w }, &crates, &[], export_dir)
    }

    /// Has Bazel build targets that are no member's own crate, by `with` of the staged workspace, and exports these files.
    fn build_these(&self, cancel: &Cancel, s: &dyn Confine, with: impl Fn(rack_bazel::Workspace) -> rack_bazel::Workspace, targets: &[String], results: &[String], export_dir: &Path) -> (Option<StagedRun>, Result<()>) {
        let staged = self.validate().and_then(|()| self.check_c_compiler(find_program)).and_then(|()| self.stage(s.root()));
        let input = match staged {
            Ok(input) => input,
            Err(e) => return (None, Err(e)),
        };
        let made = (|| {
            let graph = self.resolve_staged(cancel, s, &input)?.graph;
            if let Some(expect) = self.expect.as_ref().filter(|expect| !same_graph(&graph, expect)) {
                return Err(other_graph(&graph, expect));
            }
            let (outcome, err) = rack_bazel::build(cancel, s, &with(self.bazel_workspace(&input)), targets, results, export_dir);
            let events_log = Some(export_dir.join("logs").join(rack_bazel::EVENTS_LOG)).filter(|p| p.exists());
            Ok((StagedRun { graph, outcome, events_log, artifacts: vec![], untested: vec![], left_out: BTreeMap::new(), reach: BTreeMap::new(), assumed: BTreeMap::new(), read: BTreeMap::new(), made_from: BTreeMap::new() }, err))
        })();
        let _ = rack_project::remove_tree(&input);
        match made {
            Ok((run, err)) => (Some(run), err.map_err(|e| self.explained(e))),
            Err(e) => (None, Err(e)),
        }
    }

    fn script_label(&self, name: &str) -> String {
        let program = format!("{}{}", rack_project::script_target(name), rack_project::SCRIPT_PROGRAM);
        if self.workspace.by_name(name).is_some() { self.label(name, &program) } else { format!("@@{}//:{program}", can_repo(name)) }
    }

    /// Whether the tests of this member are left out, as those of a library that is not asked for for its own sake.
    fn leaves_tests_of(&self, m: &Member) -> bool {
        self.without_tests_below && m.manifest.kind == "lib" && (self.proofs_alone || !self.targets.contains(&m.manifest.name))
    }

    /// The members below those asked for that have tests which are no part of the run, by name.
    pub(crate) fn tests_not_proved(&self) -> Result<Vec<String>> {
        let mut left_out = vec![];
        for m in self.made_of(&self.targets).into_iter().filter(|m| self.leaves_tests_of(m)) {
            if m.shows_tests(&self.top)? {
                left_out.push(m.manifest.name.clone());
            }
        }
        Ok(left_out)
    }

    /// Whether this run leaves out the proofs of any library, or the project's own tests.
    fn leaves_out(&self) -> bool {
        self.without_tests || self.targets.iter().any(|n| self.tests_lack_proofs(n))
    }

    /// The crates whose proofs are part of the run for this member: its own and those of the members below it, each with its
    /// tests' unless those are left out ([`Staged::without_tests`], [`Staged::without_tests_below`]), and those of the cans that are not left out.
    fn crates_to_prove(&self, name: &str) -> Vec<String> {
        let members = self.made_of(std::slice::from_ref(&name.to_string()));
        let of = |m: &&Member| {
            let tests = (!self.without_tests && !self.leaves_tests_of(m)).then(|| self.label(&m.manifest.name, &format!("{}.tests", m.manifest.name)));
            let linked = Linked { program: self.foreign_code(&m.manifest.name), ..Linked::default() };
            [self.label(&m.manifest.name, &rack_project::crate_target(&m.manifest, &linked))].into_iter().chain(tests)
        };
        let cans = self.cans_below(name).into_iter().filter(|can| !self.without.contains(*can)).map(without::can_crate);
        members.iter().flat_map(of).chain(cans).collect()
    }

    /// The targets that build and prove this member.
    fn whole_targets(&self, name: &str) -> Vec<String> {
        if !self.leaves_out() {
            return vec![self.label(name, name)];
        }
        let program = (self.member(name).manifest.kind == "bin").then(|| self.label(name, &self.program_target(name)));
        [without::own_target(name)].into_iter().chain(program).collect()
    }

    /// The target of a program that is built: the crate itself, by its verdict, or what is built beside it with none.
    fn program_target(&self, name: &str) -> String {
        if self.lacks_proofs(name) { format!("{name}{}", rack_project::UNPROVED_SUFFIX) } else { name.into() }
    }

    /// The Bazel workspace of a staged folder.
    pub(crate) fn bazel_workspace(&self, input: &Path) -> rack_bazel::Workspace {
        rack_bazel::Workspace {
            toolchain: self.toolchain_dir.clone(),
            manifest: self.toolchain.clone(),
            input: input.to_path_buf(),
            cas: self.cas_dir.clone(),
            registries: vec![registry_in()],
            jobs: self.jobs,
            memory_mb: self.memory_mb,
            limits: self.build_limits(),
            links: [(rack_project::TOOLCHAIN_LINK.to_string(), rack_bazel::TOOLCHAIN_PATH.to_string())].into(),
            progress: self.progress.clone(),
            results: self.results.clone(),
            shared: self.shared.clone(),
            run_under: (self.only.is_some() || self.watches_tests()).then(crate::named::script),
            slow_tests: self.watches_tests().then(crate::named::slow_tests),
            // They reach every library below, and the tests' proofs are asked for by name where one is left out.
            validations: !self.leaves_out(),
            proof_files: self.proof_files.clone(),
            compiles_library: self.compiles_library,
        }
    }

    pub(crate) fn validate(&self) -> Result<()> {
        if self.toolchain_dir.as_os_str().is_empty() || self.top.as_os_str().is_empty() || self.targets.is_empty() {
            return Err(Error::new(Code::Internal, "a staged project needs its folder, its targets and a toolchain"));
        }
        if self.toolchain.id != self.workspace.toolchain() {
            return Err(Error::new(Code::Internal, format!("the project selects toolchain {}, not {}", self.workspace.toolchain(), self.toolchain.id)));
        }
        if !self.without.is_empty() && self.expect.is_none() {
            return Err(Error::new(Code::Internal, "a build that leaves out proofs needs the graph that the lock pins"));
        }
        Ok(())
    }

    pub(crate) fn resolve_staged(&self, cancel: &Cancel, s: &dyn Confine, input: &Path) -> Result<Resolution> {
        let records: Vec<_> = self.releases.iter().map(|r| r.record.clone()).collect();
        let roots = self.roots();
        let d = rack_registry::walk(&records, &roots, None)?;
        let mut w = self.bazel_workspace(input);
        // A resolution reads no archive.
        w.cas = None;
        let (_, data) = rack_bazel::mod_graph(cancel, s, &w);
        let data = data?;
        let g = rack_registry::parse_graph(&data)?;
        let upstream = rack_registry::bundled_upstream(&self.toolchain_dir.join(&self.toolchain.bazel.registry), &self.toolchain.bazel.module);
        let locked = rack_registry::check_graph(&g, &d, &roots, &upstream)?;
        Ok(Resolution { graph: locked, graph_json: data })
    }

    fn run(&self, cancel: &Cancel, s: &dyn Confine, export_dir: &Path, kind: RunKind) -> (Option<StagedRun>, Result<()>) {
        if let Err(e) = self.validate() {
            return (None, Err(e));
        }
        if let Err(e) = self.check_callbacks().and_then(|()| self.check_c_compiler(find_program)) {
            return (None, Err(e));
        }
        if self.cas_dir.is_none() && !self.releases.is_empty() {
            return (None, Err(Error::new(Code::Internal, "a build of cans needs the folder of their archives")));
        }
        let input = match self.stage(s.root()) {
            Ok(i) => i,
            Err(e) => return (None, Err(e)),
        };
        // Of the stage, which is what Bazel reads: the project's own files may change meanwhile.
        let read = self.staged_files(&input);
        let result = match read {
            Ok(all) => {
                let (mut run, err) = self.run_staged(cancel, s, &input, export_dir, kind);
                if let Some(run) = &mut run {
                    run.read = self.target_files(&all);
                    run.made_from = self.targets.iter().map(|n| (n.clone(), self.made_from(n, &all))).collect();
                }
                (run, err)
            }
            Err(e) => (None, Err(e)),
        };
        let _ = rack_project::remove_tree(&input);
        result
    }

    /// The files that a build of the members asked for would read now, as [`Staged::target_files`] gives them.
    pub(crate) fn target_files_now(&self) -> Result<BTreeMap<String, BTreeMap<String, String>>> {
        // Where the archives lie in the sandbox stands in the registry alone, which is not among them.
        let input = self.stage("")?;
        let files = self.staged_files(&input).map(|all| self.target_files(&all));
        let _ = rack_project::remove_tree(&input);
        files
    }

    /// What the own proofs of each member asked for would be made from now, as [`StagedRun::made_from`] gives it.
    pub(crate) fn made_from_now(&self) -> Result<BTreeMap<String, String>> {
        let input = self.stage("")?;
        let all = self.staged_files(&input);
        let _ = rack_project::remove_tree(&input);
        let all = all?;
        Ok(self.targets.iter().map(|n| (n.clone(), self.made_from(n, &all))).collect())
    }

    /// What stands for all that the own proofs of this member are made from, of these staged files: its files and those of the
    /// members that it uses, and the archives of the cans.
    fn made_from(&self, name: &str, all: &[(String, String)]) -> String {
        let used = self.workspace.closure_without_tests(std::slice::from_ref(&name.to_string()));
        let folders: Vec<String> = used.iter().map(|m| format!("{MEMBERS}/{}/", m.manifest.name)).collect();
        let cans = self.cans_within(name);
        let mut text = format!("{name}\n");
        for (at, sha256) in all.iter().filter(|(at, _)| folders.iter().any(|f| at.starts_with(f))) {
            text.push_str(&format!("{at} {sha256}\n"));
        }
        for can in self.expect.iter().flatten().filter(|c| cans.contains(c.name.as_str())) {
            text.push_str(&format!("{} {}\n", can.name, can.archive_sha256));
        }
        let laid = |at: &str| at.strip_prefix(CANS).and_then(|p| p.strip_prefix('/')).and_then(|p| p.split_once('/')).is_some_and(|(can, rest)| cans.contains(can) && left_by_script(rest).is_some());
        for (at, sha256) in all.iter().filter(|(at, _)| laid(at)) {
            text.push_str(&format!("{at} {sha256}\n"));
        }
        rack_project::sha256(text.as_bytes())
    }

    /// The digest of every staged file, by path from the stage, but of the registry, which rack.lock decides. What rack stages of
    /// its own to leave out proofs or tests is no file of the project: a member's BUILD.bazel stands for itself.
    fn staged_files(&self, input: &Path) -> Result<Vec<(String, String)>> {
        let mut all = Vec::new();
        digests(input, "", &mut all)?;
        all.retain(|(at, _)| ![without::PACKAGE, proof_files::PACKAGE].iter().any(|package| Path::new(at).parent() == Some(Path::new(package))));
        for m in &self.workspace.members {
            if !self.written_anew(m)? {
                continue;
            }
            let staged = if self.workspace.is_apart() { format!("{MEMBERS}/{}/{BUILD_FILE}", m.manifest.name) } else { BUILD_FILE.into() };
            if m.is_bin() {
                let sha256 = self.generated_for(m)?;
                all.iter_mut().filter(|(at, _)| *at == staged).for_each(|(_, of)| of.clone_from(&sha256));
                continue;
            }
            let own = member_path(&m.folder, BUILD_FILE);
            let data = match self.overrides.get(&own) {
                Some(data) => data.clone(),
                None => fs::read(self.top.join(&own)).map_err(|e| Error::wrap(Code::Io, e, format!("cannot read {own}")))?,
            };
            all.iter_mut().filter(|(at, _)| *at == staged).for_each(|(_, sha256)| *sha256 = rack_project::sha256(&data));
        }
        all.sort();
        Ok(all)
    }

    /// Of each member asked for, the digest of every one of these staged files that its build reads, by path from the top: all but
    /// the sources of members that it does not use.
    fn target_files(&self, all: &[(String, String)]) -> BTreeMap<String, BTreeMap<String, String>> {
        let of = |name: &String| {
            let used: Vec<&str> = self.workspace.closure(std::slice::from_ref(name)).iter().map(|m| m.manifest.name.as_str()).collect();
            let files = all.iter().filter_map(|(at, sha256)| {
                let Some((member, rest)) = at.strip_prefix(MEMBERS).and_then(|p| p.strip_prefix('/')).and_then(|p| p.split_once('/')) else {
                    if let Some((can, rest)) = at.strip_prefix(CANS).and_then(|p| p.strip_prefix('/')).and_then(|p| p.split_once('/')) {
                        // Its files are its archive's, which the lock pins, but for what its build script left.
                        return left_by_script(rest).filter(|_| self.cans_below(name).contains(can)).map(|left| (format!("{can}'s {left}"), sha256.clone()));
                    }
                    // A workspace's root module is rack's own, and in none of its files.
                    let shown = left_by_script(at).unwrap_or_else(|| if self.workspace.is_apart() { format!("{at} of the workspace's build") } else { at.clone() });
                    return Some((shown, sha256.clone()));
                };
                // What a script left is laid beside the sources, and only where those are.
                let source = rest.split_once('/').is_some_and(|(folder, _)| folder == STATE_DIR || rack_project::SOURCE_FOLDERS.contains(&folder));
                let m = self.member(member);
                // Of another program that this one is not made of nothing is read, and the files that rack makes for a program stand for its package's.
                if !used.contains(&member) && (m.is_bin() || source) {
                    return None;
                }
                let shown = match left_by_script(rest) {
                    Some(left) => member_path(&m.folder, &left),
                    None if m.is_bin() && !source => format!("{rest} of the program {member}"),
                    None => m.authors_path(rest),
                };
                Some((shown, sha256.clone()))
            });
            files.collect()
        };
        self.targets.iter().map(|n| (n.clone(), of(n))).collect()
    }

    /// What a build of the member `name` is told besides its files, in words to compare. The jobs come from the processors
    /// that rack may run on, and the rest is the same for every build of this rack. The memory that Bazel plans for only orders its
    /// steps, and a limit only lets a build end or not. So one that was made under others is still the one that would be made
    /// now, and they are left out.
    pub(crate) fn options(&self, name: &str) -> String {
        format!("{} jobs={}", self.label(name, name), self.jobs)
    }

    /// The libraries asked for that nothing in the run would link: `stage` holds their sources.
    fn linked_alone(&self, stage: &Path) -> Result<Vec<&String>> {
        let mut alone = vec![];
        for n in self.targets.iter().filter(|n| self.links && self.member(n).manifest.kind != "bin") {
            let foreign = self.code.get(n).map(|(_, linked)| &linked.program);
            // On a Mac C cannot call into a program, and one with such a crate is not linked at all.
            let can_be = foreign.is_some_and(|foreign| !foreign.crates.is_empty() && !(self.on_macos() && foreign.called));
            if can_be && !rack_project::project_shows_tests(&stage.join(self.staged_folder(n)))? {
                alone.push(n);
            }
        }
        Ok(alone)
    }

    fn run_staged(&self, cancel: &Cancel, s: &dyn Confine, input: &Path, export_dir: &Path, kind: RunKind) -> (Option<StagedRun>, Result<()>) {
        let res = match self.resolve_staged(cancel, s, input) {
            Ok(r) => r,
            Err(e) => return (None, Err(e)),
        };
        if let Some(expect) = &self.expect
            && !same_graph(&res.graph, expect)
        {
            let err = other_graph(&res.graph, expect);
            return (Some(StagedRun { graph: res.graph, outcome: None, events_log: None, artifacts: vec![], untested: vec![], left_out: BTreeMap::new(), reach: BTreeMap::new(), assumed: BTreeMap::new(), read: BTreeMap::new(), made_from: BTreeMap::new() }), Err(err));
        }
        let mut r = StagedRun { graph: res.graph, outcome: None, events_log: Some(export_dir.join("logs").join(rack_bazel::EVENTS_LOG)), artifacts: vec![], untested: vec![], left_out: BTreeMap::new(), reach: BTreeMap::new(), assumed: BTreeMap::new(), read: BTreeMap::new(), made_from: BTreeMap::new() };
        let w = self.bazel_workspace(input);
        let crates: Vec<String> = self.targets.iter().flat_map(|n| self.whole_targets(n)).collect();
        // From the stage, which is what Bazel reads.
        let mut tested = Vec::new();
        for n in self.targets.iter().filter(|_| !self.without_tests && !self.proofs_alone) {
            match rack_project::project_shows_tests(&input.join(self.staged_folder(n))) {
                Ok(true) => tested.push(n),
                Ok(false) => r.untested.push(n.clone()),
                Err(e) => return (None, Err(e)),
            }
        }
        let tests: Vec<String> = tested.iter().map(|n| self.label(n, &rack_project::test_target(n))).collect();
        let theorems: Vec<String> = r.untested.iter().map(|n| self.tests_theorem(n)).collect();
        // What says how far a verdict reaches comes with every run that makes one for its own sake.
        let reaches: Vec<String> = if matches!(kind, RunKind::Test) { vec![] } else { self.reaching().map(|n| self.reach_file(n)).collect() };
        let assumed: Vec<(String, String)> = if matches!(kind, RunKind::Check) { self.assuming(&tested).map(|(n, file)| (n.clone(), file)).collect() } else { vec![] };
        let beside = [theorems.as_slice(), &reaches].concat();
        let (outcome, err) = match kind {
            // Bazel's test command refuses to run no test.
            RunKind::Test if tests.is_empty() => rack_bazel::build(cancel, s, &w, &crates, &theorems, export_dir),
            RunKind::Test => rack_bazel::test(cancel, s, &w, &crates, &tests, &theorems, export_dir),
            RunKind::Check => {
                let of = |f: fn(&str) -> String| self.targets.iter().filter(|_| self.proof_files.is_some()).map(|n| f(n)).collect::<Vec<_>>();
                let (lists, listed) = (of(proof_files::target), of(proof_files::listed));
                rack_bazel::build(cancel, s, &w, &[crates, tests, lists].concat(), &[beside, listed, assumed.iter().map(|(_, file)| file.clone()).collect()].concat(), export_dir)
            }
            RunKind::Build => {
                let results: Vec<(String, String)> = self.targets.iter().flat_map(|n| self.results(n).into_iter().map(|p| (n.clone(), p))).collect();
                let paths: Vec<String> = results.iter().map(|(_, p)| p).chain(&beside).cloned().collect();
                let linked = match self.linked_alone(input) {
                    Ok(linked) => linked.into_iter().map(|n| crate::linked::target(n)).collect::<Vec<_>>(),
                    Err(e) => return (None, Err(e)),
                };
                let (outcome, err) = rack_bazel::build(cancel, s, &w, &[crates, linked].concat(), &paths, export_dir);
                let err = err.and_then(|()| {
                    r.artifacts = results.into_iter().map(|(n, p)| named_as_ever(export_dir.join("results").join(p)).map(|p| (n, p))).collect::<Result<_>>()?;
                    Ok(())
                });
                (outcome, err)
            }
        };
        let err = err.map_err(|e| match &outcome {
            Some(o) => crate::linked::told(self, e, &o.diagnostics),
            None => e,
        });
        let err = err.and_then(|()| r.untested.iter().try_for_each(|n| self.confirm_untested(n, export_dir)));
        let err = err.and_then(|()| {
            if matches!(kind, RunKind::Test) {
                return Ok(());
            }
            self.reaching().try_for_each(|n| Reach::read(n, &export_dir.join("results").join(self.reach_file(n))).map(|reach| { r.reach.insert(n.into(), reach); }))
        });
        let err = err.and_then(|()| {
            assumed.iter().try_for_each(|(n, file)| {
                let list = crate::foreign::read(n, &export_dir.join("results").join(file))?;
                r.assumed.insert(n.clone(), list);
                Ok(())
            })
        });
        let err = match (&self.only, &outcome) {
            (Some(only), Some(o)) if matches!(kind, RunKind::Test) => crate::named::check(only, &self.targets, o, err).map(|left| {
                r.left_out = self.targets.iter().filter_map(|n| Some((n.clone(), *left.get(&self.label(n, &rack_project::test_target(n)))?))).collect();
            }),
            _ => err,
        };
        let err = err.map_err(|mut e| {
            if e.text("limit") == Some(rack_bazel::SCRATCH)
                && let Some(what) = outcome.as_ref().and_then(|o| self.what_fills_the_scratch(&o.sizes))
            {
                e = e.hint(what);
            }
            for name in &self.targets {
                crate::declared::place_tests(&input.join(self.staged_folder(name)), name, &mut e.failures);
            }
            self.explained(e)
        });
        r.outcome = outcome;
        if r.events_log.as_ref().is_some_and(|p| !p.exists()) {
            r.events_log = None;
        }
        (Some(r), err)
    }

    /// What fills a bounded scratch that a build filled, where the outputs of the crates take most of it: the toolchain's library, the cans together or one
    /// member, whichever takes the most. Only of a member is there something to do about it.
    fn what_fills_the_scratch(&self, sizes: &BTreeMap<String, u64>) -> Option<String> {
        let of = |m: &&Member| sizes.get(&m.manifest.name).copied().unwrap_or(0);
        if !self.workspace.is_apart() || self.build_limits().scratch_bytes.is_none_or(|bytes| sizes.values().sum::<u64>() < bytes as u64 / 2) {
            return None;
        }
        let m = self.workspace.members.iter().max_by_key(of)?;
        let library = sizes.get(&self.toolchain.bazel.module).copied().unwrap_or(0);
        let members: u64 = self.workspace.members.iter().map(|m| of(&m)).sum();
        let cans = sizes.values().sum::<u64>() - library - members;
        let gib = |bytes: u64| format!("{:.1} GiB", bytes as f64 / (1u64 << 30) as f64);
        if of(&m) < library.max(cans) {
            return Some(if library > cans { format!("the toolchain's library takes most of it, {}", gib(library)) } else { format!("the cans take most of it, {} together", gib(cans)) });
        }
        let takes = format!("of your members, {} takes most of it, {}", m.manifest.name, gib(of(&m)));
        Some(if m.manifest.large {
            format!("{takes}. It is large by its rack.toml and has a build of its own already, so it is too large for one: split it, or its tests, into crates")
        } else {
            format!("{takes}. Put `large = true` in {}, above [dependencies], and run `rack lock`: it then has a build of its own", member_path(&m.folder, MANIFEST_FILE))
        })
    }

    /// Whether a test that takes long is told of: where none is ended for it.
    fn watches_tests(&self) -> bool {
        self.limits.test_time.is_none()
    }

    /// The limits of a build of this. Its scratch is larger where the toolchain's logic and library are proved in it for their proof files, as far
    /// as the memory leaves room for that.
    pub(crate) fn build_limits(&self) -> Limits {
        let proves_library = matches!(self.proof_files, Some(LibraryProofs::Here | LibraryProofs::Recorded));
        if proves_library { self.limits.with_more_scratch(proof_files::SCRATCH) } else { self.limits }
    }

    /// Proves the toolchain's logic and library alone, for the builds of a command that keeps proof files, and records the results.
    pub(crate) fn prove_library(&self, cancel: &Cancel, s: &dyn Confine, export_dir: &Path) -> (Option<StagedRun>, Result<()>) {
        let run = || -> Result<(StagedRun, Result<()>)> {
            self.validate()?;
            let input = self.stage(s.root())?;
            // The standard library's top crate has all the others below it that a program's proofs use, but not the logic of a verdict.
            let targets = [rack_project::STD_LABEL.into(), rack_project::LINUX_LOGIC_LABEL.into()];
            let (outcome, err) = rack_bazel::build(cancel, s, &self.bazel_workspace(&input), &targets, &[], export_dir);
            let _ = rack_project::remove_tree(&input);
            let events_log = Some(export_dir.join("logs").join(rack_bazel::EVENTS_LOG)).filter(|p| p.exists());
            Ok((StagedRun { graph: vec![], outcome, events_log, artifacts: vec![], untested: vec![], left_out: BTreeMap::new(), reach: BTreeMap::new(), assumed: BTreeMap::new(), read: BTreeMap::new(), made_from: BTreeMap::new() }, err))
        };
        match run() {
            Ok((run, err)) => (Some(run), err),
            Err(err) => (None, Err(err)),
        }
    }

    /// The theorem, under /scratch, of a member's crate with its tests, which every build of the crate
    /// proves. Rattle's compiler writes an empty file for a crate that has no code of its tests' own.
    fn tests_theorem(&self, name: &str) -> String {
        format!("{}/{name}.tests.theorem", self.built(name))
    }

    /// Checks that a member whose sources show no test has none for the compiler either, which sees
    /// what macros write: its tests would not be run, and nothing would say so.
    fn confirm_untested(&self, name: &str, export_dir: &Path) -> Result<()> {
        let theorem = export_dir.join("results").join(self.tests_theorem(name));
        let size = fs::metadata(&theorem).map_err(|e| Error::wrap(Code::Io, e, format!("cannot read whether {name} has tests")))?.len();
        if size == 0 {
            return Ok(());
        }
        Err(Error::new(Code::TestFailed, format!("{name} has code for its tests, and its sources show no #[test], so its tests would not run: a macro of another crate may write them. Write #[test] on a function in its src/, then run `rack lock`")))
    }

    /// The members whose verdict says how far it reaches: a macOS toolchain's programs.
    fn reaching(&self) -> impl Iterator<Item = &str> {
        let macos = self.on_macos();
        self.targets.iter().map(String::as_str).filter(move |n| macos && self.verdict(n) == Some(true))
    }

    /// The file, under /scratch, in which the compiler says how far the verdict of a program reaches.
    fn reach_file(&self, name: &str) -> String {
        format!("{}/{}", self.built(name), Reach::file_name(name))
    }

    /// The names, where they are kept, of the files that the program of a member needs to start.
    pub(crate) fn program_files(&self, name: &str) -> Vec<String> {
        let library = self.loads_foreign_code(name).then(|| foreign_library(&self.program_target(name)));
        [Some(self.member(name).program().to_string()), library].into_iter().flatten().collect()
    }

    /// The name of the first file that a build of a member leaves: the program, or the library's interface.
    pub(crate) fn first_artifact(&self, name: &str) -> String {
        first_artifact(self.member(name))
    }

    /// The files, under /scratch, that a build of a member exports: the program, or the library's
    /// compiled crate.
    fn results(&self, name: &str) -> Vec<String> {
        if self.member(name).manifest.kind == "bin" {
            let program = self.program_target(name);
            let library = self.loads_foreign_code(name).then(|| foreign_library(&program));
            return [Some(program), library].into_iter().flatten().map(|file| format!("{}/{file}", self.built(name))).collect();
        }
        let bin = format!("{}/{name}", self.built(name));
        library_outputs(&self.toolchain.target).iter().map(|ext| format!("{bin}{ext}")).collect()
    }
}

/// Whether a build in the sandbox finds a program of this name.
fn find_program(name: &str) -> bool {
    rack_bazel::look_path(name, rack_bazel::PROGRAMS_PATH.as_ref()).is_some()
}

/// The library, on macOS, with the foreign code of the program of this target. The program finds it beside itself, by this name.
fn foreign_library(target: &str) -> String {
    format!("lib{}_image.dylib", target.replace('.', "_"))
}

/// Gives an exported program that was built with no verdict the name that it has with one, and returns its path.
fn named_as_ever(path: PathBuf) -> Result<PathBuf> {
    let Some(name) = path.file_name().and_then(|n| n.to_str()).and_then(|n| n.strip_suffix(rack_project::UNPROVED_SUFFIX)) else { return Ok(path) };
    let to = path.with_file_name(name);
    fs::rename(&path, &to).map_err(|e| Error::wrap(Code::Io, e, format!("cannot read the built {name}")))?;
    Ok(to)
}

/// `text` with each path that starts with one of `places` starting with what stands for it instead.
/// The text is read once, so that nothing put in is changed again, and a place inside a longer
/// path is left alone.
fn named_from_top(text: &str, places: &[(String, String)]) -> String {
    let path_char = |c: char| c.is_alphanumeric() || "_-.+~/".contains(c);
    let mut out = String::with_capacity(text.len());
    let (mut rest, mut inside) = (text, false);
    while let Some(c) = rest.chars().next() {
        if !inside && let Some((place, shown)) = places.iter().find(|(place, _)| rest.starts_with(place)) {
            out.push_str(shown);
            rest = &rest[place.len()..];
            inside = true;
            continue;
        }
        inside = path_char(c);
        out.push(c);
        rest = &rest[c.len_utf8()..];
    }
    out
}

impl Staged {
    /// Where each member lies in what Bazel and the compiler write, with its folder from the top.
    fn member_places(&self) -> Vec<(String, String)> {
        let of = |m: &Member| {
            let name = &m.manifest.name;
            let repo = can_repo(name);
            // The sources of a program of src/bin lie elsewhere than in src/, so they are looked for first, the whole of a file's path before a folder's.
            let sources = m.sources().into_iter().filter(|_| m.is_bin()).map(|s| if s.to.contains('.') { (s.to, s.from) } else { (format!("{}/", s.to), format!("{}/", s.from)) });
            let all: Vec<(String, String)> = sources.chain([(String::new(), member_path(&m.folder, ""))]).collect();
            [format!("external/{repo}/"), format!("../{repo}/"), format!("{}/", self.staged_folder(name))].into_iter().flat_map(|place| all.iter().map(|(to, from)| (format!("{place}{to}"), from.clone())).collect::<Vec<_>>()).collect::<Vec<_>>()
        };
        self.workspace.members.iter().flat_map(of).collect()
    }

    /// `e` as its reader needs it: with what rack itself says of a cause that it knows, and each file as its author knows it.
    pub(crate) fn explained(&self, e: Error) -> Error {
        self.with_folders(crate::explain::explained(self, e))
    }

    /// `e` with each file of a member named from the workspace's top, as its author knows it.
    pub(crate) fn with_folders(&self, mut e: Error) -> Error {
        if !self.workspace.is_apart() {
            return e;
        }
        let places = self.member_places();
        let fix = |text: &mut String| *text = named_from_top(text, &places);
        let fix_place = |p: &mut Option<Place>| p.iter_mut().for_each(|p| fix(&mut p.file));
        fix(&mut e.message);
        for detail in e.details.values_mut() {
            if let Detail::Text(text) = detail {
                fix(text);
            }
        }
        for f in &mut e.failures {
            match f {
                Failure::Test { message, place, output, .. } => {
                    fix_place(place);
                    message.iter_mut().chain(output).for_each(fix);
                }
                Failure::Compiler { message, place, goals, text, advice, .. } => {
                    fix_place(place);
                    fix(message);
                    fix(text);
                    fix(advice);
                    goals.iter_mut().flat_map(|g| [&mut g.text, &mut g.parts.why, &mut g.parts.known]).for_each(fix);
                }
            }
        }
        // A test is placed from its own member's folder.
        for f in &mut e.failures {
            if let Failure::Test { name, declared: Some(p), .. } = f
                && let Some(m) = name.split("::").next().and_then(|n| self.workspace.by_name(n))
            {
                p.file = m.authors_path(&p.file);
            }
        }
        e
    }
}

/// A resolved graph: the locked cans, validated, and the graph Bazel wrote.
#[derive(Debug, Clone)]
pub struct Resolution {
    pub graph: Vec<LockedCan>,
    pub graph_json: Vec<u8>,
}

/// Has Bazel resolve the project's module graph from the staged registry, in the sandbox, as every build
/// does first, and holds it to what rack selects ([`rack_registry::check_graph`]).
pub fn resolve(cancel: &Cancel, s: &dyn Confine, st: &Staged) -> Result<Resolution> {
    st.validate()?;
    let input = st.stage(s.root())?;
    let res = st.resolve_staged(cancel, s, &input);
    let _ = rack_project::remove_tree(&input);
    res
}

/// A build's or a test's result: the graph it was resolved to, how Bazel ended, the build events
/// it wrote, and the files it exported.
#[derive(Debug, Clone)]
pub struct StagedRun {
    pub graph: Vec<LockedCan>,
    /// Bazel's exit status, failed actions and each test's status.
    pub outcome: Option<Outcome>,
    /// Bazel's build event file, under the export folder.
    pub events_log: Option<PathBuf>,
    /// The exported results, under the export folder, each with its member's name.
    pub artifacts: Vec<(String, PathBuf)>,
    /// The members that have no tests: their sources show none, and, when the run passed, the
    /// compiler found none.
    pub untested: Vec<String>,
    /// Of a run of the tests that a name names, which passed: how many tests of each member it left out.
    pub left_out: BTreeMap<String, usize>,
    /// How far the verdict of each program reaches, by its member's name, where the toolchain's verdicts say so.
    pub reach: BTreeMap<String, Reach>,
    /// Of a check, the foreign contracts that the proofs of each member take on trust, by its name, where the compiler lists them.
    pub assumed: BTreeMap<String, Vec<crate::foreign::Assumed>>,
    /// What each member was made from of the project's files, by its name: [`Staged::target_files`].
    pub read: BTreeMap<String, BTreeMap<String, String>>,
    /// What stands for all that each member's own proofs were made from, by its name.
    pub made_from: BTreeMap<String, String>,
}

impl StagedRun {
    /// What a run of `st` that ended with this error says of the project: that it fails, or its tests do, or nothing, where no step
    /// failed: Bazel's own failure, or a run that was ended or reached a limit, whose failed steps are not told.
    pub(crate) fn ended_with(&self, err: &Error, st: &Staged) -> Ended {
        let Some(o) = &self.outcome else { return Ended::Unfinished };
        match err.code {
            Code::TestFailed => Ended::TestsFailed,
            Code::BuildFailed | Code::ProofFailed if o.failed_actions.is_empty() => Ended::Unfinished,
            Code::BuildFailed | Code::ProofFailed => {
                let tests: Vec<String> = st.targets.iter().map(|n| format!(":{}", rack_project::test_target(n))).collect();
                let of_tests = |label: &str| tests.iter().any(|t| label.ends_with(t.as_str()));
                if o.failed_actions.iter().filter(|a| a.no_answer().is_none()).all(|a| of_tests(&a.label)) { Ended::TestsFailed } else { Ended::Failed }
            }
            _ => Ended::Unfinished,
        }
    }
}

/// The files of a compiled library crate that rack build exports: its interface, exports,
/// bodies, objects, codegen interface and dev objects, as upstream's rattle_library makes them.
const LIBRARY_OUTPUTS: [&str; 6] = [".rti", ".rtg", ".rtb", ".rto", ".rtc", ".rts"];

/// Those that a toolchain for `target` makes. Without an optimizer, as on macOS, a dev build links the
/// same objects as any other, and has none of its own.
pub fn library_outputs(target: &str) -> &'static [&'static str] {
    if target == rack_schema::MACOS_ARM64 { &LIBRARY_OUTPUTS[..5] } else { &LIBRARY_OUTPUTS }
}

#[derive(Debug, Clone, Copy)]
enum RunKind {
    Build,
    Test,
    Check,
}

/// Resolves the project's graph and builds its crate in the sandbox, with every proof checked but those of the cans that
/// are left out ([`Staged::without`]), exporting its results and logs to `export_dir`, which must not exist. A program is built with
/// every pass (o3).
pub fn build_staged(cancel: &Cancel, s: &dyn Confine, st: &Staged, export_dir: &Path) -> (Option<StagedRun>, Result<()>) {
    st.run(cancel, s, export_dir, RunKind::Build)
}

/// Resolves the project's graph and runs its tests, NAME_test, in the sandbox with every proof
/// checked: the crate's as it ships too, which its tests do not rest on. A crate without tests is
/// built, and the run says so ([`StagedRun::untested`]). With [`Staged::only`] only the tests of that name run, and
/// it fails with INVALID_ARGUMENT when none has it.
pub fn test_staged(cancel: &Cancel, s: &dyn Confine, st: &Staged, export_dir: &Path) -> (Option<StagedRun>, Result<()>) {
    st.run(cancel, s, export_dir, RunKind::Test)
}

/// Builds the project's crate and its tests' harness, checking every proof of the graph, the
/// root and its tests, and exports nothing but the build's logs (rack verify).
pub fn check_staged(cancel: &Cancel, s: &dyn Confine, st: &Staged, export_dir: &Path) -> (Option<StagedRun>, Result<()>) {
    st.run(cancel, s, export_dir, RunKind::Check)
}

/// The refusal of a lock that has another graph than rack selects, and Bazel resolves, from what the project asks for.
pub(crate) fn other_graph(graph: &[LockedCan], expect: &[LockedCan]) -> Error {
    Error::new(Code::StaleLock, format!("the project resolves to {}, not to the graph of rack.lock ({}): run `rack lock`, which writes it anew", graph_text(graph), graph_text(expect)))
}

pub(crate) fn graph_text(g: &[LockedCan]) -> String {
    if g.is_empty() {
        return "no can".into();
    }
    g.iter().map(|p| rack_registry::key(&p.name, &p.version)).collect::<Vec<_>>().join(", ")
}

/// Compares two graphs, can by can.
pub(crate) fn same_graph(a: &[LockedCan], b: &[LockedCan]) -> bool {
    a.len() == b.len() && a.iter().zip(b).all(|(x, y)| x.name == y.name && x.version == y.version && x.archive_sha256 == y.archive_sha256 && x.dependencies == y.dependencies)
}
