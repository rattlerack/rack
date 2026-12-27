//! The maintainer's checked build of a reviewed candidate (sections 8.5, F14 and S06).

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

use rack_failure::{Code, Error, Result};
use rack_project::{MANIFEST_FILE, MODULE_FILE};
use rack_registry::{Catalogs, Mode, Release};
use rack_schema::{Archive, LockedCan, CanRecord, Manifest, ProofReport, ProofReportToolchain, ProofReportStep, ToolchainManifest, Time};
use rack_transport::{Cancel, Cas, Policy};
use rack_trust::Catalog;

use crate::policy::RULE_DEPENDENCY;
use crate::publication::{EVIDENCE_DIR, make_temp_dir, write_built};
use crate::review::{Candidate, asset_url, results_name};
use crate::snapshot::{prepare_out, write_new};
use crate::state::State;
use crate::tree::Tree;

/// A checked build to run: a library project staged in `dir`, built with `toolchain`, whose
/// dependencies Bazel resolves from `releases`. `cas` is a view of the cache that holds their
/// archives and nothing else, as CAS/sha256/DIGEST: the sandbox binds it at /cas (S05).
#[derive(Debug, Clone)]
pub struct CheckRequest {
    pub dir: PathBuf,
    pub toolchain: ToolchainManifest,
    pub releases: Vec<Release>,
    pub cas: PathBuf,
}

/// What a checked build found: its build and test commands, every test target's result, the
/// graph Bazel selected, and the paths of the event logs it exported, by the name they keep in
/// the evidence. The logs must stay readable until [`build`] returns: a checker may keep them
/// under the request's folder.
#[derive(Debug, Clone)]
pub struct CheckResult {
    pub build: ProofReportStep,
    /// None for a library without tests.
    pub test: Option<ProofReportStep>,
    pub tests: BTreeMap<String, String>,
    pub graph: Vec<LockedCan>,
    pub evidence: BTreeMap<String, PathBuf>,
    /// The archive of what the build's proof steps of the library itself gave, under the request's folder;
    /// none when the toolchain's rules cannot record them.
    pub results: Option<PathBuf>,
}

/// Runs a checked build: the project's proof-enabled build and its tests in the sandbox, as rack
/// build and rack test run them. It fails unless every proof checks and every test passes.
pub type Checker<'a> = &'a dyn Fn(&CheckRequest) -> Result<CheckResult>;

/// What a checked build is of: a can's release and its files, and the toolchain it is checked with.
pub(crate) struct Subject<'a> {
    pub record: &'a CanRecord,
    pub tree: &'a Tree,
    pub manifest: &'a Manifest,
    pub toolchain: &'a ToolchainManifest,
    /// The digest of the toolchain's archive, which is the platform's own.
    pub toolchain_archive: &'a str,
    /// The platform it is checked on, unless that is Linux, whose proofs the catalog itself lists.
    pub platform: Option<&'a str>,
}

impl Subject<'_> {
    /// The toolchain as the names of the published files have it.
    fn checked_with(&self) -> String {
        self.platform.map_or(self.toolchain.id.clone(), |p| toolchain_on(&self.toolchain.id, p))
    }
}

/// A toolchain as the published names of what was checked with it on a platform have it, beside Linux's, whose names have its
/// version alone.
pub(crate) fn toolchain_on(id: &str, platform: &str) -> String {
    format!("{id}-{platform}")
}

/// Writes a can as a project in `dir`, selecting the toolchain it is checked against:
/// for another toolchain than its own, rack.toml and MODULE.bazel are written for that toolchain, as a
/// consumer's registry module is.
fn stage(c: &Subject, dir: &Path) -> Result<()> {
    for f in &c.tree.files {
        let target = dir.join(&f.path);
        let parent = target.parent().unwrap_or(dir);
        fs::create_dir_all(parent).map_err(|e| Error::wrap(Code::Io, e, format!("cannot create {}", parent.display())))?;
        fs::write(&target, &f.data).map_err(|e| Error::wrap(Code::Io, e, format!("cannot write {}", target.display())))?;
    }
    if c.toolchain.id == c.manifest.toolchain {
        return Ok(());
    }
    select_toolchain(dir, c.toolchain).map(drop)
}

/// Has the can in `dir` select another toolchain that it was checked with, in its rack.toml and its MODULE.bazel, and
/// returns its manifest with that. Whoever builds a can with that toolchain does so from the same bytes, so that what was
/// proved of the one is proved of the other.
pub fn select_toolchain(dir: &Path, toolchain: &ToolchainManifest) -> Result<Manifest> {
    let file = dir.join(MANIFEST_FILE);
    let text = fs::read(&file).map_err(|e| Error::wrap(Code::Io, e, format!("cannot read {}", file.display())))?;
    let mut m = Manifest::parse(&text).map_err(|e| Error::wrap(Code::InvalidManifest, e, format!("{} is invalid", file.display())))?;
    if m.toolchain == toolchain.id {
        return Ok(m);
    }
    m.toolchain = toolchain.id.clone();
    for (name, data) in [(MANIFEST_FILE, rack_project::edit_manifest(&text, &m)?), (MODULE_FILE, rack_project::generate_module(&m, toolchain)?)] {
        fs::write(dir.join(name), data).map_err(|e| Error::wrap(Code::Io, e, format!("cannot write {name}")))?;
    }
    Ok(m)
}

/// Runs the checked build of a reviewed candidate (sections 8.5, F14 and S06) and writes its
/// output to `out`, which must not exist or be empty: the archive, the proof report and the
/// release record that names them, and the build's evidence. The dependencies are the ledger's
/// releases that the candidate's minimum versions reach, each active and checked with the toolchain;
/// their archives are fetched from their release URLs into `cas`, checked by digest and held, and
/// the check sees only them. Nothing an author wrote is taken as evidence: the report records
/// what the build found.
#[allow(clippy::too_many_arguments)]
pub fn build(s: &State, c: &Candidate, check: Checker, cas: &Cas, cancel: &Cancel, policy: &Policy, out: &Path, now: Time) -> Result<CanRecord> {
    prepare_out(out)?;
    let toolchain_record = s.ledger.toolchain(&c.toolchain.id).ok_or_else(|| Error::new(Code::Internal, format!("the ledger has no toolchain {}", c.toolchain.id)))?;
    let of = Subject { record: &c.record, tree: &c.can.tree, manifest: &c.can.manifest, toolchain: &c.toolchain, toolchain_archive: &toolchain_record.archive.sha256, platform: None };
    let report = checked(s, &of, check, cas, cancel, policy, out, now)?;
    write_built(s, c, &report, out)
}

/// Runs a checked build in the folder `out`, where it leaves its proof results and its evidence, and returns the proof report.
#[allow(clippy::too_many_arguments)]
pub(crate) fn checked(s: &State, c: &Subject, check: Checker, cas: &Cas, cancel: &Cancel, policy: &Policy, out: &Path, now: Time) -> Result<Vec<u8>> {
    let payload = s.ledger.payload(&s.config.registry_id, 1, now, None);
    let cat = Catalog { envelope: vec![], payload: vec![], parsed: payload, platforms: None };
    let found = rack_registry::discover(Catalogs { snapshot: &cat.parsed, latest: &cat }, &c.toolchain.id, &rack_registry::Roots::Project(c.manifest.dependencies.clone()), Mode::ForNewLock).map_err(|e| {
        Error::wrap(Code::Policy, e, format!("the dependencies of {}@{} cannot be resolved from the ledger", c.record.name, c.record.version)).with("rule", RULE_DEPENDENCY)
    })?;
    let releases = found.exposed(&cat);
    let mut sizes = BTreeMap::new();
    for r in &releases {
        let a = &r.record.archive;
        cas.fetch(cancel, policy, &s.root().can_url(&a.url), &a.sha256, a.size_bytes as u64)?;
        sizes.insert(a.sha256.clone(), a.size_bytes as u64);
    }
    let held = cas.hold(&sizes)?;
    let result = check_in(s, c, check, &releases, &held.dir, out, now);
    held.release();
    result
}

/// Copies a release's proof results to the build's output, under their published name, and returns what
/// the proof report says of them.
fn keep_results(s: &State, c: &Subject, path: &Path, out: &Path) -> Result<Archive> {
    let data = fs::read(path).map_err(|e| Error::wrap(Code::Io, e, "cannot read the build's proof results"))?;
    let sha256 = rack_project::sha256(&data);
    let name = results_name(&c.record.name, &c.record.version, &c.checked_with(), &sha256);
    write_new(&out.join(&name), &data)?;
    Ok(Archive { url: asset_url(&s.config.release_registry, &c.record.name, &c.record.version, &name), sha256, size_bytes: data.len() as i64 })
}

fn check_in(s: &State, c: &Subject, check: Checker, releases: &[Release], view: &Path, out: &Path, now: Time) -> Result<Vec<u8>> {
    let work = make_temp_dir(out, "project-").map_err(|e| Error::wrap(Code::Io, e, format!("cannot make a project folder in --out {}", out.display())))?;
    let result = check_staged(s, c, check, releases, view, &work, out, now);
    let removed = rack_project::remove_tree(&work).map_err(|e| Error::wrap(Code::Io, e, format!("cannot remove {}", work.display())));
    let report = result?;
    removed?;
    Ok(report)
}

#[allow(clippy::too_many_arguments)]
fn check_staged(s: &State, c: &Subject, check: Checker, releases: &[Release], view: &Path, work: &Path, out: &Path, now: Time) -> Result<Vec<u8>> {
    let dir = work.join(&c.record.name);
    stage(c, &dir)?;
    let res = check(&CheckRequest { dir, toolchain: c.toolchain.clone(), releases: releases.to_vec(), cas: view.to_path_buf() })?;
    let results = res.results.as_deref().map(|path| keep_results(s, c, path, out)).transpose()?;
    let report = ProofReport {
        name: c.record.name.clone(),
        version: c.record.version.clone(),
        archive_sha256: c.record.archive.sha256.clone(),
        source_repo: c.record.source_repo.clone(),
        source_commit: c.record.source_commit.clone(),
        source_path: c.record.source_path.clone(),
        toolchain: ProofReportToolchain {
            id: c.toolchain.id.clone(),
            archive_sha256: c.toolchain_archive.to_string(),
            compiler_sha256: c.toolchain.compiler_sha256.clone(),
            proof_report_sha256: c.toolchain.proof_report_sha256.clone(),
        },
        graph: res.graph,
        build: res.build,
        test: res.test,
        tests: res.tests,
        assumptions: rack_schema::PROOF_TRUST_STATEMENT.to_string(),
        checked_at: now,
        results,
    };
    let data = rack_schema::canonical(&report.value()).map_err(|e| Error::wrap(Code::Internal, e, "cannot encode the proof report"))?;
    ProofReport::parse(&data).map_err(|e| Error::wrap(Code::Internal, e, "the checked build gave an invalid proof report"))?;
    let evidence = out.join(EVIDENCE_DIR);
    fs::create_dir_all(&evidence).map_err(|e| Error::wrap(Code::Io, e, format!("cannot create {}", evidence.display())))?;
    for (name, path) in &res.evidence {
        rack_schema::check_relative_path_string(name).map_err(|e| Error::wrap(Code::Internal, e, format!("evidence {name:?}")))?;
        let log = fs::read(path).map_err(|e| Error::wrap(Code::Io, e, format!("cannot read the build's {name}")))?;
        write_new(&evidence.join(name), &log)?;
    }
    Ok(data)
}
