//! rack's own life on a fresh host, over HTTPS with a synthetic toolchain: it sets itself up, a command
//! starts the background check, a later one in a terminal tells the newer release, rack replaces
//! itself by it, and it removes itself.

use std::time::{Duration, Instant};

use rack_e2e::*;
use rack_registrytest::{Catalog, Outcome, ReleaseLine, SyntheticToolchain, digest, serve_promotions, stand_in};

pub fn rack_updates_itself_over_https() -> Outcome {
    let rack = rack_under_test()?;
    let origin = public_origin()?;
    let (version, toolchain) = (rack_version(), SyntheticToolchain::new("0.1.0"));
    let issued = a_minute_ago();
    let record = publish_toolchain(&origin, &toolchain.manifest, &toolchain.archive(), issued);
    let catalog = Catalog { sequence: 1, issued, previous: None, toolchains: vec![record], cans: vec![], files: vec![], before: None, before_cans: None };
    deploy(&origin, &catalog);
    let line = ReleaseLine::new();
    line.publish(&origin, "999.0.0", stand_in("999.0.0"));
    let site = Site::new("e2e-updates", &origin);
    let a = site.place("a");
    let state = a.home.join("cache/rattlerack/self-update.json");

    // A toolchain that is published is given to nobody before it is promoted, and the promoted one is the default.
    let refused = a.rack(&rack, 4, &["setup"]);
    assert!(refused["code"] == "NETWORK" && text(&refused["message"]).contains("the registry serves no promotion list"), "{refused}");
    serve_promotions(&origin, &catalog.promotions(&[(rack_schema::LINUX_X86_64, "0.1.0", &version)]));
    let done = a.rack(&rack, 0, &["setup"]);
    let installed = a.home.join("data/rattlerack/bin/rack");
    assert!(done["program"] == installed.to_str().unwrap() && done["toolchain"] == "0.1.0", "setup: {done}");
    assert_eq!(file_sha256(&installed), file_sha256(&rack), "setup installed another executable");
    let shell = std::process::Command::new("/bin/sh").args(["-c", ". \"$HOME/.profile\"; command -v rack"]).env_clear().env("HOME", &a.home).env("PATH", "/usr/bin:/bin").output().unwrap();
    assert_eq!(String::from_utf8_lossy(&shell.stdout).trim(), installed.to_str().unwrap());

    // The daily check: the command returns with it marked started, and the check ends on its own.
    let list = ["toolchain", "list"];
    assert_eq!(a.command(&installed, &a.home, &list).output().unwrap().status.code(), Some(0));
    assert!(!state.exists(), "a check started though it is turned off");
    let command = |program: &std::path::Path, args: &[&str]| {
        let mut c = a.command(program, &a.home, args);
        c.env("RACK_SELF_UPDATE_CHECK", "on");
        c
    };
    assert_eq!(command(&installed, &list).output().unwrap().status.code(), Some(0));
    let found = || serde_json::from_slice::<serde_json::Value>(&std::fs::read(&state).expect("a check was marked started")).unwrap();
    assert!(found()["checkedAt"].as_u64().unwrap() > 0);
    let started = Instant::now();
    while found()["latest"] != "999.0.0" {
        assert!(started.elapsed() < Duration::from_secs(30), "the check recorded {}; its log: {:?}", found(), std::fs::read_to_string(a.home.join("cache/rattlerack/self-update.log")));
        std::thread::sleep(Duration::from_millis(50));
    }

    // In a terminal, the next command tells it.
    let typed = format!("{} toolchain list", installed.display());
    let told = command(std::path::Path::new("/usr/bin/script"), &["-qec", &typed, "/dev/null"]).output().unwrap();
    let told = String::from_utf8_lossy(&told.stdout).into_owned();
    assert!(told.contains(&format!("rack 999.0.0 is available (this is {version}): run `rack self update` to update")), "{told}");

    // An archive other than the signed manifest's is refused, and the release itself installed.
    let archive = ReleaseLine::archive(stand_in("999.0.0"));
    origin.put(&ReleaseLine::archive_url("999.0.0"), vec![0; archive.len()]);
    let refused = a.rack(&installed, 4, &["self", "update"]);
    assert!(refused["code"] == "INTEGRITY" && text(&refused["message"]).contains("rack 999.0.0 was refused"), "{refused}");
    assert_eq!(file_sha256(&installed), file_sha256(&rack), "a refused release was installed");
    origin.put(&ReleaseLine::archive_url("999.0.0"), archive);
    let updated = a.rack(&installed, 0, &["self", "update"]);
    assert!(updated["from"] == version && updated["to"] == "999.0.0", "{updated}");
    assert_eq!(file_sha256(&installed), digest(&stand_in("999.0.0")));

    a.rack(&rack, 0, &["self", "uninstall", "--yes"]);
    for folder in ["data", "cache", "config"] {
        assert_eq!(std::fs::read_dir(a.home.join(folder)).unwrap().count(), 0, "{folder} holds something of rack's");
    }
    assert_eq!(std::fs::read_to_string(a.home.join(".profile")).unwrap(), "");
    Ok(())
}
