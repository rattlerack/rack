//! A program that is installed for the whole computer changes hands once (section 8.2): the person whom root has build it writes what was
//! built, and root puts it in place. Nothing of it is run by root, and what is written is held to what an installed program may be. That the
//! bytes are what the source gives, root takes from the person who had the right to be root.

use std::collections::BTreeMap;
use std::io::{Read, Write};

use rack_failure::{Code, Error, Result};
use rack_programs::{AppArmor, At, File, Leave, Profile, Programs, Record, profiled};
use rack_project::Wait;
use rack_release::Version;
use serde::{Deserialize, Serialize};

use crate::consumer::Env;
use crate::laid::{MAX_BYTES, MAX_FILES};
use crate::program::{InstallResult, UninstallResult, place, system};
use crate::proofs::Counts;
use crate::without::NotProved;

/// The most that is read of what stands before the files.
const MAX_HEAD: u64 = 16 << 20;

/// What was built, for root to put in place.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Parcel {
    pub(crate) record: Record,
    pub(crate) files: BTreeMap<String, File>,
    /// The program needs to make user namespaces.
    pub(crate) namespaces: bool,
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
    notice: Option<String>,
    results: Option<(usize, usize, usize, usize)>,
    /// None where what was asked for is there already.
    record: Option<Record>,
    files: Vec<Entry>,
    namespaces: bool,
}

const RACK: &str = env!("CARGO_PKG_VERSION");

fn write(to: &mut impl Write, head: &Head, files: &BTreeMap<String, File>) -> Result<()> {
    let failed = |e| Error::wrap(Code::Io, e, "cannot hand over what was built");
    let data = serde_json::to_vec(head).map_err(|e| Error::wrap(Code::Internal, e, "cannot hand over what was built"))?;
    to.write_all(&(data.len() as u64).to_le_bytes()).and_then(|()| to.write_all(&data)).map_err(failed)?;
    files.values().try_for_each(|f| to.write_all(&f.data)).and_then(|()| to.flush()).map_err(failed)
}

/// Writes what an install with [`crate::InstallOptions::hand_over`] gave.
pub fn hand_over(to: &mut impl Write, r: &InstallResult) -> Result<()> {
    let none = BTreeMap::new();
    let files = r.parcel.as_ref().map_or(&none, |p| &p.files);
    let head = Head {
        rack: RACK.into(),
        failed: None,
        name: r.name.clone(),
        version: r.version.clone(),
        toolchain: r.toolchain.clone(),
        proved: r.proved,
        not_proved: r.not_proved.iter().map(|c| Left { name: c.name.clone(), version: c.version.clone(), platforms: c.platforms.clone() }).collect(),
        foreign: r.foreign.clone(),
        notice: r.notice.clone(),
        results: r.results.map(|c| (c.proved, c.taken, c.imported, c.published)),
        record: r.parcel.as_ref().map(|p| p.record.clone()),
        files: files.iter().map(|(path, f)| Entry { path: path.clone(), size: f.data.len() as u64, executable: f.executable }).collect(),
        namespaces: r.parcel.as_ref().is_some_and(|p| p.namespaces),
    };
    write(to, &head, files)
}

/// Writes that nothing was built, and why.
pub fn hand_over_failure(to: &mut impl Write, e: &Error) -> Result<()> {
    let failed = Failed { code: e.code.as_str().into(), message: e.to_string(), hint: e.hinted().map(String::from) };
    let head = Head { rack: RACK.into(), failed: Some(failed), name: String::new(), version: String::new(), toolchain: String::new(), proved: false, not_proved: vec![], foreign: vec![], notice: None, results: None, record: None, files: vec![], namespaces: false };
    write(to, &head, &BTreeMap::new())
}

/// Reads what was handed over: what the install gave, or why it failed. Whatever does not fit is refused, and nothing is taken of it.
pub fn take_over(from: &mut impl Read) -> Result<InstallResult> {
    let unfit = |why: String| Error::new(Code::Integrity, format!("what was built cannot be taken over: {why}"));
    let cut = |e: std::io::Error| Error::wrap(Code::Integrity, e, "what was built cannot be taken over");
    let mut size = [0; 8];
    from.read_exact(&mut size).map_err(cut)?;
    let size = u64::from_le_bytes(size);
    if size > MAX_HEAD {
        return Err(unfit("it is no program".into()));
    }
    let mut data = vec![0; size as usize];
    from.read_exact(&mut data).map_err(cut)?;
    let head: Head = serde_json::from_slice(&data).map_err(|e| unfit(e.to_string()))?;
    if head.rack != RACK {
        return Err(unfit(format!("rack {} built it, and this is rack {RACK}", head.rack)));
    }
    if let Some(f) = head.failed {
        let code = Code::ALL.into_iter().find(|c| c.as_str() == f.code).ok_or_else(|| unfit(format!("{:?} is no code of a failure", f.code)))?;
        let e = Error::new(code, f.message);
        return Err(match f.hint {
            Some(hint) => e.hint(hint),
            None => e,
        });
    }
    let (name, version) = (&head.name, &head.version);
    if !rack_schema::names::is_name(name) || rack_schema::names::standard_command(name) || Version::parse(version).is_err() {
        return Err(unfit(format!("{name:?} {version:?} is no program that can be installed")));
    }
    let parcel = match head.record {
        None => None,
        Some(record) => {
            if (&record.name, &record.version, record.schema) != (name, version, 1) || head.files.len() > MAX_FILES || head.files.iter().map(|f| f.size).fold(0, u64::saturating_add) > MAX_BYTES {
                return Err(unfit("its record is of another program, or it has too many files".into()));
            }
            let mut files = BTreeMap::new();
            for f in head.files {
                if !rack_schema::is_plain_path(&f.path) || files.contains_key(&f.path) {
                    return Err(unfit(format!("{:?} is no path in its folder, or is there twice", f.path)));
                }
                let mut data = vec![0; f.size as usize];
                from.read_exact(&mut data).map_err(cut)?;
                files.insert(f.path, File { data, executable: f.executable });
            }
            if !files.get(name).is_some_and(|f| f.executable) {
                return Err(unfit("it has no command".into()));
            }
            Some(Parcel { record: Record { files: BTreeMap::new(), executables: vec![], ..record }, files, namespaces: head.namespaces })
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
        installed: false,
        replaced: None,
        proved: head.proved,
        not_proved: head.not_proved.into_iter().map(|c| NotProved { name: c.name, version: c.version, platforms: c.platforms, tests_alone: false }).collect(),
        foreign: head.foreign,
        notice: head.notice,
        results: head.results.map(|(proved, taken, imported, published)| Counts { proved, taken, imported, published }),
        parcel,
    })
}

/// Puts what was built for the whole computer in place, as root, and gives it the profile that it needs before its command leads to it. It
/// returns the path of that profile too.
pub fn install_for_all(e: &Env, mut r: InstallResult) -> Result<(InstallResult, Option<Profile>)> {
    let (programs, apparmor) = (&system(e), &AppArmor::new(&e.manager.host.root));
    r.command = programs.command(&r.name);
    let stop = || e.cancel.is_cancelled();
    let _held = programs.hold(&r.name, wait(e, &stop))?;
    let before = programs.look(&r.name)?;
    if before.at == At::Other {
        return Err(rack_programs::in_the_way(&r.command));
    }
    let Some(parcel) = r.parcel.take() else { return Ok((r, None)) };
    let step = e.progress.begin("install");
    // The folder is made first, so that whether it is closed can be told; the store refuses one that is not.
    let closed = programs.is_closed()?;
    let gets = profiled(Leave { needs: parcel.namespaces, restricts: apparmor.restricts(), closed });
    let profile = gets.then(|| apparmor.profile(&r.name, &programs.attachment(&r.name)));
    place(e, programs, parcel.record, &parcel.files, || profile.as_ref().map_or(Ok(()), |p| apparmor.give(p)))?;
    tidy(e, programs, apparmor, &r.name, gets);
    r.replaced = before.installed.and_then(|i| i.record).map(|was| was.version).filter(|v| *v != r.version);
    r.installed = true;
    step.done(r.command.display().to_string());
    Ok((r, profile))
}

fn wait<'a>(e: &'a Env, stop: &'a dyn Fn() -> bool) -> Wait<'a> {
    Wait { limit: e.lock_wait, progress: &e.progress, stop }
}

/// Takes the profiles away of programs that are gone, and of `name` where it needs none any more.
fn tidy(e: &Env, programs: &Programs, apparmor: &AppArmor, name: &str, needs: bool) {
    let gone = |n: &str| if n == name && !needs { true } else { !programs.is_there(n) };
    if let Err(why) = apparmor.take_away(gone) {
        e.progress.warning(format!("the profile of a program that is gone stays: {why}"));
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
