//! The record of the last build of each project or member (section 7.6), by which rack build and rack run tell whether what is
//! there is what a build now would make: all that it was made from, and the digest of what it made.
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
use rack_project::{BuiltAction, BuiltFacts, Ended, Need, OUT_DIR, RecordKind, RecordPlace, RecordStep, TEMP_PREFIX, Work, WorkWhy, after, decide_built};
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

/// A build that passed.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Record {
    /// The real path of the project's or workspace's folder.
    project: PathBuf,
    /// What was built, by its name.
    member: String,
    /// When it was built, in seconds since 1970.
    built_at: i64,
    pub inputs: Inputs,
    /// The imported proof results that it took: each one's key, and the digest of what was kept under it.
    pub imported: BTreeMap<String, String>,
    /// The digest of each file that it left in .rack/out, by name: the program, and on a Mac how far its verdict reaches; or
    /// the files of the library.
    made: BTreeMap<String, String>,
    /// The proof steps of the build that made it, which may have made other members too, where the toolchain takes results.
    pub proofs: Option<Report>,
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
        let failed = |e| Error::wrap(Code::Internal, e, "cannot write the record of a build");
        let record = serde_json::to_string(self).map_err(failed)?;
        let data = serde_json::to_vec(&Sealed { sha256: rack_project::sha256(record.as_bytes()), record }).map_err(failed)?;
        rack_project::ensure_private_dir(dir)?;
        let change = rack_project::acquire(&change_lock(dir), Some(wait))?;
        rack_project::write_file_atomic(&path(dir, &self.project, &self.member), &data, 0o600)?;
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

/// What a build that passed is made of, for its record.
pub(crate) struct Made {
    /// The digest of each file written, by name.
    pub files: BTreeMap<String, String>,
    /// The imported proof results that it took.
    pub imported: BTreeMap<String, String>,
    pub proofs: Option<Report>,
}

/// The record of the builds of one project or member.
pub(crate) struct Builds {
    dir: PathBuf,
    wait: Duration,
    /// The real path of the project's folder.
    project: PathBuf,
    member: String,
    /// The first of the files that a build of it leaves: the program, or the library's interface.
    first: String,
}

impl Builds {
    pub fn of(dir: PathBuf, wait: Duration, project: &Path, member: &str, first: String) -> Result<Builds> {
        let project = fs::canonicalize(project).map_err(io_err("cannot find the real path of", project))?;
        Ok(Builds { dir, wait, project, member: member.into(), first })
    }

    /// Records a build that passed, in place of the one before.
    pub fn record(&self, inputs: Inputs, made: Made) -> Result<()> {
        let Made { files, imported, proofs } = made;
        Record { project: self.project.clone(), member: self.member.clone(), built_at: Time::now().unix(), inputs, imported, made: files, proofs }.write(&self.dir, self.wait)
    }

    /// The record that is there, if it is this member's.
    fn last(&self) -> Option<Record> {
        read(&path(&self.dir, &self.project, &self.member)).filter(|r| r.project == self.project && r.member == self.member && r.made.contains_key(&self.first))
    }

    /// Takes the record back where work on these inputs, which did not pass, puts it in doubt.
    pub fn did_not_pass(&self, inputs: &Inputs, work: &Work, ended: Ended) -> Result<()> {
        let Some(record) = self.last() else { return Ok(()) };
        // What a run proves of the cans says nothing against the project's own code, and its own code is proved in each.
        let same = record.inputs == Inputs { without: record.inputs.without.clone(), ..inputs.clone() };
        match after(&RecordPlace::Build, same, work, ended) {
            RecordStep::Forget => forget(&self.dir, self.wait, &record),
            RecordStep::Keep | RecordStep::Write => Ok(()),
        }
    }

    /// Compares the last build with what one now would be made from. `imported` gives the digest of what is kept now
    /// under the key of an imported proof result.
    pub fn look(&self, now: &Inputs, imported: impl Fn(&str) -> Option<String>) -> Result<Found> {
        if self.dir.exists() {
            rack_project::ensure_private_dir(&self.dir)?;
        }
        let Some(record) = self.last() else {
            let none = BuiltFacts { recorded: false, rack: false, toolchain: false, options: false, lock: false, files: false, imported: false, kind: RecordKind::Build, intact: false };
            return self.decided(none, None, None, now);
        };
        let out = self.project.join(OUT_DIR);
        let mut made: BTreeMap<&str, Vec<u8>> = BTreeMap::new();
        for (name, sha256) in &record.made {
            let path = out.join(name);
            // Never a pipe, which would be waited for.
            if fs::symlink_metadata(&path).is_ok_and(|m| m.is_file())
                && let Ok(data) = fs::read(&path)
                && rack_project::sha256(&data) == *sha256
            {
                made.insert(name, data);
            }
        }
        let was = &record.inputs;
        let facts = BuiltFacts {
            recorded: true,
            rack: was.rack == now.rack,
            toolchain: was.toolchain == now.toolchain,
            options: was.options == now.options && was.without == now.without,
            lock: was.lock == now.lock,
            files: was.files == now.files,
            imported: record.imported.iter().all(|(key, sha256)| imported(key).as_ref() == Some(sha256)),
            kind: RecordKind::Build,
            intact: made.len() == record.made.len(),
        };
        let first = made.remove(self.first.as_str());
        let reach = made.remove(Reach::file_name(&self.member).as_str());
        self.decided(facts, Some((&record, first)), reach, now)
    }

    fn decided(&self, facts: BuiltFacts, last: Option<(&Record, Option<Vec<u8>>)>, reach: Option<Vec<u8>>, now: &Inputs) -> Result<Found> {
        let (member, out) = (&self.member, format!("{OUT_DIR}/{}", self.first));
        let why = match (decide_built(&Need::Artifact, &facts), last) {
            (BuiltAction::Use, Some((record, Some(data)))) => {
                let reach = reach.map(|data| Reach::parse(member, &data)).transpose()?;
                return Ok(Found::Built { data, at: Time::from_unix(record.built_at), reach });
            }
            // The first build surprises nobody.
            (BuiltAction::Use, _) | (BuiltAction::Work(_), None) => return Ok(Found::Build { why: None }),
            (BuiltAction::Work(why), Some((record, _))) => match why {
                WorkWhy::NoRecord | WorkWhy::Asked | WorkWhy::OtherKind => return Ok(Found::Build { why: None }),
                WorkWhy::OtherRack => format!("rack {} built {member}, and this is {}", record.inputs.rack, now.rack),
                WorkWhy::OtherToolchain => "the toolchain has changed".into(),
                WorkWhy::OtherOptions => "the build's options have changed, such as how many processors it may use".into(),
                WorkWhy::OtherLock => "rack.lock has changed".into(),
                WorkWhy::OtherFiles => difference(&record.inputs.files, &now.files),
                WorkWhy::ImportedGone => "an imported proof result that it took is no longer kept".into(),
                WorkWhy::Changed => format!("{out} is not as it was built"),
            },
        };
        Ok(Found::Build { why: Some(why) })
    }
}

/// Where the record of a member of the project with this real path is.
fn path(dir: &Path, project: &Path, member: &str) -> PathBuf {
    use std::os::unix::ffi::OsStrExt;
    let name = [project.as_os_str().as_bytes(), b"\0", member.as_bytes()].concat();
    dir.join(format!("{}.json", rack_project::sha256(&name)))
}

fn change_lock(dir: &Path) -> PathBuf {
    dir.join("change.lock")
}

/// Removes a record, so that the next build is made.
fn forget(dir: &Path, wait: Duration, record: &Record) -> Result<()> {
    let change = rack_project::acquire(&change_lock(dir), Some(wait))?;
    let path = path(dir, &record.project, &record.member);
    match fs::remove_file(&path) {
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => return Err(io_err("cannot remove", &path)(e)),
        _ => {}
    }
    change.release()
}

/// The records of all the members of the project in `project`.
pub(crate) fn of_project(dir: &Path, project: &Path) -> Result<Vec<Record>> {
    let project = fs::canonicalize(project).map_err(io_err("cannot find the real path of", project))?;
    let entries = match fs::read_dir(dir) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(vec![]),
        entries => entries.map_err(io_err("cannot read", dir))?,
    };
    let mut records = vec![];
    for e in entries {
        records.extend(read(&e.map_err(io_err("cannot read", dir))?.path()).filter(|r| r.project == project));
    }
    records.sort_by(|a, b| a.member.cmp(&b.member));
    Ok(records)
}

/// Takes back the builds of a project that rest on the proof result with this key, so that the next build of each is made.
pub(crate) fn forget_resting_on(dir: &Path, wait: Duration, project: &Path, key: &str) -> Result<()> {
    let rests = |r: &Record| r.proofs.as_ref().is_some_and(|p| p.steps.iter().any(|s| s.key == key));
    of_project(dir, project)?.iter().filter(|r| rests(r)).try_for_each(|r| forget(dir, wait, r))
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

/// Forgets the builds whose project is gone or of which nothing is left, those that cannot be read, and what an ended change left (rack cache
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
        if !name.starts_with(TEMP_PREFIX) && read(&path).is_some_and(|r| r.made.keys().any(|name| r.project.join(OUT_DIR).join(name).exists())) {
            result.retained_bytes += bytes;
        } else {
            fs::remove_file(&path).map_err(io_err("cannot remove", &path))?;
            result.removed_bytes += bytes;
        }
    }
    change.release()?;
    Ok(result)
}
