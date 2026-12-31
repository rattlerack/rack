//! The server: the editor's documents, the checks of the projects they are in, and what each file shows.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::fs;
use std::io::{self, BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel};
use std::time::{Duration, Instant, SystemTime};

use rack_project::{LOCK_FILE, MANIFEST_FILE, WORKSPACE_FILE};
use serde_json::{Value, json};

use crate::decide::{Checks, Event as About, Faults, FileFacts, shown, step};
use crate::goals::{self, Checked, Disk, Goals, Now, Starting, Texts};
use crate::marks::{self, Verdict};
use crate::sources::{self, Libraries, Names, Stores};
use crate::typing::answer::Told;
use crate::typing::decide::{self, Comes, Reply, Wait};
use crate::typing::join::Place;
use crate::typing::offer::{self, Takes, Typed};
use crate::typing::program::{About as Of, At, Files, Programs, Put, Said, Settled, With};
use crate::{layout, place, proofs, wire};

/// What the server runs with.
pub struct Setup {
    /// The rack that it runs its checks with: itself.
    pub program: PathBuf,
    pub version: &'static str,
    /// The folder of the installed toolchains' records, which changes when one is installed or removed.
    pub installs: PathBuf,
    /// Where the sources are that a project's names lead to.
    pub stores: Stores,
    /// Whether it was told to end, as by SIGTERM.
    pub stop: Box<dyn Fn() -> bool>,
}

/// How often the files that decide whether a project can be checked are looked at: a lock is mostly written in a terminal.
const LOOK_EVERY: Duration = Duration::from_secs(1);

/// The kinds of token that AnTT colours, by the names its server gives them, which are the protocol's or AnTT's own.
const TOKENS: [&str; 18] = [
    "keyword", "comment", "number", "string", "variable", "parameter", "function", "enumMember", "type", "struct", "property", "typeParameter", "interval", "cofibration", "hole", "operator", "namespace", "macro",
];

/// The command of a code action that starts a proof. Its argument has the `uri` of the function's file and the `proof`'s name.
const START_PROOF: &str = "rack.startProof";

const REQUEST_FAILED: i32 = -32803;
/// The protocol's own, for a request that its editor cancelled.
const REQUEST_CANCELLED: i32 = -32800;
const METHOD_NOT_FOUND: i32 = -32601;
const INVALID_REQUEST: i32 = -32600;
const INVALID_PARAMS: i32 = -32602;
const NOT_INITIALIZED: i32 = -32002;

enum Event {
    Editor(Value),
    /// The editor's side is closed, or speaks no protocol.
    Gone(io::Result<()>),
    /// A record of a project's check that runs.
    Record(PathBuf, Value),
    CheckEnded(PathBuf),
    /// A message of a project's AnTT, by the number it was started as.
    Antt(PathBuf, u64, Value),
    AnttEnded(PathBuf, u64, String),
    /// What the run of a toolchain's rattle-names says that has a number.
    Types(u64, Said),
}

struct Document {
    path: PathBuf,
    text: String,
    /// The editor's number for this text.
    version: Value,
    /// The project or workspace it is in, by its top.
    project: Option<PathBuf>,
    /// A can's or the toolchain's: there to be read, and in no project of its own.
    laid_out: bool,
}

impl Document {
    fn antt(&self) -> bool {
        self.path.extension().is_some_and(|e| e == "antt")
    }
}

/// A request handed to AnTT.
struct Asked {
    id: Value,
    method: String,
}

/// AnTT's server for a project.
struct Antt {
    number: u64,
    child: Child,
    to: Sender<Value>,
    asked: HashMap<i64, Asked>,
    next: i64,
    /// Its names for the kinds of token, once it has said them.
    legend: Vec<String>,
    /// The .antt files it was laid out with.
    files: BTreeSet<PathBuf>,
}

#[derive(Default)]
struct Project {
    checks: Checks,
    child: Option<Child>,
    /// The texts, by path, of the open files that the running check read as the editor has them.
    read: HashMap<PathBuf, String>,
    last: Option<Value>,
    /// The marks as they were placed, which an edit does not move here: the editor moves its own.
    marks: BTreeMap<PathBuf, Vec<Value>>,
    notice: Option<(String, String)>,
    /// The folders of a workspace's members that the last check did not get to.
    unreached: Vec<PathBuf>,
    told: Option<String>,
    looked: Vec<Option<(SystemTime, u64)>>,
    antt: Option<Antt>,
    /// The sources that the running check reads, as they were on disk when it began.
    reads: Texts,
    goals: Goals,
    /// The sources as they were on disk. One that no editor has open and that is changed is seen by the next question about a name, or the next check.
    disk: Option<Disk>,
    /// The sources as they are now, and whether one changed since.
    now: Option<Now>,
    stale: bool,
}

/// What the editor says that it can do.
#[derive(Default)]
struct Can {
    progress: bool,
    registers: bool,
    /// Take edits that name the version of the text they are for.
    edit: bool,
    create: bool,
    show: bool,
    /// Show the goal panel, which is told when it may have changed.
    goals: bool,
    /// Draw Markdown where it shows what is at a name.
    markdown: bool,
    /// The same of the documentation of a name that is offered.
    offers_markdown: bool,
    takes: Takes,
}

/// The start of a proof that the editor was asked to write.
struct Written {
    /// The request that asked for it.
    id: Value,
    file: PathBuf,
    /// The line of its definition once it is written, from 1, and the text then.
    line: usize,
    text: String,
}

/// What an editor asks about a place in a Rattle file.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Wanted {
    Hover,
    Definition,
    /// The names that can stand there.
    Names,
}

impl Wanted {
    fn asked(self) -> decide::Asked {
        if self == Wanted::Names { decide::Asked::List } else { decide::Asked::Place }
    }

    fn about(self) -> Of {
        if self == Wanted::Names { Of::List { within: offer::WITHIN } } else { Of::Place }
    }
}

/// A request that waits for what rattle-names answers. One that the editor has let go keeps its place until then.
struct AskedOf {
    id: Value,
    params: Value,
    wanted: Wanted,
    wait: Wait,
    text: String,
    /// The crate's folder, and its files and the lock's digest as the question was put.
    dir: PathBuf,
    files: Files,
    lock: String,
}

/// What becomes of what the toolchain's program is to be asked.
enum Asks {
    /// It has the question, of this number.
    Waits(u64, Box<AskedOf>),
    /// It is asked once what holds the project has ended.
    NotYet,
    No,
}

struct Server<W> {
    setup: Setup,
    out: W,
    events: Sender<Event>,
    docs: BTreeMap<String, Document>,
    projects: BTreeMap<PathBuf, Project>,
    initialized: bool,
    shut: bool,
    can: Can,
    /// By the request that the editor has not answered yet.
    writes: HashMap<String, Written>,
    next: i64,
    started: u64,
    libraries: Libraries,
    /// What the names of each project lead to, by its top, or those of a toolchain's library, by its folder.
    names: BTreeMap<PathBuf, Names>,
    programs: Programs,
    /// By the number of the question.
    waiting: HashMap<u64, AskedOf>,
}

/// The project or workspace that a file is in, by its top: the nearest folder with a manifest, and the workspace of that.
fn project_of(file: &Path) -> Option<PathBuf> {
    let folder = file.ancestors().skip(1).find(|d| [MANIFEST_FILE, WORKSPACE_FILE].iter().any(|name| d.join(name).is_file()))?;
    // A project that its workspace does not list is refused: `rack check` in its folder says how.
    Some(rack_project::locate(folder).map_or_else(|_| folder.to_path_buf(), |p| p.top))
}

/// The file at a project's top that takes what has no place in a source.
fn manifest(top: &Path) -> PathBuf {
    let workspace = top.join(WORKSPACE_FILE);
    if workspace.is_file() { workspace } else { top.join(MANIFEST_FILE) }
}

/// The folders of a workspace's members, by their names. All of it when they cannot be told.
fn folders(top: &Path, names: &[String]) -> Vec<PathBuf> {
    if names.is_empty() {
        return Vec::new();
    }
    let members = goals::members(top);
    if members.is_empty() { vec![top.to_path_buf()] } else { members.into_iter().filter(|m| names.contains(&m.name)).map(|m| m.lies.dir).collect() }
}

fn stamp(path: &Path) -> Option<(SystemTime, u64)> {
    fs::metadata(path).ok().and_then(|m| Some((m.modified().ok()?, m.len())))
}

fn error(id: Value, code: i32, message: impl Into<String>) -> Value {
    json!({"jsonrpc": "2.0", "id": id, "error": {"code": code, "message": message.into()}})
}

fn answer(id: Value, result: Value) -> Value {
    json!({"jsonrpc": "2.0", "id": id, "result": result})
}

/// Serves an editor until it says `exit` or closes its side. Whether it had said `shutdown`, as the protocol asks.
pub fn serve(setup: Setup, input: impl BufRead + Send + 'static, out: impl Write) -> io::Result<bool> {
    let (events, happens) = channel();
    let from_editor = events.clone();
    std::thread::spawn(move || {
        let mut input = input;
        let end = loop {
            match wire::read(&mut input) {
                Ok(Some(m)) => {
                    if from_editor.send(Event::Editor(m)).is_err() {
                        return;
                    }
                }
                Ok(None) => break Ok(()),
                Err(e) => break Err(e),
            }
        };
        let _ = from_editor.send(Event::Gone(end));
    });
    let (rack, says) = (setup.program.clone(), events.clone());
    let start = move |at: &At| Command::new(&rack).args(["lsp", "--types"]).args(at.bin.iter().flat_map(|bin| ["--bin", bin])).current_dir(&at.folder).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn();
    let programs = Programs::new(Box::new(start), std::sync::Arc::new(move |n, said| drop(says.send(Event::Types(n, said)))));
    let mut s = Server { setup, out, events, docs: BTreeMap::new(), projects: BTreeMap::new(), initialized: false, shut: false, can: Can::default(), writes: HashMap::new(), next: 0, started: 0, libraries: Libraries::default(), names: BTreeMap::new(), programs, waiting: HashMap::new() };
    let served = s.run(&happens);
    s.end();
    served
}

impl<W: Write> Server<W> {
    fn run(&mut self, happens: &Receiver<Event>) -> io::Result<bool> {
        loop {
            if (self.setup.stop)() {
                return Ok(self.shut);
            }
            // An answer that is late is no longer waited for, however much else happens.
            let now = Instant::now();
            let settled = self.programs.look(now);
            self.settle(settled)?;
            let wait = self.programs.next_look().map_or(LOOK_EVERY, |at| at.saturating_duration_since(now).min(LOOK_EVERY));
            match happens.recv_timeout(wait) {
                Ok(Event::Editor(m)) if m["method"] == "exit" => return Ok(self.shut),
                Ok(Event::Editor(m)) => self.editor(m)?,
                Ok(Event::Gone(end)) => return end.map(|()| self.shut),
                Ok(Event::Record(top, record)) => self.record(&top, record)?,
                Ok(Event::CheckEnded(top)) => self.check_ended(&top)?,
                Ok(Event::Antt(top, number, m)) => self.antt_said(&top, number, m)?,
                Ok(Event::AnttEnded(top, number, why)) => self.antt_ended(&top, number, &why)?,
                Ok(Event::Types(number, said)) => {
                    let settled = self.programs.heard(Instant::now(), number, said);
                    self.settle(settled)?;
                }
                Err(RecvTimeoutError::Timeout) => self.look()?,
                Err(RecvTimeoutError::Disconnected) => return Ok(self.shut),
            }
        }
    }

    /// Ends what it started. AnTT ends with its stdin, and a check is cancelled as Ctrl-C does it.
    fn end(&mut self) {
        self.programs.stop();
        for p in self.projects.values_mut() {
            p.antt = None;
            if let Some(mut child) = p.child.take() {
                interrupt(&child);
                let _ = child.wait();
            }
        }
    }

    fn send(&mut self, m: &Value) -> io::Result<()> {
        wire::write(&mut self.out, m)
    }

    fn notify(&mut self, method: &str, params: Value) -> io::Result<()> {
        self.send(&json!({"jsonrpc": "2.0", "method": method, "params": params}))
    }

    /// Asks the editor for something, and gives the request's id.
    fn request(&mut self, method: &str, params: Value) -> io::Result<String> {
        self.next += 1;
        let id = format!("rack-{}", self.next);
        self.send(&json!({"jsonrpc": "2.0", "id": id, "method": method, "params": params}))?;
        Ok(id)
    }

    fn editor(&mut self, m: Value) -> io::Result<()> {
        let Some(method) = m["method"].as_str().map(str::to_string) else { return self.answered(&m) };
        if method == "$/cancelRequest" {
            let id = &m["params"]["id"];
            return self.comes(Comes::Cancel, |a| a.id == *id);
        }
        match m.get("id").cloned() {
            Some(id) => self.asked(&method, id, m),
            None if self.initialized => self.told(&method, &m["params"]),
            None => Ok(()),
        }
    }

    fn asked(&mut self, method: &str, id: Value, m: Value) -> io::Result<()> {
        match method {
            _ if self.shut => self.send(&error(id, INVALID_REQUEST, "rack lsp was shut down")),
            "initialize" if !self.initialized => {
                self.initialized = true;
                let can = &m["params"]["capabilities"];
                let edits = &can["workspace"]["workspaceEdit"];
                let resources = edits["resourceOperations"].as_array();
                let entries = &can["textDocument"]["completion"]["completionItem"];
                self.can = Can {
                    progress: can["window"]["workDoneProgress"] == true,
                    registers: can["textDocument"]["formatting"]["dynamicRegistration"] == true,
                    // An editor that makes files knows the form of edit that names a version.
                    edit: can["workspace"]["applyEdit"] == true && (edits["documentChanges"] == true || resources.is_some_and(|r| !r.is_empty())),
                    create: resources.is_some_and(|r| r.iter().any(|r| r == "create")),
                    show: can["window"]["showDocument"]["support"] == true,
                    goals: can["experimental"]["rackGoals"] == true,
                    markdown: can["textDocument"]["hover"]["contentFormat"].as_array().is_some_and(|f| f.iter().any(|f| f == "markdown")),
                    offers_markdown: entries["documentationFormat"].as_array().is_some_and(|f| f.iter().any(|f| f == "markdown")),
                    takes: Takes { insert_replace: entries["insertReplaceSupport"] == true, details: entries["labelDetailsSupport"] == true },
                };
                let mut capabilities = json!({
                    "positionEncoding": "utf-16",
                    "textDocumentSync": {"openClose": true, "change": 1, "save": true},
                    "hoverProvider": true,
                    "definitionProvider": true,
                    "completionProvider": {"triggerCharacters": [".", ":"], "resolveProvider": true, "completionItem": {"labelDetailsSupport": true}},
                    "semanticTokensProvider": {"legend": {"tokenTypes": TOKENS, "tokenModifiers": []}, "full": true},
                    "implementationProvider": true,
                    "declarationProvider": true,
                    "experimental": {"rackGoals": true},
                });
                if self.can.edit {
                    capabilities["codeActionProvider"] = json!({"codeActionKinds": ["quickfix"]});
                    capabilities["executeCommandProvider"] = json!({"commands": [START_PROOF]});
                }
                // Only .antt files are formatted; an editor that cannot be told so gets no change for the others.
                if !self.can.registers {
                    capabilities["documentFormattingProvider"] = true.into();
                }
                let version = self.setup.version;
                self.send(&answer(id, json!({"capabilities": capabilities, "serverInfo": {"name": "rack", "version": version}})))
            }
            "initialize" => self.send(&error(id, INVALID_REQUEST, "initialize was already received")),
            _ if !self.initialized => self.send(&error(id, NOT_INITIALIZED, "initialize comes first")),
            "shutdown" => {
                self.shut = true;
                self.send(&answer(id, Value::Null))
            }
            "textDocument/hover" | "textDocument/definition" if self.is_rattle(&m["params"]) => {
                self.at_name(id, m["params"].clone(), if method == "textDocument/hover" { Wanted::Hover } else { Wanted::Definition })
            }
            "textDocument/completion" if self.is_rattle(&m["params"]) => self.names_for(id, m["params"].clone()),
            // AnTT's own names are not offered.
            "textDocument/completion" => self.send(&answer(id, Value::Null)),
            "completionItem/resolve" => {
                let item = self.resolved(m["params"].clone())?;
                self.send(&answer(id, item))
            }
            "textDocument/hover" | "textDocument/definition" | "textDocument/formatting" | "textDocument/semanticTokens/full" => {
                let doc = m["params"]["textDocument"]["uri"].as_str().and_then(|u| self.docs.get(u));
                let antt = doc.filter(|d| d.antt()).and_then(|d| d.project.as_ref()).and_then(|top| self.projects.get_mut(top)).and_then(|p| p.antt.as_mut());
                match antt {
                    Some(a) => {
                        a.next += 1;
                        a.asked.insert(a.next, Asked { id, method: method.into() });
                        let _ = a.to.send(json!({"jsonrpc": "2.0", "id": a.next, "method": method, "params": m["params"]}));
                        Ok(())
                    }
                    None => self.send(&answer(id, Value::Null)),
                }
            }
            "rack/goals" => {
                let v = self.goals_at(&m["params"]);
                self.send(&answer(id, v))
            }
            // A function is implemented by its proofs, and a proof is declared by its function.
            "textDocument/implementation" | "textDocument/declaration" => {
                let to_proofs = method == "textDocument/implementation";
                let found = self.at_place(&m["params"], |_, now, file, line, _| if to_proofs { now.proofs_at(file, line) } else { now.function_at(file, line) });
                self.send(&answer(id, found.filter(|f| !f.is_empty()).map_or(Value::Null, Value::from)))
            }
            "textDocument/codeAction" => {
                let actions = self.actions(&m["params"]);
                self.send(&answer(id, actions.into()))
            }
            "workspace/executeCommand" => self.start_proof(id, &m["params"]),
            _ => self.send(&error(id, METHOD_NOT_FOUND, format!("rack lsp has no {method}"))),
        }
    }

    fn told(&mut self, method: &str, params: &Value) -> io::Result<()> {
        let Some(uri) = params["textDocument"]["uri"].as_str().map(str::to_string) else {
            if method == "initialized" && self.can.registers {
                let only = json!({"documentSelector": [{"scheme": "file", "pattern": "**/*.antt"}]});
                return self.request("client/registerCapability", json!({"registrations": [{"id": "rack-format", "method": "textDocument/formatting", "registerOptions": only}]})).map(drop);
            }
            return Ok(());
        };
        match method {
            "textDocument/didOpen" => {
                let (Some(path), Some(text)) = (place::path_of(&uri), params["textDocument"]["text"].as_str()) else { return Ok(()) };
                let laid_out = sources::is_laid_out(&path, &self.setup.stores);
                self.docs.insert(uri.clone(), Document { project: if laid_out { None } else { project_of(&path) }, laid_out, path, text: text.into(), version: params["textDocument"]["version"].clone() });
                self.opened(&uri)
            }
            "textDocument/didChange" => {
                let text = params["contentChanges"].as_array().and_then(|c| c.last()).and_then(|c| c["text"].as_str());
                let (Some(doc), Some(text)) = (self.docs.get_mut(&uri), text) else { return Ok(()) };
                doc.text = text.into();
                doc.version = params["textDocument"]["version"].clone();
                let (antt, project) = (doc.antt(), doc.project.clone());
                self.changed(project.as_deref(), false);
                if antt {
                    self.pass_on(project.as_deref(), "textDocument/didChange", params);
                }
                Ok(())
            }
            "textDocument/didSave" => {
                let Some(doc) = self.docs.get(&uri) else { return Ok(()) };
                let Some(top) = doc.project.clone() else { return self.look() };
                goals::members(&top).iter().for_each(|m| self.programs.saved(&m.lies.dir));
                if doc.antt() {
                    // A new file is a new module, which AnTT finds only where it is laid out.
                    self.antt(&top, false)?;
                    self.pass_on(Some(&top), "textDocument/didSave", params);
                }
                self.about(&top, About::Asked)
            }
            "textDocument/didClose" => {
                let Some(doc) = self.docs.remove(&uri) else { return Ok(()) };
                self.changed(doc.project.as_deref(), true);
                if doc.antt() {
                    self.pass_on(doc.project.as_deref(), "textDocument/didClose", params);
                }
                self.publish(doc.project.as_deref(), &doc.path)
            }
            _ => Ok(()),
        }
    }

    /// Takes up a document that was opened, or whose project came to be.
    fn opened(&mut self, uri: &str) -> io::Result<()> {
        let doc = &self.docs[uri];
        let (path, antt) = (doc.path.clone(), doc.antt());
        let Some(top) = doc.project.clone() else { return self.publish(None, &path) };
        let new = !self.projects.contains_key(&top);
        let p = self.projects.entry(top.clone()).or_default();
        (p.disk, p.stale) = (None, true);
        // A check that runs read this file as it is on disk.
        if p.checks != Checks::Idle && fs::read_to_string(&path).is_ok_and(|t| t == doc.text) {
            p.read.insert(path.clone(), doc.text.clone());
        }
        if antt {
            let was = self.projects[&top].antt.as_ref().map(|a| a.number);
            self.antt(&top, true)?;
            // One that was just started has opened every document itself.
            if self.projects[&top].antt.as_ref().map(|a| a.number) == was {
                let doc = &self.docs[uri];
                let open = json!({"textDocument": {"uri": uri, "languageId": "antt", "version": 0, "text": doc.text}});
                self.pass_on(Some(&top), "textDocument/didOpen", &open);
            }
        }
        self.publish(Some(&top), &path)?;
        if new { self.about(&top, About::Asked) } else { Ok(()) }
    }

    /// Looks at what decides whether each project can be checked, and checks again those where it changed.
    fn look(&mut self) -> io::Result<()> {
        let alone: Vec<(String, PathBuf)> = self.docs.iter().filter(|(_, d)| d.project.is_none() && !d.laid_out).map(|(u, d)| (u.clone(), d.path.clone())).collect();
        for (uri, path) in alone {
            if let Some(top) = project_of(&path) {
                self.docs.get_mut(&uri).expect("it is open").project = Some(top);
                self.opened(&uri)?;
            }
        }
        for top in self.projects.keys().cloned().collect::<Vec<_>>() {
            let now = self.looked(&top);
            let p = self.projects.get_mut(&top).expect("it is known");
            if p.checks == Checks::Idle && p.looked != now {
                self.antt_again(&top)?;
                self.about(&top, About::Asked)?;
            }
        }
        Ok(())
    }

    fn looked(&self, top: &Path) -> Vec<Option<(SystemTime, u64)>> {
        [top.join(MANIFEST_FILE), top.join(WORKSPACE_FILE), top.join(LOCK_FILE), self.setup.installs.clone()].iter().map(|f| stamp(f)).collect()
    }

    fn about(&mut self, top: &Path, event: About) -> io::Result<()> {
        let Some(p) = self.projects.get_mut(top) else { return Ok(()) };
        let (checks, starts) = step(p.checks, event);
        p.checks = checks;
        if starts { self.check(top) } else { Ok(()) }
    }

    /// Starts a check of the project or workspace at `top`.
    fn check(&mut self, top: &Path) -> io::Result<()> {
        let looked = self.looked(top);
        let disk = Disk::read(&goals::members(top));
        let reads = disk.texts.clone();
        let read = self.docs.values().filter(|d| d.project.as_deref() == Some(top) && fs::read_to_string(&d.path).is_ok_and(|t| t == d.text)).map(|d| (d.path.clone(), d.text.clone())).collect();
        let mut c = Command::new(&self.setup.program);
        // Offline: a save asks the network for nothing, and downloads no toolchain.
        c.args(["--offline", "--json", "check"]).current_dir(top).stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::inherit());
        if top.join(WORKSPACE_FILE).is_file() {
            c.arg("--all");
        }
        let started = c.spawn();
        let p = self.projects.get_mut(top).expect("a check is of a known project");
        (p.looked, p.read, p.last, p.disk, p.reads, p.stale) = (looked, read, None, Some(disk), reads, true);
        let (events, at) = (self.events.clone(), top.to_path_buf());
        match started {
            Ok(mut child) => {
                let stdout = child.stdout.take().expect("its stdout is piped");
                p.child = Some(child);
                std::thread::spawn(move || {
                    for line in BufReader::new(stdout).lines().map_while(io::Result::ok) {
                        if let Ok(record) = serde_json::from_str(&line) {
                            let _ = events.send(Event::Record(at.clone(), record));
                        }
                    }
                    let _ = events.send(Event::CheckEnded(at));
                });
            }
            Err(e) => {
                let why = format!("cannot run {}: {e}", self.setup.program.display());
                p.last = Some(json!({"type": "result", "ok": false, "error": {"code": "IO", "message": why}}));
                let _ = events.send(Event::CheckEnded(at));
            }
        }
        if self.can.progress {
            let token = token(top);
            self.request("window/workDoneProgress/create", json!({"token": token}))?;
            let name = top.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
            self.notify("$/progress", json!({"token": token, "value": {"kind": "begin", "title": format!("rack check: {name}"), "cancellable": false}}))?;
        }
        self.goals_changed()
    }

    fn record(&mut self, top: &Path, record: Value) -> io::Result<()> {
        let said = match record["type"].as_str() {
            Some("result") => {
                self.projects.get_mut(top).expect("its check runs").last = Some(record);
                return Ok(());
            }
            Some("waiting") => record["for"].as_str().map(|w| format!("waiting for {w}")),
            Some("step") => record["what"].as_str().or(record["step"].as_str()).map(str::to_string),
            Some("note" | "warning") => record["message"].as_str().map(str::to_string),
            _ => None,
        };
        match said {
            Some(said) if self.can.progress => self.notify("$/progress", json!({"token": token(top), "value": {"kind": "report", "message": said}})),
            _ => Ok(()),
        }
    }

    fn check_ended(&mut self, top: &Path) -> io::Result<()> {
        if self.can.progress {
            self.notify("$/progress", json!({"token": token(top), "value": {"kind": "end"}}))?;
        }
        let p = self.projects.get_mut(top).expect("its check ran");
        let ended = p.child.take().map(|mut c| c.wait());
        let (record, verdict) = match p.last.take() {
            Some(record) => {
                let verdict = marks::read(&record, top, &manifest(top));
                (record, verdict)
            }
            None => {
                let how = ended.and_then(Result::ok).map_or("in an unknown way".to_string(), |s| s.to_string());
                (Value::Null, Verdict::not_checked("INTERNAL", format!("`rack check` ended without an answer ({how}): run it in a terminal to see more")))
            }
        };
        let notice = verdict.notice.as_ref().map(|(_, why)| why.clone()).unwrap_or_default();
        let checked = Checked::new(&record, top, verdict.answer, notice, folders(top, &verdict.unreached), goals::members(top), std::mem::take(&mut p.reads));
        // It may have prepared what a crate's names are read with.
        goals::members(top).iter().for_each(|m| self.programs.checked(&m.lies.dir));
        let left = self.show(top, verdict)?;
        let p = self.projects.get_mut(top).expect("its check ran");
        p.goals.take(checked, left);
        self.about(top, About::Ended)?;
        self.goals_changed()
    }

    /// Tells the panel that its answer may be another.
    fn goals_changed(&mut self) -> io::Result<()> {
        if self.can.goals { self.notify("rack/goalsChanged", json!({})) } else { Ok(()) }
    }

    /// Notes that a project's sources changed: a text that is open, or `on_disk` any of them.
    fn changed(&mut self, top: Option<&Path>, on_disk: bool) {
        if let Some(p) = top.and_then(|t| self.projects.get_mut(t)) {
            p.stale = true;
            if on_disk {
                p.disk = None;
            }
        }
    }

    /// Asks about a line, from 1, of a document that is open, with its project as it is now and whether it is being checked.
    /// `None` for a document of no project.
    fn at_place<T>(&mut self, params: &Value, ask: impl FnOnce(&mut Goals, &Now, &Path, usize, bool) -> T) -> Option<T> {
        let doc = self.docs.get(params["textDocument"]["uri"].as_str()?)?;
        let (file, top) = (doc.path.clone(), doc.project.clone()?);
        let at = if params["range"].is_object() { &params["range"]["start"] } else { &params["position"] };
        let line = at["line"].as_u64()? as usize + 1;
        self.now(&top);
        let p = self.projects.get_mut(&top)?;
        Some(ask(&mut p.goals, p.now.as_ref()?, &file, line, p.checks != Checks::Idle))
    }

    /// Has a project's sources read again if one was written since: no editor tells of a file that it does not have open.
    fn look_at_disk(&mut self, top: &Path) {
        if let Some(p) = self.projects.get_mut(top)
            && p.disk.as_ref().is_some_and(|d| !d.is_current(&goals::members(top)))
        {
            (p.disk, p.stale) = (None, true);
        }
    }

    /// Reads a project's sources as the editor has them, unless nothing changed since it last did.
    fn now(&mut self, top: &Path) {
        let Some(p) = self.projects.get_mut(top) else { return };
        if p.now.is_none() || p.stale {
            let members = goals::members(top);
            let open = self.docs.values().filter(|d| d.project.as_deref() == Some(top)).map(|d| (d.path.clone(), d.text.as_str().into())).collect();
            let disk = p.disk.get_or_insert_with(|| Disk::read(&members));
            p.now = Some(Now::new(members, &disk.texts, &open, p.now.take()));
            p.stale = false;
        }
    }

    fn is_rattle(&self, params: &Value) -> bool {
        let doc = params["textDocument"]["uri"].as_str().and_then(|u| self.docs.get(u));
        doc.is_some_and(|d| d.path.extension().is_some_and(|e| e == "rt" || e == "rs"))
    }

    /// Answers what is at a place of a Rattle file: what to show of it, or where it is declared. Where only the types say it, that comes once the
    /// toolchain's rattle-names has answered.
    fn at_name(&mut self, id: Value, params: Value, wanted: Wanted) -> io::Result<()> {
        if let Some((.., top, true)) = self.place_at(&params) {
            self.look_at_disk(&top);
        }
        // Where a name settled by the source is declared, no type is needed for.
        let settled = self.led(&params)?;
        let mut coming = false;
        if wanted == Wanted::Hover || !settled {
            match self.ask_types(&params, wanted)? {
                Asks::Waits(number, asked) => {
                    self.waiting.insert(number, AskedOf { id, ..*asked });
                    return Ok(());
                }
                Asks::NotYet => coming = true,
                Asks::No => {}
            }
        }
        let found = self.told_of(&params, wanted, None, coming)?;
        self.send(&answer(id, found))
    }

    /// Answers which names can stand at a place where one is being typed, once the toolchain's rattle-names has listed them, or at once by the source
    /// alone. A list that is still waited for in the same document is of no use any more.
    fn names_for(&mut self, id: Value, params: Value) -> io::Result<()> {
        let uri = params["textDocument"]["uri"].clone();
        self.comes(Comes::NewerList, |a| a.params["textDocument"]["uri"] == uri)?;
        let Some((_, text, byte, top, own)) = self.place_at(&params) else { return self.send(&answer(id, Value::Null)) };
        if offer::cannot_begin(&text, byte, params["context"]["triggerCharacter"].as_str()) {
            return self.send(&answer(id, offer::nothing_yet()));
        }
        if own {
            self.look_at_disk(&top);
        }
        // The program looks for names while the source's are read here.
        let asked = self.ask_types(&params, Wanted::Names)?;
        self.led(&params)?;
        if let Asks::Waits(number, asked) = asked {
            self.waiting.insert(number, AskedOf { id, ..*asked });
            return Ok(());
        }
        let found = self.told_of(&params, Wanted::Names, None, false)?;
        self.send(&answer(id, found))
    }

    /// A name that was offered, with its documentation and contract.
    fn resolved(&mut self, item: Value) -> io::Result<Value> {
        let params = json!({"textDocument": {"uri": item["data"]["uri"]}, "position": {"line": 0, "character": 0}});
        let Some((.., of, _)) = self.place_at(&params) else { return Ok(item) };
        self.led(&params)?;
        Ok(match self.names.get(&of) {
            Some(names) => offer::resolved(names, item, self.can.offers_markdown),
            None => item,
        })
    }

    /// Tells what comes to the requests that wait and that it `is` for.
    fn comes(&mut self, what: Comes, is: impl Fn(&AskedOf) -> bool) -> io::Result<()> {
        let mut replies = Vec::new();
        for a in self.waiting.values_mut().filter(|a| is(a)) {
            let (wait, reply) = decide::turn(a.wanted.asked(), a.wait, what);
            a.wait = wait;
            match reply {
                Reply::EmptyList => replies.push(answer(a.id.clone(), offer::nothing_yet())),
                Reply::Cancelled => replies.push(error(a.id.clone(), REQUEST_CANCELLED, "the editor cancelled it")),
                Reply::Nothing | Reply::Found => {}
            }
        }
        replies.iter().try_for_each(|r| self.send(r))
    }

    /// The file, text, byte and project of a place in a Rattle file that is open. One that rack laid out is of no project of its own.
    fn place_at(&self, params: &Value) -> Option<(PathBuf, String, usize, PathBuf, bool)> {
        let doc = self.docs.get(params["textDocument"]["uri"].as_str()?)?;
        let at = &params["position"];
        let byte = place::byte_of(&doc.text, at["line"].as_u64()? as usize, at["character"].as_u64()? as usize)?;
        let of = match (&doc.project, doc.laid_out) {
            (Some(top), _) => top.clone(),
            (None, true) => match sources::laid_out_for(&doc.path, &self.setup.stores, self.projects.keys()) {
                Some(top) => top,
                None => self.setup.stores.toolchains.join(sources::toolchain_of(&doc.path, &self.setup.stores)?),
            },
            (None, false) => return None,
        };
        Some((doc.path.clone(), doc.text.clone(), byte, of, doc.project.is_some()))
    }

    /// Whether the source alone settles what is at a place, after what the names lead to is read as the sources are now.
    fn led(&mut self, params: &Value) -> io::Result<bool> {
        let Some((file, text, byte, of, _)) = self.place_at(params) else { return Ok(false) };
        for why in self.read_names(&of) {
            self.log(&format!("What names lead to in {} is known in part: {why}", of.display()))?;
        }
        Ok(self.names.get(&of).is_some_and(|n| n.at(&file, &text, byte).is_some()))
    }

    /// The crate of a file of an open project with its files and a digest of what it is compiled with: the project's lock, and the
    /// last run of the crate's build script.
    fn crate_of(&mut self, top: &Path, file: &Path) -> Option<(goals::Member, Files, String)> {
        self.now(top);
        let now = self.projects.get(top)?.now.as_ref()?;
        let m = now.members.iter().find(|m| m.lies.is_source(file))?;
        let files = now.texts.iter().filter(|(p, _)| m.lies.is_source(p)).filter(|(p, _)| p.extension().is_some_and(|e| e == "rt" || e == "rs"));
        let files = files.filter_map(|(p, t)| Some((m.lies.holds(p)?, std::sync::Arc::from(&**t)))).collect();
        let mut with = fs::read(top.join(LOCK_FILE)).ok()?;
        if m.folder.join(rack_project::SCRIPT_FILE).exists() {
            with.extend(fs::read(rack_workflow::script_record(&self.setup.stores.homes.of(top).ok()?, &m.package)).unwrap_or_default());
        }
        Some((m.clone(), files, rack_project::sha256(&with)))
    }

    /// Has the toolchain's program say what is at a place, where it may be asked.
    fn ask_types(&mut self, params: &Value, wanted: Wanted) -> io::Result<Asks> {
        let Some((file, text, byte, top, true)) = self.place_at(params) else { return Ok(Asks::No) };
        let Some((m, files, lock)) = self.crate_of(&top, &file) else { return Ok(Asks::No) };
        let Some(path) = m.lies.holds(&file).filter(|p| files.contains_key(p)) else { return Ok(Asks::No) };
        let checking = self.projects.get(&top).is_some_and(|p| p.checks != Checks::Idle);
        let at = At { dir: m.lies.dir, folder: m.folder, bin: m.program.then_some(m.asked) };
        let version = params["textDocument"]["uri"].as_str().and_then(|u| self.docs.get(u)).and_then(|d| d.version.as_i64()).unwrap_or(0);
        let mut settled = Vec::new();
        let toolchain = rack_project::read_lock(&top).ok().flatten().map(|(l, _)| l.toolchain_id);
        let lacks = toolchain.as_deref().filter(|id| self.libraries.lacks_types(id, &self.setup.stores));
        let put = self.programs.ask(Instant::now(), &at, With { lock: &lock, lacks }, &files, &path, version, byte, wanted.about(), checking, &mut settled);
        self.settle(settled)?;
        Ok(match put {
            Put::Asked(n) => Asks::Waits(n, Box::new(AskedOf { id: Value::Null, params: params.clone(), wanted, wait: Wait::Waits, text, dir: at.dir, files, lock })),
            Put::NotYet => Asks::NotYet,
            Put::No => Asks::No,
        })
    }

    /// Answers the editor what waited for rattle-names, and logs what is said of it.
    fn settle(&mut self, settled: Vec<Settled>) -> io::Result<()> {
        for line in self.programs.log() {
            self.log(&line)?;
        }
        for (number, given) in settled {
            let Some(asked) = self.waiting.remove(&number) else { continue };
            if decide::turn(asked.wanted.asked(), asked.wait, Comes::Answer).1 == Reply::Found {
                let found = self.told_of(&asked.params, asked.wanted, Some((given.as_ref(), &asked)), given == Some(Told::NotYet))?;
                self.send(&answer(asked.id, found))?;
            }
        }
        Ok(())
    }

    /// What to show of a place, where what is there is declared, or which names can stand there: by the names alone or with what rattle-names answered of
    /// it. Null where neither says. `given` has what was asked, and the answer if one came; `coming` says that it is asked later.
    fn told_of(&mut self, params: &Value, wanted: Wanted, given: Option<(Option<&Told>, &AskedOf)>, coming: bool) -> io::Result<Value> {
        self.led(params)?;
        let Some((file, text, byte, of, _)) = self.place_at(params) else { return Ok(Value::Null) };
        // The place is one of the text that it was asked of, whether or not an answer came.
        if given.is_some_and(|(_, asked)| asked.text != text) {
            return Ok(if wanted == Wanted::Names { offer::nothing_yet() } else { Value::Null });
        }
        let now = given.and_then(|_| self.crate_of(&of, &file));
        let Some(names) = self.names.get(&of) else { return Ok(Value::Null) };
        let fits = given.zip(now.as_ref()).is_some_and(|((_, asked), (_, _, lock))| asked.lock == *lock);
        let current = given.zip(now.as_ref()).is_some_and(|((_, asked), (m, files, _))| asked.dir == m.lies.dir && asked.files == *files);
        let told = given.and_then(|(a, _)| a);
        if wanted == Wanted::Names {
            let answer = told.and_then(|t| if let Told::List(l) = t { Some(l) } else { None });
            let uri = params["textDocument"]["uri"].as_str().unwrap_or("");
            return Ok(Typed { names, uri, file: &file, text: &text, byte, answer, fits, current }.list(self.can.takes));
        }
        let answer = told.and_then(|t| if let Told::Place(a) = t { Some(a) } else { None });
        let place = Place { names, file: &file, text: &text, led: names.at(&file, &text, byte), answer, fits, current, coming: coming && place::is_name(&text, byte) };
        let (found, line) = (if wanted == Wanted::Hover { place.hover(self.can.markdown) } else { place.definition() }, place.disagreement());
        if let Some(line) = line {
            self.log(&line)?;
        }
        Ok(found)
    }

    /// Has what the names of a project lead to as its sources are now, or those of a toolchain's library, and gives what is newly missing of it.
    fn read_names(&mut self, of: &Path) -> Vec<String> {
        let stores = &self.setup.stores;
        if let Ok(id) = of.strip_prefix(&stores.toolchains) {
            let id = id.to_string_lossy();
            if !self.names.contains_key(of) {
                self.names.insert(of.to_path_buf(), Names::of_library(&id, stores, &mut self.libraries));
            }
            return vec![];
        }
        self.now(of);
        let known = self.projects.get(of).and_then(|p| p.now.as_ref());
        // One that has only a can's file open is read from the disk.
        let (members, texts) = match known {
            Some(now) => (now.members.clone(), now.texts.clone()),
            None if self.names.get(of).is_some_and(Names::are_current) => return vec![],
            None => {
                let members = goals::members(of);
                let texts = goals::on_disk(&members);
                (members, texts)
            }
        };
        if self.names.get(of).is_some_and(|n| n.are_of(&members, &texts)) {
            return vec![];
        }
        let before = self.names.remove(of);
        let told = before.as_ref().map(|n| n.missing.clone()).unwrap_or_default();
        let names = Names::read(of, members, &texts, &self.setup.stores, &mut self.libraries, before);
        let missing = names.missing.iter().filter(|m| !told.contains(m)).cloned().collect();
        self.names.insert(of.to_path_buf(), names);
        missing
    }

    fn goals_at(&mut self, params: &Value) -> Value {
        let can = self.can.edit;
        let shown = self.at_place(params, |goals, now, file, line, checking| goals.panel(now, file, line, checking, can));
        shown.unwrap_or_else(|| goals::nothing("noProject", vec!["This file is in no rack project that is open.".into()], false))
    }

    /// The code actions of a place: one for each goal of its function whose proof can be started.
    fn actions(&mut self, params: &Value) -> Vec<Value> {
        let wanted = params["context"]["only"].as_array().is_none_or(|o| o.iter().any(|k| k == "" || k == "quickfix"));
        if !self.can.edit || !wanted {
            return vec![];
        }
        let startable = self.at_place(params, |goals, now, file, line, _| goals.startable(now, file, line)).unwrap_or_default();
        let action = |(file, proof): (PathBuf, String)| {
            let title = format!("Start the proof `{proof}` in {}", goals::LIBRARY);
            json!({"title": title, "kind": "quickfix", "command": {"title": title, "command": START_PROOF, "arguments": [{"uri": place::uri_of(&file), "proof": proof}]}})
        };
        startable.into_iter().map(action).collect()
    }

    /// Has the editor write the start of a proof, from what proofs/ holds at this moment, and answers once it did.
    fn start_proof(&mut self, id: Value, params: &Value) -> io::Result<()> {
        let of = &params["arguments"][0];
        let (Some(START_PROOF), Some(file), Some(proof)) = (params["command"].as_str(), of["uri"].as_str().and_then(place::path_of), of["proof"].as_str()) else {
            return self.send(&error(id, INVALID_PARAMS, format!("rack lsp has one command, {START_PROOF}, whose argument has a uri and a proof")));
        };
        if !self.can.edit {
            return self.send(&error(id, REQUEST_FAILED, "this editor does not take edits from a language server"));
        }
        let Some(top) = self.projects.keys().filter(|t| file.starts_with(t)).max_by_key(|t| t.components().count()).cloned() else {
            return self.send(&error(id, REQUEST_FAILED, format!("{} is in no rack project that is open", file.display())));
        };
        self.changed(Some(&top), true);
        self.now(&top);
        let p = &self.projects[&top];
        let now = p.now.as_ref().expect("it was just read");
        let (file, new, insertions) = match p.goals.start(now, &file, proof) {
            Starting::Refused(why) => return self.send(&error(id, REQUEST_FAILED, format!("The proof {proof} was not started: {why}."))),
            Starting::There(file, line) => {
                let text = now.texts.get(&file).map(|t| t.to_string()).unwrap_or_default();
                self.show_document(&file, &text, line)?;
                return self.send(&answer(id, Value::Null));
            }
            Starting::Write { file, new, insertions } => (file, new, insertions),
        };
        if new && !self.can.create {
            return self.send(&error(id, REQUEST_FAILED, format!("The proof {proof} was not started: {} is not there, and this editor makes no files for a language server.", goals::LIBRARY)));
        }
        let text = now.texts.get(&file).map(|t| t.to_string()).unwrap_or_default();
        let text = proofs::inserted(&text, &insertions);
        let line = proofs::Proofs::read(&text).declared.iter().find(|d| d.name == proof).map_or(1, |d| d.last as usize);
        // An open file's edit is for the very text that was read: an editor refuses it for another.
        let version = self.docs.values().find(|d| d.path == file).map_or(Value::Null, |d| d.version.clone());
        let uri = place::uri_of(&file);
        let edits: Vec<Value> = insertions.iter().map(|i| {
            let at = json!({"line": i.line, "character": i.character});
            json!({"range": {"start": at, "end": at}, "newText": i.text})
        }).collect();
        let mut changes = vec![json!({"textDocument": {"uri": uri, "version": version}, "edits": edits})];
        if new {
            changes.insert(0, json!({"kind": "create", "uri": uri, "options": {"overwrite": false, "ignoreIfExists": false}}));
        }
        let asked = self.request("workspace/applyEdit", json!({"label": format!("Start the proof {proof}"), "edit": {"documentChanges": changes}}))?;
        self.writes.insert(asked, Written { id, file, line, text });
        Ok(())
    }

    /// Takes the editor's answer to a request of this server's.
    fn answered(&mut self, m: &Value) -> io::Result<()> {
        let Some(w) = m["id"].as_str().and_then(|id| self.writes.remove(id)) else { return Ok(()) };
        if m["result"]["applied"] == true {
            self.show_document(&w.file, &w.text, w.line)?;
            return self.send(&answer(w.id, Value::Null));
        }
        let why = m["result"]["failureReason"].as_str().or(m["error"]["message"].as_str()).unwrap_or("it gave no reason");
        self.send(&error(w.id, REQUEST_FAILED, format!("The editor did not write the start of the proof: {why}")))
    }

    /// Shows a line, from 1, of a file whose text is `text`, in an editor that can be asked to.
    fn show_document(&mut self, file: &Path, text: &str, line: usize) -> io::Result<()> {
        if !self.can.show {
            return Ok(());
        }
        let range = place::range(text, line as u32, None);
        self.request("window/showDocument", json!({"uri": place::uri_of(file), "takeFocus": true, "selection": range})).map(drop)
    }

    /// Shows what a check came to, and gives the files that do not take its answer.
    fn show(&mut self, top: &Path, mut v: Verdict) -> io::Result<BTreeSet<PathBuf>> {
        let open: BTreeMap<&PathBuf, &String> = self.docs.values().filter(|d| d.project.as_deref() == Some(top)).map(|d| (&d.path, &d.text)).collect();
        let unreached = folders(top, &v.unreached);
        let p = self.projects.get_mut(top).expect("it was checked");
        let mut files: BTreeSet<PathBuf> = p.marks.keys().chain(v.faults.keys()).cloned().collect();
        files.extend(open.keys().map(|f| (*f).clone()));
        files.insert(manifest(top));
        let mut left = BTreeSet::new();
        for file in &files {
            // A file that no editor has open is as the check read it.
            let as_read = open.get(file).is_none_or(|text| p.read.get(file) == Some(text));
            let s = shown(v.answer, FileFacts { as_read, faulty: v.faults.contains_key(file), reached: !unreached.iter().any(|f| file.starts_with(f)) });
            match s.faults {
                // Of one that the check did not get to, the panel says that.
                Faults::Leave if s.notice => {}
                Faults::Leave => {
                    left.insert(file.clone());
                }
                Faults::Clear => {
                    p.marks.remove(file);
                }
                Faults::Replace => {
                    let faults = v.faults.remove(file).unwrap_or_default();
                    let text = open.get(file).map(|t| (*t).clone()).or_else(|| fs::read_to_string(file).ok()).unwrap_or_default();
                    p.marks.insert(file.clone(), marks::marks(file, &text, &faults));
                }
            }
        }
        (p.notice, p.unreached) = (v.notice, unreached);
        // Once for each reason, and again when it comes back.
        let said = p.notice.as_ref().map(|(_, why)| format!("rack cannot check {}: {why}", top.display()));
        let tell = said.clone().filter(|_| p.told != said);
        p.told = said;
        for file in files {
            self.publish(Some(top), &file)?;
        }
        if let Some(message) = tell {
            self.notify("window/showMessage", json!({"type": 1, "message": message}))?;
        }
        Ok(left)
    }

    /// Sends a file's marks: its faults, why it is not checked, and what AnTT cannot read of it.
    fn publish(&mut self, top: Option<&Path>, file: &Path) -> io::Result<()> {
        let open = self.docs.values().find(|d| d.path == file);
        let text = open.map(|d| d.text.as_str()).unwrap_or("");
        let mut all = Vec::new();
        match top.and_then(|top| Some((top, self.projects.get(top)?))) {
            Some((top, p)) => {
                all.extend(p.marks.get(file).into_iter().flatten().cloned());
                if let Some((code, why)) = &p.notice
                    && (open.is_some() || file == manifest(top))
                {
                    let mut m = marks::mark(text, 1, None, &format!("not checked: {why}"));
                    m["code"] = code.as_str().into();
                    all.push(m);
                }
                if open.is_some() && p.unreached.iter().any(|f| file.starts_with(f)) {
                    all.push(marks::mark(text, 1, None, "not checked: `rack check` ended at the errors of another member of the workspace. Mend those first."));
                }
                if open.is_some_and(Document::antt) {
                    all.extend(layout::written(text).into_iter().map(|w| {
                        let mut m = marks::mark(text, w.line, None, &format!("AnTT's server cannot read {}, which the compiler writes: what rests on it has no hover or definition here. `rack check` reads it.", w.module));
                        m["severity"] = 3.into();
                        m
                    }));
                }
            }
            None if open.is_some_and(|d| !d.laid_out) => {
                let mut m = marks::mark(text, 1, None, "not checked: this file is in no rack project. `rack init` makes one, in a folder with a rack.toml.");
                m["severity"] = 2.into();
                all.push(m);
            }
            None => {}
        }
        self.notify("textDocument/publishDiagnostics", json!({"uri": place::uri_of(file), "diagnostics": all}))
    }

    /// Tells a project's AnTT what the editor told of a document.
    fn pass_on(&mut self, top: Option<&Path>, method: &str, params: &Value) {
        if let Some(a) = top.and_then(|t| self.projects.get(t)).and_then(|p| p.antt.as_ref()) {
            let _ = a.to.send(json!({"jsonrpc": "2.0", "method": method, "params": params}));
        }
    }

    /// The .antt files of a project or workspace, by which AnTT is laid out.
    fn antt_files(top: &Path) -> BTreeSet<PathBuf> {
        goals::members(top).iter().flat_map(|m| layout::antt_files(&m.lies.dir).unwrap_or_default().into_iter().map(|f| m.lies.dir.join(f))).collect()
    }

    /// Has AnTT's server run for a project, laid out with the files there are. One that ended is started again when a file
    /// is opened (`anew`), and else only when something changed.
    fn antt(&mut self, top: &Path, anew: bool) -> io::Result<()> {
        let files = Self::antt_files(top);
        match &self.projects[top].antt {
            Some(a) if a.files == files => Ok(()),
            None if !anew => Ok(()),
            _ => self.start_antt(top, files),
        }
    }

    /// Starts a project's AnTT again, if it has .antt files open: its lock or toolchain is another.
    fn antt_again(&mut self, top: &Path) -> io::Result<()> {
        if !self.docs.values().any(|d| d.antt() && d.project.as_deref() == Some(top)) {
            return Ok(());
        }
        self.start_antt(top, Self::antt_files(top))
    }

    fn start_antt(&mut self, top: &Path, files: BTreeSet<PathBuf>) -> io::Result<()> {
        self.stop_antt(top)?;
        let mut c = Command::new(&self.setup.program);
        c.args(["lsp", "--antt"]).current_dir(top).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped());
        let mut child = match c.spawn() {
            Ok(child) => child,
            Err(e) => return self.log(&format!("cannot run {}: {e}", self.setup.program.display())),
        };
        self.started += 1;
        let number = self.started;
        let (to, messages) = channel::<Value>();
        let mut stdin = child.stdin.take().expect("its stdin is piped");
        // It ends when the server drops its side, and closes the pipe, with which AnTT ends, or what still reads the toolchain for it.
        std::thread::spawn(move || {
            for m in messages {
                if wire::write(&mut stdin, &m).is_err() {
                    return;
                }
            }
        });
        let stderr = child.stderr.take().expect("its stderr is piped");
        let why = std::thread::spawn(move || {
            let mut why = String::new();
            for line in BufReader::new(stderr).lines().map_while(io::Result::ok) {
                eprintln!("{line}");
                if let Some(e) = line.strip_prefix("error: ") {
                    why = e.to_string();
                }
            }
            why
        });
        let (events, at, mut stdout) = (self.events.clone(), top.to_path_buf(), BufReader::new(child.stdout.take().expect("its stdout is piped")));
        std::thread::spawn(move || {
            while let Ok(Some(m)) = wire::read(&mut stdout) {
                let _ = events.send(Event::Antt(at.clone(), number, m));
            }
            let _ = events.send(Event::AnttEnded(at, number, why.join().unwrap_or_default()));
        });
        let _ = to.send(json!({"jsonrpc": "2.0", "id": 0, "method": "initialize", "params": {"processId": null, "rootUri": null, "capabilities": {}}}));
        let _ = to.send(json!({"jsonrpc": "2.0", "method": "initialized", "params": {}}));
        for (uri, d) in self.docs.iter().filter(|(_, d)| d.antt() && d.project.as_deref() == Some(top)) {
            let _ = to.send(json!({"jsonrpc": "2.0", "method": "textDocument/didOpen", "params": {"textDocument": {"uri": uri, "languageId": "antt", "version": 0, "text": d.text}}}));
        }
        self.projects.get_mut(top).expect("it is known").antt = Some(Antt { number, child, to, asked: HashMap::new(), next: 0, legend: Vec::new(), files });
        Ok(())
    }

    /// Ends a project's AnTT, and says of what it was still asked that there is no answer.
    fn stop_antt(&mut self, top: &Path) -> io::Result<()> {
        let Some(a) = self.projects.get_mut(top).and_then(|p| p.antt.take()) else { return Ok(()) };
        drop(a.to);
        let mut child = a.child;
        std::thread::spawn(move || child.wait());
        for (_, asked) in a.asked {
            self.send(&answer(asked.id, Value::Null))?;
        }
        Ok(())
    }

    fn antt_said(&mut self, top: &Path, number: u64, mut m: Value) -> io::Result<()> {
        let Some(a) = self.projects.get_mut(top).and_then(|p| p.antt.as_mut()).filter(|a| a.number == number) else { return Ok(()) };
        let Some(id) = m["id"].as_i64() else {
            // What AnTT shows or logs is about itself.
            return if m["method"].is_string() { self.send(&m) } else { Ok(()) };
        };
        if id == 0 {
            let names = &m["result"]["capabilities"]["semanticTokensProvider"]["legend"]["tokenTypes"];
            a.legend = names.as_array().into_iter().flatten().filter_map(|n| n.as_str().map(str::to_string)).collect();
            return Ok(());
        }
        let Some(asked) = a.asked.remove(&id) else { return Ok(()) };
        if asked.method == "textDocument/semanticTokens/full" && m["result"]["data"].is_array() {
            m["result"]["data"] = in_our_legend(&m["result"]["data"], &a.legend).into();
        }
        m["id"] = asked.id;
        self.send(&m)
    }

    fn antt_ended(&mut self, top: &Path, number: u64, why: &str) -> io::Result<()> {
        let Some(p) = self.projects.get_mut(top).filter(|p| p.antt.as_ref().is_some_and(|a| a.number == number)) else { return Ok(()) };
        let mut a = p.antt.take().expect("it is this one");
        let how = a.child.wait().map(|s| s.to_string()).unwrap_or_default();
        let why = if why.is_empty() { how } else { why.to_string() };
        for (_, asked) in a.asked {
            self.send(&error(asked.id, REQUEST_FAILED, format!("AnTT's server ended: {why}")))?;
        }
        // What keeps rack from checking keeps AnTT from running, and the check tells it.
        self.log(&format!("AnTT's server for {} ended: {why}. It starts again when an .antt file is opened, or the lock or the toolchain changes.", top.display()))
    }

    fn log(&mut self, message: &str) -> io::Result<()> {
        self.notify("window/logMessage", json!({"type": 2, "message": message}))
    }
}

fn token(top: &Path) -> String {
    format!("rack-check:{}", top.display())
}

fn interrupt(child: &Child) {
    // SAFETY: the child is not waited for yet, so its process id is still its own.
    unsafe { libc::kill(child.id() as libc::pid_t, libc::SIGINT) };
}

/// Semantic tokens, five numbers each, with their kinds in this server's legend: a toolchain's AnTT has its own. A token of
/// a kind that this rack does not know is left out, and the next is counted from the one before it.
fn in_our_legend(data: &Value, legend: &[String]) -> Vec<u64> {
    let numbers: Vec<u64> = data.as_array().into_iter().flatten().filter_map(Value::as_u64).collect();
    let mut out = Vec::with_capacity(numbers.len());
    let (mut lines, mut units) = (0, 0);
    for t in numbers.as_chunks::<5>().0 {
        units = if t[0] > 0 { t[1] } else { units + t[1] };
        lines += t[0];
        let Some(kind) = legend.get(t[3] as usize).and_then(|n| TOKENS.iter().position(|o| o == n)) else { continue };
        out.extend([lines, units, t[2], kind as u64, t[4]]);
        (lines, units) = (0, 0);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tokens_are_told_in_this_racks_legend() {
        let legend: Vec<String> = ["type", "future", "keyword"].map(str::to_string).to_vec();
        // On line 1 at 2 a type; on line 3 at 4 an unknown one, at 9 a keyword; on line 3 at 12 a type.
        let data = json!([1, 2, 3, 0, 0, 2, 4, 1, 1, 0, 0, 5, 2, 2, 0, 0, 3, 1, 0, 0]);
        let kind = |n: &str| TOKENS.iter().position(|t| *t == n).unwrap() as u64;
        assert_eq!(in_our_legend(&data, &legend), [1, 2, 3, kind("type"), 0, 2, 9, 2, kind("keyword"), 0, 0, 3, 1, kind("type"), 0]);
    }
}
