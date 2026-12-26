//! The server: the editor's documents, the checks of the projects they are in, and what each file shows.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::fs;
use std::io::{self, BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel};
use std::time::{Duration, SystemTime};

use rack_project::{LOCK_FILE, MANIFEST_FILE, WORKSPACE_FILE};
use serde_json::{Value, json};

use crate::decide::{Checks, Event as About, Faults, FileFacts, shown, step};
use crate::marks::{self, Verdict};
use crate::{place, wire};
use rack_workflow::modules;

/// What the server runs with.
pub struct Setup {
    /// The rack that it runs its checks with: itself.
    pub program: PathBuf,
    pub version: &'static str,
    /// The folder of the installed toolchains' records, which changes when one is installed or removed.
    pub installs: PathBuf,
    /// Whether it was told to end, as by SIGTERM.
    pub stop: Box<dyn Fn() -> bool>,
}

/// How often the files that decide whether a project can be checked are looked at: a lock is mostly written in a terminal.
const LOOK_EVERY: Duration = Duration::from_secs(1);

/// The kinds of token that AnTT colours, by the names its server gives them, which are the protocol's or AnTT's own.
const TOKENS: [&str; 18] = [
    "keyword", "comment", "number", "string", "variable", "parameter", "function", "enumMember", "type", "struct", "property", "typeParameter", "interval", "cofibration", "hole", "operator", "namespace", "macro",
];

const REQUEST_FAILED: i32 = -32803;
const METHOD_NOT_FOUND: i32 = -32601;
const INVALID_REQUEST: i32 = -32600;
const CONTENT_MODIFIED: i32 = -32801;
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
    /// What `rack fmt` answered of a Rattle file's text.
    Laid(Laying, Option<Value>),
}

/// A request to lay out a Rattle file, with the text it was made of.
struct Laying {
    id: Value,
    uri: String,
    text: String,
}

struct Document {
    path: PathBuf,
    text: String,
    /// The project or workspace it is in, by its top.
    project: Option<PathBuf>,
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
}

struct Server<W> {
    setup: Setup,
    out: W,
    events: Sender<Event>,
    docs: BTreeMap<String, Document>,
    projects: BTreeMap<PathBuf, Project>,
    initialized: bool,
    shut: bool,
    /// What the editor says that it can do.
    progress: bool,
    registers: bool,
    next: i64,
    started: u64,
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
    match rack_project::locate(top).and_then(|at| at.read()) {
        Ok(w) => names.iter().filter_map(|n| w.by_name(n)).map(|m| top.join(&m.folder)).collect(),
        Err(_) => vec![top.to_path_buf()],
    }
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
    let mut s = Server { setup, out, events, docs: BTreeMap::new(), projects: BTreeMap::new(), initialized: false, shut: false, progress: false, registers: false, next: 0, started: 0 };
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
            match happens.recv_timeout(LOOK_EVERY) {
                Ok(Event::Editor(m)) if m["method"] == "exit" => return Ok(self.shut),
                Ok(Event::Editor(m)) => self.editor(m)?,
                Ok(Event::Gone(end)) => return end.map(|()| self.shut),
                Ok(Event::Record(top, record)) => self.record(&top, record)?,
                Ok(Event::CheckEnded(top)) => self.check_ended(&top)?,
                Ok(Event::Antt(top, number, m)) => self.antt_said(&top, number, m)?,
                Ok(Event::AnttEnded(top, number, why)) => self.antt_ended(&top, number, &why)?,
                Ok(Event::Laid(laying, record)) => self.laid(laying, record)?,
                Err(RecvTimeoutError::Timeout) => self.look()?,
                Err(RecvTimeoutError::Disconnected) => return Ok(self.shut),
            }
        }
    }

    /// Ends what it started. AnTT ends with its stdin, and a check is cancelled as Ctrl-C does it.
    fn end(&mut self) {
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

    /// Asks the editor for something whose answer changes nothing here.
    fn request(&mut self, method: &str, params: Value) -> io::Result<()> {
        self.next += 1;
        self.send(&json!({"jsonrpc": "2.0", "id": format!("rack-{}", self.next), "method": method, "params": params}))
    }

    fn editor(&mut self, m: Value) -> io::Result<()> {
        let Some(method) = m["method"].as_str().map(str::to_string) else { return Ok(()) };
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
                self.progress = can["window"]["workDoneProgress"] == true;
                self.registers = can["textDocument"]["formatting"]["dynamicRegistration"] == true;
                let mut capabilities = json!({
                    "positionEncoding": "utf-16",
                    "textDocumentSync": {"openClose": true, "change": 1, "save": true},
                    "hoverProvider": true,
                    "definitionProvider": true,
                    "semanticTokensProvider": {"legend": {"tokenTypes": TOKENS, "tokenModifiers": []}, "full": true},
                });
                // Only .rt and .antt files are formatted; an editor that cannot be told so gets no change for the others.
                if !self.registers {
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
            "textDocument/formatting" if self.rattle(&m).is_some() => self.lay_out(id, &m),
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
            _ => self.send(&error(id, METHOD_NOT_FOUND, format!("rack lsp has no {method}"))),
        }
    }

    /// The Rattle file of a project that a request is about.
    fn rattle<'a>(&'a self, m: &'a Value) -> Option<(&'a str, &'a Document)> {
        let uri = m["params"]["textDocument"]["uri"].as_str()?;
        let doc = self.docs.get(uri).filter(|d| d.project.is_some() && d.path.extension().is_some_and(|e| e == "rt"))?;
        Some((uri, doc))
    }

    /// Has `rack fmt` lay out the text of a Rattle file as the editor has it.
    fn lay_out(&mut self, id: Value, m: &Value) -> io::Result<()> {
        let (uri, doc) = self.rattle(m).expect("it is about a Rattle file");
        let laying = Laying { id, uri: uri.into(), text: doc.text.clone() };
        let mut c = Command::new(&self.setup.program);
        c.args(["--json", "fmt", "--stdin"]).arg(doc.path.file_name().unwrap_or_default()).current_dir(doc.project.as_ref().expect("it is in a project"));
        c.stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::inherit());
        let started = c.spawn();
        let events = self.events.clone();
        std::thread::spawn(move || {
            let record = started.ok().and_then(|mut child| {
                // It reads all of its stdin before it writes.
                let given = child.stdin.take().expect("its stdin is piped").write_all(laying.text.as_bytes());
                let out = child.wait_with_output().ok()?;
                given.ok()?;
                out.stdout.split(|b| *b == b'\n').filter_map(|line| serde_json::from_slice::<Value>(line).ok()).find(|r| r["type"] == "result")
            });
            let _ = events.send(Event::Laid(laying, record));
        });
        Ok(())
    }

    /// Answers a request to lay out a Rattle file. What keeps a file from it is told in the log: an editor that formats on
    /// each save would interrupt for every file that does not parse yet, and the check marks that one.
    fn laid(&mut self, l: Laying, record: Option<Value>) -> io::Result<()> {
        let record = record.unwrap_or_default();
        if self.docs.get(&l.uri).is_none_or(|d| d.text != l.text) {
            return self.send(&error(l.id, CONTENT_MODIFIED, "the file was edited meanwhile"));
        }
        let Some(text) = record["result"]["text"].as_str() else {
            let why = [&record["error"]["details"]["failures"][0]["reason"], &record["error"]["message"]].into_iter().find_map(Value::as_str).unwrap_or("`rack fmt` ended without an answer");
            self.log(&format!("{} was not laid out: {why}", l.uri))?;
            return self.send(&answer(l.id, Value::Null));
        };
        if text == l.text {
            return self.send(&answer(l.id, json!([])));
        }
        // To the start of the line after the last, wherever that is: a place past the end is the end.
        let end = l.text.split('\n').count();
        self.send(&answer(l.id, json!([{"range": {"start": {"line": 0, "character": 0}, "end": {"line": end, "character": 0}}, "newText": text}])))
    }

    fn told(&mut self, method: &str, params: &Value) -> io::Result<()> {
        let Some(uri) = params["textDocument"]["uri"].as_str().map(str::to_string) else {
            if method == "initialized" && self.registers {
                let only = json!({"documentSelector": [{"scheme": "file", "pattern": "**/*.{rt,antt}"}]});
                return self.request("client/registerCapability", json!({"registrations": [{"id": "rack-format", "method": "textDocument/formatting", "registerOptions": only}]}));
            }
            return Ok(());
        };
        match method {
            "textDocument/didOpen" => {
                let (Some(path), Some(text)) = (place::path_of(&uri), params["textDocument"]["text"].as_str()) else { return Ok(()) };
                self.docs.insert(uri.clone(), Document { project: project_of(&path), path, text: text.into() });
                self.opened(&uri)
            }
            "textDocument/didChange" => {
                let text = params["contentChanges"].as_array().and_then(|c| c.last()).and_then(|c| c["text"].as_str());
                let (Some(doc), Some(text)) = (self.docs.get_mut(&uri), text) else { return Ok(()) };
                doc.text = text.into();
                if doc.antt() {
                    let project = doc.project.clone();
                    self.pass_on(project.as_deref(), "textDocument/didChange", params);
                }
                Ok(())
            }
            "textDocument/didSave" => {
                let Some(doc) = self.docs.get(&uri) else { return Ok(()) };
                let Some(top) = doc.project.clone() else { return self.look() };
                if doc.antt() {
                    // A new file is a new module, which AnTT finds only where it is laid out.
                    self.antt(&top, false)?;
                    self.pass_on(Some(&top), "textDocument/didSave", params);
                }
                self.about(&top, About::Asked)
            }
            "textDocument/didClose" => {
                let Some(doc) = self.docs.remove(&uri) else { return Ok(()) };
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
        let alone: Vec<(String, PathBuf)> = self.docs.iter().filter(|(_, d)| d.project.is_none()).map(|(u, d)| (u.clone(), d.path.clone())).collect();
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
        let read = self.docs.values().filter(|d| d.project.as_deref() == Some(top) && fs::read_to_string(&d.path).is_ok_and(|t| t == d.text)).map(|d| (d.path.clone(), d.text.clone())).collect();
        let mut c = Command::new(&self.setup.program);
        // Offline: a save asks the network for nothing, and downloads no toolchain.
        c.args(["--offline", "--json", "check"]).current_dir(top).stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::inherit());
        if top.join(WORKSPACE_FILE).is_file() {
            c.arg("--all");
        }
        let started = c.spawn();
        let p = self.projects.get_mut(top).expect("a check is of a known project");
        (p.looked, p.read, p.last) = (looked, read, None);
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
        if self.progress {
            let token = token(top);
            self.request("window/workDoneProgress/create", json!({"token": token}))?;
            let name = top.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
            self.notify("$/progress", json!({"token": token, "value": {"kind": "begin", "title": format!("rack check: {name}"), "cancellable": false}}))?;
        }
        Ok(())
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
            Some(said) if self.progress => self.notify("$/progress", json!({"token": token(top), "value": {"kind": "report", "message": said}})),
            _ => Ok(()),
        }
    }

    fn check_ended(&mut self, top: &Path) -> io::Result<()> {
        if self.progress {
            self.notify("$/progress", json!({"token": token(top), "value": {"kind": "end"}}))?;
        }
        let p = self.projects.get_mut(top).expect("its check ran");
        let ended = p.child.take().map(|mut c| c.wait());
        let verdict = match p.last.take() {
            Some(record) => marks::read(&record, top, &manifest(top)),
            None => {
                let how = ended.and_then(Result::ok).map_or("in an unknown way".to_string(), |s| s.to_string());
                Verdict::not_checked("INTERNAL", format!("`rack check` ended without an answer ({how}): run it in a terminal to see more"))
            }
        };
        self.show(top, verdict)?;
        self.about(top, About::Ended)
    }

    /// Shows what a check came to.
    fn show(&mut self, top: &Path, mut v: Verdict) -> io::Result<()> {
        let open: BTreeMap<&PathBuf, &String> = self.docs.values().filter(|d| d.project.as_deref() == Some(top)).map(|d| (&d.path, &d.text)).collect();
        let unreached = folders(top, &v.unreached);
        let p = self.projects.get_mut(top).expect("it was checked");
        let mut files: BTreeSet<PathBuf> = p.marks.keys().chain(v.faults.keys()).cloned().collect();
        files.extend(open.keys().map(|f| (*f).clone()));
        files.insert(manifest(top));
        for file in &files {
            // A file that no editor has open is as the check read it.
            let as_read = open.get(file).is_none_or(|text| p.read.get(file) == Some(text));
            let s = shown(v.answer, FileFacts { as_read, faulty: v.faults.contains_key(file), reached: !unreached.iter().any(|f| file.starts_with(f)) });
            match s.faults {
                Faults::Leave => {}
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
        match tell {
            Some(message) => self.notify("window/showMessage", json!({"type": 1, "message": message})),
            None => Ok(()),
        }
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
                    all.extend(modules::written(text).into_iter().map(|w| {
                        let mut m = marks::mark(text, w.line, None, &format!("AnTT's server cannot read {}, which the compiler writes: what rests on it has no hover or definition here. `rack check` reads it.", w.module));
                        m["severity"] = 3.into();
                        m
                    }));
                }
            }
            None if open.is_some() => {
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
        let Ok(w) = rack_project::locate(top).and_then(|at| at.read()) else { return BTreeSet::new() };
        w.members.iter().flat_map(|m| modules::antt_files(&top.join(&m.folder)).unwrap_or_default().into_iter().map(|f| top.join(&m.folder).join(f))).collect()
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
        // It ends when the server drops its side, and closes the pipe, with which AnTT ends.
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
