//! The consumer commands that edit and lock a project: add, remove, sdk use, lock and update.

use std::collections::BTreeMap;
use std::path::Path;
use std::time::Duration;

use rack_bazel::{Limits, Sandbox};
use rack_failure::{Code, Error, Result};
use rack_project::{BUILD_FILE, GeneratedState, GeneratedVerdict, LOCK_FILE, MANIFEST_FILE, MODULE_FILE, Project};
use rack_registry::{Catalogs, Mode, Release};
use rack_schema::{Lock, LockedPackage, Manifest, PackageRecord, SdkRecord};
use rack_sdk::{Installed, Manager, Progress};
use rack_transport::{Cancel, Held};
use rack_trust::{Catalog, Use};

use crate::archive::check_package_archive;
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

    pub(crate) fn staged(&self, p: &Project, m: &Manifest, inst: &Installed, releases: Vec<Release>, overrides: BTreeMap<String, Vec<u8>>) -> Staged {
        Staged {
            project: p.dir.clone(),
            manifest: m.clone(),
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


/// One locked package in a result.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PackageRef {
    pub name: String,
    pub version: String,
    pub sha256: String,
}

pub(crate) fn refs(ps: &[LockedPackage]) -> Vec<PackageRef> {
    ps.iter().map(|p| PackageRef { name: p.name.clone(), version: p.version.clone(), sha256: p.archive_sha256.clone() }).collect()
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
    let bad = || Error::new(Code::InvalidArgument, format!("{} is not NAME@MINIMUM, a package name (rt_...) and a canonical version", rack_publish::go_quote(s)));
    let Some((name, minimum)) = s.split_once('@') else {
        return Err(bad());
    };
    let m = Manifest { name: "x".into(), kind: "bin".into(), version: "0.0.0".into(), sdk: "0.0.0".into(), dependencies: [(name.to_string(), minimum.to_string())].into() };
    rack_project::encode_manifest(&m).map_err(|_| bad())?;
    Ok((name.to_string(), minimum.to_string()))
}

/// Go's %v of a list of strings: [a b c].
pub(crate) fn go_list(items: &[String]) -> String {
    format!("[{}]", items.join(" "))
}

/// Checks that the release name@minimum exists, is active and was checked with the SDK (rack add
/// and rack update).
fn check_release(cat: &Catalog, name: &str, minimum: &str, sdk_id: &str) -> Result<()> {
    cat.use_package(name, minimum, Use::Fresh)?;
    let Some(r) = record_of(cat, name, minimum) else {
        return Err(Error::new(Code::Internal, format!("the catalog lists {name}@{minimum} twice over")));
    };
    if r.supported_sdks.iter().any(|id| id == sdk_id) {
        return Ok(());
    }
    Err(Error::new(Code::Resolution, format!("{name}@{minimum} was not checked with SDK {sdk_id} (it supports {})", go_list(&r.supported_sdks)))
        .with("package", format!("{name}@{minimum}"))
        .with("sdk", sdk_id))
}

/// Whether the project's lock no longer matches manifest `m`.
fn lock_stale(p: &Project, m: &Manifest) -> Result<bool> {
    let Ok(Some((l, _))) = rack_project::read_lock(&p.dir) else {
        return Ok(true);
    };
    Ok(l.manifest_sha256 != rack_project::manifest_sha256(m)? || l.sdk_id != m.sdk)
}

/// Changes the manifest under the project's lock and commits it alone; it resolves nothing.
fn edit_manifest(e: &Env, dir: &Path, change: &mut dyn FnMut(&mut Manifest) -> Result<bool>) -> Result<(Manifest, bool)> {
    let p = Project::open(dir, e.lock_wait)?;
    let result = (|| {
        let mut m = rack_project::read_manifest(&p.dir)?;
        if change(&mut m)? {
            let data = rack_project::encode_manifest(&m)?;
            p.commit(&[(MANIFEST_FILE.to_string(), data)].into())?;
        }
        let stale = lock_stale(&p, &m)?;
        Ok((m, stale))
    })();
    p.close()?;
    result
}

/// Makes name@minimum a direct dependency (rack add): the release must exist, be active and have
/// been checked with the project's SDK. The same minimum again changes nothing; another replaces
/// it.
pub fn add(e: &Env, dir: &Path, requirement: &str) -> Result<AddResult> {
    let (name, minimum) = parse_requirement(requirement)?;
    let cat = e.manager.catalog(e.cancel, false)?;
    let (_, stale) = edit_manifest(e, dir, &mut |m| {
        if name == m.name {
            return Err(Error::new(Code::InvalidArgument, format!("{name} is the project itself")));
        }
        if m.dependencies.get(&name) == Some(&minimum) {
            return Ok(false);
        }
        check_release(&cat, &name, &minimum, &m.sdk)?;
        if !m.dependencies.contains_key(&name) && m.dependencies.len() == rack_schema::MAX_DIRECT_DEPS {
            return Err(Error::new(Code::InvalidManifest, format!("rack.json already has {} direct dependencies, the most it may", rack_schema::MAX_DIRECT_DEPS)));
        }
        m.dependencies.insert(name.clone(), minimum.clone());
        Ok(true)
    })?;
    Ok(AddResult { name, minimum, lock_stale: stale })
}

/// Removes a direct dependency (rack remove); a missing one changes nothing. Transitive packages
/// leave the graph at the next lock.
pub fn remove(e: &Env, dir: &Path, name: &str) -> Result<RemoveResult> {
    if parse_requirement(&format!("{name}@0.0.0")).is_err() {
        return Err(Error::new(Code::InvalidArgument, format!("{} is not a package name", rack_publish::go_quote(name))));
    }
    let mut removed = false;
    let (_, stale) = edit_manifest(e, dir, &mut |m| {
        removed = m.dependencies.remove(name).is_some();
        Ok(removed)
    })?;
    Ok(RemoveResult { name: name.into(), removed, lock_stale: stale })
}

/// Sets the project's SDK (rack sdk use): it must be installed and active in the latest catalog.
/// Nothing else changes.
pub fn use_sdk(e: &Env, dir: &Path, id: &str) -> Result<UseResult> {
    rack_schema::check_version_string(id).map_err(|err| Error::wrap(Code::InvalidArgument, err, format!("{} is not an SDK id", rack_publish::go_quote(id))))?;
    let cat = e.manager.catalog(e.cancel, false)?;
    cat.use_sdk(id, Use::Fresh)?;
    e.manager.use_sdk(id)?.release()?;
    let (_, stale) = edit_manifest(e, dir, &mut |m| {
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
    pub packages: Vec<PackageRef>,
    pub lock_sha256: String,
}

/// Resolves the manifest's graph from the latest authenticated catalog through Bazel and writes
/// rack.lock with the generated files (section 8.2): the requested releases are discovered and
/// checked, Bazel's MVS selects, the selection is validated, the selected archives are fetched
/// and checked, resolution runs again on the frozen inputs and must agree, and only then are the
/// lock and generated files committed together. Any failure leaves the project's files as they
/// were.
pub fn lock(e: &Env, dir: &Path, opts: &LockOptions) -> Result<LockResult> {
    let p = Project::open(dir, e.lock_wait)?;
    let result = lock_in(e, &p, opts);
    p.close()?;
    result
}

fn lock_in(e: &Env, p: &Project, opts: &LockOptions) -> Result<LockResult> {
    let mut m = rack_project::read_manifest(&p.dir)?;
    let cat = e.manager.catalog(e.cancel, false)?;
    let mut files: BTreeMap<String, Vec<u8>> = BTreeMap::new();
    if let Some(update) = &opts.update {
        let (name, minimum) = parse_requirement(update)?;
        if !m.dependencies.contains_key(&name) {
            return Err(Error::new(Code::InvalidArgument, format!("{name} is not a direct dependency: add it with `rack add {update}`")));
        }
        check_release(&cat, &name, &minimum, &m.sdk)?;
        m.dependencies.insert(name, minimum);
        files.insert(MANIFEST_FILE.into(), rack_project::encode_manifest(&m)?);
    }
    cat.use_sdk(&m.sdk, Use::Fresh)?;
    let sdk_record = sdk_record_of(&cat, &m.sdk).cloned().ok_or_else(|| Error::new(Code::Internal, format!("the catalog lists no SDK {}", m.sdk)))?;
    let inst = e.manager.use_sdk(&m.sdk)?;
    let result = lock_with(e, p, &m, &cat, &sdk_record, &inst, opts, files);
    inst.release()?;
    result
}

#[allow(clippy::too_many_arguments)]
fn lock_with(e: &Env, p: &Project, m: &Manifest, cat: &Catalog, sdk_record: &SdkRecord, inst: &Installed, opts: &LockOptions, mut files: BTreeMap<String, Vec<u8>>) -> Result<LockResult> {
    if inst.record.archive_sha256 != sdk_record.archive.sha256 {
        return Err(Error::new(
            Code::Integrity,
            format!("installed SDK {} came from archive {}, but the catalog's is {}: reinstall it", m.sdk, inst.record.archive_sha256, sdk_record.archive.sha256),
        )
        .with("sdk", m.sdk.clone()));
    }
    let g = p.read_generated(m, &inst.manifest)?;
    let (module, build) = g.states();
    match rack_project::decide_generated(module, build, opts.regenerate) {
        GeneratedVerdict::Refuse => {
            let modified = g.modified();
            return Err(Error::new(
                Code::InvalidManifest,
                format!("{} was edited by hand: review the change, then run `rack lock --regenerate`, which keeps a copy in {}", modified.join(" and "), rack_project::REPORTS_DIR),
            )
            .with("files", modified.join(",")));
        }
        GeneratedVerdict::WriteWithBackup => {
            for (name, data, want) in [(BUILD_FILE, &g.build, &g.want_build), (MODULE_FILE, &g.module, &g.want_module)] {
                if let Some(data) = data
                    && rack_project::classify_generated(Some(data), want) == GeneratedState::Modified
                {
                    let backup = p.backup(name, data)?;
                    e.say(&format!("replacing hand-edited {name}; its copy is {}", backup.display()));
                }
            }
        }
        GeneratedVerdict::Write => {}
    }
    files.insert(MODULE_FILE.into(), g.want_module.clone());
    files.insert(BUILD_FILE.into(), g.want_build.clone());

    let d = rack_registry::discover(Catalogs { snapshot: &cat.parsed, latest: cat }, &m.sdk, &m.dependencies, Mode::ForNewLock)?;
    let s = (e.sandbox)()?;
    let mut st = e.staged(p, m, inst, d.exposed(cat), files.clone());
    e.say(&format!("resolving the graph of {} with Bazel", m.name));
    let first = resolve(e.cancel, &s, &st)?;
    let held = fetch_and_check(e, p, cat, &first.graph, false)?;
    let result = (|| {
        // Again, from the frozen inputs, as every later build resolves.
        let frozen = rack_registry::discover(Catalogs { snapshot: &cat.parsed, latest: cat }, &m.sdk, &m.dependencies, Mode::ForFrozenLock)?;
        st.releases = frozen_releases(&frozen);
        st.cas_dir = Some(held.dir.clone());
        let again = resolve(e.cancel, &s, &st)?;
        if !same_graph(&first.graph, &again.graph) {
            return Err(Error::new(Code::Resolution, "Bazel resolved the frozen inputs to another graph than the first resolution"));
        }
        let l = Lock {
            manifest_sha256: rack_project::manifest_sha256(m)?,
            registry_id: cat.parsed.registry_id.clone(),
            catalog_sequence: cat.parsed.sequence,
            catalog_payload_sha256: rack_trust::payload_hash(&cat.payload),
            sdk_id: m.sdk.clone(),
            sdk_archive_sha256: sdk_record.archive.sha256.clone(),
            bazel_version: inst.manifest.bazel_version.clone(),
            packages: first.graph.clone(),
            upstream_inputs_sha256: rack_sdk::upstream_inputs_sha256(&inst.dir, &inst.manifest)?,
            generated_module_sha256: rack_project::sha256(&g.want_module),
            generated_build_sha256: rack_project::sha256(&g.want_build),
        };
        let data = rack_project::encode_lock(&l)?;
        let sha = rack_project::sha256(&data);
        files.insert(LOCK_FILE.into(), data);
        p.commit(&files)?;
        Ok(LockResult { sdk: m.sdk.clone(), catalog_sequence: l.catalog_sequence, packages: refs(&l.packages), lock_sha256: sha })
    })();
    held.release();
    result
}

pub(crate) fn sdk_record_of<'a>(cat: &'a Catalog, id: &str) -> Option<&'a SdkRecord> {
    cat.parsed.sdks.iter().find(|r| r.id == id)
}

pub(crate) fn record_of<'a>(cat: &'a Catalog, name: &str, version: &str) -> Option<&'a PackageRecord> {
    cat.parsed.packages.iter().find(|r| r.name == name && r.version == version)
}

/// A frozen discovery's releases, none marked yanked: a release yanked since the lock stays
/// usable for it (F15).
pub(crate) fn frozen_releases(d: &rack_registry::Discovery) -> Vec<Release> {
    d.releases.values().map(|r| Release { record: r.clone(), yanked: false }).collect()
}

/// Makes sure each package of the graph is cached, fetching it unless offline, checks each
/// archive against its signed record, and holds them for the operation.
pub(crate) fn fetch_and_check(e: &Env, p: &Project, cat: &Catalog, graph: &[LockedPackage], offline: bool) -> Result<Held> {
    let cas = e.manager.cache();
    let mut sizes = BTreeMap::new();
    for pkg in graph {
        let key = rack_registry::key(&pkg.name, &pkg.version);
        let Some(r) = record_of(cat, &pkg.name, &pkg.version) else {
            return Err(Error::new(Code::Integrity, format!("the catalog lists no {key}")));
        };
        if r.archive.sha256 != pkg.archive_sha256 {
            return Err(Error::new(Code::Integrity, format!("rack.lock gives {key} the archive {}, but its signed record says {}", pkg.archive_sha256, r.archive.sha256))
                .with("package", key.clone()));
        }
        let size = r.archive.size_bytes as u64;
        match cas.open(&r.archive.sha256, size) {
            Ok(_) => {} // Already cached, and checked by open: nothing to fetch.
            Err(err) if offline => {
                if err.code == Code::CacheMiss {
                    return Err(Error::new(Code::CacheMiss, format!("{key} is not cached: run `rack fetch` online first")).with("package", key.clone()));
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
        check_package_archive(f, r, &p.state(""))?;
        sizes.insert(r.archive.sha256.clone(), size);
    }
    cas.hold(&sizes)
}
