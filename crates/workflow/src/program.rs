//! Installing programs (rack install and rack uninstall; sections 7.6 and 8.2): a program's can is fetched, checked
//! against the signed catalog and built on this computer, in the sandbox, from the versions it was published with, and its
//! command is put on the user's PATH. What is decided on the way is `rack_programs`'s, which follows the Lean model.

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::Duration;

use rack_failure::{Code, Error, Result};
use rack_programs::{Act, AppArmor, Asked, At, Choice, Installed, Program, Programs, Record, RecordedCan, Release, Staged as Files, Standing, Toolchain, Why, act, pick, revoked};
use rack_project::{Project, Purpose, Wait, Workspace};
use rack_registry::{Catalogs, key, Mode, Running};
use rack_toolchain::Promotions;
use rack_schema::{CanRecord, Lock, LockedCan, Manifest, Time, Version, compare_versions};
use rack_transport::Cas;
use rack_trust::{ByNumber, Catalog, locked_state, Place, Promoted, Status, Use, UseVerdict};

use crate::archive::{kind_of, unpack_can};
use crate::can::{keep_logs, relocated};
use crate::consumer::{Env, count_of, fetch_and_check, frozen_releases, lockable_toolchain, record_of, toolchain_record_of};
use crate::frozen::{BUILD_REPORTS, build_program, keep_proved, leaves_out, proved, proved_by, say_reach, tell_left_out};
use crate::laid::Laid;
use crate::parcel::Parcel;
use crate::pick::Pick;
use crate::proofs::{Counts, Reusing};
use crate::staged::{Staged, build_staged};
use crate::without::{CheckedWith, NotProved};

/// How a program is installed.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct InstallOptions {
    /// Every proof is checked here, and no result is taken.
    pub verify: bool,
    /// It is built whatever is there.
    pub force: bool,
    pub offline: bool,
    /// It is built for the whole computer, by the person whom root has do it: what was built is handed over ([`InstallResult::parcel`]) and
    /// not put in place.
    pub hand_over: bool,
}

/// What rack install did.
#[derive(Debug)]
pub struct InstallResult {
    pub name: String,
    pub version: String,
    pub toolchain: String,
    /// Its command, or the first of them.
    pub command: PathBuf,
    /// The others of a package with several, by name.
    pub other_commands: Vec<String>,
    /// It was built and put in place; else it was there already.
    pub installed: bool,
    /// The version that was there before, where another was.
    pub replaced: Option<String>,
    /// Every proof was checked on this computer.
    pub proved: bool,
    /// The cans whose proofs were no part of its build: with any, it is not proved as a whole.
    pub not_proved: Vec<NotProved>,
    /// The programs in it that are not Rattle's, of which nothing is proved, by their paths in its folder.
    pub foreign: Vec<String>,
    /// How many proof steps ran and how many results were taken; none where nothing was built, or none could be taken.
    pub results: Option<Counts>,
    /// What was built, for root to put in place, where it is to be handed over.
    pub parcel: Option<Parcel>,
}

/// What rack uninstall did.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UninstallResult {
    pub name: String,
    pub version: Option<String>,
    /// It runs still, and its files go with the next install or uninstall.
    pub runs: bool,
    /// The same where it cannot be told whether it runs.
    pub untold: bool,
    /// The file that is where its command would be, and is not rack's.
    pub other: Option<PathBuf>,
}

/// Something of an installed program that was withdrawn since.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Withdrawn {
    /// `framed 0.1.0`, a can in it, or its toolchain.
    pub what: String,
    pub revoked: bool,
    pub reason: String,
}

/// How an installed program is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum State {
    Whole,
    /// Its files are not those that were built.
    Damaged,
    /// Its command is gone, or another's.
    NoCommand,
}

/// Where an installed program came from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Taken {
    Registry,
    Project(PathBuf),
}

/// An installed program, as rack install --list shows it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ListedProgram {
    pub name: String,
    /// Of the three, none where its record cannot be read.
    pub version: Option<String>,
    pub toolchain: Option<String>,
    pub taken: Option<Taken>,
    /// Its command, or the first of them, and the names of the others.
    pub command: PathBuf,
    pub other_commands: Vec<String>,
    /// It is the whole computer's, and not this user's.
    pub system: bool,
    pub state: State,
    pub proved: bool,
    /// The cans whose proofs were no part of its build, each NAME@VERSION.
    pub not_proved: Vec<String>,
    /// The programs in it that are not Rattle's, by their paths in its folder.
    pub foreign: Vec<String>,
    /// The one program of a project that --bin named.
    pub bin: Option<String>,
    /// It was installed with --verify.
    pub verify: bool,
    /// It has a profile of rack's, by which it may make user namespaces.
    pub namespaces: bool,
    /// The newest version that could be installed, where it is newer.
    pub newer: Option<String>,
    pub withdrawn: Vec<Withdrawn>,
}

/// Reads NAME or NAME@VERSION.
pub fn parse_release(s: &str) -> Result<(String, Option<String>)> {
    let (name, version) = s.split_once('@').map_or((s, None), |(name, version)| (name, Some(version)));
    let bad = |why: String| Error::new(Code::InvalidArgument, format!("{} is not NAME or NAME@VERSION, a program's name and a version such as 1.2.3{why}", rack_publish::go_quote(s)));
    if !rack_schema::names::is_name(name) {
        return Err(bad(String::new()));
    }
    if let Some(v) = version {
        rack_schema::check_can_version_string(v).map_err(|e| bad(format!(": {e}")))?;
    }
    Ok((name.into(), version.map(str::to_string)))
}

fn version(s: &str) -> Result<Version> {
    Version::parse(s).map_err(|why| Error::new(Code::Internal, format!("a checked version does not read: {why}")))
}

/// The releases of a can, with what each toolchain it was checked with is here.
fn releases(e: &Env, cat: &Catalog, promoted: Option<&Promoted>, name: &str) -> Result<Vec<Release>> {
    let platform = e.manager.host.platform();
    let toolchain = |id: &String| {
        let state = toolchain_record_of(cat, id).map(|r| locked_state(r.status))?;
        // A list that is not there says nothing of the file: installing the toolchain then asks for it.
        let here = cat.platforms.is_none() || cat.toolchain_file(id, &platform).is_ok_and(|f| f.status == rack_schema::Status::Active);
        let promoted = promoted.is_some_and(|l| matches!(l.place(id), Place::Promoted | Place::Was) && l.by_number(id, Use::Fresh) == ByNumber::Listed(UseVerdict::Allow));
        Some(rack_release::Version::parse(id).map(|id| Toolchain { id, state, here, promoted }).map_err(|why| Error::new(Code::Internal, format!("a checked toolchain id does not read: {why}"))))
    };
    let of = |r: &CanRecord| Ok(Release { version: version(&r.version)?, state: locked_state(r.state), toolchains: r.supported_toolchains.iter().filter_map(toolchain).collect::<Result<_>>()? });
    cat.parsed.cans.iter().filter(|r| r.name == name).map(of).collect()
}

/// A toolchain's id as a version.
fn numbered(id: &str) -> Result<rack_release::Version> {
    rack_release::Version::parse(id).map_err(|why| Error::new(Code::InvalidArgument, format!("{} is not a toolchain id: {why}", rack_publish::go_quote(id))))
}

/// The version of a can to install and the toolchain to build it with, or why there is none. `given` is the toolchain that is asked for by its
/// number, and `promoted` what is known of those that rack takes where none is.
fn choose(e: &Env, cat: &Catalog, promoted: &Promotions, name: &str, asked: Option<&str>, given: Option<&str>) -> Result<(String, String)> {
    let given = given.map(|id| numbered(id).and_then(|v| e.manager.allows(cat, id, Use::Fresh).map(|_| v))).transpose()?;
    let why = match pick(asked.map(version).transpose()?, given, &releases(e, cat, promoted.list.as_deref(), name)?) {
        Choice::Take { version, toolchain } => return Ok((version.to_string(), toolchain.to_string())),
        Choice::Refuse(why) => why,
    };
    let shown = asked.map_or(name.to_string(), |v| key(name, v));
    Err(match why {
        Why::Unlisted => cat
            .needs_later_rack(name, asked)
            .unwrap_or_else(|| Error::new(Code::Resolution, format!("the catalog lists no {shown}")).with("can", shown).hint("`rack search WORD` finds what there is")),
        Why::Yanked | Why::Revoked => match cat.use_can(name, asked.unwrap_or_default(), Use::Fresh) {
            Err(e) => e,
            Ok(_) => Error::new(Code::Internal, format!("{shown} is withdrawn and may be used")),
        },
        Why::NoneActive => {
            let newest = cat.parsed.cans.iter().filter(|r| r.name == name).max_by(|a, b| compare_versions(&a.version, &b.version)).expect("a can with a release");
            Error::new(Code::Resolution, format!("every version of {name} is withdrawn; {}: {}", newest.version, newest.reason.as_deref().unwrap_or_default())).with("can", name)
        }
        Why::PreReleasesAlone(newest) => Error::new(Code::Resolution, format!("{name} has pre-releases alone, and one is installed only by its version")).with("can", name).hint(format!("`rack install {name}@{newest}` installs the newest")),
        Why::NoToolchain => {
            let refused = match (&promoted.list, promoted.not_had()) {
                (None, Some(said)) => Error::new(promoted.why.as_ref().map_or(Code::ToolchainMissing, |why| why.code), format!("rack does not know which toolchains are promoted for this computer: {said}")),
                _ => Error::new(Code::ToolchainMissing, format!("no toolchain that {shown} was checked with is promoted for this computer")),
            };
            refused.with("can", &shown).hint(format!("`rack install {shown} --toolchain ID` builds it with a toolchain by its number, and `rack toolchain list` shows each"))
        }
    })
}

/// What of a program was withdrawn since it was built, by this catalog: itself, its cans and its toolchain.
fn withdrawn(cat: &Catalog, r: &Record) -> Vec<Withdrawn> {
    let mut found = vec![];
    let mut can = |name: &str, version: &str| {
        if let Some(c) = record_of(cat, name, version).filter(|c| c.state != rack_schema::Status::Active) {
            found.push(Withdrawn { what: format!("{name} {version}"), revoked: revoked([Some(locked_state(c.state))]), reason: c.reason.clone().unwrap_or_default() });
        }
    };
    if r.archive_sha256.is_some() {
        can(&r.name, &r.version);
    }
    r.cans.iter().for_each(|c| can(&c.name, &c.version));
    // A yanked toolchain makes no new program, and says nothing of those that it made.
    if let Some(t) = toolchain_record_of(cat, &r.toolchain).filter(|t| t.status == rack_schema::Status::Revoked) {
        found.push(Withdrawn { what: format!("toolchain {}", t.id), revoked: true, reason: t.notes.clone() });
    }
    found
}

/// What the model is told of an installed program.
fn standing(programs: &Programs, name: &str, cat: Option<&Catalog>, installed: &Installed) -> Option<Standing> {
    let r = installed.record.as_ref()?;
    Some(Standing {
        version: Version::parse(&r.version).ok()?,
        toolchain: rack_release::Version::parse(&r.toolchain).ok()?,
        published: r.archive_sha256.is_some(),
        whole: programs.whole(name, installed),
        proved: r.proved,
        revoked: cat.is_some_and(|cat| withdrawn(cat, r).iter().any(|w| w.revoked)),
    })
}

fn check_program(m: &Manifest, hint: impl FnOnce() -> String) -> Result<()> {
    if m.kind == "bin" {
        return Ok(());
    }
    Err(Error::new(Code::InvalidArgument, format!("{} is a library, and only a program is installed", m.name)).hint(hint()))
}

/// The files that a build gave to install, on the disk apart from what they were made in.
struct ToPut {
    files: Files,
    commands: Vec<String>,
    foreign: Vec<String>,
    step: rack_progress::Step,
}

/// What a build gave to install.
struct Made {
    taken: ToPut,
    toolchain: String,
    cans: Vec<LockedCan>,
    proved: bool,
    not_proved: Vec<NotProved>,
    results: Option<Counts>,
}

/// Where the source of a program came from: the registry, or a project, of which --bin may name one program.
#[derive(Default)]
struct Source<'a> {
    archive_sha256: Option<String>,
    project: Option<&'a Path>,
    bin: Option<&'a str>,
}

/// A program that is held by this operation, and what is there of it.
struct Held<'a> {
    e: &'a Env<'a>,
    programs: Programs,
    before: Program,
    /// Of the program in this user's own place, where that is not what is installed: what is handed over lies in this user's cache until root has it.
    lock: rack_project::Lock,
}

impl<'a> Held<'a> {
    fn new(e: &'a Env<'a>, name: &str, hand_over: bool) -> Result<Held<'a>> {
        let programs = if hand_over { system(e) } else { Programs::new(&e.manager.dirs) };
        let lock = Programs::new(&e.manager.dirs).hold(name, Wait { limit: e.lock_wait, progress: &e.progress, stop: &|| e.cancel.is_cancelled() })?;
        Ok(Held { e, before: programs.look(name)?, programs, lock })
    }

    fn record(&self) -> Option<&Record> {
        self.before.installed.as_ref()?.record.as_ref()
    }

    /// What is to be done about what is asked for: nothing to build, or a refusal, or a build.
    fn builds(&self, cat: Option<&Catalog>, asked: Asked) -> Result<bool> {
        let standing = self.before.installed.as_ref().and_then(|i| standing(&self.programs, &self.before.name, cat, i));
        match act(standing.as_ref(), self.before.at, &asked) {
            Act::Refuse => Err(rack_programs::in_the_way(&self.programs.command(&self.before.name))),
            Act::Keep => Ok(false),
            Act::Build => Ok(true),
        }
    }

    fn there(&self, cat: &Catalog) -> InstallResult {
        self.recorded(cat, self.record().expect("what is there and stays has its record"))
    }

    /// What an install tells of a program that was built before, by its record.
    fn recorded(&self, cat: &Catalog, r: &Record) -> InstallResult {
        let platform = self.e.manager.host.platform();
        let platforms = |c: &RecordedCan| cat.proved(&c.name, &c.version, &r.toolchain, &platform).platforms.iter().map(|p| p.to_string()).collect();
        let other = |c: &RecordedCan| Some(Running::for_user(&r.toolchain, &platform).fit(cat, record_of(cat, &c.name, &c.version)?).other()?.to_string());
        let not_proved = r.not_proved.iter().map(|c| NotProved { name: c.name.clone(), version: c.version.clone(), platforms: platforms(c), tests_alone: false, checked_with: other(c) }).collect();
        InstallResult { name: r.name.clone(), version: r.version.clone(), toolchain: r.toolchain.clone(), command: self.programs.command(&r.commands()[0]), other_commands: r.commands().split_off(1), installed: false, replaced: None, proved: r.proved, not_proved, foreign: r.foreign.clone(), results: None, parcel: None }
    }

    /// What this user's rack built before for their own place, where a build for the whole computer would be of the same archive with the same
    /// toolchain, and the model's act keeps it for what is asked. It is copied to where it is handed over from.
    fn built_before(&self, cat: &Catalog, archive: &str, toolchain: &str, asked: Asked) -> Result<Option<(Record, Files)>> {
        let own = Programs::new(&self.e.manager.dirs);
        let p = own.look(&self.before.name)?;
        let Some((i, r)) = p.installed.as_ref().and_then(|i| Some((i, i.record.as_ref()?))) else { return Ok(None) };
        let same = r.archive_sha256.as_deref() == Some(archive) && r.toolchain == toolchain;
        if !same || act(standing(&own, &p.name, Some(cat), i).as_ref(), p.at, &asked) != Act::Keep {
            return Ok(None);
        }
        Ok(Some((r.clone(), self.aside(&own.files(&p.name, &i.folder, r))?)))
    }

    /// Copies files to this user's cache, from where they are handed over.
    fn aside(&self, files: &BTreeMap<String, rack_programs::File>) -> Result<Files> {
        let own = self.e.manager.dirs.installing();
        let of = own.join(&self.before.name);
        [&own, &of].into_iter().try_for_each(|dir| rack_project::ensure_private_dir(dir))?;
        Files::aside(of.join("parcel"), files)
    }

    /// Copies what is to be installed to where it is put in place from, while the project that it was made in is still there. For whom it is handed
    /// over to, that is in this user's cache.
    fn take(&self, laid: Laid) -> Result<ToPut> {
        let step = self.e.progress.begin("install");
        let name = &self.before.name;
        let files = if self.programs.is_system() { self.aside(&laid.files)? } else { self.programs.stage_files(name, &laid.files)? };
        Ok(ToPut { files, commands: laid.commands, foreign: laid.foreign, step })
    }

    /// Puts what was built in place of what was there.
    fn put(self, m: &Manifest, made: Made, from: Source, verify: bool) -> Result<InstallResult> {
        let ToPut { files, commands, foreign, step } = made.taken;
        let record = Record {
            schema: 1,
            name: m.name.clone(),
            version: m.version.clone(),
            toolchain: made.toolchain,
            archive_sha256: from.archive_sha256,
            project: from.project.map(|p| p.to_string_lossy().into_owned()),
            bin: from.bin.map(String::from),
            verify,
            cans: made.cans.into_iter().map(|c| RecordedCan { name: c.name, version: c.version }).collect(),
            files: BTreeMap::new(),
            executables: vec![],
            foreign: foreign.clone(),
            commands: if commands == [m.name.clone()] { vec![] } else { commands.clone() },
            proved: made.proved,
            not_proved: made.not_proved.iter().map(|c| RecordedCan { name: c.name.clone(), version: c.version.clone() }).collect(),
            installed_at: rack_schema::format_time(Time::now()),
        };
        let (toolchain, proved, results) = (record.toolchain.clone(), record.proved, made.results);
        let replaced = self.record().map(|r| r.version.clone()).filter(|v| *v != m.version);
        let (command, other_commands) = (self.programs.command(&commands[0]), commands[1..].to_vec());
        let done = InstallResult { name: m.name.clone(), version: m.version.clone(), toolchain, command, other_commands, installed: true, replaced, proved, not_proved: made.not_proved, foreign, results, parcel: None };
        if self.programs.is_system() {
            step.done("handed over");
            return Ok(InstallResult { parcel: Some(Parcel { record, files, held: self.lock }), ..done });
        }
        place(self.e, &self.programs, record, files, || Ok(()))?;
        step.done(done.command.display().to_string());
        Ok(done)
    }
}

/// Puts a program in its place, and clears what is left of others. `before` is done once its files are there, before its command leads to them.
pub(crate) fn place(e: &Env, programs: &Programs, record: Record, files: Files, before: impl FnOnce() -> Result<()>) -> Result<()> {
    let name = record.name.clone();
    programs.put_after(record, files, before)?;
    // The program is installed by now: what is left of another is no reason to say that it is not.
    match programs.clear(&name).and_then(|untold| programs.sweep(&name).map(|()| untold)) {
        Ok(untold) if untold.is_empty() => {}
        Ok(untold) => e.progress.note(format!("the files of {name} {} stay: a program that hides may run from them, which this Linux cannot tell. They go with a later install or uninstall", untold.join(", "))),
        Err(why) => e.progress.warning(format!("what is left of an earlier version is not cleared: {why}")),
    }
    Ok(())
}

/// Installs a program of the registry, the version asked for or the newest (rack install NAME).
pub fn install(e: &Env, name: &str, asked: Option<&str>, given: Option<&str>, opts: InstallOptions) -> Result<InstallResult> {
    let mut promoted = e.manager.promotions(e.cancel, opts.offline)?;
    let cat = match promoted.catalog.take() {
        Some(cat) => cat,
        None => e.manager.catalog(e.cancel, opts.offline)?,
    };
    if promoted.list.is_some() {
        promoted.not_had().into_iter().for_each(|said| e.progress.note(said));
    }
    let (chosen, toolchain) = choose(e, &cat, &promoted, name, asked, given)?;
    let record = record_of(&cat, name, &chosen).ok_or_else(|| Error::new(Code::Internal, format!("the catalog lists no {}", key(name, &chosen))))?;
    let held = Held::new(e, name, opts.hand_over)?;
    let asked = Asked { version: version(&chosen)?, toolchain: given.map(numbered).transpose()?, project: false, prove: opts.verify, anew: opts.force };
    if !held.builds(Some(&cat), asked.clone())? {
        return Ok(held.there(&cat));
    }
    if opts.hand_over && let Some((record, files)) = held.built_before(&cat, &record.archive.sha256, &toolchain, asked)? {
        e.progress.begin("install").done("handed over, as it was built for this user before");
        let r = held.recorded(&cat, &record);
        let record = Record { installed_at: rack_schema::format_time(Time::now()), verify: opts.verify, ..record };
        return Ok(InstallResult { installed: true, parcel: Some(Parcel { record, files, held: held.lock }), ..r });
    }
    let work = e.manager.dirs.installing().join(name);
    let failed = |err| Error::wrap(Code::Io, err, format!("cannot clear {}", work.display()));
    rack_project::remove_tree(&work).map_err(failed)?;
    for dir in [&e.manager.dirs.installing(), &work] {
        rack_project::ensure_private_dir(dir)?;
    }
    let (project, logs) = (work.join("project"), work.join(rack_project::REPORTS));
    let made = build_apart(&held, &cat, record, &toolchain, &project, opts);
    let kept = if made.is_err() { keep_logs(&project, &logs) } else { Ok(()) };
    rack_project::remove_tree(&project).map_err(failed)?;
    // It stays while there is something in it: the logs of a build that failed, or what is handed over.
    match fs::remove_dir(&work) {
        Err(err) if err.kind() != std::io::ErrorKind::DirectoryNotEmpty => return Err(failed(err)),
        _ => {}
    }
    let (m, made) = made.map_err(|err| relocated(err, &project, &logs))?;
    kept?;
    held.put(&m, made, Source { archive_sha256: Some(record.archive.sha256.clone()), ..Default::default() }, opts.verify)
}

/// Fetches a program's can, unpacks it as a project in `dir` and builds it there with the toolchain.
fn build_apart(held: &Held, cat: &Catalog, record: &CanRecord, toolchain: &str, dir: &Path, opts: InstallOptions) -> Result<(Manifest, Made)> {
    let (e, key) = (held.e, key(&record.name, &record.version));
    let step = e.progress.begin("source");
    let m = unpack_can(fetch(e, record, opts.offline)?, record, dir)?.manifest;
    check_program(&m, || format!("add it to a project: `rack add {key}`"))?;
    crate::without::check_program(&m, dir, &e.manager.host.platform())?;
    step.done(format!("{key} is as the signed catalog has it"));

    let (_, inst) = lockable_toolchain(e, cat, toolchain, opts.offline)?;
    let platform = e.manager.host.platform();
    let other = CheckedWith::of(cat, record, &Running::for_user(toolchain, &platform));
    CheckedWith::notes(other.as_slice(), toolchain).into_iter().for_each(|note| e.progress.note(note));
    let made = (|| {
        let m = rack_publish::select_toolchain(dir, &inst.manifest)?;
        let (m, without_tests) = spare_tests(dir, m, &inst.manifest)?;
        let p = Project::open_within(dir, Wait { limit: e.lock_wait, progress: &e.progress, stop: &|| e.cancel.is_cancelled() })?;
        let made = build_here(held, cat, record, &m, &p, &inst, (opts, without_tests));
        p.close()?;
        made.map(|made| (m, made))
    })();
    inst.release()?;
    made
}

/// Has the program in `dir` do without the cans that only its tests need, and says whether it had any: whoever installs it
/// neither fetches nor proves them, and its tests, which cannot be built then, are no part of its build.
fn spare_tests(dir: &Path, mut m: Manifest, toolchain: &rack_schema::ToolchainManifest) -> Result<(Manifest, bool)> {
    if m.test_dependencies.is_empty() {
        return Ok((m, false));
    }
    m.test_dependencies.clear();
    let at = dir.join(rack_project::MANIFEST_FILE);
    let text = fs::read(&at).map_err(|err| Error::wrap(Code::Io, err, format!("cannot read {}", at.display())))?;
    // It names the foreign code below the program as the can's own file does, and the tests have no more any longer.
    let program = rack_project::Linked::named_in(&fs::read(dir.join(rack_project::BUILD_FILE)).map_err(|err| Error::wrap(Code::Io, err, "cannot read the can's BUILD.bazel"))?).program;
    let build = Workspace::build_of_package(&m, dir, &Default::default(), |linked| *linked = rack_project::Linked { tests: program.clone(), program })?;
    let files = [(rack_project::MANIFEST_FILE, rack_project::edit_manifest(&text, &m)?), (rack_project::MODULE_FILE, rack_project::generate_module(&m, toolchain)?), (rack_project::BUILD_FILE, build)];
    for (name, data) in files {
        fs::write(dir.join(name), data).map_err(|err| Error::wrap(Code::Io, err, format!("cannot write {name}")))?;
    }
    Ok((m, true))
}

/// The kind of a release's can, `lib` or `bin`: the catalog does not say it, so its source is fetched for it.
pub fn can_kind(e: &Env, r: &CanRecord, offline: bool) -> Result<String> {
    kind_of(fetch(e, r, offline)?, r)
}

/// A can's archive, from the cache or the registry, checked against its signed record's digest.
fn fetch(e: &Env, r: &CanRecord, offline: bool) -> Result<fs::File> {
    let (cas, size, key): (Cas, u64, String) = (e.manager.cache(), r.archive.size_bytes as u64, key(&r.name, &r.version));
    match cas.open(&r.archive.sha256, size) {
        Err(err) if offline && err.code == Code::CacheMiss => Err(Error::new(Code::CacheMiss, format!("{key} is not cached: install it online")).with("can", key)),
        Err(err) if !offline && matches!(err.code, Code::CacheMiss | Code::Integrity) => {
            let url = e.manager.root.can_url(&r.archive.url);
            e.manager.cache().telling(&e.progress, format!("fetching {key}")).fetch(e.cancel, &e.manager.archive_policy, &url, &r.archive.sha256, size)?;
            cas.open(&r.archive.sha256, size)
        }
        found => found,
    }
}

fn build_here(program: &Held, cat: &Catalog, record: &CanRecord, m: &Manifest, p: &Project, inst: &rack_toolchain::Installed, (opts, without_tests): (InstallOptions, bool)) -> Result<Made> {
    let e = program.e;
    let text = fs::read(p.dir.join(rack_project::MANIFEST_FILE)).map_err(|err| Error::wrap(Code::Io, err, "cannot read the program's rack.toml"))?;
    let w = Workspace::alone(m.clone(), text)?.unrolled(&p.dir)?;
    let mut st = e.staged(p, &w, w.crates_of(&m.name), inst, vec![], BTreeMap::new());
    st.without_tests = without_tests;
    st.whose = crate::explain::Whose::Cans;
    let platform = e.manager.host.platform();
    let d = rack_registry::discover(Catalogs { snapshot: &cat.parsed, latest: cat }, &Running::for_user(&m.toolchain, &platform), &st.roots(), Mode::ForProgram)?;
    let cans: Vec<&CanRecord> = d.wanted().iter().map(|(name, version)| &d.releases[&key(name, version)]).collect();
    for c in &cans {
        if let Some(warning) = cat.use_can(&c.name, &c.version, Use::Locked(Status::Active))? {
            e.progress.warning(format!("{warning}; {} was published with it", m.name));
        }
    }
    let graph: Vec<LockedCan> = cans.iter().map(|c| LockedCan { name: c.name.clone(), version: c.version.clone(), archive_sha256: c.archive.sha256.clone(), dependencies: c.dependencies.clone() }).collect();
    st.releases = frozen_releases(&d);
    st.expect = Some(graph.clone());
    let (held, facts) = fetch_and_check(e, p, cat, &graph, opts.offline)?;
    st.cas_dir = Some(held.dir.clone());
    st.code = st.workspace.code(&st.top, &crate::archive::foreign_code_of(&facts))?;
    let (shown, linked) = &st.code[&m.name];
    if st.member(&m.name).build_file(*shown, linked, &st.workspace.programs_given(&m.name, &st.code))? != fs::read(p.dir.join(rack_project::BUILD_FILE)).map_err(|err| Error::wrap(Code::Io, err, "cannot read the can's BUILD.bazel"))? {
        return Err(Error::new(Code::Integrity, format!("can {} has a BUILD.bazel that does not name the crates below it that have foreign code", key(&record.name, &record.version))));
    }
    crate::scripts::check_toolchain(&p.dir, &st.workspace, inst)?;
    crate::scripts::check_toolchain_for_cans(&facts, inst)?;
    crate::links::check_owners(&st.workspace, &facts)?;
    st.cans = facts;
    st.scripts = crate::scripts::ready_for(e, &st, &inst.record.archive_sha256, opts.verify, crate::script::How::AsTheUser, &|| Ok(()), &|run, result| crate::frozen::SCRIPT_REPORTS.keep(p, run, result))?;
    let made = build_frozen(program, &mut st, p, inst, cat, cans.into_iter().chain([record]), opts);
    held.release();
    made
}

fn build_frozen<'c>(program: &Held, st: &mut Staged, p: &Project, inst: &rack_toolchain::Installed, cat: &Catalog, cans: impl Iterator<Item = &'c CanRecord>, opts: InstallOptions) -> Result<Made> {
    let (e, archive) = (program.e, &inst.record.archive_sha256);
    let graph = st.expect.clone().unwrap_or_default();
    let by_registry = proved_by(e, cat, &inst.id, cans.map(|c| (c.name.as_str(), c.version.as_str())));
    let reusing = if opts.verify {
        None
    } else {
        let step = e.progress.begin("proof results");
        let able = crate::proofs::takes_results(&inst.manifest);
        if able && !opts.offline {
            crate::proofs::fetch_published(e, &inst.manifest, archive, by_registry.iter().filter_map(|c| Some((c.can, c.proved.here?))))?;
        }
        let reusing = Reusing::start(e, &inst.manifest, archive, Purpose::Build)?;
        step.done(if able { format!("{} at hand", count_of(reusing.as_ref().map_or(0, Reusing::at_hand), "result")) } else { format!("none: toolchain {} takes none", inst.id) });
        reusing
    };
    let not_proved = leaves_out(e, inst, by_registry, st, if opts.verify { Purpose::Verify } else { Purpose::Build });
    tell_left_out(e, st, &not_proved)?;
    let s = (e.sandbox)()?;
    let parent = crate::archive::temp_dir(&p.state(""), "export-")?;
    let out = parent.join("out");
    // From scratch it takes no result, and what it proves is there for later builds.
    st.results = if opts.verify { crate::proofs::recording(&inst.manifest, &parent)? } else { reusing.as_ref().map(Reusing::given) };
    let step = e.progress.begin("build");
    e.progress.working_on(st.targets.join(", "));
    let (run, err) = build_staged(e.cancel, &*s, st, &out);
    if opts.verify && st.results.is_some() && err.is_ok() {
        keep_proved(e, inst, &out, &graph);
    }
    // What a build that failed did prove is kept too.
    let results = reusing.map(|r| r.finish(&out, err.is_ok())).transpose();
    BUILD_REPORTS.keep(p, run.as_ref(), err)?;
    let report = results?.flatten().map(|(report, _)| report);
    if let Some(report) = report.as_ref().filter(|_| not_proved.is_empty()) {
        crate::proofs::note_proved(e, archive, &report.steps, &graph)?;
    }
    let counts: Option<Counts> = report.map(|report| report.counts());
    step.done(proved(counts.as_ref(), &not_proved));
    let run = run.expect("a finished build has its run");
    for (name, reach) in &run.reach {
        say_reach(e, name, Some(reach));
    }
    let every = not_proved.is_empty() && counts.is_none_or(|c| c.taken == 0);
    let taken = program.take(crate::laid::laid_of(st, &run)?)?;
    Ok(Made { taken, toolchain: inst.id.clone(), cans: run.graph, proved: every, not_proved, results: counts })
}

/// The refusal to install a workspace, which its author wrote as `written`: one package is installed, by its own folder.
fn not_one_package(w: &Workspace, written: &str) -> Error {
    let at = |folder: &str| Path::new(written).join(folder).display().to_string().trim_start_matches("./").to_string();
    let programs: Vec<String> = w.members.iter().filter(|m| m.manifest.kind == "bin").map(|m| format!("`--path {}` for {}", at(&m.folder), m.manifest.name)).collect();
    let how = if programs.is_empty() { "none of its members is a program".into() } else { format!("write {}", programs.join(", or ")) };
    Error::new(Code::InvalidArgument, format!("{written} is a workspace, and one package is installed, by its own folder: {how}"))
}

/// Installs the programs of a project, or the one named `bin`, with what its build script left for that, from its lock (rack install --path DIR).
/// `written` is the folder as whoever asks wrote it.
pub fn install_project(e: &Env, dir: &Path, written: &str, bin: Option<&str>, opts: InstallOptions) -> Result<InstallResult> {
    let place = rack_project::locate(dir)?;
    let w = place.read()?;
    if place.here.is_none() {
        return Err(not_one_package(&w, written));
    }
    let name = crate::pick::picked_one(&place, &w, &Pick::Here, "rack install --path")?;
    let m = w.by_name(&name).expect("a picked member").manifest.clone();
    check_program(&m, || "`rack can prepare` makes a library's can".into())?;
    let held = Held::new(e, &name, opts.hand_over)?;
    let pick = bin.map_or(Pick::Here, |bin| Pick::Bin(Box::new(Pick::Here), bin.into()));
    held.builds(None, Asked { version: version(&m.version)?, toolchain: None, project: true, prove: opts.verify, anew: opts.force })?;
    let (mut r, taken, lock): (_, _, Lock) = build_program(e, dir, &name, &pick, (opts.offline, opts.verify), |laid| held.take(laid))?;
    for b in r.built.iter().filter(|b| b.over_foreign) {
        e.progress.note(crate::foreign::not_whole_over_foreign(&b.name));
    }
    // The program does not have the cans of its tests, whatever is known of them.
    r.not_proved.retain(|c| !c.tests_alone);
    // Where nothing was built, how the last build came to its proofs is not known here.
    let proved = opts.verify || (r.not_proved.is_empty() && r.built.iter().all(|b| b.unchanged_since.is_none()) && r.results.is_none_or(|c| c.taken == 0));
    held.put(&m, Made { taken, toolchain: r.toolchain, cans: lock.cans, proved, not_proved: r.not_proved, results: r.results }, Source { project: Some(&place.top), bin, ..Default::default() }, opts.verify)
}

/// Uninstalls a program (rack uninstall NAME).
pub fn uninstall(e: &Env, name: &str) -> Result<UninstallResult> {
    let programs = Programs::new(&e.manager.dirs);
    let _held = programs.hold(checked_name(name)?, Wait { limit: e.lock_wait, progress: &e.progress, stop: &|| e.cancel.is_cancelled() })?;
    let r = uninstall_from(e, &programs, name);
    let elsewhere = r.is_err() && system(e).is_there(name);
    r.map_err(|err| if elsewhere { err.hint(format!("{name} is installed for the whole computer: `sudo rack uninstall --system {name}` removes it")) } else { err })
}

fn checked_name(name: &str) -> Result<&str> {
    if rack_schema::names::is_name(name) {
        return Ok(name);
    }
    Err(Error::new(Code::InvalidArgument, format!("{} is not a program's name", rack_publish::go_quote(name))))
}

/// Removes a program that is held.
pub(crate) fn uninstall_from(e: &Env, programs: &Programs, name: &str) -> Result<UninstallResult> {
    let before = programs.look(checked_name(name)?)?;
    if before.at != At::Ours && before.folders.is_empty() {
        return Err(Error::new(Code::InvalidArgument, format!("rack has installed no program {name}")).with("name", name).hint("`rack install --list` shows those there are"));
    }
    let r = programs.remove(name)?;
    if let Err(why) = programs.sweep(name) {
        e.progress.warning(format!("what is left of other programs is not cleared: {why}"));
    }
    Ok(UninstallResult { name: name.into(), version: r.version, runs: r.runs, untold: r.untold, other: r.other })
}

/// The programs of the whole computer.
pub(crate) fn system(e: &Env) -> Programs {
    Programs::system(&e.manager.host.root)
}

/// The places that programs are installed in: this user's, and the whole computer's where there is one.
pub(crate) fn places(e: &Env) -> Vec<Programs> {
    let system = (!e.manager.host.is_mac()).then(|| system(e));
    std::iter::once(Programs::new(&e.manager.dirs)).chain(system).collect()
}

/// An installed program in which something was revoked.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RevokedProgram {
    pub name: String,
    pub version: String,
    pub system: bool,
    pub what: Withdrawn,
}

/// Every installed program (rack install --list), with what `cat`, the catalog at hand, says of it.
pub fn programs_list(e: &Env, cat: Option<&Catalog>) -> Result<Vec<ListedProgram>> {
    let apparmor = AppArmor::new(&e.manager.host.root);
    let promoted = e.manager.promotions(e.cancel, true)?;
    let of = |programs: &Programs, p: Program| {
        let record = programs.on_record(&p);
        let published = record.as_ref().is_some_and(|r| r.archive_sha256.is_some());
        let newest = match cat.filter(|_| published).map(|cat| choose(e, cat, &promoted, &p.name, None, None)) {
            Some(Ok((v, _))) => Some(v),
            _ => None,
        };
        let state = match &p.installed {
            None => State::NoCommand,
            Some(i) if programs.whole(&p.name, i) => State::Whole,
            Some(_) => State::Damaged,
        };
        let commands = record.as_ref().map_or_else(|| vec![p.name.clone()], Record::commands);
        let newer = |r: &Record| newest.filter(|n| compare_versions(n, &r.version).is_gt());
        ListedProgram {
            command: programs.command(&commands[0]),
            other_commands: commands[1..].to_vec(),
            system: programs.is_system(),
            state,
            proved: record.as_ref().is_some_and(|r| r.proved),
            not_proved: record.iter().flat_map(|r| &r.not_proved).map(|c| key(&c.name, &c.version)).collect(),
            foreign: record.as_ref().map_or(vec![], |r| r.foreign.clone()),
            withdrawn: record.as_ref().zip(cat).map_or(vec![], |(r, cat)| withdrawn(cat, r)),
            taken: record.as_ref().map(|r| r.project.as_ref().map_or(Taken::Registry, |p| Taken::Project(p.into()))),
            version: record.as_ref().map(|r| r.version.clone()),
            toolchain: record.as_ref().map(|r| r.toolchain.clone()),
            newer: record.as_ref().and_then(newer),
            bin: record.as_ref().and_then(|r| r.bin.clone()),
            verify: record.as_ref().is_some_and(|r| r.verify),
            namespaces: programs.is_system() && apparmor.gives(&p.name),
            name: p.name,
        }
    };
    let mut all = vec![];
    for programs in places(e) {
        all.extend(programs.all()?.into_iter().map(|p| of(&programs, p)));
    }
    Ok(all)
}

/// The installed programs in which something was revoked, by the catalog at hand, each with the first thing that was.
pub fn programs_revoked(e: &Env, cat: &Catalog) -> Result<Vec<RevokedProgram>> {
    let revoked = |system: bool, p: Program| {
        let r = p.installed?.record?;
        let found = withdrawn(cat, &r).into_iter().find(|w| w.revoked)?;
        Some(RevokedProgram { name: r.name, version: r.version, system, what: found })
    };
    let mut all = vec![];
    for programs in places(e) {
        all.extend(programs.all()?.into_iter().filter_map(|p| revoked(programs.is_system(), p)));
    }
    Ok(all)
}

/// Clears what installs that failed left in the cache, where none is at work, and returns how many bytes that were.
pub(crate) fn prune(e: &Env) -> Result<u64> {
    let dir = e.manager.dirs.installing();
    let entries = match fs::read_dir(&dir) {
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => return Ok(0),
        entries => entries.map_err(|err| Error::wrap(Code::Io, err, format!("cannot read {}", dir.display())))?,
    };
    let programs = Programs::new(&e.manager.dirs);
    let mut bytes = 0;
    for entry in entries.flatten() {
        let (at, name) = (entry.path(), entry.file_name().to_string_lossy().into_owned());
        let _held = match programs.hold(&name, Wait { limit: Duration::from_millis(1), progress: &Default::default(), stop: &|| false }) {
            Err(err) if err.code == Code::Locked => continue,
            held => held?,
        };
        let failed = |err| Error::wrap(Code::Io, err, format!("cannot clear {}", at.display()));
        bytes += rack_project::bytes_under(&at).map_err(failed)?;
        rack_project::remove_tree(&at).map_err(failed)?;
    }
    Ok(bytes)
}
