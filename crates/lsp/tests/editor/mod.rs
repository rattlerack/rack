//! An editor of a rack lsp that runs in this process. In place of rack's check the server runs a script that gives the answer it is told to, and
//! in place of a toolchain's rattle-names the script `types` of the editor's folder, where a test puts one.
#![allow(dead_code)]

use std::collections::BTreeMap;
use std::fs;
use std::io::{BufRead, BufReader, PipeWriter, Write};
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, channel};
use std::time::Duration;

use rack_registrytest::{Entry, Library, digest, inventory};
use rack_schema::{Lock, LockedCan, LockedMember};
use serde_json::{Value, json};

/// What hover says of a name that the toolchain's program is asked about later.
pub const COMING: &str = "What the types tell of this comes once rack is done with what it does in this project now, such as a check.";

pub fn text(v: &Value) -> &str {
    v.as_str().unwrap_or_else(|| panic!("{v} is no text"))
}

pub fn uri(file: &Path) -> String {
    format!("file://{}", file.display())
}

/// All that an editor can do for this server.
pub fn able() -> Value {
    json!({
        "window": {"showDocument": {"support": true}},
        "workspace": {"applyEdit": true, "workspaceEdit": {"documentChanges": true, "resourceOperations": ["create"]}},
        "experimental": {"rackGoals": true},
    })
}

fn homes(dir: &Path) -> rack_project::Homes {
    rack_project::Homes { projects: dir.join("kept/projects"), replaced: dir.join("kept/replaced") }
}

/// A project and an editor of it.
pub struct Editor {
    pub dir: PathBuf,
    to: Option<PipeWriter>,
    from: Receiver<Value>,
    server: Option<std::thread::JoinHandle<()>>,
    next: i64,
    pub said: Value,
    /// It made the folder, and removes it.
    made: bool,
}

impl Editor {
    pub fn new(name: &str, can: Value) -> Editor {
        let dir = std::env::temp_dir().join(format!("rack-goals-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let dir = dir.canonicalize().unwrap();
        let program = dir.join("rack");
        let script = format!("#!/bin/sh\ncase \"$*\" in *--antt*) exec cat > /dev/null;; *--types*) [ -e '{0}/types' ] || {{ echo 'nothing is prepared' >&2; exit 75; }}; ARGS=\"$*\" exec /bin/bash '{0}/types' '{0}';; esac\nwhile [ -e '{0}/hold' ]; do sleep 0.01; done\necho \"$PWD\" >> '{0}/runs'\ncat '{0}/answer'\n", dir.display());
        fs::write(&program, script).unwrap();
        fs::set_permissions(&program, fs::Permissions::from_mode(0o755)).unwrap();
        let mut e = Editor::start(dir, can);
        e.made = true;
        e
    }

    /// Another editor of the same folder, with a server of its own.
    pub fn beside(&self, can: Value) -> Editor {
        Editor::start(self.dir.clone(), can)
    }

    fn start(dir: PathBuf, can: Value) -> Editor {
        let program = dir.join("rack");
        let ((input, to), (output, out)) = (std::io::pipe().unwrap(), std::io::pipe().unwrap());
        let installs = dir.join("installs");
        let stores = rack_lsp::Stores { cache: rack_transport::Cas::new(dir.join("cache")), toolchains: dir.join("toolchains"), homes: homes(&dir) };
        let server = std::thread::spawn(move || {
            let setup = rack_lsp::Setup { program, version: "1", installs, stores, stop: Box::new(|| false) };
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
        let mut e = Editor { dir, to: Some(to), from, server: Some(server), next: 0, said: Value::Null, made: false };
        e.said = e.ask("initialize", json!({"capabilities": can}))["capabilities"].take();
        e.tell("initialized", json!({}));
        e
    }

    /// One with the project `goals`, its source open and checked.
    pub fn of(name: &str, source: &str, lib: Option<&str>, answer: Value) -> Editor {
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

    pub fn project(&self, folder: &str, name: &str) {
        self.put(&format!("{folder}/rack.toml"), &format!("schema = 1\nname = \"{name}\"\nkind = \"lib\"\nversion = \"0.1.0\"\ntoolchain = \"0.3.58\"\ndescription = \"d\"\nhomepage = \"https://example.test/x\"\nlicense = \"Apache-2.0\"\n\n[dependencies]\n"));
    }

    pub fn put(&self, file: &str, text: &str) {
        let at = self.dir.join(file);
        fs::create_dir_all(at.parent().unwrap()).unwrap();
        fs::write(at, text).unwrap();
    }

    /// Where the files of the cans of a project are laid out.
    pub fn cans(&self, project: &str) -> PathBuf {
        self.home(project).at("editor/cans")
    }

    /// What rack keeps of a project.
    pub fn home(&self, project: &str) -> rack_project::Home {
        homes(&self.dir).of(&self.dir.join(project)).unwrap()
    }

    pub fn text(&self, file: &str) -> String {
        fs::read_to_string(self.dir.join(file)).unwrap()
    }

    pub fn uri(&self, file: &str) -> String {
        uri(&self.dir.join(file))
    }

    /// What the next checks answer.
    pub fn answers(&self, answer: Value) {
        self.put("answer", &format!("{answer}\n"));
    }

    pub fn write(&mut self, m: Value) {
        let body = m.to_string();
        write!(self.to.as_mut().unwrap(), "Content-Length: {}\r\n\r\n{body}", body.len()).unwrap();
    }

    pub fn tell(&mut self, method: &str, params: Value) {
        self.write(json!({"jsonrpc": "2.0", "method": method, "params": params}));
    }

    pub fn hear(&mut self, what: &str, is: impl Fn(&Value) -> bool) -> Value {
        loop {
            let m = self.from.recv_timeout(Duration::from_secs(20)).unwrap_or_else(|e| panic!("no {what}: {e}"));
            if is(&m) {
                return m;
            }
        }
    }

    pub fn send(&mut self, method: &str, params: Value) -> i64 {
        self.next += 1;
        self.write(json!({"jsonrpc": "2.0", "id": self.next, "method": method, "params": params}));
        self.next
    }

    /// The whole answer to a request, an error too.
    pub fn answer(&mut self, id: i64) -> Value {
        self.hear("answer", |m| m["id"] == id && m["method"].is_null())
    }

    pub fn ask(&mut self, method: &str, params: Value) -> Value {
        let id = self.send(method, params);
        let m = self.answer(id);
        assert!(m["error"].is_null(), "{method}: {m}");
        m["result"].clone()
    }

    pub fn open(&mut self, file: &str) {
        let (uri, text) = (self.uri(file), self.text(file));
        self.tell("textDocument/didOpen", json!({"textDocument": {"uri": uri, "languageId": "x", "version": 1, "text": text}}));
    }

    pub fn change(&mut self, file: &str, version: i64, text: &str) {
        let uri = self.uri(file);
        self.tell("textDocument/didChange", json!({"textDocument": {"uri": uri, "version": version}, "contentChanges": [{"text": text}]}));
    }

    pub fn save(&mut self, file: &str, text: &str) {
        self.change(file, 2, text);
        self.put(file, text);
        let uri = self.uri(file);
        self.tell("textDocument/didSave", json!({"textDocument": {"uri": uri}}));
        self.checked();
    }

    pub fn changed(&mut self) {
        self.hear("rack/goalsChanged", |m| m["method"] == "rack/goalsChanged");
    }

    /// Waits until a check began and ended.
    pub fn checked(&mut self) {
        self.changed();
        self.changed();
    }

    /// Waits until no check runs of the project of a file that is open.
    pub fn idle(&mut self, file: &str) {
        let until = std::time::Instant::now() + Duration::from_secs(20);
        while self.panel(file, 1)["checking"] == true {
            assert!(std::time::Instant::now() < until, "the check does not end");
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    pub fn at(&self, file: &str, line: usize) -> Value {
        json!({"textDocument": {"uri": self.uri(file)}, "position": {"line": line - 1, "character": 0}})
    }

    /// The panel at a line, from 1.
    pub fn panel(&mut self, file: &str, line: usize) -> Value {
        let at = self.at(file, line);
        self.ask("rack/goals", at)
    }

    pub fn state(&mut self, line: usize) -> String {
        text(&self.panel("p/src/lib.rt", line)["state"]).to_string()
    }

    pub fn actions(&mut self, file: &str, line: usize) -> Vec<Value> {
        let at = json!({"line": line - 1, "character": 0});
        let params = json!({"textDocument": {"uri": self.uri(file)}, "range": {"start": at, "end": at}, "context": {"diagnostics": []}});
        self.ask("textDocument/codeAction", params).as_array().unwrap().clone()
    }

    pub fn starts(&mut self, proof: &str) -> i64 {
        let uri = self.uri("p/src/lib.rt");
        self.send("workspace/executeCommand", json!({"command": "rack.startProof", "arguments": [{"uri": uri, "proof": proof}]}))
    }

    /// Why a proof is not started. Nothing is asked of the editor then, and every file is as it was.
    pub fn refused(&mut self, proof: &str) -> String {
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
        if self.made {
            // What is laid out there is read-only.
            let _ = rack_project::remove_tree(&self.dir);
        }
        assert!(ended.is_ok() || std::thread::panicking());
    }
}

pub fn read(from: &mut impl BufRead) -> Option<Value> {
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
pub fn line(place: &Value) -> usize {
    place["range"]["start"]["line"].as_u64().unwrap() as usize + 1
}

/// The cans given, each with its archive in the cache, and a lock of them.
pub fn lock(e: &Editor, toolchain: &str, cans: &[Library]) {
    let locked = cans.iter().map(|c| {
        let archive = c.archive().unwrap();
        let sha = digest(&archive);
        fs::create_dir_all(e.dir.join("cache/sha256")).unwrap();
        fs::write(e.dir.join("cache/sha256").join(&sha), archive).unwrap();
        LockedCan { name: c.name.clone(), version: c.version.clone(), archive_sha256: sha, dependencies: c.deps.clone() }
    });
    let some = "0".repeat(64);
    let l = Lock {
        members: vec![LockedMember { folder: ".".into(), name: "own".into(), manifest_sha256: some.clone(), generated_module_sha256: some.clone(), generated_build_sha256: some.clone() }],
        registry_id: "11111111-1111-4111-8111-111111111111".into(),
        catalog_sequence: 1,
        catalog_payload_sha256: some.clone(),
        toolchain_id: toolchain.into(),
        toolchain_archive_sha256: some.clone(),
        bazel_version: "8.1.0".into(),
        cans: locked.collect(),
        upstream_inputs_sha256: some,
    };
    fs::write(e.dir.join("p/rack.lock"), rack_project::encode_lock(&l).unwrap()).unwrap();
}

/// Installs a toolchain that has nothing but the library, whose `Option` has these words, and a program that tells types, which is never run: the
/// script `types` stands in its place.
pub fn install(e: &Editor, id: &str, about: &str) {
    install_with(e, id, about, &[("bin/rattle-names", "")]);
}

/// The same with these files beside the library, and no others.
pub fn install_with(e: &Editor, id: &str, about: &str, beside: &[(&str, &str)]) {
    let files = [
        ("core/src/lib.rt", "pub mod prelude; pub mod option; mod macros;".to_string()),
        ("core/src/macros.rt", "/// Ends the program unless it holds.\n#[macro_export]\nmacro_rules! assert { ($c:expr) => { if $c {} }; }\n".into()),
        ("core/src/prelude.rt", "pub use crate::option::Option::{self, None, Some}; pub use crate::assert;".into()),
        ("core/src/option.rt", format!("/// {about}\npub enum Option<T> {{\n    /// Nothing.\n    None,\n    Some(T),\n}}\n")),
        ("std/src/lib.rt", "pub mod prelude; #[macro_export] macro_rules! assert { ($c:expr) => { if $c {} }; }".into()),
        ("std/src/prelude.rt", "pub mod unconfined { pub use crate::assert; }".into()),
    ];
    let beside = beside.iter().map(|(f, t)| (f.to_string(), Entry::file(*t)));
    let entries: BTreeMap<String, Entry> = files.into_iter().map(|(f, t)| (format!("rattle/library/{f}"), Entry::file(t))).chain(beside).collect();
    let dir = e.dir.join("toolchains").join(id);
    for (f, entry) in &entries {
        fs::create_dir_all(dir.join(f).parent().unwrap()).unwrap();
        fs::write(dir.join(f), &entry.body).unwrap();
    }
    fs::write(dir.join("files.sha256"), inventory(&entries)).unwrap();
}
