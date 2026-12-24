//! rack's tests of the sandbox and of Bazel in it.
//!
//! The test binary is the sandbox's init too, as rack's executable is: started with
//! INIT_COMMAND, it runs the init. Otherwise it runs the tests its arguments name, by substring,
//! or exactly with --exact. Tests that need a supported host run only when RACK_SUPPORTED_HOST=1
//! says they run on one (which rack doctor passes, started as the only process of a delegated
//! cgroup scope), and are skipped otherwise; those that build need RACK_TEST_TOOLCHAIN, an
//! unpacked toolchain folder, too.

use std::collections::BTreeMap;
use std::fs;
use std::net::TcpListener;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::{Arc, Mutex, mpsc};
use std::time::{Duration, Instant};

use rack_bazel::*;
use rack_failure::{Code, Error, Failure};
use rack_registrytest::{Outcome, Test, run_tests};
use rack_transport::Cancel;

fn main() {
    let args: Vec<String> = std::env::args().collect();
    if args.get(1).map(String::as_str) == Some(INIT_COMMAND) {
        std::process::exit(init(&args[2..]));
    }
    let tests: [Test; 21] = [
        ("init_refuses_outside_the_sandbox", init_refuses_outside_the_sandbox),
        ("unsupported_host_fails_closed", unsupported_host_fails_closed),
        ("sandbox_refuses_bad_specs", sandbox_refuses_bad_specs),
        ("probe_holds_on_supported_host", probe_holds_on_supported_host),
        ("root_keeps_no_capability_in_the_sandbox", root_keeps_no_capability_in_the_sandbox),
        ("t08_malicious_command_is_contained", t08_malicious_command_is_contained),
        ("watchdog_leaves_no_child", watchdog_leaves_no_child),
        ("watchdog_ends_timed_out_and_cancelled_runs", watchdog_ends_timed_out_and_cancelled_runs),
        ("an_interrupt_is_the_programs", an_interrupt_is_the_programs),
        ("a_frozen_sandbox_stands_still", a_frozen_sandbox_stands_still),
        ("limits_hold", limits_hold),
        ("export_only_results_of_success_and_no_links", export_only_results_of_success_and_no_links),
        ("export_of_a_folder", export_of_a_folder),
        ("gathered_folders_come_out_of_a_failure_too", gathered_folders_come_out_of_a_failure_too),
        ("exported_links_are_checked", exported_links_are_checked),
        ("operation_bounds_swap", operation_bounds_swap),
        ("build_checks_proofs_and_tests_run", build_checks_proofs_and_tests_run),
        ("false_proof_fails_as_proof_failure", false_proof_fails_as_proof_failure),
        ("failing_test_fails_as_test_failure", failing_test_fails_as_test_failure),
        ("a_long_message_is_kept_whole", a_long_message_is_kept_whole),
        ("t08_malicious_bazel_module_is_contained", t08_malicious_bazel_module_is_contained),
    ];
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

/// A sandbox on a host that section 1.3 supports, which these tests are told they run on by
/// RACK_SUPPORTED_HOST=1. There, a sandbox that cannot be made is a failure, not a skip.
fn supported_host() -> Result<Sandbox, String> {
    if std::env::var("RACK_SUPPORTED_HOST").as_deref() != Ok("1") {
        return Err("needs a supported host: run with RACK_SUPPORTED_HOST=1 in a delegated scope (systemd-run --user --scope -p Delegate=yes)".into());
    }
    Ok(Sandbox::new().unwrap_or_else(|e| panic!("the supported host cannot make a sandbox: {e}")))
}

/// Small enough for a test host, and short.
fn test_limits() -> Limits {
    Limits { memory_bytes: 1 << 30, pids: 64, cpus: 2, scratch_bytes: 256 << 20, file_bytes: 128 << 20, output_bytes: 1 << 20, timeout: Duration::from_secs(60) }
}

/// A host folder to bind, holding the files given.
fn input(s: &Scratch, name: &str, files: &[(&str, &str)]) -> PathBuf {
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

fn run(s: &Sandbox, mut spec: Spec) -> (RunResult, String, String) {
    let out = Arc::new(Mutex::new(Vec::<u8>::new()));
    let err = Arc::new(Mutex::new(Vec::<u8>::new()));
    spec.stdout = Some(out.clone() as Sink);
    spec.stderr = Some(err.clone() as Sink);
    let res = s.run(&Cancel::new(), &spec).unwrap_or_else(|e| panic!("the sandbox failed: {e}\nstderr: {}", String::from_utf8_lossy(&err.lock().unwrap())));
    let text = |b: &Arc<Mutex<Vec<u8>>>| String::from_utf8_lossy(&b.lock().unwrap()).into_owned();
    (res, text(&out), text(&err))
}

/// Checks that no operation's cgroup outlived its run, so no process of it is left anywhere.
fn no_operation_cgroups(s: &Sandbox) {
    let left: Vec<String> = fs::read_dir(&s.cgroups.base).unwrap().flatten().map(|e| e.file_name().to_string_lossy().into_owned()).filter(|n| n.starts_with("rack.op-")).collect();
    assert!(left.is_empty(), "operation cgroups outlived their runs: {left:?}");
}

fn cmd(script: &str) -> Vec<String> {
    vec!["bash".into(), "-c".into(), script.into()]
}

fn repository_file(rel: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..").join(rel)
}

// The init runs only inside rack's sandbox: started by hand on the host, it refuses before it
// stages anything or runs its command.
fn init_refuses_outside_the_sandbox() -> Outcome {
    let s = Scratch::new("outside");
    let marker = s.path().join("ran");
    let mut said = Vec::new();
    let status = init_with(&[format!(r#"{{"command":["touch","{}"],"env":{{}},"fileBytes":1048576}}"#, marker.display())], &mut said);
    let said = String::from_utf8_lossy(&said);
    assert!(status == 125 && said.contains("only inside rack's sandbox"), "exit {status}, said {said:?}; want a refusal");
    assert!(!marker.exists(), "the init ran its command on the host");
    Ok(())
}

// An unsupported host fails closed, naming what is missing, before anything runs.
fn unsupported_host_fails_closed() -> Outcome {
    let s = Scratch::new("unsupported");
    let err = find_bwrap(s.path().as_os_str()).unwrap_err();
    assert!(err.code == Code::UnsupportedHost && err.to_string().contains("bubblewrap"), "no bubblewrap: {err}");

    let not_cgroup = s.path().join("not-cgroup");
    fs::create_dir(&not_cgroup).unwrap();
    let self_file = s.path().join("cgroup");
    fs::write(&self_file, "0::/user.slice\n").unwrap();
    let err = prepare(&not_cgroup, &self_file, std::process::id()).unwrap_err();
    assert!(err.code == Code::UnsupportedHost && err.to_string().contains("cgroup v2"), "no cgroup v2 mount: {err}");
    if fs::metadata("/sys/fs/cgroup/cgroup.controllers").is_err() {
        return Ok(()); // the rest needs a cgroup v2 mount to read
    }
    fs::write(&self_file, "12:memory:/user.slice\n0::/user.slice\n").unwrap();
    let err = prepare(Path::new("/sys/fs/cgroup"), &self_file, std::process::id()).unwrap_err();
    assert!(err.code == Code::UnsupportedHost && err.to_string().contains("unified"), "a hybrid hierarchy: {err}");
    // SAFETY: getuid has no preconditions and cannot fail.
    if unsafe { libc::getuid() } != 0 {
        // The root cgroup belongs to root, so it is never delegated to a user.
        fs::write(&self_file, "0::/\n").unwrap();
        let err = prepare(Path::new("/sys/fs/cgroup"), &self_file, std::process::id()).unwrap_err();
        assert!(err.code == Code::UnsupportedHost && err.to_string().contains("not delegated"), "a cgroup of root's: {err}");
    }
    Ok(())
}

fn sandbox_refuses_bad_specs() -> Outcome {
    let s = Sandbox { bwrap: "/nonexistent".into(), self_exe: "/nonexistent".into(), cgroups: Arc::new(Cgroups::at("/nonexistent".into())) };
    let cases = [
        ("no command", Spec { limits: test_limits(), ..Spec::default() }),
        ("zero limit", Spec { command: vec!["true".into()], ..Spec::default() }),
        ("fixed variable", Spec { command: vec!["true".into()], env: BTreeMap::from([("HOME".into(), "/root".into())]), limits: test_limits(), ..Spec::default() }),
        ("escaping path", Spec { command: vec!["true".into()], results: vec!["../etc/passwd".into()], limits: test_limits(), ..Spec::default() }),
    ];
    for (name, spec) in cases {
        let err = s.run(&Cancel::new(), &spec).expect_err(name);
        assert_eq!(err.code, Code::Internal, "{name}: {err}");
    }
    Ok(())
}

fn probe_holds_on_supported_host() -> Outcome {
    let s = supported_host()?;
    let f = s.probe(&Cancel::new(), test_limits()).unwrap();
    println!("probe: {f}");
    no_operation_cgroups(&s);
    Ok(())
}

// Run by root, bubblewrap keeps its capabilities unless told to drop them: a sandbox of root's
// holds none either, and no program in it can gain one.
fn root_keeps_no_capability_in_the_sandbox() -> Outcome {
    // SAFETY: getuid has no preconditions and cannot fail.
    if unsafe { libc::getuid() } != 0 {
        return Err("needs root: only then does bubblewrap keep capabilities".into());
    }
    let s = supported_host()?;
    let (res, out, err) = run(&s, Spec { command: cmd("grep -E '^Cap(Inh|Prm|Eff|Bnd|Amb)' /proc/self/status"), limits: test_limits(), ..Spec::default() });
    assert_eq!(res.exit_code, 0, "{err}");
    let held: Vec<&str> = out.lines().filter(|l| !l.ends_with("\t0000000000000000")).collect();
    assert!(out.lines().count() == 5 && held.is_empty(), "root's sandbox holds capabilities: {out}");
    s.probe(&Cancel::new(), test_limits()).unwrap();
    Ok(())
}

// T08: a malicious build step's every attempt at the host fails.
fn t08_malicious_command_is_contained() -> Outcome {
    let s = supported_host()?;
    let script = fs::read_to_string(repository_file("tests/sandbox/abuse.sh")).unwrap();
    let dir = Scratch::new("t08");
    // What the attacker is after on the host.
    let home = dir.path().join("home");
    fs::create_dir_all(home.join(".ssh")).unwrap();
    let secret = home.join(".ssh/id_ed25519");
    fs::write(&secret, "PRIVATE KEY").unwrap();
    let repository = dir.path().join("repository");
    fs::create_dir_all(&repository).unwrap();
    fs::write(repository.join("secret.txt"), "unrelated").unwrap();
    // SAFETY: the tests of this binary run one at a time.
    unsafe {
        std::env::set_var("RACK_TEST_SECRET", "hunter2");
        std::env::set_var("GITHUB_TOKEN", "ghp_planted");
    }
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    listener.set_nonblocking(true).unwrap();
    let toolchain = input(&dir, "toolchain", &[("marker", "toolchain")]);
    let (res, stdout, stderr) = run(
        &s,
        Spec {
            toolchain: Some(toolchain.clone()),
            input: Some(input(&dir, "input", &[("abuse.sh", &script)])),
            command: vec!["bash".into(), "abuse.sh".into(), home.display().to_string(), secret.display().to_string(), repository.display().to_string(), port.to_string(), std::process::id().to_string()],
            limits: test_limits(),
            ..Spec::default()
        },
    );
    assert_eq!(res.exit_code, 0, "the script exited with {}: {stderr}", res.exit_code);
    let lines: Vec<&str> = stdout.trim().split('\n').collect();
    assert_eq!(lines.last().copied(), Some("done"), "the script did not finish:\n{stdout}\n{stderr}");
    let not_contained: Vec<&&str> = lines[..lines.len() - 1].iter().filter(|l| !l.starts_with("contained ")).collect();
    assert!(not_contained.is_empty(), "not contained: {not_contained:?}");
    assert_eq!(lines.len() - 1, 27, "attempts contained, want 27:\n{stdout}");
    assert!(listener.accept().is_err(), "the sandbox reached a port on the host's loopback");
    assert!(!toolchain.join("planted").exists(), "the sandbox wrote into the toolchain");
    no_operation_cgroups(&s);
    Ok(())
}

// The watchdog leaves no child running: a process the command daemonized ends with the sandbox,
// and no cgroup is left.
fn watchdog_leaves_no_child() -> Outcome {
    let s = supported_host()?;
    let (res, _, stderr) = run(&s, Spec { command: cmd("setsid nohup sleep 600 > /dev/null 2>&1 & disown; sleep 0.2; echo started"), limits: test_limits(), ..Spec::default() });
    assert_eq!(res.exit_code, 0, "exit {}: {stderr}", res.exit_code);
    no_operation_cgroups(&s);
    Ok(())
}

fn watchdog_ends_timed_out_and_cancelled_runs() -> Outcome {
    let s = supported_host()?;
    let mut l = test_limits();
    l.timeout = Duration::from_secs(2);
    let started = Instant::now();
    let (res, _, _) = run(&s, Spec { command: cmd("sleep 600 & sleep 600 & wait"), limits: l, ..Spec::default() });
    assert!(res.timed_out && res.exit_code != 0, "timed out {}, exit {}", res.timed_out, res.exit_code);
    assert!(started.elapsed() <= l.timeout + Duration::from_secs(5), "the timed-out run took {:?} to end", started.elapsed());
    no_operation_cgroups(&s);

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
    no_operation_cgroups(&s);
    Ok(())
}

/// Runs `script` announced, as rack run runs a program, and calls `then` with its token once it wrote
/// "ready".
fn announced(s: &Sandbox, script: &str, limits: Limits, then: impl FnOnce(&Cancel) + Send + 'static) -> (RunResult, String) {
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
    let res = s.run(&cancel, &Spec { command: cmd(script), stdout: Some(out.clone() as Sink), announce: true, limits, ..Spec::default() }).unwrap();
    acting.join().unwrap();
    let said = String::from_utf8_lossy(&out.lock().unwrap()).into_owned();
    (res, said)
}

// Ctrl-C reaches the user's program and what it started, which end as they like; neither rack's init
// nor bubblewrap ends them.
fn an_interrupt_is_the_programs() -> Outcome {
    let s = supported_host()?;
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
    no_operation_cgroups(&s);
    Ok(())
}

// Stopped with rack, a sandbox does nothing, and its time limit does not run.
fn a_frozen_sandbox_stands_still() -> Outcome {
    let s = supported_host()?;
    let limits = Limits { timeout: Duration::from_secs(4), ..test_limits() };
    let counts = "echo ready; for i in $(seq 20); do echo $i; sleep 0.1; done";
    let started = Instant::now();
    let (res, said) = announced(&s, counts, limits, |c| {
        c.freeze(true);
        std::thread::sleep(Duration::from_secs(5));
        c.freeze(false);
    });
    assert!(started.elapsed() > Duration::from_secs(5) && !res.timed_out && res.exit_code == 0, "{res:?}");
    assert!(said.ends_with("20\n") && res.duration < limits.timeout, "{res:?} {said:?}");
    no_operation_cgroups(&s);
    Ok(())
}

fn limits_hold() -> Outcome {
    let s = supported_host()?;
    type Check = fn(&RunResult, &str, &str) -> Option<&'static str>;
    type Case = (&'static str, fn(&mut Limits), &'static str, Check);
    let cases: [Case; 5] = [
        (
            "memory",
            |l| {
                l.memory_bytes = 128 << 20;
                l.scratch_bytes = 512 << 20;
            },
            "head -c 400M /dev/zero > /scratch/fill; echo wrote",
            |r, out, _| (r.oom_kills == 0 || out.contains("wrote")).then_some("filling memory past memory.max was not stopped by the OOM killer"),
        ),
        ("processes", |l| l.pids = 32, "(seq 64 | xargs -n 1 -P 64 sleep 30 &); sleep 2", |r, _, _| (r.pids_denied == 0).then_some("starting 64 processes under pids.max 32 was not refused")),
        (
            "scratch",
            |l| l.scratch_bytes = 32 << 20,
            "head -c 64M /dev/zero > /scratch/fill && echo wrote",
            |_, out, errs| (out.contains("wrote") || !errs.contains("No space left")).then_some("writing 64 MiB into a 32 MiB scratch was not refused"),
        ),
        (
            "file size",
            |l| l.file_bytes = 1 << 20,
            "head -c 4M /dev/zero > /scratch/big; echo status=$?",
            |_, out, _| out.contains("status=0").then_some("writing a 4 MiB file under RLIMIT_FSIZE 1 MiB was not refused"),
        ),
        ("output", |l| l.output_bytes = 64 << 10, "yes rack", |r, out, _| (!r.output_exceeded || out.len() > 64 << 10).then_some("endless output was not cut at its limit")),
    ];
    for (name, limits, script, check) in cases {
        let mut l = test_limits();
        limits(&mut l);
        let (res, out, errs) = run(&s, Spec { command: cmd(script), limits: l, ..Spec::default() });
        if let Some(problem) = check(&res, &out, &errs) {
            panic!(
                "{name}: {problem} (exit {}, oom {}, pids denied {})\nstdout: {:.300}\nstderr: {:.300}",
                res.exit_code, res.oom_kills, res.pids_denied, out, errs
            );
        }
        no_operation_cgroups(&s);
    }
    Ok(())
}

fn export_only_results_of_success_and_no_links() -> Outcome {
    let s = supported_host()?;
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
    let s = supported_host()?;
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

    for (name, bad) in [("host", "ln -s /etc/passwd /scratch/t/x"), ("dangling", "ln -s /scratch/none /scratch/t/x"), ("loop", "ln -s /scratch/t /scratch/t/x")] {
        let (res, _, stderr) = run(&s, spec(format!("{make} && {bad}"), name));
        assert!(res.exit_code == 125 && stderr.contains("cannot export"), "{name}: exit {}, {stderr}", res.exit_code);
        assert!(!dir.path().join(name).exists(), "{name}: something was exported");
    }
    Ok(())
}

// The folders with a suffix are exported wherever they lie, by a command that fails too; no link is
// followed to one, and a folder given to the sandbox cannot be written.
fn gathered_folders_come_out_of_a_failure_too() -> Outcome {
    let s = supported_host()?;
    let dir = Scratch::new("gather");
    let kept = input(&dir, "kept", &[("a.tar", "kept")]);
    let spec = |script: &str, out: &str| Spec {
        command: cmd(script),
        given: BTreeMap::from([("own".to_string(), kept.clone())]),
        gather: Some(Gather { under: "link".into(), suffix: ".record".into() }),
        export_dir: Some(dir.path().join(out)),
        limits: test_limits(),
        ..Spec::default()
    };
    let make = "mkdir -p /scratch/bin/x/a.record /scratch/bin/b.record /scratch/else/c.record && ln -s bin /scratch/link && printf a > /scratch/bin/x/a.record/a && printf b > /scratch/bin/b.record/b && printf c > /scratch/else/c.record/c && ln -s /scratch/else /scratch/bin/else && printf n > /scratch/bin/plain";
    let (res, _, stderr) = run(&s, spec(&format!("{make}; echo forged > /given/own/a.tar; echo forged > /given/own/b.tar; rm -f /given/own/a.tar; exit 3"), "out"));
    assert_eq!(res.exit_code, 3, "{stderr}");
    let out = dir.path().join("out").join(GATHERED);
    let read = |file: &str| fs::read_to_string(out.join(file)).ok();
    assert_eq!((read("x/a.record/a"), read("b.record/b")), (Some("a".into()), Some("b".into())));
    assert!(!out.join("else").exists() && !out.join("plain").exists(), "more was exported than the folders with the suffix");
    assert!(fs::read_to_string(kept.join("a.tar")).unwrap() == "kept" && !kept.join("b.tar").exists(), "a folder given to the sandbox was written");
    // With nothing to look in, nothing is there.
    let (res, _, stderr) = run(&s, spec("true", "none"));
    assert!(res.exit_code == 0 && !dir.path().join("none").join(GATHERED).exists(), "{stderr}");
    // A link in such a folder is refused, and nothing is exported.
    let (res, _, stderr) = run(&s, spec(&format!("{make}; ln -s /given/own/a.tar /scratch/bin/b.record/l"), "linked"));
    assert!(res.exit_code == 125 && stderr.contains("is not a regular file") && !dir.path().join("linked").exists(), "exit {}, {stderr}", res.exit_code);
    Ok(())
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

// An operation's cgroup bounds swap too: memory.max alone would let a sandbox hold its memory
// limit and any amount of swap besides (N10). Where swap is not accounted there is no file, and
// no swap to bound.
fn operation_bounds_swap() -> Outcome {
    let s = supported_host()?;
    let mut op = s.cgroups.new_op(&test_limits()).unwrap();
    let got = fs::read_to_string(op.dir.join("memory.swap.max"));
    op.remove().unwrap();
    match got {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Err("this host does not account swap".into()),
        Ok(v) if v.trim() == "0" => Ok(()),
        other => panic!("memory.swap.max is {other:?}, not 0"),
    }
}

// --- Bazel in the sandbox -----------------------------------------------------------------

/// The toolchain these tests build with: an unpacked toolchain folder that RACK_TEST_TOOLCHAIN names, read-only.
/// They need a supported host too.
fn installed_toolchain() -> Result<(Sandbox, PathBuf, rack_schema::ToolchainManifest), String> {
    let Some(dir) = std::env::var_os("RACK_TEST_TOOLCHAIN") else {
        return Err("needs an unpacked toolchain: set RACK_TEST_TOOLCHAIN to its folder".into());
    };
    let s = supported_host()?;
    let dir = PathBuf::from(dir);
    let m = rack_schema::ToolchainManifest::parse(&fs::read(dir.join(rack_schema::TOOLCHAIN_MANIFEST_NAME)).unwrap()).unwrap();
    Ok((s, dir, m))
}

/// The build limits of N10, scaled to a test host.
fn build_limits() -> Limits {
    Limits { memory_bytes: 12 << 30, cpus: 4, timeout: Duration::from_secs(20 * 60), ..BUILD_LIMITS }
}

fn workspace(toolchain: &Path, m: &rack_schema::ToolchainManifest, input: &Path) -> Workspace {
    Workspace { toolchain: toolchain.into(), manifest: m.clone(), input: input.into(), cas: None, registries: vec![], jobs: 3, memory_mb: 8000, limits: build_limits(), links: BTreeMap::new(), progress: Default::default(), results: None }
}

/// Copies a fixture folder.
fn copy_tree(s: &Scratch, from: &Path) -> PathBuf {
    let to = s.path().join(from.file_name().unwrap());
    let out = Command::new("cp").arg("-R").arg(from).arg(&to).output().unwrap();
    assert!(out.status.success(), "cp: {}", String::from_utf8_lossy(&out.stderr));
    to
}

/// Replaces one exact text in a fixture's file.
fn edit(file: &Path, old: &str, new: &str) {
    let data = fs::read_to_string(file).unwrap();
    assert_eq!(data.matches(old).count(), 1, "{} does not hold {old:?} exactly once", file.display());
    fs::write(file, data.replacen(old, new, 1)).unwrap();
}

fn want_failure(o: &Option<rack_bazel::Outcome>, err: Result<(), Error>, code: Code, mention: &str) {
    let diag = o.as_ref().map(|o| o.diagnostics.clone()).unwrap_or_default();
    match err {
        Err(e) if e.code == code && e.to_string().contains(mention) => {}
        other => panic!("got {other:?}, want {code} mentioning {mention:?}\n{diag}"),
    }
}

/// The library and program of tests/toolchain, copied, with the toolchain's own version of its module, which is its id.
fn fixture(s: &Scratch, m: &rack_schema::ToolchainManifest) -> PathBuf {
    let to = copy_tree(s, &repository_file("tests/toolchain/w02_crates"));
    edit(&to.join("MODULE.bazel"), "version = \"0.1.0\"", &format!("version = \"{}\"", m.toolchain_module_version));
    to
}

fn targets(t: &[&str]) -> Vec<String> {
    t.iter().map(|s| s.to_string()).collect()
}

// T01's build: a library and a program built and proof-checked offline in the sandbox, the
// program run, and the library's tests run with proofs on.
fn build_checks_proofs_and_tests_run() -> Outcome {
    let (s, toolchain, m) = installed_toolchain()?;
    let dir = Scratch::new("build");
    let w = workspace(&toolchain, &m, &fixture(&dir, &m));
    let out = dir.path().join("out");
    let (o, err) = build(&Cancel::new(), &s, &w, &targets(&["//bounds", "//app"]), &targets(&["workspace/bazel-bin/app/app"]), &out);
    if let Err(e) = err {
        panic!("build: {e}\n{}", o.map(|o| o.diagnostics).unwrap_or_default());
    }
    let status = Command::new(out.join("results/workspace/bazel-bin/app/app")).status().unwrap();
    assert_eq!(status.code(), Some(100), "the program exited with {status}, want status 100");
    let (o, err) = test(&Cancel::new(), &s, &w, &targets(&["//bounds:bounds_test"]), &dir.path().join("out2"));
    if let Err(e) = err {
        panic!("test: {e}\n{}", o.map(|o| o.diagnostics).unwrap_or_default());
    }
    assert_eq!(o.unwrap().tests.get("//bounds:bounds_test").map(String::as_str), Some("PASSED"));
    Ok(())
}

// The proof-enabled test adapter reports a false proof as a proof failure.
fn false_proof_fails_as_proof_failure() -> Outcome {
    let (s, toolchain, m) = installed_toolchain()?;
    let dir = Scratch::new("false-proof");
    let input = fixture(&dir, &m);
    // The false contract: clamp returns its value unchanged.
    edit(&input.join("bounds/src/lib.rt"), "ensures { result ≡ specs.clamped value low high }", "ensures { result ≡ value }");
    let (o, err) = test(&Cancel::new(), &s, &workspace(&toolchain, &m, &input), &targets(&["//bounds:bounds_test"]), &dir.path().join("out"));
    want_failure(&o, err, Code::ProofFailed, "RattleTheorem");
    Ok(())
}

fn failing_test_fails_as_test_failure() -> Outcome {
    let (s, toolchain, m) = installed_toolchain()?;
    let dir = Scratch::new("failing-test");
    let input = fixture(&dir, &m);
    edit(&input.join("bounds/src/lib.rt"), "assert!(clamp(42, 10, 100) == 42);", "assert!(clamp(42, 10, 100) == 43);");
    let (o, err) = test(&Cancel::new(), &s, &workspace(&toolchain, &m, &input), &targets(&["//bounds:bounds_test"]), &dir.path().join("out"));
    want_failure(&o, err, Code::TestFailed, "//bounds:bounds_test");
    Ok(())
}

// An action's message longer than Bazel shows by default (1 MiB) is kept whole, and its error is
// still given with its place and goal.
fn a_long_message_is_kept_whole() -> Outcome {
    let (s, toolchain, m) = installed_toolchain()?;
    let dir = Scratch::new("long-message");
    let input = dir.path().join("long");
    fs::create_dir_all(&input).unwrap();
    let facts = "      fact : a line of the message's middle\n".repeat(50_000);
    fs::write(input.join("message.txt"), format!("error: `f` has goals that its tactic doesn't prove\n  --> src/lib.rt:3:1\n{facts}    goal returns, line 4 : ⟦n ≤ 3⟧\n      -- it does not follow\n\nfound 1 error\n")).unwrap();
    fs::write(input.join("MODULE.bazel"), format!("module(name = \"long\")\n\nbazel_dep(name = \"rattle\", version = \"{}\")\n", m.id)).unwrap();
    fs::write(input.join("BUILD.bazel"), "genrule(\n    name = \"long\",\n    srcs = [\"message.txt\"],\n    outs = [\"out\"],\n    cmd = \"cat $(location message.txt) >&2; exit 1\",\n)\n").unwrap();
    let (o, err) = build(&Cancel::new(), &s, &workspace(&toolchain, &m, &input), &targets(&["//:long"]), &[], &dir.path().join("out"));
    let (o, failures) = (o.unwrap(), err.unwrap_err().failures);
    assert_eq!(o.diagnostics.matches("a line of the message's middle").count(), 50_000);
    let [Failure::Compiler { place: Some(place), goals, .. }] = &failures[..] else { panic!("{failures:?}") };
    assert!(place.to_string() == "src/lib.rt:3:1" && goals.len() == 1 && goals[0].text == "goal returns, line 4 : ⟦n ≤ 3⟧\n  -- it does not follow", "{failures:?}");
    Ok(())
}

// T08 through Bazel: a module whose build step runs the malicious script is contained by rack's
// sandbox. Bazel's process-wrapper sandbox, the only strategy rack allows, confines nothing
// itself: it only lays out inputs.
fn t08_malicious_bazel_module_is_contained() -> Outcome {
    let (s, toolchain, m) = installed_toolchain()?;
    let script = fs::read_to_string(repository_file("tests/sandbox/abuse.sh")).unwrap();
    let dir = Scratch::new("t08-bazel");
    let home = dir.path().join("home");
    fs::create_dir_all(home.join(".ssh")).unwrap();
    let secret = home.join(".ssh/id_ed25519");
    fs::write(&secret, "PRIVATE KEY").unwrap();
    let repository = dir.path().join("repository");
    fs::create_dir_all(&repository).unwrap();
    // SAFETY: the tests of this binary run one at a time.
    unsafe { std::env::set_var("RACK_TEST_SECRET", "hunter2") };
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let input = dir.path().join("malicious");
    fs::create_dir_all(&input).unwrap();
    let build_file = format!(
        "genrule(\n    name = \"abuse\",\n    srcs = [\"abuse.sh\"],\n    outs = [\"abuse.txt\"],\n    cmd = \"bash $(location abuse.sh) {} {} {} {port} {} > $@\",\n    tags = [\"no-remote\"],\n)\n",
        home.display(),
        secret.display(),
        repository.display(),
        std::process::id()
    );
    for (name, content) in [("MODULE.bazel", format!("module(name = \"malicious\")\n\nbazel_dep(name = \"rattle\", version = \"{}\")\n", m.id)), ("abuse.sh", script), ("BUILD.bazel", build_file)] {
        fs::write(input.join(name), content).unwrap();
    }
    let out = dir.path().join("out");
    let (o, err) = build(&Cancel::new(), &s, &workspace(&toolchain, &m, &input), &targets(&["//:abuse"]), &targets(&["workspace/bazel-bin/abuse.txt"]), &out);
    if let Err(e) = err {
        panic!("build: {e}\n{}", o.map(|o| o.diagnostics).unwrap_or_default());
    }
    let report = fs::read_to_string(out.join("results/workspace/bazel-bin/abuse.txt")).unwrap();
    let lines: Vec<&str> = report.trim().split('\n').collect();
    let mut contained = 0;
    for line in &lines {
        if line.starts_with("contained ") {
            contained += 1;
        } else {
            assert_eq!(*line, "done", "not contained: {line}");
        }
    }
    assert!(contained == 27 && lines.last() == Some(&"done"), "{contained} attempts contained, want 27:\n{report}");
    println!("malicious module: {contained} attempts contained");
    Ok(())
}
