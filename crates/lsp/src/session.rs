//! AnTT's own language server for one project or workspace, confined: what `rack lsp` starts for the .antt files that an
//! editor opens. It speaks the protocol on its stdin and stdout about the project's files as they lie on the host.
//!
//! It holds the toolchain against removal, and nothing of the project: a check, a build and a lock go on beside it. It
//! ends with its stdin.

use std::collections::BTreeMap;
use std::fs;
use std::io::{self, BufRead, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, channel};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use rack_bazel::{Limits, Spec, TOOLCHAIN_PATH};
use rack_failure::{Code, Error, Result};
use rack_project::folders;
use rack_toolchain::{Installed, Inventory};
use rack_transport::Cancel;
use rack_workflow::Env;
use serde_json::{Value, json};

use crate::layout::{self, Crate, EDITOR, Layout, PROJECT, given};
use crate::sources::EDITOR_FOLDER;
use crate::{place, wire};

/// Held by the server whose folder it is in.
const HELD: &str = "held.lock";

/// The bounds of a server, which lives as long as its editor: a session's worth of output, and no limit on its time.
const LIMITS: Limits =
    Limits { memory_bytes: 8 << 30, pids: 128, cpus: 4, scratch_bytes: 2 << 30, file_bytes: 1 << 30, output_bytes: 64 << 30, timeout: Duration::from_secs(365 * 24 * 60 * 60) };

fn io_err(what: impl Into<String>) -> impl FnOnce(io::Error) -> Error {
    let what = what.into();
    move |e| Error::wrap(Code::Io, e, what)
}

/// A server's own folder, removed with it.
struct Folder {
    dir: PathBuf,
    _held: rack_project::Lock,
}

impl Folder {
    /// A new one at `top`, after those of servers that were killed are removed.
    fn new(top: &Path) -> Result<Folder> {
        let all = folders::make(top, &EDITOR_FOLDER).map_err(|at| Error::new(Code::Io, folders::refused(&at)))?;
        for e in fs::read_dir(&all).map_err(io_err(format!("cannot read {}", all.display())))?.flatten() {
            // One that is being made has no lock yet, and is left alone.
            if e.path().join(HELD).exists() && let Ok(held) = rack_project::acquire(&e.path().join(HELD), Some(Duration::ZERO)) {
                rack_project::remove_tree(&e.path()).map_err(io_err(format!("cannot remove {}", e.path().display())))?;
                held.release()?;
            }
        }
        let dir = all.join(std::process::id().to_string());
        rack_project::remove_tree(&dir).map_err(io_err(format!("cannot replace {}", dir.display())))?;
        fs::create_dir(&dir).map_err(io_err(format!("cannot make {}", dir.display())))?;
        let held = rack_project::acquire(&dir.join(HELD), Some(Duration::ZERO))?;
        Ok(Folder { dir, _held: held })
    }
}

impl Drop for Folder {
    fn drop(&mut self) {
        let _ = rack_project::remove_tree(&self.dir);
    }
}

/// Checks the toolchain's files that AnTT reads here: only what was installed is run and read (S04).
fn check(cancel: &Cancel, inst: &Installed, inventory: &Inventory) -> Result<()> {
    let files: Vec<(&String, &String)> = inventory.iter().filter(|(f, _)| Layout::reads(f)).collect();
    let threads = std::thread::available_parallelism().map_or(1, |n| n.get()).min(LIMITS.cpus as usize);
    std::thread::scope(|s| {
        let all: Vec<_> = files
            .chunks(files.len().div_ceil(threads).max(1))
            .map(|some| {
                s.spawn(move || {
                    some.iter().try_for_each(|(file, digest)| match fs::File::open(inst.dir.join(file)).and_then(|f| rack_transport::sha256_unless(cancel, f)) {
                        Ok(Some(found)) if found == **digest => Ok(()),
                        Ok(None) => Err(rack_toolchain::cancelled()),
                        _ => Err(Error::new(Code::Integrity, format!("toolchain {} is damaged: its {file} is not as it was installed; run `rack toolchain remove {0}` and `rack toolchain install {0}`", inst.id))),
                    })
                })
            })
            .collect();
        all.into_iter().try_for_each(|t| t.join().expect("a digest is read without a panic"))
    })
}

/// The crates whose specs and proofs AnTT is to find: the standard library's, the locked cans' and the members'.
fn crates(e: &Env, top: &Path, w: &rack_project::Workspace, l: &rack_schema::Lock, inst: &Installed, inventory: &Inventory, dir: &Path) -> Result<Vec<Crate>> {
    let mut all = layout::library_crates(inventory.keys().map(String::as_str), &inst.dir);
    let cache = e.manager.cache();
    for can in &l.cans {
        let size = fs::metadata(cache.path(&can.archive_sha256)).map(|m| m.len()).unwrap_or(0);
        let archive = cache.open(&can.archive_sha256, size).map_err(|e| Error::wrap(e.code, e, format!("{}@{} is not in the cache: run `rack fetch`", can.name, can.version)))?;
        let host = dir.join("cans").join(&can.name);
        fs::create_dir_all(dir.join("cans")).map_err(io_err("cannot unpack a can"))?;
        rack_transport::extract_unsynced(archive, &host, rack_transport::CAN_LIMITS, &format!("{}-{}", can.name, can.version))?;
        let files = layout::antt_files(&host)?.into_iter().filter(|f| !f.starts_with("proofs/")).collect();
        all.push(Crate { name: can.name.clone(), inside: format!("{}/cans/{}", given(EDITOR), can.name), host, files, own: false });
    }
    for m in &w.members {
        let host = top.join(&m.folder);
        let inside = if m.folder == "." { given(PROJECT) } else { format!("{}/{}", given(PROJECT), m.folder) };
        all.push(Crate { name: m.manifest.name.clone(), files: layout::antt_files(&host)?, host, inside, own: true });
    }
    Ok(all)
}

/// The same files as the editor names them, and as AnTT does.
struct Paths {
    /// What the sandbox's paths lie under. The others are without it.
    root: String,
    top: PathBuf,
    toolchain: PathBuf,
    dir: PathBuf,
    /// What AnTT calls each file laid out, by what it is inside the sandbox; and the other way round.
    called: BTreeMap<String, String>,
    is: BTreeMap<String, String>,
}

impl Paths {
    fn inside(&self, uri: &str) -> Option<String> {
        let path = place::path_of(uri)?;
        let at = format!("{}/{}", given(PROJECT), path.strip_prefix(&self.top).ok()?.to_str()?);
        Some(place::uri_of(Path::new(&format!("{}{}", self.root, self.called.get(&at).unwrap_or(&at)))))
    }

    /// `None` for what is no file of the host, such as AnTT's prelude.
    fn outside(&self, uri: &str) -> Option<String> {
        let path = place::clean(&place::path_of(uri)?);
        let path = path.to_str()?;
        // On a Mac a folder inside is a link to the host's, and AnTT may name a file by where it lies.
        if [&self.toolchain, &self.top].iter().any(|host| Path::new(path).starts_with(host)) {
            return Some(place::uri_of(Path::new(path)));
        }
        let path = rack_bazel::without_root(path);
        let path = self.is.get(path).map_or(path, String::as_str);
        let below = |inside: &str, host: &Path| Path::new(path).strip_prefix(inside).ok().map(|rest| place::uri_of(&host.join(rest)));
        below(TOOLCHAIN_PATH, &self.toolchain).or_else(|| below(&given(PROJECT), &self.top)).or_else(|| below(&given(EDITOR), &self.dir))
    }
}

/// Writes messages to the pipe that AnTT reads. The texts it is given lack the imports of what the compiler writes; but a
/// file is formatted whole.
struct ToAntt<W> {
    out: W,
    paths: Arc<Paths>,
    /// The texts with such imports, by the editor's URI.
    whole: BTreeMap<String, String>,
}

impl<W: Write> ToAntt<W> {
    fn change(&mut self, uri: &str, text: &str) -> io::Result<()> {
        wire::write(&mut self.out, &json!({"jsonrpc": "2.0", "method": "textDocument/didChange", "params": {"textDocument": {"uri": uri, "version": null}, "contentChanges": [{"text": text}]}}))
    }

    fn pass(&mut self, mut m: Value) -> io::Result<()> {
        let method = m["method"].as_str().unwrap_or("").to_string();
        let uri = m["params"]["textDocument"]["uri"].as_str().map(str::to_string);
        let Some(uri) = uri else { return wire::write(&mut self.out, &m) };
        let Some(inside) = self.paths.inside(&uri) else {
            // rack lsp sends only files of this project here.
            return Err(io::Error::other(format!("{uri} is no file of {}", self.paths.top.display())));
        };
        m["params"]["textDocument"]["uri"] = inside.clone().into();
        let text = match method.as_str() {
            "textDocument/didOpen" => Some(&mut m["params"]["textDocument"]["text"]),
            "textDocument/didChange" => m["params"]["contentChanges"].as_array_mut().and_then(|c| c.last_mut()).map(|c| &mut c["text"]),
            _ => None,
        };
        if let Some(text) = text {
            let given = text.as_str().unwrap_or("").to_string();
            let left = layout::without_written(&given);
            self.whole.remove(&uri);
            if left != given {
                *text = left.into();
                self.whole.insert(uri.clone(), given);
            }
        }
        match self.whole.get(&uri).filter(|_| method == "textDocument/formatting").cloned() {
            Some(whole) => {
                self.change(&inside, &whole)?;
                wire::write(&mut self.out, &m)?;
                self.change(&inside, &layout::without_written(&whole))
            }
            None => wire::write(&mut self.out, &m),
        }
    }
}

/// What AnTT writes on its stdout: its answers go on with the host's paths. Its diagnostics do not: `rack check` says what
/// is wrong.
struct FromAntt<W> {
    held: Vec<u8>,
    out: W,
    paths: Arc<Paths>,
}

impl<W: Write> FromAntt<W> {
    fn pass(&mut self, mut m: Value) -> io::Result<()> {
        if m["method"] == "textDocument/publishDiagnostics" {
            return Ok(());
        }
        if let Some(places) = m["result"].as_array_mut() {
            // A definition's: each with its URI. Nothing else that AnTT answers with a list has one.
            places.retain_mut(|p| match p["uri"].as_str().map(|u| self.paths.outside(u)) {
                Some(Some(uri)) => {
                    p["uri"] = uri.into();
                    true
                }
                Some(None) => false,
                None => true,
            });
        }
        wire::write(&mut self.out, &m)
    }
}

impl<W: Write> Write for FromAntt<W> {
    fn write(&mut self, data: &[u8]) -> io::Result<usize> {
        self.held.extend_from_slice(data);
        while let Some(m) = wire::take(&mut self.held)? {
            self.pass(m)?;
        }
        Ok(data.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        self.out.flush()
    }
}

/// Runs AnTT's server for the project or workspace of `dir` until `input` ends, or it does.
pub fn serve(e: &Env, dir: &Path, mut input: impl BufRead + Send + 'static, output: impl Write + Send + 'static) -> Result<()> {
    // Read from the start: an editor may leave while the toolchain is still read, which can take minutes. AnTT, once it
    // runs, ends as its stdin does.
    let (heard, messages) = channel();
    let state = Arc::new(Side { runs: AtomicBool::new(false), over: AtomicBool::new(false) });
    let (side, cancel) = (state.clone(), e.cancel.clone());
    std::thread::spawn(move || {
        let ended = (|| {
            while let Some(m) = wire::read(&mut input)? {
                if heard.send(m).is_err() {
                    return Ok(());
                }
            }
            io::Result::Ok(())
        })();
        match ended {
            Ok(()) => side.over.store(true, Ordering::SeqCst),
            Err(e) => eprintln!("rack lsp: {e}"),
        }
        if !side.runs.load(Ordering::SeqCst) {
            cancel.cancel();
        }
    });
    match run(e, dir, messages, &state, output) {
        Err(err) if err.code == Code::Cancelled && state.over.load(Ordering::SeqCst) => Ok(()),
        ran => ran,
    }
}

/// How far the two sides of AnTT's server are.
struct Side {
    /// AnTT is started.
    runs: AtomicBool,
    /// The editor's side ended as it should.
    over: AtomicBool,
}

fn run(e: &Env, dir: &Path, messages: Receiver<Value>, side: &Side, output: impl Write + Send + 'static) -> Result<()> {
    let at = rack_project::locate(dir)?;
    let w = at.read()?;
    let Some((l, _)) = rack_project::read_lock(&at.top)? else {
        return Err(Error::new(Code::StaleLock, "the project has no rack.lock: run `rack lock`").with("lock", rack_project::LOCK_FILE));
    };
    let inst = e.manager.hold_toolchain(&l.toolchain_id)?;
    let inventory = inst.inventory()?;
    check(e.cancel, &inst, &inventory)?;
    let sandbox = (e.sandbox)()?;
    let folder = Folder::new(&at.top)?;
    let crates = crates(e, &at.top, &w, &l, &inst, &inventory, &folder.dir)?;
    let layout = Layout::new(&crates, inventory.keys().map(String::as_str), &inst.dir)?;
    layout.write(&folder.dir, sandbox.root())?;
    let called: BTreeMap<String, String> = layout.links().map(|(called, is)| (is.to_string(), called)).collect();
    let is = called.iter().map(|(is, called)| (called.clone(), is.clone())).collect();
    let paths = Arc::new(Paths { root: sandbox.root().into(), top: at.top.clone(), toolchain: inst.dir.clone(), dir: folder.dir.clone(), called, is });

    let (reads, writes) = io::pipe().map_err(io_err("cannot make a pipe"))?;
    let mut to = ToAntt { out: writes, paths: paths.clone(), whole: BTreeMap::new() };
    // It ends with the editor's side, and AnTT with it: the pipe closes behind it.
    std::thread::spawn(move || {
        if let Err(e) = messages.into_iter().try_for_each(|m| to.pass(m)) {
            eprintln!("rack lsp: {e}");
        }
    });
    let spec = Spec {
        toolchain: Some(inst.dir.clone()),
        given: BTreeMap::from([(EDITOR.to_string(), folder.dir.clone()), (PROJECT.to_string(), at.top.clone())]),
        command: vec![format!("{}{TOOLCHAIN_PATH}/bin/antt", sandbox.root()), "lsp".into()],
        stdin: Some(Arc::new(reads.into())),
        stdout: Some(Arc::new(Mutex::new(FromAntt { held: Vec::new(), out: output, paths }))),
        stderr: Some(Arc::new(Mutex::new(io::stderr()))),
        limits: LIMITS,
        ..Spec::default()
    };
    side.runs.store(true, Ordering::SeqCst);
    let ran = sandbox.run(e.cancel, &spec)?;
    drop(folder);
    inst.release()?;
    if ran.cancelled {
        return Err(Error::new(Code::Cancelled, "AnTT's server was ended"));
    }
    if let Some(why) = ran.ended() {
        return Err(Error::new(Code::Internal, format!("AnTT's server was ended: {why}")));
    }
    // Its status after its stdin ended says only that nobody told it `shutdown` first.
    if ran.exit_code != 0 && !side.over.load(Ordering::SeqCst) {
        return Err(Error::new(Code::Internal, format!("AnTT's server ended with status {}", ran.exit_code)));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_servers_folder_is_not_made_behind_a_link() {
        let top = std::env::temp_dir().join(format!("rack-session-{}", std::process::id()));
        let _ = fs::remove_dir_all(&top);
        fs::create_dir_all(top.join("home/editor/1")).unwrap();
        fs::write(top.join("home/editor/1").join(HELD), "").unwrap();
        for link in [".rack", ".rack/editor"] {
            fs::create_dir_all(top.join(link).parent().unwrap()).unwrap();
            std::os::unix::fs::symlink(top.join("home").join(link.strip_prefix(".rack/").unwrap_or("")), top.join(link)).unwrap();
            assert!(Folder::new(&top).err().is_some_and(|e| e.to_string().contains(&format!("{link} is not a folder"))), "{link}");
            assert_eq!(fs::read_dir(top.join("home/editor")).unwrap().count(), 1, "{link}");
            assert!(top.join("home/editor/1").join(HELD).exists(), "{link}");
            fs::remove_file(top.join(link)).unwrap();
        }
        drop(Folder::new(&top).unwrap());
        fs::remove_dir_all(&top).unwrap();
    }
}
