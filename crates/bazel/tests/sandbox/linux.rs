//! The sandbox on Linux, and Bazel in it. Tests that need a supported host run only when
//! RACK_SUPPORTED_HOST=1 says they run on one (which rack doctor passes, started as the only process
//! of a delegated cgroup scope), and are skipped otherwise; those that build need
//! RACK_TEST_TOOLCHAIN, an unpacked toolchain folder, too.

use std::collections::BTreeMap;
use std::fs;
use std::net::TcpListener;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use rack_bazel::*;
use rack_failure::{Code, Error, Failure};
use rack_registrytest::{Outcome, Test};
use rack_transport::Cancel;

use crate::Scratch;
use crate::common::{cmd, input, run, test_limits};

pub const TESTS: [Test; 17] = [
    ("a_command_has_a_terminal_of_its_own", a_command_has_a_terminal_of_its_own),
    ("a_session_on_a_terminal_leaves_nothing", a_session_on_a_terminal_leaves_nothing),
    ("a_debugger_stops_a_program_and_runs_nothing_that_lies_there", a_debugger_stops_a_program_and_runs_nothing_that_lies_there),
    ("init_refuses_outside_the_sandbox", init_refuses_outside_the_sandbox),
    ("unsupported_host_fails_closed", unsupported_host_fails_closed),
    ("sandbox_refuses_bad_specs", sandbox_refuses_bad_specs),
    ("probe_holds_on_supported_host", probe_holds_on_supported_host),
    ("root_keeps_no_capability_in_the_sandbox", root_keeps_no_capability_in_the_sandbox),
    ("t08_malicious_command_is_contained", t08_malicious_command_is_contained),
    ("watchdog_leaves_no_child", watchdog_leaves_no_child),
    ("limits_hold", limits_hold),
    ("operation_bounds_swap", operation_bounds_swap),
    ("build_checks_proofs_and_tests_run", build_checks_proofs_and_tests_run),
    ("false_proof_fails_as_proof_failure", false_proof_fails_as_proof_failure),
    ("failing_test_fails_as_test_failure", failing_test_fails_as_test_failure),
    ("a_long_message_is_kept_whole", a_long_message_is_kept_whole),
    ("t08_malicious_bazel_module_is_contained", t08_malicious_bazel_module_is_contained),
];

/// A sandbox on a host that section 1.3 supports, which these tests are told they run on by
/// RACK_SUPPORTED_HOST=1. There, a sandbox that cannot be made is a failure, not a skip.
pub fn sandbox() -> Result<Sandbox, String> {
    if std::env::var("RACK_SUPPORTED_HOST").as_deref() != Ok("1") {
        return Err("needs a supported host: run with RACK_SUPPORTED_HOST=1 in a delegated scope (systemd-run --user --scope -p Delegate=yes)".into());
    }
    Ok(Sandbox::new().unwrap_or_else(|e| panic!("the supported host cannot make a sandbox: {e}")))
}

/// Checks that no operation's cgroup outlived its run, so no process of it is left anywhere.
pub fn nothing_left(s: &Sandbox) {
    let left: Vec<String> = fs::read_dir(&s.cgroups.base).unwrap().flatten().map(|e| e.file_name().to_string_lossy().into_owned()).filter(|n| n.starts_with("rack.op-")).collect();
    assert!(left.is_empty(), "operation cgroups outlived their runs: {left:?}");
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
    let s = sandbox()?;
    let f = s.probe(&Cancel::new(), test_limits()).unwrap();
    println!("probe: {f}");
    nothing_left(&s);
    Ok(())
}

// Run by root, bubblewrap keeps its capabilities unless told to drop them: a sandbox of root's
// holds none either, and no program in it can gain one.
fn root_keeps_no_capability_in_the_sandbox() -> Outcome {
    // SAFETY: getuid has no preconditions and cannot fail.
    if unsafe { libc::getuid() } != 0 {
        return Err("needs root: only then does bubblewrap keep capabilities".into());
    }
    let s = sandbox()?;
    let (res, out, err) = run(&s, Spec { command: cmd("grep -E '^Cap(Inh|Prm|Eff|Bnd|Amb)' /proc/self/status"), limits: test_limits(), ..Spec::default() });
    assert_eq!(res.exit_code, 0, "{err}");
    let held: Vec<&str> = out.lines().filter(|l| !l.ends_with("\t0000000000000000")).collect();
    assert!(out.lines().count() == 5 && held.is_empty(), "root's sandbox holds capabilities: {out}");
    s.probe(&Cancel::new(), test_limits()).unwrap();
    Ok(())
}

// T08: a malicious build step's every attempt at the host fails.
fn t08_malicious_command_is_contained() -> Outcome {
    let s = sandbox()?;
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
    nothing_left(&s);
    Ok(())
}

// The watchdog leaves no child running: a process the command daemonized ends with the sandbox,
// and no cgroup is left.
fn watchdog_leaves_no_child() -> Outcome {
    let s = sandbox()?;
    let (res, _, stderr) = run(&s, Spec { command: cmd("setsid nohup sleep 600 > /dev/null 2>&1 & disown; sleep 0.2; echo started"), limits: test_limits(), ..Spec::default() });
    assert_eq!(res.exit_code, 0, "exit {}: {stderr}", res.exit_code);
    nothing_left(&s);
    Ok(())
}

fn limits_hold() -> Outcome {
    let s = sandbox()?;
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
        nothing_left(&s);
    }
    Ok(())
}

// An operation's cgroup bounds swap too: memory.max alone would let a sandbox hold its memory
// limit and any amount of swap besides (N10). Where swap is not accounted there is no file, and
// no swap to bound.
fn operation_bounds_swap() -> Outcome {
    let s = sandbox()?;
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
    let s = sandbox()?;
    let dir = PathBuf::from(dir);
    let m = rack_schema::ToolchainManifest::parse(&fs::read(dir.join(rack_schema::TOOLCHAIN_MANIFEST_NAME)).unwrap()).unwrap();
    Ok((s, dir, m))
}

/// The build limits of N10, scaled to a test host.
fn build_limits() -> Limits {
    Limits { memory_bytes: 12 << 30, cpus: 4, timeout: Duration::from_secs(20 * 60), ..BUILD_LIMITS }
}

fn workspace(toolchain: &Path, m: &rack_schema::ToolchainManifest, input: &Path) -> Workspace {
    Workspace { toolchain: toolchain.into(), manifest: m.clone(), input: input.into(), cas: None, registries: vec![], jobs: 3, memory_mb: 8000, limits: build_limits(), links: BTreeMap::new(), progress: Default::default(), results: None, run_under: None }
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
    let (o, err) = test(&Cancel::new(), &s, &w, &[], &targets(&["//bounds:bounds_test"]), &[], &dir.path().join("out2"));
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
    let (o, err) = test(&Cancel::new(), &s, &workspace(&toolchain, &m, &input), &[], &targets(&["//bounds:bounds_test"]), &[], &dir.path().join("out"));
    want_failure(&o, err, Code::ProofFailed, "RattleTheorem");
    Ok(())
}

fn failing_test_fails_as_test_failure() -> Outcome {
    let (s, toolchain, m) = installed_toolchain()?;
    let dir = Scratch::new("failing-test");
    let input = fixture(&dir, &m);
    edit(&input.join("bounds/src/lib.rt"), "assert!(clamp(42, 10, 100) == 42);", "assert!(clamp(42, 10, 100) == 43);");
    let (o, err) = test(&Cancel::new(), &s, &workspace(&toolchain, &m, &input), &[], &targets(&["//bounds:bounds_test"]), &[], &dir.path().join("out"));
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
    assert!(place.to_string() == "src/lib.rt:3:1" && goals.len() == 1 && goals[0].text == "not proved when `f` returns at line 4: n ≤ 3\n  goal returns\n  -- it does not follow", "{failures:?}");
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

/// Runs a script on a terminal inside, as rack debug runs a debugger, while `then` types at it. `shown` waits until the terminal shows a text.
fn on_a_terminal(s: &Sandbox, script: &str, then: impl FnOnce(&mut Keyboard, &dyn Fn(&str), &Cancel) + Send + 'static) -> (RunResult, String) {
    let (r, w) = std::io::pipe().unwrap();
    let (out, cancel) = (Arc::new(Mutex::new(Vec::<u8>::new())), Cancel::new());
    let (seen, token) = (out.clone(), cancel.clone());
    let typing = std::thread::spawn(move || {
        let shown = |text: &str| {
            let deadline = Instant::now() + Duration::from_secs(60);
            while !String::from_utf8_lossy(&seen.lock().unwrap()).contains(text) {
                assert!(Instant::now() < deadline, "the terminal never showed {text:?}: {}", String::from_utf8_lossy(&seen.lock().unwrap()));
                std::thread::sleep(Duration::from_millis(5));
            }
        };
        then(&mut Keyboard::new(w), &shown, &token);
    });
    let limits = Limits { memory_bytes: 1 << 30, pids: 64, scratch_bytes: 256 << 20, cpus: 2, ..DEBUG_LIMITS };
    let command = on_terminal("xterm", Size { rows: 30, columns: 100 }, cmd(script)).unwrap();
    let spec = Spec { command, stdin: Some(Arc::new(r.into())), stdout: Some(out.clone() as Sink), stderr: Some(out.clone() as Sink), limits, announce: Some(Arc::new(|| {})), ..Spec::default() };
    let res = s.run(&cancel, &spec).unwrap();
    if let Err(why) = typing.join() {
        std::panic::resume_unwind(why);
    }
    let said = String::from_utf8_lossy(&out.lock().unwrap()).into_owned();
    (res, said)
}

// What a person's terminal does for a program, one inside does: it has a size, which changes, edits a line, and makes Ctrl-C a signal of
// what runs in its foreground, and not of the rest.
fn a_command_has_a_terminal_of_its_own() -> Outcome {
    let s = sandbox()?;
    let script = r#"
        test -t 0 && test -t 1 && test -t 2 && echo "on $(tty), $(stty size), $TERM"
        read -r line; echo "read <$line>"
        read -r line; echo "now $(stty size)"
        echo sleeping; sleep 600; echo "sleep ended with $?"
        exit 7
    "#;
    let (res, said) = on_a_terminal(&s, script, |keyboard, shown, _| {
        shown("on /dev/pts/");
        keyboard.keys(b"onx\x7fe\n").unwrap();
        shown("read <one>");
        keyboard.size(Size { rows: 50, columns: 132 }).unwrap();
        keyboard.keys(b"\n").unwrap();
        shown("now 50 132");
        shown("sleeping");
        // The shell has said so before sleep has the terminal.
        std::thread::sleep(Duration::from_millis(300));
        keyboard.keys(b"\x03").unwrap();
        std::thread::sleep(Duration::from_secs(1));
    });
    assert!(said.contains(", 30 100, xterm"), "{said}");
    assert!(res.exit_code == 7 || res.exit_code == 130, "Ctrl-C ends what is in the foreground: {res:?} {said}");
    assert!(!said.contains("sleep ended with 0"), "{said}");
    assert!(res.started && res.ended().is_none(), "{res:?}");
    nothing_left(&s);
    Ok(())
}

/// What the test binary is started with to hold a session until it is killed.
pub const SESSION: &str = "__session";
/// What is left running in each session: a program that a person's quitting, and a closed terminal's signal, do not end.
const STAYS: &str = "(trap '' HUP INT TERM; setsid sleep 600 & sleep 600) & trap '' HUP; echo ready; ";

/// Holds a session in a sandbox, whose cgroup it names, until it is killed.
pub fn hold_a_session() -> ! {
    let s = Sandbox::new().unwrap();
    println!("{}", s.cgroups.base.display());
    let _ = on_a_terminal(&s, &format!("{STAYS} sleep 600"), |_, shown, _| {
        shown("ready");
        println!("ready");
        std::thread::sleep(Duration::from_secs(600));
    });
    std::process::exit(1);
}

// However a session ends, no process of it is left: the person quits; the terminal closes, which rack cancels the session for; or rack
// itself is killed.
fn a_session_on_a_terminal_leaves_nothing() -> Outcome {
    let s = sandbox()?;
    let (res, _) = on_a_terminal(&s, &format!("{STAYS} read -r line; exit 3"), |keyboard, shown, _| {
        shown("ready");
        keyboard.keys(b"quit\n").unwrap();
        std::thread::sleep(Duration::from_secs(1));
    });
    assert_eq!(res.exit_code, 3, "{res:?}");
    nothing_left(&s);

    let (res, _) = on_a_terminal(&s, &format!("{STAYS} sleep 600"), |_, shown, cancel| {
        shown("ready");
        cancel.cancel();
    });
    assert!(res.cancelled, "{res:?}");
    nothing_left(&s);

    use std::io::{BufRead, BufReader};
    let mut rack = Command::new("systemd-run")
        .args(["--user", "--scope", "--quiet", "-p", "Delegate=yes", "--"])
        .arg(std::env::current_exe().unwrap())
        .arg(SESSION)
        .stdout(std::process::Stdio::piped())
        .spawn()
        .unwrap();
    let mut said = BufReader::new(rack.stdout.take().unwrap()).lines();
    let base = PathBuf::from(said.next().unwrap().unwrap());
    assert_eq!(said.next().unwrap().unwrap(), "ready");
    let processes = || -> usize {
        let of = |dir: PathBuf| fs::read_to_string(dir.join("cgroup.procs")).unwrap_or_default().lines().count();
        fs::read_dir(&base).map_or(0, |all| all.flatten().filter(|e| e.path().is_dir()).map(|e| of(e.path())).sum())
    };
    assert!(processes() > 4, "a session's processes are not where this test looks for them: {}", processes());
    rack.kill().unwrap();
    rack.wait().unwrap();
    let deadline = Instant::now() + Duration::from_secs(5);
    while processes() > 0 {
        assert!(Instant::now() < deadline, "{} processes outlived the rack that was killed", processes());
        std::thread::sleep(Duration::from_millis(20));
    }
    Ok(())
}

// gdb and lldb stop a program in the sandbox, with its system call filter and without a capability. Start-up files that lie in the
// folder and in the home, and a script beside the program, are not run.
fn a_debugger_stops_a_program_and_runs_nothing_that_lies_there() -> Outcome {
    let s = sandbox()?;
    let debuggers = [
        ("gdb", "gdb -q -nx -iex 'set auto-load off' -iex 'set debuginfod enabled off' /scratch/tmp/app", "break sleep\n", "Breakpoint 1, "),
        ("lldb", "lldb --no-lldbinit -O 'settings set target.load-script-from-symbol-file false' /scratch/tmp/app", "breakpoint set -n clock_nanosleep\n", "breakpoint 1.1"),
    ];
    let mut seen = 0;
    for (name, command, stop, stopped) in debuggers {
        if look_path(name, PROGRAMS_PATH.as_ref()).is_none() {
            continue;
        }
        seen += 1;
        let hostile = "for f in .gdbinit .lldbinit \"$HOME/.gdbinit\" \"$HOME/.lldbinit\" /scratch/tmp/app-gdb.gdb; do echo 'shell echo INTRUDED' > \"$f\"; done; echo 'print(\"INTRUDED\")' > /scratch/tmp/app-gdb.py";
        let script = format!("cp /usr/bin/sleep /scratch/tmp/app; {hostile}; exec {command}");
        let prompt = if name == "gdb" { "(gdb) " } else { "(lldb) " };
        let (res, said) = on_a_terminal(&s, &script, move |keyboard, shown, _| {
            shown(prompt);
            let typed = |keyboard: &mut Keyboard, line: &str| {
                std::thread::sleep(Duration::from_millis(300));
                keyboard.keys(line.as_bytes()).unwrap();
            };
            if name == "gdb" {
                typed(keyboard, "set confirm off\n");
                typed(keyboard, "set breakpoint pending on\n");
                typed(keyboard, &stop.replace("sleep", "clock_nanosleep"));
                typed(keyboard, "run 600\n");
            } else {
                typed(keyboard, stop);
                typed(keyboard, "process launch -- 600\n");
            }
            shown(stopped);
            typed(keyboard, if name == "gdb" { "kill\n" } else { "process kill\n" });
            typed(keyboard, "quit\n");
            std::thread::sleep(Duration::from_secs(1));
        });
        assert_eq!(res.exit_code, 0, "{name}: {res:?}\n{said}");
        assert!(!said.contains("INTRUDED\r"), "{name} ran what lay there:\n{said}");
        nothing_left(&s);
    }
    if seen == 0 { Err("needs gdb or lldb".into()) } else { Ok(()) }
}
