//! The consumer commands that edit and lock a project: add, remove, toolchain use, lock and update.

use std::collections::BTreeMap;
use std::path::Path;
use std::time::Duration;

use rack_bazel::{Confine, Limits};
use rack_failure::{Code, Error, Result};
use rack_project::{BUILD_FILE, Generated, GeneratedVerdict, LOCK_FILE, MANIFEST_FILE, MODULE_FILE, Member, NotTaken, Project, Workspace, member_path};
use rack_registry::{Catalogs, Mode, Release, Running};
use rack_schema::{Lock, LockedCan, LockedMember, Manifest, CanRecord, ToolchainRecord};
use rack_progress::Progress;
use rack_toolchain::{Installed, Manager};
use rack_transport::{Cancel, Held};
use rack_trust::{Catalog, Use};

use crate::archive::{Cans, check_can_archive, foreign_code_of};
use crate::authored;
use crate::pick::Open;
use crate::asking::{Runs, asked, asked_or_kept};
use crate::staged::Staged;
use crate::without::CheckedWith;

/// What the consumer commands run with: the user's toolchain store and trust state, the sandbox, and
/// Bazel's sizing.
pub struct Env<'a> {
    pub manager: &'a Manager,
    /// Makes the sandbox; it fails closed on an unsupported host.
    pub sandbox: &'a dyn Fn() -> Result<Box<dyn Confine>>,
    /// Bazel's sizing, and the limits of a build, a test or a program's run (section 11, N10).
    pub jobs: i32,
    pub memory_mb: i64,
    pub limits: Limits,
    /// Where a command reports what it does.
    pub progress: Progress,
    /// Bounds the wait for another operation on the project.
    pub lock_wait: Duration,
    /// The toolchain that a command runs with in place of the project's, by --toolchain: the project's own files stay as they are.
    pub with: Option<&'a str>,
    /// What was downloaded for the build scripts that run in the sandbox, which has no network: each file as SHA256/NAME, as the can `fetch` keeps it.
    pub downloads: Option<&'a Path>,
    pub cancel: &'a Cancel,
}

impl Env<'_> {
    /// Opens the project or workspace of `dir`, telling when that waits for another operation.
    pub(crate) fn open(&self, dir: &Path) -> Result<Open> {
        let o = Open::at(dir, &self.manager.dirs.homes(), rack_project::Wait { limit: self.lock_wait, progress: &self.progress, stop: &|| self.cancel.is_cancelled() })?;
        match self.with {
            Some(toolchain) => o.with(toolchain),
            None => Ok(o),
        }
    }

    pub(crate) fn staged(&self, p: &Project, w: &Workspace, targets: Vec<String>, inst: &Installed, releases: Vec<Release>, overrides: BTreeMap<String, Vec<u8>>) -> Staged {
        Staged {
            top: p.dir.clone(),
            state: p.state(""),
            workspace: w.clone(),
            targets,
            toolchain_dir: inst.dir.clone(),
            toolchain: inst.manifest.clone(),
            releases,
            cas_dir: None,
            jobs: self.jobs,
            memory_mb: self.memory_mb,
            limits: self.limits,
            progress: self.progress.clone(),
            overrides,
            expect: None,
            results: None,
            shared: None,
            only: None,
            without: Default::default(),
            without_tests: false,
            without_tests_below: false,
            proofs_alone: false,
            links: false,
            proof_files: None,
            compiles_library: false,
            scripts: Default::default(),
            code: Default::default(),
            cans: Default::default(),
            traced: None,
            whose: Default::default(),
        }
    }
}

/// One locked can in a result.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CanRef {
    pub name: String,
    pub version: String,
    pub sha256: String,
}

pub(crate) fn refs(ps: &[LockedCan]) -> Vec<CanRef> {
    ps.iter().map(|p| CanRef { name: p.name.clone(), version: p.version.clone(), sha256: p.archive_sha256.clone() }).collect()
}

/// rack add's result.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AddResult {
    /// Each can's name and minimum version, as they were asked for.
    pub cans: Vec<(String, String)>,
    /// The cans that this brings to the crate, or to its tests, those that the added ones need among them, by name and
    /// version. One that is there already, or is another member of the workspace, is not among them.
    pub brought: Vec<Brought>,
    /// Those of them that the registry checked with another toolchain than the project's.
    pub checked_with: Vec<CheckedWith>,
    pub lock_stale: bool,
}

/// A can that an addition brings, with its licence.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Brought {
    pub name: String,
    pub version: String,
    pub license: String,
}

/// The releases that these requests lead to in the catalog, by name and version. One that the catalog lacks is left out:
/// the lock says what cannot be resolved.
fn reached(cat: &Catalog, from: impl IntoIterator<Item = (String, String)>) -> std::collections::BTreeMap<(String, String), String> {
    let (mut met, mut next) = (std::collections::BTreeMap::new(), from.into_iter().collect::<Vec<_>>());
    while let Some((name, version)) = next.pop() {
        let Some(r) = record_of(cat, &name, &version) else { continue };
        if met.insert((name, r.version.clone()), r.license.clone()).is_none() {
            next.extend(r.dependencies.clone());
        }
    }
    met
}

/// rack remove's result.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RemoveResult {
    /// Each name that was asked for, and whether it was a dependency.
    pub cans: Vec<(String, bool)>,
    pub lock_stale: bool,
}

/// rack toolchain use's result.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UseResult {
    pub id: String,
    pub lock_stale: bool,
    /// The project has the skills of an agent, written for another toolchain.
    pub skills_stale: bool,
}

/// Reads NAME@MINIMUM.
pub fn parse_requirement(s: &str) -> Result<(String, String)> {
    let bad = |why: String| Error::new(Code::InvalidArgument, format!("{} is not NAME@MINIMUM, a can's name and a version{why}", rack_publish::go_quote(s)));
    let Some((name, minimum)) = s.split_once('@') else {
        return Err(bad(String::new()));
    };
    rack_schema::check_can_version_string(minimum).map_err(|e| bad(format!(": {e}")))?;
    let mut m = Manifest::new("x", "bin", "0.0.0", "0.0.0");
    m.dependencies.insert(name.to_string(), minimum.to_string());
    m.check().map_err(|_| bad(String::new()))?;
    Ok((name.to_string(), minimum.to_string()))
}

/// `1 can`, `3 cans`.
pub(crate) fn count_of(n: usize, what: &str) -> String {
    format!("{n} {what}{}", if n == 1 { "" } else { "s" })
}

/// Checks that the release name@minimum exists, is active and was checked with a toolchain that lets a user's project take it (rack add
/// and rack update).
fn check_release(cat: &Catalog, name: &str, minimum: &str, running: &Running) -> Result<()> {
    cat.use_can(name, minimum, Use::Fresh)?;
    let Some(r) = record_of(cat, name, minimum) else {
        return Err(Error::new(Code::Internal, format!("the catalog lists {name}@{minimum} twice over")));
    };
    match running.refuses(r, &running.fit(cat, r)) {
        None => Ok(()),
        Some(why) => Err(Error::new(Code::Resolution, format!("{name}@{minimum} {why}")).with("can", format!("{name}@{minimum}")).with("toolchain", running.toolchain)),
    }
}

/// Whether the lock no longer matches the members' manifests.
fn lock_stale(p: &Project, w: &Workspace) -> Result<bool> {
    let Ok(Some((l, _))) = p.read_lock() else {
        return Ok(true);
    };
    for m in &w.members {
        let locked = l.members.iter().find(|k| k.folder == m.folder && k.name == m.manifest.name);
        if locked.is_none_or(|k| rack_project::manifest_sha256(&m.manifest).map_or(true, |sha| k.manifest_sha256 != sha)) {
            return Ok(true);
        }
    }
    Ok(l.members.len() != w.members.len() || l.toolchain_id != w.toolchain())
}

/// The members with those that `change` returns true for changed, decided on anew, and the files
/// to write for them.
fn changed(o: &Open, change: &mut dyn FnMut(&mut Manifest) -> Result<bool>, which: &dyn Fn(&Member) -> bool) -> Result<(Workspace, BTreeMap<String, Vec<u8>>)> {
    let mut members = o.w.members.clone();
    let mut files = BTreeMap::new();
    for m in members.iter_mut().filter(|m| which(m)) {
        if change(&mut m.manifest)? {
            m.text = rack_project::edit_manifest(&m.text, &m.manifest)?;
            files.insert(member_path(&m.folder, MANIFEST_FILE), m.text.clone());
        }
    }
    Ok((Workspace::new(o.w.listed, members)?, files))
}

/// Changes the manifest of the project here under its lock, or every member's, and commits that
/// alone; it resolves nothing. Returns whether the lock is stale.
fn edit_manifests(e: &Env, dir: &Path, all: bool, change: &mut dyn FnMut(&Open, &mut Manifest) -> Result<bool>) -> Result<bool> {
    let o = e.open(dir)?;
    let result = (|| {
        let here = if all { None } else { Some(o.here()?.folder.clone()) };
        let (w, files) = changed(&o, &mut |m| change(&o, m), &|m| here.as_ref().is_none_or(|h| *h == m.folder))?;
        o.p.commit(&files)?;
        lock_stale(&o.p, &w)
    })();
    o.p.close()?;
    result
}

/// Reads several NAME@MINIMUM, each of another can.
fn parse_requirements(all: &[String]) -> Result<Vec<(String, String)>> {
    let mut read: Vec<(String, String)> = Vec::new();
    for r in all {
        let (name, minimum) = parse_requirement(r)?;
        if read.iter().any(|(n, _)| *n == name) {
            return Err(Error::new(Code::InvalidArgument, format!("{name} is given twice")).with("name", name));
        }
        read.push((name, minimum));
    }
    Ok(read)
}

/// The table of rack.toml that a can is added to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Table {
    /// The crate itself uses it.
    Crate,
    /// Its build script does.
    Build,
    /// Its tests alone do.
    Tests,
}

/// Makes each name@minimum a direct dependency (rack add), all of them or none: the release must
/// exist and be active, or `name` be another member of
/// the workspace, whose version gives it. The same minimum again changes nothing; another
/// replaces it. `table` says who it is for. One for the tests alone is refused where the crate itself has it, and the other way
/// round: which of the two it is is for the author to say. The build script's own table stands apart from both.
pub fn add(e: &Env, dir: &Path, requirements: &[String], table: Table) -> Result<AddResult> {
    let cans = parse_requirements(requirements)?;
    let platform = e.manager.host.platform();
    let (mut brought, mut checked_with) = (std::collections::BTreeMap::new(), vec![]);
    let stale = edit_manifests(e, dir, false, &mut |o, m| {
        let mut catalog = None;
        // A can that only a table beside the crate's own had is new to the crate itself.
        let own = |m: &Manifest| m.dependencies.clone().into_iter().chain(match table {
            Table::Crate => Default::default(),
            Table::Build => m.build_dependencies.clone(),
            Table::Tests => m.test_dependencies.clone(),
        }).filter(|(name, _)| o.w.by_name(name).is_none()).collect::<Vec<_>>();
        let before = own(m);
        let mut changed = false;
        for (name, minimum) in &cans {
            if *name == m.name {
                return Err(Error::new(Code::InvalidArgument, format!("{name} is the project itself")));
            }
            let (cans, other) = match table {
                Table::Crate => (&m.dependencies, Some((&m.test_dependencies, "test-dependencies"))),
                Table::Build => (&m.build_dependencies, None),
                Table::Tests => (&m.test_dependencies, Some((&m.dependencies, "dependencies"))),
            };
            if let Some((_, table)) = other.filter(|(cans, _)| cans.contains_key(name)) {
                return Err(Error::new(Code::InvalidArgument, format!("{name} is in rack.toml's [{table}] already, and a can is in one table: run `rack remove {name}` first to move it")).with("name", name));
            }
            if cans.get(name) == Some(minimum) {
                continue;
            }
            if o.w.by_name(name).is_none() {
                if catalog.is_none() {
                    catalog = Some(e.manager.catalog(e.cancel, false)?);
                }
                let catalog = catalog.as_ref().expect("the catalog just read");
                check_release(catalog, name, minimum, &Running::for_user(&m.toolchain, &platform))?;
                // The lock needs its source next, and only that says what kind of crate it is.
                let r = record_of(catalog, name, minimum).expect("the release just checked");
                match crate::program::can_kind(e, r, false) {
                    Ok(kind) if kind != "lib" => return Err(crate::archive::is_program(r)),
                    Err(why) if matches!(why.code, Code::Network | Code::CacheMiss) && !e.cancel.is_cancelled() => {
                        e.progress.note(format!("whether {name}@{minimum} is a library is not known yet, since only its source says so; `rack lock` fetches that: {why}"));
                    }
                    kind => drop(kind?),
                }
            }
            let cans = match table {
                Table::Crate => &mut m.dependencies,
                Table::Build => &mut m.build_dependencies,
                Table::Tests => &mut m.test_dependencies,
            };
            cans.insert(name.clone(), minimum.clone());
            changed = true;
        }
        if let Some(cat) = &catalog {
            let there = reached(cat, before);
            brought.extend(reached(cat, own(m)).into_iter().filter(|(release, _)| !there.contains_key(release)));
            let running = Running::for_user(&m.toolchain, &platform);
            checked_with.extend(brought.keys().filter_map(|(name, version)| CheckedWith::of(cat, record_of(cat, name, version)?, &running)));
            CheckedWith::notes(&checked_with, &m.toolchain).into_iter().for_each(|note| e.progress.note(note));
        }
        Ok(changed)
    })?;
    let brought = brought.into_iter().map(|((name, version), license)| Brought { name, version, license }).collect();
    Ok(AddResult { cans, brought, checked_with, lock_stale: stale })
}

/// Removes direct dependencies (rack remove), together, each from every table that has it; a missing one changes nothing. Transitive
/// cans leave the graph at the next lock.
pub fn remove(e: &Env, dir: &Path, names: &[String]) -> Result<RemoveResult> {
    for name in names {
        if parse_requirement(&format!("{name}@0.0.0")).is_err() {
            return Err(Error::new(Code::InvalidArgument, format!("{} is not a can's name", rack_publish::go_quote(name))));
        }
    }
    let mut cans = Vec::new();
    let stale = edit_manifests(e, dir, false, &mut |_, m| {
        cans = names
            .iter()
            .map(|n| (n.clone(), [&mut m.dependencies, &mut m.build_dependencies, &mut m.test_dependencies].into_iter().filter_map(|cans| cans.remove(n)).count() > 0))
            .collect();
        Ok(cans.iter().any(|(_, removed)| *removed))
    })?;
    Ok(RemoveResult { cans, lock_stale: stale })
}

/// Sets the project's toolchain, or that of every member of its workspace, which share one (rack toolchain
/// use): it must be active in the latest catalog, and is installed when it is not. Nothing else changes.
pub fn use_toolchain(e: &Env, dir: &Path, id: &str) -> Result<UseResult> {
    rack_schema::check_version_string(id).map_err(|err| Error::wrap(Code::InvalidArgument, err, format!("{} is not a toolchain id", rack_publish::go_quote(id))))?;
    let cat = e.manager.catalog(e.cancel, false)?;
    e.manager.allows(&cat, id, Use::Fresh)?;
    e.manager.ensure_installed(e.cancel, id, false)?;
    let step = e.progress.begin("check");
    e.manager.use_toolchain(e.cancel, id)?.release()?;
    step.done(format!("toolchain {id} is whole"));
    let stale = edit_manifests(e, dir, true, &mut |_, m| {
        if m.toolchain == id {
            return Ok(false);
        }
        m.toolchain = id.into();
        Ok(true)
    })?;
    // The toolchain is changed by now, so a record that cannot be read is said and ends nothing.
    let skills_stale = match rack_project::skills_toolchain(&rack_project::locate(dir)?.top) {
        Ok(had) => had.is_some_and(|had| had != id),
        Err(err) => {
            e.progress.note(err.to_string());
            false
        }
    };
    Ok(UseResult { id: id.into(), lock_stale: stale, skills_stale })
}

/// rack lock's and rack update's options.
#[derive(Debug, Clone, Default)]
pub struct LockOptions {
    /// Allows replacing hand-edited generated files.
    pub regenerate: bool,
    /// Each NAME@MINIMUM: an existing direct dependency's new minimum, all changed and locked in one
    /// transaction (rack update).
    pub update: Vec<String>,
    /// Without network, from what is there.
    pub offline: bool,
}

/// rack lock's result.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LockResult {
    pub toolchain: String,
    pub catalog_sequence: i64,
    pub cans: Vec<CanRef>,
    pub lock_sha256: String,
    /// The cans that the registry checked with another toolchain than this one, and that this computer did not prove with it.
    pub checked_with: Vec<CheckedWith>,
    /// What the build files that somebody edited by hand said, and those that rack wrote over them do not.
    pub not_taken: Vec<NotTaken>,
}

/// Resolves the graph of the project, or of all the members of its workspace together, from the
/// latest authenticated catalog and writes rack.lock with the generated files (section 8.2): the requested
/// releases are discovered and checked, the cans are selected, their archives are fetched and checked, and
/// only then are the lock and generated files committed together. Any failure leaves the files as they
/// were. It starts nothing of the toolchain but the compiler, where that has to say which libraries a
/// crate needs; every build has Bazel resolve the graph, and refuses one that is not the lock's.
pub fn lock(e: &Env, dir: &Path, opts: &LockOptions) -> Result<LockResult> {
    let o = e.open(dir)?;
    let result = lock_in(e, &o, opts);
    o.p.close()?;
    result
}

/// Makes the lock and the build files of a project that a command runs with another toolchain, where there are none yet or they are of another rack.toml.
/// The project needs no lock of its own.
pub(crate) fn lock_with_another(e: &Env, o: &Open, offline: bool) -> Result<()> {
    let there = o.p.read_lock()?;
    match o.p.check_fresh(&o.w, there.as_ref().map(|(l, _)| l), &crate::archive::generation_toolchain(o.w.toolchain())) {
        Ok(()) => Ok(()),
        // Nobody edits these files by hand, so what is there of others is written over.
        Err(err) if matches!(err.code, Code::StaleLock | Code::InvalidManifest) => lock_in(e, o, &LockOptions { regenerate: true, offline, update: vec![] }).map(drop),
        Err(err) => Err(err),
    }
}

fn lock_in(e: &Env, o: &Open, opts: &LockOptions) -> Result<LockResult> {
    let cat = e.manager.catalog(e.cancel, opts.offline)?;
    // With another toolchain, its rack.toml is no file of the project's, and is written with the rest.
    let manifests = || o.w.members.iter().map(|m| (member_path(&m.folder, MANIFEST_FILE), m.text.clone()));
    let (mut w, mut files) = (o.w.clone(), if o.p.is_with_another() { manifests().collect() } else { BTreeMap::new() });
    if !opts.update.is_empty() {
        let updates = parse_requirements(&opts.update)?;
        let here = o.here()?.folder.clone();
        (w, files) = changed(
            o,
            &mut |m| {
                let mut changed = false;
                for (name, minimum) in &updates {
                    let tables: Vec<_> = [&mut m.dependencies, &mut m.build_dependencies, &mut m.test_dependencies].into_iter().filter(|cans| cans.contains_key(name)).collect();
                    if tables.is_empty() {
                        return Err(Error::new(Code::InvalidArgument, format!("{name} is not a direct dependency: add it with `rack add {name}@{minimum}`")));
                    }
                    if o.w.by_name(name).is_none() {
                        check_release(&cat, name, minimum, &Running::for_user(&m.toolchain, &e.manager.host.platform()))?;
                    }
                    for cans in tables {
                        changed |= cans.insert(name.clone(), minimum.clone()).as_ref() != Some(minimum);
                    }
                }
                Ok(changed)
            },
            &|m| m.folder == here,
        )?;
    }
    let_proofs_know_constants(e, o, &mut w, &mut files)?;
    // Nothing of it runs, unless the compiler has to be asked: then it is checked whole first.
    let (toolchain_record, inst) = toolchain_for_lock(e, &cat, w.toolchain(), opts.offline, &|| {
        let inst = e.manager.hold_toolchain(w.toolchain())?;
        inst.verify_what_is_read(e.cancel)?;
        Ok(inst)
    })?;
    let result = lock_with(e, &o.p, &w, &cat, &toolchain_record, &inst, opts, files);
    inst.release()?;
    result
}

/// Turns const-eval on in each rack.toml that has no line for it. The compiler asks for it only where a constant cannot be computed without it. Where
/// that can, and a proof needs its value, nothing says so, and the proof may be another crate's. Set for a crate that has no use for it, it changes nothing.
/// `const-eval = false` stays, and a file that cannot be written is left as it is.
fn let_proofs_know_constants(e: &Env, o: &Open, w: &mut Workspace, files: &mut BTreeMap<String, Vec<u8>>) -> Result<()> {
    let (mut members, mut set, mut left) = (w.members.clone(), vec![], vec![]);
    for m in &mut members {
        let file = member_path(&m.folder, MANIFEST_FILE);
        if Manifest::says_const_eval(&m.text).map_err(|err| Error::wrap(Code::InvalidManifest, err, format!("{file} is invalid")))? {
            continue;
        }
        if std::fs::OpenOptions::new().write(true).open(o.p.dir.join(&file)).is_err() {
            left.push(file);
            continue;
        }
        m.manifest.const_eval = true;
        m.text = rack_project::edit_manifest(&m.text, &m.manifest)?;
        files.insert(file.clone(), m.text.clone());
        set.push(file);
    }
    const WHY: &str = "so that proofs know the values of its constants";
    if !set.is_empty() {
        e.progress.note(format!("wrote `const-eval = true` into {}, {WHY}: leave it there", set.join(", ")));
        *w = Workspace::new(w.listed, members)?;
    }
    if !left.is_empty() {
        e.progress.note(format!("{} cannot be written here. Write `const-eval = true` below its toolchain, {WHY}", left.join(", ")));
    }
    Ok(())
}

/// The toolchain that a new lock is made with and what it locks is then built with: active in the catalog, installed from its
/// archive, now if it was not, and checked whole.
pub(crate) fn lockable_toolchain(e: &Env, cat: &Catalog, id: &str, offline: bool) -> Result<(ToolchainRecord, Installed)> {
    toolchain_for_lock(e, cat, id, offline, &|| e.manager.use_toolchain(e.cancel, id))
}

/// The same, held and checked as `take` does.
fn toolchain_for_lock(e: &Env, cat: &Catalog, id: &str, offline: bool, take: &dyn Fn() -> Result<Installed>) -> Result<(ToolchainRecord, Installed)> {
    e.manager.allows(cat, id, Use::Fresh)?;
    let record = toolchain_record_of(cat, id).cloned().ok_or_else(|| Error::new(Code::Internal, format!("the catalog lists no toolchain {id}")))?;
    e.manager.ensure_installed(e.cancel, id, offline)?;
    let inst = take()?;
    let checked = archive_here(e, cat, id, &record.archive.sha256).and_then(|listed| {
        if inst.record.archive_sha256 == listed {
            return Ok(());
        }
        Err(Error::new(Code::Integrity, format!("installed toolchain {id} came from archive {}, but the catalog's is {listed}: reinstall it", inst.record.archive_sha256)).with("toolchain", id))
    });
    if let Err(why) = checked {
        inst.release()?;
        return Err(why);
    }
    Ok((record, inst))
}

/// The archive that toolchain `id` is installed from on this host. A lock names Linux's, which `linux` is, on
/// every platform; elsewhere it is the one that the platform list gives.
pub(crate) fn archive_here(e: &Env, cat: &Catalog, id: &str, linux: &str) -> Result<String> {
    let platform = e.manager.host.platform();
    if platform == rack_schema::LINUX_X86_64 {
        return Ok(linux.to_string());
    }
    Ok(cat.toolchain_file(id, &platform)?.archive.sha256.clone())
}

/// The digest of the installed toolchain's upstream inputs as a lock has it, which is Linux's on every
/// platform. Elsewhere the installed ones have to be those that the platform list gives.
pub(crate) fn locked_inputs(e: &Env, cat: &Catalog, inst: &Installed) -> Result<String> {
    let installed = rack_toolchain::upstream_inputs_sha256(&inst.dir, &inst.manifest)?;
    let platform = e.manager.host.platform();
    if platform == rack_schema::LINUX_X86_64 {
        return Ok(installed);
    }
    let listed = &cat.toolchain_file(&inst.id, &platform)?.upstream_inputs_sha256;
    if installed != *listed {
        return Err(Error::new(Code::Integrity, format!("installed toolchain {} has the upstream inputs {installed}, but the platform list gives {listed}: reinstall it", inst.id)).with("toolchain", &inst.id));
    }
    Ok(cat.toolchain_file(&inst.id, rack_schema::LINUX_X86_64)?.upstream_inputs_sha256.clone())
}

#[allow(clippy::too_many_arguments)]
fn lock_with(e: &Env, p: &Project, w: &Workspace, cat: &Catalog, toolchain_record: &ToolchainRecord, inst: &Installed, opts: &LockOptions, mut files: BTreeMap<String, Vec<u8>>) -> Result<LockResult> {
    let names = inst.names()?;
    for m in &w.members {
        if let Some(why) = names.clash(&m.manifest.name, false) {
            let file = member_path(&m.folder, MANIFEST_FILE);
            return Err(Error::new(Code::InvalidManifest, format!("{file}: name: {:?} {why} {}: give the project another name", m.manifest.name, inst.id)));
        }
        // A program is used by no other crate, and `rack install` leaves its tests out by itself.
        if m.manifest.kind == "lib" && !m.manifest.test_dependencies.is_empty() && !names.can_leave_tests_out {
            let why = rack_publish::no_test_dependencies(&inst.id);
            return Err(Error::new(Code::InvalidManifest, format!("{}: {why}. Select another with `rack toolchain use`", member_path(&m.folder, MANIFEST_FILE))).with("toolchain", &inst.id));
        }
    }
    for m in &w.members {
        if let Some(why) = rack_project::links_without_script(&m.manifest, rack_project::project_has_script(&p.dir.join(&m.folder))?) {
            let file = member_path(&m.folder, MANIFEST_FILE);
            return Err(Error::new(Code::InvalidManifest, format!("{file}: {why}")).with("file", file).with("field", rack_schema::LINKS));
        }
    }
    crate::scripts::check_toolchain(&p.dir, w, inst)?;
    for m in &w.members {
        if let Some((file, line)) = rack_project::project_calls_rust(&p.dir.join(&m.folder))? {
            let file = member_path(&m.folder, &file);
            return Err(Error::new(Code::InvalidManifest, format!("{file}:{line}: `extern \"Rust\"` calls a crate of Rust, which only rustc links, and rack has none: it links C, by `extern \"C\"`")).with("file", file).with("line", line as i64));
        }
    }
    let generated = p.read_generated(w, &inst.manifest, None)?;
    let states: Vec<_> = generated.iter().flat_map(|g| <[_; 2]>::from(g.states())).collect();
    let modified = rack_project::modified_files(&generated);
    let not_taken = authored::not_taken(p, w, &generated)?;
    match rack_project::decide_generated(&states, opts.regenerate) {
        GeneratedVerdict::Refuse => {
            let modified: Vec<String> = modified.into_iter().map(|(name, _)| name).collect();
            let refused = Error::new(
                Code::InvalidManifest,
                format!("{} was edited by hand: review the change, then run `rack lock --regenerate`, which keeps a copy and says where{}", modified.join(" and "), authored::told_of(&not_taken)),
            )
            .with("files", modified.join(","));
            return Err(authored::about(refused, &not_taken));
        }
        GeneratedVerdict::WriteWithBackup => {
            for (name, data) in modified {
                let backup = p.backup(&name, data)?;
                e.progress.note(format!("replacing hand-edited {name}; its copy is {}", backup.display()));
            }
            authored::tell(&e.progress, &not_taken);
        }
        GeneratedVerdict::Write => {}
    }
    for g in &generated {
        files.insert(member_path(&g.folder, MODULE_FILE), g.want_module.clone());
        files.insert(member_path(&g.folder, BUILD_FILE), g.want_build.clone());
    }
    for m in &w.members {
        if let Some(warning) = feature_warning(&m.manifest, &p.dir.join(&m.folder), &m.folder)? {
            e.progress.warning(warning);
        }
    }
    let st = e.staged(p, w, w.order.clone(), inst, vec![], files.clone());
    let resolved = resolve_lock(e, p, st, cat, toolchain_record, inst, (false, opts.offline), &|cans, given| p.read_generated(&Workspace { asked: given.clone(), ..w.clone() }, &inst.manifest, Some(cans)))?;
    let l = resolved.lock;
    resolved.held.release();
    for g in &resolved.generated {
        files.insert(member_path(&g.folder, BUILD_FILE), g.want_build.clone());
    }
    let step = e.progress.begin("write");
    let data = rack_project::encode_lock(&l)?;
    let sha = rack_project::sha256(&data);
    files.insert(LOCK_FILE.into(), data);
    p.commit(&files)?;
    step.done(LOCK_FILE);
    let platform = e.manager.host.platform();
    let running = Running::for_user(&l.toolchain_id, &platform);
    let others = l.cans.iter().filter(|c| !crate::proofs::proved_here(e, &inst.record.archive_sha256, &c.name, &l.cans));
    let checked_with: Vec<CheckedWith> = others.filter_map(|c| CheckedWith::of(cat, record_of(cat, &c.name, &c.version)?, &running)).collect();
    CheckedWith::notes(&checked_with, &l.toolchain_id).into_iter().for_each(|note| e.progress.note(note));
    Ok(LockResult { toolchain: l.toolchain_id.clone(), catalog_sequence: l.catalog_sequence, cans: refs(&l.cans), lock_sha256: sha, checked_with, not_taken })
}

/// What is said of a package whose code asks for a feature, by the first place that does, where its rack.toml names none: the compiler takes the
/// condition for false without a word. A build script may set such a condition itself.
fn feature_warning(m: &Manifest, dir: &Path, folder: &str) -> Result<Option<String>> {
    if !m.crate_features.is_empty() {
        return Ok(None);
    }
    let Some((file, line, name)) = rack_project::project_asks_for_feature(dir)? else { return Ok(None) };
    let script = rack_project::project_has_script(dir)?.then(|| std::fs::read(dir.join(rack_project::SCRIPT_FILE))).transpose().map_err(|e| Error::wrap(Code::Io, e, format!("cannot read {}", rack_project::SCRIPT_FILE)))?;
    if script.is_some_and(|text| String::from_utf8_lossy(&text).contains("rustc-cfg=feature")) {
        return Ok(None);
    }
    Ok(Some(format!("{}:{line}: `feature = \"{name}\"` is false here, and the code that needs it is left out, since {} names no features: `crate-features = [\"{name}\"]` there sets this one", member_path(folder, &file), member_path(folder, MANIFEST_FILE))))
}

/// What a resolution gives: the lock, its archives, the members' generated files, which name the cans below them that have foreign code, and what was
/// read of the cans.
pub(crate) struct Resolved {
    pub lock: Lock,
    pub held: Held,
    pub generated: Vec<Generated>,
    pub cans: Cans,
}

/// Gives the members' generated files, by the foreign code of the cans below them and what the compiler asked that each crate is given.
pub(crate) type Generate<'a> = &'a dyn Fn(&rack_project::CanCode, &BTreeMap<String, rack_project::Given>) -> Result<Vec<Generated>>;

/// Resolves what `st` stages from the latest catalog, fetches and checks the archives selected, and returns the lock with
/// the archives held. `for_a_can` says that it is what a can is prepared from, with a toolchain that was checked whole. `generate` gives the members'
/// generated files.
#[allow(clippy::too_many_arguments)]
pub(crate) fn resolve_lock(e: &Env, p: &Project, mut st: Staged, cat: &Catalog, toolchain_record: &ToolchainRecord, inst: &Installed, (for_a_can, offline): (bool, bool), generate: Generate) -> Result<Resolved> {
    let (roots, toolchain) = (st.roots(), st.workspace.toolchain().to_string());
    let catalogs = Catalogs { snapshot: &cat.parsed, latest: cat };
    let platform = e.manager.host.platform();
    // The registry publishes no can over one that it did not check with the same toolchain.
    let running = if for_a_can { Running::for_registry(&toolchain) } else { Running::for_user(&toolchain, &platform) };
    let step = e.progress.begin("resolve");
    let graph = rack_registry::select(&rack_registry::discover(catalogs, &running, &roots, Mode::ForNewLock)?, &roots)?;
    step.done(count_of(graph.len(), "can"));
    let (held, cans) = fetch_and_check(e, p, cat, &graph, offline)?;
    let locked = (|| {
        crate::links::check_owners(&st.workspace, &cans)?;
        // Which cans have foreign code, only their sources say, and a member's BUILD.bazel names them.
        st.releases = frozen_releases(&rack_registry::discover(catalogs, &running, &roots, Mode::ForFrozenLock)?);
        st.cas_dir = Some(held.dir.clone());
        let step = e.progress.begin("libraries");
        e.progress.working_on("asking the compiler which of Rattle's libraries each crate needs");
        let (ready, crates) = (Staged { expect: Some(graph.clone()), ..st.clone() }, st.workspace.unrolled(&st.top)?);
        // A can is prepared with the compiler's answer of now.
        let found = if for_a_can { asked(e.cancel, Runs::WhenNeeded { e, whole: true }, &ready, &crates, inst, &graph, &cans)? } else { asked_or_kept(e, &ready, &crates, inst, &graph, &cans)? };
        step.done(crate::asking::told(&found));
        for (name, why) in &found.unfinished {
            e.progress.note(format!("{name} does not compile yet, so it keeps the libraries that it had, with those asked for so far. Run `rack lock` again once it compiles. The compiler says: {why}"));
        }
        if !found.waiting.is_empty() {
            e.progress.note(format!("{} can be read in full only once a build script has run: the next build asks the compiler again", found.waiting.join(", ")));
        }
        if !found.unasked.is_empty() {
            e.progress.note(format!("{} may need more of Rattle's library than std, and toolchain {} cannot say what: if a build does not find a name such as `alloc`, select a newer one with `rack toolchain use`", found.unasked.join(", "), inst.id));
        }
        let generated = generate(&foreign_code_of(&cans), &found.given)?;
        let members = st.workspace.members.iter().zip(&generated).map(|(m, g)| {
            Ok(LockedMember {
                folder: m.folder.clone(),
                name: m.manifest.name.clone(),
                manifest_sha256: rack_project::manifest_sha256(&m.manifest)?,
                generated_module_sha256: rack_project::sha256(&g.want_module),
                generated_build_sha256: rack_project::sha256(&g.want_build),
            })
        });
        let members = members.collect::<Result<_>>()?;
        Ok((Lock {
            members,
            registry_id: cat.parsed.registry_id.clone(),
            catalog_sequence: cat.parsed.sequence,
            catalog_payload_sha256: rack_trust::payload_hash(&cat.payload),
            toolchain_id: toolchain.clone(),
            toolchain_archive_sha256: toolchain_record.archive.sha256.clone(),
            bazel_version: inst.manifest.bazel_version.clone(),
            cans: graph.clone(),
            upstream_inputs_sha256: locked_inputs(e, cat, inst)?,
        }, generated))
    })();
    match locked {
        Ok((lock, generated)) => Ok(Resolved { lock, held, generated, cans }),
        Err(err) => {
            held.release();
            Err(err)
        }
    }
}

pub(crate) fn toolchain_record_of<'a>(cat: &'a Catalog, id: &str) -> Option<&'a ToolchainRecord> {
    cat.parsed.toolchains.iter().find(|r| r.id == id)
}

pub(crate) fn record_of<'a>(cat: &'a Catalog, name: &str, version: &str) -> Option<&'a CanRecord> {
    cat.parsed.cans.iter().find(|r| r.name == name && rack_schema::version::names_release(version, &r.version))
}

/// A frozen discovery's releases, none marked yanked: a release yanked since the lock stays
/// usable for it (F15).
pub(crate) fn frozen_releases(d: &rack_registry::Discovery) -> Vec<Release> {
    d.releases.values().map(|r| Release { record: r.clone(), yanked: false }).collect()
}

/// Makes sure each can of the graph is cached, fetching it unless offline, checks each
/// archive against its signed record, and holds them for the operation. It returns what it read of each.
pub(crate) fn fetch_and_check(e: &Env, p: &Project, cat: &Catalog, graph: &[LockedCan], offline: bool) -> Result<(Held, Cans)> {
    let step = e.progress.begin("cans");
    let mut facts = Cans::new();
    let cas = e.manager.cache();
    let mut sizes = BTreeMap::new();
    for can in graph {
        let key = rack_registry::key(&can.name, &can.version);
        let Some(r) = record_of(cat, &can.name, &can.version) else {
            return Err(Error::new(Code::Integrity, format!("the catalog lists no {key}")));
        };
        if r.archive.sha256 != can.archive_sha256 {
            return Err(Error::new(Code::Integrity, format!("rack.lock gives {key} the archive {}, but its signed record says {}", can.archive_sha256, r.archive.sha256))
                .with("can", key.clone()));
        }
        let size = r.archive.size_bytes as u64;
        match cas.open(&r.archive.sha256, size) {
            Ok(_) => {} // Already cached, and checked by open: nothing to fetch.
            Err(err) if offline => {
                if err.code == Code::CacheMiss {
                    return Err(Error::new(Code::CacheMiss, format!("{key} is not cached: run `rack fetch` online first")).with("can", key.clone()));
                }
                return Err(err);
            }
            Err(err) if err.code != Code::CacheMiss && err.code != Code::Integrity => return Err(err),
            Err(_) => {
                e.manager.cache().telling(&e.progress, format!("fetching {key}")).fetch(e.cancel, &e.manager.archive_policy, &e.manager.root.can_url(&r.archive.url), &r.archive.sha256, size)?;
            }
        }
        let f = cas.open(&r.archive.sha256, size)?;
        facts.insert(r.name.clone(), check_can_archive(f, r, &p.state(""))?);
        sizes.insert(r.archive.sha256.clone(), size);
    }
    let held = cas.hold(&sizes)?;
    step.done(count_of(graph.len(), "can"));
    Ok((held, facts))
}
