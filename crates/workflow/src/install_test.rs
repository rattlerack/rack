//! A package of several programs, installed from its folder with what its build script leaves for that: Bazel is played, and gives `built` for a
//! program of Rattle; the build script and what it leaves are real.

use std::collections::BTreeMap;
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::Command;

use rack_failure::{Code, Result};

use crate::script_test::Scripted;
use crate::workflow_test::want_code;
use crate::*;

/// Leaves the command, a shell script that shows the files beside it, one of them in a folder and with a name of any kind.
const LEAVES: &str = r#"to=$RACK_INSTALL_DIR
printf '#!/bin/sh\nhere=$(dirname "$(readlink -f "$0")")\ncat "$here/helper" "$here/share/two words.txt"\n' > "$to/app"
chmod +x "$to/app"
mkdir "$to/share"; cp data.txt "$to/share/two words.txt"
echo cargo::rerun-if-changed=data.txt"#;

/// The package app, whose programs are main and helper of src/bin, and whose command is what its build script leaves by its own name.
fn several() -> Scripted {
    let s = Scripted::new("true");
    fs::remove_file(s.dir.join("src/main.rt")).unwrap();
    for folder in ["specs", "proofs"] {
        let _ = fs::remove_dir_all(s.dir.join(folder));
    }
    for name in ["helper", "inner"] {
        s.write(&format!("src/bin/{name}.rt"), "fn main() {}\n#[test] fn t() {}\n");
    }
    s.script(LEAVES);
    s
}

fn install(s: &Scripted) -> Result<InstallResult> {
    s.on(|e, dir| install_project(e, dir, ".", None, InstallOptions::default())).0
}

fn set_version(s: &Scripted, version: &str) {
    let mut m = rack_project::read_manifest(&s.dir).unwrap();
    m.version = version.into();
    s.write("rack.toml", &m.text());
    s.lock();
}

/// Every file of the installed programs, by its path from their folder, and whether it can be started.
fn there(s: &Scripted) -> BTreeMap<String, bool> {
    fn walk(top: &Path, dir: &Path, out: &mut BTreeMap<String, bool>) {
        for e in fs::read_dir(dir).into_iter().flatten().map(|e| e.unwrap()) {
            if e.file_type().unwrap().is_dir() { walk(top, &e.path(), out) } else { let _ = out.insert(e.path().strip_prefix(top).unwrap().to_str().unwrap().into(), e.metadata().unwrap().permissions().mode() & 0o100 != 0); }
        }
    }
    let top = s.f.manager.dirs.programs();
    let mut out = BTreeMap::new();
    walk(&top, &top, &mut out);
    out
}

fn says(command: &Path) -> String {
    String::from_utf8(Command::new(command).output().unwrap().stdout).unwrap()
}

fn state(s: &Scripted) -> State {
    s.on(|e, _| programs_list(e, None)).0.unwrap().remove(0).state
}

#[test]
fn what_the_script_leaves_is_installed_beside_the_programs() {
    let s = several();
    let r = install(&s).unwrap();
    assert_eq!((r.foreign.join(" "), r.other_commands.len(), r.installed), ("app".into(), 0, true));
    // Its command starts by a link, and finds the others beside where it really lies.
    assert_eq!(says(&r.command), "builtone\n");
    let files = |version: &str| -> BTreeMap<String, bool> { [("app", true), ("helper", true), ("inner", true), ("share/two words.txt", false)].into_iter().map(|(file, x)| (format!("app/{version}/{file}"), x)).chain([(format!("app/{version}.json"), false)]).collect() };
    assert_eq!((there(&s), state(&s)), (files("0.1.0"), State::Whole));
    fs::write(s.f.manager.dirs.programs().join("app/0.1.0/share/two words.txt"), "forged").unwrap();
    assert_eq!(state(&s), State::Damaged);

    // An update: the script runs again since what it reads has changed, and leaves nothing of its earlier run.
    s.write("data.txt", "two\n");
    s.script(&LEAVES.replace("two words", "words"));
    set_version(&s, "0.2.0");
    let r = install(&s).unwrap();
    let now: BTreeMap<String, bool> = files("0.2.0").into_iter().map(|(file, x)| (file.replace("two words", "words"), x)).collect();
    assert_eq!((r.replaced.as_deref(), there(&s)), (Some("0.1.0"), now));

    s.on(|e, _| uninstall(e, "app")).0.unwrap();
    assert_eq!((there(&s), fs::symlink_metadata(&r.command).is_err()), (BTreeMap::new(), true));
}

// Without a file of the package's name each program is a command, as with Cargo; and one alone may be installed.
#[test]
fn each_program_is_a_command_where_none_has_the_name_of_the_package() {
    let s = several();
    s.script("echo data > \"$RACK_INSTALL_DIR/data\"");
    let r = install(&s).unwrap();
    assert_eq!((r.command.file_name().unwrap().to_str().unwrap(), r.other_commands.clone()), ("helper", vec!["inner".to_string()]));
    let bin = r.command.parent().unwrap().to_path_buf();
    assert_eq!(fs::read_to_string(bin.join("inner")).unwrap(), "built");
    let listed = s.on(|e, _| programs_list(e, None)).0.unwrap().remove(0);
    assert_eq!((listed.name.as_str(), listed.command, listed.other_commands, listed.state), ("app", r.command, vec!["inner".to_string()], State::Whole));

    let one = s.on(|e, dir| install_project(e, dir, ".", Some("inner"), InstallOptions::default())).0.unwrap();
    assert_eq!((one.command, one.other_commands.len(), fs::symlink_metadata(bin.join("helper")).is_err()), (bin.join("inner"), 0, true));
    want_code("no such program", s.on(|e, dir| install_project(e, dir, ".", Some("outer"), InstallOptions::default())).0, Code::InvalidArgument, "app has no program outer: there are helper, inner");
    s.on(|e, _| uninstall(e, "app")).0.unwrap();
    assert!(fs::symlink_metadata(bin.join("inner")).is_err());
}

// A hyphen is in the name by which a program is asked for, linked and installed, and an underscore in that of its crate, as with Cargo.
#[test]
fn a_program_with_a_hyphen_is_installed_by_its_name() {
    let s = several();
    s.write("src/bin/inner.rt", "unsafe extern \"C\" { fn f(); }\nfn main() {}\n#[test] fn t() {}\n");
    s.write("src/bin/flint-worker/main.rt", "unsafe extern \"C\" { fn f(); }\nfn main() {}\n#[test] fn t() {}\n");
    s.script("echo cargo::rustc-link-lib=z; echo cargo::rustc-link-arg-bin=flint-worker=-s");
    let r = install(&s).unwrap();
    assert_eq!((r.command.file_name().unwrap().to_str(), r.other_commands), (Some("flint-worker"), vec!["helper".to_string(), "inner".into()]));
    assert_eq!(there(&s).into_keys().collect::<Vec<_>>(), ["app/0.1.0.json", "app/0.1.0/flint-worker", "app/0.1.0/helper", "app/0.1.0/inner"]);
    let said = |name: &str| s.read(&format!(".rack/members/{name}/.rack/ran/said")).unwrap();
    assert_eq!((said("flint_worker").contains("rustc-link-arg-bins=-s"), said("inner").contains("-s")), (true, false));
    let one = |name: &str| s.on(|e, dir| install_project(e, dir, ".", Some(name), InstallOptions::default())).0;
    assert_eq!(one("flint-worker").unwrap().command.file_name().unwrap(), "flint-worker");
    want_code("the name of its crate", one("flint_worker"), Code::InvalidArgument, "app has no program flint_worker: there are flint-worker, helper, inner");
}

// What cannot be installed as it is leaves what was installed.
#[test]
fn what_the_script_leaves_wrongly_installs_nothing() {
    let s = several();
    install(&s).unwrap();
    let before = there(&s);
    let outside = s.f.temp("outside");
    fs::write(&outside, "x").unwrap();
    let link = format!("ln -s '{}' \"$RACK_INSTALL_DIR/host\"", outside.display());
    for (script, says) in [
        ("echo x > \"$RACK_INSTALL_DIR/helper\"", "it left helper in RACK_INSTALL_DIR, where the program helper of the package goes"),
        ("mkdir \"$RACK_INSTALL_DIR/inner\"; echo x > \"$RACK_INSTALL_DIR/inner/x\"", "it left inner/x in RACK_INSTALL_DIR, where the program inner"),
        // A Mac's disk takes these for the program's file.
        ("echo x > \"$RACK_INSTALL_DIR/Helper\"", "Helper and helper would be installed together, and differ only in upper and lower case"),
        ("mkdir \"$RACK_INSTALL_DIR/INNER\"; echo x > \"$RACK_INSTALL_DIR/INNER/x\"", "INNER and inner would be installed together"),
        (link.as_str(), "left a link in RACK_INSTALL_DIR that leads out of it"),
        ("mkfifo \"$RACK_INSTALL_DIR/pipe\"", "left something in RACK_INSTALL_DIR that is no file"),
    ] {
        s.script(script);
        want_code(says, install(&s), Code::BuildFailed, says);
        assert_eq!(there(&s), before, "{says}");
    }
}

// The script is run again where what it left to install is not there as it was, or can be started no more; a build reads none of it.
#[test]
fn what_is_left_to_install_is_part_of_whether_a_script_holds() {
    let s = several();
    install(&s).unwrap();
    let again = |s: &Scripted| s.on(|e, dir| build(e, dir, &Pick::Here, false));
    let (r, runs) = again(&s);
    assert!(runs == 0 && r.unwrap().built.iter().all(|b| b.unchanged_since.is_some()));
    let left = s.f.at(&s.dir, "scripts/app/install/app");
    fs::set_permissions(&left, fs::Permissions::from_mode(0o644)).unwrap();
    let (r, runs) = again(&s);
    assert!(runs == 1 && r.unwrap().built.iter().all(|b| b.unchanged_since.is_some()), "no program is made of it");
}

/// Makes the fixture's computer one with an Ubuntu's AppArmor, which writes down what it is told; or gives it no such setting.
fn with_apparmor(s: &Scripted, restricts: bool) -> PathBuf {
    let root = s.f.manager.host.root.clone();
    for dir in root.ancestors().take(2) {
        fs::set_permissions(dir, fs::Permissions::from_mode(0o755)).unwrap();
    }
    for dir in ["etc/apparmor.d", "usr/sbin", "usr/local/bin"] {
        rack_project::make_shared_dir(&root.join(dir)).unwrap();
    }
    let parser = root.join("usr/sbin/apparmor_parser");
    fs::write(&parser, format!("#!/bin/sh\necho \"$1 ${{2##*/}}\" >> {}\n", root.join("told").display())).unwrap();
    fs::set_permissions(&parser, fs::Permissions::from_mode(0o755)).unwrap();
    let setting = root.join("proc/sys/kernel/apparmor_restrict_unprivileged_userns");
    fs::create_dir_all(setting.parent().unwrap()).unwrap();
    if restricts { fs::write(setting, "1\n").unwrap() } else { let _ = fs::remove_file(setting); }
    root
}

/// What the person's rack writes, and what root makes of it.
fn install_for_everybody(s: &Scripted, namespaces: bool) -> Result<(InstallResult, LeaveGiven)> {
    let built = s.on(|e, dir| install_project(e, dir, ".", None, InstallOptions { hand_over: true, ..Default::default() })).0?;
    put_for_everybody(s, built, namespaces)
}

fn put_for_everybody(s: &Scripted, built: InstallResult, namespaces: bool) -> Result<(InstallResult, LeaveGiven)> {
    let (from, mut to) = std::io::pipe().unwrap();
    std::thread::scope(|threads| {
        // The reading end goes when this ends, by a panic too: what writes more than a pipe holds would else wait for a reader for ever.
        let mut from = from;
        let written = threads.spawn(move || hand_over(&mut to, &built));
        let taken = s.on(|e, _| Ok(take_over(e, &mut from))).0?.unwrap();
        written.join().unwrap().unwrap();
        s.on(|e, _| install_for_all(e, taken, namespaces)).0
    })
}

// Built for everybody, a program lies where root alone can write. Whoever installs it may let it make user namespaces: on a system that keeps
// those from programs by their place it gets a profile before its command leads to it, and both go together.
#[test]
fn a_program_is_installed_for_the_whole_computer() {
    let s = several();
    let root = with_apparmor(&s, true);
    let (r, leave) = install_for_everybody(&s, true).unwrap();
    assert_eq!((r.command.clone(), r.installed, r.replaced.clone(), r.foreign.join(" ")), (root.join("usr/local/bin/app"), true, None, "app".into()));
    assert_eq!(says(&r.command), "builtone\n");
    let LeaveGiven::By(profile) = leave else { panic!("{leave:?}") };
    assert!(fs::read_to_string(&profile.file).unwrap() == profile.text && profile.text.contains("/opt/rattlerack/programs/app/*/app flags"), "{profile:?}");
    // Nothing of it is in the user's own place, and the list has it.
    assert!(there(&s).is_empty());
    let listed = s.on(|e, _| programs_list(e, None)).0.unwrap();
    assert_eq!(listed.iter().map(|p| (p.name.as_str(), p.system, p.state, p.namespaces)).collect::<Vec<_>>(), [("app", true, State::Whole, true)]);
    let e = s.on(|e, _| uninstall(e, "app")).0.unwrap_err();
    assert!(e.hinted().unwrap().contains("sudo rack uninstall --system app"), "{e}");

    set_version(&s, "0.2.0");
    let (r, _) = install_for_everybody(&s, true).unwrap();
    assert_eq!(r.replaced.as_deref(), Some("0.1.0"));
    assert!(!root.join("opt/rattlerack/programs/app/0.1.0").exists() && profile.file.exists());
    // Leave is given each time: an install that says nothing of it takes it back, which is told.
    assert_eq!(install_for_everybody(&s, false).unwrap().1, LeaveGiven::No { lost: true });
    assert!(!profile.file.exists() && !s.on(|e, _| programs_list(e, None)).0.unwrap()[0].namespaces);
    assert_eq!(install_for_everybody(&s, false).unwrap().1, LeaveGiven::No { lost: false });
    install_for_everybody(&s, true).unwrap();
    s.on(|e, _| uninstall_for_all(e, "app")).0.unwrap();
    assert!(!root.join("opt/rattlerack/programs/app").exists() && fs::symlink_metadata(&r.command).is_err() && !profile.file.exists());
    assert_eq!(fs::read_to_string(root.join("told")).unwrap(), "--replace rack-app\n--replace rack-app\n--remove rack-app\n--replace rack-app\n--remove rack-app\n");
}

// The whole computer gets each program of a package without a file of its own name, by the name that it is started by, and a version that is a pre-release.
#[test]
fn a_program_with_a_hyphen_is_installed_for_the_whole_computer() {
    let s = several();
    let root = with_apparmor(&s, true);
    fs::rename(s.dir.join("src/bin/inner.rt"), s.dir.join("src/bin/page-worker.rt")).unwrap();
    s.script("true");
    set_version(&s, "0.1.0-preview.23");
    let (r, leave) = install_for_everybody(&s, true).unwrap();
    assert_eq!((r.command, r.other_commands), (root.join("usr/local/bin/helper"), vec!["page-worker".to_string()]));
    let LeaveGiven::By(profile) = leave else { panic!("{leave:?}") };
    assert!(profile.text.contains("/opt/rattlerack/programs/app/*/{helper,page-worker} flags"), "{}", profile.text);
    assert_eq!(fs::read_to_string(root.join("usr/local/bin/page-worker")).unwrap(), "built");
    let listed = s.on(|e, _| programs_list(e, None)).0.unwrap().remove(0);
    assert_eq!((listed.version.as_deref(), listed.other_commands, listed.state), (Some("0.1.0-preview.23"), vec!["page-worker".to_string()], State::Whole));
    s.on(|e, _| uninstall_for_all(e, "app")).0.unwrap();
    assert!(!root.join("opt/rattlerack/programs/app").exists() && fs::symlink_metadata(root.join("usr/local/bin/page-worker")).is_err());
}

// On a Linux that keeps user namespaces from nobody by their place, none is written though it is asked for.
#[test]
fn no_profile_is_written_where_none_is_needed() {
    let s = several();
    let root = with_apparmor(&s, false);
    assert_eq!(install_for_everybody(&s, true).unwrap().1, LeaveGiven::NotNeeded);
    assert!(!root.join("told").exists() && fs::read_dir(root.join("etc/apparmor.d")).unwrap().next().is_none());
}

// What root is given is held to what an installed program may be, whoever wrote it: nothing is put anywhere else than in its folder.
#[test]
fn what_is_handed_over_is_held_to_its_folder() {
    let s = several();
    let built = s.on(|e, dir| install_project(e, dir, ".", None, InstallOptions { hand_over: true, ..Default::default() })).0.unwrap();
    let mut good = vec![];
    hand_over(&mut good, &built).unwrap();
    let root = with_apparmor(&s, false);
    let taken = |data: &[u8]| s.on(|e, _| Ok(take_over(e, &mut &data[..]))).0.unwrap();
    let own = root.join("opt/rattlerack/programs/app");
    let there = |r: InstallResult| -> Vec<(String, bool, Vec<u8>)> { r.parcel.unwrap().files.files().into_iter().map(|(path, (f, _))| (path, f.executable, fs::read(&f.from).unwrap())).collect() };
    let r = taken(&good).unwrap();
    assert!(own.exists());
    assert_eq!(there(r), there(built));
    assert!(!own.exists(), "what is not installed goes");
    let with = |old: &str, new: &str| {
        let size = u64::from_le_bytes(good[..8].try_into().unwrap()) as usize;
        let head = String::from_utf8(good[8..8 + size].to_vec()).unwrap();
        assert!(head.contains(old), "{old}: {head}");
        let head = head.replacen(old, new, 1);
        [&(head.len() as u64).to_le_bytes()[..], head.as_bytes(), &good[8 + size..]].concat()
    };
    for (what, data) in [
        ("a path that leads out", with("\"path\":\"share/two words.txt\"", "\"path\":\"../../../etc/cron.d/x\"")),
        ("a whole path", with("\"path\":\"share/two words.txt\"", "\"path\":\"/etc/passwd\"")),
        ("a name that leads out", with("\"name\":\"app\"", "\"name\":\"../app\"")),
        ("a standard command", with("\"name\":\"app\"", "\"name\":\"sudo\"")),
        ("another record", with("\"version\":\"0.1.0\"", "\"version\":\"0.1.1\"")),
        ("no command", with("\"path\":\"app\"", "\"path\":\"apq\"")),
        ("another rack", with("\"rack\":\"", "\"rack\":\"9")),
        ("cut off", good[..good.len() - 1].to_vec()),
        ("a size that nothing has", with("\"size\":4,", "\"size\":9000000000000000000,")),
        ("a list of that size", [&9_000_000_000_000_000_000u64.to_le_bytes()[..], &good[8..]].concat()),
        ("something more", [&good[..], b"x"].concat()),
        ("nothing", vec![]),
        ("no program", vec![0xff; 64]),
    ] {
        let Err(NotTakenOver::Sent(e)) = taken(&data) else { panic!("{what}") };
        assert_eq!(e.code, Code::Integrity, "{what}: {e}");
        assert!(!own.exists(), "{what}: something stays");
    }
    // Why nothing was built is told as it was.
    let mut data = vec![];
    hand_over_failure(&mut data, &rack_failure::Error::new(Code::ProofFailed, "a proof fails").hint("mend it")).unwrap();
    let Err(NotTakenOver::Sent(e)) = taken(&data) else { panic!("it was built") };
    assert_eq!((e.code, e.to_string().as_str(), e.hinted()), (Code::ProofFailed, "a proof fails", Some("mend it")));
}

// The files of a package may be more than there is memory: two of them here, and one alone. The limit is that of a process of this test's own. A Linux
// test: macOS holds no process to such a limit, and what is tried is the same code there.
#[cfg(target_os = "linux")]
#[test]
fn a_package_larger_than_the_memory_is_installed() {
    const INSIDE: &str = "RACK_TEST_IN_LITTLE_MEMORY";
    if std::env::var_os(INSIDE).is_none() {
        let out = Command::new(std::env::current_exe().unwrap()).args(["--exact", "install_test::a_package_larger_than_the_memory_is_installed", "--nocapture"]).env(INSIDE, "1").env("MALLOC_ARENA_MAX", "1").output().unwrap();
        assert!(out.status.success(), "{}{}", String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr));
        return;
    }
    const ROOM: u64 = 64 << 20;
    let s = several();
    s.script(&format!("{LEAVES}\nhead -c {} /dev/zero > \"$to/share/large\"; head -c {} /dev/zero > \"$to/share/larger\"", ROOM / 2, 2 * ROOM));
    let has: u64 = fs::read_to_string("/proc/self/statm").unwrap().split(' ').next().unwrap().parse::<u64>().unwrap() * 4096;
    let limit = libc::rlimit { rlim_cur: has + ROOM, rlim_max: has + ROOM };
    // SAFETY: the limit is a live value, and the call changes nothing else.
    assert_eq!(unsafe { libc::setrlimit(libc::RLIMIT_AS, &limit) }, 0);
    assert!(Vec::<u8>::new().try_reserve_exact(2 * ROOM as usize).is_err(), "the limit does not hold");

    let r = install(&s).unwrap();
    let sizes = |own: &Path| ["large", "larger"].map(|name| fs::metadata(own.join("share").join(name)).unwrap().len());
    assert_eq!((says(&r.command).as_str(), sizes(&s.f.manager.dirs.programs().join("app/0.1.0")), state(&s)), ("builtone\n", [ROOM / 2, 2 * ROOM], State::Whole));
    s.on(|e, _| uninstall(e, "app")).0.unwrap();

    let root = with_apparmor(&s, false);
    let (r, _) = install_for_everybody(&s, false).unwrap();
    assert_eq!((says(&r.command).as_str(), sizes(&root.join("opt/rattlerack/programs/app/0.1.0")), state(&s)), ("builtone\n", [ROOM / 2, 2 * ROOM], State::Whole));
    // Nothing of what was handed over stays with whoever built it.
    assert!(!s.f.manager.dirs.installing().join("app").exists());
}

// A package of several programs is a can as it is: each is proved and tested on its own, one report has them all, and by its name the package is
// installed as from its folder.
#[test]
fn a_can_may_have_several_programs() {
    let s = several();
    let mut m = rack_project::read_manifest(&s.dir).unwrap();
    (m.description, m.homepage, m.license) = (Some("Two programs, and one in C".into()), Some("https://cans.test/app".into()), Some("Apache-2.0".into()));
    s.write("rack.toml", &m.text());
    fs::copy(Path::new(env!("CARGO_MANIFEST_DIR")).join("../../LICENSE"), s.dir.join("LICENSE")).unwrap();
    s.lock();
    let made = s.on(|e, dir| can_prepare(e, dir, &s.f.temp("prepared"))).0.unwrap();
    let member = |path: &str| rack_transport::read_member(fs::File::open(&made.archive_path).unwrap(), &format!("app-0.1.0/{path}"), 1 << 20).unwrap();
    assert!(member("src/bin/helper.rt").is_some() && member("src/bin/inner.rt").is_some() && member("data.txt").is_some());

    let (proved, tested) = s.on(|e, dir| {
        let inst = e.manager.use_toolchain(e.cancel, "0.1.0").unwrap();
        let req = rack_publish::CheckRequest { dir: dir.into(), toolchain: inst.manifest.clone(), releases: vec![], cas: e.manager.dirs.cas() };
        let r = (registry_prove(e, &inst, None, None, &req).unwrap(), registry_test(e, &inst, None, None, &req).unwrap().unwrap());
        inst.release().unwrap();
        Ok(r)
    }).0.unwrap();
    assert_eq!((proved.build.targets, tested.test.targets), (vec!["@helper//:helper".to_string(), "@inner//:inner".into()], vec!["@helper//:helper_test".to_string(), "@inner//:inner_test".into()]));
    assert!(proved.installs, "its build script leaves files");
    assert_eq!(tested.tests.into_iter().collect::<Vec<_>>(), [("@helper//:helper_test".to_string(), "PASSED".to_string()), ("@inner//:inner_test".into(), "PASSED".into())]);

    let mut can = rack_registrytest::Library::new("app", "1.0.0", &[], String::new(), &["0.1.0"]).as_program();
    for file in ["build.rt", "data.txt", "src/bin/helper.rt", "src/bin/inner.rt"] {
        can.more.insert(file.into(), fs::read_to_string(s.dir.join(file)).unwrap());
    }
    let mut newer = can.clone();
    newer.version = "1.1.0".into();
    s.f.publish(&[can, newer]);
    let r = s.on(|e, _| crate::install(e, "app", Some("1.0.0"), None, InstallOptions::default())).0.unwrap();
    assert_eq!((says(&r.command).as_str(), r.foreign.join(" "), r.other_commands.len()), ("builtone\n", "app".into(), 0));
    assert_eq!(there(&s).into_keys().collect::<Vec<_>>(), ["app/1.0.0.json", "app/1.0.0/app", "app/1.0.0/helper", "app/1.0.0/inner", "app/1.0.0/share/two words.txt"]);

    // Whoever has it for themselves need not build it again to have it for the whole computer: every file is as it was, and starts as it did.
    let root = with_apparmor(&s, true);
    let of = |version: Option<&str>, opts: InstallOptions| {
        let (r, runs) = s.on(|e, _| crate::install(e, "app", version, None, InstallOptions { hand_over: true, ..opts }));
        (r.unwrap(), runs)
    };
    let for_all = |opts| of(Some("1.0.0"), opts);
    let (built, runs) = for_all(InstallOptions::default());
    assert!(runs == 0 && built.parcel.is_some() && built.foreign == r.foreign, "{runs} {built:?}");
    let (all, _) = put_for_everybody(&s, built, true).unwrap();
    assert_eq!((all.command.clone(), all.installed, all.replaced, says(&all.command)), (root.join("usr/local/bin/app"), true, None, "builtone\n".into()));
    let listed = s.on(|e, _| programs_list(e, None)).0.unwrap();
    assert_eq!(listed.iter().map(|p| (p.system, p.state)).collect::<Vec<_>>(), [(false, State::Whole), (true, State::Whole)]);
    s.on(|e, _| uninstall_for_all(e, "app")).0.unwrap();

    // What is asked anew is built, and so is what is no longer as it was built, or is of another toolchain or version.
    let (built, runs) = for_all(InstallOptions { force: true, ..Default::default() });
    assert!(runs > 0 && built.parcel.is_some(), "{runs}");
    drop(built);
    let mine = s.f.manager.dirs.programs().join("app/1.0.0/share/two words.txt");
    let was = fs::read(&mine).unwrap();
    fs::write(&mine, "forged").unwrap();
    let (built, runs) = for_all(InstallOptions::default());
    let given = built.parcel.as_ref().unwrap().files.files();
    assert!(runs > 0 && fs::read(&given["share/two words.txt"].0.from).unwrap() == was, "{runs}");
    drop(built);
    fs::write(&mine, was).unwrap();
    assert_eq!(for_all(InstallOptions::default()).1, 0);
    let record = s.f.manager.dirs.programs().join("app/1.0.0.json");
    let text = fs::read_to_string(&record).unwrap();
    assert!(text.contains("\"toolchain\": \"0.1.0\""), "{text}");
    fs::write(&record, text.replace("\"toolchain\": \"0.1.0\"", "\"toolchain\": \"0.0.9\"")).unwrap();
    assert!(for_all(InstallOptions::default()).1 > 0, "another toolchain made it");
    fs::write(&record, text).unwrap();
    let (built, runs) = of(None, InstallOptions::default());
    assert!(runs > 0 && built.version == "1.1.0", "{runs} {built:?}");
}

// The one program that --bin named is on record, so that the same can be installed again.
#[test]
fn the_program_that_was_named_is_on_record() {
    let s = several();
    s.script("true");
    let bin = |bin| {
        s.on(|e, dir| install_project(e, dir, ".", bin, InstallOptions::default())).0.unwrap();
        s.on(|e, _| programs_list(e, None)).0.unwrap().remove(0)
    };
    let one = bin(Some("helper"));
    assert_eq!((one.bin.as_deref(), one.command.file_name().unwrap().to_str(), one.other_commands.len()), (Some("helper"), Some("helper"), 0));
    let all = bin(None);
    assert_eq!((all.bin, all.other_commands.len()), (None, 1));
}

// That --verify was given is on record too, for whom it is built, and is not where every proof was checked here without it.
#[test]
fn an_install_with_verify_is_on_record() {
    let s = several();
    s.script("true");
    for verify in [false, true] {
        s.on(|e, dir| install_project(e, dir, ".", None, InstallOptions { verify, ..Default::default() })).0.unwrap();
        assert_eq!(s.on(|e, _| programs_list(e, None)).0.unwrap()[0].verify, verify);
        let built = s.on(|e, dir| install_project(e, dir, ".", None, InstallOptions { verify, hand_over: true, ..Default::default() })).0.unwrap();
        assert_eq!(built.parcel.unwrap().record.verify, verify);
    }
}
