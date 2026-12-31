//! Programs put in place, replaced and removed, on a disk of the test's own.

use std::collections::BTreeMap;
use std::fs;
use std::os::unix::fs::symlink;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;

use rack_registrytest::Home;
use rack_toolchain::Dirs;

use crate::*;

struct Fixture {
    home: Home,
    dirs: Dirs,
    programs: Programs,
}

fn fixture(name: &str) -> Fixture {
    let home = Home::new(name);
    let dirs = Dirs::from_env(|k| (k == "HOME").then(|| home.path().into())).unwrap();
    Fixture { programs: Programs::new(&dirs), home, dirs }
}

pub(crate) fn record(name: &str, version: &str) -> Record {
    Record {
        schema: 1,
        name: name.into(),
        version: version.into(),
        toolchain: "0.1.0".into(),
        archive_sha256: Some("a".repeat(64)),
        project: None,
        bin: None,
        verify: false,
        cans: vec![RecordedCan { name: "tincan".into(), version: "1.0.0".into() }],
        files: BTreeMap::new(),
        executables: vec![],
        foreign: vec![],
        commands: vec![],
        proved: false,
        not_proved: vec![],
        installed_at: "2026-12-27T00:00:00Z".into(),
    }
}

/// These files of the program `name`, staged: each with its path, what it holds and whether it can be started.
fn staged(programs: &Programs, name: &str, files: &[(&str, &[u8], bool)]) -> Staged {
    let mut all = programs.stage(name).unwrap();
    for (rel, data, executable) in files {
        assert_eq!(all.add(rel, &mut &data[..], *executable).unwrap(), data.len() as u64);
    }
    all
}

/// The files of a program that says its version, with a file that it reads.
pub(crate) fn files(programs: &Programs, name: &str, version: &str) -> Staged {
    let script = format!("#!/bin/sh\necho {version} \"$1\"\n");
    staged(programs, name, &[(name, script.as_bytes(), true), ("data/words.txt", b"words\n", false)])
}

impl Fixture {
    fn put(&self, name: &str, version: &str) -> Program {
        self.programs.put(record(name, version), files(&self.programs, name, version)).unwrap()
    }

    fn says(&self, name: &str) -> String {
        String::from_utf8(Command::new(self.programs.command(name)).arg("there").output().unwrap().stdout).unwrap()
    }

    fn at(&self, rel: &str) -> PathBuf {
        self.dirs.programs().join(rel)
    }
}

fn version(p: &Program) -> Option<&str> {
    p.installed.as_ref()?.record.as_ref().map(|r| r.version.as_str())
}

#[test]
fn a_program_is_installed_replaced_and_removed() {
    let f = fixture("programs");
    assert_eq!(f.programs.look("framed").unwrap(), Program { name: "framed".into(), at: At::Nothing, installed: None, links: BTreeMap::new(), folders: vec![] });
    let p = f.put("framed", "0.1.0");
    assert!(version(&p) == Some("0.1.0") && p.at == At::Ours && p.folders == ["0.1.0"], "{p:?}");
    assert_eq!(f.says("framed"), "0.1.0 there\n");
    assert_eq!(fs::read(f.at("framed/0.1.0/data/words.txt")).unwrap(), b"words\n");
    let found = p.installed.unwrap();
    assert!(f.programs.whole("framed", &found) && found.record.as_ref().unwrap().files.len() == 2);

    // Another version, and then the same one again, each beside what is there until that is cleared.
    assert_eq!(f.put("framed", "0.2.0").folders, ["0.1.0", "0.2.0"]);
    f.programs.clear("framed").unwrap();
    let p = f.put("framed", "0.2.0");
    assert!(version(&p) == Some("0.2.0") && p.installed.as_ref().unwrap().folder == "0.2.0.2", "{p:?}");
    f.programs.clear("framed").unwrap();
    assert_eq!(f.programs.look("framed").unwrap().folders, ["0.2.0.2"]);
    assert_eq!(fs::read_dir(f.at("framed")).unwrap().count(), 2, "a folder and its record");
    assert_eq!(f.says("framed"), "0.2.0 there\n");

    f.put("another", "1.0.0");
    assert_eq!(f.programs.all().unwrap().iter().map(|p| p.name.as_str()).collect::<Vec<_>>(), ["another", "framed"]);
    let gone = f.programs.remove("framed").unwrap();
    assert_eq!(gone, Removed { version: Some("0.2.0".into()), runs: false, untold: false, other: None });
    assert!(!f.at("framed").exists() && fs::symlink_metadata(f.programs.command("framed")).is_err());
    assert_eq!(f.says("another"), "1.0.0 there\n");
}

#[test]
fn what_was_changed_or_lost_is_not_whole() {
    let f = fixture("programs-whole");
    let harms: [(&str, &dyn Fn(&Path)); 7] = [
        ("changed", &|p| fs::write(p.join("framed"), "#!/bin/sh\necho forged\n").unwrap()),
        ("one more", &|p| fs::write(p.join("data/more.txt"), "").unwrap()),
        ("a link more", &|p| symlink("words.txt", p.join("data/more.txt")).unwrap()),
        ("not to be started", &|p| fs::set_permissions(p.join("framed"), std::os::unix::fs::PermissionsExt::from_mode(0o644)).unwrap()),
        ("lost", &|p| fs::remove_file(p.join("data/words.txt")).unwrap()),
        ("a link", &|p| {
            fs::rename(p.join("framed"), p.join("moved")).unwrap();
            symlink("moved", p.join("framed")).unwrap();
        }),
        ("no record", &|p| fs::write(p.with_extension("json").with_file_name(format!("{}.json", p.file_name().unwrap().to_str().unwrap())), "{}").unwrap()),
    ];
    for (what, harm) in harms {
        let found = f.put("framed", "0.1.0").installed.unwrap();
        assert!(f.programs.whole("framed", &found), "{what}: before");
        harm(&f.at("framed").join(&found.folder));
        let found = f.programs.look("framed").unwrap().installed.unwrap();
        assert!(!f.programs.whole("framed", &found), "{what}");
    }
}

// A file that rack did not put at a command's place is never replaced or removed, a link of somebody else's among them.
#[test]
fn a_file_that_is_not_racks_stays() {
    let f = fixture("programs-other");
    f.put("other", "1.0.0");
    let command = f.programs.command("framed");
    let puts: [&dyn Fn(); 3] = [&|| fs::write(&command, "mine\n").unwrap(), &|| symlink("/bin/sh", &command).unwrap(), &|| symlink("../programs/other/1.0.0/other", &command).unwrap()];
    for put in puts {
        put();
        let was = (fs::read(&command).unwrap(), fs::read_link(&command).ok());
        assert_eq!(f.programs.look("framed").unwrap().at, At::Other);
        assert!(f.programs.put(record("framed", "0.1.0"), files(&f.programs, "framed", "0.1.0")).unwrap_err().to_string().contains("rack did not put it there"));
        assert_eq!(f.programs.remove("framed").unwrap().other.as_ref(), Some(&command));
        assert_eq!((fs::read(&command).unwrap(), fs::read_link(&command).ok()), was);
        assert!(!f.at("framed").exists());
        fs::remove_file(&command).unwrap();
    }
}

// Whatever an install that was cut off leaves, the command is the old version's or the new one's, and what is left of the
// other goes.
#[test]
fn an_install_that_was_cut_off_leaves_one_version() {
    let f = fixture("programs-cut");
    f.put("framed", "0.1.0");
    let left: [&dyn Fn(); 3] = [
        &|| {
            fs::create_dir(f.at("framed/.rack-tmp-0.2.0")).unwrap();
            fs::write(f.at("framed/.rack-tmp-0.2.0/framed"), "half").unwrap();
        },
        &|| fs::write(f.at("framed/0.2.0.json"), "{}").unwrap(),
        &|| {
            fs::create_dir(f.at("framed/0.2.0")).unwrap();
            fs::write(f.at("framed/0.2.0/framed"), "whole, and no command leads to it").unwrap();
        },
    ];
    for leave in left {
        leave();
        assert_eq!((version(&f.programs.look("framed").unwrap()), f.says("framed").as_str()), (Some("0.1.0"), "0.1.0 there\n"));
        f.programs.clear("framed").unwrap();
        let there: Vec<_> = fs::read_dir(f.at("framed")).unwrap().map(|e| e.unwrap().file_name()).collect();
        assert!(there.len() == 2 && f.programs.look("framed").unwrap().folders == ["0.1.0"], "{there:?}");
    }
    // An uninstall that was cut off after the command went.
    fs::remove_file(f.programs.command("framed")).unwrap();
    assert_eq!(f.programs.all().unwrap().len(), 1);
    f.programs.remove("framed").unwrap();
    assert!(f.programs.all().unwrap().is_empty());
}

// Files that are staged and not put in place go, with the program's folder where it has no version; those that lie elsewhere are copied from there.
#[test]
fn what_is_staged_is_put_in_place_or_goes() {
    let f = fixture("programs-staged");
    drop(files(&f.programs, "framed", "0.1.0"));
    assert!(!f.at("framed").exists());
    f.put("framed", "0.1.0");
    drop(files(&f.programs, "framed", "0.2.0"));
    assert_eq!(fs::read_dir(f.at("framed")).unwrap().count(), 2, "a folder and its record");

    let from = f.home.path().join("made");
    const SCRIPT: &str = "#!/bin/sh\necho 0.2.0 \"$1\"\n";
    fs::write(&from, SCRIPT).unwrap();
    let aside = f.home.path().join("aside/framed");
    let all = Staged::aside(aside.clone(), &[("framed".to_string(), File { from: from.clone(), executable: true })].into()).unwrap();
    fs::remove_file(&from).unwrap();
    assert!(!f.programs.has_staged("framed", &all) && all.files()["framed"].1 == SCRIPT.len() as u64);
    let p = f.programs.put(record("framed", "0.2.0"), all).unwrap();
    assert!(f.programs.whole("framed", p.installed.as_ref().unwrap()) && f.says("framed") == "0.2.0 there\n" && !aside.exists());
}

// A version that a program runs from stays until it has ended, though its command is another's or gone.
#[test]
fn a_version_that_runs_stays() {
    let f = fixture("programs-runs");
    let sleep = |version: &str| {
        let data = fs::read(fs::canonicalize("/bin/sleep").unwrap()).unwrap();
        f.programs.put(record("sleeper", version), staged(&f.programs, "sleeper", &[("sleeper", &data, true)])).unwrap()
    };
    sleep("1.0.0");
    let mut runs = Command::new(f.programs.command("sleeper")).arg("60").spawn().unwrap();
    sleep("2.0.0");
    f.programs.clear("sleeper").unwrap();
    let there = f.programs.look("sleeper").unwrap().folders;
    let removed = f.programs.remove("sleeper").unwrap();
    f.programs.sweep("another").unwrap();
    let left = f.programs.look("sleeper").unwrap().folders;
    let listed = f.programs.all().unwrap();
    runs.kill().unwrap();
    runs.wait().unwrap();
    assert_eq!((there, removed.runs, left), (vec!["1.0.0".to_string(), "2.0.0".to_string()], true, vec!["1.0.0".to_string()]));
    assert_eq!(listed, [], "it is uninstalled, though it runs");
    // Not while another rack works on it.
    let quiet = rack_project::Wait { limit: Duration::from_secs(1), progress: &Default::default(), stop: &|| false };
    let held = f.programs.hold("sleeper", quiet).unwrap();
    f.programs.sweep("another").unwrap();
    assert!(f.at("sleeper").exists());
    drop(held);
    f.programs.sweep("another").unwrap();
    assert!(!f.at("sleeper").exists());
    assert!(f.home.path().exists());
}

// So does one whose process Linux hides from its user's others: here since its file may not be read, as with a program that asks
// for it by prctl. The process is one of the version's helpers, whose command has ended.
#[cfg(target_os = "linux")]
#[test]
fn a_version_that_runs_hidden_stays() {
    use std::os::unix::fs::PermissionsExt;
    let f = fixture("programs-runs-hidden");
    let sleep = |version: &str| {
        let data = fs::read(fs::canonicalize("/bin/sleep").unwrap()).unwrap();
        f.programs.put(record("sleeper", version), staged(&f.programs, "sleeper", &[("sleeper", &data, true), ("libexec/helper", &data, true)])).unwrap()
    };
    sleep("1.0.0");
    let helper = f.at("sleeper/1.0.0/libexec/helper");
    fs::set_permissions(&helper, fs::Permissions::from_mode(0o311)).unwrap();
    let mut runs = Command::new(&helper).arg("60").spawn().unwrap();
    let hidden = fs::read_link(format!("/proc/{}/exe", runs.id())).is_err();
    sleep("2.0.0");
    f.programs.clear("sleeper").unwrap();
    let there = f.programs.look("sleeper").unwrap().folders;
    runs.kill().unwrap();
    runs.wait().unwrap();
    // SAFETY: geteuid has no preconditions and cannot fail.
    assert!(hidden || unsafe { libc::geteuid() } == 0, "the process is not hidden, so this shows nothing");
    assert_eq!(there, ["1.0.0", "2.0.0"]);
    f.programs.clear("sleeper").unwrap();
    assert_eq!(f.programs.look("sleeper").unwrap().folders, ["2.0.0"]);
}

// Where Linux does not refuse to have a file written that is being executed, a hidden process may be the program: its version stays,
// and that it cannot be told is said. Where nothing hides, it goes there too.
#[test]
fn a_version_stays_where_it_cannot_be_told_whether_it_runs() {
    let mut f = fixture("programs-untold");
    f.put("framed", "0.1.0");
    f.programs.processes = || Ok(crate::running::Processes { seen: vec![], hidden: true, refuses: false });
    f.put("framed", "0.2.0");
    assert_eq!(f.programs.clear("framed").unwrap(), ["0.1.0"]);
    let gone = f.programs.remove("framed").unwrap();
    assert_eq!((gone.runs, gone.untold), (false, true));
    assert_eq!(f.programs.look("framed").unwrap().folders, ["0.1.0", "0.2.0"]);
    f.programs.processes = || Ok(crate::running::Processes { seen: vec![], hidden: false, refuses: false });
    f.programs.sweep("another").unwrap();
    assert!(!f.at("framed").exists());
}

#[test]
fn the_linux_that_does_not_refuse_is_known_by_its_number() {
    for (release, refuses) in [
        ("6.8.0-45-generic", true), ("6.10.14", true), ("6.11.0-29-generic", false), ("6.11", false), ("6.11.10", false), ("6.11.11", true),
        ("6.12", false), ("6.12.0-rc1", false), ("6.12.1", false), ("6.12.2-arch1-1", true), ("6.13.0", true), ("7.0.14-30-pve", true), ("mine", false),
    ] {
        assert_eq!(crate::running::linux_refuses(release), refuses, "{release}");
    }
}

// A package without a file of its own name has a command for each of its programs. They come and go together, and one that another version had and
// this one has not goes too.
#[test]
fn a_package_may_have_several_commands() {
    let f = fixture("commands");
    let put = |version: &str, commands: &[&str]| {
        let r = Record { commands: commands.iter().map(|c| c.to_string()).collect(), ..record("framed", version) };
        let scripts: Vec<String> = commands.iter().map(|c| format!("#!/bin/sh\necho {c} {version}\n")).collect();
        let all: Vec<(&str, &[u8], bool)> = commands.iter().zip(&scripts).map(|(c, script)| (*c, script.as_bytes(), true)).collect();
        f.programs.put(r, staged(&f.programs, "framed", &all))
    };
    let p = put("0.1.0", &["one", "two"]).unwrap();
    assert_eq!((version(&p), p.links.len(), f.says("one"), f.says("two")), (Some("0.1.0"), 2, "one 0.1.0\n".into(), "two 0.1.0\n".into()));
    assert!(f.programs.whole("framed", p.installed.as_ref().unwrap()) && fs::symlink_metadata(f.programs.command("framed")).is_err());
    let p = put("0.2.0", &["two", "three"]).unwrap();
    f.programs.clear("framed").unwrap();
    assert_eq!((p.links.keys().map(String::as_str).collect::<Vec<_>>(), f.says("two"), fs::symlink_metadata(f.programs.command("one")).is_err()), (vec!["three", "two"], "two 0.2.0\n".into(), true));

    // One that leads elsewhere, as after a crash between two links: it is not whole, and neither version goes.
    put("0.3.0", &["two", "three"]).unwrap();
    let command = f.programs.command("two");
    fs::create_dir_all(f.at("framed/0.2.0")).unwrap();
    fs::remove_file(&command).unwrap();
    std::os::unix::fs::symlink("../programs/framed/0.2.0/two", &command).unwrap();
    f.programs.clear("framed").unwrap();
    let p = f.programs.look("framed").unwrap();
    assert!(!f.programs.whole("framed", p.installed.as_ref().unwrap()) && p.folders == ["0.2.0", "0.3.0"], "{p:?}");

    // Another package's command, or a file of the user's, is not replaced by any.
    f.put("other", "1.0.0");
    let e = put("0.4.0", &["other", "two"]).unwrap_err();
    assert!(e.to_string().contains("other is a command of the installed program other"), "{e}");
    fs::write(f.programs.command("mine"), "mine").unwrap();
    assert!(put("0.4.0", &["mine", "two"]).unwrap_err().to_string().contains("rack did not put it there"));

    let r = f.programs.remove("framed").unwrap();
    assert!(!r.runs && !r.untold, "{r:?}");
    assert_eq!(["one", "two", "three"].map(|c| fs::symlink_metadata(f.programs.command(c)).is_err()), [true; 3]);
    let left: Vec<_> = fs::read_dir(f.at("framed")).into_iter().flatten().map(|e| e.unwrap().file_name()).collect();
    assert!(left.is_empty(), "{left:?}");
}
