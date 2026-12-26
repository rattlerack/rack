//! What in the user's code failed a build or a test, as a failure's text and its `--json`
//! details give it.

use rack_failure::{Error, Failure, Place};
use rack_terminal::{Paint, Style};

use crate::json::J;

/// A failure's details: its own, and under `failures` each thing that failed.
pub(crate) fn details(err: &Error) -> J {
    let mut members: Vec<(String, J)> = err.details.iter().map(|(k, v)| (k.clone(), J::str(v))).collect();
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

/// An object of the members there are.
fn members(all: Vec<(&str, Option<J>)>) -> J {
    J::Obj(all.into_iter().filter_map(|(k, v)| Some((k.to_string(), v?))).collect())
}

fn text_member(s: &Option<String>) -> Option<J> {
    s.as_ref().map(J::str)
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
            ("declaredFile", file(declared)),
            ("declaredLine", line(declared)),
        ]),
        Failure::Compiler { message, place, goals, text } => {
            let goals: Vec<J> = goals.iter().map(|g| members(vec![("name", Some(J::str(&g.name))), ("line", g.line.map(|l| J::Int(l.into()))), ("text", Some(J::str(&g.text)))])).collect();
            members(vec![
                ("message", Some(J::str(message))),
                ("file", file(place)),
                ("line", line(place)),
                ("column", column(place)),
                ("goals", (!goals.is_empty()).then_some(J::Arr(goals))),
                ("text", (!text.is_empty()).then(|| J::str(text))),
            ])
        }
        Failure::Layout { file, reason, place } => members(vec![("file", Some(J::str(file))), ("reason", Some(J::str(reason))), ("line", line(place)), ("column", column(place))]),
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
                if message.is_none() && output.is_none() && reason == "panicked" {
                    add(4, "it gave no message: Rattle's assertions print one only in an unconfined crate");
                }
            }
            Failure::Compiler { message, place, goals, text } => {
                add(2, &format!("{} {message}", style.paint(Paint::Bad, "error:")));
                if let Some(p) = place {
                    add(4, &format!("--> {p}"));
                }
                for g in goals {
                    add(4, &g.text);
                }
                add(4, text);
            }
            Failure::Layout { file, reason, place } => {
                let at = place.as_ref().map_or_else(|| file.clone(), Place::to_string);
                add(2, &format!("{at}: {reason}"));
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use rack_failure::{Code, Goal};

    use super::*;

    fn at(file: &str, line: u32, column: Option<u32>) -> Option<Place> {
        Some(Place { file: file.into(), line, column })
    }

    #[test]
    fn a_failed_proof_shows_its_error_place_and_goal() {
        let mut err = Error::new(Code::ProofFailed, "a proof does not check").with("log", "/p/.rack/reports/build.log").with("exitCode", "1");
        err.failures = vec![Failure::Compiler {
            message: "`f` has goals".into(),
            place: at("src/frame.rt", 19, Some(1)),
            goals: vec![Goal { name: "returns".into(), line: Some(28), text: "not proved when `f` returns at line 28: n ≤ 3\n  goal returns\n  -- it does not follow".into() }],
            text: String::new(),
        }];
        assert_eq!(text(&err.failures, Style::default()), "  error: `f` has goals\n    --> src/frame.rt:19:1\n    not proved when `f` returns at line 28: n ≤ 3\n      goal returns\n      -- it does not follow\n");
        let want = "{\"exitCode\":\"1\",\"failures\":[{\"message\":\"`f` has goals\",\"file\":\"src/frame.rt\",\"line\":19,\"column\":1,\"goals\":[{\"name\":\"returns\",\"line\":28,\"text\":\"not proved when `f` returns at line 28: n ≤ 3\\n  goal returns\\n  -- it does not follow\"}]}],\"log\":\"/p/.rack/reports/build.log\"}\n";
        assert_eq!(String::from_utf8(details(&err).encode()).unwrap(), want);
    }

    #[test]
    fn a_failed_test_shows_its_name_message_and_places() {
        let test = |message: Option<&str>, place| Failure::Test { name: "wire::adds".into(), reason: "panicked".into(), message: message.map(str::to_string), place, output: None, declared: at("src/lib.rt", 7, None) };
        let told = test(Some("too large"), at("src/lib.rt", 9, Some(5)));
        assert_eq!(text(std::slice::from_ref(&told), Style::default()), "  FAILED wire::adds: panicked\n    --> src/lib.rt:9:5\n    the test is at src/lib.rt:7\n    too large\n");
        let silent = test(None, None);
        assert_eq!(
            text(std::slice::from_ref(&silent), Style::default()),
            "  FAILED wire::adds: panicked\n    the test is at src/lib.rt:7\n    it gave no message: Rattle's assertions print one only in an unconfined crate\n"
        );
        assert_eq!(
            String::from_utf8(json(&told).encode()).unwrap(),
            "{\"test\":\"wire::adds\",\"reason\":\"panicked\",\"message\":\"too large\",\"file\":\"src/lib.rt\",\"line\":9,\"column\":5,\"declaredFile\":\"src/lib.rt\",\"declaredLine\":7}\n"
        );
    }
}
