//! The sandbox on Linux, and Bazel in it. Tests that need a supported host run only when
//! RACK_SUPPORTED_HOST=1 says they run on one (which rack doctor passes, started as the only process
//! of a delegated cgroup scope), and are skipped otherwise; those that build need
//! RACK_TEST_TOOLCHAIN, an unpacked toolchain folder, too.

use std::collections::BTreeMap;
use std::fs;
use std::net::TcpListener;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Arc;
use std::time::Duration;

use rack_bazel::*;
use rack_failure::{Code, Error, Failure};
use rack_registrytest::{Outcome, Test};
use rack_transport::Cancel;

use crate::Scratch;
use crate::common::{cmd, input, run, test_limits};

pub const TESTS: [Test; 21] = [
    ("a_full_disk_is_told_by_its_room", a_full_disk_is_told_by_its_room),
    ("an_operation_without_limits_has_none", an_operation_without_limits_has_none),
    ("a_folder_lies_over_one_of_the_toolchains", a_folder_lies_over_one_of_the_toolchains),
    ("a_failed_command_leaves_the_sizes_of_its_folders", a_failed_command_leaves_the_sizes_of_its_folders),
    ("init_refuses_outside_the_sandbox", init_refuses_outside_the_sandbox),
    ("unsupported_host_fails_closed", unsupported_host_fails_closed),
    ("sandbox_refuses_bad_specs", sandbox_refuses_bad_specs),
    ("a_folder_closed_to_roots_sandbox_is_named", a_folder_closed_to_roots_sandbox_is_named),
    ("probe_holds_on_supported_host", probe_holds_on_supported_host),
    ("root_keeps_no_capability_in_the_sandbox", root_keeps_no_capability_in_the_sandbox),
    ("t08_malicious_command_is_contained", t08_malicious_command_is_contained),
    ("watchdog_leaves_no_child", watchdog_leaves_no_child),
    ("limits_hold", limits_hold),
    ("one_file_outlasts_the_command_and_nothing_beside_it", one_file_outlasts_the_command_and_nothing_beside_it),
    ("operation_bounds_swap", operation_bounds_swap),
    ("build_checks_proofs_and_tests_run", build_checks_proofs_and_tests_run),
    ("false_proof_fails_as_proof_failure", false_proof_fails_as_proof_failure),
    ("failing_test_fails_as_test_failure", failing_test_fails_as_test_failure),
    ("bazel_ends_no_test_before_rack_does", bazel_ends_no_test_before_rack_does),
    ("a_long_message_is_kept_whole", a_long_message_is_kept_whole),
    ("t08_malicious_bazel_module_is_contained", t08_malicious_bazel_module_is_contained),
];

/// A sandbox on a host that section 1.3 supports, which these tests are told they run on by
/// RACK_SUPPORTED_HOST=1. There, a sandbox that cannot be made is a failure, not a skip.
pub fn sandbox() -> Result<Sandbox, String> {
    if std::env::var("RACK_SUPPORTED_HOST").as_deref() != Ok("1") {
        return Err("needs a supported host: run with RACK_SUPPORTED_HOST=1 in a delegated scope (systemd-run --user --scope -p Delegate=yes)".into());
    }
    Ok(Sandbox::new(&scratches()).unwrap_or_else(|e| panic!("the supported host cannot make a sandbox: {e}")))
}

/// Where these tests' sandboxes have the scratches that have no bound.
pub fn scratches() -> PathBuf {
    std::env::temp_dir().join(format!("rack-bazel-scratches-{}", std::process::id()))
}

/// Checks that no operation's cgroup outlived its run, so no process of it is left anywhere, and that no scratch of one
/// lies on the disk.
pub fn nothing_left(s: &Sandbox) {
    let scratches: Vec<PathBuf> = fs::read_dir(&s.scratches).into_iter().flatten().flatten().map(|e| e.path()).collect();
    assert!(scratches.is_empty(), "scratches outlived their runs: {scratches:?}");
    let _ = fs::remove_dir(&s.scratches);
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
    let s = Sandbox { bwrap: "/nonexistent".into(), self_exe: "/nonexistent".into(), cgroups: Arc::new(Cgroups::at("/nonexistent".into())), scratches: scratches() };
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

// Root passes a folder that is closed, and its sandbox does not: the program, the toolchain or any other folder there is
// refused by a message that names the closed folder, before bubblewrap starts. The test is root in a user namespace.
fn a_folder_closed_to_roots_sandbox_is_named() -> Outcome {
    const INSIDE: &str = "RACK_TEST_AS_ROOT";
    if std::env::var_os(INSIDE).is_none() {
        let as_root = |program: &Path, args: &[&str]| Command::new("unshare").args(["--user", "--map-root-user"]).arg(program).args(args).env(INSIDE, "1").output();
        if !as_root(Path::new("true"), &[]).is_ok_and(|o| o.status.success()) {
            return Err("needs a user namespace of its own".into());
        }
        let out = as_root(&std::env::current_exe().unwrap(), &["--exact", "a_folder_closed_to_roots_sandbox_is_named"]).unwrap();
        assert!(out.status.success(), "{}{}", String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr));
        return Ok(());
    }
    let s = Scratch::new("closed");
    let (home, open) = (s.path().join("home"), s.path().join("open"));
    for dir in [home.join("bin"), home.join("toolchain"), open.join("toolchain")] {
        fs::create_dir_all(dir).unwrap();
    }
    for program in [home.join("bin/rack"), open.join("rack")] {
        fs::copy("/bin/true", program).unwrap();
    }
    std::os::unix::fs::symlink(home.join("toolchain"), open.join("link")).unwrap();
    let mode = |mode| fs::set_permissions(&home, std::os::unix::fs::PermissionsExt::from_mode(mode)).unwrap();
    mode(0);
    assert!(fs::read_dir(&home).is_ok(), "root itself does not pass the closed folder, so this shows nothing");

    let refused = |program: PathBuf, toolchain: PathBuf| {
        // Neither is there: whatever starts, or makes a cgroup, fails otherwise.
        let s = Sandbox { bwrap: "/nonexistent".into(), self_exe: program, cgroups: Arc::new(Cgroups::at("/nonexistent".into())), scratches: scratches() };
        s.run(&Cancel::new(), &Spec { command: vec!["true".into()], toolchain: Some(toolchain), limits: test_limits(), ..Spec::default() }).unwrap_err()
    };
    let cases = [
        ("the program", home.join("bin/rack"), open.join("toolchain"), home.join("bin/rack")),
        ("the toolchain", open.join("rack"), home.join("toolchain"), home.join("toolchain")),
        ("a link to the toolchain", open.join("rack"), open.join("link"), open.join("link")),
    ];
    for (what, program, toolchain, named) in cases {
        let err = refused(program, toolchain);
        let begins = format!("the sandbox cannot use {}, as {} is closed to it", named.display(), home.display());
        assert!(err.code == Code::UnsupportedHost && err.to_string().starts_with(&begins), "{what}: {err}");
    }
    let err = refused(open.join("rack"), open.join("toolchain"));
    assert!(!err.to_string().contains("closed"), "folders that are open: {err}");
    mode(0o700);
    Ok(())
}

fn probe_holds_on_supported_host() -> Outcome {
    let s = sandbox()?;
    // With a build's limits, as rack doctor asks it.
    let f = s.probe(&Cancel::new(), PROBE_LIMITS.within(16 << 30, None)).unwrap();
    println!("probe: {f}");
    // And with a scratch that is memory, which has to be as large as asked for.
    let f = s.probe(&Cancel::new(), Limits { timeout: PROBE_LIMITS.timeout, ..REGISTRY_LIMITS }).unwrap();
    assert_eq!(f.scratch_bytes, 16 << 30);
    nothing_left(&s);
    Ok(())
}

// A small disk of its own holds the scratch that has no bound. A command that fills it is told of the disk, one that fails with room left is
// not, and what they wrote is gone.
fn a_full_disk_is_told_by_its_room() -> Outcome {
    let s = sandbox()?;
    let disk = Scratch::new("small-disk");
    let mount = |args: &[&str]| Command::new(args[0]).args(&args[1..]).arg(disk.path()).output().is_ok_and(|o| o.status.success());
    if !mount(&["mount", "-t", "tmpfs", "-o", "size=64m,mode=700", "rack-small-disk"]) {
        return Err("needs to mount a small disk, which root may".into());
    }
    let s = Sandbox { scratches: disk.path().join("scratch"), ..s };
    let limits = Limits { scratch_bytes: None, ..test_limits() };
    let ran = |script: &str| run(&s, Spec { command: cmd(script), limits, watch_room: true, ..Spec::default() }).0;
    let (full, fails) = (ran("head -c 100000000 /dev/zero > /scratch/fill; exit 1"), ran("echo No space left on device >&2; exit 1"));
    let left = fs::read_dir(&s.scratches).unwrap().count();
    assert!(mount(&["umount"]));
    let e = full.scratch_filled("the command", &limits, "").unwrap_or_else(|| panic!("a full disk was not told: {full:?}"));
    assert!(e.message.starts_with(&format!("the command had no room left for its files: the disk that holds rack's folder for them, {}, is full", s.scratches.display())), "{e}");
    assert!(fails.scratch_filled("the command", &limits, "").is_none() && fails.scratch_held.is_none() && left == 0, "{fails:?} {left}");
    Ok(())
}

// Its cgroup holds the word for none, the CPUs' among them, which no command's failure would show.
fn an_operation_without_limits_has_none() -> Outcome {
    let s = sandbox()?;
    let mut op = s.cgroups.new_op(&Limits { memory_bytes: None, pids: None, cpus: None, ..test_limits() }).unwrap();
    let files = ["memory.max", "pids.max", "cpu.max", "memory.swap.max"].map(|file| fs::read_to_string(op.dir.join(file)));
    op.remove().unwrap();
    for (says, want) in files.into_iter().zip(["max", "max", "max 100000", "max"]) {
        // Where swap is not accounted there is no file of it.
        assert!(says.as_ref().map_or(want == "max", |says| says.trim() == want), "{says:?}, not {want}");
    }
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
    let cases: [Case; 7] = [
        (
            "memory",
            |l| {
                l.memory_bytes = Some(128 << 20);
                l.scratch_bytes = Some(512 << 20);
            },
            "head -c 400M /dev/zero > /scratch/fill; echo wrote",
            |r, out, _| (r.oom_kills == 0 || out.contains("wrote")).then_some("filling memory past memory.max was not stopped by the OOM killer"),
        ),
        (
            // On a machine of 3.5 GiB: the write is refused with most of the memory still free, and nothing is ended for it.
            "a write without end",
            |l| *l = Limits { timeout: l.timeout, ..REGISTRY_LIMITS.within(7 << 29, None) },
            "cat /dev/zero > /scratch/fill; echo status=$?; rm /scratch/fill",
            |r, out, errs| (r.oom_kills != 0 || !out.contains("status=1") || !errs.contains("No space left")).then_some("a write without end was not refused before the memory ran out"),
        ),
        (
            "the scratch's share",
            |l| l.memory_bytes = Some(256 << 20),
            "head -c 100M /dev/zero > /scratch/fill; sleep 0.3; rm /scratch/fill; sleep 0.3",
            |r, _, _| (!r.scratch_held.is_some_and(|held| (100 << 20..110 << 20).contains(&held))).then_some("a scratch that held 100 MiB was not seen to"),
        ),
        ("processes", |l| l.pids = Some(32), "(seq 64 | xargs -n 1 -P 64 sleep 30 &); sleep 2", |r, _, _| (r.pids_denied == 0).then_some("starting 64 processes under pids.max 32 was not refused")),
        (
            "scratch",
            |l| l.scratch_bytes = Some(32 << 20),
            "head -c 64M /dev/zero > /scratch/fill && echo wrote",
            |_, out, errs| (out.contains("wrote") || !errs.contains("No space left")).then_some("writing 64 MiB into a 32 MiB scratch was not refused"),
        ),
        (
            "file size",
            |l| l.file_bytes = Some(1 << 20),
            "head -c 4M /dev/zero > /scratch/big; echo status=$?",
            |_, out, _| out.contains("status=0").then_some("writing a 4 MiB file under RLIMIT_FSIZE 1 MiB was not refused"),
        ),
        ("output", |l| l.output_bytes = Some(64 << 10), "yes rack", |r, out, _| (!r.output_exceeded || out.len() > 64 << 10).then_some("endless output was not cut at its limit")),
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

// A command sees the folder given in place of the toolchain's own, and nothing of that, and can write in neither. One over a folder that the
// toolchain has not is refused.
fn a_folder_lies_over_one_of_the_toolchains() -> Outcome {
    let s = sandbox()?;
    let dir = Scratch::new("over");
    let toolchain = input(&dir, "toolchain", &[("rattle/build/checked/own/key", "the toolchain's"), ("rattle/build/tool", "a tool")]);
    let given = input(&dir, "given", &[("made/key", "this command's")]);
    let over = |at: &str| Spec { toolchain: Some(toolchain.clone()), over_toolchain: Some((at.into(), given.clone())), limits: test_limits(), ..Spec::default() };
    let script = "cd /toolchain/rattle/build; ls checked; cat checked/made/key tool; touch checked/x 2> /dev/null || echo read-only";
    let (res, out, err) = run(&s, Spec { command: cmd(script), ..over("rattle/build/checked") });
    assert_eq!((res.exit_code, out.as_str()), (0, "made\nthis command'sa toolread-only\n"), "{err}");
    let (res, out, _) = run(&s, Spec { command: cmd("echo ran"), ..over("rattle/build/none") });
    assert!(res.exit_code != 0 && out.is_empty(), "{res:?} {out}");
    assert!(!toolchain.join("rattle/build/none").exists());
    Ok(())
}

// The export of a command that failed says how much each folder holds; that of one that passed says nothing of it.
fn a_failed_command_leaves_the_sizes_of_its_folders() -> Outcome {
    let s = sandbox()?;
    let dir = Scratch::new("sizes");
    let ran = |script: &str, out: &str| {
        let export = dir.path().join(out);
        run(&s, Spec { command: cmd(script), sizes: Some("out".into()), export_dir: Some(export.clone()), limits: test_limits(), ..Spec::default() });
        fs::read(export.join(SIZES)).ok().map(|d| serde_json::from_slice::<BTreeMap<String, u64>>(&d).unwrap())
    };
    let folders = "mkdir -p /scratch/out/small/a /scratch/out/large; head -c 2M /dev/zero > /scratch/out/small/a/f; head -c 20M /dev/zero > /scratch/out/large/f";
    let sizes = ran(&format!("{folders}; exit 1"), "failed").expect("the sizes of what a failed command left");
    assert_eq!(sizes, BTreeMap::from([("small".to_string(), 2 << 20), ("large".to_string(), 20 << 20)]));
    assert_eq!(ran("exit 3", "empty"), Some(BTreeMap::new()));
    // More folders in each other than a process may have open.
    let deep = ran("d=/scratch/out/deep$(printf '/x%.0s' $(seq 1500)); mkdir -p $d && head -c 1M /dev/zero > $d/f; exit 1", "deep").expect("the sizes of folders in each other");
    assert!(deep["deep"] >= 1 << 20, "{deep:?}");
    assert_eq!(ran(folders, "passed"), None);
    Ok(())
}

// What a killed command wrote in the file it was given is there afterwards, up to the limit of a file; its folder is out
// of reach, and a link in the file's place is refused.
fn one_file_outlasts_the_command_and_nothing_beside_it() -> Outcome {
    let s = sandbox()?;
    let dir = Scratch::new("kept");
    let (file, link) = (dir.path().join("given"), dir.path().join("link"));
    fs::write(&file, "").unwrap();
    std::os::unix::fs::symlink(&file, &link).unwrap();
    let spec = |script: &str, limits: Limits, file: &Path| Spec { command: cmd(script), kept: Some(file.to_path_buf()), limits, ..Spec::default() };
    let short = Limits { timeout: Some(Duration::from_secs(1)), ..test_limits() };
    let (res, _, _) = run(&s, spec("echo written > /kept/trace; sleep 30", short, &file));
    assert!(res.timed_out, "{res:?}");
    assert_eq!(fs::read_to_string(&file).unwrap(), "written\n");
    let (_, out, errs) = run(&s, spec("echo x > /kept/other; rm /kept/trace; echo tried", test_limits(), &file));
    assert!(out.contains("tried") && errs.contains("Read-only file system"), "{out}{errs}");
    let small = Limits { file_bytes: Some(1 << 20), ..test_limits() };
    run(&s, spec("head -c 4M /dev/zero > /kept/trace", small, &file));
    assert_eq!(fs::metadata(&file).unwrap().len(), 1 << 20);
    assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 2);
    let err = s.run(&Cancel::new(), &spec("true", test_limits(), &link)).expect_err("a link");
    assert_eq!(err.code, Code::Internal, "{err}");
    nothing_left(&s);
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
    Limits { memory_bytes: Some(12 << 30), cpus: Some(4), timeout: Some(Duration::from_secs(20 * 60)), ..REGISTRY_LIMITS }
}

fn workspace(toolchain: &Path, m: &rack_schema::ToolchainManifest, input: &Path) -> Workspace {
    Workspace { toolchain: toolchain.into(), manifest: m.clone(), input: input.into(), cas: None, registries: vec![], jobs: 3, memory_mb: 8000, limits: build_limits(), links: BTreeMap::new(), progress: Default::default(), results: None, shared: None, run_under: None, slow_tests: None, validations: true, proof_files: None, compiles_library: false }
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

// Bazel tells a test's program by TEST_TIMEOUT after how many seconds it ends it: 300, where nobody says otherwise, for all of a crate's tests.
fn bazel_ends_no_test_before_rack_does() -> Outcome {
    let (s, toolchain, m) = installed_toolchain()?;
    let dir = Scratch::new("time-of-tests");
    let input = fixture(&dir, &m);
    // As rack writes the target, without a size.
    edit(&input.join("bounds/BUILD.bazel"), "    size = \"small\",\n", "");
    let script = input.join("told.sh");
    fs::write(&script, "#!/bin/bash\necho \"Bazel ends it after $TEST_TIMEOUT s\"\nexec \"$@\"\n").unwrap();
    fs::set_permissions(&script, std::os::unix::fs::PermissionsExt::from_mode(0o755)).unwrap();
    let w = Workspace { run_under: Some(format!("{}/told.sh", rack_bazel::WORKSPACE_PATH)), ..workspace(&toolchain, &m, &input) };
    let (o, err) = test(&Cancel::new(), &s, &w, &[], &targets(&["//bounds:bounds_test"]), &[], &dir.path().join("out"));
    let o = o.unwrap();
    if let Err(e) = err {
        panic!("test: {e}\n{}", o.diagnostics);
    }
    let log = fs::read_to_string(&o.test_logs["//bounds:bounds_test"]).unwrap();
    let after: u64 = log.split_once("Bazel ends it after ").and_then(|(_, rest)| rest.split_once(" s")).unwrap_or_else(|| panic!("{log}")).0.parse().unwrap();
    assert!(after > REGISTRY_LIMITS.timeout.unwrap().as_secs(), "Bazel ends a crate's tests after {after} s, and rack only after {:?}", REGISTRY_LIMITS.timeout);

    // rack's own limit ends them, and says that it did.
    fs::write(&script, "#!/bin/bash\nsleep 600\n").unwrap();
    let short = Workspace { limits: Limits { timeout: Some(Duration::from_secs(25)), ..w.limits }, ..w };
    let (o, err) = test(&Cancel::new(), &s, &short, &[], &targets(&["//bounds:bounds_test"]), &[], &dir.path().join("out2"));
    want_failure(&o, err, Code::Unfinished, "bazel test was ended: it ran past rack's limit of 25 seconds");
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
