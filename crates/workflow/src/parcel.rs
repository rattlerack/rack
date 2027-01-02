//! A program that is installed for the whole computer changes hands once (section 8.2): the person whom root has build it writes what was
//! built, and root puts it in place. Nothing of it is run by root, and what is written is held to what an installed program may be. That the
//! bytes are what the source gives, root takes from the person who had the right to be root.

use std::collections::{BTreeMap, BTreeSet};
use std::io::{Read, Write};

use rack_failure::{Code, Error, Result};
use rack_programs::{AppArmor, Leave, Profile, Programs, Record, Staged, profiled};
use rack_project::{Lock, Wait};
use rack_schema::Version;
use serde::{Deserialize, Serialize};

use crate::consumer::Env;
use crate::laid::stays_inside;
use crate::program::{InstallResult, UninstallResult, place, system};
use crate::proofs::Counts;
use crate::without::NotProved;

/// What was built, for root to put in place.
#[derive(Debug)]
pub struct Parcel {
    pub(crate) record: Record,
    pub(crate) files: Staged,
    /// Nobody else changes the program where they lie.
    pub(crate) held: Lock,
}

#[derive(Serialize, Deserialize)]
struct Entry {
    path: String,
    size: u64,
    executable: bool,
}

#[derive(Serialize, Deserialize)]
struct Left {
    name: String,
    version: String,
    platforms: Vec<String>,
    checked_with: Option<String>,
}

#[derive(Serialize, Deserialize)]
struct Failed {
    code: String,
    message: String,
    hint: Option<String>,
}

/// What stands before the files.
#[derive(Serialize, Deserialize)]
struct Head {
    /// The version of rack that wrote it, which has to be the one that reads it.
    rack: String,
    failed: Option<Failed>,
    name: String,
    version: String,
    toolchain: String,
    proved: bool,
    not_proved: Vec<Left>,
    foreign: Vec<String>,
    results: Option<(usize, usize, usize, usize)>,
    /// None where what was asked for is there already.
    record: Option<Record>,
    files: Vec<Entry>,
}

const RACK: &str = env!("CARGO_PKG_VERSION");

fn write(to: &mut dyn Write, head: &Head) -> Result<()> {
    let failed = |e| Error::wrap(Code::Io, e, "cannot hand over what was built");
    let data = serde_json::to_vec(head).map_err(|e| Error::wrap(Code::Internal, e, "cannot hand over what was built"))?;
    to.write_all(&(data.len() as u64).to_le_bytes()).and_then(|()| to.write_all(&data)).map_err(failed)
}

/// Writes what an install with [`crate::InstallOptions::hand_over`] gave, of which only a part is in memory at a time.
pub fn hand_over(to: &mut dyn Write, r: &InstallResult) -> Result<()> {
    let files = r.parcel.as_ref().map_or_else(BTreeMap::new, |p| p.files.files());
    let head = Head {
        rack: RACK.into(),
        failed: None,
        name: r.name.clone(),
        version: r.version.clone(),
        toolchain: r.toolchain.clone(),
        proved: r.proved,
        not_proved: r.not_proved.iter().map(|c| Left { name: c.name.clone(), version: c.version.clone(), platforms: c.platforms.clone(), checked_with: c.checked_with.clone() }).collect(),
        foreign: r.foreign.clone(),
        results: r.results.map(|c| (c.proved, c.taken, c.imported, c.published)),
        record: r.parcel.as_ref().map(|p| p.record.clone()),
        files: files.iter().map(|(path, (f, size))| Entry { path: path.clone(), size: *size, executable: f.executable }).collect(),
    };
    write(to, &head)?;
    let failed = |e| Error::wrap(Code::Io, e, "cannot hand over what was built");
    for (path, (f, size)) in &files {
        let written = std::fs::File::open(&f.from).and_then(|from| std::io::copy(&mut from.take(*size), to)).map_err(failed)?;
        if written != *size {
            return Err(Error::new(Code::Io, format!("cannot hand over what was built: {path} was cut off")));
        }
    }
    to.flush().map_err(failed)
}

/// Writes that nothing was built, and why.
pub fn hand_over_failure(to: &mut dyn Write, e: &Error) -> Result<()> {
    let failed = Failed { code: e.code.as_str().into(), message: e.to_string(), hint: e.hinted().map(String::from) };
    let head = Head { rack: RACK.into(), failed: Some(failed), name: String::new(), version: String::new(), toolchain: String::new(), proved: false, not_proved: vec![], foreign: vec![], results: None, record: None, files: vec![] };
    write(to, &head)?;
    to.flush().map_err(|e| Error::wrap(Code::Io, e, "cannot hand over what was built"))
}

/// Reads so many bytes, or says that they are not there. It takes no more memory than there is to read, whatever the number.
fn read_all(from: &mut dyn Read, size: u64) -> std::io::Result<Vec<u8>> {
    let mut data = vec![];
    from.take(size).read_to_end(&mut data)?;
    if data.len() as u64 == size { Ok(data) } else { Err(std::io::ErrorKind::UnexpectedEof.into()) }
}

/// Why nothing was taken over.
#[derive(Debug)]
pub enum NotTakenOver {
    /// The build failed, or what it wrote is cut off or does not fit.
    Sent(Error),
    /// It could not be put on the disk here.
    Here(Error),
}

/// Reads what was handed over: what the install gave, or why it failed. The files go to the disk as they come, beside the program's other versions,
/// where no command leads to them yet. Whatever does not fit is refused, and nothing stays of it.
pub fn take_over(e: &Env, from: &mut dyn Read) -> std::result::Result<InstallResult, NotTakenOver> {
    use NotTakenOver::{Here, Sent};
    let unfit = |why: String| Sent(Error::new(Code::Integrity, format!("what was built cannot be taken over: {why}")));
    let cut = |e: std::io::Error| Sent(Error::wrap(Code::Integrity, e, "what was built cannot be taken over"));
    let mut size = [0; 8];
    from.read_exact(&mut size).map_err(cut)?;
    let data = read_all(from, u64::from_le_bytes(size)).map_err(cut)?;
    let head: Head = serde_json::from_slice(&data).map_err(|e| unfit(e.to_string()))?;
    if head.rack != RACK {
        return Err(unfit(format!("rack {} built it, and this is rack {RACK}", head.rack)));
    }
    if let Some(f) = head.failed {
        let code = Code::ALL.into_iter().find(|c| c.as_str() == f.code).ok_or_else(|| unfit(format!("{:?} is no code of a failure", f.code)))?;
        let e = Error::new(code, f.message);
        return Err(Sent(match f.hint {
            Some(hint) => e.hint(hint),
            None => e,
        }));
    }
    let (name, version) = (&head.name, &head.version);
    if !rack_schema::names::is_name(name) || rack_schema::names::standard_command(name) || Version::parse(version).is_err() {
        return Err(unfit(format!("{name:?} {version:?} is no program that can be installed")));
    }
    let parcel = match head.record {
        None => None,
        Some(record) => {
            if (&record.name, &record.version, record.schema) != (name, version, 1) {
                return Err(unfit("its record is of another program".into()));
            }
            let mut paths = BTreeSet::new();
            if let Some(f) = head.files.iter().find(|f| !stays_inside(&f.path) || !paths.insert(&f.path)) {
                return Err(unfit(format!("{:?} is no path in its folder, or is there twice", f.path)));
            }
            let commands = record.commands();
            let fits = |c: &String| rack_schema::names::is_program(c) && !rack_schema::names::standard_command(c) && head.files.iter().any(|f| f.path == *c && f.executable);
            if !commands.iter().all(fits) {
                return Err(unfit("a command of it is not there, or is none".into()));
            }
            let programs = system(e);
            let stop = || e.cancel.is_cancelled();
            let held = programs.hold(name, wait(e, &stop)).map_err(Here)?;
            let mut files = programs.stage(name).map_err(Here)?;
            for f in &head.files {
                if files.add(&f.path, &mut (&mut *from).take(f.size), f.executable).map_err(Here)? != f.size {
                    return Err(cut(std::io::ErrorKind::UnexpectedEof.into()));
                }
            }
            Some(Parcel { record: Record { files: BTreeMap::new(), executables: vec![], ..record }, files, held })
        }
    };
    if from.read(&mut [0]).map_err(cut)? != 0 {
        return Err(unfit("more follows it".into()));
    }
    Ok(InstallResult {
        name: head.name,
        version: head.version,
        toolchain: head.toolchain,
        command: Default::default(),
        other_commands: vec![],
        installed: false,
        replaced: None,
        proved: head.proved,
        not_proved: head.not_proved.into_iter().map(|c| NotProved { name: c.name, version: c.version, platforms: c.platforms, tests_alone: false, checked_with: c.checked_with }).collect(),
        foreign: head.foreign,
        results: head.results.map(|(proved, taken, imported, published)| Counts { proved, taken, imported, published }),
        parcel,
    })
}

/// The leave that whoever installs a program for the whole computer gives it to make user namespaces.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LeaveGiven {
    /// None was asked for. `lost` says that the version before had it.
    No { lost: bool },
    /// This Linux keeps user namespaces from no program by its place, so that no profile is needed.
    NotNeeded,
    By(Profile),
}

/// Puts what was built for the whole computer in place, as root. With `namespaces`, it is given the profile by which it may make user namespaces,
/// where this Linux asks for one, before its command leads to it.
pub fn install_for_all(e: &Env, mut r: InstallResult, namespaces: bool) -> Result<(InstallResult, LeaveGiven)> {
    let (programs, apparmor) = (&system(e), &AppArmor::new(&e.manager.host.root));
    let stop = || e.cancel.is_cancelled();
    // What was taken over is staged here already, and held since.
    let staged_here = r.parcel.as_ref().is_some_and(|p| programs.has_staged(&r.name, &p.files));
    let _held = if staged_here { None } else { Some(programs.hold(&r.name, wait(e, &stop))?) };
    let before = programs.look(&r.name)?;
    let is_there = r.parcel.is_none();
    let commands = match (&r.parcel, before.installed.as_ref().and_then(|i| i.record.as_ref())) {
        (Some(parcel), _) => parcel.record.commands(),
        (None, Some(there)) => there.commands(),
        (None, None) => return Err(Error::new(Code::InvalidArgument, format!("{} was there, and was removed since: install it again", r.name))),
    };
    (r.command, r.other_commands) = (programs.command(&commands[0]), commands[1..].to_vec());
    commands.iter().try_for_each(|command| programs.refuse_other(&r.name, command))?;
    let step = e.progress.begin("install");
    // The folder is made first, so that whether it is closed can be told; the store refuses one that is not.
    let closed = programs.is_closed()?;
    let gets = profiled(Leave { asked: namespaces, restricts: apparmor.restricts(), closed });
    let profile = gets.then(|| apparmor.profile(&r.name, &programs.attachment(&r.name, &commands)));
    let give = || profile.as_ref().map_or(Ok(()), |p| apparmor.give(p));
    // What is there already may still be given its leave, or lose it.
    let _held_too = match r.parcel.take() {
        Some(Parcel { record, files, held }) => {
            place(e, programs, record, files, give)?;
            Some(held)
        }
        None => {
            give()?;
            None
        }
    };
    let lost = tidy(e, programs, apparmor, &r.name, gets);
    if is_there {
        step.done("it is there");
        return Ok((r, leave(namespaces, profile, lost)));
    }
    r.replaced = before.installed.and_then(|i| i.record).map(|was| was.version).filter(|v| *v != r.version);
    r.installed = true;
    step.done(r.command.display().to_string());
    Ok((r, leave(namespaces, profile, lost)))
}

fn leave(namespaces: bool, profile: Option<Profile>, lost: bool) -> LeaveGiven {
    match profile {
        Some(p) => LeaveGiven::By(p),
        None if namespaces => LeaveGiven::NotNeeded,
        None => LeaveGiven::No { lost },
    }
}

fn wait<'a>(e: &'a Env, stop: &'a dyn Fn() -> bool) -> Wait<'a> {
    Wait { limit: e.lock_wait, progress: &e.progress, stop }
}

/// Takes the profiles away of programs that are gone, and of `name` where it is to have none, and says whether that had one.
fn tidy(e: &Env, programs: &Programs, apparmor: &AppArmor, name: &str, needs: bool) -> bool {
    let gone = |n: &str| if n == name && !needs { true } else { !programs.is_there(n) };
    match apparmor.take_away(gone) {
        Ok(taken) => taken.iter().any(|n| n == name),
        Err(why) => {
            e.progress.warning(format!("the profile of a program that is gone stays: {why}"));
            false
        }
    }
}

/// Uninstalls a program of the whole computer, as root.
pub fn uninstall_for_all(e: &Env, name: &str) -> Result<UninstallResult> {
    let (programs, apparmor) = (&system(e), &AppArmor::new(&e.manager.host.root));
    let stop = || e.cancel.is_cancelled();
    let held = programs.hold(name, wait(e, &stop))?;
    let r = crate::program::uninstall_from(e, programs, name)?;
    // While it still runs, it may need its leave: the profile goes with its files.
    tidy(e, programs, apparmor, name, programs.is_there(name));
    drop(held);
    Ok(r)
}
