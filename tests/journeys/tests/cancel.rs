//! What ends while rack reads every file of its toolchain, which takes minutes on a slow disk.

use std::io::{Read, Write};
use std::path::Path;
use std::process::Stdio;
use std::time::{Duration, Instant};

use rack_journeys::World;
use serde_json::{Value, json};

/// How long anything may take to end that is told to.
const AT_ONCE: Duration = Duration::from_secs(2);

fn world(name: &str) -> World {
    World::new(env!("CARGO_BIN_EXE_rack-on-a-world"), name)
}

fn names(dir: &Path) -> Vec<String> {
    std::fs::read_dir(dir).into_iter().flatten().map(|e| e.unwrap().file_name().to_string_lossy().into_owned()).collect()
}

/// Nothing half made is where the prepared toolchain or the project's own part of a check would be.
#[track_caller]
fn nothing_is_left(w: &World) {
    let prepared = names(&w.at("home/.cache/rattlerack/prepared"));
    assert!(prepared.iter().all(|n| n.ends_with(".lock")), "{prepared:?}");
    let own = names(&w.at("app/.rack/check"));
    assert!(own.iter().all(|n| n.ends_with(".lock")), "{own:?}");
}

#[test]
fn ctrl_c_ends_a_check_that_reads_the_toolchain_and_the_next_one_goes_on() {
    let w = world("cancel-reading");
    let before = w.files("app");
    let mend = w.slow_toolchain();
    let mut s = w.rack("app", &["check"]).start();
    s.sees("checking the toolchain's files").types("\x03");
    let pressed = Instant::now();
    let e = s.end();
    assert!(e.code == 130 && e.given_back && pressed.elapsed() < AT_ONCE, "after {:?}: {e:?}", pressed.elapsed());
    assert_eq!(e.screen.last().unwrap(), "error: rack check was cancelled before it was done");
    assert!(w.files("app") == before);
    nothing_is_left(&w);

    // Cut off a moment later, while Bazel prepares the toolchain, it leaves as little.
    mend();
    let mut s = w.rack("app", &["check"]).slow(50).start();
    s.sees("of 100").types("\x03");
    let e = s.end();
    assert_eq!(e.code, 130, "{e:?}");
    nothing_is_left(&w);

    let e = w.rack("app", &["check"]).terminals(false, false, false).run();
    assert!(e.code == 0 && e.stderr.contains("preparing toolchain 0.1.0 for quick checks") && !e.stderr.contains("damaged"), "{e:?}");
    // What it made is whole: the one after it makes nothing.
    let e = w.rack("app", &["check"]).terminals(false, false, false).run();
    assert!(e.code == 0 && !e.stderr.contains("preparing"), "{e:?}");
}

#[test]
fn an_editors_exit_ends_all_that_reads_the_toolchain() {
    let w = world("exit-reading");
    let _mend = w.slow_toolchain();
    let mut lsp = w.rack("app", &["lsp"]).piped().stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::null()).spawn().unwrap();
    let (mut to, mut from) = (lsp.stdin.take().unwrap(), lsp.stdout.take().unwrap());
    let heard = std::thread::spawn(move || from.read_to_end(&mut Vec::new()).map(drop));
    let mut tell = |m: Value| write!(to, "Content-Length: {}\r\n\r\n{m}", m.to_string().len()).unwrap();
    tell(json!({"jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {"capabilities": {}}}));
    tell(json!({"jsonrpc": "2.0", "method": "initialized", "params": {}}));
    // A source has the project checked, and a proof file has AnTT's server started.
    for file in ["src/main.rt", "proofs/Lib.antt"] {
        let at = w.at("app").join(file);
        let document = json!({"uri": format!("file://{}", at.display()), "languageId": "rattle", "version": 1, "text": std::fs::read_to_string(&at).unwrap()});
        tell(json!({"jsonrpc": "2.0", "method": "textDocument/didOpen", "params": {"textDocument": document}}));
    }
    let deadline = Instant::now() + Duration::from_secs(10);
    let started = |what: &str| w.ran().iter().any(|(_, args)| args.contains(what));
    while !(started("--antt") && started("check")) {
        assert!(Instant::now() < deadline, "only these were started: {:?}", w.ran());
        std::thread::sleep(Duration::from_millis(10));
    }
    std::thread::sleep(Duration::from_millis(500));

    tell(json!({"jsonrpc": "2.0", "id": 2, "method": "shutdown"}));
    tell(json!({"jsonrpc": "2.0", "method": "exit"}));
    let told = Instant::now();
    // SAFETY: signal 0 is sent to no process; it only asks whether one is there.
    let there = |pid: libc::pid_t| unsafe { libc::kill(pid, 0) } == 0;
    let mut ended = None;
    let left = loop {
        ended = ended.or(lsp.try_wait().unwrap());
        let left: Vec<_> = w.ran().into_iter().filter(|(pid, _)| there(*pid)).collect();
        if ended.is_some() && left.is_empty() || told.elapsed() >= AT_ONCE {
            break left;
        }
        std::thread::sleep(Duration::from_millis(10));
    };
    for (pid, _) in &left {
        // SAFETY: each is a process of this world, which only this test starts any in.
        unsafe { libc::kill(*pid, libc::SIGKILL) };
    }
    let status = lsp.wait().unwrap();
    heard.join().unwrap().unwrap();
    assert!(left.is_empty(), "{AT_ONCE:?} after `exit` these still run: {left:?}");
    assert!(status.success(), "{status}");
}
