//! What an editor is told by `rack lsp`, over the protocol itself and on the real toolchain: a false contract, a compile
//! error and a right file; what a name leads to, in a can and in the library; which names fit where one is typed; the goals of a function, the start of a missing proof and the ways between the two; what rack cannot
//! check; and AnTT's hover, definition and formatting.

use std::fs;
use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, Stdio};
use std::sync::mpsc::{Receiver, channel};
use std::time::{Duration, Instant};

use rack_e2e::*;
use rack_registrytest::{Catalog, Outcome, fixtures, publish};
use serde_json::{Value, json};

/// How soon a hover with types, or a list of names, has to be there, 95 times of 100; and the first one.
const ANSWERED: Duration = Duration::from_millis(100);
const FIRST_ANSWERED: Duration = Duration::from_secs(1);
/// The first check prepares the toolchain and the project.
const FIRST: Duration = Duration::from_secs(300);
const SOON: Duration = Duration::from_secs(60);

/// An editor that has a rack lsp of its own.
struct Editor {
    child: Child,
    to: Option<ChildStdin>,
    from: Receiver<Value>,
    next: i64,
    /// What the server said of itself.
    heard: Vec<Value>,
}

impl Editor {
    /// Starts one as an editor does, which is no process of a scope.
    fn new(place: &Place, rack: &Path, dir: &Path) -> Editor {
        let mut c = place.command(rack, dir, &["lsp"]);
        c.env("XDG_RUNTIME_DIR", std::env::var_os("XDG_RUNTIME_DIR").expect("XDG_RUNTIME_DIR must name the user's runtime folder"));
        // The racks that it starts make scopes of their own, which are to be in the slice too.
        if let Ok(slice) = std::env::var("RACK_E2E_SLICE") {
            let bin = place.home.join("in-slice");
            fs::create_dir_all(&bin).unwrap();
            let run = bin.join("systemd-run");
            fs::write(&run, format!("#!/bin/sh\nexec /usr/bin/systemd-run --slice={slice} \"$@\"\n")).unwrap();
            fs::set_permissions(&run, std::os::unix::fs::PermissionsExt::from_mode(0o755)).unwrap();
            c.env("PATH", format!("{}:/usr/bin:/bin", bin.display()));
        }
        let mut child = c.stdin(Stdio::piped()).stdout(Stdio::piped()).spawn().unwrap();
        let mut stdout = BufReader::new(child.stdout.take().unwrap());
        let (send, from) = channel();
        std::thread::spawn(move || {
            while let Some(m) = read(&mut stdout) {
                if send.send(m).is_err() {
                    return;
                }
            }
        });
        let mut e = Editor { to: child.stdin.take(), child, from, next: 0, heard: vec![] };
        let edits = json!({"applyEdit": true, "workspaceEdit": {"documentChanges": true, "resourceOperations": ["create"]}});
        let said = e.ask("initialize", json!({"capabilities": {"window": {"workDoneProgress": true}, "workspace": edits}}), SOON);
        assert!(said["capabilities"]["hoverProvider"] == true && said["serverInfo"]["name"] == "rack", "{said}");
        e.tell("initialized", json!({}));
        e
    }

    fn write(&mut self, m: Value) {
        let body = m.to_string();
        let to = self.to.as_mut().unwrap();
        write!(to, "Content-Length: {}\r\n\r\n{body}", body.len()).unwrap();
        to.flush().unwrap();
    }

    fn tell(&mut self, method: &str, params: Value) {
        self.write(json!({"jsonrpc": "2.0", "method": method, "params": params}));
    }

    /// Waits for the first message that `found` gives something of.
    fn wait<T>(&mut self, what: &str, within: Duration, mut found: impl FnMut(&Value) -> Option<T>) -> T {
        let end = Instant::now() + within;
        loop {
            let left = end.saturating_duration_since(Instant::now());
            let m = self.from.recv_timeout(left).unwrap_or_else(|e| panic!("no {what} ({e}); heard {:#?}", self.heard));
            let it = found(&m);
            self.heard.push(m);
            if let Some(it) = it {
                return it;
            }
        }
    }

    fn ask(&mut self, method: &str, params: Value, within: Duration) -> Value {
        self.next += 1;
        let id = self.next;
        self.write(json!({"jsonrpc": "2.0", "id": id, "method": method, "params": params}));
        self.wait(method, within, |m| (m["id"] == id).then(|| m["result"].clone()))
    }

    fn open(&mut self, file: &Path) {
        let text = fs::read_to_string(file).unwrap();
        self.tell("textDocument/didOpen", json!({"textDocument": {"uri": uri(file), "languageId": "x", "version": 1, "text": text}}));
    }

    fn change(&mut self, file: &Path, text: &str) {
        self.tell("textDocument/didChange", json!({"textDocument": {"uri": uri(file), "version": 2}, "contentChanges": [{"text": text}]}));
    }

    fn save(&mut self, file: &Path, text: &str) {
        self.change(file, text);
        fs::write(file, text).unwrap();
        self.tell("textDocument/didSave", json!({"textDocument": {"uri": uri(file)}}));
    }

    /// The goal panel at the line of a file that holds `text`.
    fn panel(&mut self, file: &Path, source: &str, text: &str) -> Value {
        self.ask("rack/goals", json!({"textDocument": {"uri": uri(file)}, "position": position(source, text)}), SOON)
    }

    /// Has the first proof that can be started at `text` written into the file `lib`, as an editor does, and gives what it holds then.
    fn start_proof(&mut self, file: &Path, source: &str, text: &str, lib: &Path) -> String {
        let at = position(source, text);
        let actions = self.ask("textDocument/codeAction", json!({"textDocument": {"uri": uri(file)}, "range": {"start": at, "end": at}, "context": {"diagnostics": []}}), SOON);
        let command = &actions[0]["command"];
        self.next += 1;
        let id = self.next;
        self.write(json!({"jsonrpc": "2.0", "id": id, "method": "workspace/executeCommand", "params": {"command": command["command"], "arguments": command["arguments"]}}));
        let asked = self.wait("edit", SOON, |m| (m["method"] == "workspace/applyEdit").then(|| m.clone()));
        let changes = asked["params"]["edit"]["documentChanges"].as_array().unwrap();
        assert_eq!(changes.len(), if lib.exists() { 1 } else { 2 }, "a file is made only where there is none: {changes:?}");
        let mut lines: Vec<String> = fs::read_to_string(lib).unwrap_or_default().split_inclusive('\n').map(str::to_string).chain([String::new()]).collect();
        for e in changes.last().unwrap()["edits"].as_array().unwrap().iter().rev() {
            assert!(e["range"]["start"] == e["range"]["end"] && e["range"]["start"]["character"] == 0, "{e}");
            lines[e["range"]["start"]["line"].as_u64().unwrap() as usize].insert_str(0, e["newText"].as_str().unwrap());
        }
        let written = lines.concat();
        fs::create_dir_all(lib.parent().unwrap()).unwrap();
        fs::write(lib, &written).unwrap();
        self.write(json!({"jsonrpc": "2.0", "id": asked["id"], "result": {"applied": true}}));
        self.wait("answer", SOON, |m| (m["id"] == id && m["method"].is_null()).then_some(()));
        written
    }

    /// What the file shows once a check has ended: the marks sent after its progress ended.
    fn checked(&mut self, file: &Path, within: Duration) -> Vec<Value> {
        self.wait("end of a check", within, |m| (m["method"] == "$/progress" && m["params"]["value"]["kind"] == "end").then_some(()));
        self.marks(file)
    }

    fn marks(&mut self, file: &Path) -> Vec<Value> {
        let uri = uri(file);
        self.wait(&format!("marks of {}", file.display()), SOON, |m| (m["method"] == "textDocument/publishDiagnostics" && m["params"]["uri"] == uri).then(|| m["params"]["diagnostics"].as_array().unwrap().clone()))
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

fn uri(file: &Path) -> String {
    format!("file://{}", file.display())
}

/// The line that a mark starts on, from 1.
fn line(mark: &Value) -> usize {
    mark["range"]["start"]["line"].as_u64().unwrap() as usize + 1
}

fn line_of(source: &str, text: &str) -> usize {
    source.lines().position(|l| l.contains(text)).unwrap_or_else(|| panic!("no line holds {text:?}")) + 1
}

fn position(source: &str, text: &str) -> Value {
    let at = source.lines().nth(line_of(source, text) - 1).unwrap();
    json!({"line": line_of(source, text) - 1, "character": at[..at.find(text).unwrap()].encode_utf16().count()})
}

/// What is typed and not saved is answered with its types, where the toolchain has rattle-names: a local, a method of the library and one of a crate
/// that does not compile. Where it has none, the source alone answers.
fn types_are_told(e: &mut Editor, source: &Path, good: &str, there: bool) {
    let typed = good.replacen("        low\n", "        let least = Some(low).unwrap_or(1);\n        least\n", 1).replacen("#[test]", "mod many;\n\n#[test]", 1);
    let at = |text: &str, line: &str, word: &str| {
        let mut p = position(text, line);
        p["character"] = json!(p["character"].as_u64().unwrap() + line.find(word).unwrap() as u64);
        json!({"textDocument": {"uri": uri(source)}, "position": p})
    };
    e.change(source, &typed);
    let begin = Instant::now();
    let local = e.ask("textDocument/hover", at(&typed, "        least\n".trim_end(), "least"), SOON);
    let first = begin.elapsed();
    let method = "let least = Some(low).unwrap_or(1);";
    if !there {
        assert!(local.is_null(), "{local}");
        e.change(source, good);
        return;
    }
    assert!(text(&local["contents"]["value"]).contains("least: u8"), "{local}");
    assert!(first <= FIRST_ANSWERED, "the first answer took {first:?}");
    let hover = e.ask("textDocument/hover", at(&typed, method, "unwrap_or"), SOON);
    assert!(text(&hover["contents"]["value"]).contains("fn unwrap_or") && text(&hover["contents"]["value"]).contains("Gives u8 here"), "{hover}");
    let to = e.ask("textDocument/definition", at(&typed, method, "unwrap_or"), SOON);
    assert!(to[0]["uri"].as_str().is_some_and(|u| u.contains("/library/core/")), "{to}");

    // Every key that is typed is another text of the crate.
    let mut times: Vec<Duration> = (0..100).map(|n| {
        let typed = typed.replacen("unwrap_or(1)", &format!("unwrap_or({n})"), 1);
        e.change(source, &typed);
        let begin = Instant::now();
        let hover = e.ask("textDocument/hover", at(&typed, &format!("let least = Some(low).unwrap_or({n});"), "least"), SOON);
        assert!(text(&hover["contents"]["value"]).contains("least: u8"), "{hover}");
        begin.elapsed()
    }).collect();
    times.sort();
    println!("types: the first answer in {first:?}, 95 of 100 within {:?}, the last in {:?}", percentile95(&times), times[99]);
    assert!(percentile95(&times) <= ANSWERED, "{times:?}");

    // An error elsewhere takes nothing away, and one in a declaration is told of.
    let broken = typed.replacen("        high\n", "        hig(\n", 1);
    e.change(source, &broken);
    let local = e.ask("textDocument/hover", at(&broken, "        least\n".trim_end(), "least"), SOON);
    assert!(local.is_null() || text(&local["contents"]["value"]).contains("From before the error in src/lib.rt"), "{local}");
    let hostile = format!("{typed}\nfn deep() {{ {} }}\n", "(".repeat(200_000));
    e.change(source, &hostile);
    e.ask("textDocument/hover", at(&hostile, method, "unwrap_or"), SOON);
    e.change(source, &typed.replacen("least", "lowest", 2));
    e.ask("textDocument/hover", json!({"textDocument": {"uri": uri(source)}, "position": position(good, "pub fn clamp")}), SOON);
    e.change(source, good);
}

/// Where a name is typed, what fits there is offered: after a `.` with the toolchain's rattle-names alone, and macros, functions and what a header
/// takes without it too.
fn names_are_offered(e: &mut Editor, source: &Path, good: &str, there: bool) {
    // At the `^`, which no text has.
    let offered = |e: &mut Editor, marked: &str| {
        let before = &marked[..marked.find('^').unwrap()];
        let start = before.rfind('\n').map_or(0, |n| n + 1);
        let position = json!({"line": before.matches('\n').count(), "character": before[start..].encode_utf16().count()});
        e.change(source, &marked.replacen('^', "", 1));
        let begin = Instant::now();
        let list = e.ask("textDocument/completion", json!({"textDocument": {"uri": uri(source)}, "position": position}), SOON);
        (list["items"].as_array().unwrap().clone(), begin.elapsed())
    };
    let named = |items: &[Value], name: &str| items.iter().find(|i| i["label"] == name).cloned();
    let body = |line: &str| good.replacen("        low\n", &format!("        {line}\n        low\n"), 1);

    let (items, _) = offered(e, &body("cla^"));
    let clamp = named(&items, "clamp").unwrap_or_else(|| panic!("{items:?}"));
    assert!(text(&clamp["detail"]).starts_with("fn clamp("), "{clamp}");
    let whole = e.ask("completionItem/resolve", clamp, SOON);
    assert!(text(&whole["documentation"]["value"]).contains("ensures"), "{whole}");
    assert!(named(&offered(e, &body("asser^")).0, "assert").is_some());
    let header = format!("{good}\nfn other(x: Opt^) {{}}\n");
    assert!(named(&offered(e, &header).0, "Option").is_some());

    let (items, _) = offered(e, &body("let least = Some(low).unw^;"));
    if there {
        let method = named(&items, "unwrap_or").unwrap_or_else(|| panic!("{items:?}"));
        assert!(text(&method["detail"]).contains("fn unwrap_or(self"), "{method}");
        let (items, _) = offered(e, &body("let all: Vec<u8> = Vec::new(); all.pu^"));
        assert!(named(&items, "push").is_some_and(|p| text(&p["detail"]).contains("needs mut")), "{items:?}");
        let mut times: Vec<Duration> = (0..100).map(|n| {
            let (items, took) = offered(e, &body(&format!("let least = Some({n}).unw^;")));
            assert!(named(&items, "unwrap_or").is_some(), "{items:?}");
            took
        }).collect();
        times.sort();
        println!("names: 95 of 100 lists within {:?}, the last in {:?}", percentile95(&times), times[99]);
        assert!(percentile95(&times) <= ANSWERED, "{times:?}");
    } else {
        assert!(items.is_empty(), "{items:?}");
    }
    e.change(source, good);
}

pub fn an_editor_is_told_what_a_check_finds() -> Outcome {
    let (rack, archive) = real_toolchain()?;
    let origin = public_origin()?;
    let manifest = manifest_of(&archive);
    let issued = a_minute_ago();
    let toolchain = publish_toolchain(&origin, &manifest, &archive, issued);
    let base: Vec<_> = fixtures(&manifest.id, "0.9.0").into_iter().filter(|l| l.name == "base" && l.version == "1.0.0").collect();
    deploy(&origin, &Catalog { sequence: 1, issued, previous: None, toolchains: vec![toolchain], cans: publish(Some(&origin), &base, issued).unwrap(), files: vec![], before: None, before_cans: None });
    let site = Site::new("e2e-editor", &origin);
    let a = site.place("a");
    a.rack(&rack, 0, &["toolchain", "install", &manifest.id]);
    a.rack(&rack, 0, &["toolchain", "default", &manifest.id]);
    let work = a.work();
    a.cli(&rack, &work, 0, &["init", "clamps", "--kind", "lib"]);
    let project = work.join("clamps");
    let (source, spec, lock): (PathBuf, PathBuf, PathBuf) = (project.join("src/lib.rt"), project.join("specs/Lib.antt"), project.join("rack.lock"));
    let good = fs::read_to_string(&source).unwrap();
    // No module of the crate until it is typed into the root.
    let many: String = (0..2_000).map(|n| format!("/// The {n}th.\npub fn at_{n}(x: u8) -> u8 {{\n    let next = Some(x).unwrap_or({});\n    if next < x {{ x }} else {{ next }}\n}}\n\n", n % 200)).collect();
    fs::write(project.join("src/many.rt"), &many).unwrap();

    // Without a lock nothing is checked, and both files and the manifest say so.
    let mut e = Editor::new(&a, &rack, &work);
    e.open(&source);
    let not_checked = |marks: &[Value]| marks.iter().any(|m| m["code"] == "STALE_LOCK" && m["severity"] == 1 && text(&m["message"]).contains("`rack lock`"));
    let marks = e.checked(&source, FIRST);
    assert!(not_checked(&marks), "{marks:?}");
    e.wait("message", SOON, |m| (m["method"] == "window/showMessage" && text(&m["params"]["message"]).contains("`rack lock`")).then_some(()));

    // Locked in a terminal, it is checked with nothing saved, and is right.
    a.cli(&rack, &project, 0, &["lock"]);
    assert!(lock.is_file());
    assert_eq!(e.checked(&source, FIRST), [Value::Null; 0], "a right file");
    let has_types = a.home.join("data/rattlerack/toolchains").join(&manifest.id).join("bin/rattle-names").is_file();
    types_are_told(&mut e, &source, &good, has_types);
    names_are_offered(&mut e, &source, &good, has_types);

    // A false contract: the error at the function, and the goal at the code that has to meet it, with values that break it.
    let wrong = good.replacen("ensures { result ≡ specs.clamped value low high }", "ensures { result ≡ value }", 1);
    e.save(&source, &wrong);
    let marks = e.checked(&source, SOON);
    let returned = wrong.lines().position(|l| l == "        value").unwrap() + 2;
    let told: Vec<(usize, &str)> = marks.iter().map(|m| (line(m), text(&m["message"]))).collect();
    assert!(told.len() == 2 && told[0].0 == line_of(&wrong, "fn clamp") && told[0].1.starts_with("`clamp` has goals"), "{told:?}");
    assert!(told[1].0 == returned && told[1].1.starts_with("not proved when `clamp` returns") && told[1].1.contains("known.args.value"), "{told:?}");

    // The panel has the same goal in its parts, with all that is known there.
    let p = e.panel(&source, &wrong, "if value < low");
    let goal = &p["goals"][0];
    assert!(p["state"] == "openGoals" && p["function"]["name"] == "clamp" && goal["statement"] == "result ≡ value" && line(&goal["location"]) == returned, "{p}");
    assert!(text(&goal["known"]).contains("args : { value : ℕ; low : ℕ; high : ℕ; }") && text(&goal["why"]).contains("known.args.value"), "{p}");

    // The start of its proof goes into the file that rack init made. The next check reads that file and what it imports, and
    // refuses only the proof: the contract is still false. It leads from the function to the proof, and back.
    let lib = project.join("proofs/Lib.antt");
    let (made, started) = (fs::read_to_string(&lib).unwrap(), e.start_proof(&source, &wrong, "if value < low", &lib));
    assert!(started.contains("pub clamp-returns {𝓁} : clamp-returns-goal {𝓁}") && made.lines().all(|l| started.contains(l)), "{started}");
    e.save(&source, &wrong);
    e.checked(&source, SOON);
    let p = e.panel(&source, &wrong, "if value < low");
    let errors = p["errors"].as_array().unwrap();
    assert!(p["state"] == "proofFails" && errors.len() == 1 && errors[0]["proof"] == "clamp-returns" && p["goals"][0]["lastSeen"] == true, "{p}");
    assert_eq!(line(&errors[0]["location"]), line_of(&started, "= grind_qf"), "{p}");
    e.open(&lib);
    let to = |file: &Path, source: &str, text: &str| json!({"textDocument": {"uri": uri(file)}, "position": position(source, text)});
    let proof = e.ask("textDocument/implementation", to(&source, &wrong, "fn clamp"), SOON);
    assert!(proof[0]["uri"] == uri(&lib) && line(&proof[0]) == line_of(&started, "pub clamp-returns"), "{proof}");
    let function = e.ask("textDocument/declaration", to(&lib, &started, "= grind_qf"), SOON);
    assert!(function[0]["uri"] == uri(&source) && line(&function[0]) == line_of(&wrong, "fn clamp"), "{function}");
    // With the right contract that very proof checks, and with an import that is there already nothing is imported twice.
    e.save(&source, &good);
    assert_eq!(e.checked(&source, SOON), [Value::Null; 0], "the started proof of a right contract");
    assert_eq!(e.panel(&source, &good, "fn clamp")["state"], "noOpenGoal");
    let imported: String = started.lines().take_while(|l| !l.starts_with("pub clamp-returns")).map(|l| format!("{l}\n")).collect();
    e.save(&lib, &imported);
    e.checked(&source, SOON);
    e.save(&source, &wrong);
    e.checked(&source, SOON);
    let again = e.start_proof(&source, &wrong, "if value < low", &lib);
    assert_eq!(again.matches("use clamp-returns-goal").count(), 1, "{again}");
    e.save(&lib, &again);
    e.checked(&source, SOON);
    assert_eq!(e.panel(&source, &wrong, "fn clamp")["errors"].as_array().unwrap().len(), 1, "a file that imports what it has");
    // With no proofs/ at all the file is made, and the lock is as fresh as before.
    e.tell("textDocument/didClose", json!({"textDocument": {"uri": uri(&lib)}}));
    fs::remove_dir_all(project.join("proofs")).unwrap();
    e.save(&source, &wrong);
    e.checked(&source, SOON);
    let alone = e.start_proof(&source, &wrong, "if value < low", &lib);
    e.save(&source, &wrong);
    e.checked(&source, SOON);
    let p = e.panel(&source, &wrong, "fn clamp");
    assert!(p["state"] == "proofFails" && alone.starts_with("from RattleGenerated.Prelude"), "{p}");
    fs::write(&lib, &made).unwrap();

    // A compile error takes their place, at its word.
    let broken = good.replacen("        value\n", "        valu\n", 1);
    e.save(&source, &broken);
    let marks = e.checked(&source, SOON);
    assert!(marks.len() == 1 && marks[0]["range"] == json!({"start": {"line": 13, "character": 8}, "end": {"line": 13, "character": 12}}), "{marks:?}");

    // Edited while it is checked, the file keeps what it showed: the answer's lines are not the text's. Saved, it is right.
    fs::write(&source, &wrong).unwrap();
    e.tell("textDocument/didSave", json!({"textDocument": {"uri": uri(&source)}}));
    e.change(&source, &format!("\n{broken}"));
    assert_eq!(e.checked(&source, SOON), marks);
    e.save(&source, &good);
    assert_eq!(e.checked(&source, SOON), [Value::Null; 0], "a mended file");

    // AnTT answers for the specs, with the toolchain's own files.
    let specs = fs::read_to_string(&spec).unwrap();
    e.open(&spec);
    let at = json!({"textDocument": {"uri": uri(&spec)}, "position": position(&specs, "cond (ltb value low)")});
    let hover = e.ask("textDocument/hover", at.clone(), SOON);
    assert!(text(&hover["contents"]["value"]).contains("cond"), "{hover}");
    let definition = e.ask("textDocument/definition", at, SOON);
    let found = PathBuf::from(text(&definition[0]["uri"]).trim_start_matches("file://"));
    assert!(found.starts_with(a.home.join("data")) && found.ends_with("Bool.antt") && found.is_file(), "{definition}");
    let odd = specs.replacen("clamped value low high = cond", "clamped value low high =    cond", 1);
    e.change(&spec, &odd);
    let edits = e.ask("textDocument/formatting", json!({"textDocument": {"uri": uri(&spec)}, "options": {"tabSize": 2, "insertSpaces": true}}), SOON);
    assert!(edits.as_array().is_some_and(|e| !e.is_empty()), "{edits}");
    e.change(&spec, &specs);

    // It holds nothing of the project: a build of it goes on beside an open editor.
    a.cli(&rack, &project, 0, &["check"]);

    // With its toolchain gone, the project is not shown as right; and nothing is downloaded.
    let record = a.home.join("data/rattlerack/installs").join(format!("{}.json", manifest.id));
    let aside = a.home.join("record.json");
    fs::rename(&record, &aside).unwrap();
    let marks = e.checked(&source, SOON);
    assert!(marks.len() == 1 && marks[0]["code"] == "TOOLCHAIN_MISSING" && text(&marks[0]["message"]).contains("`rack fetch`"), "{marks:?}");
    fs::rename(&aside, &record).unwrap();
    assert_eq!(e.checked(&source, SOON), [Value::Null; 0], "with its toolchain back");

    // A file of no project says so.
    let alone = work.join("alone.rt");
    fs::write(&alone, "fn f() {}\n").unwrap();
    e.open(&alone);
    let marks = e.marks(&alone);
    assert!(marks.len() == 1 && text(&marks[0]["message"]).contains("in no rack project"), "{marks:?}");

    // A server that is killed leaves no AnTT running.
    let layouts = a.kept(&project, "editor");
    let running = |want: usize, what: &str| {
        let start = Instant::now();
        // Each has a folder of its own there, beside the lock of all that are open.
        while fs::read_dir(&layouts).unwrap().filter(|e| e.as_ref().unwrap().path().is_dir()).count() != want {
            assert!(start.elapsed() < Duration::from_secs(20), "{what}");
            std::thread::sleep(Duration::from_millis(50));
        }
    };
    running(1, "the AnTT of the toolchain that is back does not run alone");
    e.child.kill().unwrap();
    e.child.wait().unwrap();
    running(0, "AnTT's server outlived rack lsp");

    // One whose editor closes its side ends too, and says that nobody told it to shut down.
    let mut e = Editor::new(&a, &rack, &work);
    e.open(&spec);
    running(1, "no AnTT for an open spec");
    drop(e.to.take());
    assert_eq!(e.child.wait().unwrap().code(), Some(1));
    running(0, "AnTT's server outlived its editor");

    // A name in a .rt file leads into the locked can and into the toolchain's own library.
    a.cli(&rack, &work, 0, &["init", "levels", "--kind", "lib"]);
    let levels = work.join("levels");
    a.cli(&rack, &levels, 0, &["add", "base@1.0.0"]);
    a.cli(&rack, &levels, 0, &["lock"]);
    let (source, code) = (levels.join("src/lib.rt"), "use base::level;\n\npub fn known() -> Option<u8> {\n    Some(level())\n}\n");
    fs::write(&source, code).unwrap();
    let mut e = Editor::new(&a, &rack, &work);
    e.open(&source);
    let named = |e: &mut Editor, before: &str, name: &str| {
        let mut at = position(code, &format!("{before}{name}"));
        at["character"] = (at["character"].as_u64().unwrap() + before.len() as u64).into();
        let at = json!({"textDocument": {"uri": uri(&source)}, "position": at});
        let (hover, definition) = (e.ask("textDocument/hover", at.clone(), SOON), e.ask("textDocument/definition", at, SOON));
        let file = PathBuf::from(text(&definition[0]["uri"]).trim_start_matches("file://"));
        let declared = fs::read_to_string(&file).unwrap().lines().nth(line(&definition[0]) - 1).unwrap().to_string();
        (text(&hover["contents"]["value"]).to_string(), file, declared)
    };
    let (hover, file, declared) = named(&mut e, "Some(", "level");
    assert!(hover.contains("pub fn level() -> u8\n    ensures { result ≡ 10 }") && hover.contains("This release's level."), "{hover}");
    assert!(file.starts_with(a.kept(&levels, "editor/cans")) && declared == "pub fn level() -> u8", "{}: {declared}", file.display());
    let (hover, file, declared) = named(&mut e, "-> ", "Option");
    assert!(hover.contains("enum Option<T>") && hover.contains(&format!("Rattle {}", manifest.id)), "{hover}");
    assert!(file.starts_with(a.home.join("data/rattlerack/toolchains")) && declared.contains("enum Option<T>"), "{}: {declared}", file.display());
    drop(e.to.take());
    assert_eq!(e.child.wait().unwrap().code(), Some(1));
    Ok(())
}
