//! How root has the person behind sudo build: here as that person, who is the one that runs the test.

use std::ffi::OsString;
use std::path::Path;

use super::*;

#[test]
fn the_persons_rack_gets_their_home_and_session_and_nothing_of_roots() {
    // SAFETY: getuid has no preconditions and cannot fail.
    let own = person(unsafe { libc::getuid() }).unwrap();
    assert!(own.home.is_absolute() && !own.name.is_empty(), "{own:?}");
    assert_eq!(person(u32::MAX - 7).unwrap_err().code, Code::InvalidArgument);
    let roots = |name: &str| match name {
        "PATH" => Some(OsString::from("/usr/bin:/bin")),
        "HOME" => Some("/root".into()),
        "SUDO_USER" | "XDG_DATA_HOME" | "LD_PRELOAD" => Some("roots".into()),
        _ => None,
    };
    let c = as_person(Path::new("/usr/bin/env"), &own, &roots, &["install".into(), "--hand-over".into()]);
    let env: std::collections::BTreeMap<_, _> = c.get_envs().map(|(k, v)| (k.to_str().unwrap().to_string(), v.map(|v| v.to_os_string()))).collect();
    assert_eq!(env["HOME"].as_ref().unwrap(), own.home.as_os_str());
    assert_eq!(env["PATH"].as_ref().unwrap(), "/usr/bin:/bin");
    assert!(!["SUDO_USER", "XDG_DATA_HOME", "LD_PRELOAD"].iter().any(|name| env.contains_key(*name)), "{env:?}");
    assert_eq!(c.get_args().collect::<Vec<_>>(), ["install", "--hand-over"]);
}

// root runs its rack: one in a folder that others can write to is refused, with what to do.
#[test]
fn a_rack_that_others_can_change_is_none_for_root() {
    use std::os::unix::fs::PermissionsExt;
    let home = rack_registrytest::Home::new("cli-own-rack");
    let rack = home.path().join("rack");
    std::fs::write(&rack, "").unwrap();
    std::fs::set_permissions(home.path(), std::fs::Permissions::from_mode(0o777)).unwrap();
    let e = check_own(&Ok(rack.clone())).unwrap_err();
    assert!(e.to_string().contains("others could change it") && e.hinted().unwrap().contains("sudo install -m 755"), "{e} {:?}", e.hinted());
    std::fs::set_permissions(home.path(), std::fs::Permissions::from_mode(0o755)).unwrap();
    std::fs::set_permissions(&rack, std::fs::Permissions::from_mode(0o755)).unwrap();
    assert_eq!(check_own(&Ok(rack.clone())).unwrap(), std::fs::canonicalize(&rack).unwrap());
}
