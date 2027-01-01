//! How the tests of a crate are run: which one takes long, and those that a name names (`rack test NAME`). A test's
//! whole name, as rack prints it, names that test alone; any other names every test whose name contains it. What is built and proved is the same as for all the tests: only the
//! run of the test program is told the name, by a script of rack's own, which hands the toolchain's runner those lines
//! of the compiler's list of tests. Which tests there are is known only once the compiler has listed them, since a
//! macro may write some.

use std::collections::BTreeMap;
use std::fs;
use std::path::Path;

use rack_bazel::Outcome;
use rack_failure::{Code, Error, Result};

const SCRIPT: &str = include_str!("run_tests.sh");

/// How many seconds a test runs before it is told of, as Cargo tells of one.
const SLOW: &str = "60";

/// Where the script and the name lie in the stage: in rack's own folder of it, which rack makes anew for each run and
/// to which nothing of the project's own .rack is copied.
pub(crate) const FOLDER: &str = ".rack/tests";

/// The most tests that a list names.
const SHOWN: usize = 20;

/// Refuses what is no test's name, before anything is built.
pub(crate) fn validate(name: &str) -> Result<()> {
    if name.is_empty() || name.contains(|c: char| c.is_whitespace() || c.is_control()) {
        return Err(Error::new(Code::InvalidArgument, format!("{name:?} is no test's name, nor a part of one")).with("name", name));
    }
    Ok(())
}

/// The script's path inside the sandbox.
pub(crate) fn script() -> String {
    format!("{}/{FOLDER}/run.sh", rack_bazel::WORKSPACE_PATH)
}

/// The path under /scratch where the script writes the names of the tests that take long.
pub(crate) fn slow_tests() -> String {
    format!("workspace/{FOLDER}/slow-tests")
}

/// Puts the script in the stage at `dir`, and the name of the tests to run, if not all are.
pub(crate) fn stage(dir: &Path, name: Option<&str>) -> Result<()> {
    use std::os::unix::fs::PermissionsExt;
    let folder = dir.join(FOLDER);
    let run = folder.join("run.sh");
    fs::create_dir_all(&folder)
        .and_then(|()| name.map_or(Ok(()), |name| fs::write(folder.join("name"), name)))
        .and_then(|()| fs::write(folder.join("slow"), SLOW))
        .and_then(|()| fs::write(&run, SCRIPT))
        .and_then(|()| fs::set_permissions(&run, fs::Permissions::from_mode(0o755)))
        .map_err(|e| Error::wrap(Code::Io, e, "cannot stage what runs the tests"))
}

/// The result of a run of the tests that `name` names, which ended as `ended`: how many tests of each target it left
/// out. No name passes without a test that ran.
pub(crate) fn check(name: &str, members: &[String], run: &Outcome, ended: Result<()>) -> Result<BTreeMap<String, usize>> {
    match ended {
        Ok(()) => {}
        Err(e) if e.code == Code::TestFailed => {
            let left: usize = run.chosen_tests()?.values().map(|c| c.left_out).sum();
            return Err(if left == 0 { e } else { e.with("notRun", left as i64).hint(did_not_run(left)) });
        }
        Err(e) => return Err(e),
    }
    let targets = run.chosen_tests()?;
    if let Some(target) = run.tests.keys().find(|t| !targets.contains_key(*t)) {
        return Err(Error::new(Code::Internal, format!("the compiler's list of the tests of {target} is missing, so rack cannot tell which ran")));
    }
    if targets.values().any(|c| c.ran > 0) {
        return Ok(targets.into_iter().map(|(target, c)| (target, c.left_out)).collect());
    }
    Err(refused_by(name, members, &targets.into_values().collect::<Vec<_>>()))
}

/// Why a name for which no test ran in any of these runs, which are all there are of these members, is refused.
pub(crate) fn refused_by(name: &str, members: &[String], runs: &[rack_bazel::Chosen]) -> Error {
    let ignored: Vec<&str> = runs.iter().flat_map(|c| &c.ignored).map(String::as_str).collect();
    let all: Vec<&str> = runs.iter().flat_map(|c| &c.all).map(|t| t.name.as_str()).collect();
    refused(name, members, &ignored, all)
}

/// Why a name for which no test ran is refused: `ignored` are those that it names and that are ignored, and `all` every test
/// of these members.
pub(crate) fn refused(name: &str, members: &[String], ignored: &[&str], mut all: Vec<&str>) -> Error {
    let refused = |why: String| Error::new(Code::InvalidArgument, why).with("name", name);
    if !ignored.is_empty() {
        return refused(format!("{name} names only tests that are ignored, and none ran: {}", listed(ignored)));
    }
    let whose = members.join(", ");
    if all.is_empty() {
        return refused(format!("no test is named {name}: {whose} {} no tests", if members.len() == 1 { "has" } else { "have" }));
    }
    // Those that are as close by their names.
    all.sort();
    all.sort_by_cached_key(|test| distance(name, test));
    refused(format!("no test of {whose} has {name} in its name; there {}: {}", if all.len() == 1 { "is" } else { "are" }, listed(&all)))
}

/// What is said of the tests that a name left out.
pub fn did_not_run(left: usize) -> String {
    format!("{left} other test{} did not run: `rack test` runs them all", if left == 1 { "" } else { "s" })
}

/// The names of tests, with commas between: some of them, and how many more there are.
pub fn listed(tests: &[&str]) -> String {
    let shown = tests[..tests.len().min(SHOWN)].join(", ");
    if tests.len() > SHOWN { format!("{shown}, and {} more", tests.len() - SHOWN) } else { shown }
}

/// How many letters differ between a name and the end of a test's name that has as many parts.
fn distance(name: &str, test: &str) -> usize {
    let parts: Vec<&str> = test.split("::").collect();
    let end = parts[parts.len().saturating_sub(name.split("::").count())..].join("::");
    let end: Vec<char> = end.chars().collect();
    let mut row: Vec<usize> = (0..=end.len()).collect();
    for (i, a) in name.chars().enumerate() {
        let mut before = std::mem::replace(&mut row[0], i + 1);
        for (j, b) in end.iter().enumerate() {
            let changed = before + usize::from(a != *b);
            before = row[j + 1];
            row[j + 1] = changed.min(before + 1).min(row[j] + 1);
        }
    }
    row[end.len()]
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::process::Command;

    const LIST: &str = "0 wire::adds \n1 wire::adds_twice \n2 wire::tests::sinks panics too deep\n3 wire::slow ignored\n";

    /// What is said and the names of the slow tests, when the script runs `program` with tests that are slow after a second. Each harness
    /// is the shell script `harness`, and the runner `runner`.
    fn ran(at: &str, name: Option<&str>, program: &str, runner: &str, harness: &str) -> (bool, String, Option<String>) {
        let dir = std::env::temp_dir().join(format!("rack-named-{at}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        stage(&dir, name).unwrap();
        fs::write(dir.join("list"), LIST).unwrap();
        fs::write(dir.join(FOLDER).join("slow"), "1").unwrap();
        for (file, text) in [("runner", runner), ("plain", harness), ("io", harness)] {
            fs::write(dir.join(file), format!("#!/bin/bash\n{text}\n")).unwrap();
            fs::set_permissions(dir.join(file), std::os::unix::fs::PermissionsExt::from_mode(0o755)).unwrap();
        }
        fs::write(dir.join("program"), program).unwrap();
        fs::set_permissions(dir.join("program"), std::os::unix::fs::PermissionsExt::from_mode(0o755)).unwrap();
        let ran = Command::new(dir.join(FOLDER).join("run.sh")).args(["./program", "9"]).current_dir(&dir).env("TEST_TMPDIR", &dir).output().unwrap();
        let slow = fs::read_to_string(dir.join(FOLDER).join("slow-tests")).ok();
        fs::remove_dir_all(&dir).unwrap();
        (ran.status.success(), String::from_utf8(ran.stdout).unwrap() + &String::from_utf8(ran.stderr).unwrap(), slow)
    }

    /// What the runner is handed, or what the script says, for a name; with `program` in place of the rule's own.
    fn chosen(at: &str, name: &str, program: &str) -> (bool, String) {
        let (passed, said, _) = ran(at, Some(name), program, "echo \"${1##*/} ${2##*/} ${4:-}\"\ncat \"$3\"", "");
        (passed, said)
    }

    // The runner sees each harness end as it does, by a status or by a signal, and a test that goes on is told of once, while it runs.
    // The signal is one that leaves no core: a system may take longer over a core than a test here may take.
    #[test]
    fn a_test_that_takes_long_is_told_of_and_not_ended() {
        let runner = "while read -r id name _; do\n  status=0; { \"$1\" $id; } 2> /dev/null || status=$?\n  echo \"$name $status $4\"\ndone < \"$3\"\nexit 3";
        let harness = "case $1 in 0) exit 50 ;; 1) sleep 2.5; exit 51 ;; 2) kill -KILL $$ ;; *) exit 52 ;; esac";
        let (passed, said, slow) = ran("slow", None, PROGRAM, runner, harness);
        assert_eq!((passed, said.as_str()), (false, "wire::adds 50 9\nwire::adds_twice 51 9\nwire::tests::sinks 137 9\nwire::slow 52 9\n"));
        assert_eq!(slow.as_deref(), Some("wire::adds_twice\n"));
    }

    // A later toolchain's rule may start its tests otherwise: all of them are run then as they would be, and none is told of.
    #[test]
    fn a_test_program_that_rack_does_not_know_runs_all_its_tests() {
        for program in ["#!/bin/sh\nset -e\nexec ./runner plain io list \"$@\"\n", "#!/bin/sh\nexec ./runner plain io none \"$@\"\n"] {
            let (passed, said, slow) = ran("other", None, program, "echo \"$1 $2 $3 $4\"", "");
            assert!(passed && said.starts_with("plain io ") && said.ends_with(" 9\n") && slow.is_none(), "{said}");
        }
    }

    const PROGRAM: &str = "#!/bin/sh\nexec ./runner plain io list \"$@\"\n";

    #[test]
    fn a_whole_name_names_one_test_and_a_part_all_that_contain_it() {
        for (name, lines) in [
            ("wire::adds", &["0 wire::adds "][..]),
            ("adds", &["0 wire::adds ", "1 wire::adds_twice "]),
            ("tests::", &["2 wire::tests::sinks panics too deep"]),
            ("slow", &["3 wire::slow ignored"]),
            // Letters that a shell's pattern would read otherwise, and a word of a line that is not its name.
            ("a*s", &[]),
            ("deep", &[]),
        ] {
            let want = if lines.is_empty() { "no test here has the name\n".to_string() } else { format!("harness io-harness 9\n{}\n", lines.join("\n")) };
            assert_eq!(chosen("part", name, PROGRAM), (true, want), "{name}");
        }
    }

    #[test]
    fn a_test_program_that_rack_does_not_know_is_refused() {
        for program in ["#!/bin/sh\nexec ./runner plain io list\n", "#!/bin/sh\nset -e\nexec ./runner plain io list \"$@\"\n", "#!/bin/sh\nexec ./runner plain io none \"$@\"\n", ""] {
            let (passed, said) = chosen("unknown", "adds", program);
            assert!(!passed && said.starts_with("rack cannot choose among the tests: "), "{program:?}: {said}");
        }
    }

    #[test]
    fn an_error_lists_the_closest_tests_first_and_no_more_than_some() {
        let mut tests = ["wire::tests::finds", "wire::tests::counters_are_canonical", "wire::adds"];
        tests.sort_by_cached_key(|t| distance("counters_are_canoncal", t));
        assert_eq!(tests[0], "wire::tests::counters_are_canonical");
        tests.sort_by_cached_key(|t| distance("wire::ads", t));
        assert_eq!(tests[0], "wire::adds");
        assert_eq!((distance("adds", "wire::adds"), distance("", "a::b"), distance("abc", "c")), (0, 1, 2));
        let many = vec!["t"; SHOWN + 5];
        assert!(listed(&many).ends_with("t, and 5 more") && listed(&many[..SHOWN]).ends_with("t, t"));
    }

    #[test]
    fn a_name_with_a_space_or_nothing_is_refused() {
        for name in ["", " ", "a b", "a\n"] {
            assert_eq!(validate(name).unwrap_err().code, Code::InvalidArgument, "{name:?}");
        }
        validate("wire::adds").unwrap();
    }
}
