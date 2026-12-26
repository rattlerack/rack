//! rack fmt (section 8.2): the toolchain's own formatters, run in the sandbox over copies of a project's
//! Rattle and proof files. rack compares what they give with the files, and writes it back.
//!
//! The formatter of proof files breaks lines by how operators bind, which it reads off the modules that a
//! file's `use` lines name. So the sandbox holds the proof files of the project, of the workspace's other
//! members and of the locked cans, laid out as the compiler names their modules, and a project file
//! that leads to the toolchain's logic. Nothing is checked there, and a layout says nothing of a proof.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Component, Path, PathBuf};
use std::sync::{Arc, Mutex};

use rack_bazel::{Confine, Spec, TOOLCHAIN_PATH, Tree};
use rack_failure::{Code, Error, Failure, Place, Result};
use rack_project::{Given, LayoutAction, LayoutFacts, Member, SOURCE_FOLDERS, Workspace, decide_layout, layout_passes, member_path};
use rack_toolchain::Inventory;

use crate::archive::{temp_dir, temp_path};
use crate::consumer::{Env, count_of};
use crate::modules::{self, Crate, EDITOR, Layout, PROJECT, given};
use crate::pick::Pick;

/// Where a toolchain has its formatter of Rattle files, which its toolchain.json does not name: a
/// toolchain without one lists no such file.
pub const RATTLE_FORMATTER: &str = "bin/rattle-format";
/// In the staged input: the list of the files to lay out, beside the Rattle files by their numbers.
const LIST: &str = "list";
/// What the formatters gave, by a file's number, beside the workspace: a folder in it is exported as links.
const OUT: &str = "/scratch/out";

/// Lays out each file of the list on its own, so that one that is refused holds back no other. A line is a file's
/// number, its kind and its path. A file's status is written last. Its arguments are the toolchain, its AnTT and the folder
/// for what the formatters give.
const RUN: &str = r#"out=$3; mkdir "$out" && while read -r n kind path; do
  status=0
  case $kind in
    rattle) cp "$path" "$out/$n" && chmod u+w "$out/$n" && "$1/bin/rattle-format" "$out/$n" 2> "$out/$n.said" || status=$? ;;
    proof) "$1/$2" fmt --stdout "$path" > "$out/$n" 2> "$out/$n.said" || status=$? ;;
  esac
  echo "$status" > "$out/$n.status"
done < list"#;

/// A crate's proof files, by path from the crate's folder.
pub type ProofFiles = BTreeMap<String, Vec<u8>>;

/// What a formatter made of a text.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Laid {
    /// The text laid out, which may be the text itself.
    Out(Vec<u8>),
    /// Why it cannot be laid out, and where, by line and column.
    Refused { why: String, line: Option<u32>, column: Option<u32> },
}

fn io_err(what: impl Into<String>) -> impl FnOnce(std::io::Error) -> Error {
    let what = what.into();
    move |e| Error::wrap(Code::Io, e, what)
}

/// Reads a file of the installed toolchain, which must be what its inventory says.
fn toolchain_file(root: &Path, inventory: &Inventory, id: &str, path: &str) -> Result<Vec<u8>> {
    let damaged = |why: &str| Error::new(Code::Integrity, format!("installed toolchain {id} is damaged: run `rack toolchain remove {id}` and install it again: {path}: {why}")).with("toolchain", id).with("file", path);
    let data = fs::read(root.join(path)).map_err(|e| damaged(&e.to_string()))?;
    if inventory.get(path) != Some(&rack_project::sha256(&data)) {
        return Err(damaged("it does not match files.sha256"));
    }
    Ok(data)
}

/// The modules of a crate that no file of its declares, by the path of the file that does: a folder of modules
/// needs one, and the compiler writes those that a crate has not, such as the one of lemmas/.
fn declared(files: &BTreeSet<String>) -> BTreeMap<String, String> {
    let mut children: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
    for file in files {
        let mut path = file.trim_end_matches(".antt").trim_end_matches("/Lib");
        while let Some((folder, name)) = path.rsplit_once('/') {
            // These are libraries of their own.
            if !(folder == "proofs" && ["Invariants", "Impls"].contains(&name)) {
                children.entry(folder.to_string()).or_default().insert(name.to_string());
            }
            path = folder;
        }
        if path == "lemmas" {
            children.entry("specs".into()).or_default().insert("Lemmas".into());
        }
    }
    let missing = children.into_iter().filter(|(folder, _)| !files.contains(&format!("{folder}/Lib.antt")) && !files.contains(&format!("{folder}.antt")));
    missing.map(|(folder, names)| (format!("{folder}/Lib.antt"), names.iter().map(|n| format!("pub mod {n}\n")).collect())).collect()
}

/// An installed toolchain's formatters, and what runs them.
pub struct Formatters<'a> {
    pub confine: &'a dyn Confine,
    pub cancel: &'a rack_transport::Cancel,
    pub limits: rack_bazel::Limits,
    pub toolchain_dir: &'a Path,
    pub toolchain: &'a rack_schema::ToolchainManifest,
    pub inventory: &'a Inventory,
}

impl Formatters<'_> {
    /// Lays out texts, each given as its crate, its path in the crate's folder and its bytes, and gives what
    /// became of each, in order. `crates` has the proof files of every crate whose operators they may use,
    /// the texts' own crates among them. What it stages is in `temp`, a folder of the caller's.
    pub fn lay_out(&self, crates: &BTreeMap<String, ProofFiles>, texts: &[(&str, &str, &[u8])], temp: &Path) -> Result<Vec<Laid>> {
        let (root, id, inventory) = (self.toolchain_dir, &self.toolchain.id, self.inventory);
        let antt = &self.toolchain.tools.antt;
        let has_rattle = inventory.contains_key(RATTLE_FORMATTER);
        let is_proof = |path: &str| path.ends_with(".antt");
        let runs = |path: &str| is_proof(path) || has_rattle;
        if !texts.iter().any(|(_, path, _)| runs(path)) {
            return Ok(texts.iter().map(|_| no_formatter(id)).collect());
        }
        let write = |path: String, data: &[u8]| {
            let to = temp.join(path);
            fs::create_dir_all(to.parent().expect("a staged file has a folder")).and_then(|()| fs::write(&to, data)).map_err(io_err("cannot stage the files"))
        };
        // What AnTT calls each proof file laid out, by where it is staged.
        let mut called = BTreeMap::new();
        let mut folders = BTreeMap::new();
        if texts.iter().any(|(_, path, _)| is_proof(path)) {
            modules::intact(root, id, inventory)?;
            let mut own: BTreeMap<&str, BTreeSet<String>> = BTreeMap::new();
            for (name, path, text) in texts.iter().filter(|(_, path, _)| is_proof(path)) {
                write(format!("{PROJECT}/{name}/{path}"), text)?;
                own.entry(name).or_default().insert(path.to_string());
            }
            for (name, proofs) in crates {
                let files = own.entry(name).or_default();
                for (path, data) in proofs {
                    if files.insert(path.clone()) {
                        write(format!("{PROJECT}/{name}/{path}"), data)?;
                    }
                }
            }
            let mut all = modules::library_crates(inventory.keys().map(String::as_str), root);
            for (name, files) in own {
                for (path, text) in declared(&files) {
                    write(format!("{PROJECT}/{name}/{path}"), text.as_bytes())?;
                }
                let host = temp.join(PROJECT).join(name);
                all.push(Crate { name: name.into(), files: modules::antt_files(&host)?, host, inside: format!("{}/{name}", given(PROJECT)), own: true });
            }
            let layout = Layout::new(&all, inventory.keys().map(String::as_str), root)?;
            layout.write(&temp.join(EDITOR), self.confine.root())?;
            called.extend(layout.links().map(|(called, at)| (at.to_string(), called)));
            folders.extend([EDITOR, PROJECT].map(|name| (name.to_string(), temp.join(name))));
        }
        let mut list = String::new();
        for (n, (name, path, text)) in texts.iter().enumerate().filter(|(_, (_, path, _))| runs(path)) {
            if is_proof(path) {
                let at = format!("{}/{name}/{path}", given(PROJECT));
                list.push_str(&format!("{n} proof {}{}\n", self.confine.root(), called.get(&at).unwrap_or(&at)));
            } else {
                write(format!("input/{n}"), text)?;
                list.push_str(&format!("{n} rattle {n}\n"));
            }
        }
        write(format!("input/{LIST}"), list.as_bytes())?;
        if texts.iter().any(|(_, path, _)| !is_proof(path) && has_rattle) {
            toolchain_file(root, inventory, id, RATTLE_FORMATTER)?;
        }
        let inside = self.confine.root();
        let (exported, said) = (temp.join("export"), Arc::new(Mutex::new(Vec::<u8>::new())));
        let spec = Spec {
            toolchain: Some(root.to_path_buf()),
            input: Some(temp.join("input")),
            given: folders,
            command: ["bash", "-c", RUN, "rack-fmt", &format!("{inside}{TOOLCHAIN_PATH}"), antt, &format!("{inside}{OUT}")].map(String::from).to_vec(),
            trees: vec![Tree { path: "out".into(), always: true }],
            export_dir: Some(exported.clone()),
            stdout: Some(said.clone() as rack_bazel::Sink),
            stderr: Some(said.clone() as rack_bazel::Sink),
            limits: self.limits,
            ..Spec::default()
        };
        let ended = self.confine.run(self.cancel, &spec)?;
        let said = String::from_utf8_lossy(&said.lock().expect("the formatters' output is never poisoned")).into_owned();
        if let Some(why) = ended.ended() {
            return Err(Error::new(Code::Io, format!("the formatters were ended: {why}")));
        }
        if let Some(e) = ended.limit_reached(Code::Io, "the formatters", &self.limits, &said) {
            return Err(e);
        }
        if ended.exit_code != 0 {
            return Err(Error::new(Code::Internal, format!("the formatters failed with status {}", ended.exit_code)).with("diagnostics", said));
        }
        let staged = temp.canonicalize().map_err(io_err(format!("cannot read {}", temp.display())))?;
        let out = exported.join("trees/out");
        let read = |name: String| fs::read(out.join(&name)).map_err(io_err(format!("cannot read what a formatter gave ({name})")));
        texts
            .iter()
            .enumerate()
            .map(|(n, (name, path, _))| {
                if !runs(path) {
                    return Ok(no_formatter(id));
                }
                let status = String::from_utf8_lossy(&read(format!("{n}.status"))?).trim().to_string();
                if status == "0" {
                    return Ok(Laid::Out(read(n.to_string())?));
                }
                let said = as_named(&String::from_utf8_lossy(&read(format!("{n}.said"))?), inside, &staged);
                let at = if is_proof(path) {
                    let at = format!("{}/{name}/{path}", given(PROJECT));
                    format!("{}: ", called.get(&at).unwrap_or(&at))
                } else {
                    format!("error: {OUT}/{n}: ")
                };
                Ok(refusal(&said, &at, &status))
            })
            .collect()
    }
}

fn no_formatter(id: &str) -> Laid {
    Laid::Refused { why: format!("toolchain {id} has no formatter of Rattle files; a later toolchain has"), line: None, column: None }
}

/// What a formatter wrote, with each path as a specification names it: without the root of the sandbox and, on a Mac, where a
/// folder that is given is a link inside and AnTT may name a file by where it lies, without the host's folder `staged`.
fn as_named(said: &str, root: &str, staged: &Path) -> String {
    let said = [EDITOR, PROJECT].iter().fold(said.to_string(), |said, name| said.replace(&format!("{}/", staged.join(name).display()), &format!("{}/", given(name))));
    if root.is_empty() { said } else { said.replace(&format!("{root}/"), "/") }
}

/// Reads why a formatter refused a file from what it wrote, which begins with the file as `at` names it.
fn refusal(said: &str, at: &str, status: &str) -> Laid {
    let text = said.trim();
    let text = text.strip_prefix(at).or_else(|| text.strip_prefix(at.trim_end_matches(' '))).unwrap_or(text);
    let number = |s: &str| s.parse::<u32>().ok();
    // `LINE:COLUMN: ` of AnTT, and `line LINE: ` of Rattle's.
    let placed = text.split_once(": ").and_then(|(place, rest)| {
        let (line, column) = match place.strip_prefix("line ") {
            Some(line) => (number(line)?, None),
            None => place.split_once(':').and_then(|(l, c)| Some((number(l)?, Some(number(c)?))))?,
        };
        Some((rest, line, column))
    });
    let (why, line, column) = match placed {
        Some((rest, line, column)) => (rest, Some(line), column),
        None => (text, None, None),
    };
    // A path of the layout says nothing to the user but which module it is.
    let why = why.replace(&format!("{}/", given(EDITOR)), "");
    let why = if why.is_empty() { format!("the formatter ended with status {status} and did not say why") } else { why };
    Laid::Refused { why, line, column }
}

/// rack fmt's result.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FmtResult {
    pub toolchain: String,
    /// How many files were looked at.
    pub files: usize,
    /// The files that were laid out anew, by path from the top.
    pub changed: Vec<String>,
}

/// A file of the project to lay out.
struct Source {
    member: String,
    /// From the member's folder, and from the top.
    path: String,
    shown: String,
    text: Vec<u8>,
}

/// Whether the file is one that a formatter is for.
fn formatted(path: &str) -> bool {
    path.ends_with(".rt") || path.ends_with(".antt")
}

/// The files below `path` that a formatter is for, each by its path from the member's folder. A link is refused, as a
/// build refuses it.
fn walk(folder: &Path, path: &str, out: &mut Vec<String>) -> Result<()> {
    let at = folder.join(path);
    let meta = match fs::symlink_metadata(&at) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        meta => meta.map_err(io_err(format!("cannot read {}", at.display())))?,
    };
    if meta.is_dir() {
        let mut names = fs::read_dir(&at).and_then(|d| d.map(|e| Ok(e?.file_name().to_string_lossy().into_owned())).collect::<std::io::Result<Vec<_>>>()).map_err(io_err(format!("cannot read {}", at.display())))?;
        names.sort();
        return names.iter().try_for_each(|name| walk(folder, &format!("{path}/{name}"), out));
    }
    if !formatted(path) {
        return Ok(());
    }
    if !meta.is_file() {
        return Err(Error::new(Code::Io, format!("{} is not a regular file: a project's sources are its own files", at.display())).with("file", at.to_string_lossy()));
    }
    out.push(path.to_string());
    Ok(())
}

/// Every file of a member's that a formatter is for.
fn sources(top: &Path, m: &Member) -> Result<Vec<String>> {
    let mut out = Vec::new();
    for tree in SOURCE_FOLDERS {
        walk(&top.join(&m.folder), tree, &mut out)?;
    }
    Ok(out)
}

/// The member that has a named file, and the file's path in its folder.
fn named<'w>(top: &Path, w: &'w Workspace, file: &Path) -> Result<(&'w Member, String)> {
    let shown = file.display();
    let bad = |why: &str| Error::new(Code::InvalidArgument, format!("{shown} {why}")).with("file", file.to_string_lossy());
    // The folder is followed to where it is, and the file is not: a link is no source.
    let (Some(folder), Some(name)) = (file.parent(), file.file_name()) else { return Err(bad("is no file")) };
    let folder = folder.canonicalize().map_err(|e| Error::wrap(Code::InvalidArgument, e, format!("cannot read {shown}")))?;
    let meta = fs::symlink_metadata(file).map_err(|e| Error::wrap(Code::InvalidArgument, e, format!("cannot read {shown}")))?;
    if !meta.is_file() {
        return Err(bad("is not a regular file"));
    }
    let top = top.canonicalize().map_err(io_err(format!("cannot read {}", top.display())))?;
    let inside = folder.join(name).strip_prefix(&top).map(Path::to_path_buf).map_err(|_| bad("is not in this project"))?;
    let parts: Vec<String> = inside.components().filter_map(|c| if let Component::Normal(n) = c { Some(n.to_string_lossy().into_owned()) } else { None }).collect();
    let inside = parts.join("/");
    let path = |m: &Member| if m.folder == "." { Some(inside.clone()) } else { inside.strip_prefix(&format!("{}/", m.folder)).map(str::to_string) };
    let of = w.members.iter().filter_map(|m| Some((m, path(m)?))).find(|(_, p)| SOURCE_FOLDERS.iter().any(|f| p.starts_with(&format!("{f}/"))));
    let (m, path) = of.ok_or_else(|| bad(&format!("is no source of the project's: those are in {}", SOURCE_FOLDERS.map(|f| format!("{f}/")).join(", "))))?;
    if !formatted(&path) {
        return Err(bad("is neither a Rattle file (.rt) nor a proof file (.antt)"));
    }
    Ok((m, path))
}

/// The proof files of the cans that the project's lock names and the cache holds. A lock that is stale
/// serves too, and one that cannot be read, or a can that is not cached, leaves out operators at most:
/// the formatter then names the module that it lacks.
fn cans(e: &Env, top: &Path, temp: &Path) -> Result<BTreeMap<String, ProofFiles>> {
    let mut out = BTreeMap::new();
    let Ok(Some((lock, _))) = rack_project::read_lock(top) else { return Ok(out) };
    let cas = e.manager.cache();
    for can in &lock.cans {
        let Ok(size) = fs::metadata(cas.path(&can.archive_sha256)).map(|m| m.len()) else { continue };
        let archive = cas.open(&can.archive_sha256, size)?;
        let dir = temp_path(temp, "can-")?;
        let files = rack_transport::extract_unsynced(archive, &dir, rack_transport::CAN_LIMITS, &format!("{}-{}", can.name, can.version))?;
        let mut proofs = ProofFiles::new();
        for f in files.iter().filter(|f| f.path.ends_with(".antt")) {
            proofs.insert(f.path.clone(), fs::read(dir.join(&f.path)).map_err(io_err(format!("cannot read {}'s {}", can.name, f.path)))?);
        }
        out.insert(can.name.clone(), proofs);
    }
    Ok(out)
}

/// Lays out the files named, or else every Rattle and proof file of the members picked, in place; with `check`
/// it changes none. It fails with NOT_FORMATTED, once all are done, when a file is not laid out or cannot be.
pub fn fmt(e: &Env, dir: &Path, pick: &Pick, files: &[PathBuf], check: bool) -> Result<FmtResult> {
    if !files.is_empty() && *pick != Pick::Here {
        return Err(Error::new(Code::InvalidArgument, "--member and --all choose whole projects, and files were named"));
    }
    let o = e.open(dir)?;
    let done = (|| {
        let mut asked: Vec<(&Member, String)> = Vec::new();
        for file in files {
            let one = named(&o.p.dir, &o.w, file)?;
            if !asked.iter().any(|(m, path)| m.folder == one.0.folder && *path == one.1) {
                asked.push(one);
            }
        }
        if files.is_empty() {
            for name in o.picked(pick)? {
                let m = o.w.by_name(&name).expect("a picked member is one of the workspace's");
                asked.extend(sources(&o.p.dir, m)?.into_iter().map(|path| (m, path)));
            }
        }
        let read = |m: &Member, path: &str| fs::read(o.p.dir.join(&m.folder).join(path)).map_err(io_err(format!("cannot read {}", member_path(&m.folder, path))));
        let mut texts = Vec::new();
        for (m, path) in asked {
            texts.push(Source { member: m.manifest.name.clone(), shown: member_path(&m.folder, &path), text: read(m, &path)?, path });
        }
        // What runs of it, and what leads to its logic, is checked as it is read.
        let toolchain = e.manager.hold_toolchain(o.w.toolchain())?;
        let result = (|| {
            if texts.is_empty() {
                return Ok(FmtResult { toolchain: toolchain.manifest.id.clone(), files: 0, changed: vec![] });
            }
            let state = o.p.state("");
            fs::create_dir_all(&state).map_err(io_err(format!("cannot make {}", state.display())))?;
            let temp = temp_dir(&state, "fmt-")?;
            let laid = (|| {
                let mut crates = BTreeMap::new();
                if texts.iter().any(|t| t.path.ends_with(".antt")) {
                    crates = cans(e, &o.p.dir, &temp)?;
                    for m in &o.w.members {
                        let proofs = sources(&o.p.dir, m)?.into_iter().filter(|p| p.ends_with(".antt"));
                        crates.insert(m.manifest.name.clone(), proofs.map(|p| Ok((p.clone(), read(m, &p)?))).collect::<Result<ProofFiles>>()?);
                    }
                }
                let confine = (e.sandbox)()?;
                let inventory = toolchain.inventory()?;
                let formatters = Formatters { confine: &*confine, cancel: e.cancel, limits: e.limits, toolchain_dir: &toolchain.dir, toolchain: &toolchain.manifest, inventory: &inventory };
                formatters.lay_out(&crates, &texts.iter().map(|t| (t.member.as_str(), t.path.as_str(), t.text.as_slice())).collect::<Vec<_>>(), &temp)
            })();
            let _ = rack_project::remove_tree(&temp);
            settle(&o.p.dir, &toolchain.manifest.id, &texts, laid?, check)
        })();
        toolchain.release()?;
        result
    })();
    o.p.close()?;
    done
}

/// Lays out the text of the Rattle file `file` as an editor has it, for the project of `dir`, and gives it back. No file
/// of the project is read or written, and none is locked: it goes on beside a check.
pub fn fmt_text(e: &Env, dir: &Path, file: &str, text: &[u8]) -> Result<Vec<u8>> {
    if !file.ends_with(".rt") {
        return Err(Error::new(Code::InvalidArgument, format!("{file} is no Rattle file (.rt)")));
    }
    let toolchain = e.manager.hold_toolchain(rack_project::locate(dir)?.read()?.toolchain())?;
    let laid = (|| {
        let temp = temp_dir(&std::env::temp_dir(), "fmt-")?;
        let laid = (|| {
            let (confine, inventory) = ((e.sandbox)()?, toolchain.inventory()?);
            let formatters = Formatters { confine: &*confine, cancel: e.cancel, limits: e.limits, toolchain_dir: &toolchain.dir, toolchain: &toolchain.manifest, inventory: &inventory };
            formatters.lay_out(&BTreeMap::new(), &[("", file, text)], &temp)
        })();
        let _ = rack_project::remove_tree(&temp);
        laid
    })();
    toolchain.release()?;
    match laid?.pop() {
        Some(Laid::Out(text)) => Ok(text),
        Some(Laid::Refused { why, line, column }) => {
            let mut err = Error::new(Code::NotFormatted, "it could not be laid out");
            err.failures = vec![Failure::Layout { file: file.into(), reason: why, place: line.map(|line| Place { file: file.into(), line, column }) }];
            Err(err)
        }
        None => Err(Error::new(Code::Internal, "the formatter answered for no text")),
    }
}

/// Does with each file what is decided of it, and says how it went.
fn settle(top: &Path, toolchain: &str, texts: &[Source], laid: Vec<Laid>, check: bool) -> Result<FmtResult> {
    let (mut changed, mut failures, mut actions) = (Vec::new(), Vec::new(), Vec::new());
    for (t, laid) in texts.iter().zip(laid) {
        let at = top.join(&t.shown);
        let given = match &laid {
            Laid::Refused { .. } => Given::Nothing,
            Laid::Out(text) if *text == t.text => Given::Same,
            Laid::Out(_) => Given::Other,
        };
        let action = decide_layout(LayoutFacts { given, check, as_read: fs::read(&at).is_ok_and(|now| now == t.text) });
        actions.push(action);
        let mut fail = |reason: &str, line: Option<u32>, column| {
            let place = line.map(|line| Place { file: t.shown.clone(), line, column });
            failures.push(Failure::Layout { file: t.shown.clone(), reason: reason.to_string(), place });
        };
        match (action, laid) {
            (LayoutAction::Leave, _) => {}
            (LayoutAction::Write, Laid::Out(text)) => {
                let perm = fs::metadata(&at).map_err(io_err(format!("cannot read {}", t.shown)))?.permissions().mode() & 0o7777;
                rack_project::write_file_atomic(&at, &text, perm)?;
                changed.push(t.shown.clone());
            }
            (LayoutAction::Name, _) => fail("it is not laid out", None, None),
            (LayoutAction::Refuse, Laid::Refused { why, line, column }) => fail(&why, line, column),
            (LayoutAction::Moved, _) => fail("it was changed while rack laid it out, and stays as it is now", None, None),
            (action, laid) => unreachable!("{action:?} of {laid:?}"),
        }
    }
    if layout_passes(&actions) {
        return Ok(FmtResult { toolchain: toolchain.to_string(), files: texts.len(), changed });
    }
    let of = count_of(texts.len(), "file");
    let could_not = actions.iter().filter(|a| matches!(a, LayoutAction::Refuse | LayoutAction::Moved)).count();
    let not = actions.iter().filter(|a| **a == LayoutAction::Name).count();
    let mut what = Vec::new();
    if not > 0 {
        what.push(format!("{not} of {of} {} not laid out", if not == 1 { "is" } else { "are" }));
    }
    if could_not > 0 {
        what.push(format!("{could_not} of {of} could not be laid out"));
    }
    let mut err = Error::new(Code::NotFormatted, what.join(", and "));
    err.failures = failures;
    if !changed.is_empty() {
        err = err.with("changed", changed.join(","));
    }
    Err(if not > 0 { err.hint("`rack fmt` lays them out") } else { err })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn set(files: &[&str]) -> BTreeSet<String> {
        files.iter().map(|f| f.to_string()).collect()
    }

    #[test]
    fn a_folder_of_modules_without_a_file_is_declared_and_one_with_a_file_is_not() {
        let got = declared(&set(&["specs/Hex.antt", "specs/Ops/A.antt", "specs/Ops.antt", "lemmas/Deep/X.antt", "proofs/Lib.antt", "proofs/Impls/B.antt", "proofs/Invariants.antt"]));
        let want = [("specs/Lib.antt", "pub mod Hex\npub mod Lemmas\npub mod Ops\n"), ("lemmas/Lib.antt", "pub mod Deep\n"), ("lemmas/Deep/Lib.antt", "pub mod X\n"), ("proofs/Impls/Lib.antt", "pub mod B\n")];
        assert_eq!(got, want.into_iter().map(|(k, v)| (k.to_string(), v.to_string())).collect());
    }

    #[test]
    fn a_path_is_named_without_the_root_and_the_hosts_folder() {
        let said = "/slot/0/given/editor/a_specs/src/B.antt: x (/home/me/p/.rack/tmp-fmt-1/editor/a_specs/src/Lib.antt)";
        assert_eq!(as_named(said, "/slot/0", Path::new("/home/me/p/.rack/tmp-fmt-1")), "/given/editor/a_specs/src/B.antt: x (/given/editor/a_specs/src/Lib.antt)");
        assert_eq!(as_named("/given/editor/a", "", Path::new("/t")), "/given/editor/a");
    }

    #[test]
    fn a_refusal_gives_the_formatters_reason_and_place() {
        let refused = |why: &str, line, column| Laid::Refused { why: why.into(), line, column };
        assert_eq!(refusal("error: /scratch/out/3: line 7: syntax error (ExpectedPattern)\n", "error: /scratch/out/3: ", "1"), refused("syntax error (ExpectedPattern)", Some(7), None));
        assert_eq!(refusal("/given/editor/a_specs/src/B.antt:2:1: Parse: expected an expression\n", "/given/editor/a_specs/src/B.antt: ", "1"), refused("Parse: expected an expression", Some(2), Some(1)));
        assert_eq!(refusal("/given/editor/a_specs/src/B.antt: not formatted: x (/given/editor/a_specs/src/Lib.antt)", "/given/editor/a_specs/src/B.antt: ", "1"), refused("not formatted: x (a_specs/src/Lib.antt)", None, None));
        assert_eq!(refusal("", "error: /scratch/out/3: ", "139"), refused("the formatter ended with status 139 and did not say why", None, None));
    }
}
