//! rack doc (section 8.2): the reference pages of a project, its workspace's members and its locked cans, drawn from
//! their sources alone; and the pages of every can of a registry, for its site.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};

pub(crate) use rack_doc::INDEX;
pub use rack_doc::Part;
use rack_doc::{Local, Page, Place, Shelf, Subject, Unshown, local_pages};
use rack_failure::{Code, Error, Failure, Result};
use rack_project::{Label, MANIFEST_FILE, Member, SOURCE_FOLDERS, label, member_path};
use rack_publish::Derived;
use rack_schema::{CanRecord, Manifest, Payload, ProofReport, ReadFrom};

use crate::archive::{temp_dir, temp_path};
use crate::consumer::{Env, count_of, record_of};
use crate::frozen::{Prepared, prepare_sources};
use crate::pick::Pick;

/// Where a project's pages are, from its top.
pub(crate) const DOC: &str = "doc";
/// Beside pages that went to a folder of the user's: each file that rack wrote there, with its digest.
const PAGES: &str = "rack-pages.sha256";

/// The stylesheet beside a registry's pages.
const REFERENCE_STYLE: &str = "reference.css";

/// The files of a crate that its pages show, besides those in its source folders and its files of terms.
const TOP_FILES: [&str; 4] = [MANIFEST_FILE, rack_project::MODULE_FILE, rack_project::BUILD_FILE, "README.md"];

fn io_err(what: impl Into<String>) -> impl FnOnce(std::io::Error) -> Error {
    let what = what.into();
    move |e| Error::wrap(Code::Io, e, what)
}

fn no_text(named: String) -> Error {
    Error::new(Code::Io, format!("{named} is not UTF-8 text")).with("file", named)
}

/// Reads those of a crate's files that are at the paths `from`, each by its path from the crate's folder, whose own path `shown` leads to it in an error.
/// What is not there is passed over.
fn files<'a>(dir: &Path, shown: &str, from: impl IntoIterator<Item = &'a str>) -> Result<BTreeMap<String, Vec<u8>>> {
    fn walk(at: &Path, path: &str, shown: &str, out: &mut BTreeMap<String, Vec<u8>>) -> Result<()> {
        let named = if path.is_empty() { shown.to_string() } else { member_path(shown, path) };
        let meta = match fs::symlink_metadata(at) {
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(()),
            meta => meta.map_err(io_err(format!("cannot read {named}")))?,
        };
        if meta.is_dir() {
            for e in fs::read_dir(at).map_err(io_err(format!("cannot read {named}")))? {
                let e = e.map_err(io_err(format!("cannot read {named}")))?;
                let name = e.file_name().into_string().map_err(|name| Error::new(Code::Io, format!("{named} holds a file whose name is not UTF-8: {}", name.to_string_lossy())))?;
                walk(&e.path(), &if path.is_empty() { name } else { format!("{path}/{name}") }, shown, out)?;
            }
            return Ok(());
        }
        if !meta.is_file() {
            return Err(Error::new(Code::Io, format!("{named} is not a regular file or folder: a project's sources are its own files")).with("file", named));
        }
        out.insert(path.to_string(), fs::read(at).map_err(io_err(format!("cannot read {named}")))?);
        Ok(())
    }
    let mut out = BTreeMap::new();
    for path in from {
        walk(&dir.join(path), path, shown, &mut out)?;
    }
    Ok(out)
}

/// A file as text, or how many bytes it has where it is none.
fn text_or_size(data: Vec<u8>) -> std::result::Result<String, usize> {
    let size = data.len();
    String::from_utf8(data).ok().filter(|text| !text.contains('\0')).ok_or(size)
}

/// Reads the files that every crate's pages show, as [`files`] does: each of them has to be text.
fn texts(dir: &Path, shown: &str) -> Result<BTreeMap<String, String>> {
    let text = |(path, data): (String, Vec<u8>)| match String::from_utf8(data) {
        Ok(text) => Ok((path, text)),
        Err(_) => Err(no_text(member_path(shown, &path))),
    };
    files(dir, shown, TOP_FILES.into_iter().chain(SOURCE_FOLDERS))?.into_iter().map(text).collect()
}

/// The same of a crate of the workspace at `top`: a program of `src/bin` has the README.md of its package.
pub(crate) fn member_texts(top: &Path, m: &Member) -> Result<BTreeMap<String, String>> {
    let mut out = texts(&top.join(&m.folder), &m.folder)?;
    if *m.sources() == *Member::new(m.folder.clone(), m.manifest.clone(), vec![]).sources() {
        return Ok(out);
    }
    // Each file by its place in the crate, and none of another program's.
    let mut own = BTreeMap::new();
    for source in m.sources() {
        let from = if m.folder == "." { source.from.clone() } else { source.from.strip_prefix(&format!("{}/", m.folder)).expect("a member's sources lie in its folder").to_string() };
        for (path, text) in &out {
            let Some(rest) = path.strip_prefix(&from).filter(|rest| rest.is_empty() || rest.starts_with('/')) else { continue };
            if !source.without.iter().any(|name| rest.trim_start_matches('/').split('/').next() == Some(name)) {
                own.insert(format!("{}{rest}", source.to), text.clone());
            }
        }
    }
    out.retain(|path, _| !SOURCE_FOLDERS.iter().any(|folder| path.starts_with(&format!("{folder}/"))));
    out.extend(own);
    Ok(out)
}

/// What `read` has of a published can, from its archive, unpacked in a folder of its own in `scratch`.
fn of_can<T>(archive: impl std::io::Read, name: &str, version: &str, scratch: &Path, read: impl FnOnce(&Path) -> Result<T>) -> Result<T> {
    let key = rack_registry::key(name, version);
    let dest = temp_path(scratch, "doc-can-")?;
    let read = rack_transport::extract_unsynced(archive, &dest, rack_transport::CAN_LIMITS, &format!("{name}-{version}")).and_then(|_| read(&dest));
    let removed = rack_project::remove_tree(&dest).map_err(io_err("cannot remove an unpacked can"));
    let read = read.map_err(|e| Error::wrap(e.code, e, format!("can {key} cannot be read")).with("can", key))?;
    removed?;
    Ok(read)
}

/// A published can with every file of its archive, whatever it holds.
fn can_subject(r: &CanRecord, archive: impl std::io::Read, scratch: &Path, dependencies: BTreeMap<String, String>) -> Result<Subject> {
    of_can(archive, &r.name, &r.version, scratch, |dir| {
        let (mut texts, mut others) = (BTreeMap::new(), BTreeMap::new());
        for (path, data) in files(dir, ".", [""])? {
            match text_or_size(data) {
                Ok(text) => _ = texts.insert(path, text),
                Err(_) if rack_publish::is_read_as_text(&path) => return Err(no_text(path)),
                Err(size) => _ = others.insert(path, size),
            }
        }
        let manifest = texts.get(MANIFEST_FILE).ok_or_else(|| Error::new(Code::Integrity, format!("it has no {MANIFEST_FILE}")))?;
        let program = Manifest::parse(manifest.as_bytes()).map_err(|e| Error::wrap(Code::Integrity, e, format!("its {MANIFEST_FILE} is invalid")))?.kind == "bin";
        Ok(Subject {
            name: r.name.clone(),
            version: r.version.clone(),
            files: texts,
            others,
            program,
            private: false,
            dependencies,
            published: Some((r.source_repo.clone(), r.source_commit.clone(), r.source_path.clone())),
        })
    })
}

/// A crate whose source rack cannot read: the project's own is the user's to mend.
pub(crate) fn unread(u: &Unshown, own: Option<&Member>) -> Error {
    let at = &u.unread.place;
    match own {
        Some(member) => {
            let file = member.authors_path(&at.file);
            let mut e = Error::new(Code::BuildFailed, format!("cannot read the items of {}", u.name)).hint("`rack check` says what the compiler finds there");
            e.failures.push(Failure::Compiler { place: Some(rack_failure::Place { file, line: at.line as u32, column: None }), message: u.unread.why.clone(), goals: vec![], text: String::new(), advice: String::new(), more_goals: 0, note: String::new() });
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
    pub part: Part,
    /// Its reference page.
    pub path: PathBuf,
}

/// rack doc's result.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DocResult {
    /// The page to start from.
    pub index: PathBuf,
    /// The project's own crates, then its cans, those of its tests among them, each by name.
    pub crates: Vec<Documented>,
}

/// Writes the reference of the members picked, those they use and their locked cans to the folder doc in the project's home, in place of what was
/// there, or to `out`, a folder that is new or empty, or has the pages of an earlier run. It reads the sources that a build reads, checked as for one, and proves nothing.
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

    let at_hand: Vec<_> = pr.w.closure_without_tests(&pr.picked).into_iter().map(|m| &m.manifest).collect();
    let mut wanted: Vec<String> = pr.picked.clone();
    let mut seen: BTreeSet<String> = wanted.iter().cloned().collect();
    let (mut own, mut cans) = (Vec::new(), Vec::new());
    while let Some(name) = wanted.pop() {
        let uses = if let Some(member) = pr.w.by_name(&name) {
            let m = &member.manifest;
            let uses = m.asks(ReadFrom::Folder);
            // Its licences and notices are those of its can, by whatever names, also from the root of its repository.
            let (mut files, mut others) = (member_texts(&pr.p.dir, member)?, BTreeMap::new());
            for f in rack_publish::terms_of(&pr.p.dir.join(&member.folder))?.files {
                match text_or_size(f.data) {
                    Ok(text) => _ = files.insert(f.path, text),
                    Err(size) => _ = others.insert(f.path, size),
                }
            }
            own.push(Local {
                subject: Subject { name: name.clone(), version: m.version.clone(), files, others, program: m.kind == "bin", private, dependencies: locked(&uses), published: None },
                description: m.description.clone().unwrap_or_default(),
                part: Part::Own,
            });
            uses.into_keys().collect::<Vec<_>>()
        } else {
            let r = versions.get(name.as_str()).and_then(|v| record_of(snapshot, &name, v)).ok_or_else(|| Error::new(Code::Internal, format!("rack.lock has no can {name}, which the project uses")))?;
            e.progress.working_on(format!("{} {}", r.name, r.version));
            let archive = fs::File::open(held.dir.join("sha256").join(&r.archive.sha256)).map_err(io_err(format!("cannot open the archive of {}", r.name)))?;
            cans.push(Local { subject: can_subject(r, archive, &pr.p.state(""), locked(&r.dependencies))?, description: r.description.clone(), part: if label(&pr.l.cans, &at_hand, &name) == Label::Test { Part::TestCan } else { Part::Can } });
            r.dependencies.keys().cloned().collect()
        };
        wanted.extend(uses.into_iter().filter(|d| seen.insert(d.clone())));
    }
    own.sort_by(|a, b| a.subject.name.cmp(&b.subject.name));
    cans.sort_by(|a, b| a.subject.name.cmp(&b.subject.name));
    own.extend(cans);
    let to = out.map_or_else(|| pr.p.state(DOC), Path::to_path_buf);
    let crates: Vec<Documented> = own.iter().map(|l| Documented { name: l.subject.name.clone(), version: l.subject.version.clone(), part: l.part, path: to.join(Page::Reference.file(&l.subject.name, &l.subject.version, Place::Files)) }).collect();
    let pages = local_pages(own).map_err(|u| unread(&u, pr.w.by_name(&u.name)))?;

    if out.is_some() {
        clear_pages(&to)?;
        // The list first: pages that are cut off half way are still known as rack's.
        let list: String = pages.iter().map(|(file, text)| format!("{}  {file}\n", rack_project::sha256(text.as_bytes()))).collect();
        put(&to.join(PAGES), &list)?;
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

/// Makes room in a folder of the user's for new pages: it is not there, or empty, or holds pages of an earlier run and nothing
/// else, which are removed. Every file is compared with the list that rack left there before any goes.
fn clear_pages(out: &Path) -> Result<()> {
    let refused = |what: String| Error::new(Code::InvalidArgument, format!("--out {} holds {what}: give a new folder, or remove this one first", out.display()));
    let mut files = vec![];
    let mut folders = vec![out.to_path_buf()];
    let mut next = 0;
    while let Some(dir) = folders.get(next).cloned() {
        next += 1;
        let cannot = || io_err(format!("cannot read --out {}", dir.display()));
        let entries = match fs::read_dir(&dir) {
            Err(e) if e.kind() == std::io::ErrorKind::NotFound && dir == out => return Ok(()),
            entries => entries.map_err(cannot())?,
        };
        for e in entries {
            let e = e.map_err(cannot())?;
            let (path, kind) = (e.path(), e.file_type().map_err(cannot())?);
            let name = path.strip_prefix(out).expect("it lies there").to_string_lossy().into_owned();
            if kind.is_dir() {
                folders.push(path);
            } else if kind.is_file() {
                files.push((name, path));
            } else {
                return Err(refused(format!("{name}, which rack doc did not write")));
            }
        }
    }
    files.sort();
    let list = fs::read_to_string(out.join(PAGES)).unwrap_or_default();
    let ours: BTreeMap<&str, &str> = list.lines().filter_map(|l| l.split_once("  ").map(|(digest, file)| (file, digest))).collect();
    for (name, path) in files.iter().filter(|(name, _)| name != PAGES) {
        match ours.get(name.as_str()) {
            None => return Err(refused(format!("{name}, which rack doc did not write"))),
            Some(digest) if rack_project::sha256(&fs::read(path).map_err(io_err(format!("cannot read {}", path.display())))?) != **digest => return Err(refused(format!("{name}, which is not as rack doc wrote it"))),
            Some(_) => {}
        }
    }
    // The list goes last: what is cut off here is still known as rack's.
    for (_, path) in files.iter().filter(|(name, _)| name != PAGES).chain(files.iter().filter(|(name, _)| name == PAGES)) {
        fs::remove_file(path).map_err(io_err(format!("cannot remove {}", path.display())))?;
    }
    folders[1..].iter().rev().try_for_each(|dir| fs::remove_dir(dir).map_err(io_err(format!("cannot remove {}", dir.display()))))
}

fn put(file: &Path, text: &str) -> Result<()> {
    let cannot = format!("cannot write {}", file.display());
    fs::create_dir_all(file.parent().expect("a page is in a folder")).and_then(|()| fs::write(file, text)).map_err(io_err(cannot))
}

/// Draws the reference and source of every release in a catalog's payload to `out`, a new folder, for the registry's
/// site: NAME/VERSION/docs.html, source.html and source/FILE.html hold the inside of each page, and reference.css the stylesheet they are
/// drawn for. Every file of an archive has its page; that of a program's reference says that it has none. `archives` holds each release's archive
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
        subjects.push(can_subject(r, &data[..], scratch, r.dependencies.clone())?);
    }
    let shelf = Shelf::new(Place::Site, subjects).map_err(|u| unread(&u, None))?;
    rack_publish::prepare_out(out)?;
    for (s, page) in shelf.pages() {
        put(&out.join(page.file(&s.name, &s.version, Place::Site)), shelf.draw(&s.name, &s.version, page).as_str())?;
    }
    put(&out.join(REFERENCE_STYLE), rack_doc::STYLE)?;
    Ok(payload.cans.len())
}

/// Derives what is proved of a release, from its archive and its proof report, which says what release it is. The archive may be anybody's: it is held to the
/// report's digest, unpacked within a can's limits, and only read.
pub fn registry_proved(archive: &[u8], report: &ProofReport, scratch: &Path) -> Result<Derived> {
    let digest = rack_project::sha256(archive);
    if digest != report.archive_sha256 {
        let key = rack_registry::key(&report.name, &report.version);
        return Err(Error::new(Code::Integrity, format!("the proof report is of {key}, whose archive has the SHA-256 {}, and this one has {digest}", report.archive_sha256)).with("can", key));
    }
    rack_publish::derive(&of_can(archive, &report.name, &report.version, scratch, |dir| texts(dir, "."))?, report)
}
