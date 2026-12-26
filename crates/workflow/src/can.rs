//! A library's checked build and tests, for rack can prepare and rack registry build.

use std::fs;
use std::path::{Path, PathBuf};

use rack_bazel::Confine;
use rack_failure::{Code, Error, Result};
use rack_publish::{CheckRequest, CheckResult, Prepared};
use rack_project::{Member, Project, Workspace};
use rack_registry::{Catalogs, Mode};
use rack_schema::ProofReportStep;
use rack_toolchain::Installed;
use rack_transport::{Cas, Held};
use rack_trust::Catalog;

use crate::archive::{check_can_archive, temp_dir};
use crate::consumer::{count_of, Env, frozen_releases, lockable_toolchain, record_of, resolve_lock};
use crate::frozen::{BUILD_REPORTS, TEST_REPORTS, frozen_staged, prepare};
use crate::pick::Pick;
use crate::staged::{Staged, StagedRun, build_staged, graph_text, same_graph, test_staged};

fn only_libraries(name: &str) -> Error {
    Error::new(Code::InvalidArgument, format!("{name} is a program: only a library crate is published as a can"))
}

/// What the step of the tests comes to for a library without any.
const NO_TESTS: &str = "the library has none";

/// A library's checked build and test, as rack build and rack test run them. A library without
/// tests has no test run: its build has the compiler confirm that there is none.
struct CheckedLibrary {
    build: Option<StagedRun>,
    test: Option<StagedRun>,
}

/// The crate built with every proof checked, then its tests run, each exporting its logs under
/// `export_dir`/build and `export_dir`/test; `export_dir` must not exist, and its folder must.
/// Both resolve to the same graph.
fn check_library(e: &Env, s: &dyn Confine, st: &Staged, export_dir: &Path) -> (CheckedLibrary, Result<()>) {
    let mut c = CheckedLibrary { build: None, test: None };
    if st.member(&st.targets[0]).manifest.kind != "lib" {
        return (c, Err(only_libraries(&st.targets[0])));
    }
    if let Err(err) = fs::create_dir(export_dir) {
        return (c, Err(Error::wrap(Code::Io, err, format!("cannot make the export folder {}", export_dir.display()))));
    }
    let step = e.progress.begin("build");
    let (build, err) = build_staged(e.cancel, s, st, &export_dir.join("build"));
    c.build = build;
    if let Err(err) = err {
        return (c, Err(err));
    }
    step.done("every proof checked");
    let step = e.progress.begin("tests");
    if !c.build.as_ref().expect("a finished build").untested.is_empty() {
        step.done(NO_TESTS);
        return (c, Ok(()));
    }
    // Nothing is taken out of a run of the library's own tests.
    let tests = Staged { results: None, ..st.clone() };
    let (test, err) = test_staged(e.cancel, s, &tests, &export_dir.join("test"));
    c.test = test;
    if let Err(err) = err {
        return (c, Err(err));
    }
    let (b, t) = (c.build.as_ref().expect("a finished build"), c.test.as_ref().expect("finished tests"));
    if !same_graph(&b.graph, &t.graph) {
        let err = Error::new(Code::Resolution, format!("the build resolved to {} but the tests to {}", graph_text(&b.graph), graph_text(&t.graph)));
        return (c, Err(err));
    }
    step.done("");
    (c, Ok(()))
}

/// A run's command as a proof report records it: its targets, its exit status and the digest of
/// its build events.
fn step(target: &str, r: &StagedRun) -> Result<ProofReportStep> {
    let Some(log) = &r.events_log else {
        return Err(Error::new(Code::Internal, format!("bazel wrote no build events for {target}")));
    };
    let data = fs::read(log).map_err(|e| Error::wrap(Code::Io, e, format!("cannot read the build events of {target}")))?;
    let exit_code = r.outcome.as_ref().map(|o| o.result.exit_code as i64).unwrap_or(0);
    Ok(ProofReportStep { targets: vec![target.to_string()], exit_code, events_sha256: rack_project::sha256(&data) })
}

/// The check rack registry build runs ([`rack_publish::Checker`], section 8.5 and S06): each
/// dependency's archive is checked against its signed record, then the staged library is built
/// with every proof checked and its tests run in the sandbox, with the toolchain `inst`. The proof
/// report's steps, tests and graph are what Bazel reported, and its evidence the build events of
/// both runs.
pub fn registry_check(e: &Env, inst: &Installed, req: &CheckRequest) -> Result<CheckResult> {
    if req.toolchain.id != inst.id {
        return Err(Error::new(Code::Internal, format!("the check is for toolchain {}, but toolchain {} is held", req.toolchain.id, inst.id)));
    }
    let m = rack_project::read_manifest(&req.dir)?;
    let state = req.dir.join(rack_project::STATE_DIR);
    fs::create_dir_all(&state).map_err(|err| Error::wrap(Code::Io, err, format!("cannot make {}", state.display())))?;
    let cas = Cas::new(&req.cas);
    for r in &req.releases {
        let f = cas.open(&r.record.archive.sha256, r.record.archive.size_bytes as u64)?;
        check_can_archive(f, &r.record, &state)?;
    }
    let s = (e.sandbox)()?;
    let exports = temp_dir(&state, "export-").map_err(|err| Error::wrap(Code::Io, err, "cannot make an export folder"))?;
    let st = Staged {
        top: req.dir.clone(),
        state: state.clone(),
        workspace: Workspace::alone(m.clone(), vec![])?,
        targets: vec![m.name.clone()],
        toolchain_dir: inst.dir.clone(),
        toolchain: req.toolchain.clone(),
        releases: req.releases.clone(),
        cas_dir: Some(req.cas.clone()),
        jobs: e.jobs,
        memory_mb: e.memory_mb,
        limits: e.limits,
        overrides: Default::default(),
        expect: None,
        progress: e.progress.clone(),
        results: crate::proofs::recording(&req.toolchain, &state)?,
        only: None,
    };
    let (c, err) = check_library(e, &*s, &st, &exports.join("out"));
    err?;
    let (b, t) = (c.build.expect("a finished build"), c.test);
    let packed = state.join("proof-results.tar.gz");
    let results = st.results.is_some() && crate::proofs::pack_release(&inst.record.archive_sha256, &exports.join("out/build"), &packed, &e.progress)?;
    let log = |r: &StagedRun| r.events_log.clone().unwrap_or_default();
    Ok(CheckResult {
        graph: b.graph.clone(),
        tests: t.as_ref().and_then(|t| t.outcome.as_ref()).map(|o| o.tests.clone()).unwrap_or_default(),
        evidence: [Some(("build", &b)), t.as_ref().map(|t| ("test", t))].into_iter().flatten().map(|(of, r)| (format!("{of}/{}", rack_bazel::EVENTS_LOG), log(r))).collect(),
        build: step(&rack_project::root_target(&m.name), &b)?,
        test: t.as_ref().map(|t| step(&rack_project::root_target(&rack_project::test_target(&m.name)), t)).transpose()?,
        results: results.then_some(packed),
    })
}

/// What a library's can holds, and what of its project it leaves out (rack can list).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CanList {
    pub name: String,
    pub version: String,
    pub tree: rack_publish::Tree,
    pub left_out: Vec<String>,
    pub compared: rack_publish::Compared,
    /// The repository's NOTICE, when the can has none ([`rack_publish::notice_outside`]).
    pub notice_outside: Option<PathBuf>,
}

/// Lists the files that rack can prepare packs, from the project's folder alone: it reads no
/// lock, toolchain or catalog, and writes nothing. The files must be ones a can may hold, and all that
/// it needs; those that are not the commit's are said to be so, and not refused.
pub fn can_list(dir: &Path) -> Result<CanList> {
    let m = rack_project::read_manifest(dir)?;
    if m.kind != "lib" {
        return Err(only_libraries(&m.name));
    }
    let tree = rack_publish::read_project(dir)?;
    rack_publish::check_files(&tree)?;
    let compared = rack_publish::compare_with_commit(dir, &tree)?;
    let notice_outside = rack_publish::notice_outside(dir, &tree)?;
    Ok(CanList { name: m.name, version: m.version, tree, left_out: rack_publish::left_out(dir)?, compared, notice_outside })
}

/// What a candidate is checked with: the staged library, resolved as whoever uses its can will
/// resolve it, and the lock and catalog of that.
struct Candidate {
    st: Staged,
    lock_bytes: Vec<u8>,
    held: Option<Held>,
}

/// Makes what a library's author submits (rack can prepare; sections 8.2 and 8.4, F13) in
/// `out`, which must not exist or be empty and must lie outside the project. The project's
/// frozen inputs are checked as for rack build; its can tree must pass the publication
/// policy; the library is then built with every proof checked and its tests run, from the lock,
/// before the tree, unchanged by then, is packed. Nothing is uploaded.
///
/// A member of a workspace is prepared as if it were alone, since its can will be: what it takes
/// from other members must be published, and is built from what the registry has, never from
/// their folders. It is resolved from the latest catalog, and that lock goes beside the archive.
pub fn can_prepare(e: &Env, dir: &Path, out: &Path) -> Result<Prepared> {
    if !rack_project::locate(dir)?.listed {
        let pr = prepare(e, dir, &Pick::Here, false)?;
        let c = Candidate { st: frozen_staged(e, &pr), lock_bytes: pr.lock_bytes.clone(), held: None };
        let snapshot = pr.snapshot.as_ref().expect("a prepared project holds its snapshot");
        let result = can_prepare_with(e, &pr.p, &pr.w.members[0], pr.inst(), snapshot, out, false, || Ok(c));
        pr.close()?;
        return result;
    }
    let o = e.open(dir)?;
    let result = (|| {
        let m = o.here()?;
        let step = e.progress.begin("inputs");
        let cat = e.manager.catalog(e.cancel, false)?;
        let infos = o.w.infos();
        let info = infos.iter().find(|i| i.folder == m.folder).expect("a member has its facts");
        let awaited = rack_project::unpublished(&infos, &|name, version| record_of(&cat, name, version).is_some(), info);
        if !awaited.is_empty() {
            let names: Vec<String> = awaited.iter().map(|(name, version)| format!("{name} {version}")).collect();
            let (are, them) = if names.len() == 1 { ("a member of this workspace that is", "it") } else { ("members of this workspace that are", "them") };
            let file = rack_project::member_path(&m.folder, rack_project::MANIFEST_FILE);
            return Err(rack_publish::policy_error(rack_publish::RULE_UNPUBLISHED, &file, format!("{} depends on {}, {are} not published: publish {them} first", m.manifest.name, names.join(" and ")))
                .with("members", awaited.into_iter().map(|(name, _)| name).collect::<Vec<_>>().join(",")));
        }
        let (record, inst) = lockable_toolchain(e, &cat, &m.manifest.toolchain)?;
        step.done(format!("toolchain {} checked", inst.id));
        let made = can_prepare_with(e, &o.p, m, &inst, &cat, out, true, || {
            let generated: Vec<_> = o.p.read_generated(&o.w, &inst.manifest)?.into_iter().filter(|g| g.folder == m.folder).collect();
            let alone = Workspace::alone(m.manifest.clone(), m.text.clone())?;
            let mut st = e.staged(&o.p, &alone, vec![m.manifest.name.clone()], &inst, vec![], Default::default());
            st.top = o.p.dir.join(&m.folder);
            let step = e.progress.begin("resolve");
            e.progress.working_on(format!("{} from the registry alone, as its can will be", m.manifest.name));
            let (l, held) = resolve_lock(e, &o.p, st.clone(), &cat, &record, &inst, &generated)?;
            step.done("from the registry alone, as the can will be");
            let roots = st.roots();
            let frozen = rack_registry::discover(Catalogs { snapshot: &cat.parsed, latest: &cat }, &l.toolchain_id, &roots, Mode::ForFrozenLock)?;
            st.releases = frozen_releases(&frozen);
            st.cas_dir = Some(held.dir.clone());
            st.expect = Some(l.cans.clone());
            Ok(Candidate { st, lock_bytes: rack_project::encode_lock(&l)?, held: Some(held) })
        });
        inst.release()?;
        made
    })();
    o.p.close()?;
    result
}

/// Checks the can of `m`, then resolves it with `candidate`, builds and tests it, and packs it.
/// `keep_lock` writes the lock beside the archive.
#[allow(clippy::too_many_arguments)]
fn can_prepare_with(e: &Env, p: &Project, m: &Member, inst: &Installed, cat: &Catalog, out: &Path, keep_lock: bool, candidate: impl FnOnce() -> Result<Candidate>) -> Result<Prepared> {
    let (name, dir) = (&m.manifest.name, if m.folder == "." { p.dir.clone() } else { p.dir.join(&m.folder) });
    if m.manifest.kind != "lib" {
        return Err(only_libraries(name));
    }
    let abs = std::path::absolute(out).map_err(|err| Error::wrap(Code::InvalidArgument, err, format!("cannot resolve --out {}", out.display())))?;
    let abs = PathBuf::from(rack_publish::clean_path(&abs.to_string_lossy()));
    if abs.starts_with(&dir) {
        return Err(Error::new(Code::InvalidArgument, format!("--out {} is inside the project: what it makes is written outside it", out.display())));
    }
    let step = e.progress.begin("files");
    let tree = rack_publish::read_project(&dir)?;
    rack_publish::check_can(&tree, &inst.manifest)?;
    let compared = rack_publish::compare_with_commit(&dir, &tree)?;
    rack_publish::require_committed(&compared)?;
    if compared == rack_publish::Compared::NoRepository {
        e.progress.note("the project is in no git repository: its files are packed as they are here");
    }
    let source = rack_publish::source_of(&dir, &compared)?;
    if let Some(s) = source.as_ref().filter(|s| !s.pushed) {
        e.progress.note(format!("no branch or tag of {} is known here to have commit {}: push it before you submit the can", s.repository, s.commit));
    }
    let left_out = rack_publish::left_out(&dir)?;
    if !left_out.is_empty() {
        e.progress.note(format!("not in the can: {}", left_out.join(", ")));
    }
    if let Some(notice) = rack_publish::notice_outside(&dir, &tree)? {
        e.progress.note(rack_publish::notice_remark(&notice));
    }
    let new = !cat.parsed.owners.contains_key(name);
    if let Some(why) = inst.names()?.clash(name, new) {
        return Err(rack_publish::policy_error(rack_publish::RULE_NAME, rack_project::MANIFEST_FILE, format!("{name} {why} {}: a can needs a name of its own", inst.id)));
    }
    step.done(count_of(tree.files.len(), "file"));
    let c = candidate()?;
    let checked = (|| {
        let s = (e.sandbox)()?;
        let parent = temp_dir(&p.state(""), "export-").map_err(|err| Error::wrap(Code::Io, err, "cannot make an export folder"))?;
        let (c, err) = check_library(e, &*s, &c.st, &parent.join("out"));
        let result = match &c.test {
            Some(test) => {
                let build = BUILD_REPORTS.keep(p, c.build.as_ref(), Ok(()));
                TEST_REPORTS.keep(p, Some(test), err).and(build)
            }
            // The tests did not run, or there are none: an earlier run's reports are not this one's.
            None => {
                let tests = TEST_REPORTS.keep(p, None, Ok(()));
                BUILD_REPORTS.keep(p, c.build.as_ref(), err).and(tests)
            }
        };
        let _ = rack_project::remove_tree(&parent);
        result
    })();
    if let Some(held) = c.held {
        held.release();
    }
    checked?;
    let after = rack_publish::read_project(&dir)?;
    if rack_publish::file_hashes(&tree) != rack_publish::file_hashes(&after) {
        return Err(Error::new(Code::Io, "the project's files changed during its checked build: run rack can prepare again"));
    }
    let step = e.progress.begin("pack");
    let made = rack_publish::prepare(&tree, &inst.manifest, source.as_ref(), &abs)?;
    if keep_lock {
        rack_project::write_file_atomic(&abs.join(rack_project::LOCK_FILE), &c.lock_bytes, 0o644)?;
    }
    step.done(format!("{name}@{}", m.manifest.version));
    Ok(made)
}
