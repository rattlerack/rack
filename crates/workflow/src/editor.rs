//! rack debug --dap: a program under gdb or lldb, stepped through from an editor, by the Debug Adapter Protocol.
//!
//! The editor speaks with rack alone. rack answers its first request, builds the program as rack debug does, starts the debugger's own
//! server of this protocol in the sandbox, and passes on what the two say. Three things are rack's:
//!
//! - What is launched. An editor's configuration is a file of the project, and so may be a stranger's: it gives the program's arguments and
//!   little else, and never a command, a program or a path.
//! - What the debugger is told of itself, such as to read no start-up file.
//! - Which file a source is. A file of the project's is the user's own, which the editor opens. The library's and a can's are in the
//!   sandbox alone: the editor gets a number for each, and rack answers with the text. A debugger names no other file to the editor.

use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::fs;
use std::io::{self, BufRead, PipeWriter, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use rack_bazel::{Limits, PROGRAMS_PATH, Sink};
use rack_failure::{Code, Error, Failure, Result};
use rack_progress::{Event, Listener, Progress};
use rack_transport::Cancel;
use serde_json::{Value, json};

use crate::consumer::Env;
use crate::debug::{CANS, Debugger, Made, NEWEST, PROJECT, SOURCES, STD, beside, inside, make, placed};
use crate::frozen::run_staged;
use crate::pick::Pick;
use crate::wire;

/// The first gdb, and the first LLVM's lldb-dap, that serve an editor.
const GDB: u32 = 14;
const LLVM: u32 = 18;

/// How many bytes of requests wait for the debugger at most.
const MOST_HELD: usize = wire::MAX_MESSAGE;

/// How long a debugger has to end once it has said that the session is over.
const PARTING: Duration = Duration::from_secs(5);

/// What VS Code puts into a launch request, or leaves in one, for its own use: the fields of its IConfig, and that of its extension
/// debug-server-ready, which every configuration may have.
const EDITORS_OWN: [&str; 19] = [
    "type",
    "request",
    "name",
    "presentation",
    "internalConsoleOptions",
    "preLaunchTask",
    "postDebugTask",
    "preRestartTask",
    "postRestartTask",
    "suppressMultipleSessionWarning",
    "debugServer",
    "serverReadyAction",
    "windows",
    "osx",
    "linux",
    "__configurationTarget",
    "__sessionId",
    "__restart",
    "__autoAttach",
];

/// What an editor asks to launch.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
struct Launch {
    args: Vec<String>,
    package: Option<String>,
    debugger: Option<Debugger>,
    stops: bool,
    /// To run without debugging: no breakpoint is set.
    only_runs: bool,
}

impl Launch {
    /// Reads a request's arguments. What is not known is refused by its name.
    fn read(arguments: &Value) -> std::result::Result<Launch, String> {
        let empty = serde_json::Map::new();
        let fields = match arguments {
            Value::Object(fields) => fields,
            Value::Null => &empty,
            _ => return Err("a launch request's arguments are no object".into()),
        };
        let mut l = Launch::default();
        for (field, value) in fields {
            let wants = |what: &str| format!("the launch field \"{field}\" is {what}, not {value}");
            let truth = || value.as_bool().ok_or_else(|| wants("true or false"));
            match field.as_str() {
                "args" => {
                    let words = value.as_array().and_then(|all| all.iter().map(|w| w.as_str().map(String::from)).collect::<Option<Vec<_>>>());
                    l.args = words.ok_or_else(|| wants("a list of texts"))?;
                    if l.args.iter().any(|w| w.contains('\0')) {
                        return Err(wants("a list of texts without the character 0"));
                    }
                }
                "package" => l.package = Some(value.as_str().ok_or_else(|| wants("the name of a member"))?.to_string()),
                "debugger" => l.debugger = Some(Debugger::ALL.into_iter().find(|d| value.as_str() == Some(d.name())).ok_or_else(|| wants("\"gdb\" or \"lldb\""))?),
                "stopOnEntry" => l.stops = truth()?,
                "noDebug" => l.only_runs = truth()?,
                own if EDITORS_OWN.contains(&own) => {}
                _ => return Err(format!("rack has no launch field \"{field}\": it has args, package, debugger and stopOnEntry")),
            }
        }
        Ok(l)
    }
}

/// The editor, to which rack writes. What rack's crates report goes to its debug console.
#[derive(Clone)]
pub struct Editor(Arc<Mutex<Talk>>);

struct Talk {
    to: Sink,
    /// The number of the last message. Each is rack's, whoever wrote the message.
    seq: i64,
}

fn locked<T: ?Sized>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Editor {
    pub fn new(to: Sink) -> Editor {
        Editor(Arc::new(Mutex::new(Talk { to, seq: 0 })))
    }

    pub fn progress(&self) -> Progress {
        Progress::to(self.clone())
    }

    /// That an editor is gone shows where it is read from.
    fn send(&self, mut message: Value) {
        let mut talk = locked(&self.0);
        talk.seq += 1;
        message["seq"] = talk.seq.into();
        let mut to = locked(&*talk.to);
        let _ = wire::write(&mut &mut *to, &message);
    }

    fn event(&self, event: &str, body: Value) {
        self.send(json!({"type": "event", "event": event, "body": body}));
    }

    fn says(&self, category: &str, text: &str) {
        self.event("output", json!({"category": category, "output": format!("{text}\n")}));
    }

    fn answer(&self, request: &Value, body: Value) {
        self.send(json!({"type": "response", "request_seq": request["seq"], "command": request["command"], "success": true, "body": body}));
    }

    fn refuse(&self, request: &Value, why: &str) {
        let error = json!({"id": 1, "format": why.replace('{', "(").replace('}', ")"), "showUser": true});
        self.send(json!({"type": "response", "request_seq": request["seq"], "command": request["command"], "success": false, "message": why, "body": {"error": error}}));
    }
}

impl Listener for Editor {
    fn hear(&self, event: Event) {
        match event {
            Event::Began { step } => self.says("console", &format!("{step}: started")),
            Event::Done { step, result } if result.is_empty() => self.says("console", &format!("{step}: done")),
            Event::Done { step, result } => self.says("console", &format!("{step}: done: {result}")),
            Event::Waiting { what } => self.says("console", &format!("waiting for {what}")),
            Event::Note(text) => self.says("console", &text),
            Event::Warning(text) => self.says("important", &text),
            // How far a step is would fill the console, and what failed is told whole at the end.
            Event::Working { .. } | Event::Failed { .. } | Event::About(_) | Event::Resumed | Event::Output(_) | Event::HandedOver => {}
        }
    }
}

/// The sources that the tables name, as rack staged them.
#[derive(Default)]
struct Sources {
    /// The project's folder, and its files by their paths from there. The editor has these itself.
    top: PathBuf,
    own: BTreeSet<String>,
    /// The library's and the cans' files, by the paths that they have inside, each with its text. A file's number is its place here, from 1.
    given: Vec<(String, String)>,
    numbers: BTreeMap<String, usize>,
}

impl Sources {
    fn read(top: PathBuf, staged: &Path) -> io::Result<Sources> {
        let mut own = Vec::new();
        walk(&staged.join(PROJECT), "", &mut own)?;
        let mut given = Vec::new();
        for folder in [STD, CANS] {
            let mut files = Vec::new();
            if staged.join(folder).is_dir() {
                walk(&staged.join(folder), "", &mut files)?;
            }
            for file in files {
                let text = fs::read(staged.join(folder).join(&file))?;
                given.push((format!("{}/{file}", inside(folder)), String::from_utf8_lossy(&text).into_owned()));
            }
        }
        let numbers = given.iter().enumerate().map(|(i, (path, _))| (path.clone(), i + 1)).collect();
        Ok(Sources { top, own: own.into_iter().collect(), given, numbers })
    }

    /// The file of a number that rack gave.
    fn of(&self, number: i64) -> Option<&(String, String)> {
        self.given.get(usize::try_from(number).ok()?.checked_sub(1)?)
    }

    /// A source as the editor is told of it, from what the debugger says.
    fn shown(&self, source: &Value) -> Value {
        let path = source["path"].as_str().unwrap_or_default();
        let name = |path: &str| path.rsplit('/').next().unwrap_or_default().to_string();
        if Path::new(path).strip_prefix(&self.top).is_ok_and(|rest| rest.to_str().is_some_and(|rest| self.own.contains(rest))) {
            return json!({"name": name(path), "path": path});
        }
        match self.numbers.get(path) {
            Some(number) => json!({"name": name(path), "path": path, "sourceReference": number}),
            // The system's, whose text nobody here has.
            None => json!({"name": source["name"].as_str().map_or_else(|| name(path), name), "presentationHint": "deemphasize"}),
        }
    }

    /// Puts what the editor may be told of each source into a message of the debugger's.
    fn show(&self, message: &mut Value) {
        match message {
            Value::Object(fields) => {
                for (field, value) in fields {
                    match (field.as_str(), value) {
                        ("source", source @ Value::Object(_)) => *source = self.shown(source),
                        ("sources", Value::Array(sources)) => sources.iter_mut().for_each(|s| *s = self.shown(s)),
                        (_, value) => self.show(value),
                    }
                }
            }
            Value::Array(all) => all.iter_mut().for_each(|v| self.show(v)),
            _ => {}
        }
    }

    /// A request's source as the debugger knows it: by its path alone.
    fn found(&self, source: &Value) -> std::result::Result<Value, String> {
        let path = match source["sourceReference"].as_i64() {
            None | Some(0) => {
                let path = source["path"].as_str().ok_or("a source has neither a path nor a sourceReference")?;
                // The tables name a file by its folder's own path, and the editor may have come there by a link.
                fs::canonicalize(path).ok().and_then(|p| p.to_str().map(String::from)).unwrap_or_else(|| path.to_string())
            }
            Some(number) => self.of(number).ok_or_else(|| format!("rack gave out no sourceReference {number}"))?.0.clone(),
        };
        Ok(json!({"path": path}))
    }
}

/// The files below a folder, by their paths from it.
fn walk(folder: &Path, from: &str, all: &mut Vec<String>) -> io::Result<()> {
    let mut entries: Vec<_> = fs::read_dir(folder)?.collect::<io::Result<_>>()?;
    entries.sort_by_key(fs::DirEntry::file_name);
    for entry in entries {
        let name = format!("{from}{}", entry.file_name().to_string_lossy());
        if entry.file_type()?.is_dir() {
            walk(&entry.path(), &format!("{name}/"), all)?;
        } else {
            all.push(name);
        }
    }
    Ok(())
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Phase {
    /// The editor has asked for nothing to be launched yet.
    New,
    Building,
    /// The debugger is told what it runs.
    Starting,
    /// The debugger takes the editor's requests.
    Open,
    /// The debugger has gone, or has said that it goes.
    Over,
}

struct State {
    phase: Phase,
    /// The editor's launch request, and what it asks for.
    launch: Option<(Value, Launch)>,
    /// What the debugger is asked by its launch request.
    launches: Value,
    /// The launch request has its answer.
    is_answered: bool,
    /// Rack's own messages to the debugger, and the editor's, which wait until it is open.
    own: VecDeque<Value>,
    held: VecDeque<Value>,
    held_bytes: usize,
    /// Breakpoints that rack set, by the debugger's numbers: the editor hears of none.
    unheard: BTreeSet<i64>,
    /// The editor ended the session, or is gone.
    left: bool,
    /// The debugger said goodbye.
    parted: bool,
    /// The sandbox has ended.
    ended: bool,
    /// Why rack ended the session.
    broken: Option<String>,
}

/// One session, between the editor and the debugger.
struct Link {
    editor: Editor,
    cancel: Cancel,
    state: Mutex<State>,
    changed: Condvar,
    sources: Mutex<Arc<Sources>>,
}

/// The requests that set breakpoints, each with a list of them, but for exceptions'.
const BREAKPOINTS: [&str; 5] = ["setBreakpoints", "setFunctionBreakpoints", "setInstructionBreakpoints", "setDataBreakpoints", "setExceptionBreakpoints"];

impl Link {
    fn new(editor: Editor, cancel: Cancel) -> Link {
        let state = State {
            phase: Phase::New,
            launch: None,
            launches: Value::Null,
            is_answered: false,
            own: VecDeque::new(),
            held: VecDeque::new(),
            held_bytes: 0,
            unheard: BTreeSet::new(),
            left: false,
            parted: false,
            ended: false,
            broken: None,
        };
        Link { editor, cancel, state: Mutex::new(state), changed: Condvar::new(), sources: Mutex::default() }
    }

    fn sources(&self) -> Arc<Sources> {
        locked(&self.sources).clone()
    }

    /// Ends a session that cannot go on.
    fn breaks(&self, why: String) {
        locked(&self.state).broken.get_or_insert(why);
        self.cancel.cancel();
        self.changed.notify_all();
    }

    /// Reads the editor's requests until it is gone.
    fn listen(&self, mut from: impl BufRead) {
        loop {
            match wire::read(&mut from) {
                Ok(Some(message)) => self.asked(message),
                end => {
                    if let Err(why) = end {
                        self.editor.says("important", &format!("rack cannot read what the editor sends: {why}"));
                    }
                    let mut state = locked(&self.state);
                    state.left = true;
                    if !state.parted {
                        self.cancel.cancel();
                    }
                    self.changed.notify_all();
                    return;
                }
            }
        }
    }

    /// Takes one message of the editor's.
    fn asked(&self, mut m: Value) {
        if m["type"] != "request" {
            // The debugger's own requests are refused, so an editor has nothing to answer.
            return;
        }
        let command = m["command"].as_str().unwrap_or_default().to_string();
        let mut state = locked(&self.state);
        let is_early = state.phase != Phase::Open;
        match command.as_str() {
            "initialize" => self.editor.answer(&m, capabilities()),
            "launch" if state.phase == Phase::New => match Launch::read(&m["arguments"]) {
                Ok(launch) => {
                    state.launch = Some((m, launch));
                    state.phase = Phase::Building;
                    self.changed.notify_all();
                }
                Err(why) => self.editor.refuse(&m, &why),
            },
            "launch" => self.editor.refuse(&m, "a session launches one program"),
            "attach" => self.editor.refuse(&m, "rack starts the program that it debugs, and attaches to none"),
            "disconnect" | "terminate" if is_early => {
                self.editor.answer(&m, Value::Null);
                self.leave(&mut state);
            }
            "cancel" if is_early => {
                self.editor.answer(&m, Value::Null);
                // Of what comes before the debugger is there, only the build takes time.
                let of = m["arguments"]["requestId"].as_i64();
                if state.launch.as_ref().is_some_and(|(launch, _)| of.is_none() || of == launch["seq"].as_i64()) {
                    self.leave(&mut state);
                }
            }
            _ if state.phase == Phase::Over => self.editor.refuse(&m, "the debugger has ended"),
            "source" => {
                let arguments = &m["arguments"];
                let number = [&arguments["source"]["sourceReference"], &arguments["sourceReference"]].into_iter().find_map(|n| n.as_i64().filter(|n| *n != 0));
                match number.and_then(|n| self.sources().of(n).map(|(_, text)| json!({"content": text}))) {
                    Some(body) => self.editor.answer(&m, body),
                    None => self.editor.refuse(&m, &format!("rack gave out no sourceReference {}", number.unwrap_or_default())),
                }
            }
            of if BREAKPOINTS.contains(&of) && state.launch.as_ref().is_some_and(|(_, l)| l.only_runs) => {
                let none = json!({"verified": false, "message": "the program runs without debugging"});
                let count = m["arguments"]["breakpoints"].as_array().map_or(0, Vec::len);
                self.editor.answer(&m, json!({"breakpoints": vec![none; count]}));
            }
            _ => {
                if state.held_bytes > MOST_HELD {
                    drop(state);
                    return self.breaks("the editor sent too many requests before the debugger could take them".into());
                }
                state.held_bytes += m.to_string().len();
                if state.phase == Phase::Open {
                    // What waits from before is ahead of it, and was looked at when the debugger opened.
                    if let Err(why) = self.place(&mut m) {
                        return self.editor.refuse(&m, &why);
                    }
                }
                state.held.push_back(m);
                self.changed.notify_all();
            }
        }
    }

    /// Has a request name its source as the debugger does.
    fn place(&self, m: &mut Value) -> std::result::Result<(), String> {
        match m.pointer_mut("/arguments/source") {
            Some(source) => self.sources().found(source).map(|found| *source = found),
            None => Ok(()),
        }
    }

    fn leave(&self, state: &mut State) {
        state.left = true;
        if state.phase != Phase::New && !state.ended {
            self.cancel.cancel();
        }
        self.changed.notify_all();
    }

    /// Waits for the launch request; `None` when the editor leaves without one.
    fn launched(&self) -> Option<Launch> {
        let mut state = locked(&self.state);
        loop {
            if state.left || self.cancel.is_cancelled() {
                return None;
            }
            if let Some((_, launch)) = &state.launch {
                return Some(launch.clone());
            }
            state = self.a_while(state);
        }
    }

    /// Waits for a change, or a moment: rack itself may be cancelled.
    fn a_while<'a>(&self, state: MutexGuard<'a, State>) -> MutexGuard<'a, State> {
        self.changed.wait_timeout(state, Duration::from_millis(100)).unwrap_or_else(PoisonError::into_inner).0
    }

    /// Has the debugger started: it is asked who it is first.
    fn starts(&self, sources: Sources, launches: Value) {
        *locked(&self.sources) = Arc::new(sources);
        let mut state = locked(&self.state);
        state.phase = Phase::Starting;
        state.launches = launches;
        let about = json!({"clientID": "rack", "adapterID": "rack", "pathFormat": "path", "linesStartAt1": true, "columnsStartAt1": true, "supportsVariableType": true, "supportsRunInTerminalRequest": false, "supportsStartDebuggingRequest": false, "sourceInitFile": false});
        state.own.push_back(json!({"seq": 0, "type": "request", "command": "initialize", "arguments": about}));
        self.changed.notify_all();
    }

    /// Writes to the debugger what it is to be told, until the session is over.
    fn write(&self, mut to: PipeWriter) {
        loop {
            let mut state = locked(&self.state);
            let next = loop {
                if state.phase == Phase::Over {
                    return;
                }
                if let Some(own) = state.own.pop_front() {
                    break own;
                }
                if state.phase == Phase::Open
                    && let Some(held) = state.held.pop_front() {
                        state.held_bytes = state.held_bytes.saturating_sub(held.to_string().len());
                        break held;
                    }
                state = self.changed.wait(state).unwrap_or_else(PoisonError::into_inner);
            };
            drop(state);
            if wire::write(&mut to, &next).is_err() {
                // The debugger has ended, and its end is on the way.
                return;
            }
        }
    }

    /// The debugger takes requests from here on. Each that waited names its source as the debugger does now.
    fn opens(&self, state: &mut State) {
        if state.phase != Phase::Starting {
            return;
        }
        state.phase = Phase::Open;
        let waited = std::mem::take(&mut state.held);
        state.held_bytes = 0;
        for mut m in waited {
            match self.place(&mut m) {
                Ok(()) => {
                    state.held_bytes += m.to_string().len();
                    state.held.push_back(m);
                }
                Err(why) => self.editor.refuse(&m, &why),
            }
        }
        self.changed.notify_all();
    }

    /// Takes one message of the debugger's.
    fn told(&self, mut m: Value) {
        let mut state = locked(&self.state);
        if state.phase == Phase::Over {
            // lldb-dap may crash once it has said goodbye, and tell of that at length.
            return;
        }
        let (kind, command) = (m["type"].as_str().unwrap_or_default().to_string(), m["command"].as_str().unwrap_or_default().to_string());
        match (kind.as_str(), command.as_str()) {
            ("request", _) => {
                state.own.push_back(json!({"seq": 0, "type": "response", "request_seq": m["seq"], "command": command, "success": false, "message": "rack does this for no debugger"}));
                self.changed.notify_all();
                return;
            }
            ("response", "initialize") if state.phase == Phase::Starting => {
                if m["success"] == true {
                    let launch = json!({"seq": state.launch.as_ref().map(|(m, _)| m["seq"].clone()), "type": "request", "command": "launch", "arguments": state.launches.take()});
                    state.own.push_back(launch);
                    self.changed.notify_all();
                } else {
                    drop(state);
                    self.breaks(format!("the debugger does not start a session: {}", m["message"].as_str().unwrap_or("it says no more")));
                }
                return;
            }
            ("response", "launch") => {
                state.is_answered = true;
                self.opens(&mut state);
            }
            ("response", "disconnect") if m["success"] == true => {
                state.phase = Phase::Over;
                state.parted = true;
                self.changed.notify_all();
            }
            ("event", _) if m["event"] == "initialized" => self.opens(&mut state),
            ("event", _) if m["event"] == "breakpoint" => {
                let number = m["body"]["breakpoint"]["id"].as_i64().unwrap_or(-1);
                if state.phase == Phase::Starting {
                    state.unheard.insert(number);
                }
                if state.unheard.contains(&number) {
                    return;
                }
            }
            _ => {}
        }
        drop(state);
        self.sources().show(&mut m);
        self.editor.send(m);
    }

    /// Ends a debugger that said goodbye and stays.
    fn sees_off(&self) {
        let mut state = locked(&self.state);
        while !state.parted && !state.ended {
            state = self.changed.wait(state).unwrap_or_else(PoisonError::into_inner);
        }
        let (state, _) = self.changed.wait_timeout_while(state, PARTING, |s| !s.ended).unwrap_or_else(PoisonError::into_inner);
        if !state.ended {
            self.cancel.cancel();
        }
    }

    /// The sandbox has ended, or never started.
    fn ends(&self) {
        let mut state = locked(&self.state);
        state.phase = Phase::Over;
        state.ended = true;
        self.changed.notify_all();
    }

    /// Tells the editor why the session is over, answers the requests that nobody will, and waits until the editor leaves.
    fn fails(&self, err: Error) -> Error {
        self.ends();
        let mut state = locked(&self.state);
        if state.left {
            return err;
        }
        self.editor.says("stderr", &in_words(&err));
        for m in std::mem::take(&mut state.held) {
            self.editor.refuse(&m, "the debugger has ended");
        }
        if !state.is_answered
            && let Some((request, _)) = &state.launch {
                self.editor.refuse(request, &err.to_string());
            }
        self.editor.event("terminated", Value::Null);
        while !state.left && !self.cancel.is_cancelled() {
            state = self.a_while(state);
        }
        err
    }
}

/// What rack and both debuggers can do for an editor.
fn capabilities() -> Value {
    json!({
        "supportsConfigurationDoneRequest": true,
        "supportsFunctionBreakpoints": true,
        "supportsConditionalBreakpoints": true,
        "supportsHitConditionalBreakpoints": true,
        "supportsLogPoints": true,
        "supportsEvaluateForHovers": true,
        "supportsDelayedStackTraceLoading": true,
        "supportTerminateDebuggee": true,
    })
}

/// A failure as a person reads it: what of their code failed, each on its place, and what to do.
fn in_words(err: &Error) -> String {
    let mut lines = vec![];
    for failure in &err.failures {
        if let Failure::Compiler { message, place, text, .. } = failure {
            lines.push(place.as_ref().map_or_else(|| message.clone(), |p| format!("{p}: {message}")));
            lines.extend((!text.is_empty()).then(|| text.trim_end().to_string()));
        }
    }
    lines.push(err.to_string());
    lines.extend(err.hinted().map(String::from));
    lines.join("\n")
}

/// The debugger's words, each message taken once it is whole.
struct Heard {
    link: Arc<Link>,
    /// What came of a message that is not whole.
    held: Vec<u8>,
    is_broken: bool,
}

impl Write for Heard {
    fn write(&mut self, data: &[u8]) -> io::Result<usize> {
        if self.is_broken {
            return Ok(data.len());
        }
        self.held.extend_from_slice(data);
        loop {
            match wire::take(&mut self.held) {
                Ok(Some(m)) => self.link.told(m),
                Ok(None) if self.held.len() <= wire::MAX_MESSAGE + (4 << 10) => return Ok(data.len()),
                end => {
                    let why = end.err().map_or("a message is longer than rack takes".to_string(), |e| e.to_string());
                    self.is_broken = true;
                    self.held = Vec::new();
                    self.link.breaks(format!("rack cannot read what the debugger sends: {why}"));
                    return Ok(data.len());
                }
            }
        }
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

/// What the debugger writes beside its messages.
struct Aside(Arc<Link>);

impl Write for Aside {
    fn write(&mut self, data: &[u8]) -> io::Result<usize> {
        if locked(&self.0.state).phase != Phase::Over {
            self.0.editor.event("output", json!({"category": "stderr", "output": String::from_utf8_lossy(data)}));
        }
        Ok(data.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

/// How a session from an editor is served.
pub struct Served<'a> {
    /// Finds a program of the system's by its name: [`crate::of_the_system`] but in a test.
    pub look: &'a dyn Fn(&str) -> Option<PathBuf>,
    /// A gdb's version: [`gdb_version`] but in a test.
    pub gdb: &'a dyn Fn(&Path) -> Option<u32>,
    pub limits: Limits,
}

/// Serves an editor that debugs the program frozen from its lock, confined (rack debug --dap). `e` reports to `editor`.
pub fn debug_for_editor(e: &Env, dir: &Path, offline: bool, served: &Served, editor: &Editor, from: impl BufRead + Send + 'static) -> Result<i32> {
    let link = Arc::new(Link::new(editor.clone(), e.cancel.clone()));
    let listening = link.clone();
    // It ends with the editor, for which rack does not wait once the session is over.
    std::thread::spawn(move || listening.listen(from));
    let Some(launch) = link.launched() else { return Ok(0) };
    let pick = launch.package.clone().map_or(Pick::Here, Pick::Member);
    let ready = find(launch.debugger, served).and_then(|(debugger, path)| Ok((debugger, path, make(e, dir, &pick, offline, debugger)?)));
    let ran = ready.and_then(|(debugger, path, made)| serve(e, &link, debugger, &path, made, &launch, served.limits));
    link.ends();
    let (left, parted, broken) = {
        let mut state = locked(&link.state);
        (state.left, state.parted, state.broken.take())
    };
    match ran {
        _ if parted => Ok(0),
        // The editor asked for the end, or closed its side.
        _ if left => Ok(0),
        ran => Err(link.fails(match (broken, ran) {
            (Some(why), _) => Error::new(Code::Io, why),
            (None, Err(err)) => err,
            (None, Ok(status)) => Error::new(Code::Io, format!("the debugger ended by itself, with status {status}")),
        })),
    }
}

fn serve(e: &Env, link: &Arc<Link>, debugger: Debugger, path: &str, made: Made, launch: &Launch, limits: Limits) -> Result<i32> {
    let Made { pr, sandbox, folder, shows, name } = made;
    let ready = fs::canonicalize(&pr.p.dir).and_then(|top| Sources::read(top, &folder.join(SOURCES))).and_then(|sources| Ok((sources, io::pipe()?)));
    let (sources, (typed, to)) = match ready {
        Ok(ready) => ready,
        Err(err) => {
            let _ = rack_project::remove_tree(&folder);
            pr.close()?;
            return Err(Error::wrap(Code::Io, err, "cannot start the debugger"));
        }
    };
    let (command, launches) = adapter_of(debugger, path, &name, shows, launch);
    let spec = rack_bazel::Spec {
        stdout: Some(Arc::new(Mutex::new(Heard { link: link.clone(), held: Vec::new(), is_broken: false }))),
        stderr: Some(Arc::new(Mutex::new(Aside(link.clone())))),
        ..beside(&folder, command, typed, limits)
    };
    link.starts(sources, launches);
    std::thread::scope(|threads| {
        threads.spawn(|| link.write(to));
        threads.spawn(|| link.sees_off());
        let ran = run_staged(e, pr, folder, &*sandbox, spec, &name);
        link.ends();
        ran
    })
}

/// The debugger that serves the editor, with its path: the one asked for, or gdb, or else lldb.
fn find(asked: Option<Debugger>, served: &Served) -> Result<(Debugger, String)> {
    let mut old = String::new();
    if asked != Some(Debugger::Lldb)
        && let Some(path) = (served.look)("gdb") {
            match (served.gdb)(&path) {
                Some(version) if version >= GDB => return Ok((Debugger::Gdb, path.to_string_lossy().into_owned())),
                version => old = format!(" Its gdb is {}.", version.map_or("of no version that rack can read".to_string(), |v| format!("version {v}"))),
            }
        }
    let named = std::iter::once("lldb-dap".to_string()).chain((LLVM..=NEWEST).rev().map(|v| format!("lldb-dap-{v}")));
    if asked != Some(Debugger::Gdb)
        && let Some(path) = named.into_iter().find_map(|name| (served.look)(&name)) {
            return Ok((Debugger::Lldb, path.to_string_lossy().into_owned()));
        }
    let (gdb, lldb) = (format!("gdb {GDB} or later"), format!("the lldb-dap of LLVM {LLVM} or later"));
    let wanted = match asked {
        None => format!("neither {gdb} nor {lldb}"),
        Some(Debugger::Gdb) => format!("no {gdb}"),
        Some(Debugger::Lldb) => format!("not {lldb}"),
    };
    Err(Error::new(Code::UnsupportedHost, format!("this machine has {wanted} in {PROGRAMS_PATH}, and an editor needs one.{old}")).hint("install one with the system's packages, or use `rack debug` in a terminal, which earlier ones serve too"))
}

/// The version of a gdb of the system's, as it says itself.
pub fn gdb_version(gdb: &Path) -> Option<u32> {
    let said = Command::new(gdb).args(["-nx", "--version"]).env_clear().current_dir("/").stdin(Stdio::null()).stderr(Stdio::null()).output().ok()?;
    version_in(&String::from_utf8_lossy(&said.stdout))
}

/// The version in `GNU gdb (Debian 16.3-1) 16.3`: the last word of the first line.
fn version_in(said: &str) -> Option<u32> {
    said.lines().next()?.strip_prefix("GNU gdb ")?.split_whitespace().last()?.split('.').next()?.parse().ok()
}

/// The debugger's own words to serve an editor, and what it is asked to launch: to read no start-up file and no script that a file brings,
/// to ask no server for anything, and where the program and its tables are. The sources keep the paths that the tables have.
fn adapter_of(debugger: Debugger, path: &str, name: &str, shows: bool, launch: &Launch) -> (Vec<String>, Value) {
    let (program, tables) = placed(name);
    let script = inside(&debugger.script());
    let stops = launch.stops && !launch.only_runs;
    match debugger {
        Debugger::Gdb => {
            let mut all: Vec<String> = [path, "-q", "-nx", "-i=dap", "-iex", "set auto-load off", "-iex", "set debuginfod enabled off", "-s", &tables, "-e", &program].map(String::from).into();
            if shows {
                all.extend(["-ex".into(), format!("source {script}")]);
            }
            if stops {
                all.extend(["-ex".into(), format!("tbreak {name}::main")]);
            }
            (all, json!({"args": launch.args}))
        }
        Debugger::Lldb => {
            let mut before = vec![format!("target symbols add {tables}")];
            if shows {
                before.push(format!("command script import {script}"));
            }
            if stops {
                before.push(format!("breakpoint set --one-shot true --name {name}::main"));
            }
            (vec![path.into()], json!({"program": program, "args": launch.args, "initCommands": ["settings set target.load-script-from-symbol-file false"], "preRunCommands": before}))
        }
    }
}

#[cfg(test)]
#[path = "editor_test.rs"]
mod tests;
