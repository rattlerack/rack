use std::fs;
use std::path::{Path, PathBuf};

use rack_failure::Code;

use crate::SCOPED;
use crate::cgroup::{cap_from, check_delegated, has_scope, needs_scope, scoped};

#[test]
fn test_a_scope_is_started_only_by_a_rack_that_has_none_and_can_and_only_once() {
    for (alone, tried, bus, starts) in [(false, false, true, true), (true, false, true, false), (false, true, true, false), (false, false, false, false)] {
        assert_eq!(needs_scope(alone, tried, bus), starts, "alone {alone}, tried {tried}, bus {bus}");
    }
}

#[test]
fn test_the_scope_starts_the_same_rack_with_the_same_arguments() {
    let args = ["run", "--", "--scope", "a b"].map(String::from);
    let c = scoped(Path::new("/opt/rack/rack"), &args);
    assert_eq!(c.get_program(), "systemd-run");
    assert_eq!(c.get_args().collect::<Vec<_>>(), ["--user", "--scope", "--quiet", "-p", "Delegate=yes", "--", "/opt/rack/rack", "run", "--", "--scope", "a b"]);
    assert_eq!(c.get_envs().collect::<Vec<_>>(), [(SCOPED.as_ref(), Some("1".as_ref()))]);
}

#[test]
fn test_a_folder_that_is_no_cgroup_hierarchy_is_no_scope() {
    assert!(!has_scope(Path::new("/proc"), Path::new("/proc/self/cgroup"), std::process::id()));
    assert!(!has_scope(Path::new("/sys/fs/cgroup"), Path::new("/nowhere"), std::process::id()));
}

/// An empty folder of this user's, for one test.
fn folder(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("rack-cgroup-{name}-{}", std::process::id()));
    fs::create_dir(&dir).unwrap();
    dir
}

// A cgroup of this user's that lacks a controller is refused, naming the one it lacks.
#[test]
fn test_a_missing_controller_is_named() {
    let dir = folder("controllers");
    for file in ["cgroup.procs", "cgroup.subtree_control"] {
        fs::write(dir.join(file), "").unwrap();
    }
    let check = |controllers: &str| {
        fs::write(dir.join("cgroup.controllers"), controllers).unwrap();
        check_delegated(&dir)
    };
    let whole = check("cpuset cpu io memory pids\n");
    let without: Vec<_> = [("cpu", "memory pids\n"), ("memory", "cpu pids\n"), ("pids", "cpu memory\n")].map(|(c, rest)| (c, check(rest))).into();
    fs::remove_dir_all(&dir).unwrap();
    whole.unwrap();
    for (controller, got) in without {
        let e = got.expect_err(controller);
        assert!(e.code == Code::UnsupportedHost && e.to_string().contains(&format!("lacks the {controller} controllers")), "{controller}: {e}");
    }
}

// The least limit of a cgroup and those above it binds it. The hierarchy's root has none, and neither has a cgroup
// without the controller. What cannot be read as a limit is an error, not no limit.
#[test]
fn test_the_least_limit_above_a_cgroup_is_its_cap() {
    let mount = folder("cap");
    let own = mount.join("user.slice/rack.scope");
    fs::create_dir_all(&own).unwrap();
    let cap = |above: Option<&str>, at: Option<&str>| {
        for (dir, says) in [(mount.join("user.slice"), above), (own.clone(), at)] {
            let _ = fs::remove_file(dir.join("memory.max"));
            if let Some(says) = says {
                fs::write(dir.join("memory.max"), format!("{says}\n")).unwrap();
            }
        }
        cap_from(&mount, &own)
    };
    let found = [(None, None), (Some("max"), Some("max")), (Some("max"), Some("4096")), (Some("4096"), Some("max")), (Some("4096"), Some("8192")), (Some("8192"), None)].map(|(above, at)| cap(above, at).unwrap());
    let bad = cap(None, Some("much"));
    fs::remove_dir_all(&mount).unwrap();
    assert_eq!(found, [None, None, Some(4096), Some(4096), Some(4096), Some(8192)]);
    assert!(bad.unwrap_err().to_string().contains("rack.scope/memory.max holds no limit"));
}

// Without a scope of its own rack says how to get one: a minimal Debian has no user bus until
// dbus-user-session is installed, however its user logs in.
#[test]
fn test_a_host_that_gives_no_scope_is_told_how_to_get_one() {
    let dir = folder("scope");
    let got = check_delegated(&dir);
    fs::remove_dir_all(&dir).unwrap();
    let e = got.unwrap_err();
    assert!(e.code == Code::UnsupportedHost && ["dbus-user-session", "login", "systemctl --user start dbus.socket", "systemd-run"].iter().all(|w| e.to_string().contains(w)), "{e}");
}
