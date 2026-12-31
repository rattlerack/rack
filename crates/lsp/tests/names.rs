//! Hover and go to definition in .rt files, over the protocol. The server is the real one, with a can and a toolchain's library
//! that are small, laid out as rack lays them out.

mod editor;

use std::fs;
use std::path::PathBuf;

use editor::{COMING, Editor, install, line, lock, text};
use rack_registrytest::{Library, digest};
use serde_json::{Value, json};

const BITE: &str = "//! Bites.

/// The bite of `value`, see [here](https://example.test/a) and ![a picture](https://example.test/b.png).
/// <img src=x>
#[total]
pub fn bite(value: &[u8]) -> u8
    requires { value.now.length ≤ 4 }
    -- not a clause
    ensures  { result ≡ specs.bite value.now }
{
    helper()
}

fn helper() -> u8 { 0 }

pub struct Tooth { pub length: u8, root: u8 }
";

const OWN: &str = "//! Own.
use hexbite::{Tooth, bite};

mod inner;

/// Twice.
pub fn twice(x: u8) -> u8
    ensures { result ≡ 2 }
{
    let v = inner::shown(x);
    bite(&[v]) + x.twice()
}

fn made() -> Option<u8> { None }
";

const INNER: &str = "pub fn shown(x: u8) -> u8 { x }\n";

fn able() -> Value {
    json!({"textDocument": {"hover": {"contentFormat": ["markdown", "plaintext"]}}, "experimental": {"rackGoals": true}})
}

fn can(version: &str, source: &str) -> Library {
    Library::new("hexbite", version, &[], source.into(), &["0.3.58"])
}

/// An editor of the project `own`, which uses the can `hexbite`.
fn open(name: &str, can_do: Value) -> Editor {
    let mut e = Editor::new(&format!("names-{name}"), can_do);
    e.project("p", "own");
    let manifest = e.text("p/rack.toml");
    e.put("p/rack.toml", &format!("{manifest}hexbite = \"1.0.0\"\n"));
    e.put("p/src/lib.rt", OWN);
    e.put("p/src/inner.rt", INNER);
    install(&e, "0.3.58", "One or none.");
    lock(&e, "0.3.58", &[can("1.0.0", BITE)]);
    e.answers(json!({"type": "result", "ok": true, "data": {}}));
    e.open("p/src/lib.rt");
    e.idle("p/src/lib.rt");
    e
}

/// The place of the name after the `^` in `around`, which the text has once.
fn place(uri: String, source: &str, around: &str) -> Value {
    let bare = around.replace('^', "");
    assert_eq!(source.matches(&bare).count(), 1, "{bare:?}");
    let before = &source[..source.find(&bare).unwrap() + around.find('^').unwrap()];
    let start = before.rfind('\n').map_or(0, |i| i + 1);
    json!({"textDocument": {"uri": uri}, "position": {"line": before.matches('\n').count(), "character": before[start..].encode_utf16().count()}})
}

/// What a hover shows of the names. A lock that changes is checked, and the types come after that.
fn of_names_alone(h: &Value) -> Option<String> {
    let shown = h["contents"]["value"].as_str()?.strip_suffix(COMING).map(str::trim_end).or(h["contents"]["value"].as_str())?;
    (!shown.is_empty()).then(|| shown.to_string())
}

fn hover(e: &mut Editor, file: &str, source: &str, around: &str) -> Option<String> {
    let at = place(e.uri(file), source, around);
    of_names_alone(&e.ask("textDocument/hover", at))
}

/// The file that a definition opens, its line from 1, and the text that it selects there.
fn definition(e: &mut Editor, file: &str, source: &str, around: &str) -> Option<(PathBuf, usize, String)> {
    let at = place(e.uri(file), source, around);
    let d = e.ask("textDocument/definition", at);
    if d.is_null() {
        return None;
    }
    let (d, file) = (&d[0], PathBuf::from(text(&d[0]["uri"]).strip_prefix("file://").unwrap()));
    let whole = fs::read_to_string(&file).unwrap();
    let units: Vec<u16> = whole.lines().nth(line(d) - 1).unwrap_or("").encode_utf16().collect();
    let at = |end: &str| d["range"][end]["character"].as_u64().unwrap() as usize;
    Some((file, line(d), String::from_utf16(&units[at("start")..at("end")]).unwrap()))
}

#[test]
fn a_can_s_function_is_shown_with_its_contract_word_for_word() {
    let mut e = open("can", able());
    let want = "```rattle
pub fn bite(value: &[u8]) -> u8
    requires { value.now.length ≤ 4 }
    -- not a clause
    ensures  { result ≡ specs.bite value.now }
```

`total`: it has to be proved to end, and without a panic

The bite of `value`, see [here](https://example.test/a) and [a picture](https://example.test/b.png).
&lt;img src=x>

`hexbite::bite` · hexbite 1.0.0 · `src/lib.rt:6`";
    for around in ["{Tooth, ^bite}", "    ^bite(&[v])", "    bit^e(&[v])"] {
        assert_eq!(hover(&mut e, "p/src/lib.rt", OWN, around).as_deref(), Some(want), "{around}");
    }
    // Its users see no private field.
    let tooth = hover(&mut e, "p/src/lib.rt", OWN, "{^Tooth, bite}").unwrap();
    assert!(tooth.contains("pub length: u8,") && !tooth.contains("root"), "{tooth}");
    // Its file is there for the editor to open, and nobody writes it by accident.
    let (file, at, name) = definition(&mut e, "p/src/lib.rt", OWN, "    ^bite(&[v])").unwrap();
    assert!(file.starts_with(e.cans("p")) && file.ends_with("src/lib.rt"), "{}", file.display());
    assert_eq!((at, name.as_str(), fs::read_to_string(&file).unwrap().as_str()), (6, "bite", BITE));
    assert!(fs::metadata(&file).unwrap().permissions().readonly());
}

#[test]
fn the_projects_own_items_and_the_librarys_are_shown() {
    let mut e = open("own", able());
    assert_eq!(hover(&mut e, "p/src/lib.rt", OWN, "fn ^twice(").unwrap(), "```rattle\npub fn twice(x: u8) -> u8\n    ensures { result ≡ 2 }\n```\n\nTwice.\n\n`own::twice` · own 0.1.0 · `src/lib.rt:7`");
    assert_eq!(definition(&mut e, "p/src/lib.rt", OWN, "inner::^shown"), Some((e.dir.join("p/src/inner.rt"), 1, "shown".into())));
    assert_eq!(definition(&mut e, "p/src/lib.rt", OWN, "mod ^inner;"), Some((e.dir.join("p/src/inner.rt"), 1, "".into())));
    let shown = hover(&mut e, "p/src/lib.rt", OWN, "-> ^Option<u8>").unwrap();
    assert!(shown.contains("pub enum Option<T> {") && shown.contains("One or none.") && shown.ends_with("`core::option::Option` · Rattle 0.3.58 · `src/option.rt:2`"), "{shown}");
    assert_eq!(hover(&mut e, "p/src/lib.rt", OWN, "{ ^None }").unwrap(), "```rattle\nenum Option\nNone\n```\n\nNothing.\n\n`core::option::Option::None` · Rattle 0.3.58 · `src/option.rt:4`");
    assert_eq!(definition(&mut e, "p/src/lib.rt", OWN, "{ ^None }"), Some((e.dir.join("toolchains/0.3.58/rattle/library/core/src/option.rt"), 4, "None".into())));
}

#[test]
fn what_the_source_does_not_settle_shows_nothing() {
    let mut e = open("unsettled", able());
    // A method is of a value, whose type the source does not say; `x` is a local; `u8` has no source.
    for around in ["x.^twice()", "inner::shown(^x)", "made() -> Option<^u8>", "^ensures", "result ^≡"] {
        assert_eq!((hover(&mut e, "p/src/lib.rt", OWN, around), definition(&mut e, "p/src/lib.rt", OWN, around)), (None, None), "{around}");
    }
    // Two globs that both may have it, one of them a can that is not there.
    let two = "use hexbite::*;\nuse inner::*;\nmod inner;\nfn t() { bite(); shown(1) }\n";
    e.change("p/src/lib.rt", 2, two);
    assert_eq!(definition(&mut e, "p/src/lib.rt", two, "^shown(1)").map(|d| d.2), Some("shown".into()));
    e.change("p/src/lib.rt", 3, &two.replace("hexbite", "gone"));
    assert_eq!(hover(&mut e, "p/src/lib.rt", &two.replace("hexbite", "gone"), "^shown(1)"), None);
}

#[test]
fn a_text_that_is_not_saved_or_not_whole_is_read_as_it_is() {
    let mut e = open("unsaved", able());
    // Another file is not saved either, and 𝓁 is two units of the protocol's.
    e.open("p/src/inner.rt");
    e.change("p/src/inner.rt", 2, "/// New.\npub fn fresh() {}\n");
    let text = "use hexbite::bite;\nmod inner;\nfn t() { let s = \"𝓁\"; inner::fresh(); bite(); }\n\nfn u() {\n    if bite() {\n\nfn w() { t() }\n";
    e.change("p/src/lib.rt", 2, text);
    let shown = hover(&mut e, "p/src/lib.rt", text, "inner::^fresh").unwrap();
    assert!(shown.contains("pub fn fresh()") && shown.contains("New."), "{shown}");
    assert_eq!(e.text("p/src/inner.rt"), INNER, "the server writes no source");
    for (around, name) in [("fresh(); ^bite()", "hexbite::bite"), ("if ^bite()", "hexbite::bite"), ("fn w() { ^t()", "own::t")] {
        assert!(hover(&mut e, "p/src/lib.rt", text, around).is_some_and(|h| h.contains(&format!("`{name}`"))), "{around}");
    }
}

#[test]
fn a_file_of_a_can_or_of_the_library_is_read_and_not_checked() {
    let mut e = open("laid-out", able());
    let (file, ..) = definition(&mut e, "p/src/lib.rt", OWN, "    ^bite(&[v])").unwrap();
    let library = e.dir.join("toolchains/0.3.58/rattle/library/core/src/prelude.rt");
    for (file, around, name) in [(file, "    ^helper()", "hexbite::helper"), (library, "option::^Option::", "core::option::Option")] {
        let file = file.strip_prefix(&e.dir).unwrap().to_str().unwrap().to_string();
        e.open(&file);
        let uri = e.uri(&file);
        let marks = e.hear("marks", |m| m["method"] == "textDocument/publishDiagnostics" && m["params"]["uri"] == uri);
        assert_eq!(marks["params"]["diagnostics"], json!([]), "{file}");
        let source = e.text(&file);
        assert!(hover(&mut e, &file, &source, around).is_some_and(|h| h.contains(&format!("`{name}`"))), "{file}");
    }
    // Longer than the server takes to look for a project of a file that has none.
    std::thread::sleep(std::time::Duration::from_millis(2200));
    assert_eq!(e.text("runs").lines().collect::<Vec<_>>(), [e.dir.join("p").to_str().unwrap()]);
    // An editor that has only the can's file open.
    let mut other = e.beside(able());
    let file = fs::read_dir(e.cans("p")).unwrap().next().unwrap().unwrap().path().join("src/lib.rt");
    let file = file.strip_prefix(&e.dir).unwrap().to_str().unwrap().to_string();
    other.open(&file);
    assert!(hover(&mut other, &file, BITE, "    ^helper()").is_some());
}

#[test]
fn a_new_lock_and_a_new_toolchain_are_seen_by_a_server_that_runs() {
    let mut e = open("renewed", able());
    let from = |e: &mut Editor| hover(e, "p/src/lib.rt", OWN, "    ^bite(&[v])").map(|h| h.lines().last().unwrap().to_string());
    assert_eq!(from(&mut e).as_deref(), Some("`hexbite::bite` · hexbite 1.0.0 · `src/lib.rt:6`"));
    let of = |e: &Editor| fs::read_dir(e.cans("p")).unwrap().map(|f| f.unwrap().file_name().to_str().unwrap()[..13].to_string()).collect::<Vec<_>>();
    lock(&e, "0.3.58", &[can("1.1.0", &format!("\n{BITE}"))]);
    assert_eq!(from(&mut e).as_deref(), Some("`hexbite::bite` · hexbite 1.1.0 · `src/lib.rt:7`"));
    // The files of the one before are gone.
    assert_eq!(of(&e), ["hexbite-1.1.0"]);

    // A can that is not in the cache, and a toolchain that is not installed: the log says so once.
    let newest = can("1.2.0", BITE);
    lock(&e, "0.4.0", std::slice::from_ref(&newest));
    let archive = e.dir.join("cache/sha256").join(digest(&newest.archive().unwrap()));
    let aside = e.dir.join("aside");
    fs::rename(&archive, &aside).unwrap();
    let at = place(e.uri("p/src/lib.rt"), OWN, "    ^bite(&[v])");
    let id = e.send("textDocument/hover", at);
    let mut said = Vec::new();
    loop {
        let m = e.hear("answer", |m| m["id"] == id || m["method"] == "window/logMessage");
        if m["id"] == id {
            assert_eq!(of_names_alone(&m["result"]), None, "{m}");
            break;
        }
        said.push(text(&m["params"]["message"]).to_string());
    }
    assert!(said.len() == 2 && said.iter().any(|s| s.contains("hexbite@1.2.0 is not in the cache: run `rack fetch`")) && said.iter().any(|s| s.contains("no toolchain is installed")), "{said:?}");
    assert_eq!(hover(&mut e, "p/src/lib.rt", OWN, "-> ^Option<u8>"), None);
    fs::rename(&aside, &archive).unwrap();
    install(&e, "0.4.0", "Newer.");
    assert_eq!(from(&mut e).as_deref(), Some("`hexbite::bite` · hexbite 1.2.0 · `src/lib.rt:6`"));
    assert!(hover(&mut e, "p/src/lib.rt", OWN, "-> ^Option<u8>").is_some_and(|h| h.contains("Newer.") && h.contains("Rattle 0.4.0")));

    // A toolchain whose files are not as they were installed is not read.
    install(&e, "0.5.0", "Newest.");
    e.put("toolchains/0.5.0/rattle/library/core/src/option.rt", "pub enum Option<T> { None, Some(T) }");
    lock(&e, "0.5.0", &[newest]);
    assert_eq!(hover(&mut e, "p/src/lib.rt", OWN, "-> ^Option<u8>"), None);
}

/// Each lays the can out for itself, and none sees another's half.
#[test]
fn editors_of_one_project_do_not_meet() {
    let source = format!("{BITE}{}", (0..4000).map(|n| format!("/// Some words.\npub fn f{n}() {{}}\n")).collect::<String>());
    let e = open("beside", able());
    lock(&e, "0.3.58", &[can("2.0.0", &source)]);
    std::thread::scope(|s| {
        for _ in 0..4 {
            let mut other = e.beside(able());
            s.spawn(move || {
                other.open("p/src/lib.rt");
                let (file, ..) = definition(&mut other, "p/src/lib.rt", OWN, "    ^bite(&[v])").unwrap();
                for _ in 0..50 {
                    assert_eq!(fs::metadata(&file).unwrap().len() as usize, fs::read(&file).unwrap().len());
                }
            });
        }
    });
    let left: Vec<_> = fs::read_dir(e.cans("p")).unwrap().map(|f| f.unwrap().path()).collect();
    assert!(left.len() == 1 && fs::read_to_string(left[0].join("src/lib.rt")).unwrap() == source, "{left:?}");
}

#[test]
fn an_editor_that_draws_no_markdown_gets_plain_text() {
    let mut e = open("plain", json!({}));
    let at = place(e.uri("p/src/lib.rt"), OWN, "fn ^twice(");
    assert_eq!(e.ask("textDocument/hover", at)["contents"], json!({"kind": "plaintext", "value": "pub fn twice(x: u8) -> u8\n    ensures { result ≡ 2 }\n\nTwice.\n\nown::twice · own 0.1.0 · src/lib.rt:7"}));
}

/// A line of the log that is about what names lead to: that no types are shown before a check is another matter.
fn of_names(m: &Value) -> Option<String> {
    Some(text(&m["params"]["message"]).to_string()).filter(|l| !l.starts_with("no types are shown"))
}

/// A stranger's project may hold links of the names that rack once used in it. rack looks at none of them.
#[test]
fn nothing_of_the_project_is_followed_or_made() {
    let mut e = open("links", able());
    e.put("home/editor/cans/thesis.txt", "mine");
    std::os::unix::fs::symlink(e.dir.join("home"), e.dir.join("p/.rack")).unwrap();
    fn all(dir: &std::path::Path) -> Vec<std::path::PathBuf> {
        let mut found: Vec<_> = fs::read_dir(dir).unwrap().flatten().flat_map(|f| if f.file_type().unwrap().is_dir() { all(&f.path()) } else { vec![f.path()] }).collect();
        found.sort();
        found
    }
    let before = (all(&e.dir.join("home")), all(&e.dir.join("p")));
    assert!(hover(&mut e, "p/src/lib.rt", OWN, "    ^bite(&[v])").is_some());
    assert_eq!((all(&e.dir.join("home")), all(&e.dir.join("p"))), before);
}

#[test]
fn a_condition_and_a_files_name_draw_nothing() {
    let mut e = open("odd", able());
    let (odd, inner) = ("src/x` ![a](https:/e.test/p.png) `.rs", "#[cfg(feature = \"` ![a](https://e.test/p.png) `\")]\npub fn odd() {}\n");
    let own = format!("#[path = \"{}\"]\nmod strange;\nfn t() {{ strange::odd() }}\n", odd.strip_prefix("src/").unwrap());
    e.put(&format!("p/{odd}"), inner);
    // The check that began as the project was opened may have read its folder before this file was there.
    e.tell("textDocument/didClose", json!({"textDocument": {"uri": e.uri("p/src/lib.rt")}}));
    e.open("p/src/lib.rt");
    e.change("p/src/lib.rt", 2, &own);
    let shown = hover(&mut e, "p/src/lib.rt", &own, "strange::^odd").unwrap();
    let parts: Vec<&str> = shown.split("\n\n").collect();
    assert_eq!(parts[1], "``#[cfg(feature = \"` ![a](https://e.test/p.png) `\")]``");
    assert_eq!(parts[2], format!("`own::strange::odd` · own 0.1.0 · ``{odd}:2``"));
}

#[test]
fn a_crate_of_the_project_that_does_not_read_is_said_once() {
    let mut e = open("rootless", able());
    fs::rename(e.dir.join("p/src/lib.rt"), e.dir.join("p/src/other.rt")).unwrap();
    e.tell("textDocument/didClose", json!({"textDocument": {"uri": e.uri("p/src/lib.rt")}}));
    e.open("p/src/other.rt");
    let at = place(e.uri("p/src/other.rt"), OWN, "fn ^twice(");
    for want in [1, 0] {
        let id = e.send("textDocument/hover", at.clone());
        let mut log = Vec::new();
        loop {
            let m = e.hear("answer", |m| m["id"] == id || m["method"] == "window/logMessage");
            if m["id"] == id {
                assert_eq!(of_names_alone(&m["result"]), None, "{m}");
                break;
            }
            log.extend(of_names(&m));
        }
        assert!(log.len() == want && log.iter().all(|l| l.contains("own cannot be read: the crate has neither src/lib.rt nor src/lib.rs")), "{log:?}");
    }
}

// Each program of a package has its own names and its own `crate`: what lies in src/bin is no part of src/main.rt, nor of another program.
#[test]
fn a_program_of_src_bin_has_its_own_names() {
    let mut e = Editor::new("names-bins", able());
    e.project("p", "own");
    e.put("p/rack.toml", &e.text("p/rack.toml").replace("kind = \"lib\"", "kind = \"bin\""));
    let program = |about: &str| format!("mod inner;\nuse crate::inner::shown;\n\n/// {about}\nfn main() -> u8 {{\n    shown()\n}}\n");
    let inner = |about: &str| format!("/// {about}\npub fn shown() -> u8 {{ 0 }}\n");
    for (folder, whose) in [("src", "Of the package."), ("src/bin/worker", "Of the worker.")] {
        e.put(&format!("p/{folder}/main.rt"), &program(whose));
        e.put(&format!("p/{folder}/inner.rt"), &inner(whose));
    }
    let tiny = "/// Of the tiny one.\nfn shown() -> u8 { 0 }\n\nfn main() -> u8 {\n    shown()\n}\n";
    e.put("p/src/bin/tiny.rt", tiny);
    install(&e, "0.3.58", "One or none.");
    lock(&e, "0.3.58", &[]);
    e.answers(json!({"type": "result", "ok": true, "data": {}}));
    for (file, source, whose, leads) in [
        ("p/src/main.rt", program("Of the package."), "Of the package.", "p/src/inner.rt"),
        ("p/src/bin/worker/main.rt", program("Of the worker."), "Of the worker.", "p/src/bin/worker/inner.rt"),
        ("p/src/bin/tiny.rt", tiny.to_string(), "Of the tiny one.", "p/src/bin/tiny.rt"),
    ] {
        e.open(file);
        let shown = hover(&mut e, file, &source, "    ^shown()").unwrap_or_else(|| panic!("nothing is shown in {file}"));
        assert!(shown.contains(whose), "{file}: {shown}");
        assert_eq!(definition(&mut e, file, &source, "    ^shown()").unwrap().0, e.dir.join(leads), "{file}");
    }
}
