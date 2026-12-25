//! What a failed proof and a failed test tell their reader, on the real toolchain: a project with a
//! false contract and one with a bug that a single assertion covers.

use std::fs;
use std::path::Path;

use rack_e2e::*;
use rack_registrytest::{Catalog, Outcome};
use serde_json::Value;

const CONTRACT: &str = "ensures { result ≡ specs.clamped value low high }";

pub fn a_failure_says_what_failed_and_where() -> Outcome {
    let (rack, archive) = real_toolchain()?;
    let origin = public_origin()?;
    let manifest = manifest_of(&archive);
    let issued = a_minute_ago();
    let toolchain = publish_toolchain(&origin, &manifest, &archive, issued);
    deploy(&origin, &Catalog { sequence: 1, issued, previous: None, toolchains: vec![toolchain], cans: vec![], files: vec![], before: None });
    let site = Site::new("e2e-failures", &origin);
    let a = site.place("a");
    a.rack(&rack, 0, &["toolchain", "install", &manifest.id]);
    a.rack(&rack, 0, &["toolchain", "default", &manifest.id]);
    let work = a.work();

    for (kind, root, commands) in [("bin", "src/main.rt", &[("check", "check.log"), ("run", "build.log")][..]), ("lib", "src/lib.rt", &[("check", "check.log"), ("build", "build.log"), ("test", "test-build.log"), ("verify", "verify.log")])] {
        let name = format!("wrong_{kind}");
        a.cli(&rack, &work, 0, &["init", &name, "--kind", kind]);
        let project = work.join(&name);
        a.cli(&rack, &project, 0, &["lock"]);
        let source = project.join(root);
        let good = fs::read_to_string(&source).unwrap();

        // The false contract: clamp returns its value unchanged.
        let wrong = replaced(&good, CONTRACT, "ensures { result ≡ value }");
        // The goal is about what the body gives: the `if` whose last arm is `value`.
        let returned = wrong.lines().position(|l| l == "        value").unwrap() + 2;
        fs::write(&source, &wrong).unwrap();
        for (command, log) in commands {
            let ran = a.raw(&rack, &project, &[command]);
            assert_eq!(ran.code, 6, "rack {command}: {ran:?}");
            let place = format!("--> {root}:{}:", line_of(&wrong, "fn clamp"));
            let goal = format!("goal returns, line {returned} : ");
            in_order(&ran.stderr, &["a proof does not check", "error: `clamp` has goals", &place, &goal, &format!("log: {}", project.join(".rack/reports").join(log).display())]);
            names_nothing_inside(&project, &ran.stderr);
            let whole = report(&project, log);
            assert!(whole.contains("error: `clamp` has goals") && whole.contains("\nfound "), "{log}:\n{whole}");
            // run has no --json.
            if *command == "run" {
                continue;
            }
            let e = a.cli(&rack, &project, 6, &[command]);
            let failure = &e["details"]["failures"][0];
            assert!(e["code"] == "PROOF_FAILED" && text(&failure["message"]).starts_with("`clamp` has goals"), "{command}: {e}");
            assert!(failure["file"] == root && failure["line"] == line_of(&wrong, "fn clamp") && failure["goals"][0]["line"] == returned, "{command}: {e}");
            names_its_log(&project, &e, log);
        }

        // The bug: one assertion no longer holds.
        let wrong = replaced(&good, "assert!(clamp(42, 10, 100) == 42);", "assert!(clamp(42, 10, 100) == 43);");
        fs::write(&source, &wrong).unwrap();
        let test = format!("{name}::clamps_into_the_range");
        let declared = line_of(&wrong, "fn clamps_into_the_range");
        let ran = a.raw(&rack, &project, &["test"]);
        assert_eq!(ran.code, 6, "rack test: {ran:?}");
        in_order(&ran.stderr, &["tests failed", &format!("FAILED {test}: panicked"), &format!("the test is at {root}:{declared}"), "/.rack/reports/test.log"]);
        names_nothing_inside(&project, &ran.stderr);
        let e = a.cli(&rack, &project, 6, &["test"]);
        let failure = &e["details"]["failures"][0];
        assert!(e["code"] == "TEST_FAILED" && failure["test"] == test && failure["reason"] == "panicked" && failure["declaredFile"] == root && failure["declaredLine"] == declared, "{e}");
        names_its_log(&project, &e, "test.log");
        let whole = report(&project, "test.log");
        assert!(whole.contains(&format!("FAILED  {test}: panicked")) && whole.contains("0 passed, 1 failed"), "test.log:\n{whole}");
    }
    Ok(())
}

fn replaced(source: &str, old: &str, new: &str) -> String {
    assert_eq!(source.matches(old).count(), 1, "the template does not hold {old:?} exactly once");
    source.replacen(old, new, 1)
}

fn line_of(source: &str, text: &str) -> usize {
    source.lines().position(|l| l.contains(text)).unwrap_or_else(|| panic!("no line holds {text:?}")) + 1
}

fn report(project: &Path, name: &str) -> String {
    let file = project.join(".rack/reports").join(name);
    fs::read_to_string(&file).unwrap_or_else(|e| panic!("{}: {e}", file.display()))
}

/// Checks that the texts stand in `told` in this order.
pub fn in_order(told: &str, texts: &[&str]) {
    let mut from = 0;
    for t in texts {
        from += told[from..].find(t).unwrap_or_else(|| panic!("no {t:?} where it is due in:\n{told}")) + t.len();
    }
}

/// Checks that a failure names the report as its log, and nothing inside the sandbox.
fn names_its_log(project: &Path, failure: &Value, name: &str) {
    assert_eq!(Path::new(text(&failure["details"]["log"])), project.join(".rack/reports").join(name), "{failure}");
    names_nothing_inside(project, &failure.to_string());
}

/// Checks that a message names no path of the sandbox, whose folder is /scratch. The project's own path may hold that word.
fn names_nothing_inside(project: &Path, told: &str) {
    assert!(!told.replace(project.to_str().unwrap(), "").contains("/scratch"), "a path inside the sandbox:\n{told}");
}
