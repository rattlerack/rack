//! What in the user's code failed a build or a test, as a failure's text and its `--json`
//! details give it.

use rack_failure::{Detail, Error, Failure, Goal, Place};
use rack_terminal::{Paint, Style};

use crate::json::J;

/// A failure's details: its own, and under `failures` each thing that failed.
pub(crate) fn details(err: &Error) -> J {
    let mut members: Vec<(String, J)> = err.details.iter().map(|(k, v)| (k.clone(), detail(v))).collect();
    if !err.failures.is_empty() {
        members.push(("failures".into(), J::Arr(err.failures.iter().map(json).collect())));
    }
    if let Some(m) = err.left_out() {
        members.push(("flag".into(), J::str(&m.flag)));
        if !m.choices.is_empty() {
            members.push(("choices".into(), J::Arr(m.choices.iter().map(|(value, what)| J::obj([("value", J::str(value)), ("what", J::str(what))])).collect())));
        }
    }
    J::sorted(members)
}

fn detail(d: &Detail) -> J {
    match d {
        Detail::Text(text) => J::str(text),
        Detail::Number(number) => J::Int(*number),
    }
}

/// An object of the members there are.
fn members(all: Vec<(&str, Option<J>)>) -> J {
    J::Obj(all.into_iter().filter_map(|(k, v)| Some((k.to_string(), v?))).collect())
}

fn text_member(s: &Option<String>) -> Option<J> {
    s.as_ref().map(J::str)
}

/// What to say of a test that panicked without a message. Rattle ends it in the same way for each of these, and gives no line,
/// so nothing tells rack which it was.
fn silent(reason: &str, message: &Option<String>) -> Option<&'static str> {
    (reason == "panicked" && message.is_none()).then_some(
        "it gave no message or line: outside an unconfined crate a failed assertion, a `panic!` and an `abort()` all end a test so, and rack cannot tell which it was. A failed `expect(\"…\")` prints its text",
    )
}

fn json(f: &Failure) -> J {
    let file = |p: &Option<Place>| p.as_ref().map(|p| J::str(&p.file));
    let line = |p: &Option<Place>| p.as_ref().map(|p| J::Int(p.line.into()));
    let column = |p: &Option<Place>| p.as_ref().and_then(|p| p.column).map(|c| J::Int(c.into()));
    match f {
        Failure::Test { name, reason, message, place, output, declared } => members(vec![
            ("test", Some(J::str(name))),
            ("reason", Some(J::str(reason))),
            ("message", text_member(message)),
            ("file", file(place)),
            ("line", line(place)),
            ("column", column(place)),
            ("output", text_member(output)),
            ("note", silent(reason, message).map(J::str)),
            ("declaredFile", file(declared)),
            ("declaredLine", line(declared)),
        ]),
        Failure::Compiler { message, place, goals, text, advice, more_goals, note } => {
            let some = |s: &String| (!s.is_empty()).then(|| J::str(s));
            let goal = |g: &Goal| {
                members(vec![
                    ("name", Some(J::str(&g.name))),
                    ("line", g.line.map(|l| J::Int(l.into()))),
                    ("text", Some(J::str(&g.text))),
                    ("statement", some(&g.parts.statement)),
                    ("names", some(&g.parts.names)),
                    ("why", some(&g.parts.why)),
                    ("known", some(&g.parts.known)),
                    ("cut", g.parts.cut.then_some(J::Bool(true))),
                    ("start", text_member(&g.parts.start)),
                ])
            };
            let goals: Vec<J> = goals.iter().map(goal).collect();
            members(vec![
                ("message", Some(J::str(message))),
                ("file", file(place)),
                ("line", line(place)),
                ("column", column(place)),
                ("goals", (!goals.is_empty()).then_some(J::Arr(goals))),
                ("moreGoals", (*more_goals > 0).then_some(J::Int(*more_goals as i64))),
                ("text", some(text)),
                ("advice", some(advice)),
                ("note", some(note)),
            ])
        }
    }
}

/// The failures as lines of text: what failed and where come first, then why.
pub(crate) fn text(failures: &[Failure], style: Style) -> String {
    let mut out = String::new();
    let mut add = |indent: usize, text: &str| {
        for line in text.lines() {
            out.push_str(&format!("{}{line}\n", " ".repeat(indent)));
        }
    };
    for f in failures {
        match f {
            Failure::Test { name, reason, message, place, output, declared } => {
                add(2, &format!("{} {name}: {reason}", style.paint(Paint::Bad, "FAILED")));
                if let Some(p) = place {
                    add(4, &format!("--> {p}"));
                }
                if let Some(d) = declared {
                    add(4, &format!("the test is at {d}"));
                }
                if let Some(m) = message {
                    add(4, m);
                }
                if let Some(o) = output {
                    add(4, &format!("it wrote:\n{o}"));
                }
                if let Some(note) = silent(reason, message) {
                    add(4, note);
                }
            }
            Failure::Compiler { message, place, goals, text, .. } => {
                add(2, &format!("{} {message}", style.paint(Paint::Bad, "error:")));
                if let Some(p) = place {
                    add(4, &format!("--> {p}"));
                }
                for g in goals {
                    add(4, &g.text);
                }
                add(4, text);
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use rack_failure::{Code, GoalParts};

    use super::*;

    fn at(file: &str, line: u32, column: Option<u32>) -> Option<Place> {
        Some(Place { file: file.into(), line, column })
    }

    #[test]
    fn a_failed_proof_shows_its_error_place_and_goal() {
        let mut err = Error::new(Code::ProofFailed, "a proof does not check").with("log", "/h/reports/build.log").with("exitCode", 1);
        err.failures = vec![Failure::Compiler {
            message: "`f` has goals".into(),
            place: at("src/frame.rt", 19, Some(1)),
            goals: vec![Goal {
                name: "returns".into(),
                line: Some(28),
                text: "not proved when `f` returns at line 28: n ≤ 3\n  goal returns\n  -- it does not follow".into(),
                parts: GoalParts { statement: "n ≤ 3".into(), names: String::new(), why: "it does not follow".into(), known: "args : { n : ℕ; }".into(), cut: true, start: Some("pub f-returns".into()) },
            }],
            text: String::new(),
            advice: "mark it `#[partial]`".into(),
            more_goals: 2,
            note: "write `const-eval = true`".into(),
        }];
        assert_eq!(text(&err.failures, Style::default()), "  error: `f` has goals\n    --> src/frame.rt:19:1\n    not proved when `f` returns at line 28: n ≤ 3\n      goal returns\n      -- it does not follow\n");
        let want = "{\"exitCode\":1,\"failures\":[{\"message\":\"`f` has goals\",\"file\":\"src/frame.rt\",\"line\":19,\"column\":1,\"goals\":[{\"name\":\"returns\",\"line\":28,\"text\":\"not proved when `f` returns at line 28: n ≤ 3\\n  goal returns\\n  -- it does not follow\",\"statement\":\"n ≤ 3\",\"why\":\"it does not follow\",\"known\":\"args : { n : ℕ; }\",\"cut\":true,\"start\":\"pub f-returns\"}],\"moreGoals\":2,\"advice\":\"mark it `#[partial]`\",\"note\":\"write `const-eval = true`\"}],\"log\":\"/h/reports/build.log\"}\n";
        assert_eq!(String::from_utf8(details(&err).encode()).unwrap(), want);
    }

    /// The answers that rack lsp's tests are given are what `rack check --json` makes of what the compiler wrote.
    #[test]
    fn the_answers_kept_for_other_tests_are_those_of_their_logs() {
        for name in ["two-goals", "started", "loop", "does-not-compile"] {
            let at = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../testdata/check-logs").join(name);
            let read = |kind: &str| std::fs::read_to_string(at.with_extension(kind)).unwrap();
            let made = details(&rack_bazel::compiler_error(Error::new(Code::ProofFailed, "x"), &read("log"))).encode();
            assert_eq!(String::from_utf8(made).unwrap(), read("json"), "{name}");
        }
    }

    /// Numbers are numbers for a program, and the same digits for a person.
    #[test]
    fn a_number_of_a_failure_is_a_number() {
        let log: String = (1..=27).map(|n| format!("error: `f{n}` is wrong\n --> src/lib.rt:{n}:1\n\n")).collect();
        let err = rack_bazel::compiler_error(Error::new(Code::BuildFailed, "x").with("exitCode", 1), &log);
        assert_eq!((err.failures.len(), err.details["moreFailures"].to_string().as_str()), (20, "7"));
        let made: serde_json::Value = serde_json::from_slice(&details(&err).encode()).unwrap();
        assert_eq!((&made["moreFailures"], &made["exitCode"]), (&serde_json::json!(7), &serde_json::json!(1)), "{made}");
    }

    #[test]
    fn a_failed_test_shows_its_name_message_and_places() {
        const NOTE: &str = "it gave no message or line: outside an unconfined crate a failed assertion, a `panic!` and an `abort()` all end a test so, and rack cannot tell which it was. A failed `expect(\"…\")` prints its text";
        let test = |message: Option<&str>, place| Failure::Test { name: "wire::adds".into(), reason: "panicked".into(), message: message.map(str::to_string), place, output: None, declared: at("src/lib.rt", 7, None) };
        let told = test(Some("too large"), at("src/lib.rt", 9, Some(5)));
        assert_eq!(text(std::slice::from_ref(&told), Style::default()), "  FAILED wire::adds: panicked\n    --> src/lib.rt:9:5\n    the test is at src/lib.rt:7\n    too large\n");
        let silent = test(None, None);
        assert_eq!(
            text(std::slice::from_ref(&silent), Style::default()),
            format!("  FAILED wire::adds: panicked\n    the test is at src/lib.rt:7\n    {NOTE}\n")
        );
        assert_eq!(
            String::from_utf8(json(&silent).encode()).unwrap(),
            format!("{{\"test\":\"wire::adds\",\"reason\":\"panicked\",\"note\":{},\"declaredFile\":\"src/lib.rt\",\"declaredLine\":7}}\n", serde_json::json!(NOTE))
        );
        // What the test wrote itself is beside the note, and a test that another fault ended has no such note.
        let ended = |reason: &str| Failure::Test { name: "wire::adds".into(), reason: reason.into(), message: None, place: None, output: Some("got 4".into()), declared: None };
        assert_eq!(text(&[ended("panicked")], Style::default()), format!("  FAILED wire::adds: panicked\n    it wrote:\n    got 4\n    {NOTE}\n"));
        assert_eq!(text(&[ended("ran out of room")], Style::default()), "  FAILED wire::adds: ran out of room\n    it wrote:\n    got 4\n");
        assert_eq!(
            String::from_utf8(json(&told).encode()).unwrap(),
            "{\"test\":\"wire::adds\",\"reason\":\"panicked\",\"message\":\"too large\",\"file\":\"src/lib.rt\",\"line\":9,\"column\":5,\"declaredFile\":\"src/lib.rt\",\"declaredLine\":7}\n"
        );
    }
}
