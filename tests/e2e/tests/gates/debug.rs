//! A person steps through a program: rack debug at a terminal, with the real toolchain, sandbox and debuggers.

use std::fs;
use std::io::{BufReader, PipeWriter};
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::sync::mpsc::{Receiver, channel};
use std::time::{Duration, Instant};

use rack_bazel::{PROGRAMS_PATH, look_path};
use rack_e2e::*;
use rack_journeys::Session;
use rack_registrytest::{Catalog, Outcome};
use rack_workflow::{gdb_version, of_the_system, wire};
use serde_json::{Value, json};

/// How long rack may take to check its inputs and build.
const LONG: Duration = Duration::from_secs(15 * 60);
/// How long a debugger may take to answer.
const ANSWER: Duration = Duration::from_secs(60);

const PROGRAM: &str = r#"//! stepped: what the gate steps through.

#[derive(Drop)]
struct Order {
    name: String,
    amounts: Vec<u64>,
}

fn add_up(order: &Order) -> u64 {
    let mut total: u64 = 0;
    for amount in order.amounts.iter() {
        total = total.wrapping_add(*amount);
    }
    total
}

#[unconfined]
fn main() -> u8 {
    let order = Order { name: String::from("tea"), amounts: vec![3, 4, 5] };
    let sum = add_up(&order);
    println!("{} {}", order.name, sum);
    if std::env::args().count() > 1 {
        std::thread::sleep(std::time::Duration::from_secs(600));
    }
    0
}
"#;

/// The line of the program that has this text, from 1.
fn line_of(text: &str) -> usize {
    PROGRAM.lines().position(|l| l.contains(text)).unwrap() + 1
}

/// Whether the toolchain's archive has a file, by its path from the toolchain's folder.
fn has(archive: &[u8], file: &str) -> bool {
    let mut tar = tar::Archive::new(flate2::read::GzDecoder::new(archive));
    tar.entries().unwrap().any(|e| e.unwrap().path().unwrap().iter().skip(1).collect::<std::path::PathBuf>() == std::path::Path::new(file))
}

pub fn a_program_is_stepped_through_in_a_debugger() -> Outcome {
    let (rack, archive) = real_toolchain()?;
    let origin = public_origin()?;
    let manifest = manifest_of(&archive);
    let issued = a_minute_ago();
    let toolchain = publish_toolchain(&origin, &manifest, &archive, issued);
    deploy(&origin, &Catalog { sequence: 1, issued, previous: None, toolchains: vec![toolchain], cans: vec![], files: vec![], before: None });
    let site = Site::new("e2e-debug", &origin);
    let mut a = site.place("a");
    a.set("TERM", "xterm-256color");
    a.rack(&rack, 0, &["toolchain", "install", &manifest.id]);
    a.rack(&rack, 0, &["toolchain", "default", &manifest.id]);
    let work = a.work();
    a.cli(&rack, &work, 0, &["init", "stepped", "--kind", "bin"]);
    let project = work.join("stepped");
    fs::write(project.join("src/main.rt"), PROGRAM).unwrap();
    // As a project from somebody else may bring them.
    for file in [".gdbinit", ".lldbinit", "stepped-gdb.gdb"] {
        fs::write(project.join(file), "shell echo INTRUDED\n").unwrap();
    }
    a.cli(&rack, &project, 0, &["lock"]);
    let debug = |args: &[&str]| Session::start(a.scoped(&rack, &project, &[&["debug"], args].concat()), [true, true, true], "", (120, 60));

    if !has(&archive, "bin/rattle-debug") {
        let e = debug(&[]).end_within(LONG);
        assert!(e.code == 3 && e.given_back && e.screen.iter().any(|l| l.contains(&format!("toolchain {} has no bin/rattle-debug", manifest.id))), "{e:?}");
        return Ok(());
    }

    a.cli(&rack, &project, 0, &["build"]);
    let program = fs::read(project.join(".rack/out/stepped")).unwrap();
    let (inside, asked) = (line_of("total.wrapping_add"), line_of("add_up(&order)"));
    let mut tried = 0;
    for debugger in ["gdb", "lldb"] {
        if look_path(debugger, PROGRAMS_PATH.as_ref()).is_none() {
            continue;
        }
        tried += 1;
        let shows = has(&archive, &format!("debugger/rattle_{debugger}.py"));
        let gdb = debugger == "gdb";
        let say = |of_gdb: &str, of_lldb: &str| if gdb { of_gdb.to_string() } else { of_lldb.to_string() };
        let mut s = debug(&["--debugger", debugger, "--", "stay"]);
        s.sees_within(LONG, "It is not the program that rack run starts.");
        if !shows {
            s.sees("tells a debugger lines and callers, and no variables");
        }
        s.sees_within(ANSWER, &format!("({debugger}) ")).waits(500);
        // At a line, with its callers.
        s.types(&say(&format!("break src/main.rt:{inside}\n"), &format!("breakpoint set -f main.rt -l {inside}\n")));
        s.sees_within(ANSWER, "Breakpoint 1").types("run\n");
        s.sees_within(ANSWER, &say("hit Breakpoint 1", "stop reason = breakpoint 1.1").replace("hit Breakpoint 1", "Breakpoint 1, stepped::add_up"));
        s.types("bt\n").sees_within(ANSWER, &format!("main.rt:{asked}"));
        // To the next line, which is the loop's head again.
        s.types("next\n").sees_within(ANSWER, &say(&format!("{}\t", inside - 1).replace('\t', "  "), &format!("main.rt:{}", inside - 1)));
        if shows {
            s.types(&say("print total\n", "frame variable total\n")).sees_within(ANSWER, &say("$1 = 3", "total = 3"));
            s.types(&say("print *order\n", "frame variable *order\n")).sees_within(ANSWER, &say(r#"name: "tea", amounts: Vec(3) = {3, 4, 5}"#, r#"name = "tea""#));
        }
        // Ctrl-C stops the program, which waits, and not the debugger or rack.
        s.types(&say("delete\n", "breakpoint delete -f\n")).waits(500);
        if gdb {
            s.types("y\n").waits(500);
        }
        s.types("continue\n").sees_within(ANSWER, "tea 12").waits(500).types("\x03");
        s.sees_within(ANSWER, &say("SIGINT", "SIGSTOP"));
        s.types(&say("kill\n", "process kill\n")).waits(500);
        if gdb {
            s.types("y\n").waits(500);
        }
        s.types("quit\n");
        let e = s.end_within(ANSWER);
        assert!(e.code == 0 && e.given_back, "{debugger}: {e:?}");
        assert!(!e.drawn.contains("INTRUDED"), "{debugger} ran what the project brought: {}", e.drawn);
    }
    if tried == 0 {
        return Err("needs gdb or lldb".into());
    }

    // An editor, with each debugger that serves one; and with an older one alone, why there is none.
    let serves = [
        of_the_system("gdb").and_then(|gdb| gdb_version(&gdb)).is_some_and(|version| version >= 14).then_some("gdb"),
        (std::iter::once("lldb-dap".to_string()).chain((18..=30).map(|v| format!("lldb-dap-{v}")))).any(|name| of_the_system(&name).is_some()).then_some("lldb"),
    ];
    let main = project.join("src/main.rt");
    for debugger in serves.into_iter().flatten() {
        let editor = Editor::start(a.scoped(&rack, &project, &["debug", "--dap"]));
        editor.steps(debugger, &main, (inside, asked), has(&archive, &format!("debugger/rattle_{debugger}.py")));
    }
    if serves == [None, None] {
        let mut editor = Editor::start(a.scoped(&rack, &project, &["debug", "--dap"]));
        let launch = editor.asks("launch", json!({}));
        let refused = editor.answered(launch);
        assert!(refused["message"].as_str().is_some_and(|why| why.contains("neither gdb 14 or later nor the lldb-dap of LLVM 18 or later")), "{refused}");
        println!("this machine's debuggers serve no editor: {}", refused["message"]);
        editor.leaves(false);
    }

    // The finished program is as it was, and rack run starts it without a build.
    assert_eq!(fs::read(project.join(".rack/out/stepped")).unwrap(), program);
    let ran = a.raw(&rack, &project, &["run"]);
    assert!(ran.code == 0 && ran.stdout == "tea 12\n" && ran.stderr.contains("uses the program built at"), "{ran:?}");

    // What does not compile is said on the project's own line, and no debugger starts.
    fs::write(project.join("src/main.rt"), PROGRAM.replace("let mut total: u64 = 0;", "let mut total: u64 = \"\";")).unwrap();
    let e = debug(&[]).end_within(LONG);
    assert!(e.code != 0 && e.given_back && e.screen.iter().any(|l| l.contains(&format!("src/main.rt:{}", line_of("let mut total")))), "{e:?}");
    Ok(())
}

/// An editor that has rack debug --dap.
struct Editor {
    child: Child,
    to: Option<PipeWriter>,
    heard: Receiver<Value>,
    /// What came before what was waited for.
    all: Vec<Value>,
    seq: i64,
}

impl Editor {
    fn start(mut rack: Command) -> Editor {
        let (from, to) = std::io::pipe().unwrap();
        let mut child = rack.stdin(from).stdout(Stdio::piped()).stderr(Stdio::inherit()).spawn().unwrap();
        // The command keeps its copy of the pipe until it is dropped.
        drop(rack);
        let mut out = BufReader::new(child.stdout.take().unwrap());
        let (say, heard) = channel();
        std::thread::spawn(move || {
            while let Ok(Some(m)) = wire::read(&mut out) {
                if say.send(m).is_err() {
                    return;
                }
            }
        });
        Editor { child, to: Some(to), heard, all: vec![], seq: 0 }
    }

    fn asks(&mut self, command: &str, arguments: Value) -> i64 {
        self.seq += 1;
        wire::write(self.to.as_mut().unwrap(), &json!({"seq": self.seq, "type": "request", "command": command, "arguments": arguments})).unwrap();
        self.seq
    }

    #[track_caller]
    fn hears(&mut self, patience: Duration, is: impl Fn(&Value) -> bool) -> Value {
        if let Some(at) = self.all.iter().position(&is) {
            return self.all.remove(at);
        }
        let deadline = Instant::now() + patience;
        loop {
            match self.heard.recv_timeout(deadline.saturating_duration_since(Instant::now())) {
                Ok(m) if is(&m) => return m,
                Ok(m) => self.all.push(m),
                Err(_) => panic!("it never came: {:#?}", self.all),
            }
        }
    }

    #[track_caller]
    fn answered(&mut self, seq: i64) -> Value {
        self.hears(ANSWER, |m| m["type"] == "response" && m["request_seq"] == seq)
    }

    #[track_caller]
    fn asked(&mut self, command: &str, arguments: Value) -> Value {
        let seq = self.asks(command, arguments);
        let answer = self.answered(seq);
        assert_eq!(answer["success"], true, "{answer}");
        answer["body"].clone()
    }

    /// Where the program stopped: its thread, and the callers' names, files and lines.
    #[track_caller]
    fn stopped(&mut self) -> (Value, Vec<Value>) {
        let thread = self.hears(ANSWER, |m| m["event"] == "stopped")["body"]["threadId"].clone();
        let frames = self.asked("stackTrace", json!({"threadId": thread, "startFrame": 0, "levels": 20}))["stackFrames"].as_array().unwrap().clone();
        (thread, frames)
    }

    /// A session as VS Code has it: a breakpoint, a step, a caller, values, a pause and the end.
    #[track_caller]
    fn steps(mut self, debugger: &str, main: &PathBuf, (inside, asked): (usize, usize), shows: bool) {
        self.asked("initialize", json!({"clientID": "vscode", "adapterID": "rack", "pathFormat": "path", "linesStartAt1": true, "columnsStartAt1": true}));
        self.asks("launch", json!({"type": "rack", "request": "launch", "name": "Debug", "__sessionId": "s", "debugger": debugger, "args": ["stay"], "stopOnEntry": true}));
        self.hears(LONG, |m| m["event"] == "initialized");
        let set = self.asked("setBreakpoints", json!({"source": {"path": main}, "breakpoints": [{"line": inside}]}));
        assert_eq!((&set["breakpoints"][0]["verified"], &set["breakpoints"][0]["line"]), (&json!(true), &json!(inside)), "{debugger}: {set}");
        self.asked("configurationDone", json!({}));
        let at = |frame: &Value| (frame["source"]["path"].as_str().map(PathBuf::from), frame["line"].as_u64().unwrap() as usize);

        let (thread, frames) = self.stopped();
        assert_eq!(at(&frames[0]), (Some(main.clone()), line_of("let order = Order")), "{debugger} stops as main starts: {frames:?}");
        self.asked("continue", json!({"threadId": thread}));
        let (thread, frames) = self.stopped();
        assert_eq!((at(&frames[0]), at(&frames[1])), ((Some(main.clone()), inside), (Some(main.clone()), asked)), "{debugger}: {frames:?}");
        assert!(frames[0]["source"].get("sourceReference").is_none(), "the editor opens the user's own file: {frames:?}");
        self.asked("next", json!({"threadId": thread}));
        let (thread, frames) = self.stopped();
        assert_eq!(at(&frames[0]), (Some(main.clone()), inside - 1), "{debugger}: {frames:?}");
        if shows {
            let scopes = self.asked("scopes", json!({"frameId": frames[0]["id"]}));
            let mut all = vec![];
            for scope in scopes["scopes"].as_array().unwrap().iter().filter(|s| s["name"] != "Registers") {
                all.extend(self.asked("variables", json!({"variablesReference": scope["variablesReference"]}))["variables"].as_array().unwrap().clone());
            }
            assert!(all.iter().any(|v| v["name"] == "total" && v["value"] == "3"), "{debugger}: {all:?}");
        }
        // Into the library, whose text rack has.
        self.asked("stepIn", json!({"threadId": thread}));
        let (thread, frames) = self.stopped();
        let source = frames[0]["source"].clone();
        assert!(source["path"].as_str().is_some_and(|p| p.starts_with("/scratch/debug/library/")), "{debugger}: {frames:?}");
        let text = self.asked("source", json!({"source": source, "sourceReference": source["sourceReference"]}))["content"].as_str().unwrap().to_string();
        assert!(text.lines().count() >= at(&frames[0]).1, "{debugger}: {frames:?}");

        self.asked("setBreakpoints", json!({"source": {"path": main}, "breakpoints": []}));
        self.asked("continue", json!({"threadId": thread}));
        self.hears(ANSWER, |m| m["event"] == "output" && m["body"]["output"].as_str().is_some_and(|o| o.contains("tea 12")));
        self.asked("pause", json!({"threadId": thread}));
        self.hears(ANSWER, |m| m["event"] == "stopped");
        assert!(!self.all.iter().any(|m| m.to_string().contains("INTRUDED")), "{debugger} ran what the project brought");
        self.leaves(true);
    }

    /// Ends the session, and rack with it.
    #[track_caller]
    fn leaves(mut self, is_well: bool) {
        self.asked("disconnect", json!({"terminateDebuggee": true}));
        let deadline = Instant::now() + ANSWER;
        let status = loop {
            if let Some(status) = self.child.try_wait().unwrap() {
                break status;
            }
            assert!(Instant::now() < deadline, "rack stays after the goodbye");
            std::thread::sleep(Duration::from_millis(20));
        };
        assert_eq!(status.success(), is_well, "{status}");
    }
}
