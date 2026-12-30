//! What failed, read from what Bazel, Rattle's compiler and its test runner write: the errors of a
//! build with their places and goals, and the tests that failed with their messages. Everything
//! given is bounded and names no path inside the sandbox.

use std::collections::VecDeque;
use std::io::{self, BufRead, Read};

use rack_failure::{Error, Failure, Goal, GoalParts, Place};

use crate::spec::without_root;

/// The most failures one report gives, the most goals of one error, and the most lines and the
/// longest line of one text.
const MAX_FAILURES: usize = 20;
const MAX_GOALS: usize = 10;
const MAX_LINES: usize = 20;
const MAX_LINE_CHARS: usize = 400;
/// The most lines of one part of a goal, for a program, and the longest of them.
const MAX_PART_LINES: usize = 200;
const MAX_PART_LINE_CHARS: usize = 4000;
/// The most bytes that the parts of all the goals of one error have together, their starts aside.
const MAX_PARTS_BYTES: usize = 64 << 10;

/// The failures found in an output.
#[derive(Debug, Default, PartialEq, Eq)]
pub(crate) struct Found {
    /// The tests that passed, by name.
    pub passed: Vec<String>,
    /// The tests that are ignored, by name.
    pub ignored: Vec<String>,
    pub failures: Vec<Failure>,
    /// How many more there are.
    pub more: usize,
    /// The end of what no test's verdict follows: a runner that stopped says there why.
    pub rest: String,
}

impl Found {
    /// Adds a failure, once: two actions of a build may report the same error.
    fn push(&mut self, f: Failure) {
        if self.failures.contains(&f) {
            return;
        }
        if self.failures.len() < MAX_FAILURES {
            self.failures.push(f);
        } else {
            self.more += 1;
        }
    }

    pub fn extend(&mut self, other: Found) {
        for f in other.failures {
            self.push(f);
        }
        self.passed.extend(other.passed);
        self.ignored.extend(other.ignored);
        self.more += other.more;
        if !other.rest.is_empty() {
            self.rest = other.rest;
        }
    }

    pub fn into_error(self, mut err: Error) -> Error {
        err.failures = self.failures;
        if self.more > 0 { err.with("moreFailures", self.more as i64) } else { err }
    }
}

/// Text to show: no terminal control, and each path inside the sandbox as the reader knows it, or
/// marked as the sandbox's.
pub(crate) fn plain(text: &str) -> String {
    without_sandbox_paths(&uncontrolled(text))
}

/// Text without terminal control.
fn uncontrolled(text: &str) -> String {
    let mut clean = String::with_capacity(text.len());
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '\u{1b}' {
            if chars.next_if_eq(&'[').is_some() {
                while chars.next().is_some_and(|c| !('@'..='~').contains(&c)) {}
            }
        } else if c == '\n' || c == '\t' || !c.is_control() {
            clean.push(c);
        }
    }
    clean
}

/// The sandbox's folders, and what stands for each in a message: a file of the workspace or of
/// Bazel's tree of it is named from the project's folder.
const FOLDERS: [(&str, &str); 6] = [("/scratch/workspace", ""), ("/scratch", "SANDBOX/"), ("/toolchain", "TOOLCHAIN/"), ("/cas", "CACHE/"), ("/input", ""), ("/rack", "SANDBOX/")];

fn without_sandbox_paths(text: &str) -> String {
    let path_char = |c: char| c.is_alphanumeric() || "_-.+~/".contains(c);
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(at) = rest.find('/') {
        let (before, path) = rest.split_at(at);
        out.push_str(before);
        // A path starts here unless this slash is inside one; file:// comes before one.
        let starts = out.ends_with("file://") || !out.ends_with(path_char);
        let path = if starts { without_root(path) } else { path };
        let folder = FOLDERS.iter().find(|(f, _)| path.strip_prefix(f).is_some_and(|r| !r.starts_with(|c: char| path_char(c) && c != '/')));
        match folder {
            Some((f, shown)) if starts => {
                if out.ends_with("file://") {
                    out.truncate(out.len() - "file://".len());
                }
                let mut inside = path[f.len()..].trim_start_matches('/');
                let mut shown = *shown;
                let end = inside.find(|c: char| !path_char(c)).unwrap_or(inside.len());
                if let Some(i) = inside[..end].find("/execroot/_main/") {
                    inside = &inside[i + "/execroot/_main/".len()..];
                    shown = "";
                }
                out.push_str(if shown.is_empty() && inside.starts_with(|c: char| !path_char(c)) || inside.is_empty() { "." } else { shown });
                rest = inside;
            }
            _ => {
                out.push('/');
                rest = &path[1..];
            }
        }
    }
    out.push_str(rest);
    out
}

fn clip(line: &str) -> String {
    match line.char_indices().nth(MAX_LINE_CHARS) {
        Some((at, _)) => format!("{} …", &line[..at]),
        None => line.to_string(),
    }
}

/// The first lines of a text, less the indentation of the first, saying how many it leaves out.
fn bounded(lines: &[&str]) -> String {
    let indent = lines.first().map_or(0, |l| l.len() - l.trim_start_matches(' ').len());
    let mut shown: Vec<String> = lines.iter().take(MAX_LINES).map(|l| clip(l.get(indent..).filter(|_| l[..indent].trim().is_empty()).unwrap_or(l.trim_start()))).collect();
    if lines.len() > MAX_LINES {
        shown.push(format!("… {} more lines in the log", lines.len() - MAX_LINES));
    }
    shown.join("\n")
}

/// The start of what went wrong in Bazel's output: from its first error, or its last lines when
/// it names none.
pub fn excerpt(output: &str) -> String {
    let text = plain(output);
    let lines: Vec<&str> = text.trim_end().lines().collect();
    match lines.iter().position(|l| l.starts_with("ERROR:") || l.starts_with("FATAL:")) {
        Some(at) => bounded(&lines[at..]),
        None => bounded(&lines[lines.len().saturating_sub(MAX_LINES)..]),
    }
}

/// `FILE:LINE` or `FILE:LINE:COLUMN`.
fn place(text: &str) -> Option<Place> {
    let (rest, last) = text.trim().rsplit_once(':')?;
    let last = last.parse().ok()?;
    let with_column = rest.rsplit_once(':').and_then(|(file, line)| Some((file, line.parse().ok()?)));
    let (file, line, column) = match with_column {
        Some((file, line)) => (file, line, Some(last)),
        None => (rest, last, None),
    };
    (!file.is_empty()).then(|| Place { file: file.into(), line, column })
}

/// Whether a line ends the compiler's message before it: its count of errors, or a line of
/// Bazel's own.
fn ends_message(line: &str) -> bool {
    let counts = line.strip_prefix("found ").is_some_and(|l| l.ends_with(" error") || l.ends_with(" errors"));
    let progress = line.strip_prefix('[').is_some_and(|l| l.trim_start().starts_with(|c: char| c.is_ascii_digit()) && l.contains(" / "));
    counts || progress || ["error: ", "warning: ", "INFO: ", "ERROR: ", "WARNING: ", "DEBUG: ", "FATAL: ", "FAIL: ", "Target //", "Use --"].iter().any(|p| line.starts_with(p))
}

/// The errors that Rattle's compiler reports in Bazel's output: each `error: MESSAGE`, its
/// `--> FILE:LINE:COLUMN`, and each `goal NAME, line N : STATEMENT` with the lines above it that say what is known there,
/// and those below it that say why it does not hold.
pub(crate) fn compiler_failures(output: &str) -> Found {
    let text = plain(output);
    let lines: Vec<&str> = text.lines().collect();
    let mut found = Found::default();
    for (message, body) in messages(&lines) {
        found.push(compiler_failure(message, body));
    }
    found
}

/// Each `error: MESSAGE` with the lines below it that are its own.
fn messages<'a, 't>(lines: &'a [&'t str]) -> impl Iterator<Item = (&'t str, &'a [&'t str])> {
    let mut at = 0;
    std::iter::from_fn(move || {
        while at < lines.len() {
            at += 1;
            if let Some(message) = lines[at - 1].strip_prefix("error: ") {
                let start = at;
                at = (start..lines.len()).find(|i| ends_message(lines[*i])).unwrap_or(lines.len());
                return Some((message, &lines[start..at]));
            }
        }
        None
    })
}

/// The line of an error's text that names its place. A message may have lines of its own before it.
fn arrow_of(body: &[&str]) -> Option<usize> {
    body.iter().position(|l| l.trim_start().starts_with("--> "))
}

fn place_at(line: &str) -> Option<Place> {
    place(line.trim_start().trim_start_matches("--> "))
}

/// Every error in what the compiler wrote, by its message and its place: whole, however many there are, with each file named as
/// the compiler names it.
pub fn errors_of(output: &str) -> Vec<(String, Option<Place>)> {
    let text = uncontrolled(output);
    let lines: Vec<&str> = text.lines().collect();
    messages(&lines).map(|(message, body)| (message.to_string(), arrow_of(body).and_then(|i| place_at(body[i])))).collect()
}

/// The two lines that a goal's text starts with: in words, what is not proved and where; and the goal's name, by which
/// proofs/ answers it, with what its variables stand for. The compiler has both in one line, `goal NAME, line N :
/// ⟦STATEMENT⟧ where ..`. The goals of a function's own contract are named `returns`, or that with a dash and more, and
/// `message` is the function's error.
fn in_words(message: &str, name: &str, line: Option<u32>, statement: &str) -> [String; 2] {
    let (stated, known) = statement.rsplit_once('⟧').unwrap_or((statement, ""));
    let stated = stated.strip_prefix('⟦').unwrap_or(stated).trim_end();
    let known = known.strip_prefix(" where ").map(|k| format!(", where {k}")).unwrap_or_default();
    let at = line.map(|l| format!(" at line {l}")).unwrap_or_default();
    let function = message.strip_prefix('`').and_then(|m| m.split_once("` has goals")).map(|(f, _)| f);
    let place = match (name == "returns" || name.starts_with("returns-"), function) {
        (true, Some(f)) => format!(" when `{f}` returns{at}"),
        (true, None) => format!(" at the return{at}"),
        (false, _) => at,
    };
    [format!("not proved{place}: {stated}"), format!("  goal {name}{known}")]
}

fn indent_of(line: &str) -> usize {
    line.len() - line.trim_start_matches(' ').len()
}

/// Lines without the indent that they share, and whether some are left out or cut, which the text then says too.
fn part(lines: &[&str]) -> (String, bool) {
    let indent = lines.iter().filter(|l| !l.trim().is_empty()).map(|l| indent_of(l)).min().unwrap_or(0);
    let mut cut = lines.len() > MAX_PART_LINES;
    let mut shown = Vec::new();
    for l in lines.iter().take(MAX_PART_LINES) {
        let l = l.get(indent..).unwrap_or("");
        match l.char_indices().nth(MAX_PART_LINE_CHARS) {
            Some((at, _)) => {
                cut = true;
                shown.push(format!("{} …", &l[..at]));
            }
            None => shown.push(l.trim_end().to_string()),
        }
    }
    if lines.len() > MAX_PART_LINES {
        shown.push(format!("… {} more lines in the log", lines.len() - MAX_PART_LINES));
    }
    (shown.join("\n"), cut)
}

/// Cuts a part that is longer than what is `left` of the bytes for it, and takes its length off them.
fn take_bytes(text: &mut String, left: &mut usize) -> bool {
    let cut = text.len() > *left;
    if cut {
        let at = (0..=*left).rev().find(|i| text.is_char_boundary(*i)).unwrap_or(0);
        text.truncate(at);
        text.push_str(" … the rest is in the log");
        *left = 0;
    } else {
        *left -= text.len();
    }
    cut
}

/// The parts of the goal at `body[at]`, whose line says `statement` after its name and place, with the facts `known` that are
/// stated for it; and the line after its reasons, where the facts of the next goal start. Lines of its own end before `end`.
fn goal_parts<'a>(body: &[&'a str], at: usize, end: usize, statement: &'a str, known: &[&'a str]) -> (GoalParts, usize) {
    // A statement may go on, up to the mark that closes it.
    let mut stated = vec![statement];
    let mut i = at + 1;
    while statement.starts_with('⟦') && i < end && !stated.iter().any(|l| l.contains('⟧')) {
        stated.push(body[i]);
        i += 1;
    }
    let mut names = "";
    if let Some((before, rest)) = stated.last().and_then(|l| l.rsplit_once('⟧')) {
        names = rest.strip_prefix(" where ").unwrap_or("");
        *stated.last_mut().expect("it has a line") = before;
    }
    stated[0] = stated[0].strip_prefix('⟦').unwrap_or(stated[0]);
    // The reasons are comments. One that says what is no longer known belongs to the facts below it.
    let reasons = i;
    while i < end && body[i].trim_start().starts_with("--") && !body[i].trim_start().starts_with("-- no longer known") {
        i += 1;
    }
    let why: Vec<&str> = body[reasons..i].iter().map(|l| l.trim_start().trim_start_matches("--").trim_start()).collect();
    let (first, more) = (part(&stated[..1]), part(&stated[1..]));
    let (names, why, known) = (part(&[names]), part(&why), part(known));
    let cut = first.1 || more.1 || names.1 || why.1 || known.1;
    let statement = if stated.len() > 1 { format!("{}\n{}", first.0, more.0) } else { first.0 };
    (GoalParts { statement, names: names.0, why: why.0, known: known.0, cut, start: None }, i)
}

/// Gives a goal the start of its proof that `tail`, the text below the goals, has for it; and gives the rest of that text.
fn take_start(message: &str, goals: &mut [Goal], tail: &[&str]) -> String {
    let function = message.strip_prefix('`').and_then(|m| m.split_once("` has goals")).map(|(f, _)| f);
    let mut left = Vec::new();
    let mut i = 0;
    while i < tail.len() {
        let (line, indent) = (tail[i].trim(), indent_of(tail[i]));
        i += 1;
        if line.ends_with(" goal in proofs/, like this:") {
            let lines: Vec<&str> = tail[i..].iter().take_while(|l| indent_of(l) > indent).copied().collect();
            let own = lines.iter().map(|l| indent_of(l)).min().unwrap_or(0);
            let start: Vec<&str> = lines.iter().map(|l| &l[own..]).collect();
            let of = start.iter().find_map(|l| l.strip_prefix("pub ")?.split_once(' ')?.0.strip_prefix(function?)?.strip_prefix('-'));
            if let Some(goal) = of.and_then(|name| goals.iter_mut().find(|g| g.name == name)) {
                goal.parts.start = Some(start.join("\n"));
                i += lines.len();
                continue;
            }
        }
        if line != "if a goal is false, fix the code, its contract or an invariant" {
            left.push(tail[i - 1]);
        }
    }
    let end = left.iter().rposition(|l| !l.trim().is_empty()).map_or(0, |i| i + 1);
    part(&left[..end]).0
}

/// Whether a line is of the source that the compiler draws below an error's place.
fn is_drawn(line: &str) -> bool {
    line.split_once('|').is_some_and(|(number, _)| number.trim().chars().all(|c| c.is_ascii_digit()))
}

fn compiler_failure(message: &str, body: &[&str]) -> Failure {
    let arrow = arrow_of(body);
    let place = arrow.and_then(|i| place_at(body[i]));
    let mut goals = Vec::new();
    let mut more = 0;
    // What is known at a goal is all that is stated above it; it has what the goals before it do not, from below the source line that the place comes with.
    let mut facts = arrow.map_or(0, |i| i + 1);
    facts += body[facts..].iter().take_while(|l| is_drawn(l)).count();
    let mut left = MAX_PARTS_BYTES;
    let mut i = 0;
    while i < body.len() {
        let line = body[i];
        let indent = indent_of(line);
        let stated = line[indent..].strip_prefix("goal ").and_then(|l| l.split_once(" : ")).filter(|_| indent > 0);
        let Some((head, statement)) = stated else {
            i += 1;
            continue;
        };
        let end = (i + 1..body.len()).find(|j| indent_of(body[*j]) <= indent).unwrap_or(body.len());
        let known = body.get(facts..i).unwrap_or_default();
        let mut parts;
        (parts, facts) = goal_parts(body, i, end, statement, known);
        if goals.len() < MAX_GOALS {
            for part in [&mut parts.statement, &mut parts.names, &mut parts.why, &mut parts.known] {
                parts.cut |= take_bytes(part, &mut left);
            }
            let (name, line) = head.split_once(", line ").unwrap_or((head, ""));
            let digits = line.find(|c: char| !c.is_ascii_digit()).unwrap_or(line.len());
            let line = line[..digits].parse().ok();
            let [what, which] = in_words(message, name, line, statement);
            let text: Vec<&str> = [what.as_str(), &which].into_iter().chain(body[i + 1..end].iter().map(|l| l.get(indent..).unwrap_or(""))).collect();
            goals.push(Goal { name: name.into(), line, text: bounded(&text), parts });
        } else {
            more += 1;
        }
        i = end;
    }
    let advice = if goals.is_empty() { String::new() } else { take_start(message, &mut goals, &body[facts..]) };
    if more > 0 {
        goals.last_mut().expect("the goals before the ones left out").text.push_str(&format!("\n… {more} more goals in the log"));
    }
    let text = if goals.is_empty() {
        let rest: Vec<&str> = body.iter().enumerate().filter(|(i, _)| place.is_none() || Some(*i) != arrow).map(|(_, l)| *l).collect();
        let end = rest.iter().rposition(|l| !l.trim().is_empty()).map_or(0, |i| i + 1);
        bounded(&rest[..end])
    } else {
        String::new()
    };
    Failure::Compiler { message: clip(message), place, goals, text, advice, more_goals: more, note: String::new() }
}

/// `err` with what the compiler reports in `output`, or, when it reports nothing there, the start of
/// what went wrong.
pub fn compiler_error(err: Error, output: &str) -> Error {
    let found = compiler_failures(output);
    if found.failures.is_empty() { err.with("diagnostics", excerpt(output)) } else { found.into_error(err) }
}

/// Reads one line, without its end, keeping no more of it than a line may show.
fn read_line(r: &mut impl BufRead) -> io::Result<Option<String>> {
    const KEPT: u64 = 16 << 10;
    let mut line = Vec::new();
    if r.by_ref().take(KEPT).read_until(b'\n', &mut line)? == 0 {
        return Ok(None);
    }
    if line.last() != Some(&b'\n') {
        r.skip_until(b'\n')?;
    }
    Ok(Some(String::from_utf8_lossy(&line).trim_end_matches(['\n', '\r']).to_string()))
}

/// The tests that a rattle_test's log says failed. Its runner writes a line for each test,
/// `ok NAME`, `ignored NAME` or `FAILED NAME: REASON`, below all that the test itself wrote.
pub(crate) fn test_failures(mut log: impl BufRead) -> io::Result<Found> {
    // The end of what the test now running wrote.
    const KEPT: usize = 200;
    let mut wrote: VecDeque<String> = VecDeque::new();
    let mut found = Found::default();
    while let Some(line) = read_line(&mut log)? {
        // Bazel's heading, before the first test.
        if line.starts_with("-----") && wrote.back().is_some_and(|l| l.starts_with("Executing tests from ")) {
            wrote.clear();
            continue;
        }
        if let Some(name) = line.strip_prefix("ok      ") {
            found.passed.push(plain(name));
            wrote.clear();
        } else if let Some(name) = line.strip_prefix("ignored ") {
            found.ignored.push(plain(name));
            wrote.clear();
        } else if let Some((name, reason)) = line.strip_prefix("FAILED  ").and_then(|l| l.split_once(": ")) {
            wrote.retain(|l| !is_shells_report(l, reason));
            found.push(test_failure(&plain(name), &plain(reason), wrote.make_contiguous()));
            wrote.clear();
        } else if line != "timeout: the monitored command dumped core" {
            if wrote.len() == KEPT {
                wrote.pop_front();
            }
            wrote.push_back(line);
        }
    }
    found.rest = last(wrote.make_contiguous());
    Ok(found)
}

/// Whether this line is the runner's shell telling of the signal that ended the test it failed for `reason`, as in
/// `../rattle+/bazel/run_tests.sh: line 31:  3339 Illegal instruction     timeout "$@"`. The runner means to hide it, and
/// says the same in its reason. Of the published toolchains, 0.3.58 hides it and 0.27.376 does not.
fn is_shells_report(line: &str, reason: &str) -> bool {
    let number = |text: &str| !text.is_empty() && text.bytes().all(|b| b.is_ascii_digit());
    // Linux's name of the signal, and macOS's, which its number follows.
    let signals = match reason {
        "panicked" => ["Illegal instruction ", "Illegal instruction: 4 "],
        "ran out of room" => ["Trace/breakpoint trap ", "Trace/BPT trap: 5 "],
        _ => return false,
    };
    let told = || {
        let (at, report) = line.split_once("rattle+/bazel/run_tests.sh: line ")?.1.split_once(": ")?;
        let (process, ended) = report.trim_start().split_once(' ')?;
        let rest = signals.iter().find_map(|s| ended.strip_prefix(s))?.trim_start();
        let command = rest.strip_prefix("(core dumped)").unwrap_or(rest).trim_start();
        Some(number(at) && number(process) && (command == "timeout \"$@\"" || command.starts_with("perl -e 'alarm shift;") && command.ends_with(" \"$@\"")))
    };
    told() == Some(true)
}

/// The last lines of what a test wrote.
fn last(lines: &[String]) -> String {
    let text = plain(&lines[lines.len().saturating_sub(MAX_LINES)..].join("\n"));
    text.lines().map(clip).collect::<Vec<_>>().join("\n").trim().to_string()
}

fn test_failure(name: &str, reason: &str, wrote: &[String]) -> Failure {
    // As the runner's own should_panic does, the last panic is the test's.
    let panic = wrote.iter().rposition(|l| l.starts_with("panicked: ") || l.starts_with("panicked at ") && l.ends_with(':'));
    let (mut message, mut at, mut output) = (None, None, None);
    match panic {
        Some(i) => {
            let text = plain(&wrote[i..].join("\n"));
            let mut lines: Vec<&str> = text.lines().collect();
            if let Some(first) = lines[0].strip_prefix("panicked: ") {
                lines[0] = first;
            } else {
                at = place(lines.remove(0).trim_start_matches("panicked at ").trim_end_matches(':'));
            }
            message = Some(bounded(&lines));
        }
        None => output = Some(last(wrote)).filter(|o| !o.is_empty()),
    }
    Failure::Test { name: clip(name), reason: clip(reason), message, place: at, output, declared: None }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(file: &str, line: u32, column: u32) -> Option<Place> {
        Some(Place { file: file.into(), line, column: Some(column) })
    }

    /// Bazel's output for a false contract, with a goal explained in `reasons` lines.
    fn false_contract(facts: usize, reasons: usize) -> String {
        let mut b = String::from(
            "[63 / 71] Checking the theorem of //:wire.tests; 24s processwrapper-sandbox\n\
             ERROR: /scratch/workspace/BUILD.bazel:9:15: Checking the theorem of //:wire.tests failed: (Exit 1): rattle failed\n\n\
             error: `frame-body_length` has goals that its tactic doesn't prove\n  --> src/frame.rt:19:1\n   |\n19 | pub fn body_length(header: [u8; 4]) -> Option<u32>\n   | ^\n",
        );
        for i in 0..facts {
            b.push_str(&format!("      fact-{i} : {{ result : ℕ; }}\n"));
        }
        b.push_str("    goal returns-clause-fits, line 28 : ⟦n ≤ 16777216⟧ where result = known.value\n");
        for i in 0..reasons {
            b.push_str(&format!("      -- reason {i}\n"));
        }
        b.push_str("    if a goal is false, fix the code, its contract or an invariant\n    otherwise answer each goal in proofs/, like this:\n      from RattleGenerated.Prelude use ThisTarget\n\nfound 1 error\nTarget //:wire failed to build\nINFO: Elapsed time: 62.483s\n");
        b
    }

    #[test]
    fn a_goals_first_line_says_in_words_what_is_not_proved() {
        let text = |message: &str, goal: &str| match compiler_failure(message, &["  --> src/lib.rt:3:1", goal, "      -- why"]) {
            Failure::Compiler { goals, .. } => goals[0].text.clone(),
            f => panic!("{f:?}"),
        };
        let of = "`f` has goals that its tactic doesn't prove";
        assert_eq!(text(of, "    goal returns, line 4 : ⟦n ≤ 3⟧"), "not proved when `f` returns at line 4: n ≤ 3\n  goal returns\n  -- why");
        // Another kind of goal, one with no line, one whose statement goes on, and one of an error that names no function.
        assert_eq!(text(of, "    goal overflow_add-2, line 5 : ⟦a + b ≤ 255⟧ where a = args.a"), "not proved at line 5: a + b ≤ 255\n  goal overflow_add-2, where a = args.a\n  -- why");
        assert_eq!(text(of, "    goal prove : ⟦⟦x⟧ ≡ 1⟧"), "not proved: ⟦x⟧ ≡ 1\n  goal prove\n  -- why");
        assert_eq!(text(of, "    goal returns, line 4 : ⟦n ≤"), "not proved when `f` returns at line 4: n ≤\n  goal returns\n  -- why");
        assert_eq!(text("goals are open", "    goal returns-in-None, line 4 : ⟦n ≤ 3⟧"), "not proved at the return at line 4: n ≤ 3\n  goal returns-in-None\n  -- why");
    }

    #[test]
    fn a_proofs_error_gives_its_place_and_goal_whatever_its_length() {
        for (facts, reasons) in [(2, 3), (5000, 3), (3, 5000)] {
            let found = compiler_failures(&false_contract(facts, reasons));
            let [Failure::Compiler { message, place, goals, text, .. }] = &found.failures[..] else { panic!("{found:?}") };
            assert_eq!(message, "`frame-body_length` has goals that its tactic doesn't prove");
            assert_eq!(*place, at("src/frame.rt", 19, 1));
            assert_eq!((goals.len(), goals[0].name.as_str(), goals[0].line), (1, "returns-clause-fits", Some(28)));
            assert!(goals[0].text.starts_with("not proved when `frame-body_length` returns at line 28: n ≤ 16777216\n  goal returns-clause-fits, where result = known.value\n  -- reason 0\n"), "{}", goals[0].text);
            assert!(goals[0].text.lines().count() <= MAX_LINES + 1 && !goals[0].text.contains("fix the code"), "{}", goals[0].text);
            assert_eq!(text, "");
        }
    }

    /// The one failure in src/ of a log that rack check kept, with its goals.
    fn kept(log: &str) -> (Vec<Goal>, String) {
        let of_source = compiler_failures(log).failures.into_iter().find_map(|f| match f {
            Failure::Compiler { goals, advice, place: Some(p), .. } if p.file.starts_with("src/") => Some((goals, advice)),
            _ => None,
        });
        of_source.expect("a failure in src/")
    }

    #[test]
    fn a_goals_parts_are_the_compilers_words() {
        let (goals, advice) = kept(include_str!("../../../testdata/check-logs/two-goals.log"));
        let [first, second] = &goals[..] else { panic!("{goals:?}") };
        let known = "this-call : ThisCall\nargs : { value : ℕ; low : ℕ; }\nranges : { value : args.value < (2 ^ 8); low : args.low < (2 ^ 8); }\nif-value-low : { value : ℕ; branch :\n| inl way\n  if-value-low : { is : args.value ≤ args.low; }";
        assert!(first.parts.known.starts_with(known) && first.parts.known.ends_with("ranges-if-value-low : { value : if-value-low.value < (2 ^ 8); }"), "{}", first.parts.known);
        assert_eq!((first.parts.statement.as_str(), first.parts.names.as_str()), ("result ≡ value", "value = args.value, result = if-value-low.value"));
        assert!(first.parts.why.starts_with("change the statement") && first.parts.why.contains("\nat `known.") && !first.parts.why.contains("--"), "{}", first.parts.why);
        // Nothing more is known at the second, and only the first has a start.
        assert_eq!((second.parts.statement.as_str(), second.parts.known.as_str(), second.parts.cut), ("result ≤ 3", "", false));
        assert_eq!(second.parts.start, None);
        assert_eq!(
            first.parts.start.as_deref().unwrap().lines().collect::<Vec<_>>(),
            [
                "from RattleGenerated.Prelude use ThisTarget",
                "mod proofs ⦃this_target : ThisTarget⦄ where",
                "from Rattle.goals.crate.needs use two-returns-goal",
                "pub two-returns {𝓁} : two-returns-goal {𝓁}",
                "-- A tactic sees inside an `unfoldable` spec only with the line `unfolding NAME` here.",
                "two-returns known = grind_qf",
            ]
        );
        assert_eq!(advice, "");
    }

    #[test]
    fn a_goal_has_what_is_stated_beyond_those_above_it_and_a_missing_invariant_is_advice() {
        let log = include_str!("../../../testdata/check-logs/loop.log");
        let (goals, advice) = kept(log);
        let known: Vec<&str> = goals.iter().map(|g| g.parts.known.as_str()).collect();
        assert_eq!(known.len(), 5);
        assert!(known[0].starts_with("given loop-i : up-loop-i → Type κ\n") && known[1].starts_with("loop-i : { i : ℕ; invariant") && known[3].is_empty(), "{known:?}");
        assert_eq!(known[4], "-- no longer known: loop-i-test, i\nloop-i-test : { is : args.n ≤ loop-i.i; }");
        // Together they are all that the log states, each line once.
        let stated = |l: &&str| ["given ", "-- up-", "-- no longer", "this-call ", "args ", "ranges", "loop-i ", "loop-i-test ", "i "].iter().any(|s| l.trim_start().starts_with(s));
        assert_eq!(known.iter().flat_map(|k| k.lines()).map(str::trim).collect::<Vec<_>>(), log.lines().filter(stated).map(str::trim).collect::<Vec<_>>());
        assert_eq!(goals.iter().filter(|g| g.parts.start.is_some()).map(|g| g.name.as_str()).collect::<Vec<_>>(), [goals[0].name.as_str()]);
        assert!(advice.starts_with("give those in proofs/Invariants.antt, like this:\n  from RattleGenerated") && advice.ends_with("= record { loop-i = ..; loop-i-measure = ..; }"), "{advice}");
    }

    #[test]
    fn a_part_that_is_cut_says_so() {
        for (facts, reasons, cut) in [(2, 3, false), (5000, 3, true), (3, 5000, true)] {
            let found = compiler_failures(&false_contract(facts, reasons));
            let Failure::Compiler { goals, .. } = &found.failures[0] else { panic!("{found:?}") };
            let parts = &goals[0].parts;
            assert_eq!(parts.cut, cut, "{facts} {reasons}");
            assert!(parts.known.lines().count() <= MAX_PART_LINES + 1 && parts.why.lines().count() <= MAX_PART_LINES + 1);
            assert_eq!(parts.known.ends_with(&format!("… {} more lines in the log", facts - facts.min(MAX_PART_LINES))), facts > MAX_PART_LINES);
        }
        // The goals of one error share a bound, and those above it keep what they have.
        let fact = format!("      {}", "é".repeat(1000));
        let body: Vec<&str> = (0..4).flat_map(|_| std::iter::repeat_n(fact.as_str(), 12).chain(["    goal g : ⟦a⟧"])).collect();
        let Failure::Compiler { goals, .. } = compiler_failure("`f` has goals", &body) else { panic!() };
        assert_eq!(goals.iter().map(|g| g.parts.cut).collect::<Vec<_>>(), [false, false, true, true]);
        assert!(goals.iter().map(|g| g.parts.known.len()).sum::<usize>() < MAX_PARTS_BYTES + 100 && goals[2].parts.known.ends_with("é … the rest is in the log"));
        let long = "x".repeat(MAX_PART_LINE_CHARS + 1);
        let failure = compiler_failure("`f` has goals", &["  --> src/lib.rt:3:1", &format!("      {long}"), "    goal returns : ⟦a", "      ≡ b⟧ where a = args.a"]);
        let Failure::Compiler { goals, .. } = failure else { panic!() };
        assert!(goals[0].parts.cut && goals[0].parts.known.ends_with("x …"));
        assert_eq!((goals[0].parts.statement.as_str(), goals[0].parts.names.as_str()), ("a\n≡ b", "a = args.a"));
    }

    #[test]
    fn an_error_without_a_goal_keeps_its_source_lines() {
        let output = "error: expected `u8`, found `bool`\n  --> bodies.rt:11:5\n   |\n11 |     true\n   |     ^^^^\n\nerror: there is no crate\n\nfound 2 errors\n";
        let want = [
            Failure::Compiler { message: "expected `u8`, found `bool`".into(), place: at("bodies.rt", 11, 5), goals: vec![], text: "|\n11 |     true\n|     ^^^^".into(), advice: String::new(), more_goals: 0, note: String::new() },
            Failure::Compiler { message: "there is no crate".into(), place: None, goals: vec![], text: String::new(), advice: String::new(), more_goals: 0, note: String::new() },
        ];
        assert_eq!(compiler_failures(output).failures, want);
    }

    #[test]
    fn an_error_that_two_actions_report_is_given_once() {
        let one = false_contract(2, 3);
        assert_eq!(compiler_failures(&format!("{one}{one}")), compiler_failures(&one));
    }

    const LOG: &str = "exec ${PAGER:-/usr/bin/less} \"$0\" || exit 1\nExecuting tests from //:wire_test\n-----------------------------------------------------------------------------\n\
        ok      wire::tests::json_accepts_values\ntimeout: the monitored command dumped core\nFAILED  wire::tests::counters_are_canonical: panicked\n\
        before\npanicked at src/tests.rt:16:18:\nattempt to add with overflow\nfor 3\ntimeout: the monitored command dumped core\nFAILED  wire::tests::adds: panicked\n\
        panicked: no entry found for key\nFAILED  wire::tests::finds: panicked\nleft 4, right 5\nFAILED  wire::tests::ends: returned an error\n1 passed, 4 failed\n";

    #[test]
    fn a_tests_log_names_each_test_that_failed() {
        let test = |name: &str, reason: &str, message: Option<&str>, place, output: Option<&str>| Failure::Test {
            name: format!("wire::tests::{name}"),
            reason: reason.into(),
            message: message.map(str::to_string),
            place,
            output: output.map(str::to_string),
            declared: None,
        };
        let found = test_failures(LOG.as_bytes()).unwrap();
        let want = [
            test("counters_are_canonical", "panicked", None, None, None),
            test("adds", "panicked", Some("attempt to add with overflow\nfor 3"), at("src/tests.rt", 16, 18), None),
            test("finds", "panicked", Some("no entry found for key"), None, None),
            test("ends", "returned an error", None, None, Some("left 4, right 5")),
        ];
        assert_eq!(found.failures, want);
        assert_eq!(found.passed, ["wire::tests::json_accepts_values"]);
        let found = test_failures("ignored wire::slow\nok      wire::quick\n".as_bytes()).unwrap();
        assert_eq!((found.ignored, found.passed), (vec!["wire::slow".to_string()], vec!["wire::quick".to_string()]));
    }

    // What the runner of toolchain 0.27.376 wrote of these tests, on Linux, and one line as macOS's shell words it.
    #[test]
    fn a_shells_report_of_a_signal_is_not_what_a_test_wrote() {
        // A test's own words stay, however near they come.
        const OWN: &str = "Illegal instruction\nmy/run_tests.sh: line 3: no such file\nrattle+/bazel/run_tests.sh: line 31: 7 Illegal instruction in \"$@\"\n";
        let shell = |process: u32, signal: &str| format!("../rattle+/bazel/run_tests.sh: line 31:  {process} {signal}timeout \"$@\"\n");
        let log = [
            shell(3339, "Illegal instruction     "), "FAILED  a::asserts: panicked\n".into(),
            "got 4\n".into(), shell(3344, "Illegal instruction     (core dumped) "), "FAILED  a::writes: panicked\n".into(),
            "panicked: there is no n\n".into(), shell(3360, "Illegal instruction     "), "FAILED  a::expects: panicked\n".into(),
            shell(3364, "Trace/breakpoint trap   "), "FAILED  a::recurses: ran out of room\n".into(),
            "/x/rattle+/bazel/run_tests.sh: line 36:   812 Illegal instruction: 4  perl -e 'alarm shift; exec @ARGV or die \"$ARGV[0]: $!\\n\"' \"$@\"\n".into(), "FAILED  a::on_a_mac: panicked\n".into(),
            OWN.into(), "FAILED  a::says_so_itself: panicked\n".into(),
            shell(3368, "Illegal instruction     "), "FAILED  a::returns: returned an error\n".into(),
        ].concat();
        let test = |name: &str, reason: &str, message: Option<&str>, output: Option<&str>| Failure::Test {
            name: format!("a::{name}"), reason: reason.into(), message: message.map(str::to_string), place: None, output: output.map(str::to_string), declared: None,
        };
        let want = [
            test("asserts", "panicked", None, None),
            test("writes", "panicked", None, Some("got 4")),
            test("expects", "panicked", Some("there is no n"), None),
            test("recurses", "ran out of room", None, None),
            test("on_a_mac", "panicked", None, None),
            test("says_so_itself", "panicked", None, Some(OWN.trim_end())),
            test("returns", "returned an error", None, Some(shell(3368, "Illegal instruction     ").trim_end())),
        ];
        assert_eq!(test_failures(log.as_bytes()).unwrap().failures, want);
    }

    #[test]
    fn a_log_with_many_failures_or_none_is_bounded() {
        let many: String = (0..MAX_FAILURES + 5).map(|i| format!("FAILED  a::t{i}: panicked\n")).collect();
        let found = test_failures(many.as_bytes()).unwrap();
        assert_eq!((found.failures.len(), found.more), (MAX_FAILURES, 5));
        let endless = format!("{}\nthere are no tests\n", "x".repeat(1 << 20));
        let found = test_failures(endless.as_bytes()).unwrap();
        assert!(found.failures.is_empty() && found.rest.ends_with("there are no tests") && found.rest.len() < 1000, "{} bytes", found.rest.len());
    }

    #[test]
    fn no_text_names_a_path_inside_the_sandbox() {
        for (text, want) in [
            ("ERROR: /scratch/workspace/BUILD.bazel:9:15: x", "ERROR: BUILD.bazel:9:15: x"),
            ("(see /scratch/bazel/c92f/execroot/_main/bazel-out/k8/test.log)", "(see bazel-out/k8/test.log)"),
            ("in /scratch/workspace: x", "in .: x"),
            ("file:///scratch/bazel/c92f/a", "SANDBOX/bazel/c92f/a"),
            ("no /toolchain/bin/bazel or /cas/sha256/ab", "no TOOLCHAIN/bin/bazel or CACHE/sha256/ab"),
            ("src/toolchain/a.rt //toolchain/b:c /toolchainx 1/2", "src/toolchain/a.rt //toolchain/b:c /toolchainx 1/2"),
            ("\u{1b}[31mred\u{1b}[0m\u{7}", "red"),
        ] {
            assert_eq!(plain(text), want);
        }
    }

    #[test]
    fn an_excerpt_starts_at_bazels_first_error() {
        let output = format!("INFO: a\nERROR: /scratch/workspace/BUILD.bazel:1:1: no such rule\n{}", "INFO: more\n".repeat(50));
        let shown = excerpt(&output);
        assert!(shown.starts_with("ERROR: BUILD.bazel:1:1: no such rule\n") && shown.ends_with("more lines in the log"), "{shown}");
        assert_eq!(excerpt("one\ntwo\n"), "one\ntwo");
    }
}
