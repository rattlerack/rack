//! rack's tests of the sandbox and of Bazel in it, each platform's in its own file.
//!
//! The test binary is the sandbox's init too, as rack's executable is: started with INIT_COMMAND, it
//! runs the init; on a Mac, with TRY, it tries one thing, inside a sandbox or out of it. Otherwise it
//! runs the tests its arguments name, by substring, or exactly with --exact.

mod common;
#[cfg(target_os = "linux")]
#[path = "linux.rs"]
mod platform;
#[cfg(target_os = "macos")]
#[path = "macos.rs"]
mod platform;
#[cfg(target_os = "macos")]
mod try_one;

use std::fs;
use std::path::{Path, PathBuf};

use rack_bazel::read_links;
use rack_failure::Code;
use rack_registrytest::{Outcome, run_tests};

fn main() {
    let args: Vec<String> = std::env::args().collect();
    match args.get(1).map(String::as_str) {
        Some(rack_bazel::INIT_COMMAND) => std::process::exit(rack_bazel::init(&args[2..])),
        Some(rack_bazel::TERMINAL_COMMAND) => std::process::exit(rack_bazel::terminal(&args[2..])),
        #[cfg(target_os = "linux")]
        Some(platform::SESSION) => platform::hold_a_session(),
        #[cfg(target_os = "macos")]
        Some(try_one::TRY) => std::process::exit(try_one::try_one(&args[2..])),
        _ => {}
    }
    let mut tests = platform::TESTS.to_vec();
    tests.extend(common::TESTS);
    tests.push(("exported_links_are_checked", exported_links_are_checked));
    run_tests(&tests);
}

/// A folder for one test, removed when it ends.
struct Scratch(PathBuf);

impl Scratch {
    fn new(name: &str) -> Scratch {
        use std::hash::{BuildHasher, Hasher};
        let n = std::collections::hash_map::RandomState::new().build_hasher().finish();
        let dir = std::env::temp_dir().join(format!("rack-bazel-{name}-{}-{n}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        Scratch(dir)
    }

    fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = rack_project::remove_tree(&self.0);
    }
}

// What the sandbox says of links is checked on the host before a path of it is used.
fn exported_links_are_checked() -> Outcome {
    let dir = Scratch::new("links");
    fs::create_dir_all(dir.path().join("links")).unwrap();
    for (links, good) in [
        (r#"{"a/b":"/toolchain/lib/std"}"#, true),
        (r#"{"a":"/scratch/workspace/src/lib.rt"}"#, true),
        (r#"{"a":"/etc/passwd"}"#, false),
        (r#"{"a":"/toolchain/../etc/passwd"}"#, false),
        (r#"{"../a":"/toolchain/lib"}"#, false),
        (r#"{"/a":"/toolchain/lib"}"#, false),
        (r#"{"a":"/toolchainother/x"}"#, false),
        ("[]", false),
    ] {
        fs::write(dir.path().join("links/t.json"), links).unwrap();
        let got = read_links(dir.path(), "t");
        assert_eq!(got.is_ok(), good, "{links}: {got:?}");
        if let Err(e) = got {
            assert_eq!(e.code, Code::Integrity, "{links}");
        }
    }
    Ok(())
}
