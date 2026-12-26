//! The goal panel, the ways between a function and its proofs, and the start of a proof, over the protocol. The server is the
//! real one; in place of rack's check it runs a script that gives answers which the real one gave (testdata/check-logs).

use std::fs;
use std::io::{BufRead, BufReader, PipeWriter, Write};
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, channel};
use std::time::Duration;

use serde_json::{Value, json};

const TWO: &str = include_str!("../../../testdata/check-logs/two-goals.rt");
const LOOP: &str = include_str!("../../../testdata/check-logs/loop.rt");
/// proofs/Lib.antt, as rack init makes it.
const LIB: &str = include_str!("../../../templates/lib/proofs/Lib.antt");
/// The same with the start of the first goal's proof. The compiler read this very file for `started.log`.
const STARTED: &str = "-- The tactic that proves the crate's contracts and its verdict.

from RattleGenerated.Prelude use ThisTarget
mod proofs ⦃this_target : ThisTarget⦄ where

pub from Rattle.core.specs.Lemmas.Auto use auto as default_tactic
from Rattle.goals.crate.needs use two-returns-goal

pub two-returns {𝓁} : two-returns-goal {𝓁}
-- A tactic sees inside an `unfoldable` spec only with the line `unfolding NAME` here.
two-returns known = grind_qf
";

fn details(name: &str) -> Value {
    let at = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../testdata/check-logs").join(format!("{name}.json"));
    serde_json::from_str(&fs::read_to_string(at).unwrap()).unwrap()
}

fn failed(code: &str, details: Value) -> Value {
    json!({"type": "result", "ok": false, "error": {"code": code, "message": "m", "details": details}})
}

fn passed() -> Value {
    json!({"type": "result", "ok": true, "data": {}})
}

fn text(v: &Value) -> &str {
    v.as_str().unwrap_or_else(|| panic!("{v} is no text"))
}

fn uri(file: &Path) -> String {
    format!("file://{}", file.display())
}

/// All that an editor can do for this server.
fn able() -> Value {
    json!({
        "window": {"showDocument": {"support": true}},
        "workspace": {"applyEdit": true, "workspaceEdit": {"documentChanges": true, "resourceOperations": ["create"]}},
        "experimental": {"rackGoals": true},
    })
}

/// A project and an editor of it.
struct Editor {
    dir: PathBuf,
    to: Option<PipeWriter>,
    from: Receiver<Value>,
    server: Option<std::thread::JoinHandle<()>>,
    next: i64,
    said: Value,
}

impl Editor {
    fn new(name: &str, can: Value) -> Editor {
        let dir = std::env::temp_dir().join(format!("rack-goals-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let dir = dir.canonicalize().unwrap();
        let program = dir.join("rack");
        let script = format!("#!/bin/sh\ncase \"$*\" in *--antt*) exec cat > /dev/null;; esac\nwhile [ -e '{0}/hold' ]; do sleep 0.01; done\ncat '{0}/answer'\n", dir.display());
        fs::write(&program, script).unwrap();
        fs::set_permissions(&program, fs::Permissions::from_mode(0o755)).unwrap();
        let ((input, to), (output, out)) = (std::io::pipe().unwrap(), std::io::pipe().unwrap());
        let installs = dir.join("installs");
        let server = std::thread::spawn(move || {
            let setup = rack_lsp::Setup { program, version: "1", installs, stop: Box::new(|| false) };
            rack_lsp::serve(setup, BufReader::new(input), out).unwrap();
        });
        let (send, from) = channel();
        std::thread::spawn(move || {
            let mut output = BufReader::new(output);
            while let Some(m) = read(&mut output) {
                if send.send(m).is_err() {
                    return;
                }
            }
        });
        let mut e = Editor { dir, to: Some(to), from, server: Some(server), next: 0, said: Value::Null };
        e.said = e.ask("initialize", json!({"capabilities": can}))["capabilities"].take();
        e.tell("initialized", json!({}));
        e
    }

    /// One with the project `goals`, its source open and checked.
    fn of(name: &str, source: &str, lib: Option<&str>, answer: Value) -> Editor {
        let mut e = Editor::new(name, able());
        e.project("p", "goals");
        e.put("p/src/lib.rt", source);
        if let Some(lib) = lib {
            e.put("p/proofs/Lib.antt", lib);
        }
        e.answers(answer);
        e.open("p/src/lib.rt");
        e.checked();
        e
    }

    fn project(&self, folder: &str, name: &str) {
        self.put(&format!("{folder}/rack.toml"), &format!("schema = 1\nname = \"{name}\"\nkind = \"lib\"\nversion = \"0.1.0\"\ntoolchain = \"0.3.58\"\ndescription = \"d\"\nhomepage = \"https://example.test/x\"\nlicense = \"Apache-2.0\"\n\n[dependencies]\n"));
    }

    fn put(&self, file: &str, text: &str) {
        let at = self.dir.join(file);
        fs::create_dir_all(at.parent().unwrap()).unwrap();
        fs::write(at, text).unwrap();
    }

    fn text(&self, file: &str) -> String {
        fs::read_to_string(self.dir.join(file)).unwrap()
    }

    fn uri(&self, file: &str) -> String {
        uri(&self.dir.join(file))
    }

    /// What the next checks answer.
    fn answers(&self, answer: Value) {
        self.put("answer", &format!("{answer}\n"));
    }

    fn write(&mut self, m: Value) {
        let body = m.to_string();
        write!(self.to.as_mut().unwrap(), "Content-Length: {}\r\n\r\n{body}", body.len()).unwrap();
    }

    fn tell(&mut self, method: &str, params: Value) {
        self.write(json!({"jsonrpc": "2.0", "method": method, "params": params}));
    }

    fn hear(&mut self, what: &str, is: impl Fn(&Value) -> bool) -> Value {
        loop {
            let m = self.from.recv_timeout(Duration::from_secs(20)).unwrap_or_else(|e| panic!("no {what}: {e}"));
            if is(&m) {
                return m;
            }
        }
    }

    fn send(&mut self, method: &str, params: Value) -> i64 {
        self.next += 1;
        self.write(json!({"jsonrpc": "2.0", "id": self.next, "method": method, "params": params}));
        self.next
    }

    /// The whole answer to a request, an error too.
    fn answer(&mut self, id: i64) -> Value {
        self.hear("answer", |m| m["id"] == id && m["method"].is_null())
    }

    fn ask(&mut self, method: &str, params: Value) -> Value {
        let id = self.send(method, params);
        let m = self.answer(id);
        assert!(m["error"].is_null(), "{method}: {m}");
        m["result"].clone()
    }

    fn open(&mut self, file: &str) {
        let (uri, text) = (self.uri(file), self.text(file));
        self.tell("textDocument/didOpen", json!({"textDocument": {"uri": uri, "languageId": "x", "version": 1, "text": text}}));
    }

    fn change(&mut self, file: &str, version: i64, text: &str) {
        let uri = self.uri(file);
        self.tell("textDocument/didChange", json!({"textDocument": {"uri": uri, "version": version}, "contentChanges": [{"text": text}]}));
    }

    fn save(&mut self, file: &str, text: &str) {
        self.change(file, 2, text);
        self.put(file, text);
        let uri = self.uri(file);
        self.tell("textDocument/didSave", json!({"textDocument": {"uri": uri}}));
        self.checked();
    }

    fn changed(&mut self) {
        self.hear("rack/goalsChanged", |m| m["method"] == "rack/goalsChanged");
    }

    /// Waits until a check began and ended.
    fn checked(&mut self) {
        self.changed();
        self.changed();
    }

    fn at(&self, file: &str, line: usize) -> Value {
        json!({"textDocument": {"uri": self.uri(file)}, "position": {"line": line - 1, "character": 0}})
    }

    /// The panel at a line, from 1.
    fn panel(&mut self, file: &str, line: usize) -> Value {
        let at = self.at(file, line);
        self.ask("rack/goals", at)
    }

    fn state(&mut self, line: usize) -> String {
        text(&self.panel("p/src/lib.rt", line)["state"]).to_string()
    }

    fn actions(&mut self, file: &str, line: usize) -> Vec<Value> {
        let at = json!({"line": line - 1, "character": 0});
        let params = json!({"textDocument": {"uri": self.uri(file)}, "range": {"start": at, "end": at}, "context": {"diagnostics": []}});
        self.ask("textDocument/codeAction", params).as_array().unwrap().clone()
    }

    fn starts(&mut self, proof: &str) -> i64 {
        let uri = self.uri("p/src/lib.rt");
        self.send("workspace/executeCommand", json!({"command": "rack.startProof", "arguments": [{"uri": uri, "proof": proof}]}))
    }

    /// Why a proof is not started. Nothing is asked of the editor then, and every file is as it was.
    fn refused(&mut self, proof: &str) -> String {
        let files = |e: &Editor| {
            let all = fs::read_dir(e.dir.join("p/proofs")).into_iter().flatten().flatten().map(|f| (f.path(), fs::read(f.path()).unwrap()));
            all.collect::<std::collections::BTreeMap<_, _>>()
        };
        let before = files(self);
        let id = self.starts(proof);
        let m = self.hear("answer or edit", |m| m["id"] == id || m["method"] == "workspace/applyEdit");
        assert_eq!(files(self), before);
        text(&m["error"]["message"]).to_string()
    }
}

impl Drop for Editor {
    fn drop(&mut self) {
        self.to = None;
        let ended = self.server.take().unwrap().join();
        let _ = fs::remove_dir_all(&self.dir);
        assert!(ended.is_ok() || std::thread::panicking());
    }
}

fn read(from: &mut impl BufRead) -> Option<Value> {
    let mut length = 0;
    loop {
        let mut line = String::new();
        if from.read_line(&mut line).ok()? == 0 {
            return None;
        }
        match line.trim_end().split_once(": ") {
            Some((_, n)) => length = n.parse().unwrap(),
            None => break,
        }
    }
    let mut body = vec![0; length];
    from.read_exact(&mut body).ok()?;
    Some(serde_json::from_slice(&body).unwrap())
}

/// The line that a place starts on, from 1.
fn line(place: &Value) -> usize {
    place["range"]["start"]["line"].as_u64().unwrap() as usize + 1
}

/// The text of a file after an editor made the edits of a document, each an insertion.
fn edited(text: &str, edits: &Value) -> String {
    let mut out: Vec<String> = text.split_inclusive('\n').map(str::to_string).collect();
    out.push(String::new());
    for e in edits.as_array().unwrap().iter().rev() {
        assert_eq!(e["range"]["start"], e["range"]["end"], "an edit replaces something");
        let (line, at) = (e["range"]["start"]["line"].as_u64().unwrap() as usize, e["range"]["start"]["character"].as_u64().unwrap() as usize);
        let units: Vec<u16> = out[line].encode_utf16().collect();
        out[line] = format!("{}{}{}", String::from_utf16(&units[..at]).unwrap(), self::text(&e["newText"]), String::from_utf16(&units[at..]).unwrap());
    }
    out.concat()
}

#[test]
fn the_panel_shows_the_goals_of_the_function_at_the_cursor() {
    let mut e = Editor::of("shows", TWO, Some(LIB), failed("PROOF_FAILED", details("two-goals")));
    assert!(e.said["experimental"]["rackGoals"] == true && e.said["implementationProvider"] == true && e.said["declarationProvider"] == true);
    // From its documentation to its last line it is the same function.
    for at in [3, 5, 10] {
        let p = e.panel("p/src/lib.rt", at);
        assert_eq!((text(&p["state"]), text(&p["function"]["name"]), line(&p["function"]["location"])), ("openGoals", "two", 5), "{at}: {p}");
    }
    let p = e.panel("p/src/lib.rt", 10);
    let goals = p["goals"].as_array().unwrap();
    let short: Vec<_> = goals.iter().map(|g| (text(&g["name"]), text(&g["statement"]), line(&g["location"]))).collect();
    assert_eq!(short, [("returns", "result ≡ value", 9), ("returns-clause-small", "result ≤ 3", 9)]);
    assert!(text(&goals[0]["known"]).contains("args : { value : ℕ; low : ℕ; }") && text(&goals[0]["why"]).contains("`known.args.low` = `1`"), "{}", goals[0]);
    assert_eq!((p["message"].as_str(), &p["nearest"], &goals[0]["cut"]), (Some("2 open goals"), &json!(0), &json!(false)));
    // Another editor shows all of that from one text.
    for part in ["two · src/lib.rt:5", "2 open goals", "goal two-returns\n  result ≡ value\n  where value = args.value", "`known.args.low` = `1`", "what is known:\n    this-call : ThisCall", "pub two-returns {𝓁}"] {
        assert!(text(&p["rendered"]).contains(part), "{part:?} is not in {}", text(&p["rendered"]));
    }
    // Another function's goals are not this one's; and that it has none is not said, since the check failed.
    let p = e.panel("p/src/lib.rt", 16);
    assert_eq!((text(&p["state"]), text(&p["function"]["name"]), p["goals"].as_array().unwrap().len()), ("noneListed", "same", 0));
    assert!(!text(&p["rendered"]).contains("No open goal") && text(&p["rendered"]).contains("src/lib.rt:5: `two` has goals"), "{p}");
    // Between the functions, those with open goals are named.
    let p = e.panel("p/src/lib.rt", 2);
    assert_eq!((text(&p["state"]), &p["functions"][0]["name"], &p["functions"][0]["goals"], p["functions"].as_array().unwrap().len()), ("noFunction", &json!("two"), &json!(2), 1));
    assert_eq!((text(&p["message"]), text(&p["rendered"])), ("No function here.", "No function here.\n\ntwo · src/lib.rt:5 · 2 open"));
}

#[test]
fn the_panel_follows_each_check() {
    let mut e = Editor::new("follows", able());
    e.project("p", "goals");
    e.put("p/src/lib.rt", TWO);
    e.put("hold", "");
    e.answers(failed("PROOF_FAILED", details("two-goals")));
    e.open("p/src/lib.rt");
    e.changed();
    let p = e.panel("p/src/lib.rt", 5);
    assert_eq!((text(&p["state"]), &p["checking"]), ("notCheckedYet", &json!(true)));
    fs::remove_file(e.dir.join("hold")).unwrap();
    e.changed();
    let p = e.panel("p/src/lib.rt", 5);
    assert_eq!((text(&p["state"]), &p["checking"]), ("openGoals", &json!(false)));
    // While the next one runs, the last answer stays.
    e.put("hold", "");
    e.answers(passed());
    let uri = e.uri("p/src/lib.rt");
    e.tell("textDocument/didSave", json!({"textDocument": {"uri": uri}}));
    e.changed();
    let p = e.panel("p/src/lib.rt", 5);
    assert_eq!((text(&p["state"]), &p["checking"], p["goals"].as_array().unwrap().len()), ("openGoals", &json!(true), 2));
    fs::remove_file(e.dir.join("hold")).unwrap();
    e.changed();
    let p = e.panel("p/src/lib.rt", 5);
    assert!(p["state"] == "noOpenGoal" && text(&p["message"]).starts_with("No open goal. A check is not a build"), "{p}");
    // After an edit, the pass is no more said of the text.
    e.change("p/src/lib.rt", 3, &TWO.replace("value <= low", "value < low"));
    assert_eq!((e.state(5), e.state(16)), ("noneBeforeEdit".to_string(), "noneBeforeEdit".to_string()));
    // What does not compile, and what cannot be checked, say so.
    e.answers(failed("BUILD_FAILED", details("does-not-compile")));
    let broken = TWO.replace("\n    value\n", "\n    valu\n");
    e.save("p/src/lib.rt", &broken);
    let p = e.panel("p/src/lib.rt", 5);
    assert!(p["state"] == "doesNotCompile" && text(&p["message"]).contains("src/lib.rt:16: nothing named `valu`"), "{p}");
    e.answers(failed("STALE_LOCK", json!({"lock": "rack.lock"})));
    e.save("p/src/lib.rt", &broken);
    let p = e.panel("p/src/lib.rt", 5);
    assert_eq!((text(&p["state"]), text(&p["message"]), p["goals"].as_array().unwrap().len()), ("notChecked", "Not checked: m", 0));
}

#[test]
fn goals_stay_with_their_function_while_it_is_edited() {
    let mut e = Editor::of("edited", TWO, Some(LIB), failed("PROOF_FAILED", details("two-goals")));
    // Lines above it: the goals move with it, and say that something else changed.
    e.change("p/src/lib.rt", 2, &TWO.replace("//! Two functions.\n", "//! Two functions.\n\nfn new() {\n}\n"));
    let p = e.panel("p/src/lib.rt", 13);
    assert_eq!((text(&p["function"]["name"]), &p["edited"], &p["editedElsewhere"], line(&p["goals"][0]["location"])), ("two", &json!(false), &json!(true), 12));
    assert_eq!(p["goals"][0]["canStart"], true);
    let p = e.panel("p/src/lib.rt", 4);
    assert_eq!((text(&p["function"]["name"]), text(&p["state"])), ("new", "noneListed"));
    // The function itself: they are from before the edit, at no line, and no proof is started from them.
    e.change("p/src/lib.rt", 3, &TWO.replace("value <= low", "value < low"));
    let p = e.panel("p/src/lib.rt", 5);
    assert_eq!((&p["edited"], &p["goals"][0]["location"], &p["goals"][0]["canStart"], p["goals"].as_array().unwrap().len()), (&json!(true), &Value::Null, &json!(false), 2));
    assert!(text(&p["message"]).starts_with("From before your edit."), "{p}");
    assert!(e.refused("two-returns").contains("edited since the check"));
    // Source that does not read for now: the function shown last stays.
    e.change("p/src/lib.rt", 4, &TWO.replace("{ value }\n}", "{ value }\n"));
    let p = e.panel("p/src/lib.rt", 5);
    assert!(p["function"]["name"] == "two" && p["edited"] == true && text(&p["message"]).contains("rack cannot read src/lib.rt:"), "{p}");
    // An answer about a file that was edited while the check ran is not taken, as its marks are not.
    e.change("p/src/lib.rt", 5, TWO);
    e.put("hold", "");
    e.answers(passed());
    let uri = e.uri("p/src/lib.rt");
    e.tell("textDocument/didSave", json!({"textDocument": {"uri": uri}}));
    e.changed();
    e.change("p/src/lib.rt", 6, &format!("{TWO}\n"));
    assert_eq!(e.state(5), "openGoals");
    fs::remove_file(e.dir.join("hold")).unwrap();
    e.changed();
    assert_eq!(e.state(5), "openGoals");
}

#[test]
fn a_goal_whose_proof_does_not_check_stays_in_sight() {
    let mut e = Editor::of("answered", TWO, Some(LIB), failed("PROOF_FAILED", details("two-goals")));
    e.open("p/proofs/Lib.antt");
    e.answers(failed("PROOF_FAILED", details("started")));
    e.save("p/proofs/Lib.antt", STARTED);
    let p = e.panel("p/src/lib.rt", 5);
    let goals: Vec<_> = p["goals"].as_array().unwrap().iter().map(|g| (text(&g["name"]), g["lastSeen"] == true, g["canStart"] == true)).collect();
    assert_eq!((text(&p["state"]), goals), ("openGoals", vec![("returns-clause-small", false, true), ("returns", true, false)]));
    assert_eq!((text(&p["errors"][0]["proof"]), line(&p["errors"][0]["location"])), ("two-returns", 11));
    assert!(text(&p["errors"][0]["message"]).contains("does not follow.\nThe hypotheses hold"), "{p}");
    // With the other goal out of the way, it is the proof that fails.
    let mut only = details("started");
    only["failures"].as_array_mut().unwrap().truncate(1);
    e.answers(failed("PROOF_FAILED", only));
    e.save("p/proofs/Lib.antt", STARTED);
    // The panel in the proof is that of its function.
    for (file, at) in [("p/src/lib.rt", 5), ("p/proofs/Lib.antt", 11), ("p/proofs/Lib.antt", 9)] {
        let p = e.panel(file, at);
        assert_eq!((text(&p["state"]), text(&p["function"]["name"]), text(&p["goals"][0]["statement"]), &p["goals"][0]["lastSeen"]), ("proofFails", "two", "result ≡ value", &json!(true)), "{p}");
    }
    // A proof of the whole function that does not check has all its goals.
    for name in ["two", "two-by_hand"] {
        let mut whole = details("started");
        whole["failures"].as_array_mut().unwrap().truncate(1);
        whole["failures"][0]["line"] = 5.into();
        e.answers(failed("PROOF_FAILED", whole));
        e.save("p/proofs/Lib.antt", &format!("{}\npub {name} : x\n{name} = y\n", STARTED.lines().take(3).collect::<Vec<_>>().join("\n")));
        let p = e.panel("p/src/lib.rt", 5);
        let goals: Vec<_> = p["goals"].as_array().unwrap().iter().map(|g| (text(&g["name"]), g["lastSeen"] == true)).collect();
        assert_eq!((text(&p["state"]), goals), ("proofFails", vec![("returns", true), ("returns-clause-small", true)]), "{name}: {p}");
    }
    // Once the function is another, so are its goals.
    e.save("p/src/lib.rt", &TWO.replace("result ≤ 3", "result ≤ 4"));
    let p = e.panel("p/src/lib.rt", 5);
    assert_eq!((text(&p["state"]), p["goals"].as_array().unwrap().len()), ("proofFails", 0), "{p}");
}

#[test]
fn a_goal_that_has_an_answer_says_why_it_is_open() {
    // Declared, and not `pub`: the compiler goes on as if it were not there.
    let lib = STARTED.replace("pub two-returns", "two-returns");
    let mut e = Editor::of("untaken", TWO, Some(&lib), failed("PROOF_FAILED", details("two-goals")));
    let goal = e.panel("p/src/lib.rt", 5)["goals"][0].clone();
    assert!(goal["canStart"] == false && text(&goal["whyNot"]).contains("did not take that for one: it is not `pub`"), "{goal}");
    assert_eq!((text(&goal["answered"]["uri"]), line(&goal["answered"])), (e.uri("p/proofs/Lib.antt").as_str(), 9));
    // Written since the check, it only waits for the next.
    e.put("p/proofs/Lib.antt", LIB);
    e.save("p/src/lib.rt", TWO);
    e.open("p/proofs/Lib.antt");
    e.change("p/proofs/Lib.antt", 2, STARTED);
    let goal = e.panel("p/src/lib.rt", 5)["goals"][0].clone();
    assert!(goal["canStart"] == false && text(&goal["whyNot"]).contains("save to check again") && line(&goal["answered"]) == 9, "{goal}");
}

#[test]
fn a_goal_at_a_line_above_its_function_has_no_place_once_that_is_gone() {
    let mut far = details("two-goals");
    far["failures"][0]["goals"][0]["line"] = 1.into();
    let mut e = Editor::of("above", TWO, Some(LIB), failed("PROOF_FAILED", far));
    assert_eq!(line(&e.panel("p/src/lib.rt", 5)["goals"][0]["location"]), 1);
    // The function moves to the first line, and the goal's would be above it.
    e.change("p/src/lib.rt", 2, &TWO.replace("//! Two functions.\n\n", ""));
    let p = e.panel("p/src/lib.rt", 3);
    assert_eq!((text(&p["function"]["name"]), &p["edited"], &p["goals"][0]["location"], line(&p["goals"][1]["location"])), ("two", &json!(false), &Value::Null, 7));
}

#[test]
fn a_function_leads_to_its_proofs_and_a_proof_to_its_function() {
    let mut e = Editor::of("leads", TWO, Some(STARTED), passed());
    e.put("p/proofs/Invariants.antt", "from Rattle.goals.crate.given use two-given\n\nabbrev pub two {𝓁} : two-given {𝓁, _}\ntwo = record {}\n");
    e.put("p/proofs/More.antt", "pub two-helper : ℕ\ntwo-helper = 1\n\npub same-by_hand : goals.same\nsame-by_hand = x\n");
    e.open("p/proofs/Lib.antt");
    e.open("p/proofs/More.antt");
    let mut goes = |method: &str, file: &str, at: usize| {
        let params = e.at(file, at);
        let found = e.ask(method, params);
        let place = |l: &Value| (Path::new(text(&l["uri"])).file_name().unwrap().to_str().unwrap().to_string(), line(l));
        found.as_array().map(|all| all.iter().map(place).collect::<Vec<_>>()).unwrap_or_default()
    };
    let (to_proofs, to_function) = ("textDocument/implementation", "textDocument/declaration");
    // A lemma that is named after a function is none of its proofs.
    assert_eq!(goes(to_proofs, "p/src/lib.rt", 8), [("Invariants.antt".into(), 3), ("Lib.antt".into(), 9)]);
    assert_eq!(goes(to_proofs, "p/src/lib.rt", 14), [("More.antt".into(), 4)]);
    assert_eq!(goes(to_proofs, "p/src/lib.rt", 20), []);
    assert_eq!(goes(to_function, "p/proofs/Lib.antt", 11), [("lib.rt".into(), 5)]);
    assert_eq!(goes(to_function, "p/proofs/More.antt", 5), [("lib.rt".into(), 13)]);
    // The other way round there is nothing.
    assert_eq!((goes(to_function, "p/src/lib.rt", 8), goes(to_proofs, "p/proofs/Lib.antt", 11)), (vec![], vec![]));
    let p = e.panel("p/src/lib.rt", 5);
    assert_eq!(p["proofs"].as_array().unwrap().iter().map(|p| text(&p["name"])).collect::<Vec<_>>(), ["two", "two-returns"]);
}

#[test]
fn a_missing_proof_is_started_with_the_compilers_text() {
    let mut e = Editor::of("starts", TWO, Some(LIB), failed("PROOF_FAILED", details("two-goals")));
    assert_eq!(e.said["executeCommandProvider"]["commands"], json!(["rack.startProof"]));
    let actions = e.actions("p/src/lib.rt", 10);
    assert_eq!(actions.len(), 1, "one goal of a function has a start: {actions:?}");
    assert_eq!((text(&actions[0]["title"]), text(&actions[0]["kind"])), ("Start the proof `two-returns` in proofs/Lib.antt", "quickfix"));
    assert_eq!(e.actions("p/src/lib.rt", 16), [Value::Null; 0]);
    e.open("p/proofs/Lib.antt");
    e.change("p/proofs/Lib.antt", 7, LIB);
    let command = json!({"command": actions[0]["command"]["command"], "arguments": actions[0]["command"]["arguments"]});
    let id = e.send("workspace/executeCommand", command);
    let asked = e.hear("edit", |m| m["method"] == "workspace/applyEdit");
    let changes = asked["params"]["edit"]["documentChanges"].as_array().unwrap();
    assert_eq!((changes.len(), &changes[0]["textDocument"]), (1, &json!({"uri": e.uri("p/proofs/Lib.antt"), "version": 7})));
    // It is the very file that the compiler read for `started`; and the server writes nothing itself.
    assert_eq!(edited(LIB, &changes[0]["edits"]), STARTED);
    assert_eq!(e.text("p/proofs/Lib.antt"), LIB);
    e.write(json!({"jsonrpc": "2.0", "id": asked["id"], "result": {"applied": true}}));
    let show = e.hear("document to show", |m| m["method"] == "window/showDocument");
    assert_eq!((text(&show["params"]["uri"]), &show["params"]["selection"]["start"]["line"]), (e.uri("p/proofs/Lib.antt").as_str(), &json!(10)));
    assert!(e.answer(id)["error"].is_null());
    // The answer is in the editor now, unsaved: it is shown, and not written again.
    e.change("p/proofs/Lib.antt", 8, STARTED);
    assert_eq!(e.actions("p/src/lib.rt", 10), [Value::Null; 0]);
    let id = e.starts("two-returns");
    let m = e.hear("document to show", |m| m["method"] == "window/showDocument" || m["method"] == "workspace/applyEdit");
    assert_eq!((text(&m["method"]), &m["params"]["selection"]["start"]["line"]), ("window/showDocument", &json!(8)));
    assert!(e.answer(id)["error"].is_null());
    // An editor that does not take the edit says why.
    e.change("p/proofs/Lib.antt", 9, LIB);
    let id = e.starts("two-returns");
    let asked = e.hear("edit", |m| m["method"] == "workspace/applyEdit");
    e.write(json!({"jsonrpc": "2.0", "id": asked["id"], "result": {"applied": false, "failureReason": "the text moved on"}}));
    assert!(text(&e.answer(id)["error"]["message"]).ends_with("the text moved on"));
}

#[test]
fn a_file_for_the_proof_is_made_only_where_there_is_none() {
    let mut e = Editor::of("makes", LOOP, None, failed("PROOF_FAILED", details("loop")));
    let p = e.panel("p/src/lib.rt", 5);
    assert!(text(&p["advice"]).contains("proofs/Invariants.antt, like this:") && p["goals"].as_array().unwrap().len() == 5, "{p}");
    // What is known at each goal is all that is stated above it.
    let known: Vec<&str> = p["goals"].as_array().unwrap().iter().map(|g| text(&g["known"])).collect();
    assert!(known.windows(2).all(|k| k[1].starts_with(k[0])) && known[4].starts_with("given loop-i") && known[4].contains("-- no longer known: loop-i-test, i\n"), "{known:?}");
    let can: Vec<bool> = p["goals"].as_array().unwrap().iter().map(|g| g["canStart"] == true).collect();
    assert_eq!(can, [true, false, false, false, false]);
    assert!(text(&p["goals"][1]["whyNot"]).contains("one goal at a time"));
    let id = e.starts("up-loop-i-init");
    let asked = e.hear("edit", |m| m["method"] == "workspace/applyEdit");
    let changes = asked["params"]["edit"]["documentChanges"].as_array().unwrap();
    assert_eq!(changes[0], json!({"kind": "create", "uri": e.uri("p/proofs/Lib.antt"), "options": {"overwrite": false, "ignoreIfExists": false}}));
    let made = edited("", &changes[1]["edits"]);
    assert!(made.starts_with("from RattleGenerated.Prelude use ThisTarget\nmod proofs ⦃this_target : ThisTarget⦄ where\n") && made.ends_with("up-loop-i-init known = grind_qf\n"), "{made}");
    e.write(json!({"jsonrpc": "2.0", "id": asked["id"], "result": {"applied": true}}));
    assert!(e.answer(id)["error"].is_null());
    assert!(!e.dir.join("p/proofs").exists());
}

#[test]
fn a_proof_that_is_there_is_never_changed() {
    let mut e = Editor::of("never", TWO, Some(LIB), failed("PROOF_FAILED", details("two-goals")));
    // An answer to the goal or to the whole function, on disk, in any file, exported or not.
    for (file, there, at) in [
        ("Lib.antt", STARTED, 8),
        ("More.antt", "x : ℕ\nx = 1\n\ntwo-returns : ℕ\ntwo-returns = 1\n", 3),
        ("Deep/More.antt", "pub two {𝓁} : needs.two-needs {𝓁}\ntwo = x\n", 0),
        ("More.antt", "pub two-by_hand : goals.two\ntwo-by_hand = x\n", 0),
    ] {
        e.put(&format!("p/proofs/{file}"), there);
        let id = e.starts("two-returns");
        let m = e.hear("document to show", |m| m["method"] == "window/showDocument" || m["method"] == "workspace/applyEdit");
        assert_eq!((text(&m["method"]), &m["params"]["selection"]["start"]["line"]), ("window/showDocument", &json!(at)), "{file}");
        assert!(e.answer(id)["error"].is_null());
        assert_eq!(e.text(&format!("p/proofs/{file}")), there);
        fs::remove_dir_all(e.dir.join("p/proofs")).unwrap();
        e.put("p/proofs/Lib.antt", LIB);
    }
    // Declarations that would come to take the target.
    e.put("p/proofs/Lib.antt", "pub mod More\n");
    assert!(e.refused("two-returns").contains("does not take the target"));
    e.put("p/proofs/Lib.antt", LIB);
    assert!(e.refused("two-returns-clause-small").contains("one goal at a time"));
    assert!(e.refused("other").contains("lists no open goal other"));
    // Text of another form than the compiler's.
    let mut other = details("two-goals");
    let start = other["failures"][0]["goals"][0]["start"].as_str().unwrap().replace("= grind_qf", "= grind_qf\npub mod Other");
    other["failures"][0]["goals"][0]["start"] = start.into();
    e.answers(failed("PROOF_FAILED", other));
    e.save("p/src/lib.rt", TWO);
    assert!(e.refused("two-returns").contains("not of the form that rack knows"));
    let p = e.panel("p/src/lib.rt", 5);
    assert!(p["goals"][0]["canStart"] == false && text(&p["goals"][0]["start"]).ends_with("pub mod Other"), "{p}");
}

#[test]
fn an_editor_that_takes_no_edits_is_offered_none() {
    let mut e = Editor::new("unable", json!({}));
    assert!(e.said["codeActionProvider"].is_null() && e.said["executeCommandProvider"].is_null());
    e.project("p", "goals");
    e.put("p/src/lib.rt", TWO);
    e.answers(failed("PROOF_FAILED", details("two-goals")));
    e.open("p/src/lib.rt");
    e.hear("marks", |m| m["method"] == "textDocument/publishDiagnostics" && m["params"]["diagnostics"].as_array().is_some_and(|d| !d.is_empty()));
    let p = e.panel("p/src/lib.rt", 5);
    assert!(p["state"] == "openGoals" && p["goals"][0]["canStart"] == false && text(&p["goals"][0]["whyNot"]).contains("Copy the start"), "{p}");
    assert_eq!(e.actions("p/src/lib.rt", 5), [Value::Null; 0]);
}

#[test]
fn a_member_that_the_check_did_not_get_to_says_so() {
    let mut e = Editor::new("member", able());
    e.put("p/rack-workspace.toml", "schema = 1\nmembers = [\"a\", \"b\"]\n");
    e.project("p/a", "goals");
    e.project("p/b", "other");
    e.put("p/a/src/lib.rt", TWO);
    e.put("p/b/src/lib.rt", TWO);
    let mut all = details("two-goals");
    all["failures"][0]["file"] = "a/src/lib.rt".into();
    all["notChecked"] = "other".into();
    e.answers(failed("PROOF_FAILED", all));
    e.open("p/b/src/lib.rt");
    e.checked();
    let p = e.panel("p/b/src/lib.rt", 5);
    assert_eq!((text(&p["state"]), text(&p["message"])), ("notReached", "Not checked: the check ended at the errors of goals. Mend those first."));
    e.open("p/a/src/lib.rt");
    let p = e.panel("p/a/src/lib.rt", 5);
    assert_eq!((text(&p["state"]), text(&p["function"]["name"])), ("openGoals", "two"));
}
