//! rack debug --dap between an editor and a debugger that are both played. What the real debuggers say is tested where they run.

use std::io::BufReader;
use std::sync::mpsc::{Receiver, Sender, channel};
use std::time::Instant;

use rack_bazel::{Confine, RunResult, Spec};

use super::*;
use crate::workflow_test::{Fixture, lock_by_hand};

const LONG: Duration = Duration::from_secs(20);

/// What a debugger does with each message that it reads: it returns what it says then, or `None` to end.
type Plays = Arc<dyn Fn(&Value) -> Option<Vec<Value>> + Send + Sync>;

/// The sandbox, in which the compiler and the debugger are played.
#[derive(Clone)]
struct Machine {
    plays: Plays,
    /// What the compiler says as it fails.
    refuses: Option<&'static str>,
    /// The compiler goes on until it is cancelled.
    is_slow: bool,
    /// Each command that began, and what the debugger was told.
    began: Sender<Spec>,
    read: Arc<Mutex<Vec<Value>>>,
}

impl Confine for Machine {
    fn run(&self, cancel: &Cancel, spec: &Spec) -> Result<RunResult> {
        let _ = self.began.send(spec.clone());
        let Some(announce) = &spec.announce else { return self.compiles(cancel, spec) };
        announce();
        let mut from = fs::File::from(spec.stdin.as_ref().unwrap().try_clone().unwrap());
        let (lines, read) = channel();
        // Only a cancelled sandbox ends while its debugger waits for a message.
        std::thread::spawn(move || {
            let mut from = BufReader::new(&mut from);
            while let Ok(Some(m)) = wire::read(&mut from) {
                if lines.send(m).is_err() {
                    return;
                }
            }
        });
        let say = |m: &Value| {
            let mut bytes = Vec::new();
            wire::write(&mut bytes, m).unwrap();
            // A pipe gives a message in any parts.
            for part in bytes.chunks(37) {
                spec.stdout.as_ref().unwrap().lock().unwrap().write_all(part).unwrap();
            }
        };
        loop {
            if cancel.is_cancelled() {
                return Ok(RunResult { started: true, cancelled: true, ..RunResult::default() });
            }
            match read.recv_timeout(Duration::from_millis(5)) {
                Ok(m) => {
                    self.read.lock().unwrap().push(m.clone());
                    match (self.plays)(&m) {
                        Some(says) => says.iter().for_each(say),
                        None => return Ok(RunResult { started: true, exit_code: 7, ..RunResult::default() }),
                    }
                }
                Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {}
                Err(_) => {
                    spec.stderr.as_ref().unwrap().lock().unwrap().write_all(b"PLEASE submit a bug report").unwrap();
                    return Ok(RunResult { started: true, exit_code: 134, ..RunResult::default() });
                }
            }
        }
    }
}

impl Machine {
    fn compiles(&self, cancel: &Cancel, spec: &Spec) -> Result<RunResult> {
        if self.is_slow {
            while !cancel.is_cancelled() {
                std::thread::sleep(Duration::from_millis(5));
            }
            return Ok(RunResult { cancelled: true, ..RunResult::default() });
        }
        if let Some(said) = self.refuses {
            spec.stderr.as_ref().unwrap().lock().unwrap().write_all(said.as_bytes()).unwrap();
            return Ok(RunResult { exit_code: 1, ..RunResult::default() });
        }
        for file in &spec.results {
            let to = spec.export_dir.as_ref().unwrap().join("results").join(file);
            fs::create_dir_all(to.parent().unwrap()).unwrap();
            fs::write(to, "for a debugger").unwrap();
        }
        Ok(RunResult::default())
    }
}

fn answer(to: &Value, body: Value) -> Value {
    json!({"seq": 1, "type": "response", "request_seq": to["seq"], "command": to["command"], "success": true, "body": body})
}

/// What gdb says, as far as every session needs it.
fn usual(m: &Value) -> Option<Vec<Value>> {
    Some(match m["command"].as_str().unwrap_or_default() {
        "initialize" => vec![answer(m, json!({"supportsSetVariable": true}))],
        "launch" => vec![json!({"seq": 2, "type": "event", "event": "initialized"})],
        "" => vec![],
        _ => vec![answer(m, json!({}))],
    })
}

/// The bytes that rack writes, each message passed on.
struct Screen(Vec<u8>, Sender<Value>);

impl Write for Screen {
    fn write(&mut self, data: &[u8]) -> io::Result<usize> {
        self.0.extend_from_slice(data);
        while let Some(m) = wire::take(&mut self.0).unwrap() {
            let _ = self.1.send(m);
        }
        Ok(data.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

/// The editor's side of a session.
struct Desk {
    to: Option<PipeWriter>,
    heard: Receiver<Value>,
    /// What came before what was waited for.
    all: Vec<Value>,
    began: Receiver<Spec>,
    read: Arc<Mutex<Vec<Value>>>,
    dir: PathBuf,
    seq: i64,
}

impl Desk {
    fn asks(&mut self, command: &str, arguments: Value) -> i64 {
        self.seq += 1;
        let m = json!({"seq": self.seq, "type": "request", "command": command, "arguments": arguments});
        wire::write(self.to.as_mut().unwrap(), &m).unwrap();
        self.seq
    }

    #[track_caller]
    fn hears(&mut self, is: impl Fn(&Value) -> bool) -> Value {
        if let Some(at) = self.all.iter().position(&is) {
            return self.all.remove(at);
        }
        let deadline = Instant::now() + LONG;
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
        self.hears(|m| m["type"] == "response" && m["request_seq"] == seq)
    }

    #[track_caller]
    fn event(&mut self, name: &str) -> Value {
        self.hears(|m| m["event"] == name)
    }

    /// Everything that the console was told so far.
    fn console(&mut self) -> String {
        self.all.extend(self.heard.try_iter());
        self.all.iter().filter(|m| m["event"] == "output").filter_map(|m| m["body"]["output"].as_str()).collect()
    }

    fn commands(&self) -> Vec<String> {
        self.read.lock().unwrap().iter().map(|m| m["command"].as_str().unwrap_or_default().to_string()).collect()
    }
}

struct Set {
    plays: Plays,
    refuses: Option<&'static str>,
    is_slow: bool,
}

impl Default for Set {
    fn default() -> Set {
        Set { plays: Arc::new(usual), refuses: None, is_slow: false }
    }
}

/// Serves the editor that `person` plays, and gives how rack ended. Nothing of the build is left.
fn session(set: Set, person: impl FnOnce(&mut Desk) + Send) -> Result<i32> {
    let f = Fixture::new();
    let dir = f.project("app", "bin");
    lock_by_hand(&f, &dir);
    let ((from, to), (say, heard), (begin, began)) = (io::pipe().unwrap(), channel(), channel());
    let machine = Machine { plays: set.plays, refuses: set.refuses, is_slow: set.is_slow, began: begin, read: Arc::default() };
    let mut desk = Desk { to: Some(to), heard, all: vec![], began, read: machine.read.clone(), dir: fs::canonicalize(&dir).unwrap(), seq: 0 };
    let editor = Editor::new(Arc::new(Mutex::new(Screen(vec![], say))));
    let sandbox = move || Ok(Box::new(machine.clone()) as Box<dyn Confine>);
    let served = Served { look: &|name| Some(Path::new("/usr/bin").join(name)), gdb: &|_| Some(16), limits: rack_bazel::DEBUG_LIMITS };
    let ended = std::thread::scope(|threads| {
        threads.spawn(|| {
            person(&mut desk);
            // The editor goes with its last word.
            drop(desk.to.take());
        });
        debug_for_editor(&Env { sandbox: &sandbox, progress: editor.progress(), ..f.env() }, &dir, false, &served, &editor, BufReader::new(from))
    });
    let left: Vec<_> = fs::read_dir(dir.join(".rack")).unwrap().map(|e| e.unwrap().file_name()).collect();
    assert_eq!(left, ["project.lock"], "a debugger's own build is left behind");
    ended
}

#[test]
fn an_editor_steps_through_its_own_files() {
    let place = |path: &str, number: i64| json!({"line": 3, "source": {"name": "x", "path": path, "sourceReference": number}});
    let top = Arc::new(Mutex::new(String::new()));
    let project = top.clone();
    let plays = move |m: &Value| match m["command"].as_str().unwrap() {
        "launch" => Some(vec![
            json!({"seq": 1, "type": "event", "event": "breakpoint", "body": {"reason": "new", "breakpoint": {"id": 1}}}),
            json!({"seq": 9, "type": "request", "command": "runInTerminal", "arguments": {"args": ["sh"]}}),
            json!({"seq": 2, "type": "event", "event": "initialized"}),
        ]),
        "stackTrace" => {
            let main = format!("{}/src/main.rt", project.lock().unwrap());
            let frames = [place(&main, 1), place("/scratch/debug/library/core/src/lib.rt", 2), place("/etc/passwd", 3), place(&format!("{main}/../../rack.lock"), 4)];
            Some(vec![json!({"seq": 3, "type": "event", "event": "breakpoint", "body": {"reason": "removed", "breakpoint": {"id": 1}}}), answer(m, json!({"stackFrames": frames}))])
        }
        "" => Some(vec![]),
        _ => usual(m),
    };
    let ended = session(Set { plays: Arc::new(plays), ..Set::default() }, |desk| {
        let main = desk.dir.join("src/main.rt").to_str().unwrap().to_string();
        *top.lock().unwrap() = desk.dir.to_str().unwrap().into();
        let hello = desk.asks("initialize", json!({"clientID": "vscode"}));
        assert_eq!(desk.answered(hello)["body"]["supportsConfigurationDoneRequest"], true);
        // Before there is a debugger, and one by another way to the file.
        let set = desk.asks("setBreakpoints", json!({"source": {"path": desk.dir.join("src/../src/main.rt")}, "breakpoints": [{"line": 3}]}));
        let wrong = desk.asks("setBreakpoints", json!({"source": {"sourceReference": 5000}, "breakpoints": []}));
        let launch = json!({"type": "rack", "request": "launch", "name": "Debug", "__sessionId": "s", "__configurationTarget": 6, "presentation": {}, "preLaunchTask": "x", "args": ["a b", "$HOME"], "stopOnEntry": true});
        let launch = desk.asks("launch", launch);
        desk.event("initialized");
        assert_eq!(desk.answered(set)["success"], true);
        assert!(desk.answered(wrong)["message"].as_str().unwrap().contains("gave out no sourceReference 5000"));
        let done = desk.asks("configurationDone", json!({}));
        desk.answered(done);

        let asked = desk.asks("stackTrace", json!({"threadId": 1}));
        let frames = desk.answered(asked)["body"]["stackFrames"].clone();
        assert_eq!(frames[0]["source"], json!({"name": "main.rt", "path": main}), "the editor opens the user's own file");
        let library = &frames[1]["source"];
        assert_eq!(library["path"], "/scratch/debug/library/core/src/lib.rt");
        for of in [2, 3] {
            assert_eq!((frames[of]["source"].get("path"), frames[of]["source"].get("sourceReference")), (None, None), "{:?}", frames[of]);
        }
        let number = library["sourceReference"].as_i64().unwrap();
        let read = desk.asks("source", json!({"sourceReference": number, "source": library}));
        let text = desk.answered(read)["body"]["content"].as_str().unwrap().to_string();
        assert!(!text.is_empty());
        for wrong in [json!({"sourceReference": 5000}), json!({"sourceReference": -1}), json!({"sourceReference": 0, "source": {"path": "/etc/passwd"}})] {
            let read = desk.asks("source", wrong.clone());
            assert_eq!(desk.answered(read)["success"], false, "{wrong}");
        }
        // A breakpoint in a file that only the sandbox has.
        let set = desk.asks("setBreakpoints", json!({"source": library, "breakpoints": [{"line": 1}]}));
        desk.answered(set);
        let bye = desk.asks("disconnect", json!({"terminateDebuggee": true}));
        desk.answered(bye);

        let said = desk.console();
        assert!(said.contains("build: done") && said.contains("gdb runs a second build of app") && !said.contains("bug report"), "{said}");
        assert!(!desk.all.iter().any(|m| m["event"] == "breakpoint" || m["type"] == "request"), "{:?}", desk.all);
        let read = desk.read.lock().unwrap();
        let told: Vec<_> = read.iter().filter(|m| m["type"] == "request").map(|m| m["command"].as_str().unwrap()).collect();
        assert_eq!(told, ["initialize", "launch", "setBreakpoints", "configurationDone", "stackTrace", "setBreakpoints", "disconnect"]);
        assert_eq!((&read[0]["arguments"]["sourceInitFile"], &read[1]["arguments"], &read[1]["seq"]), (&json!(false), &json!({"args": ["a b", "$HOME"]}), &json!(launch)));
        let sources: Vec<_> = read.iter().filter(|m| m["command"] == "setBreakpoints").map(|m| m["arguments"]["source"].clone()).collect();
        assert_eq!(sources, [json!({"path": main}), json!({"path": "/scratch/debug/library/core/src/lib.rt"})]);
        assert!(read.iter().any(|m| m["type"] == "response" && m["success"] == false && m["request_seq"] == 9), "the debugger starts nothing outside");

        let spec = desk.began.try_iter().last().unwrap();
        assert_eq!(spec.limits, rack_bazel::DEBUG_LIMITS);
        assert_eq!(spec.command[..4], ["/usr/bin/gdb", "-q", "-nx", "-i=dap"]);
        assert!(spec.input.is_none() && spec.env.is_empty(), "it is given what rack debug gives it");
    });
    assert_eq!(ended.unwrap(), 0, "a debugger that crashes after its goodbye ended well");
}

#[test]
fn a_launch_says_what_rack_knows_and_nothing_else() {
    let read = |arguments: Value| Launch::read(&arguments);
    let all = json!({"args": ["x"], "package": "app", "debugger": "lldb", "stopOnEntry": true, "noDebug": true, "linux": {}, "serverReadyAction": {}});
    assert_eq!(read(all), Ok(Launch { args: vec!["x".into()], package: Some("app".into()), debugger: Some(Debugger::Lldb), stops: true, only_runs: true }));
    assert_eq!(read(Value::Null), Ok(Launch::default()));
    for (wrong, field) in [
        (json!({"program": "/bin/sh"}), "program"),
        (json!({"preRunCommands": ["platform shell id"]}), "preRunCommands"),
        (json!({"launchCommands": []}), "launchCommands"),
        (json!({"sourceInitFile": true}), "sourceInitFile"),
        (json!({"cwd": "/"}), "cwd"),
        (json!({"port": 1}), "port"),
        (json!({"args": "x"}), "args"),
        (json!({"args": [1]}), "args"),
        (json!({"args": ["a\u{0}b"]}), "args"),
        (json!({"debugger": "/tmp/gdb"}), "debugger"),
        (json!({"stopOnEntry": "yes"}), "stopOnEntry"),
    ] {
        assert!(read(wrong.clone()).unwrap_err().contains(&format!("\"{field}\"")), "{wrong}");
    }
    let ended = session(Set::default(), |desk| {
        for (command, arguments, why) in [("attach", json!({}), "attaches to none"), ("launch", json!({"program": "/bin/sh"}), "\"program\"")] {
            let asked = desk.asks(command, arguments);
            let refused = desk.answered(asked);
            assert!(refused["success"] == false && refused["message"].as_str().unwrap().contains(why), "{refused}");
        }
        let bye = desk.asks("disconnect", json!({}));
        assert_eq!(desk.answered(bye)["success"], true);
        assert!(desk.began.try_recv().is_err(), "nothing was built");
    });
    assert_eq!(ended.unwrap(), 0);
}

#[test]
fn what_does_not_compile_is_said_in_the_console() {
    let refuses = Some("error: expected `u64`, found `&str`\n  --> project/src/main.rt:3:9\n   |\n 3 |     let x: u64 = \"\";\n   |         ^\n\nfound 1 error\n");
    let ended = session(Set { refuses, ..Set::default() }, |desk| {
        let launch = desk.asks("launch", json!({}));
        let refused = desk.answered(launch);
        assert!(refused["success"] == false && refused["message"].as_str().unwrap().contains("app does not compile"), "{refused}");
        desk.event("terminated");
        let said = desk.console();
        assert!(said.contains("src/main.rt:3:9: ") && said.contains("expected `u64`"), "{said}");
        // rack stays until the editor has read that.
        let bye = desk.asks("disconnect", json!({}));
        assert_eq!(desk.answered(bye)["success"], true);
        assert_eq!(desk.began.try_iter().count(), 1, "no debugger starts");
    });
    assert_eq!(ended.unwrap_err().code, Code::BuildFailed);
}

#[test]
fn an_editor_that_leaves_ends_the_build_and_the_debugger() {
    for how in ["disconnect", "terminate", "cancel", ""] {
        let ended = session(Set { is_slow: true, ..Set::default() }, |desk| {
            desk.asks("launch", json!({}));
            desk.began.recv_timeout(LONG).unwrap();
            if !how.is_empty() {
                let bye = desk.asks(how, json!({}));
                assert_eq!(desk.answered(bye)["success"], true, "{how}");
            }
        });
        assert_eq!(ended.unwrap(), 0, "{how}");
    }
    // Its side closes while the debugger runs.
    let ended = session(Set::default(), |desk| {
        desk.asks("launch", json!({}));
        desk.event("initialized");
    });
    assert_eq!(ended.unwrap(), 0);
}

#[test]
fn a_cancelled_request_of_another_kind_leaves_the_build() {
    let ended = session(Set::default(), |desk| {
        let threads = desk.asks("threads", json!({}));
        desk.asks("launch", json!({}));
        let cancel = desk.asks("cancel", json!({"requestId": threads}));
        assert_eq!(desk.answered(cancel)["success"], true);
        desk.event("initialized");
        let bye = desk.asks("disconnect", json!({}));
        desk.answered(bye);
    });
    assert_eq!(ended.unwrap(), 0);
}

#[test]
fn a_program_run_without_debugging_stops_at_no_breakpoint() {
    let ended = session(Set::default(), |desk| {
        let main = desk.dir.join("src/main.rt");
        desk.asks("launch", json!({"noDebug": true, "stopOnEntry": true}));
        desk.event("initialized");
        let set = desk.asks("setBreakpoints", json!({"source": {"path": main}, "breakpoints": [{"line": 3}, {"line": 4}]}));
        let set = desk.answered(set);
        assert!(set["body"]["breakpoints"].as_array().unwrap().iter().all(|b| b["verified"] == false) && set["body"]["breakpoints"].as_array().unwrap().len() == 2, "{set}");
        let done = desk.asks("configurationDone", json!({}));
        desk.answered(done);
        assert_eq!(desk.commands(), ["initialize", "launch", "configurationDone"]);
        assert!(!desk.began.try_iter().last().unwrap().command.iter().any(|w| w.contains("tbreak")));
        let bye = desk.asks("disconnect", json!({}));
        desk.answered(bye);
    });
    assert_eq!(ended.unwrap(), 0);
}

#[test]
fn a_debugger_that_ends_by_itself_or_talks_nonsense_is_told_of() {
    let dies = |m: &Value| if m["command"] == "initialize" { None } else { usual(m) };
    let ended = session(Set { plays: Arc::new(dies), ..Set::default() }, |desk| {
        let launch = desk.asks("launch", json!({}));
        let waits = desk.asks("threads", json!({}));
        assert!(desk.answered(launch)["message"].as_str().unwrap().contains("ended by itself, with status 7"));
        assert_eq!(desk.answered(waits)["success"], false);
        desk.event("terminated");
        let bye = desk.asks("disconnect", json!({}));
        desk.answered(bye);
    });
    assert!(ended.unwrap_err().to_string().contains("ended by itself"));

    let link = Arc::new(Link::new(Editor::new(Arc::new(Mutex::new(Vec::<u8>::new()))), Cancel::default()));
    let mut heard = Heard { link: link.clone(), held: vec![], is_broken: false };
    heard.write_all(b"hello\r\n\r\n").unwrap();
    assert!(link.cancel.is_cancelled() && locked(&link.state).broken.as_ref().unwrap().contains("no header"));
    heard.write_all(b"more").unwrap();
    assert!(heard.held.is_empty());
}

#[test]
fn a_debugger_is_one_that_serves_an_editor() {
    let found = |asked, all: &[&str], gdb: Option<u32>| {
        let look = |name: &str| all.contains(&name).then(|| PathBuf::from("/usr/bin").join(name));
        find(asked, &Served { look: &look, gdb: &|_| gdb, limits: rack_bazel::DEBUG_LIMITS }).map_err(|e| e.to_string())
    };
    assert_eq!(found(None, &["gdb", "lldb-dap-19"], Some(14)), Ok((Debugger::Gdb, "/usr/bin/gdb".into())));
    assert_eq!(found(None, &["gdb", "lldb-dap-18", "lldb-dap-19"], Some(13)), Ok((Debugger::Lldb, "/usr/bin/lldb-dap-19".into())));
    assert_eq!(found(Some(Debugger::Lldb), &["gdb", "lldb-dap"], Some(16)), Ok((Debugger::Lldb, "/usr/bin/lldb-dap".into())));
    let old = found(None, &["gdb", "lldb-14", "lldb-vscode-14"], Some(13)).unwrap_err();
    assert!(old.contains("neither gdb 14 or later nor the lldb-dap of LLVM 18") && old.contains("Its gdb is version 13"), "{old}");
    assert!(found(Some(Debugger::Gdb), &["gdb", "lldb-dap"], None).unwrap_err().contains("no version that rack can read"));
    assert_eq!(["GNU gdb (Debian 16.3-1) 16.3\nCopyright", "GNU gdb (Ubuntu 15.0.50.20240403-0ubuntu1) 15.0.50.20240403-git", "lldb version 19"].map(version_in), [Some(16), Some(15), None]);
}

#[test]
fn a_debugger_is_told_to_read_no_start_up_file() {
    let launch = Launch { args: vec!["it's".into()], stops: true, ..Launch::default() };
    let (gdb, asked) = adapter_of(Debugger::Gdb, "/usr/bin/gdb", "app", true, &launch);
    for words in ["set auto-load off", "set debuginfod enabled off", "source /scratch/debug/debugger/rattle_gdb.py", "tbreak app::main"] {
        assert!(gdb.contains(&words.to_string()), "{words}: {gdb:?}");
    }
    assert!(!gdb.iter().any(|w| w.contains("substitute-path")), "the editor has the project's files by their own paths");
    assert_eq!(asked, json!({"args": ["it's"]}));
    let (lldb, asked) = adapter_of(Debugger::Lldb, "/usr/bin/lldb-dap", "app", false, &Launch::default());
    assert_eq!((lldb.len(), &asked["initCommands"], &asked["preRunCommands"]), (1, &json!(["settings set target.load-script-from-symbol-file false"]), &json!(["target symbols add /scratch/program/app.debug"])));
}
