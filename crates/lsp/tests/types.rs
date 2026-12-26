//! Hover and go to definition with what a toolchain's rattle-names says, over the protocol. The server is the real one; the program is a
//! script that gives, at a byte of a file, the answer that the test wrote down for it.

mod editor;

use std::fs;
use std::time::{Duration, Instant};

use editor::{Editor, install, lock, text};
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

/// Reads questions as the program does, and answers with the file `said-<offset>`; or as the file `does` says.
const PROGRAM: &str = r#"export LC_ALL=C
echo start >> "$1/starts"
take() { it=; [ "$1" = 0 ] || IFS= read -r -d '' -n "$1" it; }
while read -r word a b c d; do
  case $word in
    file) take "$a"; take "$b" ;;
    drop) take "$a" ;;
    at) take "$a"
      [ -e "$1/does" ] && . "$1/does"
      said='{"n":@n,"version":@v,"none":"nothing is there","headers":"now"}'
      [ -e "$1/said-$d" ] && said=$(< "$1/said-$d")
      said=${said//@n/$b}; echo "${said//@v/$c}" ;;
  esac
done
"#;

fn able() -> Value {
    json!({"textDocument": {"hover": {"contentFormat": ["markdown", "plaintext"]}}, "experimental": {"rackGoals": true}})
}

fn open(name: &str) -> Editor {
    let mut e = Editor::new(&format!("types-{name}"), able());
    e.project("p", "own");
    e.put("p/src/lib.rt", LIB);
    install(&e, "0.3.58", "One or none.");
    lock(&e, "0.3.58", &[]);
    e.put("types", PROGRAM);
    e.answers(json!({"type": "result", "ok": true, "data": {}}));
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
    // The source alone does not settle a word that a pattern could bind.
    assert_eq!(hover(&mut e, LIB, "chew(tooth: ^Tooth"), None);
    says(&e, LIB, "chew(tooth: ^Tooth", json!({"kind": "type", "type": "Tooth", "item": {"crate": "own", "path": ["Tooth"]}}));
    assert!(hover(&mut e, LIB, "chew(tooth: ^Tooth").unwrap().contains("A tooth."));
    // What the program does not know, and names alone do not, is nothing.
    assert_eq!(hover(&mut e, LIB, "let ^sum"), None);
    // One process answered all of it.
    assert_eq!(e.text("starts"), "start\n");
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
    for (name, does) in [("ends", "exit 1"), ("hangs", "sleep 1000"), ("lies", "echo '{\"n\":999}'"), ("noise", "head -c 300000 /dev/zero; continue")] {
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

/// Without a program, or before a check has prepared anything, all is as the names alone have it, and the log says so once.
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

/// At every word of a crate the source and the real program are asked what it means, and they never name different items. It runs where
/// RACK_TEST_NAMES names a folder with the program, `rattle-names`, and what it is given before any question, `given`: the commit, the crate and
/// its interfaces. RACK_TEST_PROJECT is the crate's project, without cans, RACK_TEST_TOOLCHAIN the unpacked toolchain that its rack.toml names, and
/// RACK_TEST_PLACES how many words are asked about at most.
#[test]
fn the_names_and_the_types_agree_on_a_crate() {
    let folder = |name: &str| std::env::var_os(name).map(|f| fs::canonicalize(f).unwrap());
    let (Some(names), Some(project), Some(toolchain)) = (folder("RACK_TEST_NAMES"), folder("RACK_TEST_PROJECT"), folder("RACK_TEST_TOOLCHAIN")) else {
        println!("skipped: it needs RACK_TEST_NAMES, RACK_TEST_PROJECT and RACK_TEST_TOOLCHAIN");
        return;
    };
    let most: usize = std::env::var("RACK_TEST_PLACES").map_or(usize::MAX, |n| n.parse().unwrap());
    let mut e = Editor::new("types-agree", able());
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
    let mut places = Vec::new();
    for file in &files {
        let source = e.text(&format!("p/{file}"));
        let (mut line, mut start) = (0, 0);
        for t in rack_source::lex(&source) {
            if t.kind == rack_source::Lexeme::Word && !t.antt && !rack_source::is_keyword(&t) {
                line += source[start..t.at].matches('\n').count();
                start = source[..t.at].rfind('\n').map_or(0, |i| i + 1);
                places.push((file.clone(), line, source[start..t.at].encode_utf16().count(), t.text.to_string()));
            }
        }
    }
    // Spread over the crate evenly.
    let every = places.len().div_ceil(most).max(1);
    let (mut times, mut shown, mut both, mut apart, mut opened) = (vec![], 0, 0, vec![], String::new());
    for (file, line, character, word) in places.iter().step_by(every) {
        let at = format!("p/{file}");
        if *file != opened {
            e.open(&at);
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
