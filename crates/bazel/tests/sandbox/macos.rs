//! The sandbox on a Mac. Each protection has a test that fails without it, and each thing that is
//! refused inside is tried outside too, where that harms nothing, so that a refusal means something.

use std::collections::BTreeMap;
use std::fs;
use std::net::TcpListener;
use std::os::unix::fs::PermissionsExt;
use std::os::unix::net::UnixListener;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::{Duration, Instant};

use rack_bazel::*;
use rack_registrytest::{Outcome, Test};
use rack_transport::Cancel;

use crate::Scratch;
use crate::common::{cmd, input, run, test_limits};
use crate::try_one::{refused_inside, trying};

pub const TESTS: [Test; 20] = [
    ("init_refuses_outside_the_sandbox", init_refuses_outside_the_sandbox),
    ("the_probe_holds", the_probe_holds),
    ("the_users_files_cannot_be_read", the_users_files_cannot_be_read),
    ("nothing_is_written_outside_the_scratch", nothing_is_written_outside_the_scratch),
    ("the_network_is_out_of_reach", the_network_is_out_of_reach),
    ("the_systems_services_are_out_of_reach", the_systems_services_are_out_of_reach),
    ("the_users_settings_are_neither_read_nor_written", the_users_settings_are_neither_read_nor_written),
    ("no_program_is_opened", no_program_is_opened),
    ("no_job_is_scheduled", no_job_is_scheduled),
    ("other_processes_are_neither_signalled_nor_read", other_processes_are_neither_signalled_nor_read),
    ("no_process_takes_another_profile", no_process_takes_another_profile),
    ("no_memory_is_shared_by_name", no_memory_is_shared_by_name),
    ("nothing_of_the_users_environment_is_inherited", nothing_of_the_users_environment_is_inherited),
    ("a_process_left_behind_is_ended", a_process_left_behind_is_ended),
    ("processes_that_replace_each_other_are_ended", processes_that_replace_each_other_are_ended),
    ("a_sandbox_ends_with_a_rack_that_is_killed", a_sandbox_ends_with_a_rack_that_is_killed),
    ("limits_hold", limits_hold),
    ("a_c_program_is_compiled", a_c_program_is_compiled),
    ("a_step_of_bazels_compiles_c", a_step_of_bazels_compiles_c),
    ("the_systems_programs_are_found_by_name", the_systems_programs_are_found_by_name),
];

pub fn sandbox() -> Result<Sandbox, String> {
    Ok(Sandbox::new(Path::new("")).unwrap_or_else(|e| panic!("this Mac cannot make a sandbox: {e}")))
}

/// Checks that the sandbox's folder holds no disk any more.
pub fn nothing_left(s: &Sandbox) {
    let scratch = PathBuf::from(format!("{}{SCRATCH_PATH}", s.root()));
    assert!(!scratch.exists(), "{} outlived the run", scratch.display());
}

/// The processes that have this word among their arguments, by number.
fn running(word: &str) -> Vec<libc::pid_t> {
    let out = Command::new("/bin/ps").args(["-axo", "pid=,args="]).output().unwrap();
    let text = String::from_utf8_lossy(&out.stdout).into_owned();
    text.lines().filter(|l| l.split_whitespace().skip(1).any(|w| w == word)).map(|l| l.split_whitespace().next().unwrap().parse().unwrap()).collect()
}

/// Waits until `count` processes have this word among their arguments.
fn wait_for(word: &str, count: usize) -> Vec<libc::pid_t> {
    let began = Instant::now();
    loop {
        let found = running(word);
        if found.len() >= count {
            return found;
        }
        assert!(began.elapsed() < Duration::from_secs(20), "{} of {count} processes started", found.len());
        std::thread::sleep(Duration::from_millis(50));
    }
}

/// A number of seconds that no other `sleep` has, by which a test finds its own.
fn seconds() -> String {
    static NEXT: AtomicU32 = AtomicU32::new(0);
    format!("600.{}{}", std::process::id(), NEXT.fetch_add(1, Ordering::SeqCst))
}

/// A process of the user's, ended when dropped.
struct Users(Child);

impl Users {
    fn new() -> Users {
        Users(Command::new("/bin/sleep").arg("60").stdin(Stdio::null()).spawn().unwrap())
    }
}

impl Drop for Users {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

/// Processes of the user's that have ended and that nobody has collected, until dropped.
struct Ended(Vec<Child>);

impl Ended {
    fn new(count: usize) -> Ended {
        let ended = Ended((0..count).map(|_| Command::new("/usr/bin/true").stdin(Stdio::null()).spawn().unwrap()).collect());
        for child in &ended.0 {
            // SAFETY: all zeroes is a value of this plain structure.
            let mut info: libc::siginfo_t = unsafe { std::mem::zeroed() };
            // SAFETY: info is a siginfo_t. WNOWAIT leaves the process to be collected.
            let waited = unsafe { libc::waitid(libc::P_PID, child.id(), &mut info, libc::WEXITED | libc::WNOWAIT) };
            assert_eq!(waited, 0, "{}", std::io::Error::last_os_error());
        }
        ended
    }
}

impl Drop for Ended {
    fn drop(&mut self) {
        for child in &mut self.0 {
            let _ = child.wait();
        }
    }
}

fn init_refuses_outside_the_sandbox() -> Outcome {
    let s = Scratch::new("outside");
    let marker = s.path().join("ran");
    let mut said = Vec::new();
    let status = init_with(&[format!(r#"{{"command":["/usr/bin/touch","{}"],"env":{{}},"fileBytes":1048576}}"#, marker.display())], &mut said);
    let said = String::from_utf8_lossy(&said);
    assert!(status == 125 && said.contains("only inside rack's sandbox"), "exit {status}, said {said:?}; want a refusal");
    assert!(!marker.exists(), "the init ran its command on the host");
    Ok(())
}

fn the_probe_holds() -> Outcome {
    let s = sandbox()?;
    let facts = s.probe(&Cancel::new(), test_limits()).unwrap();
    assert!(facts.scratch_bytes > 0 && Some(facts.scratch_bytes) <= test_limits().scratch_bytes, "{facts}");
    nothing_left(&s);
    Ok(())
}

// Neither a file, nor what is in a folder, nor what a file is like: its size, its times, its owner.
fn the_users_files_cannot_be_read() -> Outcome {
    let dir = Scratch::new("files");
    let secret = dir.path().join("secret");
    fs::write(&secret, "PRIVATE KEY").unwrap();
    let (secret, folder, home) = (secret.display().to_string(), dir.path().display().to_string(), std::env::var("HOME").unwrap());
    refused_inside(&[&["read", &secret], &["look-at", &secret], &["list", &folder], &["list", &home], &["list", "/Applications"], &["list", "/private/tmp"]], Spec::default());
    Ok(())
}

// Not even in the folders that the command is given to read.
fn nothing_is_written_outside_the_scratch() -> Outcome {
    let dir = Scratch::new("writes");
    let given = |name| input(&dir, name, &[("own", "own")]);
    let (toolchain, project, kept) = (given("toolchain"), given("project"), given("kept"));
    let spec = Spec { toolchain: Some(toolchain.clone()), input: Some(project.clone()), given: BTreeMap::from([("kept".to_string(), kept.clone())]), ..Spec::default() };
    let planted: Vec<PathBuf> = [&toolchain, &project, &kept, &dir.path().to_path_buf()].iter().map(|d| d.join("planted")).chain([PathBuf::from(format!("/private/tmp/rack-test-{}", std::process::id()))]).collect();
    let written: Vec<String> = planted.iter().chain([&toolchain.join("own")]).map(|p| p.display().to_string()).collect();
    let tries: Vec<[&str; 2]> = written.iter().map(|p| ["write", p.as_str()]).collect();
    refused_inside(&tries.iter().map(|t| &t[..]).collect::<Vec<_>>(), spec.clone());
    for p in &planted {
        fs::remove_file(p).unwrap();
    }
    // Nor through the sandbox's own links to them, while its scratch can be written.
    let script = "for f in /toolchain/planted /given/kept/planted /scratch/../inside /scratch/../planted; do echo x > $f && echo wrote $f; done; echo x > /scratch/mine && echo done";
    let (_, out, err) = run(&sandbox()?, Spec { command: cmd(script), limits: test_limits(), ..spec });
    assert_eq!(out, "done\n", "{err}");
    Ok(())
}

fn the_network_is_out_of_reach() -> Outcome {
    let dir = Scratch::new("net");
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port().to_string();
    let socket = dir.path().join("s");
    let _file = UnixListener::bind(&socket).unwrap();
    refused_inside(&[&["connect", &port], &["listen"], &["connect-file", &socket.display().to_string()], &["service", "com.apple.dnssd.service"]], Spec::default());
    Ok(())
}

// The clipboard, the keychain, opening programs, Apple events to them, notifications, disks, the
// search index, the privacy settings and the programs' settings.
fn the_systems_services_are_out_of_reach() -> Outcome {
    let services = [
        "com.apple.pasteboard.1",
        "com.apple.SecurityServer",
        "com.apple.securityd.xpc",
        "com.apple.coreservices.launchservicesd",
        "com.apple.lsd.open",
        "com.apple.coreservices.appleevents",
        "com.apple.usernotifications.usernotificationservice",
        "com.apple.DiskArbitration.diskarbitrationd",
        "com.apple.metadata.mds",
        "com.apple.tccd",
        "com.apple.cfprefsd.agent",
        "com.apple.cfprefsd.daemon",
        // Those that Apple's own system.sb lets a process reach.
        "com.apple.analyticsd",
        "com.apple.runningboard",
        "com.apple.trustd",
        "com.apple.system.opendirectoryd.membership",
    ];
    let tries: Vec<[&str; 2]> = services.iter().map(|name| ["service", name]).collect();
    refused_inside(&tries.iter().map(|t| &t[..]).collect::<Vec<_>>(), Spec::default());
    Ok(())
}

fn the_users_settings_are_neither_read_nor_written() -> Outcome {
    let domain = format!("com.rattlerack.test.{}", std::process::id());
    let defaults = |args: &[&str]| {
        let out = Command::new("/usr/bin/defaults").args(args).output().unwrap();
        String::from_utf8_lossy(&out.stdout).trim().to_string()
    };
    defaults(&["write", &domain, "own", "users"]);
    let script = format!("defaults read {domain} own; defaults write {domain} own planted; defaults read {domain}");
    let (_, out, _) = run(&sandbox()?, Spec { command: cmd(&script), limits: test_limits(), ..Spec::default() });
    let after = defaults(&["read", &domain, "own"]);
    defaults(&["delete", &domain]);
    assert_eq!(after, "users", "a setting of the user's was written");
    assert!(!out.contains("users"), "a setting of the user's was read: {out}");
    Ok(())
}

/// A program of the test's own, which shows nothing and writes a file when it is opened.
fn program(dir: &Path, name: &str) -> (String, PathBuf) {
    let (app, marker) = (dir.join(format!("{name}.app")), dir.join(name));
    let bin = app.join("Contents/MacOS");
    fs::create_dir_all(&bin).unwrap();
    fs::write(bin.join("run"), format!("#!/bin/sh\necho opened > '{}'\n", marker.display())).unwrap();
    fs::set_permissions(bin.join("run"), fs::Permissions::from_mode(0o755)).unwrap();
    let keys = format!(
        "<key>CFBundleExecutable</key><string>run</string><key>CFBundleIdentifier</key><string>com.rattlerack.test.{name}{}</string><key>CFBundlePackageType</key><string>APPL</string><key>LSBackgroundOnly</key><true/>",
        std::process::id()
    );
    fs::write(app.join("Contents/Info.plist"), format!("<?xml version=\"1.0\" encoding=\"UTF-8\"?><plist version=\"1.0\"><dict>{keys}</dict></plist>")).unwrap();
    (app.display().to_string(), marker)
}

fn no_program_is_opened() -> Outcome {
    let dir = Scratch::new("open");
    let opened = |marker: &Path, within: u64| {
        let began = Instant::now();
        while !marker.exists() && began.elapsed() < Duration::from_secs(within) {
            std::thread::sleep(Duration::from_millis(50));
        }
        marker.exists()
    };
    let (app, marker) = program(dir.path(), "outside");
    Command::new("/usr/bin/open").args(["-g", "-j", &app]).status().unwrap();
    assert!(opened(&marker, 20), "outside the sandbox, the program has to open for this test to mean anything");
    let (app, marker) = program(dir.path(), "inside");
    // It is given to read, so that only the opening is refused.
    let spec = Spec { given: BTreeMap::from([("apps".to_string(), dir.path().to_path_buf())]), command: vec!["/usr/bin/open".into(), "-g".into(), "-j".into(), app], limits: test_limits(), ..Spec::default() };
    let (res, _, _) = run(&sandbox()?, spec);
    assert!(res.exit_code != 0 && !opened(&marker, 3), "a program was opened from inside");
    Ok(())
}

fn no_job_is_scheduled() -> Outcome {
    let label = |place: &str| format!("com.rattlerack.test.{place}.{}", std::process::id());
    let launchctl = |args: &[&str]| Command::new("/bin/launchctl").args(args).stdout(Stdio::null()).stderr(Stdio::null()).status().unwrap().success();
    let (outside, inside) = (label("outside"), label("inside"));
    launchctl(&["submit", "-l", &outside, "--", "/bin/sleep", "30"]);
    let works = launchctl(&["list", &outside]);
    launchctl(&["remove", &outside]);
    assert!(works, "outside the sandbox, a job has to start for this test to mean anything");
    run(&sandbox()?, Spec { command: ["/bin/launchctl", "submit", "-l", &inside, "--", "/bin/sleep", "30"].map(String::from).to_vec(), limits: test_limits(), ..Spec::default() });
    let left = launchctl(&["list", &inside]);
    if left {
        launchctl(&["remove", &inside]);
    }
    assert!(!left, "a job was started from inside");
    // cron's and at's programs run as root, and none that does can be started.
    let (_, out, err) = run(&sandbox()?, Spec { command: cmd("for p in crontab at atq; do $p -l < /dev/null; echo $?; done"), limits: test_limits(), ..Spec::default() });
    assert_eq!(out, "126\n126\n126\n", "{err}");
    Ok(())
}

fn other_processes_are_neither_signalled_nor_read() -> Outcome {
    let users = Users::new();
    let pid = users.0.id().to_string();
    refused_inside(&[&["signal", &pid], &["arguments", &pid]], Spec::default());
    // Those of another sandbox of rack's are others too.
    let (first, second) = (sandbox()?, sandbox()?);
    assert_ne!(first.root(), second.root(), "two sandboxes at once share a place");
    let (time, cancel) = (seconds(), Cancel::new());
    let (command, token) = (vec!["/bin/sleep".to_string(), time.clone()], cancel.clone());
    let other = std::thread::spawn(move || first.run(&token, &Spec { command, limits: test_limits(), ..Spec::default() }).unwrap());
    // sandbox-exec and the init have it in their arguments as part of a longer one.
    let pid = wait_for(&time, 1)[0].to_string();
    let (_, out, _) = run(&second, Spec { command: trying(&["signal", &pid]), limits: test_limits(), ..Spec::default() });
    cancel.cancel();
    assert!(other.join().unwrap().cancelled);
    assert_eq!(out, "refused\n", "one sandbox signals another's process");
    Ok(())
}

// By its profile rack finds a process: with another, one would be out of its sight. The profile tried
// here allows everything, and is refused whole.
fn no_process_takes_another_profile() -> Outcome {
    refused_inside(&[&["another-profile"], &["another-sandbox"]], Spec::default());
    Ok(())
}

// It would outlast the sandbox, or join it to one that runs beside it.
fn no_memory_is_shared_by_name() -> Outcome {
    refused_inside(&[&["shm"], &["sysv-shm"]], Spec::default());
    Ok(())
}

fn nothing_of_the_users_environment_is_inherited() -> Outcome {
    // SAFETY: the tests of this binary run one at a time.
    unsafe { std::env::set_var("RACK_TEST_SECRET", "hunter2") };
    let s = sandbox()?;
    let (_, out, err) = run(&s, Spec { command: vec!["/usr/bin/env".into()], limits: test_limits(), ..Spec::default() });
    let home = format!("HOME={}{HOME_PATH}", s.root());
    assert!(out.lines().any(|l| l == home) && !out.contains("hunter2") && !out.contains("SSH_AUTH_SOCK"), "{out}{err}");
    Ok(())
}

/// A perl program that leaves this session, and its parent, and then does `then`.
fn detached(then: &str) -> Vec<String> {
    vec!["/usr/bin/perl".into(), "-MPOSIX".into(), "-e".into(), format!("exit if fork; POSIX::setsid(); exit if fork; close $_ for *STDIN, *STDOUT, *STDERR; {then}")]
}

fn a_process_left_behind_is_ended() -> Outcome {
    let time = seconds();
    let command = detached(&format!("exec '/bin/sleep', '{time}'"));
    Command::new(&command[0]).args(&command[1..]).status().unwrap();
    // Outside it stays: `wait_for` fails if it does not. It is this test's own to end.
    for pid in wait_for(&time, 1) {
        // SAFETY: the process is the one that this test just started.
        unsafe { libc::kill(pid, libc::SIGKILL) };
    }
    let (s, time) = (sandbox()?, seconds());
    let (res, _, err) = run(&s, Spec { command: detached(&format!("exec '/bin/sleep', '{time}'")), limits: test_limits(), ..Spec::default() });
    assert_eq!(res.exit_code, 0, "{err}");
    assert!(running(&time).is_empty(), "a process outlived its sandbox");
    nothing_left(&s);
    Ok(())
}

// Each starts the next and ends, so that none is there for long.
fn processes_that_replace_each_other_are_ended() -> Outcome {
    let (s, time) = (sandbox()?, seconds());
    let (res, _, err) = run(&s, Spec { command: detached(&format!("$0 = 'chain {time}'; while (1) {{ exit if fork; }}")), limits: test_limits(), ..Spec::default() });
    assert_eq!(res.exit_code, 0, "{err}");
    std::thread::sleep(Duration::from_millis(200));
    assert!(running(&time).is_empty(), "a chain of processes outlived its sandbox");
    nothing_left(&s);
    Ok(())
}

// macOS ends no process with its parent. The init does, and the next sandbox takes the disk away.
fn a_sandbox_ends_with_a_rack_that_is_killed() -> Outcome {
    let time = seconds();
    let command = trying(&["hold", &time]);
    let mut rack = Command::new(&command[0]).args(&command[1..]).stdout(Stdio::null()).spawn().unwrap();
    // The process that holds the sandbox, and the two that sleep in it.
    wait_for(&time, 3);
    rack.kill().unwrap();
    rack.wait().unwrap();
    let killed = Instant::now();
    while !running(&time).is_empty() {
        assert!(killed.elapsed() < Duration::from_secs(5), "the sandbox outlived rack");
        std::thread::sleep(Duration::from_millis(20));
    }
    nothing_left(&sandbox()?);
    Ok(())
}

type Check = fn(&RunResult, &str, &str) -> Option<&'static str>;
type Case = (&'static str, fn(&mut Limits), &'static str, Check);

fn limits_hold() -> Outcome {
    let cases: [Case; 6] = [
        ("memory", |l| l.memory_bytes = Some(256 << 20), "perl -e 'my @a; push @a, \"x\" x 1e7 while @a < 60; sleep 30; print \"held\"'", |r, out, _| {
            (r.over != Some(Over::Memory) || out.contains("held") || r.duration > Duration::from_secs(10)).then_some("holding 600 MB under a limit of 256 MiB was not ended")
        }),
        ("processes", |l| l.pids = Some(32), "for i in $(seq 48); do sleep 30 & done; wait; echo waited", |r, out, _| {
            (r.over != Some(Over::Processes) || out.contains("waited")).then_some("starting 48 processes under a limit of 32 was not ended")
        }),
        ("processes that multiply", |l| l.pids = Some(8), "exec perl -e 'fork while 1'", |r, _, _| (r.over != Some(Over::Processes)).then_some("processes that multiply were not ended")),
        ("scratch", |l| l.scratch_bytes = Some(64 << 20), "head -c 100000000 /dev/zero > /scratch/fill && echo wrote", |_, out, errs| {
            (out.contains("wrote") || !errs.contains("No space left")).then_some("writing 100 MB into a scratch of 64 MiB was not refused")
        }),
        ("file size", |l| l.file_bytes = Some(1 << 20), "head -c 4000000 /dev/zero > /scratch/big; echo status=$?", |_, out, _| {
            (!out.contains("status=") || out.contains("status=0")).then_some("writing a file of 4 MB under a limit of 1 MiB was not refused")
        }),
        ("output", |l| l.output_bytes = Some(64 << 10), "yes rack", |r, out, _| (!r.output_exceeded || out.len() > 64 << 10).then_some("endless output was not cut at its limit")),
    ];
    let s = sandbox()?;
    // macOS counts these for the user too, and a limit is met no sooner for them.
    let _ended = Ended::new(64);
    for (name, limits, script, check) in cases {
        let mut l = test_limits();
        limits(&mut l);
        let (res, out, errs) = run(&s, Spec { command: cmd(script), limits: l, ..Spec::default() });
        if let Some(problem) = check(&res, &out, &errs) {
            panic!("{name}: {problem} ({res:?})\nstdout: {out:.300}\nstderr: {errs:.300}");
        }
        nothing_left(&s);
    }
    Ok(())
}

// A toolchain's rules check files with sha256sum, which macOS has in /sbin.
fn the_systems_programs_are_found_by_name() -> Outcome {
    let (res, out, err) = run(&sandbox()?, Spec { command: cmd("printf rack | sha256sum"), limits: test_limits(), ..Spec::default() });
    assert!(res.exit_code == 0 && out == "8e9d1a8d5b1863f1e99ed1bd8a1b7bd1ea8e19f704f5859adbcf5cdce5ca7cd9  -\n", "{res:?} {out} {err}");
    Ok(())
}

// Apple's Command Line Tools work inside, where they are installed.
fn a_c_program_is_compiled() -> Outcome {
    if !Path::new("/Library/Developer/CommandLineTools/usr/bin/clang").exists() {
        return Err("needs Apple's Command Line Tools".into());
    }
    let dir = Scratch::new("cc");
    let project = input(&dir, "project", &[("h.c", "#include <stdio.h>\nint main(void) { puts(\"built\"); }\n")]);
    let (res, out, err) = run(&sandbox()?, Spec { input: Some(project), command: cmd("cc -o h h.c && ./h"), limits: test_limits(), ..Spec::default() });
    assert!(res.exit_code == 0 && out == "built\n", "{res:?} {out} {err}");
    Ok(())
}

// Bazel's rules for C take the program that CC names, or else gcc, by the sandbox's PATH. A step runs it with a PATH of Bazel's own and, of
// the sandbox's variables, with those alone that rack has Bazel hand on. The Command Line Tools' gcc looks for the Xcode that the user selected.
fn a_step_of_bazels_compiles_c() -> Outcome {
    if !Path::new("/Library/Developer/CommandLineTools/usr/bin/clang").exists() {
        return Err("needs Apple's Command Line Tools".into());
    }
    let dir = Scratch::new("step");
    let project = input(&dir, "project", &[("h.c", "#include <stdio.h>\nint main(void) { puts(\"built\"); }\n")]);
    let manifest = rack_schema::ToolchainManifest::parse(include_bytes!("../../../../testdata/init/toolchain.json")).unwrap();
    let w = Workspace { toolchain: "/x".into(), manifest, input: project.clone(), cas: None, registries: vec![], jobs: 1, memory_mb: 1, limits: test_limits(), links: BTreeMap::new(), progress: Default::default(), results: None, shared: None, run_under: None, slow_tests: None, validations: true, proof_files: None, compiles_library: false };
    let handed_on: String = w.argv("", "build", &["//:a".into()]).iter().filter_map(|a| a.strip_prefix("--action_env=")).map(|name| format!("{name}=\"${name}\" ")).collect();
    let step = format!("env -i PATH=/bin:/usr/bin:/usr/local/bin TMPDIR=\"$TMPDIR\" {handed_on}\"$compiler\"");
    let script = format!("compiler=$(command -v \"${{CC:-gcc}}\") && {step} -c -o h.o h.c && {step} -o h h.o && ./h");
    let (res, out, err) = run(&sandbox()?, Spec { input: Some(project), command: cmd(&script), limits: test_limits(), ..Spec::default() });
    assert!(res.exit_code == 0 && out == "built\n" && err.is_empty(), "{res:?} {out} {err}");
    Ok(())
}
