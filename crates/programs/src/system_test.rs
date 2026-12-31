//! The programs of the whole computer and their profiles, on a disk of the test's own, whose AppArmor is a script.

use std::fs;
use std::os::unix::fs::{MetadataExt, PermissionsExt};
use std::path::PathBuf;

use rack_failure::Code;
use rack_registrytest::Home;

use crate::store_test::{files, record};
use crate::*;

struct System {
    home: Home,
    programs: Programs,
    apparmor: AppArmor,
}

/// A computer whose AppArmor writes down what it is told, and refuses a profile that says `no`.
fn system(name: &str) -> System {
    let home = Home::new(name);
    fs::set_permissions(home.path(), fs::Permissions::from_mode(0o755)).unwrap();
    let root = home.path().join("root");
    for dir in ["etc/apparmor.d", "proc/sys/kernel", "usr/local/bin", "usr/sbin"] {
        rack_project::make_shared_dir(&root.join(dir)).unwrap();
    }
    let parser = root.join("usr/sbin/apparmor_parser");
    fs::write(&parser, format!("#!/bin/sh\necho \"$1 ${{2##*/}}\" >> {}\nif read -r a < \"$2\" && ! /bin/grep -q no-such \"$2\"; then exit 0; fi\necho 'a line it does not know' >&2\nexit 1\n", home.path().join("told").display())).unwrap();
    fs::set_permissions(&parser, fs::Permissions::from_mode(0o755)).unwrap();
    System { programs: Programs::system(&root), apparmor: AppArmor::new(&root), home }
}

impl System {
    fn root(&self) -> PathBuf {
        self.home.path().join("root")
    }

    fn told(&self) -> String {
        fs::read_to_string(self.home.path().join("told")).unwrap_or_default()
    }
}

// Everybody can read and start what root installed for all, whatever root's umask is, and the command leads there by its whole path.
#[test]
fn a_program_for_everybody_can_be_read_by_everybody() {
    let s = system("system-put");
    let put = s.programs.put(record("framed", "0.1.0"), files(&s.programs, "framed", "0.1.0")).unwrap();
    let top = s.root().join("opt/rattlerack");
    assert_eq!(fs::read_link(s.root().join("usr/local/bin/framed")).unwrap(), top.join("programs/framed/0.1.0/framed"));
    for (at, mode) in [("", 0o755), ("programs", 0o755), ("programs/framed", 0o755), ("programs/framed/0.1.0", 0o755), ("programs/framed/0.1.0/data", 0o755), ("programs/framed/0.1.0/framed", 0o755), ("programs/framed/0.1.0/data/words.txt", 0o644), ("programs/framed/0.1.0.json", 0o644)] {
        assert_eq!(fs::metadata(top.join(at)).unwrap().mode() & 0o777, mode, "{at}");
    }
    assert!(s.programs.whole("framed", put.installed.as_ref().unwrap()));
    assert_eq!(s.programs.all().unwrap().len(), 1);
    s.programs.remove("framed").unwrap();
    assert!(!top.join("programs/framed").exists());
}

// Where another than root could put a program in the place that a profile names, nothing is put there.
#[test]
fn a_place_that_others_can_change_is_refused() {
    let s = system("system-open");
    let own = s.root().join("opt/rattlerack");
    rack_project::make_shared_dir(&own.join("programs")).unwrap();
    for open in [own.join("programs"), own.clone(), s.root().join("opt")] {
        fs::set_permissions(&open, fs::Permissions::from_mode(0o777)).unwrap();
        let e = s.programs.stage("framed").unwrap_err();
        assert!(e.code == Code::Io && e.to_string().contains("can be written by others (mode 777)"), "{e}");
        fs::set_permissions(&open, fs::Permissions::from_mode(0o755)).unwrap();
    }
    assert!(fs::symlink_metadata(s.root().join("usr/local/bin/framed")).is_err());
}

#[test]
fn a_profile_names_every_version_and_goes_with_the_program() {
    let s = system("system-profile");
    assert!(!s.apparmor.restricts());
    fs::write(s.root().join("proc/sys/kernel/apparmor_restrict_unprivileged_userns"), "0\n").unwrap();
    assert!(s.apparmor.restricts(), "it can be turned on later");
    let p = s.apparmor.profile("flint", &Programs::system(std::path::Path::new("/")).attachment("flint", &["flint".into()]));
    assert_eq!(p.text, "# rack wrote this, and removes it with the program.\nabi <abi/4.0>,\ninclude <tunables/global>\n\nprofile rack-flint /opt/rattlerack/programs/flint/*/flint flags=(unconfined) {\n  userns,\n}\n");
    assert_eq!(s.programs.attachment("a", &["b".into(), "c".into()]).rsplit('/').next(), Some("{b,c}"));
    // It holds before the command leads anywhere.
    let command = s.root().join("usr/local/bin/flint");
    s.programs.put_after(record("flint", "0.1.0"), files(&s.programs, "flint", "0.1.0"), || {
        assert!(fs::symlink_metadata(&command).is_err());
        s.apparmor.give(&p)
    }).unwrap();
    assert!(command.exists() && s.told() == "--replace rack-flint\n", "{}", s.told());
    let profiles = s.root().join("etc/apparmor.d");
    fs::write(profiles.join("rack-mine"), "profile mine {}\n").unwrap();
    let installed = |name: &str| s.programs.folder(name).exists();
    assert!(s.apparmor.take_away(|n| !installed(n)).unwrap().is_empty());
    s.programs.remove("flint").unwrap();
    assert_eq!(s.apparmor.take_away(|n| !installed(n)).unwrap(), ["flint"]);
    assert!(!p.file.exists() && profiles.join("rack-mine").exists() && s.told().ends_with("--remove rack-flint\n"), "{}", s.told());
}

// AppArmor refuses it, or a file of somebody else's is there: the command stays as it was, and so does the file.
#[test]
fn a_profile_that_is_refused_changes_nothing() {
    let s = system("system-refused");
    let good = s.apparmor.profile("flint", "/opt/x");
    s.apparmor.give(&good).unwrap();
    s.programs.put(record("flint", "0.1.0"), files(&s.programs, "flint", "0.1.0")).unwrap();
    let bad = s.apparmor.profile("flint", "/no-such");
    let e = s.programs.put_after(record("flint", "0.2.0"), files(&s.programs, "flint", "0.2.0"), || s.apparmor.give(&bad)).unwrap_err();
    assert!(e.to_string().contains("a line it does not know"), "{e}");
    assert_eq!(fs::read_to_string(&good.file).unwrap(), good.text);
    assert_eq!(s.programs.look("flint").unwrap().installed.unwrap().folder, "0.1.0");
    fs::write(&good.file, "profile mine {}\n").unwrap();
    assert!(s.apparmor.give(&good).unwrap_err().to_string().contains("rack did not write it"));
    assert_eq!(fs::read_to_string(&good.file).unwrap(), "profile mine {}\n");
}
