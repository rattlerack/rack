//! The toolchain's smoke check: its tools run once each before it is installed or used.

use std::fs::File;
use std::io::Read;
use std::os::fd::{FromRawFd, OwnedFd};
use std::os::unix::fs::DirBuilderExt;
use std::path::Path;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use rack_failure::{Code, Error, Result};
use rack_schema::ToolchainManifest;
use rack_transport::Cancel;

/// Bounds each smoke check's command.
const SMOKE_TIMEOUT: Duration = Duration::from_secs(60);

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
    let mut fds = [0; 2];
    // SAFETY: fds is an array of two descriptors for the call to fill.
    if unsafe { libc::pipe2(fds.as_mut_ptr(), libc::O_CLOEXEC) } != 0 {
        return (String::new(), Some(format!("cannot make a pipe: {}", std::io::Error::last_os_error())));
    }
    // SAFETY: both descriptors were just made and belong to this process alone.
    let (r, w) = unsafe { (OwnedFd::from_raw_fd(fds[0]), OwnedFd::from_raw_fd(fds[1])) };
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
    let mut child = match cmd.spawn() {
        Ok(c) => c,
        Err(e) => return (String::new(), Some(e.to_string())),
    };
    drop(cmd);
    let reader = std::thread::spawn(move || {
        let mut out = Vec::new();
        let _ = File::from(r).read_to_end(&mut out);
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
