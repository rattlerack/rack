//! Hover and go to definition in .rt files, over the protocol. The server is the real one, with a can and a toolchain's library
//! that are small, laid out as rack lays them out.

mod editor;

use std::collections::BTreeMap;
use std::fs;
use std::path::PathBuf;

use editor::{Editor, line, text};
use rack_registrytest::{Entry, Library, digest, inventory};
use rack_schema::{Lock, LockedCan, LockedMember};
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

/// The cans given, each with its archive in the cache, and a lock of them.
fn lock(e: &Editor, toolchain: &str, cans: &[Library]) {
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

fn can(version: &str, source: &str) -> Library {
    Library::new("hexbite", version, &[], source.into(), &["0.3.58"])
}

/// Installs a toolchain that has nothing but the library, whose `Option` has these words.
fn install(e: &Editor, id: &str, about: &str) {
    let files = [
        ("core/src/lib.rt", "pub mod prelude; pub mod option;".to_string()),
        ("core/src/prelude.rt", "pub use crate::option::Option::{self, None, Some};".into()),
        ("core/src/option.rt", format!("/// {about}\npub enum Option<T> {{\n    /// Nothing.\n    None,\n    Some(T),\n}}\n")),
        ("std/src/lib.rt", "pub mod prelude;".into()),
        ("std/src/prelude.rt", "pub mod unconfined {}".into()),
    ];
    let entries: BTreeMap<String, Entry> = files.into_iter().map(|(f, t)| (format!("rattle/library/{f}"), Entry::file(t))).collect();
    let dir = e.dir.join("toolchains").join(id);
    for (f, entry) in &entries {
        fs::create_dir_all(dir.join(f).parent().unwrap()).unwrap();
        fs::write(dir.join(f), &entry.body).unwrap();
    }
    fs::write(dir.join("files.sha256"), inventory(&entries)).unwrap();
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

fn hover(e: &mut Editor, file: &str, source: &str, around: &str) -> Option<String> {
    let at = place(e.uri(file), source, around);
    let h = e.ask("textDocument/hover", at);
    (!h.is_null()).then(|| text(&h["contents"]["value"]).to_string())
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
    assert!(file.starts_with(e.dir.join("p/.rack/editor/cans")) && file.ends_with("src/lib.rt"), "{}", file.display());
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
    e.checked();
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
    let file = fs::read_dir(e.dir.join("p/.rack/editor/cans")).unwrap().next().unwrap().unwrap().path().join("src/lib.rt");
    let file = file.strip_prefix(&e.dir).unwrap().to_str().unwrap().to_string();
    other.open(&file);
    assert!(hover(&mut other, &file, BITE, "    ^helper()").is_some());
}

#[test]
fn a_new_lock_and_a_new_toolchain_are_seen_by_a_server_that_runs() {
    let mut e = open("renewed", able());
    let from = |e: &mut Editor| hover(e, "p/src/lib.rt", OWN, "    ^bite(&[v])").map(|h| h.lines().last().unwrap().to_string());
    assert_eq!(from(&mut e).as_deref(), Some("`hexbite::bite` · hexbite 1.0.0 · `src/lib.rt:6`"));
    let of = |e: &Editor| fs::read_dir(e.dir.join("p/.rack/editor/cans")).unwrap().map(|f| f.unwrap().file_name().to_str().unwrap()[..13].to_string()).collect::<Vec<_>>();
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
            assert!(m["result"].is_null(), "{m}");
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
    let left: Vec<_> = fs::read_dir(e.dir.join("p/.rack/editor/cans")).unwrap().map(|f| f.unwrap().path()).collect();
    assert!(left.len() == 1 && fs::read_to_string(left[0].join("src/lib.rt")).unwrap() == source, "{left:?}");
}

#[test]
fn an_editor_that_draws_no_markdown_gets_plain_text() {
    let mut e = open("plain", json!({}));
    let at = place(e.uri("p/src/lib.rt"), OWN, "fn ^twice(");
    assert_eq!(e.ask("textDocument/hover", at)["contents"], json!({"kind": "plaintext", "value": "pub fn twice(x: u8) -> u8\n    ensures { result ≡ 2 }\n\nTwice.\n\nown::twice · own 0.1.0 · src/lib.rt:7"}));
}

/// What the log says while a name is hovered over, and what is shown.
fn said(e: &mut Editor, around: &str) -> (Vec<String>, Value) {
    let at = place(e.uri("p/src/lib.rt"), OWN, around);
    let id = e.send("textDocument/hover", at);
    let mut said = Vec::new();
    loop {
        let m = e.hear("answer", |m| m["id"] == id || m["method"] == "window/logMessage");
        if m["id"] == id {
            return (said, m["result"].clone());
        }
        said.push(text(&m["params"]["message"]).to_string());
    }
}

/// A stranger's project may hold a link where rack keeps its own files. Nothing is made or removed through it.
#[track_caller]
fn a_link_is_not_followed(name: &str, link: &str) {
    let mut e = open(name, able());
    // What a person has elsewhere, in folders of the names that rack uses.
    let kept = ["thesis.txt", "cans/thesis.txt", "editor/cans/thesis.txt", "hexbite-0.9.0-000000000000/src/lib.rt"];
    for file in kept {
        e.put(&format!("home/{file}"), "mine");
    }
    let count = |e: &Editor| {
        fn all(dir: &std::path::Path) -> usize {
            fs::read_dir(dir).unwrap().flatten().map(|f| if f.path().is_dir() { 1 + all(&f.path()) } else { 1 }).sum()
        }
        all(&e.dir.join("home"))
    };
    let before = count(&e);
    let at = e.dir.join("p").join(link);
    fs::create_dir_all(at.parent().unwrap()).unwrap();
    std::os::unix::fs::symlink(e.dir.join("home"), &at).unwrap();
    let (log, shown) = said(&mut e, "    ^bite(&[v])");
    for file in kept {
        assert_eq!(fs::read_to_string(e.dir.join("home").join(file)).ok().as_deref(), Some("mine"), "{file} behind {link}");
    }
    assert_eq!(count(&e), before, "something was made behind {link}");
    assert!(shown.is_null(), "{shown}");
    assert!(log.len() == 1 && log[0].contains(&format!("{link} is not a folder")), "{log:?}");
    // It is said once, and the project's own names are shown all the same.
    let (log, shown) = said(&mut e, "fn ^twice(");
    assert!(log.is_empty() && !shown.is_null(), "{log:?} {shown}");
    // Once there is no link, there are the cans.
    fs::remove_file(&at).unwrap();
    assert!(hover(&mut e, "p/src/lib.rt", OWN, "    ^bite(&[v])").is_some());
}

#[test]
fn a_link_in_place_of_racks_folder_is_not_followed() {
    a_link_is_not_followed("link-rack", ".rack");
}

#[test]
fn a_link_in_place_of_the_editors_folder_is_not_followed() {
    a_link_is_not_followed("link-editor", ".rack/editor");
}

#[test]
fn a_link_in_place_of_the_cans_folder_is_not_followed() {
    a_link_is_not_followed("link-cans", ".rack/editor/cans");
}

#[test]
fn a_condition_and_a_files_name_draw_nothing() {
    let mut e = open("odd", able());
    let (odd, inner) = ("src/x` ![a](https:/e.test/p.png) `.rs", "#[cfg(feature = \"` ![a](https://e.test/p.png) `\")]\npub fn odd() {}\n");
    let own = format!("#[path = \"{}\"]\nmod strange;\nfn t() {{ strange::odd() }}\n", odd.strip_prefix("src/").unwrap());
    e.put(&format!("p/{odd}"), inner);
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
                assert!(m["result"].is_null(), "{m}");
                break;
            }
            log.push(text(&m["params"]["message"]).to_string());
        }
        assert!(log.len() == want && log.iter().all(|l| l.contains("own cannot be read: the crate has neither src/lib.rt nor src/lib.rs")), "{log:?}");
    }
}
