//! Hover and go to definition with what a toolchain's rattle-names says, over the protocol. The server is the real one; the program is a
//! script that gives, at a byte of a file, the answer that the test wrote down for it.

mod editor;

use std::fs;
use std::time::{Duration, Instant};

use editor::{COMING, Editor, install, install_with, lock, text};
use rack_lsp::typing::program::{BUSY, FIRST};
use rack_registrytest::Library;
use serde_json::{Value, json};

const LIB: &str = "//! Own.

/// A tooth.
pub struct Tooth {
    pub length: u8,
}

impl Tooth {
    /// Grows it.
    pub fn grow(&self, by: u8) -> u8 { by }
}

pub fn chew(tooth: Tooth) -> u8 {
    let sum = tooth.grow(1);
    sum + tooth.length
}

/// Chews once.
fn once() -> u8 { 1 }

fn twice() -> u8 { once() }
";

/// Reads questions as the program does, notes each in `asked`, and answers with the file `said-<offset>`, or `list-<offset>` for a list; or as the
/// file `does` says.
const PROGRAM: &str = r#"export LC_ALL=C
echo start >> "$1/starts"
take() { it=; [ "$1" = 0 ] || IFS= read -r -d '' -n "$1" it; }
while read -r word a b c d e; do
  case $word in
    file) take "$a"; take "$b" ;;
    drop) take "$a" ;;
    at | list) take "$a"
      echo "$word $d $e" >> "$1/asked"
      [ -e "$1/does" ] && . "$1/does"
      said='{"n":@n,"version":@v,"none":"nothing is there","headers":"now"}'
      from=said; [ $word = list ] && from=list
      [ -e "$1/$from-$d" ] && said=$(< "$1/$from-$d")
      said=${said//@n/$b}; echo "${said//@v/$c}" ;;
  esac
done
"#;

fn able() -> Value {
    json!({"textDocument": {"hover": {"contentFormat": ["markdown", "plaintext"]}}, "experimental": {"rackGoals": true}})
}

fn open(name: &str) -> Editor {
    let mut e = opened(name, |_| ());
    // None is started while a check runs.
    e.idle("p/src/lib.rt");
    e
}

/// An editor whose project was just opened, so that its first check begins, after `before` did something to its folder.
fn opened(name: &str, before: impl FnOnce(&Editor)) -> Editor {
    let mut e = Editor::new(&format!("types-{name}"), able());
    e.project("p", "own");
    e.put("p/src/lib.rt", LIB);
    install(&e, "0.3.58", "One or none.");
    lock(&e, "0.3.58", &[]);
    e.put("types", PROGRAM);
    e.answers(json!({"type": "result", "ok": true, "data": {}}));
    before(&e);
    e.open("p/src/lib.rt");
    e
}

/// The byte after the `^` in `around`, which the text has once.
fn byte(source: &str, around: &str) -> usize {
    let bare = around.replace('^', "");
    assert_eq!(source.matches(&bare).count(), 1, "{bare:?}");
    source.find(&bare).unwrap() + around.find('^').unwrap()
}

/// Has the program say this of the word at a place, with its span.
fn says(e: &Editor, source: &str, around: &str, answer: Value) {
    let at = byte(source, around);
    let len = source[at..].find(|c: char| !c.is_alphanumeric() && c != '_').unwrap();
    let mut a = json!({"span": [at, at + len], "headers": "now"});
    a.as_object_mut().unwrap().extend(answer.as_object().unwrap().clone());
    let a = a.to_string();
    e.put(&format!("said-{at}"), &format!("{{\"n\":@n,\"version\":@v,{}", &a[1..]));
}

fn at(e: &Editor, source: &str, around: &str) -> Value {
    let before = &source[..byte(source, around)];
    let start = before.rfind('\n').map_or(0, |i| i + 1);
    json!({"textDocument": {"uri": e.uri("p/src/lib.rt")}, "position": {"line": before.matches('\n').count(), "character": before.len() - start}})
}

fn hover(e: &mut Editor, source: &str, around: &str) -> Option<String> {
    let at = at(e, source, around);
    let h = e.ask("textDocument/hover", at);
    (!h.is_null()).then(|| text(&h["contents"]["value"]).to_string())
}

/// The line from 0 and the characters that a definition selects.
fn definition(e: &mut Editor, source: &str, around: &str) -> Option<(u64, u64, u64)> {
    let at = at(e, source, around);
    let d = e.ask("textDocument/definition", at);
    let r = &d.get(0)?["range"];
    Some((r["start"]["line"].as_u64()?, r["start"]["character"].as_u64()?, r["end"]["character"].as_u64()?))
}

fn method() -> Value {
    json!({"kind": "method", "type": "u8", "item": {"crate": "own", "path": ["impl-Tooth", "grow"]}})
}

#[test]
fn what_only_the_types_tell_is_shown_and_gone_to() {
    let mut e = open("tells");
    says(&e, LIB, "tooth.^grow", method());
    let declared = byte(LIB, "let ^sum");
    says(&e, LIB, "    ^sum +", json!({"kind": "local", "type": "u8", "declared": [declared, declared + 3]}));
    says(&e, LIB, "+ tooth.^length", json!({"kind": "field", "field": "length", "type": "u8", "item": {"crate": "own", "path": ["Tooth"]}}));
    says(&e, LIB, "grow(^1)", json!({"kind": "expression", "type": "u8"}));

    let h = hover(&mut e, LIB, "tooth.^grow").unwrap();
    assert!(h.contains("impl Tooth") && h.contains("pub fn grow(&self, by: u8) -> u8") && h.contains("Grows it.") && h.contains("Gives `u8` here"), "{h}");
    assert_eq!(definition(&mut e, LIB, "tooth.^grow"), Some((9, 11, 15)));
    assert_eq!(hover(&mut e, LIB, "    ^sum +").unwrap(), "```rattle\nsum: u8\n```");
    assert_eq!(definition(&mut e, LIB, "    ^sum +"), Some((13, 8, 11)));
    assert_eq!(hover(&mut e, LIB, "+ tooth.^length").unwrap(), "```rattle\nlength: u8\n```\n\nA field of `own::Tooth`");
    assert_eq!(definition(&mut e, LIB, "+ tooth.^length"), Some((4, 8, 14)));
    assert_eq!(hover(&mut e, LIB, "grow(^1)").unwrap(), "```rattle\nu8\n```");
    assert_eq!(definition(&mut e, LIB, "grow(^1)"), None);
    // What the program does not know, and names alone do not, is nothing.
    assert_eq!(hover(&mut e, LIB, "let ^sum"), None);
    // One process answered all of it.
    assert_eq!(e.text("starts"), "start\n");
}

/// A type is shown and gone to wherever it stands, by the source alone: where the toolchain has no program for names, where that knows nothing of the
/// place, and where it says the same.
#[test]
fn a_type_is_shown_and_gone_to_where_it_is_used() {
    let source = "/// A tooth.
pub struct Tooth { pub length: u8 }

pub struct Jaw<'a> { first: Tooth, second: &'a Tooth, third: &'a mut Tooth, all: Option<Tooth> }

pub fn measured(tooth: &Tooth) -> u8 { tooth.length }
pub fn taken(tooth: Tooth, by: u8) -> u8 { by }
pub fn changed(tooth: &mut Tooth) -> &mut Tooth { tooth }
pub fn perhaps(tooth: Option<Tooth>) -> Option<Tooth> { tooth }
pub fn lent(tooth: &Tooth) -> &Tooth { tooth }
pub fn given(by: u8) -> Tooth { Tooth { length: by } }
pub fn named(tooth: &mut Tooth, other: Tooth) {
    let one: Tooth = other;
    let two: &Tooth = &one;
    let three: &mut Tooth = tooth;
    let four: Option<Tooth> = None;
}
";
    let places = [
        "measured(tooth: &^Tooth)", "taken(tooth: ^Tooth", "changed(tooth: &mut ^Tooth", "perhaps(tooth: Option<^Tooth>",
        "-> &mut ^Tooth", "-> Option<^Tooth>", "-> &^Tooth", "-> ^Tooth",
        "first: ^Tooth", "second: &'a ^Tooth", "third: &'a mut ^Tooth", "all: Option<^Tooth>",
        "one: ^Tooth", "two: &^Tooth", "three: &mut ^Tooth", "four: Option<^Tooth>",
    ];
    for (name, has_program, says_type) in [("without", false, false), ("silent", true, false), ("agreeing", true, true)] {
        let mut e = opened(&format!("used-{name}"), |e| {
            e.put("p/src/lib.rt", source);
            if !has_program {
                install_with(e, "0.3.58", "One or none.", &[]);
            }
        });
        e.idle("p/src/lib.rt");
        for around in places {
            if says_type {
                says(&e, source, around, json!({"kind": "type", "type": "Tooth", "item": {"crate": "own", "path": ["Tooth"]}}));
            }
            let h = hover(&mut e, source, around).unwrap_or_else(|| panic!("{name}: nothing is shown at {around}"));
            assert!(h.contains("pub struct Tooth { pub length: u8 }") && h.contains("A tooth."), "{name}: {around}: {h}");
            assert_eq!(definition(&mut e, source, around), Some((1, 11, 16)), "{name}: {around}");
        }
        assert_eq!(e.dir.join("asked").exists(), has_program, "{name}");
    }
}

#[test]
fn the_names_answer_stands_and_a_disagreement_is_logged() {
    let mut e = open("stands");
    says(&e, LIB, "{ ^once() }", json!({"kind": "function", "item": {"crate": "own", "path": ["chew"]}, "type": "bool"}));
    let place = at(&e, LIB, "{ ^once() }");
    let id = e.send("textDocument/hover", place);
    let logged = e.hear("log", |m| m["method"] == "window/logMessage" && m.to_string().contains("the first is shown"));
    assert!(text(&logged["params"]["message"]).contains("own::once") && text(&logged["params"]["message"]).contains("own::chew"), "{logged}");
    let h = e.answer(id)["result"]["contents"]["value"].to_string();
    assert!(h.contains("Chews once.") && !h.contains("bool") && !h.contains("chew"), "{h}");
    assert_eq!(definition(&mut e, LIB, "{ ^once() }"), Some((18, 3, 7)));
}

#[test]
fn headers_from_before_an_error_are_said_to_be() {
    let mut e = open("before");
    let mut a = method();
    a["headers"] = json!("before");
    a["error"] = json!({"path": "src/lib.rt", "offset": 3, "text": "expected `;` ![x](https://example.test/x.png)"});
    says(&e, LIB, "tooth.^grow", a.clone());
    let h = hover(&mut e, LIB, "tooth.^grow").unwrap();
    assert!(h.contains("Gives `u8` here") && h.contains("From before the error in `src/lib.rt`: ``expected `;` ![x](https://example.test/x.png)``"), "{h}");
    // What may be another since is not shown at all.
    a["doubt"] = json!(true);
    says(&e, LIB, "tooth.^grow", a);
    assert_eq!((hover(&mut e, LIB, "tooth.^grow"), definition(&mut e, LIB, "tooth.^grow")), (None, None));
}

#[test]
fn a_strangers_type_stays_in_its_block() {
    let mut e = open("block");
    says(&e, LIB, "grow(^1)", json!({"kind": "expression", "type": "A<\"```\"> ![x](https://example.test/x.png)"}));
    assert_eq!(hover(&mut e, LIB, "grow(^1)").unwrap(), "````rattle\nA<\"```\"> ![x](https://example.test/x.png)\n````");
}

/// A file that no editor has open changes with no word of it, as when a person takes another branch.
#[test]
fn a_file_that_changes_on_the_disk_is_read_again() {
    let mut e = open("disk");
    let own = format!("mod inner;\n{LIB}");
    let inner = |docs: &str| format!("/// {docs}\npub fn deep() -> u8 {{ 1 }}\n");
    e.put("p/src/inner.rt", &inner("As it was."));
    let own = own.replace("-> u8 { 1 }", "-> u8 { inner::deep() }");
    e.save("p/src/lib.rt", &own);
    e.put("does", "[ \"$path\" = \"\" ] || echo \"$path\" >> \"$1/given\"; path=");
    e.put("types", &PROGRAM.replace("take \"$a\"; take \"$b\" ;;", "take \"$a\"; path=\"$path $it\"; take \"$b\" ;;"));
    let shown = |e: &mut Editor| hover(e, &own, "inner::^deep()").unwrap();
    assert!(shown(&mut e).contains("As it was."));
    e.put("p/src/inner.rt", &inner("As it is."));
    assert!(shown(&mut e).contains("As it is."));
    fs::remove_file(e.dir.join("p/src/inner.rt")).unwrap();
    assert_eq!(hover(&mut e, &own, "inner::^deep()"), None);
    // The program was given each file once, and then only the one that changed.
    assert_eq!(e.text("given"), " src/inner.rt src/lib.rt\n src/inner.rt\n");
}

/// The answer to a question comes when the text, or the lock, is another already.
#[test]
fn an_answer_to_what_is_no_longer_there_is_not_shown() {
    for (name, relocked) in [("text", false), ("lock", true)] {
        let mut e = open(&format!("late-{name}"));
        says(&e, LIB, "tooth.^grow", method());
        e.put("does", "touch \"$1/asked\"; while [ -e \"$1/wait\" ]; do sleep 0.01; done");
        e.put("wait", "");
        let place = at(&e, LIB, "tooth.^grow");
        let id = e.send("textDocument/hover", place);
        let until = Instant::now() + Duration::from_secs(20);
        while !e.dir.join("asked").exists() {
            assert!(Instant::now() < until, "the program is not asked");
            std::thread::sleep(Duration::from_millis(5));
        }
        if relocked {
            lock(&e, "0.3.58", &[Library::new("hexbite", "1.0.0", &[], "".into(), &["0.3.58"])]);
        } else {
            e.change("p/src/lib.rt", 2, &LIB.replace("tooth.grow(1)", "tooth.grow(2)"));
            // The server has taken the change once it answers what comes after it.
            let of = json!({"textDocument": {"uri": e.uri("p/src/lib.rt")}, "position": {"line": 0, "character": 0}});
            e.ask("rack/goals", of);
        }
        fs::remove_file(e.dir.join("wait")).unwrap();
        assert!(e.answer(id)["result"].is_null(), "{name}");
    }
}

#[test]
fn a_program_that_ends_hangs_or_lies_never_ends_the_server() {
    for (name, does) in [("ends", "exit 1"), ("hangs", "exec sleep 1000"), ("lies", "echo '{\"n\":999}'"), ("noise", "head -c 600000 /dev/zero; continue")] {
        let mut e = open(name);
        e.put("does", does);
        let begin = Instant::now();
        // What the names settle is shown all the same.
        assert!(hover(&mut e, LIB, "{ ^once() }").unwrap().contains("Chews once."), "{name}");
        assert!(begin.elapsed() < Duration::from_secs(15), "{name}: {:?}", begin.elapsed());
        assert_eq!(hover(&mut e, LIB, "tooth.^grow"), None, "{name}");
        // The next text is asked about again, by a new process.
        fs::remove_file(e.dir.join("does")).unwrap();
        let next = LIB.replace("Own.", "Our.");
        says(&e, &next, "tooth.^grow", method());
        e.change("p/src/lib.rt", 2, &next);
        assert!(hover(&mut e, &next, "tooth.^grow").unwrap().contains("Grows it."), "{name}");
        assert_eq!(e.text("starts"), "start\nstart\n", "{name}");
    }
}

/// The first check of a project may take minutes, and holds what the program needs. Until it has ended a name is shown with the word that its type
/// comes, and then the type is there, though no text was edited.
#[test]
fn a_type_comes_after_a_first_check_however_long_it_takes() {
    let mut e = opened("long", |e| {
        e.put("hold", "");
        // As the real one, which waits for the check.
        e.put("types", &format!("while [ -e \"$1/hold\" ]; do sleep 0.01; done\n{PROGRAM}"));
        says(e, LIB, "tooth.^grow", method());
    });
    let began = Instant::now();
    for _ in 0..4 {
        assert_eq!(hover(&mut e, LIB, "tooth.^grow").as_deref(), Some(COMING));
    }
    let named = hover(&mut e, LIB, "{ ^once() }").unwrap();
    assert!(named.contains("Chews once.") && named.ends_with(COMING), "{named}");
    // What is no name has no type to come.
    for around in ["pub ^struct Tooth", "/// Grows ^it."] {
        assert_eq!(hover(&mut e, LIB, around), None, "{around}");
    }
    assert_eq!(definition(&mut e, LIB, "{ ^once() }"), Some((18, 3, 7)));
    assert_eq!(definition(&mut e, LIB, "tooth.^grow"), None);
    assert!(began.elapsed() < Duration::from_secs(5), "an answer waits for the check: {:?}", began.elapsed());

    std::thread::sleep((FIRST + Duration::from_millis(500)).saturating_sub(began.elapsed()));
    assert_eq!(hover(&mut e, LIB, "tooth.^grow").as_deref(), Some(COMING));
    fs::remove_file(e.dir.join("hold")).unwrap();
    e.idle("p/src/lib.rt");
    assert!(hover(&mut e, LIB, "tooth.^grow").unwrap().contains("Gives `u8` here"));
    assert!(hover(&mut e, LIB, "{ ^once() }").is_some_and(|h| h.contains("Chews once.") && !h.contains(COMING)));
    assert_eq!(e.text("starts"), "start\n");
}

/// The same where the project is held by a rack that this server did not start, as by a build in a terminal.
#[test]
fn a_type_comes_after_another_rack_lets_go_of_the_project() {
    let mut e = open("busy");
    e.put("types", &format!("[ -e \"$1/busy\" ] && exit {BUSY}\n{PROGRAM}"));
    e.put("busy", "");
    says(&e, LIB, "tooth.^grow", method());
    for _ in 0..5 {
        assert_eq!(hover(&mut e, LIB, "tooth.^grow").as_deref(), Some(COMING));
    }
    fs::remove_file(e.dir.join("busy")).unwrap();
    assert!(hover(&mut e, LIB, "tooth.^grow").unwrap().contains("Gives `u8` here"));
}

/// Where the toolchain has no program that tells types, none is said to come, before, during or after a check: the source alone answers. The log says
/// once what is lacking, and names no check to wait for.
#[test]
fn a_toolchain_without_the_program_promises_nothing() {
    let mut e = opened("lacks", |e| {
        e.put("hold", "");
        install_with(e, "0.3.58", "One or none.", &[]);
        // As the real one, which finds no program once it may look.
        e.put("types", "echo started >> \"$1/starts\"; echo 'toolchain 0.3.58 has no bin/rattle-names' >&2; exit 75");
    });
    let logged = std::cell::RefCell::new(Vec::new());
    let ask = |e: &mut Editor, method: &str, around: &str| {
        let place = at(e, LIB, around);
        let id = e.send(method, place);
        let m = e.hear("answer", |m| {
            if m["method"] == "window/logMessage" {
                logged.borrow_mut().push(text(&m["params"]["message"]).to_string());
            }
            m["id"] == id && m["method"].is_null()
        });
        m["result"].clone()
    };
    let by_the_source = |e: &mut Editor, when: &str| {
        assert_eq!(ask(e, "textDocument/hover", "tooth.^grow"), Value::Null, "{when}");
        let named = ask(e, "textDocument/hover", "{ ^once() }");
        let named = text(&named["contents"]["value"]);
        assert!(named.contains("Chews once.") && !named.contains(COMING), "{when}: {named}");
        assert!(ask(e, "textDocument/completion", "{ on^ce() }").to_string().contains("once"), "{when}");
    };
    let checks = |e: &mut Editor| e.panel("p/src/lib.rt", 1)["checking"] == true;

    assert!(checks(&mut e));
    by_the_source(&mut e, "while the first check runs");
    fs::remove_file(e.dir.join("hold")).unwrap();
    e.idle("p/src/lib.rt");
    by_the_source(&mut e, "after it");
    e.put("hold", "");
    let saved = json!({"textDocument": {"uri": e.uri("p/src/lib.rt")}});
    e.tell("textDocument/didSave", saved);
    assert!(checks(&mut e));
    by_the_source(&mut e, "while a later check runs");
    fs::remove_file(e.dir.join("hold")).unwrap();
    e.idle("p/src/lib.rt");
    by_the_source(&mut e, "after that");

    let logged = logged.borrow();
    assert!(logged.len() == 1 && logged[0].contains("toolchain 0.3.58 has no bin/rattle-names") && !logged[0].contains("check"), "{logged:?}");
    assert!(!e.dir.join("starts").exists(), "it was started");
}

/// Before a check has prepared anything, all is as the names alone have it, and the log says so once.
#[test]
fn before_a_check_the_names_alone_answer() {
    let mut e = open("none");
    fs::remove_file(e.dir.join("types")).unwrap();
    assert!(hover(&mut e, LIB, "{ ^once() }").unwrap().contains("Chews once."));
    assert_eq!(hover(&mut e, LIB, "tooth.^grow"), None);
    e.put("types", PROGRAM);
    says(&e, LIB, "tooth.^grow", method());
    assert_eq!(hover(&mut e, LIB, "tooth.^grow"), None);
    e.save("p/src/lib.rt", LIB);
    assert!(hover(&mut e, LIB, "tooth.^grow").unwrap().contains("Grows it."));
}

/// Has the program list these at a place, where `word` is typed.
fn lists(e: &Editor, source: &str, around: &str, word: &str, names: Value, more: Value) {
    let at = byte(source, around);
    let mut a = json!({"span": [at - word.len(), at], "names": names, "whole": true, "headers": "now"});
    a.as_object_mut().unwrap().extend(more.as_object().unwrap().clone());
    let a = a.to_string();
    e.put(&format!("list-{at}"), &format!("{{\"n\":@n,\"version\":@v,{}", &a[1..]));
}

fn offered(e: &mut Editor, source: &str, around: &str) -> Value {
    let at = at(e, source, around);
    e.ask("textDocument/completion", at)
}

fn labels(list: &Value) -> Vec<&str> {
    list["items"].as_array().unwrap().iter().map(|i| text(&i["label"])).collect()
}

/// An editor whose text is `source`.
fn typing(name: &str, source: &str) -> Editor {
    let mut e = open(name);
    e.change("p/src/lib.rt", 2, source);
    e
}

fn asked(e: &Editor) -> Vec<String> {
    fs::read_to_string(e.dir.join("asked")).unwrap_or_default().lines().map(str::to_string).collect()
}

#[test]
fn what_the_program_lists_is_offered_in_its_order_with_its_signature() {
    let source = LIB.replace("tooth.grow(1)", "tooth.gr").replace("fn once", "fn grown() {}\nfn once");
    let mut e = typing("offered", &source);
    let grow = json!({"name": "grow", "kind": "method", "type": "u8", "item": {"crate": "own", "path": ["impl-Tooth", "grow"]}});
    let gorge = json!({"name": "gorge", "kind": "method", "type": "()", "lacks": "mut"});
    let girth = json!({"name": "girth", "kind": "field", "type": "Vec<u8>", "item": {"crate": "own", "path": ["Tooth"]}});
    lists(&e, &source, "tooth.gr^;", "gr", json!([girth, grow, gorge]), json!({}));
    let l = offered(&mut e, &source, "tooth.gr^;");
    // Nothing of the source is beside it, though it has a name with those letters.
    assert_eq!((labels(&l), &l["isIncomplete"]), (vec!["girth", "grow", "gorge"], &json!(false)));
    let [girth, grow, gorge] = &l["items"].as_array().unwrap()[..] else { panic!("{l}") };
    assert_eq!((&girth["kind"], &girth["detail"]), (&json!(5), &json!("Vec<u8>")));
    assert_eq!((&grow["kind"], &grow["detail"], &grow["sortText"]), (&json!(2), &json!("fn grow(&self, by: u8) -> u8"), &json!("0001")));
    assert_eq!(gorge["detail"], "() · needs mut");
    // The name takes the word's place, and nothing else is written.
    let line = source[..source.find("tooth.gr;").unwrap()].matches('\n').count();
    assert_eq!(grow["textEdit"], json!({"newText": "grow", "range": {"start": {"line": line, "character": 20}, "end": {"line": line, "character": 22}}}));
    assert!(grow["additionalTextEdits"].is_null() && grow["documentation"].is_null());
    assert_eq!(asked(&e), [format!("list {} 60", byte(&source, "tooth.gr^;"))]);

    // The documentation comes for one entry, and without the program.
    let whole = e.ask("completionItem/resolve", grow.clone());
    assert!(text(&whole["documentation"]["value"]).contains("Grows it."), "{whole}");
    assert_eq!(e.ask("completionItem/resolve", gorge.clone()), *gorge);
    assert_eq!(asked(&e).len(), 1);
}

#[test]
fn an_editor_gets_the_form_that_it_can_take() {
    let source = LIB.replace("tooth.grow(1)", "tooth.grow");
    let item = json!({"snippetSupport": true, "insertReplaceSupport": true, "labelDetailsSupport": true, "documentationFormat": ["markdown"]});
    let mut e = open("form");
    e.change("p/src/lib.rt", 2, &source);
    let mut e = e.beside(json!({"textDocument": {"completion": {"completionItem": item}}}));
    assert_eq!(e.said["completionProvider"]["triggerCharacters"], json!([".", ":"]));
    e.open("p/src/lib.rt");
    e.idle("p/src/lib.rt");
    e.change("p/src/lib.rt", 2, &source);
    let at = byte(&source, "tooth.gr^ow;");
    let push = json!({"name": "grow", "kind": "method", "type": "u8", "lacks": "mut", "item": {"crate": "own", "path": ["impl-Tooth", "grow"]}});
    e.put(&format!("list-{at}"), &format!(r#"{{"n":@n,"version":@v,"span":[{},{}],"names":[{push}],"whole":false,"headers":"now"}}"#, at - 2, at + 2));
    let l = offered(&mut e, &source, "tooth.gr^ow;");
    let one = &l["items"][0];
    assert_eq!((&l["isIncomplete"], &one["labelDetails"]), (&json!(true), &json!({"detail": " fn grow(&self, by: u8) -> u8", "description": "needs mut"})));
    let end = |r: &Value| r["end"]["character"].as_u64().unwrap() - r["start"]["character"].as_u64().unwrap();
    assert_eq!((end(&one["textEdit"]["insert"]), end(&one["textEdit"]["replace"])), (2, 4));
}

#[test]
fn macros_are_offered_beside_what_the_program_lists() {
    let source = LIB.replace("fn once() -> u8 { 1 }", "macro_rules! array { () => {}; }\nfn once() -> u8 { a }");
    let mut e = typing("macros", &source);
    lists(&e, &source, "u8 { a^ }", "a", json!([{"name": "able", "kind": "local", "type": "u8"}]), json!({}));
    let l = offered(&mut e, &source, "u8 { a^ }");
    // The library has `assert!` twice.
    assert_eq!(labels(&l), ["able", "array", "assert"]);
    assert_eq!((&l["items"][2]["detail"], &l["isIncomplete"]), (&json!("macro_rules! assert"), &json!(false)));
}

/// In a header, before a check and where the program has nothing to say, the source offers what it is sure of, and the editor asks again.
#[test]
fn without_the_program_the_source_offers_what_it_is_sure_of() {
    let header = LIB.replace("fn once()", "fn once(tooth: To)");
    let mut e = typing("header", &header);
    let l = offered(&mut e, &header, "tooth: To^)");
    assert_eq!((labels(&l), &l["isIncomplete"]), (vec!["Tooth", "Option"], &json!(true)));
    assert_eq!((&l["items"][0]["kind"], &l["items"][0]["detail"]), (&json!(22), &json!("struct Tooth")));
    let whole = e.ask("completionItem/resolve", l["items"][0].clone());
    assert!(text(&whole["documentation"]["value"]).contains("A tooth."), "{whole}");

    fs::remove_file(e.dir.join("types")).unwrap();
    let body = LIB.replace("fn twice() -> u8 { once() }", "fn twice() -> u8 { on }");
    let mut e = typing("alone", &body);
    fs::remove_file(e.dir.join("types")).unwrap();
    let l = offered(&mut e, &body, "u8 { on^ }");
    assert!(labels(&l).contains(&"once") && l["isIncomplete"] == true, "{l}");
    let after = LIB.replace("tooth.grow(1)", "tooth.");
    e.change("p/src/lib.rt", 3, &after);
    assert_eq!(offered(&mut e, &after, "tooth.^;"), json!({"isIncomplete": true, "items": []}));
}

#[test]
fn names_from_before_an_error_say_so_and_doubtful_ones_are_not_offered() {
    let source = LIB.replace("tooth.grow(1)", "tooth.");
    let mut e = typing("offered-before", &source);
    let names = json!([{"name": "grow", "kind": "method", "type": "u8"}]);
    let before = json!({"headers": "before", "error": {"path": "src/lib.rt", "offset": 1, "text": "nothing named `x`"}});
    lists(&e, &source, "tooth.^;", "", names.clone(), before.clone());
    let l = offered(&mut e, &source, "tooth.^;");
    assert_eq!(l["items"][0]["detail"], "u8 · from before the error in src/lib.rt: nothing named `x`");
    let mut doubt = before;
    doubt["doubt"] = json!(true);
    lists(&e, &source, "tooth.^;", "", names, doubt);
    assert_eq!(offered(&mut e, &source, "tooth.^;"), json!({"isIncomplete": true, "items": []}));
}

/// One goes on typing: the older list is answered at once, and the program's late answer to it is no fault. A hover that waits is answered as ever.
#[test]
fn a_newer_list_ends_the_older_one_and_no_hover() {
    let source = LIB.replace("tooth.grow(1)", "tooth.g");
    let mut e = typing("newer", &source);
    e.put("wait", "");
    e.put("does", "while [ -e \"$1/wait\" ]; do sleep 0.01; done");
    lists(&e, &source, "tooth.g^;", "g", json!([{"name": "grow", "kind": "method", "type": "u8"}]), json!({}));
    says(&e, &source, "sum + tooth.^length", json!({"kind": "expression", "type": "u8"}));
    let (hovered, place) = (at(&e, &source, "sum + tooth.^length"), at(&e, &source, "tooth.g^;"));
    let first = e.send("textDocument/completion", place.clone());
    let hover = e.send("textDocument/hover", hovered);
    let second = e.send("textDocument/completion", place);
    // The program still thinks about the first.
    assert_eq!(e.answer(first)["result"], json!({"isIncomplete": true, "items": []}));
    fs::remove_file(e.dir.join("wait")).unwrap();
    assert!(text(&e.answer(hover)["result"]["contents"]["value"]).contains("u8"));
    assert_eq!(labels(&e.answer(second)["result"]), ["grow"]);
    assert_eq!(e.text("starts"), "start\n");
}

#[test]
fn what_the_editor_cancels_is_answered_at_once_and_once() {
    let source = LIB.replace("tooth.grow(1)", "tooth.g");
    let mut e = typing("cancel", &source);
    e.put("wait", "");
    e.put("does", "while [ -e \"$1/wait\" ]; do sleep 0.01; done");
    lists(&e, &source, "tooth.g^;", "g", json!([{"name": "grow", "kind": "method", "type": "u8"}]), json!({}));
    let place = at(&e, &source, "tooth.g^;");
    for method in ["textDocument/completion", "textDocument/hover", "textDocument/definition"] {
        let id = e.send(method, place.clone());
        e.tell("$/cancelRequest", json!({"id": id}));
        e.tell("$/cancelRequest", json!({"id": id}));
        e.tell("$/cancelRequest", json!({"id": 999}));
        assert_eq!(e.answer(id)["error"]["code"], -32800, "{method}");
    }
    fs::remove_file(e.dir.join("wait")).unwrap();
    // Each had its one answer: the next that comes is that of the next request.
    let last = e.send("textDocument/completion", place);
    let m = e.hear("answer", |m| m["method"].is_null());
    assert_eq!((&m["id"], labels(&m["result"])), (&json!(last), vec!["grow"]));
    assert_eq!(e.text("starts"), "start\n");
}

/// Whatever is asked, and whether the program answers or ends: a place is one of the text that it was asked of, and what a newer text has there is
/// something else.
#[test]
fn a_place_in_an_older_text_is_not_looked_for_in_a_newer_one() {
    let source = LIB.replace("tooth.grow(1)", "tooth.grow");
    // Where the method was there is a function now, which the source alone settles.
    let newer = source.replace("tooth.grow;", "      once;");
    let nothing = json!({"isIncomplete": true, "items": []});
    let mut wrong = Vec::new();
    for ends in [false, true] {
        for (method, want) in [("textDocument/completion", &nothing), ("textDocument/hover", &Value::Null), ("textDocument/definition", &Value::Null)] {
            let mut e = typing(&format!("older-{ends}-{}", &method[13..]), &source);
            e.put("wait", "");
            e.put("does", &format!("while [ -e \"$1/wait\" ]; do sleep 0.01; done{}", if ends { "; exit 1" } else { "" }));
            lists(&e, &source, "tooth.^grow;", "", json!([{"name": "grow", "kind": "method", "type": "u8"}]), json!({}));
            says(&e, &source, "tooth.^grow;", self::method());
            let place = at(&e, &source, "tooth.^grow;");
            let id = e.send(method, place);
            e.change("p/src/lib.rt", 3, &newer);
            let other = json!({"textDocument": {"uri": e.uri("p/src/lib.rt")}, "position": {"line": 0, "character": 0}});
            e.ask("rack/goals", other);
            fs::remove_file(e.dir.join("wait")).unwrap();
            let got = e.answer(id)["result"].clone();
            if got != *want {
                wrong.push(format!("{method}, and the program {}: {}", if ends { "ends" } else { "answers" }, got.to_string().chars().take(160).collect::<String>()));
            }
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

/// An editor asks after every `.` and `:`. The program is not asked where no name can follow, and nothing is offered in a comment or a string.
#[test]
fn where_no_name_can_be_none_is_offered() {
    for (n, (code, asks)) in [("let a: u8 = 1;", 1), ("0..", 0), ("1.", 0), ("// tooth.", 1), ("\"tooth.\"", 1)].into_iter().enumerate() {
        let typed = code.split_once(": u8").map_or(code.trim_end_matches('"'), |(before, _)| &code[..=before.len()]);
        let source = LIB.replace("tooth.grow(1);", code);
        let mut e = typing(&format!("nowhere-{n}"), &source);
        let around = format!("{typed}^{}", &code[typed.len()..]);
        let mut params = at(&e, &source, &around);
        params["context"] = json!({"triggerKind": 2, "triggerCharacter": &typed[typed.len() - 1..]});
        let l = e.ask("textDocument/completion", params);
        assert_eq!(l["items"], json!([]), "{code}");
        let asked = asked(&e).len();
        assert_eq!(asked, if code.starts_with("let") { 0 } else { asks }, "{code}");
    }
}

/// A list with a name that would write more than a name into the file is none, and the run is ended.
#[test]
fn another_run_of_the_build_script_has_the_program_start_again() {
    let mut e = typing("script", LIB);
    says(&e, LIB, "sum + tooth.^length", json!({"kind": "expression", "type": "u8"}));
    let (record, script) = (rack_workflow::script_record(&e.home("p"), "own"), e.dir.join("p/build.rt"));
    let mut starts = |record_says: Option<&str>| {
        if let Some(text) = record_says {
            fs::create_dir_all(record.parent().unwrap()).unwrap();
            fs::write(&record, text).unwrap();
        }
        assert!(hover(&mut e, LIB, "sum + tooth.^length").unwrap().contains("u8"));
        e.text("starts").lines().count()
    };
    // Without a build.rt no record counts.
    assert_eq!([starts(None), starts(Some("one"))], [1, 1]);
    fs::write(script, "").unwrap();
    assert_eq!([starts(None), starts(None), starts(Some("two")), starts(None)], [2, 2, 3, 3]);
}

#[test]
fn a_list_that_lies_is_none() {
    let source = LIB.replace("tooth.grow(1)", "tooth.g");
    let mut e = typing("lying-list", &source);
    lists(&e, &source, "tooth.g^;", "g", json!([{"name": "grow(); evil", "kind": "method"}]), json!({}));
    let place = at(&e, &source, "tooth.g^;");
    let id = e.send("textDocument/completion", place);
    let log = e.hear("log", |m| m["method"] == "window/logMessage" && m.to_string().contains("rattle-names for"));
    assert!(log.to_string().contains("no word"), "{log}");
    assert_eq!(e.answer(id)["result"]["items"], json!([]));
}

/// A copy of a crate with the real program, and the files of its source. It is there where RACK_TEST_NAMES names a folder with the program,
/// `rattle-names`, and what it is given before any question, `given`: the commit, the crate and its interfaces. RACK_TEST_PROJECT is the crate's
/// project, without cans, and RACK_TEST_TOOLCHAIN the unpacked toolchain that its rack.toml names.
fn real_crate(name: &str) -> Option<(Editor, Vec<String>)> {
    let folder = |name: &str| std::env::var_os(name).map(|f| fs::canonicalize(f).unwrap());
    let (Some(names), Some(project), Some(toolchain)) = (folder("RACK_TEST_NAMES"), folder("RACK_TEST_PROJECT"), folder("RACK_TEST_TOOLCHAIN")) else {
        println!("skipped: it needs RACK_TEST_NAMES, RACK_TEST_PROJECT and RACK_TEST_TOOLCHAIN");
        return None;
    };
    let e = Editor::new(name, able());
    let mut files = Vec::new();
    let mut open = vec![project.clone()];
    while let Some(dir) = open.pop() {
        for f in fs::read_dir(&dir).unwrap().map(|f| f.unwrap().path()) {
            let name = f.strip_prefix(&project).unwrap().to_str().unwrap().to_string();
            if f.is_dir() && (dir != project || name == "src") {
                open.push(f);
            } else if name == "rack.toml" || name.ends_with(".rt") || name.ends_with(".rs") {
                e.put(&format!("p/{name}"), &fs::read_to_string(&f).unwrap());
                files.extend(name.starts_with("src/").then_some(name));
            }
        }
    }
    fs::create_dir_all(e.dir.join("toolchains")).unwrap();
    std::os::unix::fs::symlink(&toolchain, e.dir.join("toolchains").join(toolchain.file_name().unwrap())).unwrap();
    // The crate is one without cans: the lock says only which toolchain.
    lock(&e, toolchain.file_name().unwrap().to_str().unwrap(), &[]);
    // Its first line says what it is, which rack's confined run takes off.
    e.put("types", &format!("{{ cat '{0}/given'; exec cat; }} | '{0}/rattle-names' | {{ IFS= read -r first; exec cat; }}\n", names.display()));
    e.answers(json!({"type": "result", "ok": true, "data": {}}));

    files.sort();
    Some((e, files))
}

/// A word of a crate's code: its file, its line and character from 0, itself, and its byte.
type Placed = (String, usize, usize, String, usize);

fn words_of(e: &Editor, files: &[String]) -> Vec<Placed> {
    let mut places = Vec::new();
    for file in files {
        let source = e.text(&format!("p/{file}"));
        let (mut line, mut start) = (0, 0);
        for t in rack_source::lex(&source) {
            if t.kind == rack_source::Lexeme::Word && !t.antt && !rack_source::is_keyword(&t) {
                line += source[start..t.at].matches('\n').count();
                start = source[..t.at].rfind('\n').map_or(0, |i| i + 1);
                places.push((file.clone(), line, source[start..t.at].encode_utf16().count(), t.text.to_string(), t.at));
            }
        }
    }
    places
}

/// Spread evenly over all, at most so many.
fn some_of<T>(all: &[T], most: usize) -> impl Iterator<Item = &T> {
    all.iter().step_by(all.len().div_ceil(most).max(1))
}

/// At every word of a crate the source and the real program are asked what it means, and they never name different items. RACK_TEST_PLACES is how
/// many words are asked about at most; for the rest see [`real_crate`].
#[test]
fn the_names_and_the_types_agree_on_a_crate() {
    let Some((mut e, files)) = real_crate("types-agree") else { return };
    let most: usize = std::env::var("RACK_TEST_PLACES").map_or(usize::MAX, |n| n.parse().unwrap());
    let places = words_of(&e, &files);
    let (mut times, mut shown, mut both, mut apart, mut opened) = (vec![], 0, 0, vec![], String::new());
    for (file, line, character, word, _) in some_of(&places, most) {
        let at = format!("p/{file}");
        if *file != opened {
            e.open(&at);
            e.idle(&at);
            opened = file.clone();
        }
        let params = json!({"textDocument": {"uri": e.uri(&at)}, "position": {"line": line, "character": character}});
        let begin = Instant::now();
        let id = e.send("textDocument/hover", params);
        loop {
            let m = e.hear("answer", |m| m["method"] == "window/logMessage" || (m["id"] == id && m["method"].is_null()));
            if m["id"] == id {
                let h = m["result"]["contents"]["value"].as_str().unwrap_or("");
                shown += usize::from(!h.is_empty());
                // What a source says of an item, and the type after it.
                both += usize::from(h.contains(" · ") && h.contains(" here"));
                break;
            }
            let said = text(&m["params"]["message"]).to_string();
            if !said.starts_with("What names lead to") {
                apart.push(format!("{file}:{}: {word}: {said}", line + 1));
            }
        }
        times.push(begin.elapsed());
    }
    let first = times[0];
    times.sort();
    println!("{} words: {shown} shown, {both} of them by both; the first in {first:?}, 95 of 100 within {:?}, the last in {:?}", times.len(), times[times.len() * 95 / 100], times[times.len() - 1]);
    assert!(apart.is_empty(), "{} differ:\n{}", apart.len(), apart[..apart.len().min(40)].join("\n"));
    assert!(both > 0);
}

/// Somebody types in a real crate: 95 of 100 answers come within 100 ms, hovers and lists alike, each about a text that was just changed; and the
/// name that the crate has at a place is offered there. See [`real_crate`]; it holds for a build with optimizations, as rack ships.
#[test]
fn names_are_offered_soon_in_a_crate() {
    let Some((mut e, files)) = real_crate("types-soon") else { return };
    let mut places = words_of(&e, &files);
    // A name's first letter is typed, where the crate has the whole; and what declares a name, labels a clause or marks an item asks for none.
    places.retain(|(file, _, _, word, at)| {
        let source = e.text(&format!("p/{file}"));
        let before = source[..*at].trim_end();
        let is_new = ["fn", "let", "mut", "mod", "struct", "enum", "type", "const", "trait", "impl", "for", "<", "|", "pub", "ref", "(", ",", "{", "ghost", "ensures", "requires"].iter().any(|w| before.ends_with(w));
        let line = source[source[..*at].rfind('\n').map_or(0, |n| n + 1)..].lines().next().unwrap().trim();
        !is_new && !line.starts_with("#[") && !line.starts_with("#!") && line != format!("{word},") && !source[at + word.len()..].starts_with(':') && word.len() > 1
    });
    let (mut times, mut there, mut missing, mut version) = (vec![], 0, vec![], 10);
    let mut opened = std::collections::BTreeSet::new();
    for (n, (file, line, character, word, byte)) in some_of(&places, 200).enumerate() {
        let path = format!("p/{file}");
        let source = e.text(&path);
        if opened.insert(file) {
            e.open(&path);
            e.idle(&path);
        }
        version += 1;
        let first = word.chars().next().unwrap().len_utf8();
        let is_list = n % 4 != 3;
        let typed = if is_list { format!("{}{}", &source[..byte + first], &source[byte + word.len()..]) } else { format!("{source}\n// {n}\n") };
        let params = json!({"textDocument": {"uri": e.uri(&path)}, "position": {"line": line, "character": character + usize::from(is_list)}});
        let begin = Instant::now();
        e.change(&path, version, &typed);
        let answer = e.ask(if is_list { "textDocument/completion" } else { "textDocument/hover" }, params);
        times.push(begin.elapsed());
        e.change(&path, version, &source);
        if is_list {
            let has = labels(&answer).contains(&word.as_str());
            there += usize::from(has);
            if !has {
                missing.push(format!("{file}:{}: {word} ({} names, whole {})", line + 1, answer["items"].as_array().unwrap().len(), answer["isIncomplete"] != true));
            }
        }
    }
    // The first has the program's start in it.
    let first = times.remove(0);
    times.sort();
    let within = times[(times.len() * 95).div_ceil(100) - 1];
    println!("{} answers: the first in {first:?}, half in {:?}, 95 of 100 in {within:?}, all in {:?}; {there} names offered, not:\n{}", times.len(), times[times.len() / 2], times[times.len() - 1], missing.join("\n"));
    assert!(there * 100 >= (there + missing.len()) * 90, "{there} names are offered, and {} are not", missing.len());
    assert!(within <= Duration::from_millis(100), "95 of 100 answers take {within:?}");
}

// The program is asked about the crate that a file is of, by the crate's name and in its package's folder, and is given that crate's files alone, each
// by its place there.
#[test]
fn a_program_of_src_bin_is_asked_about_as_a_crate_of_its_own() {
    let mut e = Editor::new("types-bins", able());
    e.project("p", "own");
    e.put("p/rack.toml", &e.text("p/rack.toml").replace("kind = \"lib\"", "kind = \"bin\""));
    let main = "mod teeth;\nfn main() -> u8 { chew() }\nfn chew() -> u8 { 0 }\n";
    for file in ["src/main.rt", "src/teeth.rt", "src/bin/worker/main.rt", "src/bin/worker/teeth.rt", "src/bin/tiny.rt"] {
        e.put(&format!("p/{file}"), main);
    }
    e.put("p/src/bin/worker/specs/Lib.antt", "");
    install(&e, "0.3.58", "One or none.");
    lock(&e, "0.3.58", &[]);
    // It notes what it is started with, and the names of the files that it is given.
    let program = PROGRAM.replace("echo start >> \"$1/starts\"", "echo \"$PWD $ARGS\" >> \"$1/starts\"").replace("file) take \"$a\";", "file) take \"$a\"; echo \"$it\" >> \"$1/given\";");
    e.put("types", &program);
    e.answers(json!({"type": "result", "ok": true, "data": {}}));
    let folder = fs::canonicalize(e.dir.join("p")).unwrap();
    for (file, name, given) in [("p/src/main.rt", "own", "src/main.rt src/teeth.rt"), ("p/src/bin/worker/main.rt", "worker", "src/main.rt src/teeth.rt"), ("p/src/bin/tiny.rt", "tiny", "src/main.rt")] {
        for noted in ["starts", "given"] {
            let _ = fs::remove_file(e.dir.join(noted));
        }
        e.open(file);
        e.idle(file);
        let at = json!({"textDocument": {"uri": e.uri(file)}, "position": {"line": 1, "character": 18}});
        e.ask("textDocument/hover", at);
        assert_eq!(e.text("starts"), format!("{} lsp --types --bin {name}\n", folder.display()), "{file}");
        assert_eq!(e.text("given").split_whitespace().collect::<Vec<_>>().join(" "), given, "{file}");
    }
}
