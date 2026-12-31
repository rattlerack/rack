//! A crate's checked build and tests, for rack can prepare, rack registry build and rack registry test.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};

use rack_bazel::{Confine, Shared};
use rack_failure::{Code, Detail, Error, Result};
use rack_publish::{CheckRequest, Prepared, Proved, Tested};
use rack_project::{Given, Member, Project, Work, Workspace};
use rack_registry::{Catalogs, Mode};
use rack_schema::{LockedCan, Manifest, ProofReportStep, ReadFrom, ToolchainRecord};
use rack_toolchain::Installed;
use rack_transport::{Cas, Held};
use rack_trust::Catalog;

use crate::archive::{Cans, check_can_archive, foreign_code_of, temp_dir};
use crate::authored;
use crate::consumer::{count_of, Env, frozen_releases, lockable_toolchain, record_of, resolve_lock, Resolved};
use crate::frozen::{BUILD_REPORTS, TEST_REPORTS, frozen_staged, prepare, take_back};
use crate::pick::Pick;
use crate::staged::{Staged, StagedRun, check_staged, graph_text, same_graph};
use crate::rounds::{self, Round, SoFar};
use crate::script::How;
use crate::turns::{self, Records};

/// What the step of the tests comes to for a crate without any.
const NO_TESTS: &str = "it has none";

/// A crate's checked build and test, as rack build and rack test run them. A crate without
/// tests has no test run: its build has the compiler confirm that there is none.
struct CheckedCrate {
    build: Option<StagedRun>,
    test: Option<StagedRun>,
}

/// What the checked builds of one command proved so far: those after them take it, and no other result.
pub(crate) struct Proving {
    so_far: SoFar,
    /// The cans whose every proof is among it, by name.
    pub cans: BTreeSet<String>,
}

impl Proving {
    /// Nothing yet; the results are to lie in `parent`. None where the toolchain's rules take no results.
    pub fn new(inst: &Installed, parent: &Path) -> Result<Option<Proving>> {
        crate::proofs::takes_results(&inst.manifest).then(|| Ok(Proving { so_far: SoFar::new(parent)?, cans: BTreeSet::new() })).transpose()
    }
}

/// The crate built with every proof checked, then its tests run, each exporting its logs under
/// `export_dir`/build and `export_dir`/test; `export_dir` must not exist, and its folder must.
/// Both resolve to the same graph. With `earlier` the large cans below it are proved first, each in a build of its own.
fn check_crate(e: &Env, s: &dyn Confine, st: &Staged, export_dir: &Path, mut earlier: Option<&mut Proving>) -> (CheckedCrate, Result<()>) {
    let mut c = CheckedCrate { build: None, test: None };
    if let Err(err) = fs::create_dir(export_dir) {
        return (c, Err(Error::wrap(Code::Io, err, format!("cannot make the export folder {}", export_dir.display()))));
    }
    if let Some(earlier) = earlier.as_deref_mut() {
        let first = rounds::rounds_of_cans(st, ReadFrom::Folder, &earlier.cans);
        if let Err(err) = prove_cans(e, s, st, &first, &mut earlier.so_far, export_dir) {
            return (c, Err(err));
        }
        earlier.cans.extend(first.into_iter().flat_map(|r| r.members));
    }
    let (build, err) = prove_crate(e, s, st, &export_dir.join("build"), earlier.as_deref_mut().map(|e| &mut e.so_far));
    c.build = build;
    if let Err(err) = err {
        return (c, Err(err));
    }
    let step = e.progress.begin("tests");
    if c.build.as_ref().expect("a finished build").untested.len() == st.targets.len() {
        step.done(NO_TESTS);
        return (c, Ok(()));
    }
    // Nothing is taken out of a run of the crate's own tests.
    let tests = Staged { results: earlier.map(|e| e.so_far.given(None, false)), ..st.clone() };
    let (test, err) = turns::test(e, s, &tests, &export_dir.join("test"));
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

/// Builds the crate with every proof checked, which runs none of its code, and exports its logs to `export_dir`. `earlier` is as for [`turns::prove`].
fn prove_crate(e: &Env, s: &dyn Confine, st: &Staged, export_dir: &Path, earlier: Option<&mut SoFar>) -> (Option<StagedRun>, Result<Option<Records>>) {
    let step = e.progress.begin("build");
    let (build, err) = turns::prove(e, s, &Staged { links: true, ..st.clone() }, export_dir, earlier);
    if err.is_ok() {
        step.done("every proof checked");
    }
    (build, err)
}

/// The package in `top` as its can is built: its library, or each of its programs, and what a build of it is for.
fn as_built(alone: &Workspace, top: &Path) -> Result<(Workspace, Vec<String>)> {
    let w = alone.unrolled(top)?;
    let targets = w.crates_of(&alone.members[0].manifest.name);
    Ok((w, targets))
}

/// The name of the package that `st` stages alone.
fn package_of(st: &Staged) -> String {
    st.member(&st.targets[0]).package().into()
}

/// A run's command as a proof report records it: its targets, its exit status and the digest of
/// its build events.
fn step(targets: Vec<String>, r: &StagedRun) -> Result<ProofReportStep> {
    let Some(log) = &r.events_log else {
        return Err(Error::new(Code::Internal, format!("bazel wrote no build events for {}", targets.join(" "))));
    };
    let data = fs::read(log).map_err(|e| Error::wrap(Code::Io, e, format!("cannot read the build events of {}", targets.join(" "))))?;
    let exit_code = r.outcome.as_ref().map(|o| o.result.exit_code as i64).unwrap_or(0);
    Ok(ProofReportStep { targets, exit_code, events_sha256: rack_project::sha256(&data) })
}

/// Compiles the toolchain's own libraries once for the registry checks of several cans, into `dir`, unless it holds them already, and
/// returns the folder that they take it from. What is built is the library that `rack init` makes, with its tests, so no
/// can's code has run where this comes from; and each check gets a copy of its own. It holds no proof of a can: every
/// proof step of a can, and of those that it uses, runs in its own check.
pub fn registry_shared(e: &Env, inst: &Installed, dir: &Path) -> Result<PathBuf> {
    // Compiled with this toolchain, which its archive names.
    let kept = dir.join(&inst.record.archive_sha256);
    if kept.is_dir() {
        return Ok(kept);
    }
    let io = |what: &'static str| move |err: std::io::Error| Error::wrap(Code::Io, err, what);
    fs::create_dir_all(dir).map_err(io("cannot make the folder of the shared code"))?;
    let step = e.progress.begin("shared code");
    let work = temp_dir(dir, "shared-").map_err(|err| Error::wrap(Code::Io, err, "cannot make a folder for the shared code"))?;
    let made = (|| {
        let top = rack_project::init(&work, "shared", "lib", &inst.manifest)?.path;
        let m = rack_project::read_manifest(&top)?;
        let st = Staged {
            state: top.join(rack_project::STATE_DIR),
            workspace: Workspace::alone(m.clone(), vec![])?,
            targets: vec![m.name],
            top,
            toolchain_dir: inst.dir.clone(),
            toolchain: inst.manifest.clone(),
            releases: vec![],
            cas_dir: None,
            jobs: e.jobs,
            memory_mb: e.memory_mb,
            limits: e.limits,
            overrides: Default::default(),
            expect: None,
            progress: e.progress.clone(),
            results: None,
            shared: Some(Shared::Make),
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
        };
        fs::create_dir_all(&st.state).map_err(io("cannot make the shared code's project"))?;
        let export = work.join("export");
        check_staged(e.cancel, &*(e.sandbox)()?, &st, &export).1?;
        fs::rename(Shared::exported(&export), &kept).map_err(io("cannot keep the shared code"))
    })();
    let removed = rack_project::remove_tree(&work).map_err(io("cannot remove the shared code's project"));
    made?;
    removed?;
    step.done("the toolchain's own libraries are compiled");
    Ok(kept)
}

/// A can to check for the registry: its project, staged for the sandbox, with the archive of each
/// dependency checked against its signed record (section 8.5 and S06), and a new folder for what a run exports. The build scripts, its own and
/// those of the cans below it, run in the sandbox.
fn registry_staged(e: &Env, inst: &Installed, shared: Option<&Path>, req: &CheckRequest) -> Result<(Staged, PathBuf)> {
    if req.toolchain.id != inst.id {
        return Err(Error::new(Code::Internal, format!("the check is for toolchain {}, but toolchain {} is held", req.toolchain.id, inst.id)));
    }
    let m = rack_project::read_manifest(&req.dir)?;
    let state = req.dir.join(rack_project::STATE_DIR);
    fs::create_dir_all(&state).map_err(|err| Error::wrap(Code::Io, err, format!("cannot make {}", state.display())))?;
    let cas = Cas::new(&req.cas);
    let mut cans = Cans::new();
    // Of each can the greatest version that is asked for, as Bazel chooses too; its choice is held against this.
    let mut graph: Vec<LockedCan> = vec![];
    for r in req.releases.iter().map(|r| &r.record) {
        let can = LockedCan { name: r.name.clone(), version: r.version.clone(), archive_sha256: r.archive.sha256.clone(), dependencies: r.dependencies.clone() };
        match graph.iter_mut().find(|c| c.name == r.name) {
            Some(c) if rack_schema::compare_versions(&c.version, &r.version).is_lt() => *c = can,
            Some(_) => {}
            None => graph.push(can),
        }
    }
    graph.sort_by(|a, b| a.name.cmp(&b.name));
    for r in &req.releases {
        let f = cas.open(&r.record.archive.sha256, r.record.archive.size_bytes as u64)?;
        let facts = check_can_archive(f, &r.record, &state)?;
        if graph.iter().any(|c| c.name == r.record.name && c.version == r.record.version) {
            cans.insert(r.record.name.clone(), facts);
        }
    }
    let exports = temp_dir(&state, "export-").map_err(|err| Error::wrap(Code::Io, err, "cannot make an export folder"))?;
    let package = m.name.clone();
    let (workspace, targets) = as_built(&Workspace::alone(m, vec![])?, &req.dir)?;
    let st = Staged {
        top: req.dir.clone(),
        state,
        workspace,
        targets,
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
        results: None,
        shared: shared.map(|from| Shared::Take(from.to_path_buf())),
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
        whose: crate::explain::Whose::Cans,
    };
    let mut st = st;
    st.code = st.workspace.code(&st.top, &foreign_code_of(&cans))?;
    st.cans = cans;
    st.expect = Some(graph);
    // The review read this file alone: here are the cans below it.
    let (shown, linked) = &st.code[&package];
    let want = st.member(&package).build_file(*shown, linked, &st.workspace.programs_given(&package, &st.code))?;
    if fs::read(st.top.join(rack_project::BUILD_FILE)).ok().as_deref() != Some(&want) {
        return Err(not_named(&package, linked));
    }
    crate::scripts::check_toolchain(&st.top, &st.workspace, inst)?;
    crate::scripts::check_toolchain_for_cans(&st.cans, inst)?;
    crate::links::check_owners(&st.workspace, &st.cans)?;
    if rack_project::project_has_script(&st.top)? || st.cans.values().any(|can| can.shown.script) {
        st.scripts = crate::scripts::ready_for(e, &st, &inst.record.archive_sha256, true, How::Confined { files: None }, &|| Ok(()), &|_, result| result)?;
    }
    Ok((st, exports))
}

/// Proves the cans that need a build of their own before the crate's, one after another: `rounds` of them, of the `of` builds that the command makes.
/// Each takes what `so_far` holds, and adds what it proves. Returns the runs.
fn prove_cans(e: &Env, s: &dyn Confine, st: &Staged, rounds: &[Round], so_far: &mut SoFar, exports: &Path) -> Result<Vec<StagedRun>> {
    let mut runs = vec![];
    for (n, round) in rounds.iter().enumerate() {
        let step = e.progress.begin("build");
        rounds::say(e, round, (n, rounds.len() + 1));
        let out = exports.join(format!("cans-{n}"));
        let (run, err) = Staged { results: Some(so_far.given(None, true)), ..st.clone() }.prove_cans(e.cancel, s, &round.members, &out);
        err?;
        so_far.take_in(&out, true)?;
        step.done("every proof checked");
        runs.extend(run);
    }
    Ok(runs)
}

/// The build that rack registry build runs ([`rack_publish::Prover`]): the staged crate, built in the sandbox with every proof
/// checked, with the toolchain `inst`. The proof report's step and graph are what Bazel reported, and its evidence the build's
/// events. What the crate's own proof steps gave is packed here, and none of the crate's code has run by then. `shared` is
/// what [`registry_shared`] made of the same toolchain, or none.
///
/// Every proof is checked here, those of the cans below too, and no result is taken that this command did not itself prove. Where a can below is
/// large, that is done in several builds, one after another. `results` is a new folder that all the results are left in, for [`registry_test`].
pub fn registry_prove(e: &Env, inst: &Installed, shared: Option<&Path>, results: Option<&Path>, req: &CheckRequest) -> Result<Proved> {
    let (mut st, exports) = registry_staged(e, inst, shared, req)?;
    st.results = crate::proofs::recording(&req.toolchain, &st.state)?;
    let (s, able) = ((e.sandbox)()?, st.results.is_some());
    let first = if able { rounds::rounds_of_cans(&st, ReadFrom::Registry, &Default::default()) } else { vec![] };
    let mut so_far = (able && (results.is_some() || !first.is_empty())).then(|| SoFar::new(results.unwrap_or(&exports))).transpose()?;
    let before = match &mut so_far {
        Some(so_far) => prove_cans(e, &*s, &st, &first, so_far, &exports)?,
        None => vec![],
    };
    let (build, err) = prove_crate(e, &*s, &st, &exports.join("build"), so_far.as_mut());
    let records = err?;
    let b = turns::together(build.expect("a finished build"), before)?;
    let packed = st.state.join("proof-results.tar.gz");
    let own = |step: &str| st.targets.iter().any(|n| step.starts_with(&st.label(n, "")));
    let results = match records {
        Some(records) => crate::proofs::pack_release(&inst.record.archive_sha256, &own, records, &packed, &e.progress)?,
        None => false,
    };
    // What cannot be installed is no release: a file of the script in a program's place, or a command that every system has.
    let mut installs = false;
    if st.member(&st.targets[0]).manifest.kind == "bin" {
        crate::laid::laid_of(&st, &b)?;
        installs = st.scripts.get(package_of(&st).as_str()).map(|script| script.installs()).transpose()?.is_some_and(|files| !files.is_empty());
    }
    let build = step(st.targets.iter().map(|n| st.label(n, n)).collect(), &b)?;
    Ok(Proved { build, graph: b.graph, events: b.events_log.expect("the events of a build"), results: results.then_some(packed), installs })
}

/// The run of the tests that rack registry test runs ([`rack_publish::Tester`]), in the sandbox and from the same staged crate. It runs
/// the crate's own code, so nothing is taken out of it but its logs. A crate without tests has no run: its build had the compiler
/// confirm that there is none.
///
/// `results` is the folder that [`registry_prove`] left what it proved in, before any of the crate's code ran: that is taken, and the crate with its
/// tests is proved here. Without it everything is proved again, and nothing of either goes into what is published.
pub fn registry_test(e: &Env, inst: &Installed, shared: Option<&Path>, results: Option<&Path>, req: &CheckRequest) -> Result<Option<Tested>> {
    let progress = e.progress.begin("tests");
    if !rack_project::project_shows_tests(&req.dir)? {
        progress.done(NO_TESTS);
        return Ok(None);
    }
    let (mut st, exports) = registry_staged(e, inst, shared, req)?;
    let s = (e.sandbox)()?;
    if crate::proofs::takes_results(&req.toolchain) {
        // The build proved the cans that the crate itself uses, and not those that its tests alone do.
        let proved = results.map(|_| st.cans_made_of()).unwrap_or_default();
        let first = rounds::rounds_of_cans(&st, ReadFrom::Folder, &proved);
        if results.is_some() || !first.is_empty() {
            let mut so_far = SoFar::left_in(results.unwrap_or(&exports))?;
            prove_cans(e, &*s, &st, &first, &mut so_far, &exports)?;
            st.results = Some(so_far.given(None, false));
        }
    }
    let (test, err) = turns::test(e, &*s, &st, &exports.join("test"));
    err?;
    let t = test.expect("finished tests");
    let test = step(st.targets.iter().filter(|n| !t.untested.contains(n)).map(|n| st.label(n, &rack_project::test_target(n))).collect(), &t)?;
    let tests = t.outcome.as_ref().map(|o| o.tests.clone()).unwrap_or_default();
    progress.done("");
    Ok(Some(Tested { test, tests, graph: t.graph, events: t.events_log.expect("the events of the tests") }))
}

/// What a crate's can holds, and what of its project it leaves out (rack can list).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CanList {
    pub name: String,
    pub version: String,
    pub tree: rack_publish::Tree,
    pub left_out: Vec<String>,
    pub compared: rack_publish::Compared,
    /// The repository's NOTICE, when the can has none ([`rack_publish::notice_outside`]).
    pub notice_outside: Option<PathBuf>,
    /// The can's files that a recipe takes from the root of the author's repository.
    pub from_root: Vec<String>,
}

/// Lists the files that rack can prepare packs, from the project's folder alone: it reads no
/// lock, toolchain or catalog, and writes nothing. The files must be ones a can may hold, and all that
/// it needs; those that are not the commit's are said to be so, and not refused.
pub fn can_list(dir: &Path, licences_left_out: &[String]) -> Result<CanList> {
    let m = rack_project::read_manifest(dir)?;
    let tree = rack_publish::read_project(dir, licences_left_out)?;
    rack_publish::check_files(&tree)?;
    rack_publish::check_root(&tree, &m)?;
    let compared = rack_publish::compare_with_commit(dir, &tree)?;
    let notice_outside = rack_publish::notice_outside(dir, &tree)?;
    Ok(CanList { left_out: rack_publish::left_out(dir, &tree)?, name: m.name, version: m.version, tree, compared, notice_outside, from_root: vec![] })
}

/// The recipe at a path a user gave, and its name in what is wrong with it.
fn read_recipe(path: &Path) -> Result<(rack_publish::Recipe, String)> {
    let shown = path.display().to_string();
    let recipe = rack_publish::Recipe::read(path)?.ok_or_else(|| Error::new(Code::InvalidArgument, format!("--recipe {shown} is not there")))?;
    Ok((recipe, shown))
}

/// What a recipe's can leaves out: what else its crate's folder has, and the author's licence files at the root.
fn outside_can(p: &rack_publish::Packaged) -> Vec<String> {
    let mut all = p.left_out.clone();
    for path in &p.licences_left_out {
        // Those of the crate's folder are there by their names in it.
        let in_folder = path.rsplit('/').next().is_some_and(|name| path.contains('/') && p.left_out.iter().any(|l| l == name));
        if !in_folder && !all.contains(path) {
            all.push(format!("{path} (the repository's root)"));
        }
    }
    all
}

/// Lists the files of the can that a recipe makes of the crate in `dir`, a folder of a clone of its
/// author's repository, as HEAD has it. `left_out` is as for [`can_prepare_by_recipe`].
pub fn can_list_by_recipe(dir: &Path, recipe: &Path, left_out: &[String]) -> Result<CanList> {
    let (recipe, file) = read_recipe(recipe)?;
    let (licences, attributes) = authored::left_out(left_out);
    let (packaged, commit, _) = rack_publish::package_head(dir, &recipe, &file, &licences)?;
    authored::check_named(&packaged.not_taken()?, &attributes)?;
    let m = &packaged.manifest;
    // Which cans below it call C is told once they are resolved, by rack can prepare.
    let tree = packaged.tree(&crate::archive::generation_toolchain(&m.toolchain), &[], &Default::default())?;
    rack_publish::check_files(&tree)?;
    rack_publish::check_root(&tree, m)?;
    let compared = rack_publish::Compared::Commit { commit, differences: vec![] };
    Ok(CanList { name: m.name.clone(), version: m.version.clone(), tree, left_out: outside_can(&packaged), compared, notice_outside: None, from_root: packaged.from_root })
}

/// What a candidate is checked with: the staged crate, resolved as whoever uses its can will
/// resolve it, and the lock and catalog of that.
struct Candidate {
    st: Staged,
    lock_bytes: Vec<u8>,
    held: Option<Held>,
}

/// Makes what a crate's author submits (rack can prepare; sections 8.2 and 8.4, F13) in
/// `out`, which must not exist or be empty and must lie outside the project. The project's
/// frozen inputs are checked as for rack build; its can tree must pass the publication
/// policy; the crate is then built with every proof checked and its tests run, from the lock,
/// before the tree, unchanged by then, is packed. Nothing is uploaded.
///
/// A member of a workspace is prepared as if it were alone, since its can will be: what it takes
/// from other members must be published, and is built from what the registry has, never from
/// their folders. It is resolved from the latest catalog, and that lock goes beside the archive.
pub fn can_prepare(e: &Env, dir: &Path, licences_left_out: &[String], out: &Path) -> Result<Prepared> {
    if !rack_project::locate(dir)?.listed {
        let pr = prepare(e, dir, &Pick::Here, false)?;
        let c = Candidate { st: frozen_staged(e, &pr), lock_bytes: pr.lock_bytes.clone(), held: None };
        let snapshot = pr.snapshot.as_ref().expect("a prepared project holds its snapshot");
        let result = can_prepare_with(e, &pr.p, &pr.w.members[0], pr.inst(), snapshot, licences_left_out, out, false, None, || Ok(c));
        pr.close()?;
        return result.map(|made| made.prepared);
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
        let (record, inst) = lockable_toolchain(e, &cat, &m.manifest.toolchain, false)?;
        step.done(format!("toolchain {} checked", inst.id));
        let made = member_prepared(e, &o, m, (&record, &inst), &cat, licences_left_out, out, None);
        inst.release()?;
        made.map(|made| made.prepared)
    })();
    o.p.close()?;
    result
}

/// Prepares the member `m` as if it were alone, resolved from the catalog `cat`.
#[allow(clippy::too_many_arguments)]
pub(crate) fn member_prepared(e: &Env, o: &crate::pick::Open, m: &Member, (record, inst): (&ToolchainRecord, &Installed), cat: &Catalog, licences_left_out: &[String], out: &Path, earlier: Option<&mut Proving>) -> Result<Made> {
    can_prepare_with(e, &o.p, m, inst, cat, licences_left_out, out, true, earlier, || {
        let asked = std::cell::RefCell::new(BTreeMap::new());
        let generate = |cans: &rack_project::CanCode, given: &BTreeMap<String, Given>| {
            asked.replace(given.clone());
            Ok(o.p.read_generated(&Workspace { asked: given.clone(), ..o.w.clone() }, &inst.manifest, Some(cans))?.into_iter().filter(|g| g.folder == m.folder).collect())
        };
        alone(e, &o.p, &o.p.dir.join(&m.folder), (&m.manifest, &m.text), cat, record, inst, &generate, &mut |linked, want| {
            let on_disk = o.p.read_file(&rack_project::member_path(&m.folder, rack_project::BUILD_FILE))?.unwrap_or_default();
            Err(if Given::same_record(&on_disk, want) { not_named(&m.manifest.name, linked) } else { crate::asking::another_on_record(&asked.borrow()) })
        })
    })
}

/// The refusal of a can whose BUILD.bazel does not name the crates below it that have foreign code. Its author can have rack write the file, and
/// for one that a recipe packages, the table of the version names them.
fn not_named(name: &str, linked: &rack_project::Linked) -> Error {
    let below: Vec<&str> = linked.program.crates.iter().chain(&linked.tests.crates).map(String::as_str).filter(|n| *n != name).collect::<std::collections::BTreeSet<_>>().into_iter().collect();
    let (which, what) = match &below[..] {
        [] => ("no crate below it calls C any more".to_string(), "names some that do"),
        [one] => (format!("the can {one}, which {name} uses, calls C"), "does not name it"),
        all => (format!("the cans {}, which {name} uses, call C", all.join(", ")), "does not name them"),
    };
    rack_publish::policy_error(
        rack_publish::RULE_GENERATED,
        rack_project::BUILD_FILE,
        format!("{which}, and the BUILD.bazel of {name} {what}: the proofs would rest on that code without saying so. If you are the crate's author, run `rack lock` in its folder, which writes the file, and commit it. If a recipe packages it, `foreign` in the version's table is not what these cans call: run `rack can prepare --recipe` again, and take the table that it writes"),
    )
    .with("cans", below.join(","))
}

/// Resolves the crate in `top` from the latest catalog alone, as whoever uses its can will. Where its BUILD.bazel does not name the crates below it
/// that call C, `other` is told what it is linked with and the file as it should be, and refuses it or writes that.
#[allow(clippy::too_many_arguments)]
fn alone(e: &Env, p: &Project, top: &Path, (manifest, text): (&Manifest, &[u8]), cat: &Catalog, record: &ToolchainRecord, inst: &Installed, generate: crate::consumer::Generate, other: &mut dyn FnMut(&rack_project::Linked, &[u8]) -> Result<()>) -> Result<Candidate> {
    let alone = Workspace::alone(manifest.clone(), text.to_vec())?;
    let mut st = e.staged(p, &alone, vec![manifest.name.clone()], inst, vec![], Default::default());
    st.top = top.to_path_buf();
    let step = e.progress.begin("resolve");
    e.progress.working_on(format!("{} from the registry alone, as its can will be", manifest.name));
    let Resolved { lock: l, held, generated, cans } = resolve_lock(e, p, st.clone(), cat, record, inst, generate)?;
    let as_can = as_built(&alone, top);
    if let (Ok((built, _)), Some(g)) = (&as_can, generated.iter().find(|g| g.build.as_deref() != Some(&g.want_build))) {
        let told = built.code(top, &foreign_code_of(&cans)).and_then(|code| other(&code[&manifest.name].1, &g.want_build));
        if let Err(err) = told {
            held.release();
            return Err(err);
        }
    }
    step.done("from the registry alone, as the can will be");
    (st.workspace, st.targets) = as_can?;
    let roots = st.roots();
    let frozen = rack_registry::discover(Catalogs { snapshot: &cat.parsed, latest: cat }, &l.toolchain_id, &roots, Mode::ForFrozenLock)?;
    st.releases = frozen_releases(&frozen);
    st.cas_dir = Some(held.dir.clone());
    st.expect = Some(l.cans.clone());
    st.code = st.workspace.code(&st.top, &foreign_code_of(&cans))?;
    st.cans = cans;
    Ok(Candidate { st, lock_bytes: rack_project::encode_lock(&l)?, held: Some(held) })
}

/// The folder `--out` names, absolute, once it is found to lie outside `dir`.
pub(crate) fn outside(out: &Path, dir: &Path, what: &str) -> Result<PathBuf> {
    let abs = std::path::absolute(out).map_err(|err| Error::wrap(Code::InvalidArgument, err, format!("cannot resolve --out {}", out.display())))?;
    let abs = PathBuf::from(rack_publish::clean_path(&abs.to_string_lossy()));
    if abs.starts_with(dir) {
        return Err(Error::new(Code::InvalidArgument, format!("--out {} is inside {what}: what it makes is written outside it", out.display())));
    }
    Ok(abs)
}

/// A path with the links on the way to it followed, as far as it is there.
fn resolved(path: &Path) -> Result<PathBuf> {
    let failed = |err| Error::wrap(Code::InvalidArgument, err, format!("cannot resolve --out {}", path.display()));
    let abs = std::path::absolute(path).map_err(failed)?;
    for there in abs.ancestors() {
        match fs::canonicalize(there) {
            Ok(real) => return Ok(real.join(abs.strip_prefix(there).expect("an ancestor is a prefix"))),
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => {}
            Err(err) => return Err(failed(err)),
        }
    }
    Ok(abs)
}

/// Refuses a can whose name the toolchain has for something of its own, and one with test-only cans that a user of it could not be spared.
fn check_against(m: &Manifest, inst: &Installed, cat: &Catalog) -> Result<()> {
    let (name, names) = (&m.name, inst.names()?);
    if !m.test_dependencies.is_empty() && !names.can_leave_tests_out {
        return Err(rack_publish::policy_error(rack_publish::RULE_TOOLCHAIN, rack_project::MANIFEST_FILE, rack_publish::no_test_dependencies(&inst.id)));
    }
    match names.clash(name, !cat.parsed.owners.contains_key(name)) {
        Some(why) => Err(rack_publish::policy_error(rack_publish::RULE_NAME, rack_project::MANIFEST_FILE, format!("{name} {why} {}: a can needs a name of its own", inst.id))),
        None => Ok(()),
    }
}

/// The name of the folder of a build's logs, in the output of a crate prepared by a recipe.
const LOGS: &str = "reports";

/// Makes what is submitted of a crate that a recipe packages (rack can prepare --recipe): the can is
/// put together from what HEAD has of `dir`, a folder of a clone of its author's repository, and checked, built
/// and tested as any other, resolved from the latest catalog. Nothing is written in that repository: the
/// project is made in `out`, which also keeps the logs, and is taken away again.
///
/// What the author says in a build file of their own and the can does not take over is told, or refuses the recipe until it is settled.
/// `left_out` names the attributes of that file that the can goes without, and the licence files.
pub fn can_prepare_by_recipe(e: &Env, dir: &Path, recipe: &Path, left_out: &[String], out: &Path) -> Result<Prepared> {
    let step = e.progress.begin("inputs");
    let (recipe, file) = read_recipe(recipe)?;
    let abs = outside(&resolved(out)?, &rack_publish::repository_root(dir)?, "the author's repository")?;
    let (licences, attributes) = authored::left_out(left_out);
    let (packaged, _, source) = rack_publish::package_head(dir, &recipe, &file, &licences)?;
    let not_taken = authored::settle(&e.progress, packaged.not_taken()?, &attributes, left_out)?;
    let m = &packaged.manifest;
    let cat = e.manager.catalog(e.cancel, false)?;
    let (record, inst) = lockable_toolchain(e, &cat, &m.toolchain, false)?;
    step.done(format!("toolchain {} checked", inst.id));
    let step = e.progress.begin("files");
    for path in &packaged.from_root {
        e.progress.note(format!("{path} is the one at the root of the author's repository"));
    }
    let not_in_can = outside_can(&packaged);
    if !not_in_can.is_empty() {
        e.progress.note(format!("not in the can: {}", not_in_can.join(", ")));
    }
    match &source {
        Some(s) if !s.pushed => e.progress.note(format!("no branch or tag of {} is known here to have commit {}", s.repository, s.commit)),
        _ => {}
    }
    let made = (|| {
        let make = |foreign: &[String], given: &BTreeMap<String, Given>| packaged.tree(&inst.manifest, foreign, given);
        let tree = make(&[], &BTreeMap::new())?;
        rack_publish::check_can(&tree, &inst.manifest)?;
        check_against(m, &inst, &cat)?;
        if let Some(remark) = rack_publish::allowances_remark(m, &tree, rack_publish::Reader::Packager) {
            e.progress.warning(remark);
        }
        step.done(count_of(tree.files.len(), "file"));
        rack_publish::prepare_out(&abs)?;
        let work = temp_dir(&abs, "project-").map_err(|err| Error::wrap(Code::Io, err, format!("cannot make a project folder in --out {}", out.display())))?;
        let checked = check_apart(e, &work.join(&m.name), tree, &make, (m, &recipe.manifest), &cat, &record, &inst);
        let logs = keep_logs(&work.join(&m.name), &abs.join(LOGS));
        let removed = rack_project::remove_tree(&work).map_err(|err| Error::wrap(Code::Io, err, format!("cannot remove {}", work.display())));
        let Apart { tree, foreign, given, lock } = checked.map_err(|err| relocated(err, &work.join(&m.name), &abs.join(LOGS)))?;
        logs?;
        removed?;
        let step = e.progress.begin("pack");
        let source = source.map(|s| rack_publish::Source { foreign, libraries: Given::table(&given), ..s });
        let made = rack_publish::write_prepared(&tree, &inst.manifest, source.as_ref(), &abs)?;
        rack_project::write_file_atomic(&abs.join(rack_project::LOCK_FILE), &lock, 0o644)?;
        step.done(format!("{}@{}", m.name, m.version));
        Ok(Prepared { not_taken, ..made })
    })();
    inst.release()?;
    made
}

/// A can that a recipe makes, once it is resolved, built and tested.
struct Apart {
    tree: rack_publish::Tree,
    /// The cans below it that call C, which the BUILD.bazel of the tree names.
    foreign: Vec<String>,
    /// What its crates are given of the toolchain's library, as the compiler asked.
    given: BTreeMap<String, Given>,
    lock: Vec<u8>,
}

/// The refusal of a recipe for a crate above C of which the names of the cans do not say enough.
fn beyond_names(name: &str, linked: &rack_project::Linked) -> Error {
    let why = if linked.program.called || linked.tests.called { "C can call into one of the cans below it" } else { "the cans below its tests call C, and those below the crate itself do not, or are others" };
    rack_publish::policy_error(rack_publish::RULE_GENERATED, rack_project::BUILD_FILE, format!("a recipe cannot package {name}: {why}, and the version's table has no way to say so. The crate's author can publish it, with a rack.toml of their own"))
}

/// Writes a can's tree as a project in `dir`, resolves, builds and tests it there. `make` makes the tree again with the cans below it that call C.
#[allow(clippy::too_many_arguments)]
fn check_apart(e: &Env, dir: &Path, mut tree: rack_publish::Tree, make: &dyn Fn(&[String], &BTreeMap<String, Given>) -> Result<rack_publish::Tree>, (m, text): (&Manifest, &[u8]), cat: &Catalog, record: &ToolchainRecord, inst: &Installed) -> Result<Apart> {
    for f in &tree.files {
        let target = dir.join(&f.path);
        let parent = target.parent().unwrap_or(dir);
        fs::create_dir_all(parent).map_err(|err| Error::wrap(Code::Io, err, format!("cannot make {}", parent.display())))?;
        fs::write(&target, &f.data).map_err(|err| Error::wrap(Code::Io, err, format!("cannot write {}", target.display())))?;
    }
    let p = Project::open_within(dir, rack_project::Wait { limit: e.lock_wait, progress: &e.progress, stop: &|| e.cancel.is_cancelled() })?;
    let mut foreign = vec![];
    let asked = std::cell::RefCell::new(BTreeMap::new());
    let checked = (|| {
        let itself = Workspace::alone(m.clone(), text.to_vec())?;
        let mut c = alone(e, &p, dir, (m, text), cat, record, inst, &|cans, given| {
            asked.replace(given.clone());
            p.read_generated(&Workspace { asked: given.clone(), ..itself.clone() }, &inst.manifest, Some(cans))
        }, &mut |linked, want| {
            foreign = linked.program.crates.union(&linked.tests.crates).filter(|name| **name != m.name).cloned().collect();
            tree = make(&foreign, &asked.borrow())?;
            if tree.get(rack_project::BUILD_FILE) != Some(want) {
                return Err(beyond_names(&m.name, linked));
            }
            if !foreign.is_empty() {
                e.progress.note(format!("the version's table names {}, below {}, for calling C", foreign.join(", "), m.name));
            }
            let build = dir.join(rack_project::BUILD_FILE);
            fs::write(&build, want).map_err(|err| Error::wrap(Code::Io, err, format!("cannot write {}", build.display())))
        })?;
        c.st.whose = crate::explain::Whose::Recipes;
        let checked = check_candidate(e, &p, &c, None, inst, None, &mut |given| {
            asked.borrow_mut().extend(given.clone());
            tree = make(&foreign, &asked.borrow())?;
            let build = tree.get(rack_project::BUILD_FILE).expect("a can has it");
            fs::write(dir.join(rack_project::BUILD_FILE), build).map_err(|err| Error::wrap(Code::Io, err, "cannot write the crate's BUILD.bazel"))
        });
        if let Some(held) = c.held {
            held.release();
        }
        checked.map(|()| c.lock_bytes)
    })();
    p.close()?;
    checked.map(|lock| Apart { tree, foreign, given: asked.into_inner(), lock })
}

/// Where the logs of the project in `dir` are, which [`check_apart`] made.
pub(crate) fn logs_of(dir: &Path) -> PathBuf {
    dir.join(rack_project::STATE_DIR).join(rack_project::REPORTS)
}

/// Moves the logs of the project in `dir` to `to`, if its build left any.
pub(crate) fn keep_logs(dir: &Path, to: &Path) -> Result<()> {
    match fs::rename(logs_of(dir), to) {
        Err(err) if err.kind() != std::io::ErrorKind::NotFound => Err(Error::wrap(Code::Io, err, format!("cannot keep the logs in {}", to.display()))),
        _ => Ok(()),
    }
}

/// A failure that names a log of the project in `dir`, naming it where [`keep_logs`] put it.
pub(crate) fn relocated(mut err: Error, dir: &Path, to: &Path) -> Error {
    if let Some(Detail::Text(log)) = err.details.get_mut("log")
        && let Ok(rest) = Path::new(log.as_str()).strip_prefix(logs_of(dir))
    {
        *log = to.join(rest).to_string_lossy().into_owned();
    }
    err
}

/// Builds a candidate with every proof checked and runs its tests, keeping the reports of both in the project. `other` is told what its crates are given
/// where that is not what their BUILD.bazel has on record, and refuses it or writes it there.
/// `earlier` is what the command proved before this. Build scripts run in the sandbox, as at the registry: `files` are the can's own, where the
/// project's folder has others too.
#[allow(clippy::too_many_arguments)]
fn check_candidate(e: &Env, p: &Project, candidate: &Candidate, files: Option<&rack_publish::Tree>, inst: &Installed, earlier: Option<&mut Proving>, other: &mut dyn FnMut(&BTreeMap<String, Given>) -> Result<()>) -> Result<()> {
    let s = (e.sandbox)()?;
    let parent = temp_dir(&p.state(""), "export-").map_err(|err| Error::wrap(Code::Io, err, "cannot make an export folder"))?;
    let lock = &candidate.lock_bytes;
    let mut ready = candidate.st.clone();
    ready.scripts = crate::scripts::ready_for(e, &ready, &inst.record.archive_sha256, true, How::Confined { files }, &|| Ok(()), &|run, result| crate::frozen::SCRIPT_REPORTS.keep(p, run, result))?;
    // A project's own lock may be from before its last change, and what a script wrote is there only now.
    let given = crate::asking::asked_now(e, &*s, &ready, inst)?;
    if !given.is_empty() {
        other(&given)?;
        ready.workspace.asked = given;
        ready.code = ready.workspace.code(&ready.top, &foreign_code_of(&ready.cans))?;
    }
    let st = &ready;
    // Alone, it needs several builds only where a can below it is large.
    let mut own = if earlier.is_none() && !rounds::rounds_of_cans(st, ReadFrom::Folder, &BTreeSet::new()).is_empty() { Proving::new(inst, &parent)? } else { None };
    let (c, err) = check_crate(e, &*s, st, &parent.join("out"), earlier.or(own.as_mut()));
    if let (Err(err), Some(build)) = (&err, &c.build) {
        let ended = c.test.as_ref().unwrap_or(build).ended_with(err, st);
        take_back(e, p, st, (&inst.record.archive_sha256, lock), &build.read, &Work::FromScratch, ended);
    }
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
}

/// A can that was prepared: what was written of it, its files, and whether a branch or tag of its repository is known here to have its
/// commit, where it is in one on GitHub.
pub(crate) struct Made {
    pub prepared: Prepared,
    pub tree: rack_publish::Tree,
    pub pushed: Option<bool>,
}

/// Checks the can of `m`, then resolves it with `candidate`, builds and tests it, and packs it.
/// `keep_lock` writes the lock beside the archive. `earlier` is as for [`check_candidate`].
#[allow(clippy::too_many_arguments)]
fn can_prepare_with(e: &Env, p: &Project, m: &Member, inst: &Installed, cat: &Catalog, licences_left_out: &[String], out: &Path, keep_lock: bool, earlier: Option<&mut Proving>, candidate: impl FnOnce() -> Result<Candidate>) -> Result<Made> {
    let (name, dir) = (&m.manifest.name, if m.folder == "." { p.dir.clone() } else { p.dir.join(&m.folder) });
    let abs = outside(out, &dir, "the project")?;
    let step = e.progress.begin("files");
    let tree = rack_publish::read_project(&dir, licences_left_out)?;
    rack_publish::check_can(&tree, &inst.manifest)?;
    if m.manifest.kind == "lib" && !Manifest::says_const_eval(&m.text).map_err(|err| Error::wrap(Code::InvalidManifest, err, "rack.toml is invalid"))? {
        return Err(rack_publish::policy_error(rack_publish::RULE_MANIFEST, rack_project::MANIFEST_FILE, format!("rack.toml has no line for const-eval. Without `const-eval = true` a proof of a crate that uses {name} may not know the value of a constant of it, and only {name} can change that. Run `rack lock`, which writes the line, or write `const-eval = false` if its proofs need it so")));
    }
    let compared = rack_publish::compare_with_commit(&dir, &tree)?;
    rack_publish::require_committed(&compared)?;
    if compared == rack_publish::Compared::NoRepository {
        e.progress.note("the project is in no git repository: its files are packed as they are here");
    }
    let source = rack_publish::source_of(&dir, &compared, licences_left_out)?;
    if let Some(s) = source.as_ref().filter(|s| !s.pushed) {
        e.progress.note(format!("no branch or tag of {} is known here to have commit {}: push it before you submit the can", s.repository, s.commit));
    }
    let left_out = rack_publish::left_out(&dir, &tree)?;
    if !left_out.is_empty() {
        e.progress.note(format!("not in the can: {}", left_out.join(", ")));
    }
    if let Some(notice) = rack_publish::notice_outside(&dir, &tree)? {
        e.progress.note(rack_publish::notice_remark(&notice));
    }
    check_against(&m.manifest, inst, cat)?;
    if let Some(remark) = rack_publish::allowances_remark(&m.manifest, &tree, rack_publish::Reader::Author) {
        e.progress.warning(remark);
    }
    step.done(count_of(tree.files.len(), "file"));
    let c = candidate()?;
    let checked = check_candidate(e, p, &c, Some(&tree), inst, earlier, &mut |given| Err(crate::asking::another_on_record(given)));
    if let Some(held) = c.held {
        held.release();
    }
    checked?;
    let after = rack_publish::read_project(&dir, licences_left_out)?;
    if rack_publish::file_hashes(&tree) != rack_publish::file_hashes(&after) {
        return Err(Error::new(Code::Io, "the project's files changed during its checked build: run rack can prepare again"));
    }
    let step = e.progress.begin("pack");
    let prepared = rack_publish::prepare(&tree, &inst.manifest, source.as_ref(), &abs)?;
    if keep_lock {
        rack_project::write_file_atomic(&abs.join(rack_project::LOCK_FILE), &c.lock_bytes, 0o644)?;
    }
    step.done(format!("{name}@{}", m.manifest.version));
    Ok(Made { prepared, tree, pushed: source.map(|s| s.pushed) })
}
