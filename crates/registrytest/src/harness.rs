//! The harness of the test binaries that are the sandbox's init too, which Rust's own harness
//! cannot be: it runs the tests the arguments name, one at a time, and reports each.

use std::panic::{AssertUnwindSafe, catch_unwind};

/// How a test that did not fail ended: it passed, or was skipped and says why.
pub type Outcome = Result<(), String>;

/// A test: its name and its body, which panics to fail.
pub type Test = (&'static str, fn() -> Outcome);

/// Runs the tests that the process's arguments name, by substring or exactly with --exact, or
/// every one; --list lists them. Exits with status 101 if one failed.
pub fn run_tests(tests: &[Test]) {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let exact = args.iter().any(|a| a == "--exact");
    let filters: Vec<&str> = args.iter().filter(|a| !a.starts_with("--")).map(String::as_str).collect();
    if args.iter().any(|a| a == "--list") {
        for (name, _) in tests {
            println!("{name}: test");
        }
        return;
    }
    let chosen: Vec<_> = tests.iter().filter(|(name, _)| filters.is_empty() || filters.iter().any(|f| if exact { name == f } else { name.contains(f) })).collect();
    let (mut passed, mut failed, mut skipped) = (0, 0, 0);
    println!("\nrunning {} tests", chosen.len());
    for (name, f) in chosen {
        match catch_unwind(AssertUnwindSafe(f)) {
            Ok(Ok(())) => {
                passed += 1;
                println!("test {name} ... ok");
            }
            Ok(Err(why)) => {
                skipped += 1;
                println!("test {name} ... skipped: {why}");
            }
            Err(_) => {
                failed += 1;
                println!("test {name} ... FAILED");
            }
        }
    }
    println!("\ntest result: {}. {passed} passed; {failed} failed; {skipped} skipped\n", if failed == 0 { "ok" } else { "FAILED" });
    if failed > 0 {
        std::process::exit(101);
    }
}
