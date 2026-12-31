//! The frozen commands, which read everything from the lock: fetch, build, test, verify, run and
//! deps, and cache prune.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use rack_failure::{Code, Error, Result};
use rack_project::{Ended, Library, OUT, Project, Purpose, Work, Workspace, library};
use rack_registry::{Catalogs, Mode, Release};
use rack_schema::{CanRecord, Lock, LockedCan, Time, format_time};
use rack_toolchain::{Installed, Manager};
use rack_transport::Held;
use rack_trust::{Catalog, Proved, Use, locked_state};

use crate::archive::{generation_toolchain, temp_dir};
use crate::built::{Artifacts, Found, FoundTests, Inputs, Passed, Records, clock, tests_of};
use crate::consumer::{Env, CanRef, archive_here, count_of, fetch_and_check, frozen_releases, locked_inputs, record_of, refs, toolchain_record_of};
use crate::quick::{Quick, Trial, Written};
use crate::pick::{Open, Pick};
use crate::proof_files;
use rack_bazel::LibraryProofs;
use crate::proofs::{Counts, Report, Reusing, counts_of, takes_results};
use crate::reach::Reach;
use crate::rounds::{Round, SoFar, at_once, not_built, rounds, rounds_of_tests, say};
use crate::without::NotProved;
use crate::staged::{Staged, StagedRun, build_staged, check_staged, roots, test_staged};

/// A project's frozen inputs, checked: everything a build, test, verify or run reads, from its
/// lock (F09, F10).
pub(crate) struct Prepared {
    pub p: Project,
    /// The packages, as the lock has them.
    pub packages: Workspace,
    /// They with each of their programs as a member: what is built.
    pub w: Workspace,
    /// The crates the operation is for, by name.
    pub picked: Vec<String>,
    pub l: Lock,
    pub lock_bytes: Vec<u8>,
    pub inst: Option<Installed>,
    /// Whether that toolchain can leave out the tests of a library.
    pub leaves_tests: bool,
    pub snapshot: Option<Catalog>,
    /// The latest catalog, with its platform list.
    pub latest: Option<Catalog>,
    pub releases: Vec<Release>,
    pub held: Option<Held>,
    pub offline: bool,
    /// The registry was asked for its proof results: once in an operation, however many it runs.
    pub asked: std::cell::Cell<bool>,
    /// What the build scripts left, once a command has had them run.
    pub scripts: crate::scripts::Ran,
    /// What the files of each member show, and the foreign code that it is linked with.
    pub code: rack_project::CrateCode,
    /// What was read of the locked cans.
    pub cans: crate::archive::Cans,
}

impl Prepared {
    pub fn close(self) -> Result<()> {
        if let Some(h) = self.held {
            h.release();
        }
        if let Some(i) = self.inst {
            i.release()?;
        }
        self.p.close()
    }

    pub fn inst(&self) -> &Installed {
        self.inst.as_ref().expect("a prepared project holds its toolchain")
    }
}

/// Checks a project's frozen inputs (sections 8.2, 8.3 and S03): the lock is fresh for the
/// manifest and generated files; the latest catalog, refreshed online or the cached one offline,
/// still allows the locked toolchain and every release the graph reads; the snapshot the lock names
/// verifies and holds the locked records; the installed toolchain is the locked archive with the locked
/// Bazel and upstream inputs; and every locked archive is cached, fetched online, and checked
/// against its record. Nothing is re-locked.
pub(crate) fn prepare(e: &Env, dir: &Path, pick: &Pick, offline: bool) -> Result<Prepared> {
    prepare_with(e, dir, offline, |o| o.picked(pick), Some(needed(e, offline, Manager::use_toolchain)))
}

/// How a command takes the toolchain that its lock names: with `take`, once it is installed, which it is now
/// unless the command is offline.
fn needed<'a>(e: &'a Env, offline: bool, take: fn(&Manager, &rack_transport::Cancel, &str) -> Result<Installed>) -> impl FnOnce(&str) -> Result<Installed> + 'a {
    move |id| {
        e.manager.ensure_installed(e.cancel, id, None, offline)?;
        take(e.manager, e.cancel, id)
    }
}

/// [`prepare`] for a command that starts one program. A library has nothing to start.
pub(crate) fn prepare_program(e: &Env, dir: &Path, pick: &Pick, offline: bool) -> Result<Prepared> {
    let picked = |o: &Open| {
        let name = o.picked_program(pick)?;
        if o.w.by_name(&name).is_some_and(|m| m.manifest.kind != "bin") {
            return Err(Error::new(Code::InvalidArgument, format!("{name} is a library crate: only a program runs")));
        }
        Ok(vec![name])
    };
    prepare_with(e, dir, offline, picked, Some(needed(e, offline, Manager::use_toolchain)))
}

/// Has the build scripts of a prepared project run where they have to, and the crates given what the compiler asks for after that.
pub(crate) fn run_scripts(e: &Env, pr: &mut Prepared) -> Result<()> {
    pr.scripts = crate::scripts::ready(e, pr, false, &|| Ok(()))?;
    ask_again(e, pr)
}

/// [`prepare`] for what reads the sources alone: it needs no toolchain, so none is installed or checked.
pub(crate) fn prepare_sources(e: &Env, dir: &Path, pick: &Pick, offline: bool) -> Result<Prepared> {
    prepare_with(e, dir, offline, |o| o.picked(pick), None::<fn(&str) -> Result<Installed>>)
}

/// [`prepare`], with the members that `pick` names and the installed toolchain as `toolchain` takes it, if it is needed.
fn prepare_with(e: &Env, dir: &Path, offline: bool, pick: impl FnOnce(&Open) -> Result<Vec<String>>, toolchain: Option<impl FnOnce(&str) -> Result<Installed>>) -> Result<Prepared> {
    let step = e.progress.begin("inputs");
    let mut o = e.open(dir)?;
    let checked = (|| {
        let packages = o.unroll()?;
        let picked = pick(&o)?;
        let lock = rack_project::read_lock(&o.p.dir)?;
        o.p.check_fresh(&packages, lock.as_ref().map(|(l, _)| l), &generation_toolchain(o.w.toolchain()))?;
        Ok((picked, lock.expect("a fresh project has a lock"), packages))
    })();
    let (picked, (l, lock_bytes), packages) = match checked {
        Ok(checked) => {
            e.progress.about(vec![checked.0.join(", "), format!("toolchain {}", checked.1.0.toolchain_id)]);
            checked
        }
        Err(err) => {
            o.p.close()?;
            return Err(err);
        }
    };
    let mut pr = Prepared { p: o.p, packages, w: o.w, picked, l, lock_bytes, inst: None, leaves_tests: false, snapshot: None, latest: None, releases: vec![], held: None, offline, asked: Default::default(), scripts: Default::default(), code: Default::default(), cans: Default::default() };
    match prepare_in(e, &mut pr, offline, toolchain) {
        Ok(()) => {
            let toolchain = if pr.inst.is_some() { format!(", toolchain {}", pr.l.toolchain_id) } else { String::new() };
            step.done(format!("{}{toolchain} and {} checked", rack_project::LOCK_FILE, count_of(pr.l.cans.len(), "can")));
            Ok(pr)
        }
        Err(err) => {
            pr.close()?;
            Err(err)
        }
    }
}

fn prepare_in(e: &Env, pr: &mut Prepared, offline: bool, toolchain: Option<impl FnOnce(&str) -> Result<Installed>>) -> Result<()> {
    let l = pr.l.clone();
    if l.registry_id != e.manager.root.registry_id {
        return Err(Error::new(Code::Integrity, format!("rack.lock was made from registry {}, not this rack's {}", l.registry_id, e.manager.root.registry_id)));
    }
    let latest = e.manager.catalog(e.cancel, offline)?;
    if offline {
        e.progress.note(format!(
            "offline: statuses from cached catalog {}, issued {}; rack cannot learn of later revocations",
            latest.parsed.sequence,
            format_time(latest.parsed.issued_at)
        ));
    }
    if latest.parsed.sequence < l.catalog_sequence {
        return Err(Error::new(Code::Integrity, format!("rack.lock names catalog {}, newer than the latest, {}", l.catalog_sequence, latest.parsed.sequence)));
    }
    // What the catalog lists asks for nothing that it does not list, so what the project and the lock name says it all.
    let roots = roots(&pr.w);
    let asked = roots.requests().into_iter().filter(|r| roots.member(&r.name).is_none()).map(|r| (r.name, r.version));
    let needed: Vec<_> = asked.chain(l.cans.iter().map(|c| (c.name.clone(), c.version.clone()))).collect();
    let snapshot = e.manager.snapshot(e.cancel, l.catalog_sequence, &l.catalog_payload_sha256, &needed, offline)?;
    let locked = toolchain_record_of(&snapshot, &l.toolchain_id).filter(|r| r.archive.sha256 == l.toolchain_archive_sha256).cloned();
    let Some(locked) = locked else {
        return Err(Error::new(Code::Integrity, format!("rack.lock's toolchain {} (archive {}) is not the one catalog {} lists", l.toolchain_id, l.toolchain_archive_sha256, l.catalog_sequence)));
    };
    if let Some(take) = toolchain {
        if let Some(warning) = latest.use_toolchain(&l.toolchain_id, &e.manager.host.platform(), Use::Locked(locked_state(locked.status)))? {
            e.progress.warning(warning);
        }
        pr.inst = Some(take(&l.toolchain_id)?);
        check_installed(e, &latest, &l, pr.inst())?;
        pr.leaves_tests = pr.inst().can_leave_tests_out()?;
        crate::scripts::check_toolchain(&pr.p.dir, &pr.w, pr.inst())?;
    }
    let d = rack_registry::discover(Catalogs { snapshot: &snapshot.parsed, latest: &latest }, &l.toolchain_id, &roots, Mode::ForFrozenLock)?;
    for can in &l.cans {
        let key = rack_registry::key(&can.name, &can.version);
        let Some(r) = d.releases.get(&key) else {
            return Err(Error::new(Code::StaleLock, format!("rack.lock pins {key}, which the graph does not reach: run `rack lock`")));
        };
        if r.dependencies != can.dependencies {
            return Err(Error::new(Code::Integrity, format!("rack.lock gives {key} dependencies its signed record does not")));
        }
        // Discovery already refused a release the latest catalog forbids; the policy's answer is
        // taken whole here all the same, its warning shown.
        if let Some(w) = latest.use_can(&can.name, &can.version, Use::Locked(locked_state(r.state)))? {
            e.progress.warning(format!("{w}; the lock keeps it"));
        }
    }
    pr.releases = frozen_releases(&d);
    let (held, cans) = fetch_and_check(e, &pr.p, &snapshot, &l.cans, offline)?;
    pr.held = Some(held);
    crate::links::check_owners(&pr.w, &cans)?;
    let foreign = crate::archive::foreign_code_of(&cans);
    pr.p.check_foreign_code(&pr.packages, &generation_toolchain(pr.w.toolchain()), &foreign)?;
    pr.code = pr.w.code(&pr.p.dir, &foreign)?;
    if let Some(inst) = &pr.inst {
        crate::scripts::check_libraries(&pr.code, inst)?;
        crate::scripts::check_toolchain_for_cans(&cans, inst)?;
    }
    pr.cans = cans;
    pr.snapshot = Some(snapshot);
    pr.latest = Some(latest);
    Ok(())
}

/// Checks that the installed toolchain is the locked archive, with the locked Bazel and upstream inputs.
fn check_installed(e: &Env, latest: &Catalog, l: &Lock, inst: &Installed) -> Result<()> {
    // A published file never changes, so the latest list serves every lock.
    let archive = archive_here(e, latest, &l.toolchain_id, &l.toolchain_archive_sha256)?;
    if inst.record.archive_sha256 != archive {
        return Err(Error::new(Code::Integrity, format!("installed toolchain {} came from archive {}, not the locked {archive}: reinstall it", l.toolchain_id, inst.record.archive_sha256))
            .with("toolchain", l.toolchain_id.clone()));
    }
    if inst.manifest.bazel_version != l.bazel_version {
        return Err(Error::new(Code::Integrity, format!("rack.lock pins Bazel {}, but toolchain {} has {}", l.bazel_version, l.toolchain_id, inst.manifest.bazel_version)));
    }
    if locked_inputs(e, latest, inst)? != l.upstream_inputs_sha256 {
        return Err(Error::new(Code::Integrity, format!("toolchain {}'s upstream inputs are not the ones rack.lock pins", l.toolchain_id)));
    }
    Ok(())
}

pub(crate) fn frozen_staged(e: &Env, pr: &Prepared) -> Staged {
    let mut st = e.staged(&pr.p, &pr.w, pr.picked.clone(), pr.inst(), pr.releases.clone(), BTreeMap::new());
    st.cas_dir = pr.held.as_ref().map(|h| h.dir.clone());
    st.expect = Some(pr.l.cans.clone());
    st.without_tests_below = pr.leaves_tests;
    st.scripts = pr.scripts.clone();
    st.code = pr.code.clone();
    st.cans = pr.cans.clone();
    st
}

/// rack fetch's result.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FetchResult {
    pub toolchain: String,
    pub cans: Vec<CanRef>,
    pub prepared: bool,
}

/// What was built of one project: its program, or its library's interface.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Built {
    pub name: String,
    pub target: String,
    pub artifact_path: PathBuf,
    /// When it was built, where nothing has changed since and that build was used.
    pub unchanged_since: Option<Time>,
    /// How far a program's verdict reaches, where it says so: on macOS.
    pub reach: Option<Reach>,
    /// Whether a program was proved as a whole, which gives it its verdict; none for a library. It is not where the proofs
    /// of a library below it were not part of the build.
    pub verdict: Option<bool>,
    /// It has none because of its foreign code, whatever is proved of the libraries.
    pub over_foreign: bool,
}

/// rack build's result.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BuildResult {
    /// Whether its crates are given as a list, one or many: those of a workspace, and of a package with several programs.
    pub workspace: bool,
    pub built: Vec<Built>,
    pub toolchain: String,
    /// Every proof was part of the build, those of the cans too.
    pub proofs_checked: bool,
    /// The cans whose proofs were not.
    pub not_proved: Vec<NotProved>,
    /// The members below those asked for whose tests were not, by name.
    pub tests_not_proved: Vec<String>,
    /// How many proof steps ran, and how many results were taken from earlier builds or an import; none
    /// when the toolchain cannot take any, and every step ran, and where nothing was built.
    pub results: Option<Counts>,
}

/// One project's tests that ran and passed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Tested {
    pub name: String,
    /// The test target, or none for a project without tests.
    pub target: Option<String>,
    /// By name, in the order they ran.
    pub tests: Vec<String>,
    /// How many tests the name given left out.
    pub left_out: usize,
    /// When they passed, where nothing has changed since and they did not run again.
    pub unchanged_since: Option<Time>,
}

/// rack test's result.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TestResult {
    pub workspace: bool,
    pub tested: Vec<Tested>,
    pub passed: bool,
    /// The name of the tests that ran, or none for all.
    pub only: Option<String>,
    /// The cans whose proofs were not part of the run.
    pub not_proved: Vec<NotProved>,
    /// The members below those asked for whose tests were not, by name.
    pub tests_not_proved: Vec<String>,
}

/// rack verify's result.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VerifyResult {
    pub workspace: bool,
    /// The members verified, by name.
    pub verified: Vec<String>,
    pub toolchain: String,
    pub lock_sha256: String,
    pub proofs_checked: bool,
    /// The members below those asked for whose tests were not part of the run, by name.
    pub tests_not_proved: Vec<String>,
    pub trust_report_path: PathBuf,
    /// The foreign contracts that the proofs of each member take on trust, by its name.
    pub assumed: BTreeMap<String, Vec<crate::foreign::Assumed>>,
    /// The programs that Rattle can prove no more of than each of their crates, for their foreign code.
    pub over_foreign: Vec<String>,
    /// The crates whose build scripts ran.
    pub scripts: Vec<String>,
}

/// Runs `f` on a prepared project and closes it, whatever `f` gives.
fn with_prepared<T>(e: &Env, dir: &Path, pick: &Pick, offline: bool, f: impl FnOnce(&Prepared) -> Result<T>) -> Result<T> {
    let pr = prepare(e, dir, pick, offline)?;
    let result = f(&pr);
    crate::clear::tidy(e);
    pr.close()?;
    result
}

/// Has the crates given what the compiler asks for now that the build scripts have run ([`crate::asking::after_scripts`]).
fn ask_again(e: &Env, pr: &mut Prepared) -> Result<()> {
    if pr.scripts.is_empty() {
        return Ok(());
    }
    let given = crate::asking::after_scripts(e, &*(e.sandbox)()?, &frozen_staged(e, pr), pr.inst(), &pr.lock_bytes)?;
    if !given.is_empty() {
        e.progress.note(crate::asking::told_anew(&given));
        pr.w.asked = given;
        pr.code = pr.w.code(&pr.p.dir, &crate::archive::foreign_code_of(&pr.cans))?;
        crate::scripts::check_libraries(&pr.code, pr.inst())?;
    }
    Ok(())
}

/// [`with_prepared`], for a command that builds: the build scripts have run that had to, or, with `anew`, all of them.
fn with_scripts<T>(e: &Env, dir: &Path, pick: &Pick, offline: bool, anew: bool, f: impl FnOnce(&Prepared) -> Result<T>) -> Result<T> {
    let mut pr = prepare(e, dir, pick, offline)?;
    let result = crate::scripts::ready(e, &pr, anew, &|| Ok(())).and_then(|ran| {
        pr.scripts = ran;
        ask_again(e, &mut pr)?;
        f(&pr)
    });
    crate::clear::tidy(e);
    pr.close()?;
    result
}

/// Prepares the frozen inputs (rack fetch): it checks the lock, the toolchain and the catalog, and caches
/// and checks every locked archive. A later offline build needs nothing more.
pub fn fetch(e: &Env, dir: &Path) -> Result<FetchResult> {
    with_prepared(e, dir, &Pick::Here, false, |pr| {
        let step = e.progress.begin("proof results");
        fetch_results(e, pr)?;
        let none_here = !pr.l.cans.is_empty() && proved_by_registry(e, pr).iter().all(|(_, proved)| proved.here.is_none());
        step.done(match (crate::proofs::takes_results(&pr.inst().manifest), none_here) {
            (false, _) => takes_none(pr),
            (true, true) => "none: those for this platform are not published yet".into(),
            (true, false) => "what the registry publishes with the cans".into(),
        });
        Ok(FetchResult { toolchain: pr.l.toolchain_id.clone(), cans: refs(&pr.l.cans), prepared: true })
    })
}

/// A fresh path under the project's state folder for a run's exports, and the folder that holds
/// it, to remove afterwards.
pub(crate) fn export_dir(p: &Project) -> Result<(PathBuf, PathBuf)> {
    let parent = temp_dir(&p.state(""), "export-").map_err(|e| Error::wrap(Code::Io, e, "cannot make an export folder"))?;
    Ok((parent.join("out"), parent))
}

/// The files that a run leaves in the project's folder of reports: Bazel's build events; all that Bazel and the
/// compiler wrote; and, of a run of the tests, all that the tests wrote.
pub(crate) struct Reports {
    /// The command that runs.
    command: &'static str,
    events: &'static str,
    build: &'static str,
    tests: Option<&'static str>,
}

pub(crate) const BUILD_REPORTS: Reports = Reports { command: "build", events: "build-events.json", build: "build.log", tests: None };
pub(crate) const TEST_REPORTS: Reports = Reports { command: "test", events: "test-events.json", build: "test-build.log", tests: Some("test.log") };
/// Those of a build that compiles build scripts.
pub(crate) const SCRIPT_REPORTS: Reports = Reports { command: "build", events: "build-script-events.json", build: "build-script.log", tests: None };
/// Those of a build for a trace.
pub(crate) const TRACE_REPORTS: Reports = Reports { command: "trace", events: "trace-events.json", build: "trace.log", tests: None };
/// What rack verify says it checked, beside its log.
pub(crate) const TRUST_REPORT: &str = "trust-report.md";
const VERIFY_REPORTS: Reports = Reports { command: "verify", events: "verify-events.json", build: "verify.log", tests: None };

impl Reports {
    /// Keeps a run's reports, in place of those of the run before, and returns the run's result:
    /// a failed build, proof or test names the log that holds its whole message. The run's
    /// exports must still be there.
    pub(crate) fn keep(&self, p: &Project, r: Option<&StagedRun>, result: Result<()>) -> Result<()> {
        self.keep_nth(p, r, result, 0)
    }

    /// The same of a command's build after `before` others, whose reports it adds to.
    pub(crate) fn keep_nth(&self, p: &Project, r: Option<&StagedRun>, result: Result<()>, before: usize) -> Result<()> {
        let kept = self.write(p, r, before > 0);
        if let Ok(log @ Some(_)) = &kept {
            p.home().logged(self.command, log.as_deref(), result.is_err())?;
        }
        match (result, kept) {
            (Ok(()), kept) => kept.map(|_| ()),
            (Err(e), Ok(Some(log))) if matches!(e.code, Code::BuildFailed | Code::ProofFailed | Code::TestFailed | Code::Unfinished) => Err(e.with("log", log.to_string_lossy())),
            (Err(e), Ok(_)) => Err(e),
            (Err(e), Err(why)) => Err(e.with("logNotKept", why.to_string())),
        }
    }

    /// Writes the reports, and returns the log to read first: the tests', when they ran.
    fn write(&self, p: &Project, r: Option<&StagedRun>, adds: bool) -> Result<Option<PathBuf>> {
        let reports = p.reports("");
        let mut old: Vec<PathBuf> = [Some(self.events), Some(self.build), self.tests].into_iter().flatten().map(|name| reports.join(name)).collect();
        if let (Some(name), Ok(entries)) = (self.tests, fs::read_dir(&reports)) {
            // Each member's, of a run before: test.NAME.log.
            let of_member = |e: &fs::DirEntry| e.file_name().to_string_lossy().strip_prefix(name.trim_end_matches("log")).is_some_and(|rest| rest.ends_with(".log"));
            old.extend(entries.flatten().filter(of_member).map(|e| e.path()));
        }
        for path in old.into_iter().filter(|_| !adds) {
            match fs::remove_file(&path) {
                Err(e) if e.kind() != std::io::ErrorKind::NotFound => return Err(Error::wrap(Code::Io, e, format!("cannot replace {}", path.display()))),
                _ => {}
            }
        }
        let Some(outcome) = r.and_then(|r| r.outcome.as_ref()) else {
            return Ok(None);
        };
        let failed = |e, name: &str| Error::wrap(Code::Io, e, format!("cannot write {}", reports.join(name).display()));
        fs::create_dir_all(&reports).map_err(|e| Error::wrap(Code::Io, e, format!("cannot make {}", reports.display())))?;
        if let Some(events) = r.and_then(|r| r.events_log.as_ref()) {
            // Each event is a line of its own.
            let to = reports.join(self.events);
            if adds { append(&to, &fs::read(events).map_err(|e| failed(e, self.events))?) } else { fs::rename(events, to) }.map_err(|e| failed(e, self.events))?;
        }
        let mut log = reports.join(self.build);
        if adds {
            append(&log, outcome.diagnostics.as_bytes()).map_err(|e| failed(e, self.build))?;
        } else {
            rack_project::write_file_atomic(&log, outcome.diagnostics.as_bytes(), 0o644)?;
        }
        let Some(name) = self.tests else { return Ok(Some(log)) };
        // A project alone has one test target; each member of a workspace has its own log.
        for (target, tests) in &outcome.test_logs {
            let to = match target.strip_prefix('@').and_then(|t| t.split_once("//")) {
                Some((member, _)) => reports.join(format!("{}{member}.log", name.trim_end_matches("log"))),
                None => reports.join(name),
            };
            // The one to read first is that of tests that failed.
            if log.ends_with(self.build) || outcome.tests.get(target).is_some_and(|s| s != "PASSED") {
                log = to.clone();
            }
            // Bazel leaves its log executable.
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(tests, fs::Permissions::from_mode(0o644)).and_then(|()| fs::rename(tests, &to)).map_err(|e| failed(e, name))?;
        }
        Ok(Some(log))
    }
}

fn append(path: &Path, data: &[u8]) -> std::io::Result<()> {
    use std::io::Write;
    fs::File::options().create(true).append(true).open(path)?.write_all(data)
}

/// The members an operation is for, as a line of progress names them.
fn shown(st: &Staged, target: fn(&str) -> String) -> String {
    st.targets.iter().map(|n| st.label(n, &target(n))).collect::<Vec<_>>().join(", ")
}

/// What follows "every proof checked" where the tests of members below were no part of the run.
pub fn without_tests_of(tests_not_proved: &[String]) -> String {
    match tests_not_proved.len() {
        0 => String::new(),
        n => format!(", without the tests of {} below", count_of(n, "member")),
    }
}

/// What came of a build's proofs, for the end of its step.
pub(crate) fn proved(results: Option<&Counts>, not_proved: &[NotProved]) -> String {
    if !not_proved.is_empty() {
        return format!("your own proofs checked, not those of {}", names_of(not_proved));
    }
    match results.filter(|c| c.taken > 0) {
        Some(c) => format!("{} proved, {} taken", count_of(c.proved, "proof step"), count_of(c.taken, "result")),
        None => "every proof checked".into(),
    }
}

/// Each can of the project, and where the registry says that its proofs passed with the locked toolchain: on this
/// platform or not, and on which. The latest catalog says it, since a report may come after the lock was made.
pub(crate) fn proved_by_registry<'a>(e: &Env, pr: &'a Prepared) -> Vec<(&'a CanRecord, Proved<'a>)> {
    let latest = pr.latest.as_ref().expect("a prepared project holds the latest catalog");
    proved_by(e, latest, &pr.l.toolchain_id, pr.l.cans.iter().map(|can| (can.name.as_str(), can.version.as_str())))
}

/// The same of these cans, each by its name and version, by a catalog and with a toolchain.
pub(crate) fn proved_by<'a, 'n>(e: &Env, cat: &'a Catalog, toolchain: &str, cans: impl Iterator<Item = (&'n str, &'n str)>) -> Vec<(&'a CanRecord, Proved<'a>)> {
    let platform = e.manager.host.platform();
    cans.filter_map(|(name, version)| Some((record_of(cat, name, version)?, cat.proved(name, version, toolchain, &platform)))).collect()
}

/// Fetches the proof results that the registry publishes for this platform with the project's cans. Those for
/// another platform serve nothing here and are not asked for.
fn fetch_results(e: &Env, pr: &Prepared) -> Result<()> {
    if pr.asked.replace(true) {
        return Ok(());
    }
    let (toolchain, archive, cans) = (&pr.inst().manifest, &pr.inst().record.archive_sha256, proved_by_registry(e, pr));
    crate::proofs::fetch_published(e, toolchain, archive, cans.into_iter().filter_map(|(can, proved)| Some((can, proved.here?))))
}

/// `tincan, hexbite`
fn names_of(cans: &[NotProved]) -> String {
    cans.iter().map(|c| c.name.as_str()).collect::<Vec<_>>().join(", ")
}

/// Has a run of `st` leave out the proofs that it need not have: of each can that its members use and that neither the
/// registry proved for this platform nor this computer. `proved` is what the registry says of the cans of the graph.
pub(crate) fn leaves_out(e: &Env, inst: &Installed, proved: Vec<(&CanRecord, Proved)>, st: &mut Staged, purpose: Purpose) -> Vec<NotProved> {
    let able = crate::proofs::takes_results(&inst.manifest);
    let used = st.cans_used();
    let graph = st.expect.as_deref().unwrap_or_default();
    let left_out: Vec<NotProved> = proved
        .into_iter()
        .filter(|(can, _)| used.contains(&can.name))
        .filter(|(can, proved)| library(able, purpose, proved.here.is_some(), crate::proofs::proved_here(e, &inst.record.archive_sha256, &can.name, graph)) == Library::Without)
        .map(|(can, proved)| NotProved { name: can.name.clone(), version: can.version.clone(), platforms: proved.platforms.iter().map(|p| p.to_string()).collect(), tests_alone: !st.within_targets(&can.name) })
        .collect();
    st.without = left_out.iter().map(|can| can.name.clone()).collect();
    left_out
}

/// The same of a project.
fn without_here(e: &Env, pr: &Prepared, st: &mut Staged, purpose: Purpose) -> Vec<NotProved> {
    leaves_out(e, pr.inst(), proved_by_registry(e, pr), st, purpose)
}

/// Begins a run that leaves these out: the user is told of each by its name. It fails when a can's own source leaves this
/// platform out: Rattle builds no such can without its proofs, and would say so late, and of one can alone.
pub(crate) fn tell_left_out(e: &Env, st: &Staged, left_out: &[NotProved]) -> Result<()> {
    let platform = e.manager.host.platform();
    crate::without::check_targets(st, &platform)?;
    left_out.iter().for_each(|can| e.progress.warning(can.warning(&platform)));
    Ok(())
}

fn leave_out(e: &Env, pr: &Prepared, st: &mut Staged, purpose: Purpose) -> Result<Vec<NotProved>> {
    let left_out = without_here(e, pr, st, purpose);
    tell_left_out(e, st, &left_out)?;
    Ok(left_out)
}

/// Keeps what a run proved that took nothing, and that passed, with which cans it proved, so that later builds have it. What
/// cannot be kept is told, and is no fault of what was proved.
pub(crate) fn keep_proved(e: &Env, inst: &Installed, export_dir: &Path, graph: &[LockedCan]) {
    let archive = &inst.record.archive_sha256;
    if let Err(why) = crate::proofs::keep_all(e, archive, export_dir).and_then(|steps| crate::proofs::note_proved(e, archive, &steps, graph)) {
        e.progress.warning(format!("what was proved is not kept, so the next build does not have it: {why}"));
    }
}

/// What the step of the proof results comes to with a toolchain that cannot take any.
fn takes_none(pr: &Prepared) -> String {
    format!("none: toolchain {} takes none", pr.inst().id)
}

/// Fetches what the registry publishes with the project's cans, and says how many results are at hand for the builds of a command
/// that may take any.
fn begin_results(e: &Env, pr: &Prepared, purpose: Purpose) -> Result<()> {
    reusing(e, pr, purpose).map(drop)
}

/// The user's kept proof results, for a run of this project that may take them.
fn reusing<'a>(e: &'a Env<'a>, pr: &Prepared, purpose: Purpose) -> Result<Option<Reusing<'a>>> {
    let (toolchain, archive) = (&pr.inst().manifest, &pr.inst().record.archive_sha256);
    if !rack_project::reuse(true, purpose).takes {
        return Reusing::start(e, toolchain, archive, purpose);
    }
    let step = e.progress.begin("proof results");
    if !crate::proofs::takes_results(toolchain) {
        let reusing = Reusing::start(e, toolchain, archive, purpose)?;
        step.done(takes_none(pr));
        return Ok(reusing);
    }
    if !pr.offline {
        fetch_results(e, pr)?;
    }
    let reusing = Reusing::start(e, toolchain, archive, purpose)?;
    step.done(format!("{} at hand", count_of(reusing.as_ref().map_or(0, Reusing::at_hand), "result")));
    Ok(reusing)
}

/// Leaves the report of what the builds of a command proved so far in place of the last build's. `whole` says that they passed:
/// then all the cans whose proofs they had are proved. It returns the report.
fn keep_report(e: &Env, pr: &Prepared, so_far: &SoFar, whole: bool, not_proved: &[NotProved], tests_not_proved: &[String]) -> Result<Report> {
    let reports = pr.p.reports("");
    let toolchain = pr.inst().record.archive_sha256.clone();
    if whole && not_proved.is_empty() {
        crate::proofs::note_proved(e, &toolchain, &so_far.steps, &pr.l.cans)?;
    }
    let not_proved = not_proved.iter().map(|can| rack_registry::key(&can.name, &can.version)).collect();
    let report = Report { schema: 1, toolchain_archive_sha256: toolchain, steps: so_far.steps.clone(), not_proved, tests_not_proved: tests_not_proved.to_vec() };
    fs::create_dir_all(&reports).map_err(|e| Error::wrap(Code::Io, e, format!("cannot make {}", reports.display())))?;
    let data = serde_json::to_vec_pretty(&report).map_err(|e| Error::wrap(Code::Internal, e, "cannot write the report of the proof results"))?;
    rack_project::write_file_atomic(&reports.join(crate::proofs::REPORT), &data, 0o644)?;
    Ok(report)
}

/// Builds the project, or the members picked, frozen from the lock (rack build), every proof
/// checked, and exports each program to out/NAME in the project's home, mode 0755, and each library's compiled
/// crate to out/NAME.EXT. Of each member of which the last build left what a build now would make, that
/// build is used, and only the others are built.
pub fn build(e: &Env, dir: &Path, pick: &Pick, offline: bool) -> Result<BuildResult> {
    with_scripts(e, dir, pick, offline, false, |pr| build_in(e, pr))
}

fn build_in(e: &Env, pr: &Prepared) -> Result<BuildResult> {
    let (mut there, mut changed) = (BTreeMap::new(), vec![]);
    let mut st = frozen_staged(e, pr);
    let mut not_proved = without_here(e, pr, &mut st, Purpose::Build);
    let mut left_out = BTreeSet::new();
    for (name, found) in built_already(e, pr, &st)? {
        match found {
            Found::Built { at, reach, without, .. } => {
                say_reach(e, &name, reach.as_ref());
                left_out.extend(without.iter().cloned());
                let whole = !st.lacks_any(&name, &without);
                there.insert(name, (at, reach, whole));
            }
            Found::Build { why } => {
                let of = if pr.picked.len() == 1 { String::new() } else { format!("{name} ") };
                why.iter().for_each(|why| e.progress.note(format!("builds {of}again: {why}")));
                left_out.extend(st.without_below(&name));
                changed.push(name);
            }
        }
    }
    let none = || BuildResult { workspace: pr.w.is_apart(), built: vec![], toolchain: pr.l.toolchain_id.clone(), proofs_checked: true, not_proved: vec![], tests_not_proved: vec![], results: None };
    let mut r = if changed.is_empty() { none() } else { build_prepared(e, pr, changed, Purpose::Build)? };
    for (name, (at, reach, whole)) in there {
        r.built.push(Built { target: st.label(&name, &name), artifact_path: pr.p.state(OUT).join(st.first_artifact(&name)), unchanged_since: Some(at), reach, verdict: st.verdict(&name).map(|_| whole && !st.no_verdict_over_foreign(&name)), over_foreign: st.no_verdict_over_foreign(&name), name });
    }
    not_proved.retain(|can| left_out.contains(&can.name));
    (r.proofs_checked, r.not_proved) = (not_proved.is_empty(), not_proved);
    // Of all the members picked: those that were not built now were built with their tests before.
    r.tests_not_proved = st.tests_not_proved()?;
    r.built.sort_by_key(|b| pr.picked.iter().position(|n| *n == b.name));
    Ok(r)
}

/// The files that a program needs to start, by name, the program itself among them: on macOS its foreign code is in another.
pub(crate) type Files = BTreeMap<String, Vec<u8>>;

/// Where the last build left those of the program of this member.
fn program_paths(st: &Staged, p: &Project, name: &str) -> crate::laid::Paths {
    st.program_files(name).into_iter().map(|file| (file.clone(), p.state(OUT).join(file))).collect()
}

fn program_files(st: &Staged, p: &Project, name: &str) -> Result<Files> {
    program_paths(st, p, name).into_iter().map(|(file, at)| fs::read(&at).map(|data| (file, data)).map_err(|err| Error::wrap(Code::Io, err, format!("cannot read {}", at.display())))).collect()
}

/// Builds the programs of one package for [`crate::install`], those picked, and gives what was built, what `take` makes of the files to install and the
/// project's lock. It uses what the last build left, as [`build`] does; with `prove`, it takes no proof result, and builds whatever is there.
pub(crate) fn build_program<T>(e: &Env, dir: &Path, package: &str, pick: &Pick, (offline, prove): (bool, bool), take: impl FnOnce(crate::laid::Laid) -> Result<T>) -> Result<(BuildResult, T, Lock)> {
    with_scripts(e, dir, pick, offline, prove, |pr| {
        let r = if prove { build_prepared(e, pr, pr.picked.clone(), Purpose::Verify)? } else { build_in(e, pr)? };
        // While the project is held, so that no other build replaces them.
        let st = frozen_staged(e, pr);
        let programs = pr.picked.iter().map(|name| (st.member(name).program().to_string(), program_paths(&st, &pr.p, name))).collect();
        Ok((r, take(crate::laid::lay(package, &programs, pr.scripts.get(package))?)?, pr.l.clone()))
    })
}

/// The records of one member of what `st` stages, whose project is `p`.
fn records(p: &Project, st: &Staged, name: &str) -> Records {
    Records::of(p, name, st.first_artifact(name))
}

/// All that a build of the member `name` is made from, with these files of the project's.
fn inputs(pr: &Prepared, st: &Staged, name: &str, files: BTreeMap<String, String>) -> Inputs {
    Inputs::new(&pr.inst().record.archive_sha256, st.options(name), &pr.lock_bytes, files, st.without_below(name))
}

/// Of each member picked, whether what the last build left is what a build now would make, as `st` says it.
fn built_already(e: &Env, pr: &Prepared, st: &Staged) -> Result<Vec<(String, Found)>> {
    let mut files = st.target_files_now()?;
    let toolchain = &pr.inst().record.archive_sha256;
    let look = |name: &String| {
        let now = inputs(pr, st, name, files.remove(name).unwrap_or_default());
        Ok((name.clone(), records(&pr.p, st, name).look(&now, |key| crate::proofs::imported_now(e, toolchain, key))?))
    };
    pr.picked.iter().map(look).collect()
}

/// Takes back the records that a run of `st` puts in doubt: one that failed on the very inputs of such a build or pass.
/// `read` are the files that the run read, by member, and `toolchain` the digest of its archive.
pub(crate) fn take_back(e: &Env, p: &Project, st: &Staged, (toolchain, lock): (&str, &[u8]), read: &BTreeMap<String, BTreeMap<String, String>>, work: &Work, ended: Ended) {
    for (name, files) in read {
        let inputs = Inputs::new(toolchain, st.options(name), lock, files.clone(), st.without_below(name));
        if let Err(why) = records(p, st, name).did_not_pass(&inputs, work, ended) {
            e.progress.warning(format!("what is on record of {name} was made from the same files, and cannot be removed, so rack may go on using it: {why}"));
        }
    }
}

/// Says what the verdict of a program that can start threads does not cover, on a Mac.
pub(crate) fn say_reach(e: &Env, name: &str, reach: Option<&Reach>) {
    reach.iter().flat_map(|r| r.thread_notes()).for_each(|note| e.progress.note(format!("{name}: {note}")));
}

/// Builds these members, whatever is there of them, in as many builds as they need. Where one fails, those after it are not made,
/// and those before it count: what they left is there, and on record.
fn build_prepared(e: &Env, pr: &Prepared, names: Vec<String>, purpose: Purpose) -> Result<BuildResult> {
    let s = (e.sandbox)()?;
    let (_, parent) = export_dir(&pr.p)?;
    let result = (|| {
        let mut all = Staged { targets: names, ..frozen_staged(e, pr) };
        let rounds = rounds(e, pr, &all.targets, purpose)?;
        if purpose != Purpose::Verify {
            begin_results(e, pr, purpose)?;
        }
        let not_proved = leave_out(e, pr, &mut all, purpose)?;
        let tests_not_proved = all.tests_not_proved()?;
        // The last build's, which this one's takes the place of.
        remove_report(pr)?;
        let mut so_far = SoFar::new(&parent)?;
        let step = e.progress.begin("build");
        let mut built = Vec::new();
        let mut reaches = Vec::new();
        for (n, round) in rounds.iter().enumerate() {
            say(e, round, (n, rounds.len()));
            let out = parent.join(format!("out-{n}"));
            let one = build_round(e, pr, &*s, Order { round, purpose, n, out: &out }, &mut so_far, (&not_proved, &tests_not_proved));
            let _ = rack_project::remove_tree(&out);
            let (made, reach) = one.map_err(|err| not_built(err, &rounds[n + 1..]))?;
            built.extend(made);
            reaches.extend(reach);
        }
        let results = takes_results(&pr.inst().manifest).then(|| counts_of(&so_far.steps)).filter(|_| purpose != Purpose::Verify);
        step.done(format!("{}{}", proved(results.as_ref(), &not_proved), without_tests_of(&tests_not_proved)));
        let step = e.progress.begin("result");
        step.done(built.iter().map(|b: &Built| b.name.as_str()).collect::<Vec<_>>().join(", "));
        reaches.iter().for_each(|(name, reach)| say_reach(e, name, Some(reach)));
        Ok(BuildResult { workspace: pr.w.is_apart(), built, toolchain: pr.l.toolchain_id.clone(), proofs_checked: not_proved.is_empty(), not_proved, tests_not_proved, results })
    })();
    let _ = rack_project::remove_tree(&parent);
    result
}

/// Removes the report of the proof results that the last build left.
fn remove_report(pr: &Prepared) -> Result<()> {
    let at = pr.p.reports("").join(crate::proofs::REPORT);
    match fs::remove_file(&at) {
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(Error::wrap(Code::Io, e, format!("cannot replace {}", at.display()))),
        _ => Ok(()),
    }
}

/// One of a command's builds: which it is, what for, how many came before it, and where it exports to.
struct Order<'a> {
    round: &'a Round,
    purpose: Purpose,
    n: usize,
    out: &'a Path,
}

/// Runs one of the builds that run no code of the project's, with what may be taken, and keeps what it proved for those after it and
/// for the user, whether it passed or not. `run` makes the build. It returns the build's run, and how it ended.
fn prove_round(e: &Env, pr: &Prepared, order: &Order, st: &mut Staged, so_far: &mut SoFar, run: impl FnOnce(&Staged) -> (Option<StagedRun>, Result<()>)) -> (Option<StagedRun>, Result<()>, Result<()>) {
    let (toolchain, archive) = (&pr.inst().manifest, &pr.inst().record.archive_sha256);
    let from_scratch = order.purpose == Purpose::Verify;
    let reusing = match Reusing::start(e, toolchain, archive, order.purpose) {
        Ok(reusing) => reusing,
        Err(err) => return (None, Err(err), Ok(())),
    };
    st.results = takes_results(toolchain).then(|| so_far.given(reusing.as_ref().map(Reusing::given), true));
    let (run, err) = run(st);
    let kept = (|| {
        if st.results.is_none() {
            return Ok(());
        }
        // What a build that failed did prove is kept too.
        let (steps, made) = so_far.take_in(order.out, err.is_ok())?;
        if let Some(r) = &reusing {
            so_far.imported.extend(r.keep(&steps, &made)?);
        } else if from_scratch && err.is_ok() {
            // What cannot be kept is told, and is no fault of what was proved.
            if let Err(why) = crate::proofs::keep_made(e, archive, &made) {
                e.progress.warning(format!("what was proved is not kept, so the next build does not have it: {why}"));
            }
        }
        if err.is_ok() { so_far.note(e, pr, order.round, run.as_ref()) } else { Ok(()) }
    })();
    (run, err, kept)
}

/// Makes one build of rack build, and leaves what it made of the members that it is for, with a record of each.
fn build_round(e: &Env, pr: &Prepared, s: &dyn rack_bazel::Confine, order: Order, so_far: &mut SoFar, (not_proved, tests_not_proved): (&[NotProved], &[String])) -> Result<(Vec<Built>, Vec<(String, Reach)>)> {
    let mut st = order.round.staged(e, pr);
    without_here(e, pr, &mut st, order.purpose);
    e.progress.working_on(shown(&st, str::to_string));
    let (run, err, kept) = prove_round(e, pr, &order, &mut st, so_far, |st| build_staged(e.cancel, s, st, order.out));
    let ended = run.as_ref().zip(err.as_ref().err()).map(|(run, err)| (run, run.ended_with(err, &st)));
    if let Some((run, ended)) = ended {
        take_back(e, &pr.p, &st, (&pr.inst().record.archive_sha256, &pr.lock_bytes), &run.read, &Work::Build, ended);
    }
    let report = kept.and_then(|()| (st.results.is_some() && order.purpose != Purpose::Verify).then(|| keep_report(e, pr, so_far, err.is_ok(), not_proved, tests_not_proved)).transpose());
    let built = BUILD_REPORTS.keep_nth(&pr.p, run.as_ref(), err, order.n);
    if let (Err(_), Err(why)) = (&built, &report) {
        e.progress.warning(format!("the build's proof results are not kept: {why}"));
    }
    built?;
    let report = report?;
    if order.purpose == Purpose::Verify && st.results.is_some() {
        crate::proofs::note_proved(e, &pr.inst().record.archive_sha256, &so_far.steps, &pr.l.cans)?;
    }
    if !order.round.asked {
        return Ok((vec![], vec![]));
    }
    let run = run.expect("a finished build has its run");
    let dest = pr.p.state(OUT);
    fs::create_dir_all(&dest).map_err(|err| Error::wrap(Code::Io, err, format!("cannot make {}", dest.display())))?;
    let mut built: Vec<Built> = Vec::new();
    // Of each program, the digest of each file written.
    let mut made: BTreeMap<String, BTreeMap<String, String>> = BTreeMap::new();
    for (name, a) in &run.artifacts {
        let base = a.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        // Bazel names a program by its crate.
        let base = if base == *name { st.first_artifact(name) } else { base };
        let mut from = fs::File::open(a).map_err(|err| Error::wrap(Code::Io, err, format!("cannot read the built {base}")))?;
        let mode = if st.member(name).manifest.kind == "bin" { 0o755 } else { 0o644 };
        let target = dest.join(&base);
        let (_, sha256) = rack_project::copy_file_atomic(&target, &mut from, mode)?;
        let files = made.entry(name.clone()).or_default();
        files.insert(base.clone(), sha256);
        match built.last_mut().filter(|b| b.name == *name) {
            None => {
                let reach = run.reach.get(name).cloned();
                if reach.is_some() {
                    let file = Reach::file_name(name);
                    let from = a.with_file_name(&file);
                    let said = fs::read(&from).map_err(|err| Error::wrap(Code::Io, err, format!("cannot read the built {file}")))?;
                    rack_project::write_file_atomic(&dest.join(&file), &said, 0o644)?;
                    files.insert(file, rack_project::sha256(&said));
                }
                built.push(Built { name: name.clone(), target: st.label(name, name), artifact_path: target, unchanged_since: None, reach, verdict: st.verdict(name), over_foreign: st.no_verdict_over_foreign(name) })
            }
            Some(b) if base.ends_with(".rti") => b.artifact_path = target,
            Some(_) => {}
        }
    }
    for (name, files) in run.read {
        let made = Artifacts { files: made.remove(&name).unwrap_or_default(), proofs: report.clone() };
        if let Err(why) = records(&pr.p, &st, &name).built(inputs(pr, &st, &name, files), so_far.imported.clone(), made) {
            e.progress.warning(format!("this build of {name} is not on record, so the next one builds again: {why}"));
        }
    }
    Ok((built, run.reach.into_iter().collect()))
}

/// Runs the tests of the project, or of the members picked, frozen from the lock (rack test),
/// every proof checked. A project without tests is built, and its result says that it has none. With
/// `only` the same is built and proved, and of the tests only those of that name run: the one whose whole name it is, or
/// else each whose name contains it. A name that no test of the members picked has fails with INVALID_ARGUMENT.
///
/// The tests of a member that passed on all that they would be made from now are not run, unless `again` asks for it. Whether
/// a name names a test is known of all the members together, so with `only` either all of them are tested or none.
pub fn test(e: &Env, dir: &Path, pick: &Pick, offline: bool, only: Option<&str>, again: bool) -> Result<TestResult> {
    only.map_or(Ok(()), crate::named::validate)?;
    with_scripts(e, dir, pick, offline, false, |pr| {
        let mut st = frozen_staged(e, pr);
        let mut not_proved = without_here(e, pr, &mut st, Purpose::Test);
        let mut without_now = BTreeSet::new();
        let mut files = st.target_files_now()?;
        let toolchain = &pr.inst().record.archive_sha256;
        let (mut there, mut complete, mut changed) = (vec![], vec![], vec![]);
        for name in &pr.picked {
            let now = inputs(pr, &st, name, files.remove(name).unwrap_or_default());
            match records(&pr.p, &st, name).look_tests(only, again, &now, |key| crate::proofs::imported_now(e, toolchain, key))? {
                FoundTests::Passed { at, target, tests, left_out, all, without } => {
                    without_now.extend(without);
                    complete.push(all);
                    there.push(Tested { name: name.clone(), target, tests, left_out, unchanged_since: Some(at) });
                }
                FoundTests::Run { why } => changed.push((name.clone(), why)),
            }
        }
        if let Some(name) = only.filter(|_| changed.is_empty() && there.iter().all(|t| t.tests.is_empty())) {
            // What a run would say is known where every test is on record.
            match complete.into_iter().collect::<Option<Vec<Passed>>>() {
                Some(all) => {
                    let whole = all.iter().flat_map(|p| p.tests.iter().chain(&p.ignored)).any(|t| t == name);
                    let ignored: Vec<&str> = all.iter().flat_map(|p| &p.ignored).filter(|t| if whole { *t == name } else { t.contains(name) }).map(String::as_str).collect();
                    let every = all.iter().flat_map(|p| p.tests.iter().chain(&p.ignored)).map(String::as_str).collect();
                    return Err(crate::named::refused(name, &pr.picked, &ignored, every));
                }
                None => changed = pr.picked.iter().map(|n| (n.clone(), None)).collect(),
            }
        }
        for (name, why) in &changed {
            let of = if pr.picked.len() == 1 { String::new() } else { format!("{name} ") };
            why.iter().for_each(|why| e.progress.note(format!("tests {of}again: {why}")));
        }
        if !changed.is_empty() {
            let names = if only.is_some() { std::mem::take(&mut there); pr.picked.clone() } else { changed.into_iter().map(|(name, _)| name).collect() };
            if only.is_some() {
                without_now.clear();
            }
            names.iter().for_each(|name| without_now.extend(st.without_below(name)));
            there.extend(test_prepared(e, pr, names, only)?);
        }
        not_proved.retain(|can| without_now.contains(&can.name));
        there.sort_by_key(|t| pr.picked.iter().position(|n| *n == t.name));
        Ok(TestResult { workspace: pr.w.is_apart(), tested: there, passed: true, only: only.map(str::to_string), not_proved, tests_not_proved: st.tests_not_proved()? })
    })
}

/// Runs the tests of these members, or those of the name `only`, whatever is on record of them, in as many builds as they need. What
/// others need of a large member is proved first, in builds that run no test and whose results are kept. Tests that fail do not
/// keep those of the builds after them from running.
fn test_prepared(e: &Env, pr: &Prepared, names: Vec<String>, only: Option<&str>) -> Result<Vec<Tested>> {
    let s = (e.sandbox)()?;
    let (_, parent) = export_dir(&pr.p)?;
    let result = (|| {
        let mut all = Staged { targets: names, ..frozen_staged(e, pr) };
        let (first, then) = rounds_of_tests(e, pr, &all.targets)?;
        begin_results(e, pr, Purpose::Test)?;
        let not_proved = leave_out(e, pr, &mut all, Purpose::Test)?;
        let without = without_tests_of(&all.tests_not_proved()?);
        let mut so_far = SoFar::new(&parent)?;
        let step = e.progress.begin("build and tests");
        let of = first.len() + then.len();
        for (n, round) in first.iter().enumerate() {
            say(e, round, (n, of));
            let out = parent.join(format!("out-{n}"));
            let mut st = round.staged(e, pr);
            without_here(e, pr, &mut st, Purpose::Build);
            e.progress.working_on(shown(&st, str::to_string));
            let order = Order { round, purpose: Purpose::Build, n, out: &out };
            let (run, err, kept) = prove_round(e, pr, &order, &mut st, &mut so_far, |st| build_staged(e.cancel, &*s, st, &out));
            let built = TEST_REPORTS.keep_nth(&pr.p, run.as_ref(), err, n);
            let _ = rack_project::remove_tree(&out);
            built.and(kept).map_err(|err| not_built(err, &then))?;
        }
        let (mut tested, mut failed, mut chosen) = (vec![], None::<Error>, vec![]);
        for (i, round) in then.iter().enumerate() {
            let n = first.len() + i;
            say(e, round, (n, of));
            let out = parent.join(format!("out-{n}"));
            let one = test_round(e, pr, &*s, Order { round, purpose: Purpose::Test, n, out: &out }, &so_far, only);
            let _ = rack_project::remove_tree(&out);
            match one {
                Ok(one) => {
                    tested.extend(one.tested);
                    chosen.extend(one.chosen);
                }
                Err(err) if err.code == Code::TestFailed => {
                    failed = Some(match failed.take() {
                        Some(before) => both_failed(before, err),
                        None => err,
                    });
                }
                Err(err) => {
                    let err = match failed.take() {
                        Some(tests) => after_failed(tests, err),
                        None => err,
                    };
                    return Err(not_built(err, &then[i + 1..]));
                }
            }
        }
        if let Some(failed) = failed {
            // Those of the builds that passed too.
            let left = failed.number(NOT_RUN).unwrap_or(0) + chosen.iter().map(|c| c.left_out as i64).sum::<i64>();
            return Err(if left == 0 { failed } else { failed.with(NOT_RUN, left).hint(crate::named::did_not_run(left as usize)) });
        }
        if let Some(name) = only.filter(|_| chosen.iter().all(|c| c.ran == 0)) {
            return Err(crate::named::refused_by(name, &all.targets, &chosen));
        }
        let how = match (not_proved.is_empty(), takes_results(&pr.inst().manifest)) {
            (false, _) => format!("your own proofs checked, not those of {}", names_of(&not_proved)),
            (true, true) => "each proof checked or its result taken".into(),
            (true, false) => "every proof checked".into(),
        };
        let ran = if tested.iter().all(|t: &Tested| t.target.is_none()) { "no tests".into() } else { format!("{} passed", count_of(tested.iter().map(|t| t.tests.len()).sum(), "test")) };
        step.done(format!("{how}{without}, {ran}"));
        Ok(tested)
    })();
    let _ = rack_project::remove_tree(&parent);
    result
}

/// In a failure's details: how many tests a name left out.
const NOT_RUN: &str = "notRun";

/// The failure of the tests of two builds.
fn both_failed(first: Error, second: Error) -> Error {
    const FAILED: &str = "tests failed: ";
    let first_left = first.number(NOT_RUN).unwrap_or(0);
    let mut both = first;
    both.message = format!("{}, {}", both.message, second.message.strip_prefix(FAILED).unwrap_or(&second.message));
    if let Some(left) = second.number(NOT_RUN) {
        both = both.with(NOT_RUN, left + first_left);
    }
    both.failures.extend(second.failures);
    both
}

/// The failure of a build that ended a command, with the tests that failed in those before it.
fn after_failed(tests: Error, err: Error) -> Error {
    let mut both = err;
    both.message = format!("{}; and before it {}", both.message, tests.message);
    both.failures.extend(tests.failures);
    both
}

/// What one build that ran tests gives: the members that it was for, and, where the tests were chosen by a name, those that there are and
/// that ran.
struct TestedRound {
    tested: Vec<Tested>,
    chosen: Vec<rack_bazel::Chosen>,
}

/// Runs the tests of the members that one build is for. Where they are chosen by a name that none of them has, the build has passed all
/// the same: another's may have it.
fn test_round(e: &Env, pr: &Prepared, s: &dyn rack_bazel::Confine, order: Order, so_far: &SoFar, only: Option<&str>) -> Result<TestedRound> {
    // Read-only, and nothing is taken out: the project's own code runs beside them.
    let mut st = Staged { only: only.map(str::to_string), ..order.round.staged(e, pr) };
    without_here(e, pr, &mut st, Purpose::Test);
    let reusing = Reusing::start(e, &pr.inst().manifest, &pr.inst().record.archive_sha256, Purpose::Test)?;
    st.results = reusing.as_ref().map(|r| so_far.given(Some(r.given()), false));
    let imported = reusing.as_ref().map(Reusing::imported_at_hand).transpose()?.unwrap_or_default();
    e.progress.working_on(shown(&st, str::to_string));
    let (mut run, mut err) = test_staged(e.cancel, s, &st, order.out);
    // Before the logs become the project's. None of a build that did not get to the tests.
    let chosen = match run.as_ref().and_then(|r| r.outcome.as_ref()) {
        Some(o) if only.is_some() => o.chosen_tests()?,
        _ => BTreeMap::new(),
    };
    if err.as_ref().is_err_and(|err| err.code == Code::InvalidArgument) && !chosen.is_empty() && chosen.values().all(|c| c.ran == 0) {
        err = Ok(());
        let left = |n: &String| Some((n.clone(), chosen.get(&st.label(n, &rack_project::test_target(n)))?.left_out));
        run.as_mut().expect("tests that were chosen have their run").left_out = st.targets.iter().filter_map(left).collect();
    }
    if let (Some(run), Err(err)) = (&run, &err) {
        take_back(e, &pr.p, &st, (&pr.inst().record.archive_sha256, &pr.lock_bytes), &run.read, &Work::Tests(tests_of(only)), run.ended_with(err, &st));
    }
    let outcome = run.as_ref().and_then(|r| r.outcome.as_ref());
    let (passed, ignored) = (outcome.map_or(Ok(BTreeMap::new()), |o| o.passed_tests()), outcome.map_or(Ok(BTreeMap::new()), |o| o.ignored_tests()));
    TEST_REPORTS.keep_nth(&pr.p, run.as_ref(), err, order.n)?;
    let (mut passed, mut ignored, run) = (passed?, ignored?, run.expect("finished tests have their run"));
    let mut tested = vec![];
    for (name, files) in run.read {
        let target = (!run.untested.contains(&name)).then(|| st.label(&name, &rack_project::test_target(&name)));
        let of = |all: &mut BTreeMap<String, Vec<String>>| target.as_ref().and_then(|t| all.remove(t)).unwrap_or_default();
        let (tests, left_out) = (of(&mut passed), run.left_out.get(&name).copied().unwrap_or(0));
        let ignored = if only.is_some() { vec![] } else { of(&mut ignored) };
        let pass = Passed { only: only.map(str::to_string), target: target.clone(), tests: tests.clone(), ignored, left_out };
        if let Err(why) = records(&pr.p, &st, &name).passed(inputs(pr, &st, &name, files), imported.clone(), pass) {
            e.progress.warning(format!("that the tests of {name} passed is not on record, so the next `rack test` runs them again: {why}"));
        }
        tested.push(Tested { name, target, tests, left_out, unchanged_since: None });
    }
    Ok(TestedRound { tested, chosen: chosen.into_values().collect() })
}

/// rack check's result.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CheckResult {
    pub workspace: bool,
    /// Each project checked, by name, with its target.
    pub checked: Vec<(String, String)>,
    /// The name that the functions checked start with, or all of them.
    pub only: Option<String>,
    pub toolchain: String,
}

/// Checks the project's crate and its tests quickly (rack check): their syntax, types and contracts
/// and every function's goals, or those of the functions whose names start with `only`, and of
/// what they use. It is no build: it links no proof, takes the contracts of the project's cans as
/// they are, runs no test and gives no verdict. It uses the frozen inputs as a build does, but
/// checks only those files of the toolchain that it reads.
/// Members are checked one after another, dependencies first, and the first that fails ends it.
pub fn check(e: &Env, dir: &Path, pick: &Pick, offline: bool, only: Option<&str>) -> Result<CheckResult> {
    let picked = |o: &Open| if only.is_some() { o.picked_one(pick, "a check of some functions").map(|n| vec![n]) } else { o.picked(pick) };
    let mut pr = prepare_with(e, dir, offline, picked, Some(needed(e, offline, |m, _, id| m.hold_toolchain(id))))?;
    let result = check_with_scripts(e, &mut pr, only);
    crate::clear::tidy(e);
    pr.close()?;
    result
}

/// In a failed check's details: the members after the one that failed, which it did not get to.
pub const NOT_CHECKED: &str = "notChecked";

/// Runs the build scripts that have to run, and then checks.
fn check_with_scripts(e: &Env, pr: &mut Prepared, only: Option<&str>) -> Result<CheckResult> {
    // Whole before Bazel reads it, and once for a check.
    let whole = std::cell::Cell::new(false);
    let check = |pr: &Prepared| {
        if !whole.get() {
            pr.inst().verify(e.cancel)?;
            whole.set(true);
        }
        Ok(())
    };
    let ran = crate::scripts::ready(e, pr, false, &|| check(pr))?;
    pr.scripts = ran;
    ask_again(e, pr)?;
    check_prepared(e, pr, &|| check(pr), only)
}

fn check_prepared(e: &Env, pr: &Prepared, check_toolchain: &dyn Fn() -> Result<()>, only: Option<&str>) -> Result<CheckResult> {
    let s = (e.sandbox)()?;
    let inventory = pr.inst().inventory()?;
    let mut checked = Vec::new();
    let step = e.progress.begin("check");
    for (n, name) in pr.picked.iter().enumerate() {
        let st = Staged { targets: vec![name.clone()], ..frozen_staged(e, pr) };
        check_one(e, pr, &*s, &st, &inventory, check_toolchain, only).map_err(|err| match &pr.picked[n + 1..] {
            [] => err,
            rest => err.with(NOT_CHECKED, rest.join(",")),
        })?;
        checked.push((name.clone(), st.label(name, name)));
    }
    step.done("no open goals");
    Ok(CheckResult { workspace: pr.w.is_apart(), checked, only: only.map(str::to_string), toolchain: pr.l.toolchain_id.clone() })
}

/// A crate as the compiler is given it, for a program of its toolchain that reads the crate's sources itself.
pub struct Compiled {
    pub name: String,
    /// Its root's path, from its folder.
    pub root: String,
    /// The contents of the interfaces that it is compiled with, each by its crate's name, in the compiler's order.
    pub interfaces: Vec<(String, Vec<u8>)>,
    /// What its build script gave it.
    pub written: Written,
}

/// The crate of the project in `dir`, or the program `bin` of it, with the interfaces that the last `rack check` prepared for its lock; nothing if none has prepared them
/// since the lock or the toolchain changed. It prepares nothing, and does not use the network.
pub fn compiled(e: &Env, dir: &Path, bin: Option<&str>) -> Result<Option<Compiled>> {
    let pick = bin.map_or(Pick::Here, |bin| Pick::Bin(Box::new(Pick::Here), bin.into()));
    let mut pr = prepare_with(e, dir, true, |o: &Open| o.picked_one(&pick, "what its names are").map(|n| vec![n]), Some(needed(e, true, |m, _, id| m.hold_toolchain(id))))?;
    let read = (|| {
        let Some(ran) = crate::scripts::there(e, &pr)? else { return Ok(None) };
        pr.scripts = ran;
        let st = frozen_staged(e, &pr);
        let st = Staged { targets: pr.picked.clone(), ..st };
        let inventory = pr.inst().inventory()?;
        let prepared = e.manager.dirs.prepared();
        let q = Quick::new(&st, &inventory, &|| Ok(()), &prepared, &pr.inst().record.archive_sha256, &pr.lock_bytes, &|_| {})?;
        let Some(_held) = q.hold(&prepared, e.lock_wait)? else { return Ok(None) };
        let Some(interfaces) = q.interfaces()? else { return Ok(None) };
        let m = st.member(&pr.picked[0]);
        let root = m.root(&st.top);
        Ok(Some(Compiled { name: pr.picked[0].clone(), root, interfaces, written: q.written()? }))
    })();
    pr.close()?;
    read
}

/// Checks the one target of `st`.
fn check_one(e: &Env, pr: &Prepared, s: &dyn rack_bazel::Confine, st: &Staged, inventory: &rack_toolchain::Inventory, check_toolchain: &dyn Fn() -> Result<()>, only: Option<&str>) -> Result<()> {
    let name = &st.targets[0];
    let say = |line: &str| e.progress.note(line);
    let q = Quick::new(st, inventory, check_toolchain, &e.manager.dirs.prepared(), &pr.inst().record.archive_sha256, &pr.lock_bytes, &say)?;
    let start = || reusing(e, pr, Purpose::Check);
    let q = q.with_results(&start);
    let _held = q.prepare(e.cancel, s, &e.manager.dirs.prepared(), rack_project::Wait { limit: e.lock_wait, progress: &e.progress, stop: &|| e.cancel.is_cancelled() })?;
    e.progress.working_on(match only {
        Some(only) => format!("the functions of {name} whose names start with {only}"),
        None => format!("{name} and its tests"),
    });
    let reports = pr.p.reports("");
    let log = reports.join("check.log");
    match fs::remove_file(&log) {
        Err(err) if err.kind() != std::io::ErrorKind::NotFound => return Err(Error::wrap(Code::Io, err, format!("cannot replace {}", log.display()))),
        _ => {}
    }
    let failed = |code: Code, what: &str, report: String| {
        let err = st.explained(rack_bazel::compiler_error(Error::new(code, what), &report));
        let kept = fs::create_dir_all(&reports).and_then(|()| fs::write(&log, &report)).map_err(|e| Error::wrap(Code::Io, e, format!("cannot write {}", log.display())));
        Err(match kept.and_then(|()| pr.p.home().logged("check", Some(&log), true)) {
            Ok(()) => err.with("log", log.to_string_lossy()),
            Err(why) => err.with("logNotKept", why.to_string()),
        })
    };
    match q.trial(e.cancel, s, only)? {
        Trial::Passed => pr.p.home().logged("check", None, false),
        Trial::DoesNotCompile(report) => failed(Code::BuildFailed, &format!("{name} does not compile"), report),
        Trial::DoesNotProve(report) => failed(Code::ProofFailed, "a proof does not check", report),
        Trial::Refused(report) => failed(Code::BuildFailed, &format!("{name} does not pass: it does not compile, or a proof does not check, and the step that tells which was ended"), report),
    }
}

/// Checks every proof of the graph, the root and its tests again from scratch (rack verify): a
/// fresh, private Bazel output base, no proof result kept or imported for reuse, and none but the
/// toolchain's own for its standard library and logic, which its proof report states. It compiles that library itself. It writes the trust report.
///
/// With `proof_files`, a folder that is new or empty, it proves that library and logic too, and leaves there every step's
/// proof files; when it fails, the folder is as it was.
pub fn verify(e: &Env, dir: &Path, pick: &Pick, offline: bool, proof_files: Option<&Path>) -> Result<VerifyResult> {
    proof_files.map_or(Ok(()), |out| proof_files::check(e, out))?;
    with_scripts(e, dir, pick, offline, true, |pr| {
        let s = (e.sandbox)()?;
        // Beside the folder that is asked for, what is exported gets its place there by its name alone.
        let parent = match proof_files {
            Some(to) => temp_dir(proof_files::beside(to)?, "proof-files-")?,
            None => export_dir(&pr.p)?.1,
        };
        let files = parent.join("files");
        let verified = (|| {
            let all = frozen_staged(e, pr);
            let tests_not_proved = all.tests_not_proved()?;
            // Builds that keep proof files take the library from the first of them, which not every toolchain lets them.
            let one = proof_files.is_some() && !proof_files::takes_several_builds(&pr.inst().manifest);
            let rounds = if one { at_once(&pr.picked) } else { rounds(e, pr, &pr.picked, Purpose::Verify)? };
            let library_first = proof_files.is_some() && rounds.len() > 1;
            let builds = rounds.len() + usize::from(library_first);
            if let Some(out) = proof_files.filter(|_| library_first) {
                proof_files::check_room(e, out, true)?;
            }
            let mut kept_files = proof_files.map(|_| proof_files::Kept::new(&all, files.clone())).transpose()?;
            let mut so_far = SoFar::new(&parent)?;
            let (mut untested, mut reach, mut foreign) = (vec![], BTreeMap::new(), OverForeign::default());
            foreign.no_verdict = pr.picked.iter().filter(|n| all.no_verdict_over_foreign(n)).cloned().collect();
            let step = e.progress.begin("proofs");
            let mut library = proof_files.map(|_| LibraryProofs::Here);
            if let Some(kept_files) = kept_files.as_mut().filter(|_| library_first) {
                e.progress.note(format!("build 1 of {builds}: the toolchain's logic and library"));
                let (out, results) = (parent.join("out-library"), parent.join("library"));
                let st = Staged { proof_files: Some(LibraryProofs::Recorded), compiles_library: true, ..frozen_staged(e, pr) };
                let (run, err) = st.prove_library(e.cancel, &*s, &out);
                let laid_out = if err.is_ok() { kept_files.take_in(&st, &out).and_then(|()| proof_files::lay_library(&out, &results)) } else { Ok(()) };
                let passed = VERIFY_REPORTS.keep(&pr.p, run.as_ref(), err);
                let _ = rack_project::remove_tree(&out);
                passed.and(laid_out).map_err(|err| not_built(err, &rounds))?;
                library = Some(LibraryProofs::Given(results));
            }
            for (n, round) in rounds.iter().enumerate() {
                let n_of_all = n + usize::from(library_first);
                say(e, round, (n_of_all, builds));
                let out = parent.join(format!("out-{n}"));
                let mut st = Staged { proof_files: library.clone(), compiles_library: true, ..round.staged(e, pr) };
                e.progress.working_on(round.members.join(", "));
                // It takes no result but those of the builds before it, and what it proves is there for later commands.
                let order = Order { round, purpose: Purpose::Verify, n, out: &out };
                let (run, err, kept) = prove_round(e, pr, &order, &mut st, &mut so_far, |st| check_staged(e.cancel, &*s, st, &out));
                if let (Some(run), Err(err)) = (&run, &err) {
                    take_back(e, &pr.p, &st, (&pr.inst().record.archive_sha256, &pr.lock_bytes), &run.read, &Work::FromScratch, run.ended_with(err, &st));
                }
                let laid_out = match &mut kept_files {
                    Some(kept_files) if err.is_ok() => kept_files.take_in(&st, &out).and_then(|()| kept_files.read_crates(&st, &out)),
                    _ => Ok(()),
                };
                let passed = VERIFY_REPORTS.keep_nth(&pr.p, run.as_ref(), err, n_of_all);
                let _ = rack_project::remove_tree(&out);
                passed.and(kept).and(laid_out).map_err(|err| not_built(err, &rounds[n + 1..]))?;
                let run = run.expect("a finished build has its run");
                untested.extend(run.untested);
                reach.extend(run.reach);
                foreign.assumed.extend(run.assumed);
            }
            if let Some(kept_files) = &kept_files {
                kept_files.finish(&all)?;
            }
            if takes_results(&pr.inst().manifest) {
                crate::proofs::note_proved(e, &pr.inst().record.archive_sha256, &so_far.steps, &pr.l.cans)?;
            }
            step.done(format!("each checked from scratch{}", without_tests_of(&tests_not_proved)));
            let step = e.progress.begin("trust report");
            let report = pr.p.reports(TRUST_REPORT);
            let reports = report.parent().expect("the reports folder");
            fs::create_dir_all(reports).map_err(|err| Error::wrap(Code::Io, err, format!("cannot make {}", reports.display())))?;
            rack_project::write_file_atomic(&report, trust_report(pr, builds, (&untested, &tests_not_proved), &reach, &foreign, proof_files.is_some()).as_bytes(), 0o644)?;
            if let Some(to) = proof_files {
                if e.cancel.is_cancelled() {
                    return Err(Error::new(Code::Cancelled, "cancelled before the proof files were kept"));
                }
                proof_files::put(&files, to)?;
            }
            step.done("");
            Ok((report, tests_not_proved, foreign))
        })();
        let _ = rack_project::remove_tree(&parent);
        let (report, tests_not_proved, foreign) = verified?;
        e.progress.note(format!(
            "Rattle is experimental research software: these proofs were checked by that research toolchain, under the assumptions {} states; they are not a production-safety guarantee",
            report.display()
        ));
        Ok(VerifyResult { workspace: pr.w.is_apart(), verified: pr.picked.clone(), toolchain: pr.l.toolchain_id.clone(), lock_sha256: rack_project::sha256(&pr.lock_bytes), proofs_checked: true, tests_not_proved, trust_report_path: report, assumed: foreign.assumed, over_foreign: foreign.no_verdict, scripts: pr.scripts.keys().cloned().collect() })
    })
}

/// What a check has to say of the programs that have foreign code.
#[derive(Default)]
struct OverForeign {
    /// The contracts that the proofs of each member take on trust, by its name.
    assumed: BTreeMap<String, Vec<crate::foreign::Assumed>>,
    /// The programs that get no verdict.
    no_verdict: Vec<String>,
}

/// What was checked and what it trusts. It holds no time or path, so the same inputs give the
/// same report. `builds` says in how many builds it was proved. `untested` are the members picked that have no tests, `tests_not_proved` those below them whose tests were no part of
/// the run, and `reach` says how far the verdicts
/// of its programs reach, where they do not cover the whole. `library_too` says that the library and logic were proved too.
fn trust_report(pr: &Prepared, builds: usize, (untested, tests_not_proved): (&[String], &[String]), reach: &BTreeMap<String, Reach>, foreign: &OverForeign, library_too: bool) -> String {
    let (l, toolchain) = (&pr.l, &pr.inst().manifest);
    let mut b = String::new();
    let of = |name: &str| format!("{name} {}", pr.w.by_name(name).expect("a picked member").manifest.version);
    let label = |name: &str, target: &str| if pr.w.is_apart() { rack_project::member_target(name, target) } else { rack_project::root_target(target) };
    b.push_str(&format!("# Trust report: {}\n\n", pr.picked.iter().map(|n| of(n)).collect::<Vec<_>>().join(", ")));
    let built: Vec<String> = pr
        .picked
        .iter()
        .map(|n| if untested.contains(n) { format!("`{}`", label(n, n)) } else { format!("`{}` and `{}`", label(n, n), label(n, &rack_project::test_target(n))) })
        .collect();
    b.push_str(&format!(
        "rack verify built {} in a fresh, private Bazel output base, with every proof of {} and of each locked can they use checked by the toolchain's compiler and AnTT. {} It compiled the standard library itself, from the toolchain's source.\n\n",
        built.join(", "),
        if pr.w.is_apart() { "these crates, of those they depend on" } else { "the project" },
        if library_too {
            "Its standard library and logic were proved here too. No proof result from elsewhere was taken, neither the toolchain's own nor one kept from an earlier build or imported."
        } else {
            "No proof result was taken, kept from an earlier build or imported, but the toolchain's own recorded results for its standard library and logic."
        }
    ));
    if builds > 1 {
        let first = if library_too { " The first proved the standard library and logic." } else { "" };
        b.push_str(&format!("It was proved in {builds} builds, one after another.{first} A build took from those before it what they had proved, and no result of an earlier command, imported or published.\n\n"));
    }
    if !untested.is_empty() {
        let whose = untested.iter().map(|n| format!("`{n}`")).collect::<Vec<_>>().join(", ");
        b.push_str(&format!("{whose} {} no tests: the compiler found none. What is known here rests on the proofs alone.\n\n", if untested.len() == 1 { "has" } else { "have" }));
    }
    b.push_str(&format!(
        "- rack.lock: sha256 `{}`, catalog {} (payload `{}`) of registry `{}`\n",
        rack_project::sha256(&pr.lock_bytes),
        l.catalog_sequence,
        l.catalog_payload_sha256,
        l.registry_id
    ));
    b.push_str(&format!(
        "- toolchain {}: archive `{}`, compiler `{}`, Bazel {}, upstream `{}` at `{}`\n",
        l.toolchain_id, pr.inst().record.archive_sha256, toolchain.compiler_sha256, l.bazel_version, toolchain.source_repo, toolchain.source_commit
    ));
    b.push_str(&format!(
        "- toolchain proof report: `{}` in the toolchain (sha256 `{}`): what the toolchain's checked results mean and what they trust\n",
        toolchain.proof_report, toolchain.proof_report_sha256
    ));
    if pr.w.is_apart() {
        b.push_str(if pr.w.listed { "\n## Members\n\n" } else { "\n## Programs\n\n" });
        for m in pr.w.closure(&pr.picked) {
            let without = if tests_not_proved.contains(&m.manifest.name) { ", without its tests" } else { "" };
            b.push_str(&format!("- {}, from `{}`{without}\n", of(&m.manifest.name), m.own_folder()));
        }
    }
    b.push_str("\n## Cans\n\n");
    if l.cans.is_empty() {
        b.push_str("None.\n");
    }
    let snapshot = pr.snapshot.as_ref().expect("a prepared project holds its snapshot");
    for can in &l.cans {
        let report = record_of(snapshot, &can.name, &can.version).and_then(|r| r.proof_report_sha256_by_toolchain.get(&l.toolchain_id).cloned()).unwrap_or_default();
        b.push_str(&format!("- {}@{}: archive `{}`; publication proof report for toolchain {}: `{report}`\n", can.name, can.version, can.archive_sha256, l.toolchain_id));
    }
    if !reach.is_empty() {
        b.push_str("\n## What is not proved on macOS\n\nIn the compiler's words, of each program:\n\n");
        for (name, r) in reach {
            r.all_notes().for_each(|note| b.push_str(&format!("- `{name}`, for {}: {note}.\n", r.target)));
        }
    }
    if !pr.scripts.is_empty() {
        b.push_str("\n## Build scripts\n\n");
        for name in pr.scripts.keys() {
            let whose = match (pr.w.by_name(name), pr.l.cans.iter().find(|c| c.name == *name)) {
                (Some(m), _) => format!("{}, `{}`,", of(name), rack_project::member_path(&m.folder, rack_project::SCRIPT_FILE)),
                (None, can) => format!("the can {name} {}", can.map(|c| c.version.as_str()).unwrap_or_default()),
            };
            b.push_str(&format!("- rack ran the build script of {whose} for this build outside the sandbox, with the rights of whoever ran rack. The source that it wrote and the libraries that it named are here on its word: that source is proved as the crate's own is, and neither the script nor the libraries are.\n"));
        }
    }
    let linked: Vec<&String> = pr.picked.iter().filter(|n| pr.code.get(*n).is_some_and(|(_, linked)| !linked.tests.crates.is_empty())).collect();
    if !linked.is_empty() {
        b.push_str("\n## Foreign code\n\nNo proof says anything of foreign code, of the C library, or of how they are linked with the program.\n");
        for name in linked {
            let crates = |of: &rack_project::Foreign| of.crates.iter().map(|c| format!("`{c}`")).collect::<Vec<_>>().join(", ");
            let foreign_code = &pr.code[name].1;
            if foreign.no_verdict.contains(name) {
                b.push_str(&format!("\n{}: it is linked with the foreign code of {}. Each of its crates has its own proofs, which hold if every contract in their `extern` blocks does.\n", crate::foreign::not_whole_over_foreign(&format!("`{name}`")), crates(&foreign_code.program)));
            } else if let Some(assumed) = foreign.assumed.get(name) {
                b.push_str(&format!("\nThe proofs of `{name}` take these contracts of {} on trust. If one of them is false, nothing that is proved of `{name}` holds.\n", crates(&foreign_code.tests)));
                for a in assumed {
                    b.push_str(&format!("\n- `{}`, of the symbol `{}`:\n\n  ```rattle\n{}  ```\n", a.function, a.symbol, a.declared.lines().map(|line| format!("  {line}\n")).collect::<String>()));
                }
            } else {
                b.push_str(&format!("\nThe proofs of `{name}` take the contracts in the `extern` blocks of {} on trust. The compiler lists them only for a program and for a crate with tests that it can prove as a whole.\n", crates(&foreign_code.tests)));
            }
        }
    }
    b.push_str("\n## Assumptions\n\n");
    let models = if toolchain.target == rack_schema::MACOS_ARM64 { "the models of Apple's processors and of macOS" } else { "the x86-64 and Linux models" };
    b.push_str(&format!("A proof here holds under the trust assumptions the toolchain's proof report states: the compiler, AnTT and their logic, {models}, and the axioms the standard library declares. Rattle is experimental research software, from a research preview that its maintainers caution against using in production or with untrusted code. This report is not a production-safety guarantee, and rack has not audited Rattle.\n"));
    b
}

/// What a run holds until its program has started: the project, the toolchain and the cans' archives, and the folder that
/// the program is staged from. The sandbox starts a copy of its own and is given nothing else, so from then on none of
/// it is read, and other commands may have it.
struct UntilStarted {
    held: Option<(Prepared, PathBuf)>,
    closed: Result<()>,
}

impl UntilStarted {
    /// Removes the folder, while the project is still held, and lets all of it go. Called again, it does nothing.
    fn let_go(&mut self) {
        if let Some((pr, input)) = self.held.take() {
            let _ = rack_project::remove_tree(&input);
            self.closed = pr.close();
        }
    }
}

/// The program that a run starts: the one that the last build left where a build now would be made from the same, and
/// else the one that it builds.
pub(crate) fn program_to_run(e: &Env, pr: &Prepared, name: &str) -> Result<Files> {
    let mut st = frozen_staged(e, pr);
    let not_proved = without_here(e, pr, &mut st, Purpose::Build);
    let say_not_whole = |cans: Vec<NotProved>| {
        if cans.iter().any(|can| !can.tests_alone) {
            e.progress.note(crate::without::not_whole(name, &cans, crate::without::PROVE_WHOLE));
        }
    };
    if st.no_verdict_over_foreign(name) {
        e.progress.note(crate::foreign::not_whole_over_foreign(name));
    }
    let (_, found) = built_already(e, pr, &st)?.remove(0);
    match found {
        Found::Built { files, at, reach, without } => {
            e.progress.note(format!("uses the program built at {}", clock(at)));
            say_reach(e, name, reach.as_ref());
            say_not_whole(not_proved.into_iter().filter(|can| without.contains(&can.name)).collect());
            let program = program_files(&st, &pr.p, name)?;
            match program.iter().find(|(file, data)| files.get(*file) != Some(&rack_project::sha256(data))) {
                Some((file, _)) => Err(Error::new(Code::Integrity, format!("{file} was changed while rack started it")).with("file", file.clone())),
                None => Ok(program),
            }
        }
        Found::Build { why } => {
            why.iter().for_each(|why| e.progress.note(format!("builds again: {why}")));
            let made = build_prepared(e, pr, vec![name.to_string()], Purpose::Build);
            crate::clear::tidy(e);
            say_not_whole(made?.not_proved);
            program_files(&st, &pr.p, name)
        }
    }
}

/// Puts the program's files in a new folder of the project's state, which is returned.
fn stage_program(p: &Project, program: &Files) -> Result<PathBuf> {
    let input = temp_dir(&p.state(""), "run-").map_err(|err| Error::wrap(Code::Io, err, "cannot stage the program"))?;
    use std::os::unix::fs::PermissionsExt;
    let written = program.iter().try_for_each(|(file, data)| {
        let staged = input.join(file);
        fs::write(&staged, data).and_then(|()| fs::set_permissions(&staged, fs::Permissions::from_mode(0o755)))
    });
    written.map(|()| input.clone()).map_err(|err| {
        let _ = rack_project::remove_tree(&input);
        Error::wrap(Code::Io, err, "cannot stage the program")
    })
}

/// How a program that rack ran ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ProgramEnd {
    /// Its own exit status, or 128 plus the signal that ended it.
    pub status: i32,
    /// It did not end of itself: it was passed an interrupt, or rack ended it for a limit.
    pub stopped: bool,
}

/// Runs the program frozen from its lock in the sandbox with `args`, its output on stdout and
/// stderr (rack run). It starts the one that the last build left where a build now would be made
/// from the same, and builds it first otherwise. A library has nothing to run. Once the program has started, the project is free
/// for other commands.
pub fn run(e: &Env, dir: &Path, pick: &Pick, offline: bool, args: &[String], stdout: rack_bazel::Sink, stderr: rack_bazel::Sink) -> Result<ProgramEnd> {
    let mut pr = prepare_program(e, dir, pick, offline)?;
    let name = pr.picked[0].clone();
    let ready = (|| {
        run_scripts(e, &mut pr)?;
        // The bytes that have the digest of what was built, or read after the build: not read again.
        let program = program_to_run(e, &pr, &name)?;
        let s = (e.sandbox)()?;
        Ok((s, stage_program(&pr.p, &program)?))
    })();
    let (s, input) = match ready {
        Ok(ready) => ready,
        Err(err) => {
            pr.close()?;
            return Err(err);
        }
    };
    let program = pr.w.by_name(&name).expect("a picked member").program().to_string();
    let until_started = Arc::new(Mutex::new(UntilStarted { held: Some((pr, input.clone())), closed: Ok(()) }));
    let started = until_started.clone();
    e.progress.hand_over();
    let mut command = vec![format!("{}{}/{}", s.root(), rack_bazel::WORKSPACE_PATH, program)];
    command.extend(args.iter().cloned());
    let spec = rack_bazel::Spec {
        input: Some(input),
        command,
        stdout: Some(stdout),
        stderr: Some(stderr),
        limits: e.run_limits,
        announce: Some(Arc::new(move || started.lock().expect("letting go never panics").let_go())),
        ..Default::default()
    };
    let ran = s.run(e.cancel, &spec);
    let closed = {
        let mut u = until_started.lock().expect("letting go never panics");
        // Of a program that never started.
        u.let_go();
        std::mem::replace(&mut u.closed, Ok(()))
    };
    closed?;
    let res = ran?;
    if res.cancelled {
        return Err(Error::new(Code::Cancelled, format!("{name} was ended: rack was cancelled")));
    }
    if let Some(why) = res.ended() {
        e.progress.warning(format!("the program was ended: {why}"));
        return Ok(ProgramEnd { status: 128 + 9, stopped: true });
    }
    if !res.started {
        return Err(Error::new(Code::Internal, format!("the sandbox could not start {name} (status {})", res.exit_code)));
    }
    Ok(ProgramEnd { status: res.exit_code, stopped: e.cancel.passed_interrupt() })
}

/// rack deps's result.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DepsResult {
    pub toolchain: String,
    /// A workspace's members, dependencies first; none for a project alone.
    pub members: Vec<DepsMember>,
    pub cans: Vec<DepsEntry>,
}

/// One member of a workspace, with what it asks for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DepsMember {
    pub name: String,
    pub version: String,
    pub folder: String,
    pub dependencies: BTreeMap<String, String>,
    pub build_dependencies: BTreeMap<String, String>,
    pub test_dependencies: BTreeMap<String, String>,
}

/// One locked can, and why it is in the graph.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DepsEntry {
    pub name: String,
    pub version: String,
    pub sha256: String,
    pub label: rack_project::Label,
    pub dependencies: BTreeMap<String, String>,
}

/// Shows the locked graph (rack deps). It reads only the project or workspace: no catalog, cache or
/// network. A missing or stale lock fails with STALE_LOCK.
pub fn deps(e: &Env, dir: &Path) -> Result<DepsResult> {
    let o = e.open(dir)?;
    let result = (|| {
        let lock = rack_project::read_lock(&o.p.dir)?;
        o.p.check_fresh(&o.w, lock.as_ref().map(|(l, _)| l), &generation_toolchain(o.w.toolchain()))?;
        let (l, _) = lock.expect("a fresh project has a lock");
        let own: Vec<_> = o.w.members.iter().map(|m| &m.manifest).collect();
        let cans = l
            .cans
            .iter()
            .map(|can| DepsEntry {
                name: can.name.clone(),
                version: can.version.clone(),
                sha256: can.archive_sha256.clone(),
                label: rack_project::label(&l.cans, &own, &can.name),
                dependencies: can.dependencies.clone(),
            })
            .collect();
        let member = |m: &rack_project::Member| DepsMember { name: m.manifest.name.clone(), version: m.manifest.version.clone(), folder: m.folder.clone(), dependencies: m.manifest.dependencies.clone(), build_dependencies: m.manifest.build_dependencies.clone(), test_dependencies: m.manifest.test_dependencies.clone() };
        let members = if o.w.listed { o.w.ordered().map(member).collect() } else { vec![] };
        Ok(DepsResult { toolchain: l.toolchain_id, members, cans })
    })();
    o.p.close()?;
    result
}
