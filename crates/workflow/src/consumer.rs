//! The consumer commands that edit and lock a project: add, remove, sdk use, lock and update.

use std::collections::BTreeMap;
use std::path::Path;
use std::time::Duration;

use rack_bazel::{Limits, Sandbox};
use rack_failure::{Code, Error, Result};
use rack_project::{BUILD_FILE, Generated, GeneratedVerdict, LOCK_FILE, MANIFEST_FILE, MODULE_FILE, Member, Project, Workspace, member_path};
use rack_registry::{Catalogs, Mode, Release};
use rack_schema::{Lock, LockedCan, LockedMember, Manifest, CanRecord, SdkRecord};
use rack_sdk::{Installed, Manager, Progress};
use rack_transport::{Cancel, Held};
use rack_trust::{Catalog, Use};

use crate::archive::check_can_archive;
use crate::pick::Open;
use crate::staged::{Staged, resolve, same_graph};

/// What the consumer commands run with: the user's SDK store and trust state, the sandbox, and
/// Bazel's sizing.
pub struct Env<'a> {
    pub manager: &'a Manager,
    /// Makes the sandbox; it fails closed on an unsupported host.
    pub sandbox: &'a dyn Fn() -> Result<Sandbox>,
    /// Bazel's sizing; `limits` bound a build or test, and `run_limits` a program's run
    /// (section 11, N10).
    pub jobs: i32,
    pub memory_mb: i64,
    pub limits: Limits,
    pub run_limits: Limits,
    /// Receives one line per step, and warnings.
    pub progress: Option<Progress>,
    /// Bounds the wait for another operation on the project.
    pub lock_wait: Duration,
    pub cancel: &'a Cancel,
}

impl Env<'_> {
    pub(crate) fn say(&self, line: &str) {
        if let Some(p) = &self.progress
            && let Ok(mut w) = p.lock()
        {
            let _ = writeln!(w, "rack: {line}");
        }
    }

    pub(crate) fn staged(&self, p: &Project, w: &Workspace, targets: Vec<String>, inst: &Installed, releases: Vec<Release>, overrides: BTreeMap<String, Vec<u8>>) -> Staged {
        Staged {
            top: p.dir.clone(),
            state: p.state(""),
            workspace: w.clone(),
            targets,
            sdk_dir: inst.dir.clone(),
            sdk: inst.manifest.clone(),
            releases,
            cas_dir: None,
            jobs: self.jobs,
            memory_mb: self.memory_mb,
            limits: self.limits,
            overrides,
            expect: None,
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
    pub name: String,
    pub minimum: String,
    pub lock_stale: bool,
}

/// rack remove's result.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RemoveResult {
    pub name: String,
    pub removed: bool,
    pub lock_stale: bool,
}

/// rack sdk use's result.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UseResult {
    pub id: String,
    pub lock_stale: bool,
}

/// Reads NAME@MINIMUM.
pub fn parse_requirement(s: &str) -> Result<(String, String)> {
    let bad = || Error::new(Code::InvalidArgument, format!("{} is not NAME@MINIMUM, a can's name and a canonical version", rack_publish::go_quote(s)));
    let Some((name, minimum)) = s.split_once('@') else {
        return Err(bad());
    };
    let mut m = Manifest::new("x", "bin", "0.0.0", "0.0.0");
    m.dependencies.insert(name.to_string(), minimum.to_string());
    m.check().map_err(|_| bad())?;
    Ok((name.to_string(), minimum.to_string()))
}

/// Go's %v of a list of strings: [a b c].
pub(crate) fn go_list(items: &[String]) -> String {
    format!("[{}]", items.join(" "))
}

/// Checks that the release name@minimum exists, is active and was checked with the SDK (rack add
/// and rack update).
fn check_release(cat: &Catalog, name: &str, minimum: &str, sdk_id: &str) -> Result<()> {
    cat.use_can(name, minimum, Use::Fresh)?;
    let Some(r) = record_of(cat, name, minimum) else {
        return Err(Error::new(Code::Internal, format!("the catalog lists {name}@{minimum} twice over")));
    };
    if r.supported_sdks.iter().any(|id| id == sdk_id) {
        return Ok(());
    }
    Err(Error::new(Code::Resolution, format!("{name}@{minimum} was not checked with SDK {sdk_id} (it supports {})", go_list(&r.supported_sdks)))
        .with("can", format!("{name}@{minimum}"))
        .with("sdk", sdk_id))
}

/// Whether the lock no longer matches the members' manifests.
fn lock_stale(p: &Project, w: &Workspace) -> Result<bool> {
    let Ok(Some((l, _))) = rack_project::read_lock(&p.dir) else {
        return Ok(true);
    };
    for m in &w.members {
        let locked = l.members.iter().find(|k| k.folder == m.folder && k.name == m.manifest.name);
        if locked.is_none_or(|k| rack_project::manifest_sha256(&m.manifest).map_or(true, |sha| k.manifest_sha256 != sha)) {
            return Ok(true);
        }
    }
    Ok(l.members.len() != w.members.len() || l.sdk_id != w.sdk())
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
    let o = Open::at(dir, e.lock_wait)?;
    let result = (|| {
        let here = if all { None } else { Some(o.here()?.folder.clone()) };
        let (w, files) = changed(&o, &mut |m| change(&o, m), &|m| here.as_ref().is_none_or(|h| *h == m.folder))?;
        o.p.commit(&files)?;
        lock_stale(&o.p, &w)
    })();
    o.p.close()?;
    result
}

/// Makes name@minimum a direct dependency (rack add): the release must exist, be active and have
/// been checked with the project's SDK, or `name` be another member of the workspace, whose
/// version gives it. The same minimum again changes nothing; another replaces it.
pub fn add(e: &Env, dir: &Path, requirement: &str) -> Result<AddResult> {
    let (name, minimum) = parse_requirement(requirement)?;
    let stale = edit_manifests(e, dir, false, &mut |o, m| {
        if name == m.name {
            return Err(Error::new(Code::InvalidArgument, format!("{name} is the project itself")));
        }
        if m.dependencies.get(&name) == Some(&minimum) {
            return Ok(false);
        }
        if o.w.by_name(&name).is_none() {
            check_release(&e.manager.catalog(e.cancel, false)?, &name, &minimum, &m.sdk)?;
        }
        m.dependencies.insert(name.clone(), minimum.clone());
        Ok(true)
    })?;
    Ok(AddResult { name, minimum, lock_stale: stale })
}

/// Removes a direct dependency (rack remove); a missing one changes nothing. Transitive cans
/// leave the graph at the next lock.
pub fn remove(e: &Env, dir: &Path, name: &str) -> Result<RemoveResult> {
    if parse_requirement(&format!("{name}@0.0.0")).is_err() {
        return Err(Error::new(Code::InvalidArgument, format!("{} is not a can's name", rack_publish::go_quote(name))));
    }
    let mut removed = false;
    let stale = edit_manifests(e, dir, false, &mut |_, m| {
        removed = m.dependencies.remove(name).is_some();
        Ok(removed)
    })?;
    Ok(RemoveResult { name: name.into(), removed, lock_stale: stale })
}

/// Sets the project's SDK, or that of every member of its workspace, which share one (rack sdk
/// use): it must be installed and active in the latest catalog. Nothing else changes.
pub fn use_sdk(e: &Env, dir: &Path, id: &str) -> Result<UseResult> {
    rack_schema::check_version_string(id).map_err(|err| Error::wrap(Code::InvalidArgument, err, format!("{} is not an SDK id", rack_publish::go_quote(id))))?;
    let cat = e.manager.catalog(e.cancel, false)?;
    cat.use_sdk(id, Use::Fresh)?;
    e.manager.use_sdk(id)?.release()?;
    let stale = edit_manifests(e, dir, true, &mut |_, m| {
        if m.sdk == id {
            return Ok(false);
        }
        m.sdk = id.into();
        Ok(true)
    })?;
    Ok(UseResult { id: id.into(), lock_stale: stale })
}

/// rack lock's and rack update's options.
#[derive(Debug, Clone, Default)]
pub struct LockOptions {
    /// Allows replacing hand-edited generated files.
    pub regenerate: bool,
    /// When set, NAME@MINIMUM: an existing direct dependency's new minimum, changed and locked
    /// in one transaction (rack update).
    pub update: Option<String>,
}

/// rack lock's result.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LockResult {
    pub sdk: String,
    pub catalog_sequence: i64,
    pub cans: Vec<CanRef>,
    pub lock_sha256: String,
}

/// Resolves the graph of the project, or of all the members of its workspace together, from the
/// latest authenticated catalog through Bazel and writes rack.lock with the generated files
/// (section 8.2): the requested releases are discovered and checked, Bazel's MVS selects, the
/// selection is validated, the selected archives are fetched and checked, resolution runs again on
/// the frozen inputs and must agree, and only then are the lock and generated files committed
/// together. Any failure leaves the files as they were.
pub fn lock(e: &Env, dir: &Path, opts: &LockOptions) -> Result<LockResult> {
    let o = Open::at(dir, e.lock_wait)?;
    let result = lock_in(e, &o, opts);
    o.p.close()?;
    result
}

fn lock_in(e: &Env, o: &Open, opts: &LockOptions) -> Result<LockResult> {
    let cat = e.manager.catalog(e.cancel, false)?;
    let (mut w, mut files) = (o.w.clone(), BTreeMap::new());
    if let Some(update) = &opts.update {
        let (name, minimum) = parse_requirement(update)?;
        let here = o.here()?.folder.clone();
        (w, files) = changed(
            o,
            &mut |m| {
                if !m.dependencies.contains_key(&name) {
                    return Err(Error::new(Code::InvalidArgument, format!("{name} is not a direct dependency: add it with `rack add {update}`")));
                }
                if o.w.by_name(&name).is_none() {
                    check_release(&cat, &name, &minimum, &m.sdk)?;
                }
                Ok(m.dependencies.insert(name.clone(), minimum.clone()) != Some(minimum.clone()))
            },
            &|m| m.folder == here,
        )?;
    }
    let (sdk_record, inst) = lockable_sdk(e, &cat, w.sdk())?;
    let result = lock_with(e, &o.p, &w, &cat, &sdk_record, &inst, opts, files);
    inst.release()?;
    result
}

/// The SDK a new lock is made with: active in the catalog, and installed from its archive.
pub(crate) fn lockable_sdk(e: &Env, cat: &Catalog, id: &str) -> Result<(SdkRecord, Installed)> {
    cat.use_sdk(id, Use::Fresh)?;
    let record = sdk_record_of(cat, id).cloned().ok_or_else(|| Error::new(Code::Internal, format!("the catalog lists no SDK {id}")))?;
    let inst = e.manager.use_sdk(id)?;
    if inst.record.archive_sha256 != record.archive.sha256 {
        let why = Error::new(
            Code::Integrity,
            format!("installed SDK {id} came from archive {}, but the catalog's is {}: reinstall it", inst.record.archive_sha256, record.archive.sha256),
        );
        inst.release()?;
        return Err(why.with("sdk", id));
    }
    Ok((record, inst))
}

#[allow(clippy::too_many_arguments)]
fn lock_with(e: &Env, p: &Project, w: &Workspace, cat: &Catalog, sdk_record: &SdkRecord, inst: &Installed, opts: &LockOptions, mut files: BTreeMap<String, Vec<u8>>) -> Result<LockResult> {
    let names = inst.names()?;
    for m in &w.members {
        if let Some(why) = names.clash(&m.manifest.name, false) {
            let file = member_path(&m.folder, MANIFEST_FILE);
            return Err(Error::new(Code::InvalidManifest, format!("{file}: name: {:?} {why} {}: give the project another name", m.manifest.name, inst.id)));
        }
    }
    let generated = p.read_generated(w, &inst.manifest)?;
    let states: Vec<_> = generated.iter().flat_map(|g| <[_; 2]>::from(g.states())).collect();
    let modified = rack_project::modified_files(&generated);
    match rack_project::decide_generated(&states, opts.regenerate) {
        GeneratedVerdict::Refuse => {
            let modified: Vec<String> = modified.into_iter().map(|(name, _)| name).collect();
            return Err(Error::new(
                Code::InvalidManifest,
                format!("{} was edited by hand: review the change, then run `rack lock --regenerate`, which keeps a copy in {}", modified.join(" and "), rack_project::REPORTS_DIR),
            )
            .with("files", modified.join(",")));
        }
        GeneratedVerdict::WriteWithBackup => {
            for (name, data) in modified {
                let backup = p.backup(&name, data)?;
                e.say(&format!("replacing hand-edited {name}; its copy is {}", backup.display()));
            }
        }
        GeneratedVerdict::Write => {}
    }
    for g in &generated {
        files.insert(member_path(&g.folder, MODULE_FILE), g.want_module.clone());
        files.insert(member_path(&g.folder, BUILD_FILE), g.want_build.clone());
    }
    let what = if w.listed { "the workspace".to_string() } else { w.members[0].manifest.name.clone() };
    e.say(&format!("resolving the graph of {what} with Bazel"));
    let st = e.staged(p, w, w.order.clone(), inst, vec![], files.clone());
    let (l, held) = resolve_lock(e, p, st, cat, sdk_record, inst, &generated)?;
    held.release();
    let data = rack_project::encode_lock(&l)?;
    let sha = rack_project::sha256(&data);
    files.insert(LOCK_FILE.into(), data);
    p.commit(&files)?;
    Ok(LockResult { sdk: l.sdk_id.clone(), catalog_sequence: l.catalog_sequence, cans: refs(&l.cans), lock_sha256: sha })
}

/// Resolves what `st` stages from the latest catalog, fetches and checks the archives selected,
/// resolves again from the frozen inputs, as every later build does, and returns the lock with the
/// archives held. `generated` are the members' generated files.
pub(crate) fn resolve_lock(e: &Env, p: &Project, mut st: Staged, cat: &Catalog, sdk_record: &SdkRecord, inst: &Installed, generated: &[Generated]) -> Result<(Lock, Held)> {
    let (roots, sdk) = (st.roots(), st.workspace.sdk().to_string());
    let catalogs = Catalogs { snapshot: &cat.parsed, latest: cat };
    st.releases = rack_registry::discover(catalogs, &sdk, &roots, Mode::ForNewLock)?.exposed(cat);
    let s = (e.sandbox)()?;
    let first = resolve(e.cancel, &s, &st)?;
    let held = fetch_and_check(e, p, cat, &first.graph, false)?;
    let locked = (|| {
        st.releases = frozen_releases(&rack_registry::discover(catalogs, &sdk, &roots, Mode::ForFrozenLock)?);
        st.cas_dir = Some(held.dir.clone());
        let again = resolve(e.cancel, &s, &st)?;
        if !same_graph(&first.graph, &again.graph) {
            return Err(Error::new(Code::Resolution, "Bazel resolved the frozen inputs to another graph than the first resolution"));
        }
        let members = st.workspace.members.iter().zip(generated).map(|(m, g)| {
            Ok(LockedMember {
                folder: m.folder.clone(),
                name: m.manifest.name.clone(),
                manifest_sha256: rack_project::manifest_sha256(&m.manifest)?,
                generated_module_sha256: rack_project::sha256(&g.want_module),
                generated_build_sha256: rack_project::sha256(&g.want_build),
            })
        });
        Ok(Lock {
            members: members.collect::<Result<_>>()?,
            registry_id: cat.parsed.registry_id.clone(),
            catalog_sequence: cat.parsed.sequence,
            catalog_payload_sha256: rack_trust::payload_hash(&cat.payload),
            sdk_id: sdk.clone(),
            sdk_archive_sha256: sdk_record.archive.sha256.clone(),
            bazel_version: inst.manifest.bazel_version.clone(),
            cans: first.graph.clone(),
            upstream_inputs_sha256: rack_sdk::upstream_inputs_sha256(&inst.dir, &inst.manifest)?,
        })
    })();
    match locked {
        Ok(l) => Ok((l, held)),
        Err(err) => {
            held.release();
            Err(err)
        }
    }
}

pub(crate) fn sdk_record_of<'a>(cat: &'a Catalog, id: &str) -> Option<&'a SdkRecord> {
    cat.parsed.sdks.iter().find(|r| r.id == id)
}

pub(crate) fn record_of<'a>(cat: &'a Catalog, name: &str, version: &str) -> Option<&'a CanRecord> {
    cat.parsed.cans.iter().find(|r| r.name == name && r.version == version)
}

/// A frozen discovery's releases, none marked yanked: a release yanked since the lock stays
/// usable for it (F15).
pub(crate) fn frozen_releases(d: &rack_registry::Discovery) -> Vec<Release> {
    d.releases.values().map(|r| Release { record: r.clone(), yanked: false }).collect()
}

/// Makes sure each can of the graph is cached, fetching it unless offline, checks each
/// archive against its signed record, and holds them for the operation.
pub(crate) fn fetch_and_check(e: &Env, p: &Project, cat: &Catalog, graph: &[LockedCan], offline: bool) -> Result<Held> {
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
                e.say(&format!("fetching {key}"));
                cas.fetch(e.cancel, &e.manager.archive_policy, &r.archive.url, &r.archive.sha256, size)?;
            }
        }
        let f = cas.open(&r.archive.sha256, size)?;
        check_can_archive(f, r, &p.state(""))?;
        sizes.insert(r.archive.sha256.clone(), size);
    }
    cas.hold(&sizes)
}
