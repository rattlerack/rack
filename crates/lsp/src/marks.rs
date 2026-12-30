//! What an answer of `rack check --json` marks, and where.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use serde_json::{Value, json};

use crate::decide::Answer;
use crate::place;

/// A fault, at the compiler's line and column, or at none.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Fault {
    pub line: u32,
    pub column: Option<u32>,
    pub message: String,
    /// The error that a goal belongs to: its line in the same file, and its message.
    pub of: Option<(u32, Option<u32>, String)>,
}

/// What a check came to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Verdict {
    pub answer: Answer,
    /// Why the project is not checked, and what to do: rack's code and words.
    pub notice: Option<(String, String)>,
    pub faults: BTreeMap<PathBuf, Vec<Fault>>,
    /// The members of a workspace that the check did not get to, by name.
    pub unreached: Vec<String>,
}

impl Verdict {
    /// A project that rack could not check.
    pub fn not_checked(code: impl Into<String>, why: impl Into<String>) -> Verdict {
        Verdict { answer: Answer::NotChecked, notice: Some((code.into(), why.into())), faults: BTreeMap::new(), unreached: Vec::new() }
    }
}

fn text<'a>(v: &'a Value, name: &str) -> &'a str {
    v[name].as_str().unwrap_or("")
}

fn number(v: &Value, name: &str) -> Option<u32> {
    v[name].as_u64().and_then(|n| u32::try_from(n).ok())
}

/// Reads the last record of a check of the project or workspace at `top`, whose manifest takes what has no place in a
/// source file. A failure is always marked somewhere.
pub fn read(record: &Value, top: &Path, manifest: &Path) -> Verdict {
    if record["ok"] == true {
        return Verdict { answer: Answer::Passed, notice: None, faults: BTreeMap::new(), unreached: Vec::new() };
    }
    let error = &record["error"];
    let (code, message, details) = (text(error, "code"), text(error, "message"), &error["details"]);
    if !matches!(code, "BUILD_FAILED" | "PROOF_FAILED" | "TEST_FAILED") {
        return if code.is_empty() { Verdict::not_checked("INTERNAL", "`rack check` gave an answer that rack lsp does not know") } else { Verdict::not_checked(code, message) };
    }
    let mut faults: BTreeMap<PathBuf, Vec<Fault>> = BTreeMap::new();
    let mut unplaced = |message: String| faults.entry(manifest.to_path_buf()).or_default().push(Fault { line: 1, column: None, message, of: None });
    let mut placed = Vec::new();
    for f in details["failures"].as_array().into_iter().flatten() {
        let mut said = text(f, "message").to_string();
        // The compiler draws the line with carets under it, which the editor's marks do already.
        let drawn = text(f, "text");
        if !drawn.is_empty() && !drawn.starts_with('|') {
            said = format!("{said}\n{drawn}");
        }
        // What rack itself says of the cause, and then the compiler's words.
        let note = text(f, "note");
        if !note.is_empty() {
            said = format!("{note}\n{said}");
        }
        let file = top.join(text(f, "file"));
        let line = number(f, "line").filter(|_| !text(f, "file").is_empty());
        let goals = f["goals"].as_array().map(Vec::as_slice).unwrap_or_default();
        match line {
            Some(line) if file.is_file() => {
                let column = number(f, "column");
                placed.push((file.clone(), Fault { line, column, message: said.clone(), of: None }));
                for g in goals {
                    let (at, column) = number(g, "line").map_or((line, column), |l| (l, None));
                    placed.push((file.clone(), Fault { line: at, column, message: text(g, "text").to_string(), of: Some((line, number(f, "column"), said.clone())) }));
                }
            }
            _ => {
                let at = match (text(f, "file"), number(f, "line")) {
                    ("", _) => String::new(),
                    (file, Some(line)) => format!("{file}:{line}: "),
                    (file, None) => format!("{file}: "),
                };
                unplaced(goals.iter().fold(format!("{at}{said}"), |all, g| format!("{all}\n{}", text(g, "text"))));
            }
        }
    }
    let log = ["log", "logNotKept"].iter().map(|name| text(details, name)).find(|s| !s.is_empty()).unwrap_or("");
    match details["moreFailures"].as_u64() {
        None => {}
        Some(more) => unplaced(format!("{more} more failures are in {log}")),
    }
    if placed.is_empty() && details["failures"].as_array().is_none_or(Vec::is_empty) {
        let diagnostics = text(details, "diagnostics");
        unplaced([message, diagnostics, log].into_iter().filter(|s| !s.is_empty()).collect::<Vec<_>>().join("\n"));
    }
    for (file, fault) in placed {
        faults.entry(file).or_default().push(fault);
    }
    let unreached = text(details, rack_workflow::NOT_CHECKED).split(',').filter(|n| !n.is_empty()).map(str::to_string).collect();
    Verdict { answer: Answer::Failed, notice: None, faults, unreached }
}

/// An error at a place of `text`, the file's.
pub fn mark(text: &str, line: u32, column: Option<u32>, message: &str) -> Value {
    json!({"range": place::range(text, line, column), "severity": 1, "source": "rack", "message": message})
}

/// The marks of a file's faults, in its text.
pub fn marks(path: &Path, text: &str, faults: &[Fault]) -> Vec<Value> {
    faults
        .iter()
        .map(|f| {
            let mut m = mark(text, f.line, f.column, &f.message);
            if let Some((line, column, message)) = &f.of {
                m["code"] = "goal".into();
                m["relatedInformation"] = json!([{"location": {"uri": place::uri_of(path), "range": place::range(text, *line, *column)}, "message": message}]);
            }
            m
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Project(PathBuf);

    impl Project {
        fn new(name: &str) -> Project {
            let dir = std::env::temp_dir().join(format!("rack-lsp-{name}-{}", std::process::id()));
            std::fs::create_dir_all(dir.join("src")).unwrap();
            std::fs::write(dir.join("src/lib.rt"), "fn f() {}\n").unwrap();
            Project(dir)
        }

        fn read(&self, error: Value) -> Verdict {
            read(&json!({"type": "result", "ok": false, "error": error}), &self.0, &self.0.join("rack.toml"))
        }
    }

    impl Drop for Project {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn an_error_and_each_goal_are_marked_on_their_lines() {
        let p = Project::new("goals");
        let v = p.read(json!({"code": "PROOF_FAILED", "message": "a proof does not check", "details": {"log": "/l", "failures": [
            {"message": "`f` has goals", "file": "src/lib.rt", "line": 5, "column": 1, "goals": [
                {"name": "returns", "line": 15, "text": "goal returns : x\n  -- at x = 1"}, {"name": "other", "text": "goal other"}]},
            {"message": "no `valu`", "file": "src/lib.rt", "line": 14, "column": 9, "text": "|\n14 | valu\n| ^^^^"},
            {"message": "nothing named `alloc` is in scope", "file": "src/lib.rt", "line": 2, "column": 5, "note": "run `rack lock`"},
        ]}}));
        assert_eq!((v.answer, &v.notice, v.faults.len()), (Answer::Failed, &None, 1));
        let faults = &v.faults[&p.0.join("src/lib.rt")];
        let short: Vec<_> = faults.iter().map(|f| (f.line, f.column, f.message.as_str(), f.of.is_some())).collect();
        assert_eq!(short, [
            (5, Some(1), "`f` has goals", false),
            (15, None, "goal returns : x\n  -- at x = 1", true),
            // A goal that names no line stands at its error's.
            (5, Some(1), "goal other", true),
            (14, Some(9), "no `valu`", false),
            // What rack itself says of it stands first.
            (2, Some(5), "run `rack lock`\nnothing named `alloc` is in scope", false),
        ]);
    }

    #[test]
    fn what_has_no_place_in_a_source_is_marked_in_the_manifest() {
        let p = Project::new("unplaced");
        let said = |v: Verdict| {
            assert_eq!(v.answer, Answer::Failed);
            v.faults[&p.0.join("rack.toml")].iter().map(|f| (f.line, f.message.clone())).collect::<Vec<_>>()
        };
        // A limit that stopped the check names no failure.
        assert_eq!(said(p.read(json!({"code": "BUILD_FAILED", "message": "out of memory", "details": {"log": "/l"}}))), [(1, "out of memory\n/l".to_string())]);
        let failures = json!([{"message": "a"}, {"message": "b", "file": "external/can.x+/src/lib.rt", "line": 3, "goals": [{"text": "goal g"}]}]);
        assert_eq!(
            said(p.read(json!({"code": "BUILD_FAILED", "message": "m", "details": {"log": "/l", "moreFailures": 7, "failures": failures}}))),
            [(1, "a".into()), (1, "external/can.x+/src/lib.rt:3: b\ngoal g".into()), (1, "7 more failures are in /l".into())]
        );
    }

    #[test]
    fn the_members_that_a_check_did_not_get_to_are_known() {
        let p = Project::new("members");
        let failure = |rest: &str| p.read(json!({"code": "PROOF_FAILED", "message": "m", "details": {"failures": [{"message": "a"}], "notChecked": rest}})).unreached;
        assert_eq!(failure("b,c"), ["b", "c"]);
        assert_eq!(failure(""), [""; 0]);
    }

    #[test]
    fn what_is_no_fault_of_the_code_is_a_notice() {
        let p = Project::new("notice");
        let v = p.read(json!({"code": "STALE_LOCK", "message": "run `rack lock`", "details": {"lock": "rack.lock"}}));
        assert_eq!(v, Verdict::not_checked("STALE_LOCK", "run `rack lock`"));
        assert_eq!(p.read(json!({})).answer, Answer::NotChecked, "an answer that is none is no pass");
    }
}
