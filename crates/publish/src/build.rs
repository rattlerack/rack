//! The maintainer's checked build of a reviewed candidate (sections 8.5, F14 and S06).

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

use rack_failure::{Code, Error, Result};
use rack_project::{MANIFEST_FILE, MODULE_FILE};
use rack_registry::Release;
use rack_schema::{Archive, LockedCan, CanRecord, Manifest, ProofReport, ProofReportToolchain, ProofReportStep, ToolchainManifest, Time};
use rack_transport::{Cancel, Cas, Policy};

use crate::publication::{EVENTS_FILE, EVIDENCE_DIR, check_proved, check_report, check_same, make_temp_dir, read_built, replace_report, write_built};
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

/// What a build with every proof checked found: its command, the graph Bazel selected, its event log, and
/// the archive of what the proof steps of the library itself gave, none when the toolchain's rules cannot
/// record them. Both files are under the request's folder, and are taken from there before anything else runs.
#[derive(Debug, Clone)]
pub struct Proved {
    pub build: ProofReportStep,
    pub graph: Vec<LockedCan>,
    pub events: PathBuf,
    pub results: Option<PathBuf>,
    /// Whether its build script left files that are installed beside its programs.
    pub installs: bool,
}

/// What a run of the tests found: its command, every test target's result, the graph Bazel selected, and
/// its event log, under the request's folder.
#[derive(Debug, Clone)]
pub struct Tested {
    pub test: ProofReportStep,
    pub tests: BTreeMap<String, String>,
    pub graph: Vec<LockedCan>,
    pub events: PathBuf,
}

/// Builds the project in the sandbox, as rack build does. None of the project's own code runs in it. It fails unless
/// every proof checks.
pub type Prover<'a> = &'a dyn Fn(&CheckRequest) -> Result<Proved>;

/// Runs the project's tests in the sandbox, as rack test does, and with them its code. It fails unless every test
/// passes, and gives none for a library without tests.
pub type Tester<'a> = &'a dyn Fn(&CheckRequest) -> Result<Option<Tested>>;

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
    /// The toolchain as a proof report names it.
    pub(crate) fn toolchain(&self) -> ProofReportToolchain {
        let t = self.toolchain;
        ProofReportToolchain { id: t.id.clone(), archive_sha256: self.toolchain_archive.to_string(), compiler_sha256: t.compiler_sha256.clone(), proof_report_sha256: t.proof_report_sha256.clone() }
    }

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

/// Builds a reviewed candidate with every proof checked (sections 8.5, F14 and S06) and writes to `out`,
/// which must not exist or be empty: the archive, the proof results, the proof report and the
/// release record that names it, and the build's evidence. The dependencies are the ledger's
/// releases that the candidate's minimum versions reach, those of its tests among them, each active and checked with the toolchain;
/// their archives are fetched from their release URLs into `cas`, checked by digest and held, and
/// the build sees only them. Nothing an author wrote is taken as evidence: the report records
/// what the build found. None of the can's code runs, so the report has no run of its tests: [`test`]
/// adds it, and [`crate::publish`] refuses a can with tests until then.
#[allow(clippy::too_many_arguments)]
pub fn build(s: &State, c: &Candidate, prove: Prover, cas: &Cas, cancel: &Cancel, policy: &Policy, out: &Path, now: Time) -> Result<CanRecord> {
    prepare_out(out)?;
    let of = candidate(s, c)?;
    let (report, installs) = staged(s, &of, cas, cancel, policy, out, now, &|req| {
        let p = prove(req)?;
        let installs = p.installs;
        Ok((proved(s, &of, p, out, now)?, installs))
    })?;
    let mut kinds = c.record.kinds.clone();
    kinds.extend(installs.then_some(rack_schema::CanKind::InstalledFiles));
    write_built(s, &c.with_kinds(kinds)?, &encoded(&report)?, out)
}

/// Runs the tests of the candidate that [`build`] wrote to `dir`, and adds their run to it: the report with the run in it takes the place of
/// the one without, the release record names it, and the run's evidence is put beside the build's. The proof results, the archive and all else
/// that the report says stay as they are. The candidate must be the one that was built, and its tests must resolve to the same graph.
/// Of a can without tests, nothing changes.
#[allow(clippy::too_many_arguments)]
pub fn test(s: &State, c: &Candidate, dir: &Path, test: Tester, cas: &Cas, cancel: &Cancel, policy: &Policy, now: Time) -> Result<CanRecord> {
    let b = read_built(dir)?;
    check_same(&b, c)?;
    let of = candidate(s, c)?;
    check_proved(&b.parsed, of.record, &of.toolchain())?;
    if b.parsed.test.is_some() {
        return Err(Error::new(Code::InvalidArgument, format!("the proof report in --build {} has a run of the tests already", dir.display())));
    }
    let mut report = b.parsed;
    let ran = staged(s, &of, cas, cancel, policy, dir, now, &|req| test(req)?.map(|t| tested(t, &report.graph, dir)).transpose())?;
    if let Some((run, tests)) = ran {
        (report.test, report.tests) = (Some(run), tests);
    }
    check_report(&report, of.record, of.tree, &of.toolchain())?;
    if report.test.is_none() {
        return Ok(b.record);
    }
    replace_report(s, &b.record, &b.report, &encoded(&report)?, dir)
}

/// A reviewed candidate, with the toolchain it is checked with.
fn candidate<'a>(s: &'a State, c: &'a Candidate) -> Result<Subject<'a>> {
    let toolchain_record = s.ledger.toolchain(&c.toolchain.id).ok_or_else(|| Error::new(Code::Internal, format!("the ledger has no toolchain {}", c.toolchain.id)))?;
    Ok(Subject { record: &c.record, tree: &c.can.tree, manifest: &c.can.manifest, toolchain: &c.toolchain, toolchain_archive: &toolchain_record.archive.sha256, platform: None })
}

/// Checks a release on a platform: builds it with every proof checked, takes what the build gave to `out`, and only then runs its tests.
/// Returns the proof report.
#[allow(clippy::too_many_arguments)]
pub(crate) fn checked(s: &State, c: &Subject, (prove, test): (Prover, Tester), cas: &Cas, cancel: &Cancel, policy: &Policy, out: &Path, now: Time) -> Result<ProofReport> {
    staged(s, c, cas, cancel, policy, out, now, &|req| {
        let mut report = proved(s, c, prove(req)?, out, now)?;
        if let Some(t) = test(req)? {
            let (run, tests) = tested(t, &report.graph, out)?;
            (report.test, report.tests) = (Some(run), tests);
        }
        Ok(report)
    })
}

/// Has `run` check the can, staged in a folder of its own below `out` that is removed afterwards, with the archives of its dependencies.
#[allow(clippy::too_many_arguments)]
fn staged<T>(s: &State, c: &Subject, cas: &Cas, cancel: &Cancel, policy: &Policy, out: &Path, now: Time, run: &dyn Fn(&CheckRequest) -> Result<T>) -> Result<T> {
    let releases = s.discover(c.manifest, &c.toolchain.id, now)?;
    let mut sizes = BTreeMap::new();
    for r in &releases {
        let a = &r.record.archive;
        cas.fetch(cancel, policy, &s.root().can_url(&a.url), &a.sha256, a.size_bytes as u64)?;
        sizes.insert(a.sha256.clone(), a.size_bytes as u64);
    }
    let held = cas.hold(&sizes)?;
    let result = (|| {
        let work = make_temp_dir(out, "project-").map_err(|e| Error::wrap(Code::Io, e, format!("cannot make a project folder in {}", out.display())))?;
        let dir = work.join(&c.record.name);
        let result = stage(c, &dir).and_then(|()| run(&CheckRequest { dir, toolchain: c.toolchain.clone(), releases, cas: held.dir.clone() }));
        let removed = rack_project::remove_tree(&work).map_err(|e| Error::wrap(Code::Io, e, format!("cannot remove {}", work.display())));
        let result = result?;
        removed?;
        Ok(result)
    })();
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

/// Copies a run's event log to the evidence of the build's output.
fn keep_events(of: &str, log: &Path, out: &Path) -> Result<()> {
    let to = out.join(EVIDENCE_DIR).join(of);
    fs::create_dir_all(&to).map_err(|e| Error::wrap(Code::Io, e, format!("cannot create {}", to.display())))?;
    let data = fs::read(log).map_err(|e| Error::wrap(Code::Io, e, format!("cannot read the events of the {of}")))?;
    write_new(&to.join(EVENTS_FILE), &data)
}

/// Takes what a build gave to `out`, and returns the proof report of it, which has no run of tests.
fn proved(s: &State, c: &Subject, p: Proved, out: &Path, now: Time) -> Result<ProofReport> {
    let results = p.results.as_deref().map(|path| keep_results(s, c, path, out)).transpose()?;
    keep_events("build", &p.events, out)?;
    Ok(ProofReport {
        name: c.record.name.clone(),
        version: c.record.version.clone(),
        archive_sha256: c.record.archive.sha256.clone(),
        source_repo: c.record.source_repo.clone(),
        source_commit: c.record.source_commit.clone(),
        source_path: c.record.source_path.clone(),
        toolchain: c.toolchain(),
        graph: p.graph,
        build: p.build,
        test: None,
        tests: BTreeMap::new(),
        assumptions: rack_schema::PROOF_TRUST_STATEMENT.to_string(),
        checked_at: now,
        results,
    })
}

/// Takes the evidence of a run of tests to `out`, and returns what the proof report says of the run. It must be of the graph that was proved.
fn tested(t: Tested, graph: &[LockedCan], out: &Path) -> Result<(ProofReportStep, BTreeMap<String, String>)> {
    if t.graph != graph {
        let named = |g: &[LockedCan]| if g.is_empty() { "no can".to_string() } else { g.iter().map(|c| rack_registry::key(&c.name, &c.version)).collect::<Vec<_>>().join(", ") };
        return Err(Error::new(Code::Resolution, format!("the build resolved to {} but the tests to {}", named(graph), named(&t.graph))));
    }
    keep_events("test", &t.events, out)?;
    Ok((t.test, t.tests))
}

/// The bytes of a proof report.
pub(crate) fn encoded(report: &ProofReport) -> Result<Vec<u8>> {
    let data = rack_schema::canonical(&report.value()).map_err(|e| Error::wrap(Code::Internal, e, "cannot encode the proof report"))?;
    ProofReport::parse(&data).map_err(|e| Error::wrap(Code::Internal, e, "the checked build gave an invalid proof report"))?;
    Ok(data)
}
