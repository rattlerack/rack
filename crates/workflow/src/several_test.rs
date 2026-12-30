//! A program of several programs and files, installed from its workspace: Bazel is played, and gives `built` for a program of Rattle; the
//! build script and what it leaves are real.

use std::collections::BTreeMap;
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::Command;

use rack_bazel::Confine;
use rack_failure::{Code, Result};
use rack_schema::{Download, FileSource, Manifest};

use crate::members_test::{lock_by_hand, write};
use crate::script_test::{Machine, machine};
use crate::workflow_test::{Fixture, want_code};
use crate::*;

const LETTERS: &str = "https://github.com/maker/letters.txt";

/// The workspace of the program app, which has another in Rattle, helper; one that its build script makes, which is its command; a file
/// that is downloaded; and a folder of its own.
struct Several {
    f: Fixture,
    m: Machine,
    top: PathBuf,
}

fn several() -> Several {
    let f = Fixture::new();
    let parent = f.temp("projects");
    fs::create_dir_all(&parent).unwrap();
    let top = parent.join("ws");
    fs::create_dir_all(&top).unwrap();
    for name in ["app", "helper"] {
        let made = rack_project::init(&top, name, "bin", &generation_toolchain("0.1.0")).unwrap().path;
        rack_registrytest::fill_in(&made);
    }
    fs::write(top.join(rack_project::WORKSPACE_FILE), "schema = 1\nmembers = [\"app\", \"helper\"]\n").unwrap();
    let s = Several { f, m: machine(), top };
    s.put("app/data/fonts/plain.txt", "plain\n");
    s.put("app/data/fonts/.hidden", "no\n");
    s.put("app/build.rt", "#!/bin/sh\nset -eu\nprintf '#!/bin/sh\\nhere=$(dirname \"$(readlink -f \"$0\")\")\\ncat \"$here/libexec/helper\" \"$here/share/letters.txt\" \"$here/share/fonts/plain.txt\"\\n' > \"$OUT_DIR/launcher\"\nchmod +x \"$OUT_DIR/launcher\"\necho cargo::rerun-if-changed=build.rt\n");
    s.f.origin.put(LETTERS, b"abc\n".to_vec());
    s.app(|_| {});
    s
}

impl Several {
    fn put(&self, file: &str, text: &str) {
        let at = self.top.join(file);
        fs::create_dir_all(at.parent().unwrap()).unwrap();
        fs::write(at, text).unwrap();
    }

    /// Writes the rack.toml of app, with this changed, and the lock.
    fn app(&self, change: impl FnOnce(&mut Manifest)) {
        let dir = self.top.join("app");
        let mut m = rack_project::read_manifest(&dir).unwrap();
        m.several.notice = Some("For trials".into());
        m.several.programs = [("helper".to_string(), "0.1.0".to_string())].into();
        let letters = Download { url: LETTERS.into(), sha256: rack_transport::sha256_hex(b"abc\n"), license: "MIT".into(), unpack: false, system: None };
        m.several.downloads = [("letters".to_string(), letters)].into();
        m.several.files = [
            ("app", FileSource::Script("launcher".into())),
            ("libexec/app-main", FileSource::Program("app".into())),
            ("libexec/helper", FileSource::Program("helper".into())),
            ("share/letters.txt", FileSource::Download("letters".into(), "letters.txt".into())),
            ("share/fonts", FileSource::Own("data/fonts".into())),
        ].map(|(path, from)| (path.to_string(), from)).into();
        change(&mut m);
        write(&dir, &m);
        lock_by_hand(&self.f, &self.top);
    }

    fn on<T>(&self, go: impl FnOnce(&Env, &Path) -> Result<T>) -> Result<T> {
        let sandbox = || Ok(Box::new(self.m.clone()) as Box<dyn Confine>);
        std::thread::sleep(std::time::Duration::from_millis(40));
        go(&Env { sandbox: &sandbox, ..self.f.env() }, &self.top.join("app"))
    }

    fn install(&self) -> Result<InstallResult> {
        self.on(|e, dir| install_project(e, dir, InstallOptions::default()))
    }

    /// Every file of the installed programs, by its path from their folder, and whether it can be started.
    fn there(&self) -> BTreeMap<String, bool> {
        fn walk(top: &Path, dir: &Path, out: &mut BTreeMap<String, bool>) {
            for e in fs::read_dir(dir).into_iter().flatten().map(|e| e.unwrap()) {
                if e.file_type().unwrap().is_dir() { walk(top, &e.path(), out) } else { let _ = out.insert(e.path().strip_prefix(top).unwrap().to_str().unwrap().into(), e.metadata().unwrap().permissions().mode() & 0o100 != 0); }
            }
        }
        let top = self.f.manager.dirs.programs();
        let mut out = BTreeMap::new();
        walk(&top, &top, &mut out);
        out
    }
}

fn says(command: &Path) -> String {
    String::from_utf8(Command::new(command).output().unwrap().stdout).unwrap()
}

#[test]
fn a_program_of_several_is_installed_updated_and_uninstalled_whole() {
    let s = several();
    let r = s.install().unwrap();
    assert_eq!((r.foreign.join(" "), r.notice.as_deref(), r.installed), ("app".into(), Some("For trials"), true));
    // Its command starts by a link, and finds the others beside where it really lies.
    assert_eq!(says(&r.command), "builtabc\nplain\n");
    let files = |version: &str| -> BTreeMap<String, bool> {
        let one = [("app", true), ("libexec/app-main", true), ("libexec/helper", true), ("share/letters.txt", false), ("share/fonts/plain.txt", false)];
        one.into_iter().map(|(file, x)| (format!("app/{version}/{file}"), x)).chain([(format!("app/{version}.json"), false)]).collect()
    };
    assert_eq!(s.there(), files("0.1.0"));
    let state = || s.on(|e, _| programs_list(e, None)).unwrap().remove(0).state;
    assert_eq!(state(), State::Whole);
    let at = s.f.manager.dirs.programs().join("app/0.1.0");
    fs::write(at.join("libexec/helper"), "forged").unwrap();
    assert_eq!(state(), State::Damaged);

    // An update, with a file less.
    s.app(|m| {
        m.version = "0.2.0".into();
        m.several.files.remove("share/fonts");
    });
    let r = s.install().unwrap();
    assert_eq!((r.replaced.as_deref(), state()), (Some("0.1.0"), State::Whole));
    let mut now = files("0.2.0");
    now.remove("app/0.2.0/share/fonts/plain.txt");
    assert_eq!(s.there(), now);
    s.on(|e, _| uninstall(e, "app")).unwrap();
    assert_eq!((s.there(), fs::symlink_metadata(&r.command).is_err()), (BTreeMap::new(), true));
}

// What a line names is not there, or cannot be what it is to be: nothing is installed, and what was stays.
#[test]
fn a_line_that_names_nothing_installs_nothing() {
    let s = several();
    s.install().unwrap();
    let before = s.there();
    let script = |s: &str| FileSource::Script(s.into());
    let own = |s: &str| FileSource::Own(s.into());
    std::os::unix::fs::symlink("/etc/hostname", s.top.join("app/data/out")).unwrap();
    fs::create_dir(s.top.join("app/data/empty")).unwrap();
    for (path, from, code, says) in [
        ("app", script("lancher"), Code::InvalidManifest, "build.rt left no lancher in its OUT_DIR"),
        ("app", own("data/fonts/plain.txt"), Code::InvalidManifest, "is no file that can be started"),
        ("app", own("data/fonts"), Code::InvalidManifest, "is the command, and is a folder"),
        ("share/more", own("data/none"), Code::InvalidManifest, "has no data/none"),
        ("share/more", own("data/out"), Code::InvalidManifest, "is a link that leads out of"),
        ("share/more", own("data/empty"), Code::InvalidManifest, "has no file"),
        ("share/more", FileSource::Download("letters".into(), "words.txt".into()), Code::InvalidManifest, "the download letters has no words.txt"),
    ] {
        s.app(|m| drop(m.several.files.insert(path.into(), from)));
        want_code(says, s.install(), code, says);
        assert_eq!(s.there(), before, "{says}");
    }
    s.app(|m| m.several.downloads.get_mut("letters").unwrap().sha256 = "a".repeat(64));
    want_code("another digest", s.install(), Code::Integrity, "nothing of it was unpacked or started");
    s.app(|m| m.several.downloads.get_mut("letters").unwrap().system = Some("macos".into()));
    want_code("another system's", s.install(), Code::InvalidManifest, "files.share/letters.txt: the download letters is for another system");
    fs::remove_file(s.top.join("app/build.rt")).unwrap();
    s.app(|_| {});
    want_code("no build script", s.install(), Code::InvalidManifest, "script:launcher is what a build script leaves, and app has no build.rt");
    assert_eq!(s.there(), before);
}

/// Makes the fixture's computer one with an Ubuntu's AppArmor, which writes down what it is told; or gives it no such setting.
fn with_apparmor(s: &Several, restricts: bool) -> PathBuf {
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
    if restricts { fs::write(setting, "1\n").unwrap() } else { let _ = fs::remove_file(setting); }
    root
}

/// What the person's rack writes, and what root makes of it.
fn install_for_everybody(s: &Several) -> Result<(InstallResult, Option<rack_programs::Profile>)> {
    let built = s.on(|e, dir| install_project(e, dir, InstallOptions { hand_over: true, ..Default::default() }))?;
    let mut data = vec![];
    hand_over(&mut data, &built)?;
    let taken = take_over(&mut &data[..])?;
    s.on(|e, _| install_for_all(e, taken))
}

// On a system that keeps user namespaces from programs by their place, one that needs them is refused in the user's own, with what to
// do; built for everybody, it gets a profile before its command leads to it, and both go together.
#[test]
fn a_program_is_installed_for_the_whole_computer() {
    let s = several();
    let root = with_apparmor(&s, true);
    s.app(|m| m.host = Some(rack_schema::HostNeeds { system: Some("linux".into()), allows: vec!["user-namespaces".into()], ..Default::default() }));
    let e = s.install().unwrap_err();
    assert!(e.code == Code::UnsupportedHost && e.hinted().unwrap().contains("sudo rack install --system"), "{e} {:?}", e.hinted());

    let (r, profile) = install_for_everybody(&s).unwrap();
    assert_eq!((r.command.clone(), r.installed, r.replaced.clone(), r.foreign.join(" ")), (root.join("usr/local/bin/app"), true, None, "app".into()));
    assert_eq!(says(&r.command), "builtabc\nplain\n");
    let profile = profile.unwrap();
    assert!(fs::read_to_string(&profile.file).unwrap() == profile.text && profile.text.contains("/opt/rattlerack/programs/app/*/app flags"), "{profile:?}");
    // Nothing of it is in the user's own place, and the list has it.
    assert!(s.there().is_empty());
    let listed = s.on(|e, _| programs_list(e, None)).unwrap();
    assert_eq!(listed.iter().map(|p| (p.name.as_str(), p.system, p.state)).collect::<Vec<_>>(), [("app", true, State::Whole)]);
    let e = s.on(|e, _| uninstall(e, "app")).unwrap_err();
    assert!(e.hinted().unwrap().contains("sudo rack uninstall --system app"), "{e}");

    s.app(|m| m.version = "0.2.0".into());
    let (r, _) = install_for_everybody(&s).unwrap();
    assert_eq!(r.replaced.as_deref(), Some("0.1.0"));
    assert!(!root.join("opt/rattlerack/programs/app/0.1.0").exists() && profile.file.exists());
    s.on(|e, _| uninstall_for_all(e, "app")).unwrap();
    assert!(!root.join("opt/rattlerack/programs/app").exists() && fs::symlink_metadata(&r.command).is_err() && !profile.file.exists());
    assert_eq!(fs::read_to_string(root.join("told")).unwrap(), "--replace rack-app\n--replace rack-app\n--remove rack-app\n");
}

// No profile is written where none is needed: for a program that says nothing of namespaces, and on a Linux that keeps them from nobody.
#[test]
fn a_program_that_needs_no_leave_gets_no_profile() {
    let s = several();
    let root = with_apparmor(&s, true);
    assert_eq!(install_for_everybody(&s).unwrap().1, None);
    with_apparmor(&s, false);
    s.app(|m| m.host = Some(rack_schema::HostNeeds { system: Some("linux".into()), allows: vec!["user-namespaces".into()], ..Default::default() }));
    assert_eq!(install_for_everybody(&s).unwrap().1, None);
    assert!(!root.join("told").exists() && fs::read_dir(root.join("etc/apparmor.d")).unwrap().next().is_none());
}

// What root is given is held to what an installed program may be, whoever wrote it: nothing is put anywhere else than in its folder.
#[test]
fn what_is_handed_over_is_held_to_its_folder() {
    let s = several();
    let built = s.on(|e, dir| install_project(e, dir, InstallOptions { hand_over: true, ..Default::default() })).unwrap();
    let mut good = vec![];
    hand_over(&mut good, &built).unwrap();
    assert_eq!(take_over(&mut &good[..]).unwrap().parcel.unwrap().files, built.parcel.unwrap().files);
    let with = |old: &str, new: &str| {
        let size = u64::from_le_bytes(good[..8].try_into().unwrap()) as usize;
        let head = String::from_utf8(good[8..8 + size].to_vec()).unwrap();
        assert!(head.contains(old), "{old}: {head}");
        let head = head.replacen(old, new, 1);
        [&(head.len() as u64).to_le_bytes()[..], head.as_bytes(), &good[8 + size..]].concat()
    };
    for (what, data) in [
        ("a path that leads out", with("\"path\":\"share/letters.txt\"", "\"path\":\"../../../etc/cron.d/x\"")),
        ("a whole path", with("\"path\":\"share/letters.txt\"", "\"path\":\"/etc/passwd\"")),
        ("a name that leads out", with("\"name\":\"app\"", "\"name\":\"../app\"")),
        ("a standard command", with("\"name\":\"app\"", "\"name\":\"sudo\"")),
        ("another record", with("\"version\":\"0.1.0\"", "\"version\":\"0.1.1\"")),
        ("no command", with("\"path\":\"app\"", "\"path\":\"apq\"")),
        ("another rack", with("\"rack\":\"", "\"rack\":\"9")),
        ("cut off", good[..good.len() - 1].to_vec()),
        ("something more", [&good[..], b"x"].concat()),
        ("nothing", vec![]),
        ("no program", vec![0xff; 64]),
    ] {
        let e = take_over(&mut &data[..]).expect_err(what);
        assert_eq!(e.code, Code::Integrity, "{what}: {e}");
    }
    // Why nothing was built is told as it was.
    let mut data = vec![];
    hand_over_failure(&mut data, &rack_failure::Error::new(Code::ProofFailed, "a proof fails").hint("mend it")).unwrap();
    let e = take_over(&mut &data[..]).unwrap_err();
    assert_eq!((e.code, e.to_string().as_str(), e.hinted()), (Code::ProofFailed, "a proof fails", Some("mend it")));
}
