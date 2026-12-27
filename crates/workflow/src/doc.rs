//! rack doc (section 8.2): the reference pages of a project, its workspace's members and its locked cans, drawn from
//! their sources alone; and the pages of every can of a registry, for its site.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};

pub(crate) use rack_doc::INDEX;
use rack_doc::{Local, Page, Place, Shelf, Subject, Unshown, local_pages};
use rack_failure::{Code, Error, Failure, Result};
use rack_project::{MANIFEST_FILE, SOURCE_FOLDERS, member_path};
use rack_schema::{CanRecord, Payload};

use crate::archive::{temp_dir, temp_path};
use crate::consumer::{Env, count_of, record_of};
use crate::frozen::{Prepared, prepare_sources};
use crate::pick::Pick;

/// Where a project's pages are, from its top.
pub(crate) const DOC: &str = "doc";

/// The stylesheet beside a registry's pages.
const REFERENCE_STYLE: &str = "reference.css";

/// The files of a crate that its pages show, besides those in its source folders.
const TOP_FILES: [&str; 6] = [MANIFEST_FILE, rack_project::MODULE_FILE, rack_project::BUILD_FILE, "LICENSE", "NOTICE", "README.md"];

fn io_err(what: impl Into<String>) -> impl FnOnce(std::io::Error) -> Error {
    let what = what.into();
    move |e| Error::wrap(Code::Io, e, what)
}

/// Reads a crate's files, each by its path from the crate's folder, whose own path `shown` leads to it in an error.
fn texts(dir: &Path, shown: &str) -> Result<BTreeMap<String, String>> {
    fn walk(at: &Path, path: &str, shown: &str, out: &mut BTreeMap<String, String>) -> Result<()> {
        let named = member_path(shown, path);
        let meta = match fs::symlink_metadata(at) {
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(()),
            meta => meta.map_err(io_err(format!("cannot read {named}")))?,
        };
        if meta.is_dir() {
            for e in fs::read_dir(at).map_err(io_err(format!("cannot read {named}")))? {
                let e = e.map_err(io_err(format!("cannot read {named}")))?;
                let name = e.file_name().into_string().map_err(|name| Error::new(Code::Io, format!("{named} holds a file whose name is not UTF-8: {}", name.to_string_lossy())))?;
                walk(&e.path(), &format!("{path}/{name}"), shown, out)?;
            }
            return Ok(());
        }
        if !meta.is_file() {
            return Err(Error::new(Code::Io, format!("{named} is not a regular file or folder: a project's sources are its own files")).with("file", named));
        }
        let data = fs::read(at).map_err(io_err(format!("cannot read {named}")))?;
        let text = String::from_utf8(data).map_err(|_| Error::new(Code::Io, format!("{named} is not UTF-8 text")).with("file", named))?;
        out.insert(path.to_string(), text);
        Ok(())
    }
    let mut out = BTreeMap::new();
    for path in TOP_FILES.iter().chain(&SOURCE_FOLDERS) {
        walk(&dir.join(path), path, shown, &mut out)?;
    }
    Ok(out)
}

/// A published can's files, from its archive, unpacked in a folder of its own in `scratch`.
fn can_texts(archive: impl std::io::Read, r: &CanRecord, scratch: &Path) -> Result<BTreeMap<String, String>> {
    let key = rack_registry::key(&r.name, &r.version);
    let dest = temp_path(scratch, "doc-can-")?;
    let read = rack_transport::extract_unsynced(archive, &dest, rack_transport::CAN_LIMITS, &format!("{}-{}", r.name, r.version)).and_then(|_| texts(&dest, "."));
    let removed = rack_project::remove_tree(&dest).map_err(io_err("cannot remove an unpacked can"));
    let texts = read.map_err(|e| Error::wrap(e.code, e, format!("can {key} cannot be read")).with("can", key))?;
    removed?;
    Ok(texts)
}

fn can_subject(r: &CanRecord, files: BTreeMap<String, String>, dependencies: BTreeMap<String, String>) -> Subject {
    Subject {
        name: r.name.clone(),
        version: r.version.clone(),
        files,
        program: false,
        private: false,
        dependencies,
        published: Some((r.source_repo.clone(), r.source_commit.clone(), r.source_path.clone())),
    }
}

/// A crate whose source rack cannot read: the project's own is the user's to mend.
fn unread(u: &Unshown, own: Option<&str>) -> Error {
    let at = &u.unread.place;
    match own {
        Some(folder) => {
            let file = member_path(folder, &at.file);
            let mut e = Error::new(Code::BuildFailed, format!("cannot read the items of {}", u.name)).hint("`rack check` says what the compiler finds there");
            e.failures.push(Failure::Compiler { place: Some(rack_failure::Place { file, line: at.line as u32, column: None }), message: u.unread.why.clone(), goals: vec![], text: String::new(), advice: String::new(), more_goals: 0 });
            e
        }
        None => {
            let key = rack_registry::key(&u.name, &u.version);
            Error::new(Code::Integrity, format!("can {key} cannot be read: {}:{}: {}", at.file, at.line, u.unread.why)).with("can", key)
        }
    }
}

/// A crate that has pages.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Documented {
    pub name: String,
    pub version: String,
    /// The project's own or a member, and not a can.
    pub own: bool,
    /// Its reference page.
    pub path: PathBuf,
}

/// rack doc's result.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DocResult {
    /// The page to start from.
    pub index: PathBuf,
    /// The project's own crates, then its cans, each by name.
    pub crates: Vec<Documented>,
}

/// Writes the reference of the members picked, those they use and their locked cans to the folder doc in the project's home, in place of what was
/// there, or to `out`, a new or empty folder. It reads the sources that a build reads, checked as for one, and proves nothing.
pub fn doc(e: &Env, dir: &Path, pick: &Pick, offline: bool, private: bool, out: Option<&Path>) -> Result<DocResult> {
    let pr = prepare_sources(e, dir, pick, offline)?;
    let result = write(e, &pr, private, out);
    pr.close()?;
    result
}

fn write(e: &Env, pr: &Prepared, private: bool, out: Option<&Path>) -> Result<DocResult> {
    let step = e.progress.begin("pages");
    let versions: BTreeMap<&str, &str> = pr.l.cans.iter().map(|c| (c.name.as_str(), c.version.as_str())).chain(pr.w.members.iter().map(|m| (m.manifest.name.as_str(), m.manifest.version.as_str()))).collect();
    // The version of each is the one that is locked, not the least that is asked for.
    let locked = |deps: &BTreeMap<String, String>| deps.keys().filter_map(|d| Some((d.clone(), versions.get(d.as_str())?.to_string()))).collect::<BTreeMap<_, _>>();
    let snapshot = pr.snapshot.as_ref().expect("prepared inputs have their catalog");
    let held = pr.held.as_ref().expect("prepared inputs hold their cans");

    let mut wanted: Vec<String> = pr.picked.clone();
    let mut seen: BTreeSet<String> = wanted.iter().cloned().collect();
    let (mut own, mut cans) = (Vec::new(), Vec::new());
    while let Some(name) = wanted.pop() {
        let uses = if let Some(member) = pr.w.by_name(&name) {
            let m = &member.manifest;
            own.push(Local {
                subject: Subject { name: name.clone(), version: m.version.clone(), files: texts(&pr.p.dir.join(&member.folder), &member.folder)?, program: m.kind == "bin", private, dependencies: locked(&m.dependencies), published: None },
                description: m.description.clone().unwrap_or_default(),
                own: true,
            });
            m.dependencies.keys().cloned().collect::<Vec<_>>()
        } else {
            let r = versions.get(name.as_str()).and_then(|v| record_of(snapshot, &name, v)).ok_or_else(|| Error::new(Code::Internal, format!("rack.lock has no can {name}, which the project uses")))?;
            e.progress.working_on(format!("{} {}", r.name, r.version));
            let archive = fs::File::open(held.dir.join("sha256").join(&r.archive.sha256)).map_err(io_err(format!("cannot open the archive of {}", r.name)))?;
            cans.push(Local { subject: can_subject(r, can_texts(archive, r, &pr.p.state(""))?, locked(&r.dependencies)), description: r.description.clone(), own: false });
            r.dependencies.keys().cloned().collect()
        };
        wanted.extend(uses.into_iter().filter(|d| seen.insert(d.clone())));
    }
    own.sort_by(|a, b| a.subject.name.cmp(&b.subject.name));
    cans.sort_by(|a, b| a.subject.name.cmp(&b.subject.name));
    own.extend(cans);
    let to = out.map_or_else(|| pr.p.state(DOC), Path::to_path_buf);
    let crates: Vec<Documented> = own.iter().map(|l| Documented { name: l.subject.name.clone(), version: l.subject.version.clone(), own: l.own, path: to.join(Page::Reference.file(&l.subject.name, &l.subject.version, Place::Files)) }).collect();
    let pages = local_pages(own).map_err(|u| unread(&u, pr.w.by_name(&u.name).map(|m| m.folder.as_str())))?;

    if out.is_some() {
        // A folder of the user's: nothing in it is replaced.
        rack_publish::prepare_out(&to)?;
        pages.iter().try_for_each(|(file, text)| put(&to.join(file), text))?;
    } else {
        let made = temp_dir(&pr.p.state(""), "doc-")?;
        pages.iter().try_for_each(|(file, text)| put(&made.join(file), text))?;
        rack_project::remove_tree(&to).map_err(io_err(format!("cannot replace {}", to.display())))?;
        fs::rename(&made, &to).map_err(io_err(format!("cannot write {}", to.display())))?;
    }
    step.done(format!("{} of {}", count_of(pages.keys().filter(|f| f.ends_with(".html")).count(), "page"), count_of(crates.len(), "crate")));
    Ok(DocResult { index: to.join(INDEX), crates })
}

fn put(file: &Path, text: &str) -> Result<()> {
    let cannot = format!("cannot write {}", file.display());
    fs::create_dir_all(file.parent().expect("a page is in a folder")).and_then(|()| fs::write(file, text)).map_err(io_err(cannot))
}

/// Draws the reference and source of every release in a catalog's payload to `out`, a new folder, for the registry's
/// site: NAME/VERSION/docs.html, source.html and source/FILE.html hold the inside of each page, and reference.css the stylesheet they are
/// drawn for. `archives` holds each release's archive
/// under its SHA-256. A release whose archive is missing, or cannot be read, is an error that names it, and then nothing is written. It returns how many releases it drew.
pub fn registry_reference(payload: &Payload, archives: &Path, out: &Path, scratch: &Path) -> Result<usize> {
    let mut subjects = Vec::new();
    for r in &payload.cans {
        let key = rack_registry::key(&r.name, &r.version);
        let at = archives.join(&r.archive.sha256);
        let data = fs::read(&at).map_err(|e| Error::wrap(Code::Io, e, format!("cannot read the archive of {key}, {}", at.display())).with("can", key.clone()))?;
        if rack_project::sha256(&data) != r.archive.sha256 {
            return Err(Error::new(Code::Integrity, format!("{} is not the archive of {key} that the catalog names", at.display())).with("can", key));
        }
        subjects.push(can_subject(r, can_texts(&data[..], r, scratch)?, r.dependencies.clone()));
    }
    let shelf = Shelf::new(Place::Site, subjects).map_err(|u| unread(&u, None))?;
    rack_publish::prepare_out(out)?;
    for (s, page) in shelf.pages() {
        put(&out.join(page.file(&s.name, &s.version, Place::Site)), shelf.draw(&s.name, &s.version, page).as_str())?;
    }
    put(&out.join(REFERENCE_STYLE), rack_doc::STYLE)?;
    Ok(payload.cans.len())
}
