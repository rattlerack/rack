//! The records of the last build of each project or member, and of the last pass of its tests (section 7.6), by which rack
//! build, run and test tell whether the work was done already: all that it was made from, and of a build the digest of what it
//! made.
//!
//! The records lie in the user's own store and never in a project: a project can come from somebody else, with a program
//! and a record of it that fit each other, and rack would then start as checked what no rack here ever built. A record is
//! found by the project's real path and the member's name, and holds both. It is no secret and no signature: it says what
//! this user's rack did, as the kept proof results do.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::time::Duration;

use rack_failure::{Code, Error, Result};
use rack_project::{BuiltAction, BuiltFacts, Ended, Need, OUT_DIR, RecordKind, RecordPlace, RecordStep, TEMP_PREFIX, Tests, Work, WorkWhy, after, decide_built};
use rack_schema::Time;
use rack_transport::PruneResult;
use serde::{Deserialize, Serialize};

use crate::kept::io_err;
use crate::proofs::Report;
use crate::reach::Reach;

/// The version of rack that builds, which every crate of it has.
const RACK: &str = env!("CARGO_PKG_VERSION");

/// What a project or a member is built from, each part as a digest of it or in its own words.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Inputs {
    pub rack: String,
    /// The installed toolchain's archive. Its files are checked against it before every build and run.
    pub toolchain: String,
    pub options: String,
    /// rack.lock, which pins the cans.
    pub lock: String,
    /// The digest of each of the project's files that Bazel read, by path from the project's or workspace's folder.
    pub files: BTreeMap<String, String>,
    /// The cans below it whose proofs were left out.
    pub without: BTreeSet<String>,
}

impl Inputs {
    pub fn new(toolchain: &str, options: String, lock: &[u8], files: BTreeMap<String, String>, without: BTreeSet<String>) -> Inputs {
        Inputs { rack: RACK.into(), toolchain: toolchain.into(), options, lock: rack_project::sha256(lock), files, without }
    }
}

/// A build that passed, or tests that did.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Record {
    /// The real path of the project's or workspace's folder.
    project: PathBuf,
    /// What was built or tested, by its name.
    member: String,
    /// When it passed, in seconds since 1970.
    at: i64,
    pub inputs: Inputs,
    /// The imported proof results that it took: each one's key, and the digest of what was kept under it. Of tests, all those
    /// that were given to the run: what it took is told by files that the project's own code could write to.
    pub imported: BTreeMap<String, String>,
    pub of: Of,
}

/// What a record is of.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) enum Of {
    Build(Artifacts),
    Tests(Passed),
}

/// What a build left.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Artifacts {
    /// The digest of each file that it left in .rack/out, by name: the program, and on a Mac how far its verdict reaches; or
    /// the files of the library.
    pub files: BTreeMap<String, String>,
    /// The proof steps of the build that made it, which may have made other members too, where the toolchain takes results.
    pub proofs: Option<Report>,
}

/// The tests that passed.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Passed {
    /// The name that was asked for, or none for all of them.
    pub only: Option<String>,
    /// The test target, or none where there are no tests.
    pub target: Option<String>,
    /// Those that ran, by name, in their order.
    pub tests: Vec<String>,
    /// Those that are ignored, of a run of all.
    pub ignored: Vec<String>,
    /// How many the name left out.
    pub left_out: usize,
}

impl Passed {
    fn which(&self) -> Tests {
        tests_of(self.only.as_deref())
    }

    /// Whether this names every test there is: a run of all did, unless its log named none though there is a test target.
    fn is_complete(&self) -> bool {
        self.only.is_none() && (self.target.is_none() || !self.tests.is_empty() || !self.ignored.is_empty())
    }

    /// What this says of the tests asked for, which it speaks for: those that ran, and how many others there are. A name
    /// names the test whose whole name it is, or else each whose name contains it, as when they are run.
    fn say(&self, asked: Option<&str>) -> (Vec<String>, usize) {
        let Some(name) = asked.filter(|_| self.only.is_none()) else { return (self.tests.clone(), self.left_out) };
        let whole = self.tests.iter().chain(&self.ignored).any(|t| t == name);
        let named: Vec<String> = self.tests.iter().filter(|t| if whole { *t == name } else { t.contains(name) }).cloned().collect();
        let left_out = self.tests.len() - named.len();
        (named, left_out)
    }
}

pub(crate) fn tests_of(only: Option<&str>) -> Tests {
    only.map_or(Tests::All, |name| Tests::Named(name.into()))
}

/// A record as it is written: with its digest, so that damage is told.
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Sealed {
    sha256: String,
    record: String,
}

impl Record {
    /// Puts the record in its place in the store `dir`.
    pub fn write(&self, dir: &Path, wait: Duration) -> Result<()> {
        let failed = |e| Error::wrap(Code::Internal, e, "cannot write a record");
        let record = serde_json::to_string(self).map_err(failed)?;
        let data = serde_json::to_vec(&Sealed { sha256: rack_project::sha256(record.as_bytes()), record }).map_err(failed)?;
        rack_project::ensure_private_dir(dir)?;
        let change = rack_project::acquire(&change_lock(dir), Some(wait))?;
        rack_project::write_file_atomic(&path(dir, &self.project, &self.member, self.kind()), &data, 0o600)?;
        change.release()
    }
}

/// What there is of the last build.
pub(crate) enum Found {
    /// What a build now would make is there. `data` are the bytes of its first file, the very ones that were checked.
    Built { data: Vec<u8>, at: Time, reach: Option<Reach> },
    /// It has to be built, and why, when the user would not expect it.
    Build { why: Option<String> },
}

/// What there is of the last pass of the tests.
pub(crate) enum FoundTests {
    /// They passed on what a run now would be made from: those asked for that ran, and how many others there are. `all` is the
    /// whole record, where it names every test.
    Passed { at: Time, target: Option<String>, tests: Vec<String>, left_out: usize, all: Option<Passed> },
    /// They have to run, and why, when the user would not expect it.
    Run { why: Option<String> },
}

/// The records of one project or member: of its last build, and of the last pass of its tests.
pub(crate) struct Records {
    dir: PathBuf,
    wait: Duration,
    /// The real path of the project's folder.
    project: PathBuf,
    member: String,
    /// The first of the files that a build of it leaves: the program, or the library's interface.
    first: String,
}

/// A record that has yet to be compared: nothing is known of it.
const NOTHING: BuiltFacts = BuiltFacts { recorded: false, rack: false, toolchain: false, options: false, lock: false, files: false, imported: false, kind: RecordKind::Build, intact: false };

impl Records {
    pub fn of(dir: PathBuf, wait: Duration, project: &Path, member: &str, first: String) -> Result<Records> {
        let project = fs::canonicalize(project).map_err(io_err("cannot find the real path of", project))?;
        Ok(Records { dir, wait, project, member: member.into(), first })
    }

    fn write(&self, inputs: Inputs, imported: BTreeMap<String, String>, of: Of) -> Result<()> {
        Record { project: self.project.clone(), member: self.member.clone(), at: Time::now().unix(), inputs, imported, of }.write(&self.dir, self.wait)
    }

    /// Records a build that passed, in place of the one before.
    pub fn built(&self, inputs: Inputs, imported: BTreeMap<String, String>, made: Artifacts) -> Result<()> {
        self.write(inputs, imported, Of::Build(made))
    }

    /// Records tests that passed, unless the record of all of them speaks for these already.
    pub fn passed(&self, inputs: Inputs, imported: BTreeMap<String, String>, passed: Passed) -> Result<()> {
        let last = self.last_pass();
        let was = last.as_ref().map(|(_, p)| p.which());
        let same = last.is_some_and(|(r, _)| r.inputs == inputs && r.imported.iter().all(|(key, sha256)| imported.get(key) == Some(sha256)));
        match after(&RecordPlace::Tests(was), same, &Work::Tests(passed.which()), Ended::Passed) {
            RecordStep::Write => self.write(inputs, imported, Of::Tests(passed)),
            RecordStep::Keep | RecordStep::Forget => Ok(()),
        }
    }

    /// The record of this kind that is there, if it is this member's.
    fn last(&self, kind: &str) -> Option<Record> {
        read(&path(&self.dir, &self.project, &self.member, kind)).filter(|r| r.project == self.project && r.member == self.member)
    }

    fn last_build(&self) -> Option<(Record, Artifacts)> {
        let r = self.last(BUILD)?;
        let Of::Build(made) = r.of.clone() else { return None };
        made.files.contains_key(&self.first).then_some((r, made))
    }

    fn last_pass(&self) -> Option<(Record, Passed)> {
        let r = self.last(TESTS)?;
        let Of::Tests(passed) = r.of.clone() else { return None };
        Some((r, passed))
    }

    /// Takes back the records that work on these inputs, which did not pass, puts in doubt.
    pub fn did_not_pass(&self, inputs: &Inputs, work: &Work, ended: Ended) -> Result<()> {
        let build = self.last_build().map(|(r, _)| (r, RecordPlace::Build));
        let tests = self.last_pass().map(|(r, p)| (r, RecordPlace::Tests(Some(p.which()))));
        for (record, place) in build.into_iter().chain(tests) {
            // What a run proves of the cans says nothing against the project's own code, and its own code is proved in each.
            let same = record.inputs == Inputs { without: record.inputs.without.clone(), ..inputs.clone() };
            if after(&place, same, work, ended) == RecordStep::Forget {
                forget(&self.dir, self.wait, &record)?;
            }
        }
        Ok(())
    }

    /// How a record's inputs compare with those of now. `imported` gives the digest of what is kept now under the key of an
    /// imported proof result.
    fn compare(&self, record: &Record, now: &Inputs, imported: impl Fn(&str) -> Option<String>, kind: RecordKind, intact: bool) -> BuiltFacts {
        let was = &record.inputs;
        BuiltFacts {
            recorded: true,
            rack: was.rack == now.rack,
            toolchain: was.toolchain == now.toolchain,
            options: was.options == now.options && was.without == now.without,
            lock: was.lock == now.lock,
            files: was.files == now.files,
            imported: record.imported.iter().all(|(key, sha256)| imported(key).as_ref() == Some(sha256)),
            kind,
            intact,
        }
    }

    fn check_dir(&self) -> Result<()> {
        if self.dir.exists() { rack_project::ensure_private_dir(&self.dir) } else { Ok(()) }
    }

    /// Compares the last build with what one now would be made from.
    pub fn look(&self, now: &Inputs, imported: impl Fn(&str) -> Option<String>) -> Result<Found> {
        self.check_dir()?;
        let Some((record, made)) = self.last_build() else { return Ok(Found::Build { why: self.why(decide_built(&Need::Artifact, &NOTHING), None, now) }) };
        let out = self.project.join(OUT_DIR);
        let mut there: BTreeMap<&str, Vec<u8>> = BTreeMap::new();
        for (name, sha256) in &made.files {
            let path = out.join(name);
            // Never a pipe, which would be waited for.
            if fs::symlink_metadata(&path).is_ok_and(|m| m.is_file())
                && let Ok(data) = fs::read(&path)
                && rack_project::sha256(&data) == *sha256
            {
                there.insert(name, data);
            }
        }
        let action = decide_built(&Need::Artifact, &self.compare(&record, now, imported, RecordKind::Build, there.len() == made.files.len()));
        match (action, there.remove(self.first.as_str())) {
            (BuiltAction::Use, Some(data)) => {
                let reach = there.remove(Reach::file_name(&self.member).as_str()).map(|data| Reach::parse(&self.member, &data)).transpose()?;
                Ok(Found::Built { data, at: Time::from_unix(record.at), reach })
            }
            (action, _) => Ok(Found::Build { why: self.why(action, Some(&record), now) }),
        }
    }

    /// Compares the last pass of the tests with what a run now would be made from. `only` is the name of the tests asked for,
    /// and `again` that they are to run whatever is on record.
    pub fn look_tests(&self, only: Option<&str>, again: bool, now: &Inputs, imported: impl Fn(&str) -> Option<String>) -> Result<FoundTests> {
        self.check_dir()?;
        let asked = tests_of(only);
        let need = if again { Need::TestsAgain(asked) } else { Need::Tests(asked) };
        let Some((record, passed)) = self.last_pass() else { return Ok(FoundTests::Run { why: self.why(decide_built(&need, &NOTHING), None, now) }) };
        // Nothing is left of tests that passed, to be harmed.
        match decide_built(&need, &self.compare(&record, now, imported, RecordKind::Passed(passed.which()), true)) {
            BuiltAction::Use => {
                let (tests, left_out) = passed.say(only);
                Ok(FoundTests::Passed { at: Time::from_unix(record.at), target: passed.target.clone(), tests, left_out, all: passed.is_complete().then_some(passed) })
            }
            action => Ok(FoundTests::Run { why: self.why(action, Some(&record), now) }),
        }
    }

    /// What the user is told of why the work is done, unless it surprises nobody: it is the first, or was asked for.
    fn why(&self, action: BuiltAction, last: Option<&Record>, now: &Inputs) -> Option<String> {
        let (BuiltAction::Work(why), Some(record)) = (action, last) else { return None };
        Some(match why {
            WorkWhy::NoRecord | WorkWhy::Asked | WorkWhy::OtherKind => return None,
            WorkWhy::OtherRack => format!("rack {} {} {}, and this is {}", record.inputs.rack, if matches!(record.of, Of::Build(_)) { "built" } else { "tested" }, self.member, now.rack),
            WorkWhy::OtherToolchain => "the toolchain has changed".into(),
            WorkWhy::OtherOptions => "the build's options have changed, such as how many processors it may use".into(),
            WorkWhy::OtherLock => "rack.lock has changed".into(),
            WorkWhy::OtherFiles => difference(&record.inputs.files, &now.files),
            WorkWhy::ImportedGone => format!("an imported proof result that {} is no longer kept", if matches!(record.of, Of::Build(_)) { "it took" } else { "was at hand" }),
            WorkWhy::Changed => format!("{OUT_DIR}/{} is not as it was built", self.first),
        })
    }
}

/// The two kinds of a record, in the names of their files.
const BUILD: &str = "build";
const TESTS: &str = "tests";

impl Record {
    fn kind(&self) -> &'static str {
        if matches!(self.of, Of::Build(_)) { BUILD } else { TESTS }
    }

    /// Whether what it is of may still be there: something of the build, or the project whose tests passed.
    fn stands(&self) -> bool {
        match &self.of {
            Of::Build(made) => made.files.keys().any(|name| self.project.join(OUT_DIR).join(name).exists()),
            Of::Tests(_) => [rack_project::MANIFEST_FILE, rack_project::WORKSPACE_FILE].iter().any(|name| self.project.join(name).exists()),
        }
    }
}

/// Where the record of this kind of a member of the project with this real path is.
fn path(dir: &Path, project: &Path, member: &str, kind: &str) -> PathBuf {
    use std::os::unix::ffi::OsStrExt;
    let name = [project.as_os_str().as_bytes(), b"\0", member.as_bytes(), b"\0", kind.as_bytes()].concat();
    dir.join(format!("{}.json", rack_project::sha256(&name)))
}

fn change_lock(dir: &Path) -> PathBuf {
    dir.join("change.lock")
}

/// Removes a record, so that its work is done again.
fn forget(dir: &Path, wait: Duration, record: &Record) -> Result<()> {
    let change = rack_project::acquire(&change_lock(dir), Some(wait))?;
    let path = path(dir, &record.project, &record.member, record.kind());
    match fs::remove_file(&path) {
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => return Err(io_err("cannot remove", &path)(e)),
        _ => {}
    }
    change.release()
}

/// The records of the last builds of all the members of the project in `project`, and the proof steps of each.
fn builds_of(dir: &Path, project: &Path) -> Result<Vec<(Record, Report)>> {
    let project = fs::canonicalize(project).map_err(io_err("cannot find the real path of", project))?;
    let entries = match fs::read_dir(dir) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(vec![]),
        entries => entries.map_err(io_err("cannot read", dir))?,
    };
    let mut records = vec![];
    for e in entries {
        records.extend(read(&e.map_err(io_err("cannot read", dir))?.path()).filter(|r| r.project == project));
    }
    records.sort_by(|a: &Record, b| a.member.cmp(&b.member));
    Ok(records.into_iter().filter_map(|r| if let Of::Build(Artifacts { proofs: Some(proofs), .. }) = &r.of { let proofs = proofs.clone(); Some((r, proofs)) } else { None }).collect())
}

/// The proof steps of the last build of each member of a project, where the toolchain takes results.
pub(crate) fn proofs_of(dir: &Path, project: &Path) -> Result<Vec<Report>> {
    Ok(builds_of(dir, project)?.into_iter().map(|(_, proofs)| proofs).collect())
}

/// Takes back the builds of a project that rest on the proof result with this key, so that the next build of each is made.
pub(crate) fn forget_resting_on(dir: &Path, wait: Duration, project: &Path, key: &str) -> Result<()> {
    builds_of(dir, project)?.iter().filter(|(_, proofs)| proofs.steps.iter().any(|s| s.key == key)).try_for_each(|(r, _)| forget(dir, wait, r))
}

/// Reads a record; none when there is none, or it is damaged or of another form.
pub(crate) fn read(path: &Path) -> Option<Record> {
    let sealed: Sealed = serde_json::from_slice(&fs::read(path).ok()?).ok()?;
    if rack_project::sha256(sealed.record.as_bytes()) != sealed.sha256 {
        return None;
    }
    serde_json::from_str(&sealed.record).ok()
}

/// How the project's files differ from those of the last build: the first that does, and how many more do.
fn difference(was: &BTreeMap<String, String>, now: &BTreeMap<String, String>) -> String {
    let paths: BTreeSet<&String> = was.keys().chain(now.keys()).filter(|p| was.get(*p) != now.get(*p)).collect();
    let Some(first) = paths.first() else { return "the project's files have changed".into() };
    let how = match (was.contains_key(*first), now.contains_key(*first)) {
        (true, false) => "is gone",
        (false, _) => "is new",
        _ => "has changed",
    };
    match paths.len() - 1 {
        0 => format!("{first} {how}"),
        more => format!("{first} {how}, and {more} more"),
    }
}

/// When something was built, by the clock of the user: the time alone, of today.
pub fn clock(at: Time) -> String {
    let local = |t: Time| {
        // SAFETY: a zeroed tm is a valid one to fill, and localtime_r writes no more than it.
        unsafe {
            let (seconds, mut tm) = (t.unix() as libc::time_t, std::mem::zeroed::<libc::tm>());
            (!libc::localtime_r(&seconds, &mut tm).is_null()).then_some((tm.tm_year + 1900, tm.tm_mon + 1, tm.tm_mday, tm.tm_hour, tm.tm_min))
        }
    };
    match (local(at), local(Time::now())) {
        (Some((y, mo, d, h, mi)), Some((y2, mo2, d2, ..))) if (y, mo, d) == (y2, mo2, d2) => format!("{h:02}:{mi:02}"),
        (Some((y, mo, d, h, mi)), _) => format!("{h:02}:{mi:02} on {y:04}-{mo:02}-{d:02}"),
        (None, _) => rack_schema::format_time(at),
    }
}

/// Forgets the builds of which nothing is left, the tests whose project is gone, those that cannot be read, and what an ended change left (rack cache
/// prune).
pub(crate) fn prune(dir: &Path, wait: Duration) -> Result<PruneResult> {
    let mut result = PruneResult::default();
    if !dir.exists() {
        return Ok(result);
    }
    rack_project::ensure_private_dir(dir)?;
    let change = rack_project::acquire(&change_lock(dir), Some(wait))?;
    for e in fs::read_dir(dir).map_err(io_err("cannot read", dir))? {
        let path = e.map_err(io_err("cannot read", dir))?.path();
        let name = path.file_name().unwrap_or_default().to_string_lossy().into_owned();
        if !name.ends_with(".json") && !name.starts_with(TEMP_PREFIX) {
            continue;
        }
        let bytes = fs::symlink_metadata(&path).map_err(io_err("cannot read", &path))?.len();
        if !name.starts_with(TEMP_PREFIX) && read(&path).is_some_and(|r| r.stands()) {
            result.retained_bytes += bytes;
        } else {
            fs::remove_file(&path).map_err(io_err("cannot remove", &path))?;
            result.removed_bytes += bytes;
        }
    }
    change.release()?;
    Ok(result)
}

#[cfg(test)]
mod tests {
    use super::*;

    // As the script beside the tests chooses among them.
    #[test]
    fn a_name_names_the_same_tests_on_record_as_in_a_run() {
        let all = |names: &[&str]| names.iter().map(|n| n.to_string()).collect::<Vec<_>>();
        let every = Passed { only: None, target: Some("//:wire_test".into()), tests: all(&["wire::adds", "wire::adds_twice", "wire::slow_down"]), ignored: all(&["wire::slow"]), left_out: 0 };
        for (name, tests, left_out) in [("wire::adds", &["wire::adds"][..], 2), ("adds", &["wire::adds", "wire::adds_twice"], 1), ("down", &["wire::slow_down"], 2), ("wire::slow", &[], 3), ("a*s", &[], 3)] {
            assert_eq!(every.say(Some(name)), (all(tests), left_out), "{name}");
        }
        assert_eq!(every.say(None), (every.tests.clone(), 0));
        assert!(every.is_complete() && !Passed { tests: vec![], ignored: vec![], ..every.clone() }.is_complete());
        let some = Passed { only: Some("adds".into()), tests: all(&["wire::adds"]), ignored: vec![], left_out: 3, ..every };
        assert_eq!(some.say(Some("adds")), (all(&["wire::adds"]), 3));
        assert!(!some.is_complete());
    }
}
