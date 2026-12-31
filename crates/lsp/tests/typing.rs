//! The runs of a toolchain's rattle-names, against a small script in its place that answers as it is told: rightly, with lies, with what
//! is no answer, late, or not at all.

use std::fs;
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::sync::Arc;
use std::sync::mpsc::{Receiver, channel};
use std::time::{Duration, Instant};

use rack_lsp::typing::answer::{Kind, Told};
use rack_lsp::typing::program::{ANSWER, About, At, FIRST, Files, IDLE, MOST, Programs, Put, Said, Settled, With};

/// Reads questions as the program does, notes each in `log`, and runs `answer` at each that wants one: `$n`, `$version` and
/// `$offset` are the question's. A Mac's bash is of version 3.2, whose `read` has no `-N`.
const SCRIPT: &str = r#"#!/bin/bash
export LC_ALL=C
echo "start $$" >> log
take() { it=; [ "$1" = 0 ] || IFS= read -r -d '' -n "$1" it; }
while read -r word a b c d; do
  case $word in
    file) take "$a"; path=$it; take "$b"; echo "file $path" >> log ;;
    drop) take "$a"; echo "drop $it" >> log ;;
    at) take "$a"; n=$b version=$c offset=$d; echo "at $it $offset" >> log; . ./answer ;;
  esac
done
"#;
const RIGHT: &str = r#"echo "{\"n\":$n,\"version\":$version,\"span\":[$offset,$((offset + 1))],\"kind\":\"expression\",\"type\":\"u8\",\"headers\":\"now\"}""#;

/// Hangs, and does not end when it is told to. It is the run's own process, so that nothing is left once that is killed.
const HANGS: &str = "{ trap '' INT; exec sleep 1000; }";

struct Bench {
    dir: PathBuf,
    programs: Programs,
    said: Receiver<(u64, Said)>,
    now: Instant,
}

impl Bench {
    fn new(name: &str, answer: &str) -> Bench {
        let dir = std::env::temp_dir().join(format!("rack-typing-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let (send, said) = channel();
        let send = std::sync::Mutex::new(send);
        let start = |at: &At| {
            let dir = &at.folder;
            Command::new("/bin/bash").arg("../script").current_dir(dir).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn()
        };
        let hear = move |n, s| drop(send.lock().unwrap().send((n, s)));
        let b = Bench { dir, programs: Programs::new(Box::new(start), Arc::new(hear)), said, now: Instant::now() };
        fs::write(b.dir.join("script"), SCRIPT).unwrap();
        b.answers("a", answer);
        b
    }

    fn answers(&self, krate: &str, answer: &str) {
        fs::create_dir_all(self.dir.join(krate)).unwrap();
        fs::write(self.dir.join(krate).join("answer"), answer).unwrap();
    }

    fn put(&mut self, krate: &str, lock: &str, files: &Files, checking: bool) -> (Put, Vec<Settled>) {
        self.put_with(krate, With { lock, lacks: None }, files, checking)
    }

    fn put_with(&mut self, krate: &str, with: With, files: &Files, checking: bool) -> (Put, Vec<Settled>) {
        let mut settled = vec![];
        let put = self.programs.ask(self.now, &At { dir: self.dir.join(krate), folder: self.dir.join(krate), bin: None }, with, files, "src/lib.rt", 5, 1, About::Place, checking, &mut settled);
        (put, settled)
    }

    fn ask_of(&mut self, krate: &str, lock: &str, files: &Files) -> (Option<u64>, Vec<Settled>) {
        match self.put(krate, lock, files, false) {
            (Put::Asked(n), settled) => (Some(n), settled),
            (Put::No, settled) => (None, settled),
            (Put::NotYet, _) => panic!("no check runs"),
        }
    }

    fn ask(&mut self, text: &str) -> Option<u64> {
        let (n, settled) = self.ask_of("a", "lock", &files(&[("src/lib.rt", text)]));
        assert!(settled.is_empty());
        n
    }

    /// What the next that a run says settles.
    fn hear(&mut self) -> Vec<Settled> {
        let (n, said) = self.said.recv_timeout(Duration::from_secs(20)).expect("a run says something");
        self.programs.heard(self.now, n, said)
    }

    fn log(&self, krate: &str) -> Vec<String> {
        fs::read_to_string(self.dir.join(krate).join("log")).unwrap_or_default().lines().map(str::to_string).collect()
    }

    fn starts(&self, krate: &str) -> usize {
        self.log(krate).iter().filter(|l| l.starts_with("start")).count()
    }
}

impl Drop for Bench {
    fn drop(&mut self) {
        self.programs.stop();
        let _ = fs::remove_dir_all(&self.dir);
    }
}

fn files(all: &[(&str, &str)]) -> Files {
    all.iter().map(|(p, t)| (p.to_string(), Arc::from(*t))).collect()
}

#[test]
fn a_question_is_answered_and_only_what_changed_is_sent() {
    let mut b = Bench::new("right", RIGHT);
    let first = files(&[("src/a\nat 1 1 1 1\n.rt", "x"), ("src/lib.rt", "ab"), ("src/old.rt", "o")]);
    let (n, _) = b.ask_of("a", "lock", &first);
    let settled = b.hear();
    let [(number, Some(Told::Place(answer)))] = &settled[..] else { panic!("{settled:?}") };
    let found = answer.found.as_ref().unwrap();
    assert_eq!((Some(*number), &found.kind, found.span.clone(), found.ty.as_deref()), (n, &Kind::Expression, 1..2, Some("u8")));

    let second = files(&[("src/a\nat 1 1 1 1\n.rt", "x"), ("src/lib.rt", "abc")]);
    // Two at once are answered in turn.
    let (one, two) = (b.ask_of("a", "lock", &second).0, b.ask_of("a", "lock", &second).0);
    let numbers: Vec<_> = [b.hear(), b.hear()].concat().iter().map(|(n, a)| (Some(*n), a.is_some())).collect();
    assert_eq!(numbers, [(one, true), (two, true)]);
    let log = b.log("a");
    assert_eq!(log[1..], ["file src/a", "at 1 1 1 1", ".rt", "file src/lib.rt", "file src/old.rt", "at src/lib.rt 1", "drop src/old.rt", "file src/lib.rt", "at src/lib.rt 1", "at src/lib.rt 1"]);
    assert!(b.programs.log().is_empty());
}

/// Each costs the question it was given for and a new start, and the same text is not asked about again.
#[test]
fn what_is_no_answer_costs_one_question() {
    let lie = |what: &str| format!("{}\n", RIGHT.replace("\\\"type\\\":\\\"u8\\\"", what));
    let cases = [
        ("another", RIGHT.replace("$n,", "$((n + 1)),"), "another question"),
        ("place", RIGHT.replace("$offset,$((offset + 1))", "0,900"), "no place of the file"),
        ("escape", lie("\\\"type\\\":\\\"\\\\u001b[2J\\\""), "no text of one line"),
        ("json", "echo hello".into(), "no JSON object"),
        ("long", "head -c 600000 /dev/zero | tr '\\0' x".into(), "bytes"),
        ("binary", "printf '\\377\\376\\n'".into(), "no JSON object"),
        ("ends", "echo 'a \u{1b}[31mstranger' >&2; exit 3".into(), "exit status: 3: a  [31mstranger"),
        ("killed", "kill -9 $$".into(), "signal: 9"),
    ];
    for (name, answer, why) in cases {
        let mut b = Bench::new(name, &answer);
        let n = b.ask("ab").expect("it is asked");
        assert_eq!(b.hear(), [(n, None)], "{name}");
        let log = b.programs.log();
        assert!(log.len() == 1 && log[0].contains(why) && !log[0].contains('\u{1b}'), "{name}: {log:?}");
        assert_eq!((b.ask("ab"), b.programs.running()), (None, 0), "{name}: it was asked about that text again");
        b.answers("a", RIGHT);
        let n = b.ask("ac").expect("another text is asked about");
        loop {
            // What the first run still says is heard of by nobody.
            let settled = b.hear();
            if !settled.is_empty() {
                assert!(settled[0].0 == n && settled[0].1.is_some(), "{name}: {settled:?}");
                break;
            }
        }
    }
}

#[test]
fn an_answer_that_nobody_asked_for_ends_the_run() {
    let mut b = Bench::new("unasked", &format!("{RIGHT}\n{RIGHT}"));
    let n = b.ask("ab").unwrap();
    assert!(matches!(&b.hear()[..], [(m, Some(_))] if *m == n));
    assert!(b.hear().is_empty() && b.programs.running() == 0);
    assert!(b.programs.log()[0].contains("answers what nobody asked"));
}

#[test]
fn a_run_that_hangs_is_ended() {
    let mut b = Bench::new("hangs", HANGS);
    let (one, two) = (b.ask("ab").unwrap(), b.ask("ab").unwrap());
    // The clock is the test's, so the run has to be there before its time is over.
    let until = Instant::now() + Duration::from_secs(10);
    while !b.log("a").iter().any(|l| l.starts_with("at ")) {
        assert!(Instant::now() < until, "the run does not begin");
        std::thread::sleep(Duration::from_millis(5));
    }
    let begin = b.now;
    assert_eq!(b.programs.next_look(), Some(begin + FIRST));
    b.now = begin + FIRST - Duration::from_millis(1);
    assert!(b.programs.look(b.now).is_empty());
    b.now = begin + FIRST;
    assert_eq!(b.programs.look(b.now), [(one, None), (two, None)]);
    assert!(b.programs.log()[0].contains("late") && b.programs.running() == 0);

    // Once a run has answered, it has less time.
    b.answers("a", &format!("[ $n -gt 3 ] && {HANGS}; {RIGHT}"));
    b.ask("ac").unwrap();
    while b.hear().is_empty() {}
    let last = b.ask("ac").unwrap();
    assert!(b.programs.look(b.now + ANSWER - Duration::from_millis(1)).is_empty());
    assert_eq!(b.programs.look(b.now + ANSWER), [(last, None)]);

    // The process itself is gone, in the time that it has to end.
    let pids: Vec<libc::pid_t> = b.log("a").iter().filter_map(|l| l.strip_prefix("start ").map(|p| p.parse().unwrap())).collect();
    let until = Instant::now() + Duration::from_secs(20);
    // SAFETY: signal 0 sends nothing, and says whether there is such a process.
    while pids.iter().any(|p| unsafe { libc::kill(*p, 0) } == 0) {
        assert!(Instant::now() < until, "{pids:?} still run");
        std::thread::sleep(Duration::from_millis(20));
    }
    assert_eq!(pids.len(), 2);
}

#[test]
fn one_that_ends_too_often_is_left_alone_until_a_save() {
    let mut b = Bench::new("often", "exit 1");
    for (n, text) in ["a1", "a2", "a3"].into_iter().enumerate() {
        assert!(b.ask(text).is_some(), "{n}");
        while b.hear().is_empty() {}
    }
    let log = b.programs.log();
    assert_eq!(log.iter().filter(|l| l.contains("too often")).count(), 1, "{log:?}");
    assert!(log.last().unwrap().contains("until a file is saved"));
    assert_eq!((b.ask("a4"), b.starts("a"), b.programs.log().len()), (None, 3, 0));
    b.answers("a", RIGHT);
    b.programs.saved(&b.dir.join("a"));
    b.now += Duration::from_secs(61);
    assert_eq!(b.ask("a1"), None, "a text that ended it is not asked about again");
    b.ask("a4").unwrap();
    while b.hear().is_empty() {}
    assert_eq!(b.programs.log().len(), 0);
}

/// Three ends that are far from each other are not too many.
#[test]
fn an_end_now_and_then_is_no_reason_to_stop() {
    let mut b = Bench::new("seldom", "exit 1");
    for text in ["a1", "a2", "a3", "a4", "a5"] {
        assert!(b.ask(text).is_some(), "{text}");
        while b.hear().is_empty() {}
        b.now += Duration::from_secs(31);
    }
    assert!(!b.programs.log().iter().any(|l| l.contains("too often")));
}

#[test]
fn one_that_nothing_is_prepared_for_waits_for_a_check() {
    let mut b = Bench::new("unready", "echo 'no check has prepared it' >&2; exit 75");
    let n = b.ask("ab").unwrap();
    assert_eq!(b.hear(), [(n, None)]);
    let log = b.programs.log();
    assert!(log.len() == 1 && log[0].contains("until a check has ended: no check has prepared it"), "{log:?}");
    b.programs.saved(&b.dir.join("a"));
    assert_eq!((b.ask("ab"), b.starts("a")), (None, 1), "a save prepares nothing");
    b.answers("a", RIGHT);
    b.programs.checked(&b.dir.join("a"));
    b.ask("ab").expect("the text was not at fault");
    while b.hear().is_empty() {}
}

/// None is started while a check runs, and one that runs already is asked on: by the lock that it was started with.
#[test]
fn none_is_started_while_a_check_runs() {
    let mut b = Bench::new("checking", RIGHT);
    let f = files(&[("src/lib.rt", "ab")]);
    assert_eq!((b.put("a", "lock", &f, true), b.starts("a")), ((Put::NotYet, vec![]), 0));
    assert!(b.ask("ab").is_some());
    while b.hear().is_empty() {}
    assert!(matches!(b.put("a", "lock", &f, true).0, Put::Asked(_)));
    while b.hear().is_empty() {}
    assert_eq!(b.put("a", "another", &f, true), (Put::NotYet, vec![]));
    assert_eq!((b.starts("a"), b.programs.running()), (1, 1));
}

/// Where the toolchain has none, no check is waited for, and the log is told once for all crates.
#[test]
fn none_is_started_where_the_toolchain_has_none() {
    let mut b = Bench::new("lacks", RIGHT);
    let f = files(&[("src/lib.rt", "ab")]);
    let with = With { lock: "lock", lacks: Some("0.3.58") };
    for krate in ["a", "b"] {
        for checking in [true, false, true] {
            assert_eq!(b.put_with(krate, with, &f, checking), (Put::No, vec![]), "{krate} {checking}");
            b.programs.checked(&b.dir.join(krate));
        }
    }
    let log = b.programs.log();
    assert!(log.len() == 1 && log[0].contains("toolchain 0.3.58 has no bin/rattle-names"), "{log:?}");
    assert_eq!((b.starts("a"), b.programs.running()), (0, 0));
    // Another toolchain has it.
    assert!(b.ask("ab").is_some());
}

/// One that ends since another rack holds the project says nothing against the text, however often.
#[test]
fn one_that_finds_the_project_held_is_asked_again() {
    let mut b = Bench::new("held", "exit 76");
    for _ in 0..5 {
        let n = b.ask("ab").expect("the text is not at fault");
        assert_eq!(b.hear(), [(n, Some(Told::NotYet))]);
    }
    assert!(b.programs.log().is_empty());
}

#[test]
fn another_lock_has_another_run() {
    let mut b = Bench::new("lock", "[ $offset = 1 ] && [ -e hold ] && exec sleep 1000; ");
    fs::write(b.dir.join("a/hold"), "").unwrap();
    let f = files(&[("src/lib.rt", "ab")]);
    let (one, _) = b.ask_of("a", "one", &f);
    let (two, settled) = b.ask_of("a", "two", &f);
    assert_eq!(settled, [(one.unwrap(), None)], "what the first was asked has no answer");
    assert!(two.is_some() && b.programs.running() == 1 && b.programs.log().is_empty());
}

#[test]
fn only_a_few_run_at_once_and_none_for_nobody() {
    let mut b = Bench::new("many", RIGHT);
    let f = files(&[("src/lib.rt", "ab")]);
    for k in 0..=MOST {
        let name = format!("c{k}");
        b.answers(&name, RIGHT);
        b.now += Duration::from_secs(1);
        assert!(b.ask_of(&name, "lock", &f).0.is_some());
        while b.hear().is_empty() {}
        assert_eq!(b.programs.running(), (k + 1).min(MOST));
    }
    // The first made room, and starts again when it is asked.
    assert!(b.ask_of("c0", "lock", &f).0.is_some());
    while b.hear().is_empty() {}
    assert_eq!((b.starts("c0"), b.starts("c2"), b.programs.running()), (2, 1, MOST));
    let last = b.now;
    assert!(b.programs.next_look().unwrap() <= last + IDLE);
    assert!(b.programs.look(last + IDLE).is_empty() && b.programs.running() == 0);
    assert!(b.programs.log().is_empty() && b.programs.next_look().is_none());
}

#[test]
fn a_crate_that_is_too_large_is_not_asked_about() {
    let mut b = Bench::new("large", RIGHT);
    let big = "x".repeat(5 << 20);
    assert_eq!(b.ask(&big), None);
    let many: Vec<(String, String)> = (0..20).map(|n| (format!("src/m{n}.rt"), "x".repeat(4 << 20))).collect();
    let mut f = files(&[("src/lib.rt", "ab")]);
    f.extend(many.into_iter().map(|(p, t)| (p, Arc::from(t))));
    assert_eq!((b.ask_of("a", "lock", &f).0, b.starts("a")), (None, 0));
    // One file that is too large is left out, and the rest is asked about.
    let f = files(&[("src/lib.rt", "ab"), ("src/big.rt", &big)]);
    assert!(b.ask_of("a", "lock", &f).0.is_some());
    while b.hear().is_empty() {}
    assert!(!b.log("a").contains(&"file src/big.rt".to_string()));
}
