//! The toolchain's smoke check: its tools run once each before it is installed or used.

use std::io::Read;
use std::os::unix::fs::DirBuilderExt;
use std::path::Path;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use rack_failure::{Code, Error, Result};
use rack_schema::ToolchainManifest;
use rack_transport::Cancel;

/// Bounds each smoke check's command.
const SMOKE_TIMEOUT: Duration = Duration::from_secs(60);

/// How long a tool may stay open for writing before it is started. A process that another thread starts
/// has every file of this one open until it runs its own program, the tool just written among them, and
/// the kernel starts no program that is open for writing.
const BUSY_TIMEOUT: Duration = Duration::from_secs(2);

fn brief(out: &str, err: Option<&str>) -> String {
    let mut out = out.trim().to_string();
    if out.len() > 200 {
        let mut cut = 200;
        while !out.is_char_boundary(cut) {
            cut -= 1;
        }
        out.truncate(cut);
    }
    match err {
        Some(e) => format!("{e} {out}"),
        None => out,
    }
}

/// Runs one tool with `home` as its folder and home, its stdout and stderr in one stream, and
/// returns what it wrote with the failure, if it failed.
fn run(cancel: &Cancel, root: &Path, home: &Path, tool: &str, args: &[&str]) -> (String, Option<String>) {
    let (mut r, w) = match std::io::pipe() {
        Ok(ends) => ends,
        Err(e) => return (String::new(), Some(format!("cannot make a pipe: {e}"))),
    };
    let w2 = match w.try_clone() {
        Ok(w2) => w2,
        Err(e) => return (String::new(), Some(e.to_string())),
    };
    let mut cmd = Command::new(root.join(tool));
    let home_var = home.as_os_str().to_os_string();
    cmd.args(args)
        .current_dir(home)
        .env_clear()
        .env("PATH", "/usr/bin:/bin")
        .env("HOME", home_var)
        .env("LANG", "C.UTF-8")
        .env("LC_ALL", "C.UTF-8")
        .env("DBUS_SESSION_BUS_ADDRESS", "disabled:")
        .stdin(Stdio::null())
        .stdout(Stdio::from(w))
        .stderr(Stdio::from(w2));
    let asked = Instant::now();
    let mut child = loop {
        match cmd.spawn() {
            Ok(c) => break c,
            Err(e) if e.kind() == std::io::ErrorKind::ExecutableFileBusy && asked.elapsed() < BUSY_TIMEOUT && !cancel.is_cancelled() => {
                std::thread::sleep(Duration::from_millis(5));
            }
            Err(e) => return (String::new(), Some(e.to_string())),
        }
    };
    drop(cmd);
    let reader = std::thread::spawn(move || {
        let mut out = Vec::new();
        let _ = r.read_to_end(&mut out);
        out
    });
    let start = Instant::now();
    let failure = loop {
        match child.try_wait() {
            Ok(Some(status)) if status.success() => break None,
            Ok(Some(status)) => break Some(status.to_string()),
            Ok(None) => {}
            Err(e) => break Some(e.to_string()),
        }
        if cancel.is_cancelled() || start.elapsed() >= SMOKE_TIMEOUT {
            let _ = child.kill();
            let _ = child.wait();
            break Some(if cancel.is_cancelled() { "context canceled".into() } else { "signal: killed".into() });
        }
        std::thread::sleep(Duration::from_millis(5));
    };
    let out = reader.join().unwrap_or_default();
    (String::from_utf8_lossy(&out).into_owned(), failure)
}

/// Runs the toolchain's tools once each, with an environment of their own and nothing inherited:
/// Bazel must report the version toolchain.json names, the compiler must print its usage, and AnTT its
/// version. The toolchain's archive was authenticated before any of them runs.
pub fn smoke(cancel: &Cancel, root: &Path, m: &ToolchainManifest) -> Result<()> {
    let home = {
        use std::hash::{BuildHasher, Hasher};
        let n = std::collections::hash_map::RandomState::new().build_hasher().finish();
        let dir = std::env::temp_dir().join(format!("rack-smoke-{n}"));
        std::fs::DirBuilder::new().mode(0o700).create(&dir).map_err(|e| Error::wrap(Code::Io, e, "cannot make a folder for the toolchain's smoke check"))?;
        dir
    };
    let checked = (|| {
        let fail = |tool: &str, why: String| Error::new(Code::Integrity, format!("the toolchain's smoke check failed: {tool} {why}")).with("tool", tool);
        let want = format!("bazel {}\n", m.bazel_version);
        let (out, err) = run(cancel, root, &home, &m.tools.bazel, &["--version"]);
        if err.is_some() || out != want {
            return Err(fail(&m.tools.bazel, format!("--version did not print bazel {}: {}", m.bazel_version, brief(&out, err.as_deref()))));
        }
        let (out, err) = run(cancel, root, &home, &m.tools.rattle, &["--help"]);
        if err.is_some() || !out.starts_with("usage: rattle ") {
            return Err(fail(&m.tools.rattle, format!("--help did not print its usage: {}", brief(&out, err.as_deref()))));
        }
        let (out, err) = run(cancel, root, &home, &m.tools.antt, &["--version"]);
        if err.is_some() || !out.starts_with("antt ") {
            return Err(fail(&m.tools.antt, format!("--version did not print its version: {}", brief(&out, err.as_deref()))));
        }
        Ok(())
    })();
    let _ = rack_project::remove_tree(&home);
    checked
}

// A Mac starts a program that is open for writing.
#[cfg(all(test, target_os = "linux"))]
mod tests {
    use super::*;
    use std::io::Write;
    use std::os::unix::fs::PermissionsExt;

    // A tool that is open for writing for a moment is started once it is not, and one that stays so is not.
    #[test]
    fn test_a_tool_that_is_still_open_for_writing() {
        let dir = std::env::temp_dir().join(format!("rack-smoke-busy-{}", std::process::id()));
        std::fs::create_dir(&dir).unwrap();
        let mut tool = std::fs::File::create(dir.join("tool")).unwrap();
        tool.write_all(b"#!/bin/sh\necho ran\n").unwrap();
        tool.set_permissions(std::fs::Permissions::from_mode(0o755)).unwrap();
        let (cancel, start) = (Cancel::new(), Instant::now());
        let (out, err) = run(&cancel, &dir, &dir, "tool", &[]);
        assert!(out.is_empty() && err.is_some_and(|e| e.contains("Text file busy")) && start.elapsed() >= BUSY_TIMEOUT);
        let held = std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(200));
            drop(tool);
        });
        assert_eq!(run(&cancel, &dir, &dir, "tool", &[]), ("ran\n".to_string(), None));
        held.join().unwrap();
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
