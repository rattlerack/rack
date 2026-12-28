//! How far a program's verdict reaches on macOS: what a build and a verify make of the file in which the compiler says it.
//! Bazel is played here; the files are of the form that the compiler writes.

use rack_bazel::Confine;
use rack_failure::Code;

use crate::reach::Reach;
use crate::untested_test::Played;
use crate::workflow_test::{Fixture, lock_by_hand, want_code};
use crate::*;

const PLAIN: &str = r#"{"format": 1, "target": "aarch64-macos", "starts_threads": false, "notes": ["No theorem covers the whole executable"]}"#;
const THREADS: &str = r#"{"format": 1, "target": "aarch64-macos", "starts_threads": true, "notes": ["No theorem covers the whole executable"], "thread_notes": ["this program can start threads. What they share is not proved"]}"#;

#[test]
fn a_reach_that_does_not_say_what_it_has_to_is_refused() {
    let home = rack_registrytest::Home::new("reach");
    let file = home.path().join("app.verdict.reach.json");
    let read = |text: &str| {
        std::fs::write(&file, text).unwrap();
        Reach::read("app", &file)
    };
    want_code("a missing file", Reach::read("app", &file), Code::BuildFailed, "app.verdict.reach.json cannot be read");
    let (plain, threads) = (read(PLAIN).unwrap(), read(THREADS).unwrap());
    assert!(!plain.starts_threads && plain.thread_notes().is_empty() && plain.target == "aarch64-macos");
    assert_eq!((threads.notes.len(), threads.thread_notes()), (1, &["this program can start threads. What they share is not proved".to_string()][..]));
    // What a later compiler adds is passed over, and another form is not.
    assert_eq!(read(&PLAIN.replace("\"notes\"", "\"more\": {}, \"notes\"")).unwrap(), plain);
    for (text, why) in [
        ("{".to_string(), "does not parse"),
        (PLAIN.replace("\"starts_threads\": false, ", ""), "does not parse: missing field `starts_threads`"),
        (PLAIN.replace("\"format\": 1", "\"format\": 2"), "has the form 2, and this rack reads 1"),
        (PLAIN.replace("\"No theorem covers the whole executable\"", ""), "has no note"),
        (PLAIN.replace("No theorem", "No\\ntheorem"), "no sentence"),
        (PLAIN.replace("false", "true"), "nothing of what holds for them"),
        (PLAIN.replace("false", "true").replace("]}", "], \"thread_notes\": []}"), "nothing of what holds for them"),
        (THREADS.replace("true", "false"), "can start no thread, and has notes on its threads"),
        (PLAIN.replace("]}", "], \"thread_notes\": []}"), "can start no thread, and has notes on its threads"),
        (THREADS.replace("this program can start threads. What they share is not proved", " "), "no sentence"),
    ] {
        want_code(&text, read(&text), Code::BuildFailed, why);
    }
}

// A Mac's build keeps the file beside the program and says what holds for its threads, if it can start any; verify writes
// every note into the trust report. Without the file neither passes. On Linux there is none, and nothing is said.
#[test]
fn a_macs_build_and_trust_report_say_how_far_a_verdict_reaches() {
    let f = Fixture::new();
    let dir = f.project("app", "bin");
    lock_by_hand(&f, &dir);
    let (mac, listed) = f.mac();
    let beside = mac.dirs.homes().of(&dir).unwrap().at("out/app.verdict.reach.json");
    let notes = |reach: &Reach| reach.notes.clone();

    let on = |manager: &rack_toolchain::Manager, reach: Option<&'static str>, run: &dyn Fn(&Env)| {
        let played = Played { theorem: "a theorem", reach, ..Played::default() };
        let sandbox = || Ok(Box::new(played.clone()) as Box<dyn Confine>);
        run(&Env { manager, sandbox: &sandbox, ..f.env() });
    };
    on(&mac, Some(PLAIN), &|e| {
        let r = build(e, &dir, &Pick::Here, false).unwrap();
        let reach = r.built[0].reach.as_ref().expect("a Mac's program says how far its verdict reaches");
        assert!(!reach.starts_threads && notes(reach).len() == 1, "{reach:?}");
        assert_eq!(std::fs::read_to_string(&beside).unwrap(), PLAIN);
        let said = f.said();
        assert!(!said.contains("thread") && !said.contains("No theorem covers"), "{said}");
        let report = std::fs::read_to_string(verify(e, &dir, &Pick::Here, false, None).unwrap().trust_report_path).unwrap();
        assert!(report.contains("- `app`, for aarch64-macos: No theorem covers the whole executable.\n") && !report.contains("start threads"), "{report}");
        assert!(report.contains(&format!("- toolchain 0.1.0: archive `{}`, compiler `{}`", listed.files[1].archive.sha256, listed.files[1].compiler_sha256)), "{report}");
    });
    let edit = || std::fs::write(dir.join("src/main.rt"), std::fs::read_to_string(dir.join("src/main.rt")).unwrap() + "\n").unwrap();
    edit();
    on(&mac, Some(THREADS), &|e| {
        let r = build(e, &dir, &Pick::Here, false).unwrap();
        let reach = r.built[0].reach.as_ref().expect("a Mac's program says how far its verdict reaches");
        assert!(reach.starts_threads && notes(reach).len() == 1 && reach.thread_notes().len() == 1, "{reach:?}");
        assert_eq!(std::fs::read_to_string(&beside).unwrap(), THREADS);
        let said = f.said();
        assert!(said.contains("app: this program can start threads. What they share is not proved") && !said.contains("No theorem covers"), "{said}");
        let report = std::fs::read_to_string(verify(e, &dir, &Pick::Here, false, None).unwrap().trust_report_path).unwrap();
        for text in ["## What is not proved on macOS", "- `app`, for aarch64-macos: No theorem covers the whole executable.\n", "- `app`, for aarch64-macos: this program can start threads. What they share is not proved.\n", "the models of Apple's processors and of macOS"] {
            assert!(report.contains(text), "no {text:?} in\n{report}");
        }
    });
    // A build that is used again says it as the one that made it did.
    on(&mac, None, &|e| {
        let r = build(e, &dir, &Pick::Here, false).unwrap();
        assert!(r.built[0].unchanged_since.is_some() && r.built[0].reach.as_ref().is_some_and(|r| r.starts_threads), "{r:?}");
    });
    edit();
    on(&mac, None, &|e| {
        want_code("a build without the file", build(e, &dir, &Pick::Here, false), Code::BuildFailed, "rack cannot tell what its verdict does not cover on macOS");
        want_code("a verify without the file", verify(e, &dir, &Pick::Here, false, None).map(|r| r.verified), Code::BuildFailed, "app.verdict.reach.json");
    });
    // A run of the tests makes no program: it neither asks for the file nor needs it.
    on(&mac, None, &|e| {
        let r = test(e, &dir, &Pick::Here, false, None, false).unwrap();
        assert!(r.passed && r.tested[0].target.as_deref() == Some("//:app_test"), "{r:?}");
    });
    on(&f.manager, None, &|e| {
        assert_eq!(build(e, &dir, &Pick::Here, false).unwrap().built[0].reach, None);
        let report = std::fs::read_to_string(verify(e, &dir, &Pick::Here, false, None).unwrap().trust_report_path).unwrap();
        assert!(!report.contains("not proved on macOS") && report.contains("the x86-64 and Linux models"), "{report}");
    });
    assert!(f.at(&dir, "out/app").exists() && !f.at(&dir, "out/app.verdict.reach.json").exists(), "Linux has no such file");
}
