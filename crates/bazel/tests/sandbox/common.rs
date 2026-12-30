//! What a sandbox does on every platform: it ends in time, takes signals and a stdin, and exports.

use std::collections::BTreeMap;
use std::fs;
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, mpsc};
use std::time::{Duration, Instant};

use rack_bazel::*;
use rack_registrytest::{Outcome, Test};
use rack_transport::Cancel;

use crate::Scratch;
use crate::platform::{nothing_left, sandbox};

pub const TESTS: [Test; 13] = [
    ("an_export_is_held_to_its_bytes_and_to_files", an_export_is_held_to_its_bytes_and_to_files),
    ("what_a_command_tells_is_heard_while_it_runs", what_a_command_tells_is_heard_while_it_runs),
    ("what_has_no_limit_goes_on", what_has_no_limit_goes_on),
    ("a_full_scratch_is_told_by_its_room_alone", a_full_scratch_is_told_by_its_room_alone),
    ("watchdog_ends_timed_out_and_cancelled_runs", watchdog_ends_timed_out_and_cancelled_runs),
    ("an_interrupt_is_the_programs", an_interrupt_is_the_programs),
    ("a_started_command_needs_its_input_no_more", a_started_command_needs_its_input_no_more),
    ("a_command_whose_input_does_not_fit_never_starts", a_command_whose_input_does_not_fit_never_starts),
    ("a_frozen_sandbox_stands_still", a_frozen_sandbox_stands_still),
    ("a_command_reads_only_the_stdin_it_is_given", a_command_reads_only_the_stdin_it_is_given),
    ("export_only_results_of_success_and_no_links", export_only_results_of_success_and_no_links),
    ("export_of_a_folder", export_of_a_folder),
    ("gathered_folders_come_out_of_a_failure_too", gathered_folders_come_out_of_a_failure_too),
];

/// Small enough for a test host, and short.
pub fn test_limits() -> Limits {
    Limits { memory_bytes: Some(1 << 30), memory_by: MemoryBy::Rack, pids: Some(64), cpus: Some(2), scratch_bytes: Some(256 << 20), file_bytes: Some(128 << 20), output_bytes: Some(1 << 20), timeout: Some(Duration::from_secs(60)), test_time: None }
}

/// A host folder to bind, holding the files given.
pub fn input(s: &Scratch, name: &str, files: &[(&str, &str)]) -> PathBuf {
    let dir = s.path().join(name);
    for (f, content) in files {
        let path = dir.join(f);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(&path, content).unwrap();
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&path, fs::Permissions::from_mode(0o755)).unwrap();
    }
    fs::create_dir_all(&dir).unwrap();
    dir
}

pub fn run(s: &Sandbox, mut spec: Spec) -> (RunResult, String, String) {
    if let [shell, _, script] = &mut spec.command[..]
        && shell == "bash" {
            // A script names the sandbox's paths as they are without its root.
            *script = script_under(s, script);
        }
    let out = Arc::new(Mutex::new(Vec::<u8>::new()));
    let err = Arc::new(Mutex::new(Vec::<u8>::new()));
    spec.stdout = Some(out.clone() as Sink);
    spec.stderr = Some(err.clone() as Sink);
    let res = s.run(&Cancel::new(), &spec).unwrap_or_else(|e| panic!("the sandbox failed: {e}\nstderr: {}", String::from_utf8_lossy(&err.lock().unwrap())));
    let text = |b: &Arc<Mutex<Vec<u8>>>| String::from_utf8_lossy(&b.lock().unwrap()).into_owned();
    (res, text(&out), text(&err))
}

pub fn cmd(script: &str) -> Vec<String> {
    vec!["bash".into(), "-c".into(), script.into()]
}

fn watchdog_ends_timed_out_and_cancelled_runs() -> Outcome {
    let s = sandbox()?;
    let mut l = test_limits();
    let most = Duration::from_secs(2);
    l.timeout = Some(most);
    let started = Instant::now();
    let (res, _, _) = run(&s, Spec { command: cmd("sleep 600 & sleep 600 & wait"), limits: l, ..Spec::default() });
    assert!(res.timed_out && res.exit_code != 0, "timed out {}, exit {}", res.timed_out, res.exit_code);
    assert!(started.elapsed() <= most + Duration::from_secs(5), "the timed-out run took {:?} to end", started.elapsed());
    nothing_left(&s);

    let cancel = Cancel::new();
    let c = cancel.clone();
    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || {
        std::thread::sleep(Duration::from_secs(1));
        tx.send(Instant::now()).unwrap();
        c.cancel();
    });
    let res = s.run(&cancel, &Spec { command: cmd("sleep 600 & sleep 600 & wait"), limits: test_limits(), ..Spec::default() }).unwrap();
    let cancelled_at = rx.recv().unwrap();
    assert!(res.cancelled, "the run was not marked cancelled");
    // N08: the process tree ends within five seconds of cancellation.
    assert!(cancelled_at.elapsed() <= Duration::from_secs(5), "the cancelled run took {:?} to end", cancelled_at.elapsed());
    nothing_left(&s);
    Ok(())
}

/// Runs `script` announced, as rack trace runs a program, and calls `then` with its token once it wrote
/// "ready".
pub fn announced(s: &Sandbox, script: &str, limits: Limits, then: impl FnOnce(&Cancel) + Send + 'static) -> (RunResult, String) {
    let (out, cancel) = (Arc::new(Mutex::new(Vec::<u8>::new())), Cancel::new());
    let (written, token) = (out.clone(), cancel.clone());
    let acting = std::thread::spawn(move || {
        let deadline = Instant::now() + Duration::from_secs(10);
        while !String::from_utf8_lossy(&written.lock().unwrap()).contains("ready") {
            assert!(Instant::now() < deadline, "the program never started");
            std::thread::sleep(Duration::from_millis(10));
        }
        then(&token);
    });
    let res = s.run(&cancel, &Spec { command: cmd(script), stdout: Some(out.clone() as Sink), announce: Some(Arc::new(|| {})), limits, ..Spec::default() }).unwrap();
    acting.join().unwrap();
    let said = String::from_utf8_lossy(&out.lock().unwrap()).into_owned();
    (res, said)
}

// Ctrl-C reaches the user's program and what it started, which end as they like; neither rack's init
// nor bubblewrap ends them.
fn an_interrupt_is_the_programs() -> Outcome {
    let s = sandbox()?;
    let handles = "trap 'echo caught; exit 7' INT; echo ready; while :; do sleep 0.05; done";
    let (res, said) = announced(&s, handles, test_limits(), |c| assert!(c.interrupt(), "the program does not take interrupts"));
    assert!(res.exit_code == 7 && !res.cancelled && said == "ready\ncaught\n", "{res:?} {said:?}");
    let (res, _) = announced(&s, "echo ready; exec sleep 600", test_limits(), |c| assert!(c.interrupt()));
    assert_eq!(res.exit_code, 128 + libc::SIGINT, "a program that leaves the interrupt to the system: {res:?}");
    // A build is rack's: an interrupt is not passed on, and cancels it instead.
    let cancel = Cancel::new();
    let token = cancel.clone();
    std::thread::spawn(move || {
        std::thread::sleep(Duration::from_secs(1));
        assert!(!token.interrupt(), "an interrupt was passed on to a build");
        token.cancel();
    });
    let res = s.run(&cancel, &Spec { command: cmd("sleep 600"), limits: test_limits(), ..Spec::default() }).unwrap();
    assert!(res.cancelled && !cancel.interrupt(), "{res:?}");
    nothing_left(&s);
    Ok(())
}

/// A folder with a file of this many bytes, whose last line alone is not zeros.
fn large_input(dir: &Scratch, bytes: usize) -> PathBuf {
    let input = input(dir, "input", &[]);
    let mut data = vec![0u8; bytes];
    data.extend_from_slice(b"\nthe end\n");
    fs::write(input.join("large"), data).unwrap();
    input
}

// It is said to have started only once all of its input is copied, however long that takes: whoever hears it may
// remove the input.
fn a_started_command_needs_its_input_no_more() -> Outcome {
    let s = sandbox()?;
    let dir = Scratch::new("started");
    let input = large_input(&dir, 100 << 20);
    let (removes, times) = (input.clone(), Arc::new(AtomicUsize::new(0)));
    let told = times.clone();
    let announce: Started = Arc::new(move || {
        told.fetch_add(1, Ordering::SeqCst);
        fs::remove_dir_all(&removes).unwrap();
    });
    let script = format!("while [ -e {}/input/large ]; do sleep 0.05; done; wc -c < large; tail -n 1 large", s.root());
    let (res, out, err) = run(&s, Spec { input: Some(input.clone()), command: cmd(&script), announce: Some(announce), limits: test_limits(), ..Spec::default() });
    let said: Vec<&str> = out.lines().map(str::trim).collect();
    assert!(res.started && res.exit_code == 0 && said == [((100 << 20) + 9).to_string().as_str(), "the end"], "{res:?} {out:?} {err:?}");
    assert!(times.load(Ordering::SeqCst) == 1 && !input.exists());
    nothing_left(&s);
    Ok(())
}

fn a_command_whose_input_does_not_fit_never_starts() -> Outcome {
    let s = sandbox()?;
    let dir = Scratch::new("no-room");
    let input = large_input(&dir, 100 << 20);
    let announce: Started = Arc::new(|| panic!("a command without its input was said to have started"));
    let limits = Limits { scratch_bytes: Some(32 << 20), ..test_limits() };
    let (res, out, err) = run(&s, Spec { input: Some(input), command: cmd("echo ran"), announce: Some(announce), limits, ..Spec::default() });
    assert!(!res.started && res.exit_code != 0 && out.is_empty() && err.contains("cannot stage the input"), "{res:?} {out:?} {err:?}");
    nothing_left(&s);
    Ok(())
}

// Each line is heard while the command goes on, whoever of its processes wrote it, and none can move a terminal's cursor.
fn what_a_command_tells_is_heard_while_it_runs() -> Outcome {
    let s = sandbox()?;
    let heard = Arc::new(Mutex::new(vec![]));
    let (to, began) = (heard.clone(), Instant::now());
    let told = Told { at: "workspace/tells".into(), to: Arc::new(move |line| to.lock().unwrap().push((line.to_string(), began.elapsed()))) };
    let script = "echo one > /scratch/workspace/tells; (echo two > /scratch/workspace/tells); printf 'th\\033[31mree\\n' > /scratch/workspace/tells; sleep 2; echo done";
    let (res, out, err) = run(&s, Spec { command: cmd(script), told: Some(told), limits: test_limits(), ..Spec::default() });
    assert!(res.exit_code == 0 && out == "done\n" && err.is_empty(), "{res:?} {out} {err}");
    let heard = heard.lock().unwrap();
    assert_eq!(heard.iter().map(|(line, _)| line.as_str()).collect::<Vec<_>>(), ["one", "two", "th[31mree"]);
    assert!(began.elapsed() - heard[2].1 > Duration::from_secs(1), "it was heard only at the end: {heard:?}");
    nothing_left(&s);
    Ok(())
}

// Whether a failed command filled its scratch is what the init saw of the room there, though it is back when the command ends and
// nobody said a word of it. No word of the command's changes it, nor anything that it writes where the init tells rack.
fn a_full_scratch_is_told_by_its_room_alone() -> Outcome {
    let s = sandbox()?;
    let limits = Limits { scratch_bytes: Some(64 << 20), ..test_limits() };
    let ran = |spec: Spec| {
        let (res, out, err) = run(&s, Spec { limits, watch_room: true, ..spec });
        let told = res.scratch_filled("the command", &limits, &err);
        (res, told, format!("{out}{err}"))
    };
    let of = |script: &str| ran(Spec { command: cmd(script), ..Spec::default() });
    let full = |(res, told, said): (RunResult, Option<rack_failure::Error>, String)| {
        let e = told.unwrap_or_else(|| panic!("a full scratch was not told: {res:?} {said}"));
        assert!(e.code == rack_failure::Code::Unfinished && e.message.starts_with("the command filled its scratch space of 0.0625 GiB, so it did not finish"), "{e}");
        assert!(e.details["limit"].to_string() == SCRATCH && e.details["scratchLeft"].to_string() == res.least_room.unwrap().to_string(), "{e:?}");
        said
    };
    assert_eq!(full(of("head -c 100000000 /dev/zero 2> /dev/null > /scratch/fill; sleep 0.05; rm /scratch/fill; exit 1")), "");
    // So it is where there is room again at once, as Bazel makes it, which takes away what did not fit: one process fills the scratch and removes
    // its file. A look every 5 ms missed some of these on Linux. A Mac's disk takes long to fill, and there it missed none.
    let at_once = "perl -e '$part = q(x) x 1000000; open F, q(>), q(/scratch/fill) or die; 1 while syswrite F, $part; unlink q(/scratch/fill); close F'; exit 1";
    for _ in 0..if cfg!(target_os = "macos") { 5 } else { 40 } {
        assert_eq!(full(of(at_once)), "");
    }
    let dir = Scratch::new("no-room-left");
    let said = full(ran(Spec { input: Some(large_input(&dir, 100 << 20)), command: cmd("echo ran"), ..Spec::default() }));
    assert!(said.contains("cannot stage the input"), "{said}");

    // A Mac's disk refuses a write while it still shows some room.
    let full = if cfg!(target_os = "macos") { 4 << 20 } else { 64 << 10 };
    let (res, told, _) = of("head -c 100000000 /dev/zero > /scratch/fill; exit 0");
    assert!(told.is_none() && res.exit_code == 0 && res.least_room.is_some_and(|room| room < full), "a command that passed: {res:?}");
    let (res, told, said) = of("echo No space left on device >&2; exit 1");
    assert!(told.is_none() && said.contains("No space left") && res.least_room.is_some_and(|room| room > 48 << 20), "a scratch with room: {res:?}");

    // One word there, and what the init tells is no number: rack fails.
    let everywhere = "for n in {3..254}; do eval \"echo x >&$n\"; done; for f in /proc/[0-9]*/fd/{3..9}; do echo x > $f; done; exit 1";
    let (res, told, said) = of(everywhere);
    assert!(told.is_none() && res.exit_code == 1 && res.least_room.is_some_and(|room| room > 48 << 20), "{res:?} {said}");
    let (res, _, _) = run(&s, Spec { command: cmd("exit 1"), limits, ..Spec::default() });
    assert_eq!(res.least_room, None, "nobody asked");
    nothing_left(&s);
    Ok(())
}

// Each command passes one small limit, which ends it or refuses it something. With no such limit, and all the others, it goes on.
fn what_has_no_limit_goes_on() -> Outcome {
    let s = sandbox()?;
    type Case = (&'static str, fn(&mut Limits), fn(&mut Limits), &'static str);
    let cases: [Case; 6] = [
        ("scratch", |l| l.scratch_bytes = Some(32 << 20), |l| l.scratch_bytes = None, "head -c 64000000 /dev/zero > /scratch/fill && echo went on"),
        ("time", |l| l.timeout = Some(Duration::from_secs(1)), |l| l.timeout = None, "sleep 2; echo went on"),
        ("memory", |l| l.memory_bytes = Some(64 << 20), |l| l.memory_bytes = None, "perl -e 'my @a; push @a, \"x\" x 1e7 while @a < 20; sleep 1; print \"went on\\n\"'"),
        ("processes", |l| l.pids = Some(8), |l| l.pids = None, "for i in $(seq 24); do sleep 1 & done; wait; [ $(jobs -p | wc -l) = 0 ] && echo went on"),
        ("file size", |l| l.file_bytes = Some(1 << 20), |l| l.file_bytes = None, "head -c 4000000 /dev/zero > /scratch/big && echo went on"),
        ("output", |l| l.output_bytes = Some(64 << 10), |l| l.output_bytes = None, "head -c 4000000 /dev/zero && echo && echo went on"),
    ];
    for (name, small, none, script) in cases {
        let ran = |set: fn(&mut Limits)| {
            let mut limits = test_limits();
            set(&mut limits);
            let (res, out, errs) = run(&s, Spec { command: cmd(script), limits, ..Spec::default() });
            nothing_left(&s);
            (res.exit_code == 0 && res.ended().is_none() && errs.is_empty() && out.ends_with("went on\n"), format!("{name}: {res:?} {errs:.300}"))
        };
        let ((held, how), (goes_on, why)) = (ran(small), ran(none));
        assert!(!held, "a small limit did not hold: {how}");
        assert!(goes_on, "no limit held: {why}");
    }
    Ok(())
}

// Stopped with rack, a sandbox does nothing, and its time limit does not run.
fn a_frozen_sandbox_stands_still() -> Outcome {
    let s = sandbox()?;
    let most = Duration::from_secs(4);
    let limits = Limits { timeout: Some(most), ..test_limits() };
    let counts = "echo ready; for i in $(seq 20); do echo $i; sleep 0.1; done";
    let started = Instant::now();
    let (res, said) = announced(&s, counts, limits, |c| {
        c.freeze(true);
        std::thread::sleep(Duration::from_secs(5));
        c.freeze(false);
    });
    assert!(started.elapsed() > Duration::from_secs(5) && !res.timed_out && res.exit_code == 0, "{res:?}");
    assert!(said.ends_with("20\n") && res.duration < most, "{res:?} {said:?}");
    nothing_left(&s);
    Ok(())
}

// A language server is spoken with while it runs, and ends when its editor's side of the pipe does.
fn a_command_reads_only_the_stdin_it_is_given() -> Outcome {
    let s = sandbox()?;
    let (reads, mut writes) = std::io::pipe().unwrap();
    let answers = Arc::new(Mutex::new(Vec::<u8>::new()));
    let seen = answers.clone();
    // Each line is written only once the one before it was answered, so the command is spoken with while it runs.
    let talk = std::thread::spawn(move || {
        use std::io::Write;
        for (line, want) in [("one\n", "<one>\n"), ("two\n", "<one>\n<two>\n")] {
            writes.write_all(line.as_bytes()).unwrap();
            let start = Instant::now();
            while *seen.lock().unwrap() != want.as_bytes() {
                assert!(start.elapsed() < Duration::from_secs(20), "no answer to {line:?}: {:?}", String::from_utf8_lossy(&seen.lock().unwrap()));
                std::thread::sleep(Duration::from_millis(5));
            }
        }
    });
    let loop_ = cmd("while read -r l; do echo \"<$l>\"; done; exit 7");
    let spec = Spec { command: loop_.clone(), limits: test_limits(), stdin: Some(Arc::new(reads.into())), stdout: Some(answers as Sink), ..Spec::default() };
    let res = s.run(&Cancel::new(), &spec).unwrap();
    talk.join().unwrap();
    assert!(res.exit_code == 7 && !res.timed_out, "the command did not end with its stdin: {res:?}");

    let (res, out, _) = run(&s, Spec { command: loop_, limits: test_limits(), ..Spec::default() });
    assert!(res.exit_code == 7 && out.is_empty(), "a command given no stdin read {out:?}: {res:?}");
    nothing_left(&s);
    Ok(())
}

fn export_only_results_of_success_and_no_links() -> Outcome {
    let s = sandbox()?;
    let dir = Scratch::new("export");
    let toolchain = input(&dir, "toolchain", &[("tool", "toolchain file")]);
    let dest = dir.path().join("out");
    let (res, _, errs) = run(
        &s,
        Spec {
            toolchain: Some(toolchain.clone()),
            command: cmd("mkdir -p out && echo built > out/artifact && echo log > /scratch/build.log && ln -s artifact out/link"),
            results: vec!["workspace/out/artifact".into(), "workspace/out/link".into()],
            logs: vec!["build.log".into(), "missing.log".into()],
            export_dir: Some(dest.clone()),
            limits: test_limits(),
            ..Spec::default()
        },
    );
    assert_eq!(res.exit_code, 0, "exit {}: {errs}", res.exit_code);
    for (path, want) in [("results/workspace/out/artifact", "built\n"), ("results/workspace/out/link", "built\n"), ("logs/build.log", "log\n")] {
        assert_eq!(fs::read_to_string(dest.join(path)).unwrap(), want, "{path}");
        assert!(fs::symlink_metadata(dest.join(path)).unwrap().is_file(), "{path} is not a regular file");
    }

    // A result that resolves out of the scratch is refused.
    let (res, _, _) = run(
        &s,
        Spec { toolchain: Some(toolchain), command: cmd("ln -s /toolchain/tool escape"), results: vec!["workspace/escape".into()], export_dir: Some(dir.path().join("out2")), limits: test_limits(), ..Spec::default() },
    );
    assert_ne!(res.exit_code, 0, "a result linking out of the scratch was exported");

    // A failed command exports logs but no result.
    let dest = dir.path().join("out3");
    let (res, _, _) = run(
        &s,
        Spec {
            command: cmd("echo built > artifact; echo log > /scratch/build.log; exit 3"),
            results: vec!["workspace/artifact".into()],
            logs: vec!["build.log".into()],
            export_dir: Some(dest.clone()),
            limits: test_limits(),
            ..Spec::default()
        },
    );
    assert_eq!(res.exit_code, 3);
    assert!(!dest.join("results").exists(), "a failed command's result was exported");
    assert!(dest.join("logs/build.log").exists(), "a failed command's log was not exported");
    Ok(())
}

// A folder is exported whole: its files' bytes, also those it links to elsewhere in the scratch,
// and its links into the toolchain and the workspace, which the host has itself. A folder kept for a
// failure comes with one, the other does not; a link to anywhere else fails the export.
fn export_of_a_folder() -> Outcome {
    let s = sandbox()?;
    let dir = Scratch::new("tree");
    let (toolchain, project) = (input(&dir, "toolchain", &[("lib/std", "std")]), input(&dir, "project", &[("src/lib.rt", "own")]));
    let tree = |path: &str, always: bool| Tree { path: path.into(), always };
    let make = "mkdir -p /scratch/made/deep /scratch/t/sub /scratch/kept && printf a > /scratch/t/plain && printf b > /scratch/made/deep/file && ln -s /scratch/made /scratch/t/sub/folder && ln -s /scratch/made/deep/file /scratch/t/one && ln -s /toolchain/lib/std /scratch/t/std && ln -s /scratch/workspace/src/lib.rt /scratch/t/own && printf k > /scratch/kept/k";
    let spec = |script: String, out: &str| Spec {
        toolchain: Some(toolchain.clone()),
        input: Some(project.clone()),
        command: cmd(&script),
        trees: vec![tree("t", false), tree("kept", true)],
        export_dir: Some(dir.path().join(out)),
        limits: test_limits(),
        ..Spec::default()
    };
    let (res, _, stderr) = run(&s, spec(make.into(), "out"));
    assert_eq!(res.exit_code, 0, "{stderr}");
    let out = dir.path().join("out");
    for (file, want) in [("t/plain", "a"), ("t/one", "b"), ("t/sub/folder/deep/file", "b"), ("kept/k", "k")] {
        assert_eq!(fs::read_to_string(out.join("trees").join(file)).ok().as_deref(), Some(want), "trees/{file}");
    }
    assert!(!out.join("trees/t/std").exists() && !out.join("trees/t/own").exists(), "the toolchain's and the project's own files were exported");
    let links = read_links(&out, "t").unwrap();
    assert_eq!(links, BTreeMap::from([("own".to_string(), "/scratch/workspace/src/lib.rt".to_string()), ("std".to_string(), "/toolchain/lib/std".to_string())]));

    let (res, _, _) = run(&s, spec(format!("{make}; exit 3"), "failed"));
    assert_eq!(res.exit_code, 3);
    assert!(dir.path().join("failed/trees/kept/k").exists(), "the folder kept for a failure was not exported");
    assert!(!dir.path().join("failed/trees/t").exists(), "a failed command's folder was exported");

    // What is wrong is told by the entry's name and, of a link, by where it leads. A Mac's sandbox does not let a file of the host's be looked up.
    let host = if cfg!(target_os = "macos") { "trees/t/x, a link to /etc/passwd, cannot be resolved: Operation not permitted" } else { "trees/t/x resolves to /etc/passwd, outside /scratch" };
    let none = format!("trees/t/x, a link to {}/scratch/none, cannot be resolved: No such file or directory", s.root());
    for (name, bad, why) in [
        ("host", "ln -s /etc/passwd /scratch/t/x", host),
        ("dangling", "ln -s /scratch/none /scratch/t/x", &none),
        ("loop", "ln -s /scratch/t /scratch/t/x", "trees/t holds more than 16384 files"),
    ] {
        let (res, _, stderr) = run(&s, spec(format!("{make} && {bad}"), name));
        assert!(res.exit_code == 125 && stderr.contains(&format!("cannot export: {why}")), "{name}: exit {}, {stderr}", res.exit_code);
        assert!(!dir.path().join(name).exists(), "{name}: something was exported");
    }
    Ok(())
}

// More than the export may hold, its list of links among it, is refused as what cannot be taken, and a pipe is told and not waited for.
fn an_export_is_held_to_its_bytes_and_to_files() -> Outcome {
    let s = sandbox()?;
    let dir = Scratch::new("bytes");
    let spec = |script: &str, out: &str| Spec {
        command: cmd(&format!("mkdir /scratch/t && {script}")),
        trees: vec![Tree { path: "t".into(), always: false }],
        export_dir: Some(dir.path().join(out)),
        export_bytes: Some(1 << 20),
        limits: test_limits(),
        ..Spec::default()
    };
    let (res, _, stderr) = run(&s, spec("head -c 1048574 /dev/zero > /scratch/t/a", "fits"));
    assert!(res.exit_code == 0 && dir.path().join("fits/trees/t/a").exists(), "{stderr}");
    // A little more is seen as it is unpacked, and much more as it is read.
    for (out, bytes) in [("over", 1048578u64), ("far", 200 << 20)] {
        let script = format!("for n in 1 2; do head -c {} /dev/zero > /scratch/t/$n; done", bytes.div_ceil(2));
        let e = s.run(&Cancel::new(), &Spec { command: cmd(&script_under(&s, &format!("mkdir /scratch/t && {script}"))), ..spec("true", out) }).unwrap_err();
        assert!(e.code == rack_failure::Code::Integrity && !dir.path().join(out).exists(), "{out}: {e}");
    }
    let (res, _, stderr) = run(&s, spec("mkfifo /scratch/t/pipe", "pipe"));
    assert!(res.exit_code == 125 && stderr.contains("t/pipe is not a regular file"), "exit {}, {stderr}", res.exit_code);
    nothing_left(&s);
    Ok(())
}

/// A script that names the sandbox's paths as they are without its root, as this sandbox has them.
fn script_under(s: &Sandbox, script: &str) -> String {
    [SCRATCH_PATH, TOOLCHAIN_PATH, GIVEN_PATH].iter().fold(script.to_string(), |script, path| script.replace(path, &format!("{}{path}", s.root())))
}

// The folders with a suffix are exported wherever they lie, by a command that fails too; no link is
// followed to one, and a folder given to the sandbox cannot be written.
fn gathered_folders_come_out_of_a_failure_too() -> Outcome {
    let s = sandbox()?;
    let dir = Scratch::new("gather");
    let kept = input(&dir, "kept", &[("a.tar", "kept")]);
    let spec = |script: &str, out: &str| Spec {
        command: cmd(script),
        given: BTreeMap::from([("own".to_string(), kept.clone())]),
        gather: Some(Gather { under: "link".into(), suffixes: vec![".record".into(), "y/whole".into()], most: 100 }),
        export_dir: Some(dir.path().join(out)),
        limits: test_limits(),
        ..Spec::default()
    };
    let make = "mkdir -p /scratch/bin/x/a.record /scratch/bin/b.record /scratch/else/c.record && ln -s bin /scratch/link && printf a > /scratch/bin/x/a.record/a && printf b > /scratch/bin/b.record/b && printf c > /scratch/else/c.record/c && ln -s /scratch/else /scratch/bin/else && printf n > /scratch/bin/plain && mkdir -p /scratch/bin/y/whole/below /scratch/bin/z/whole && printf d > /scratch/bin/y/whole/below/d && printf w > /scratch/bin/z/whole/w";
    let (res, _, stderr) = run(&s, spec(&format!("{make}; echo forged > /given/own/a.tar; echo forged > /given/own/b.tar; rm -f /given/own/a.tar; exit 3"), "out"));
    assert_eq!(res.exit_code, 3, "{stderr}");
    let out = dir.path().join("out").join(GATHERED);
    let read = |file: &str| fs::read_to_string(out.join(file)).ok();
    assert_eq!((read("x/a.record/a"), read("b.record/b")), (Some("a".into()), Some("b".into())));
    assert_eq!(read("y/whole/below/d"), Some("d".into()), "a folder by the end of its path, with the folders in it");
    assert!(!out.join("else").exists() && !out.join("plain").exists() && !out.join("z").exists(), "more was exported than the folders with the suffixes");
    assert!(fs::read_to_string(kept.join("a.tar")).unwrap() == "kept" && !kept.join("b.tar").exists(), "a folder given to the sandbox was written");
    // With nothing to look in, nothing is there.
    let (res, _, stderr) = run(&s, spec("true", "none"));
    assert!(res.exit_code == 0 && !dir.path().join("none").join(GATHERED).exists(), "{stderr}");
    // More than the export may hold is refused: it would hold three files, and a folder in one of those gathered.
    let mut few = spec(make, "few");
    few.gather.as_mut().unwrap().most = 3;
    let (res, _, stderr) = run(&s, few);
    assert!(res.exit_code == 125 && stderr.contains("more than 3 files") && !dir.path().join("few").exists(), "exit {}, {stderr}", res.exit_code);
    // A link in such a folder is refused, and nothing is exported.
    let (res, _, stderr) = run(&s, spec(&format!("{make}; ln -s /given/own/a.tar /scratch/bin/b.record/l"), "linked"));
    assert!(res.exit_code == 125 && stderr.contains("is not a regular file") && !dir.path().join("linked").exists(), "exit {}, {stderr}", res.exit_code);
    Ok(())
}
