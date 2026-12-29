//! What a consumer does before building anything, which needs no sandbox: a rack that embeds the
//! fixture registry's root, and its discovery and toolchain commands over HTTPS with a synthetic toolchain.

use rack_e2e::*;
use rack_registrytest::{Catalog, ORIGIN, Outcome, REGISTRY_ID, RELEASES, SyntheticToolchain, digest, fixtures, key, publish, serve_envelopes};

/// The executable embeds the fixture registry's origin, id and key and the fixture release line, which its
/// doctor names, and
/// reports the version version.txt holds.
pub fn embeds_the_fixture_root() -> Outcome {
    let rack = rack_under_test()?;
    let home = rack_registrytest::Home::new("e2e-root");
    let run = |args: &[&str]| -> Ran { std::process::Command::new(&rack).args(args).env_clear().env("HOME", home.path()).env("PATH", "/usr/bin:/bin").env("RACK_SELF_UPDATE_CHECK", "off").output().unwrap().into() };
    let version = run(&["--version"]);
    assert_eq!((version.code, version.stdout), (0, format!("rack {}\n", rack_version())));
    let doctor = run(&["doctor"]);
    let trust = doctor.stdout.lines().find(|l| l.starts_with("trust-state")).unwrap_or_else(|| panic!("the doctor names no trust state: {doctor:?}"));
    let root = format!("registry {REGISTRY_ID} at {ORIGIN}, key {}, can review optional;", digest(&key().verifying_key().to_bytes()));
    assert!(trust.contains(&root), "{trust:?} does not name {root:?}");
    let line = doctor.stdout.lines().find(|l| l.starts_with("release-line")).unwrap_or_else(|| panic!("the doctor names no release line: {doctor:?}"));
    assert!(line.contains(&format!("the nightly channel of {RELEASES} (staging; 3 release roots, 3 charter roots)")), "{line:?}");
    Ok(())
}

/// The signed catalog searched and read, and a toolchain installed, chosen, listed and removed,
/// through the public names over HTTPS; a catalog another key signed is refused.
pub fn consumer_over_https() -> Outcome {
    let rack = rack_under_test()?;
    let mut origin = public_origin()?;
    let issued = a_minute_ago();
    let toolchains: Vec<SyntheticToolchain> = ["0.1.0", "0.2.0"].iter().map(|id| SyntheticToolchain::new(id)).collect();
    let records: Vec<_> = toolchains.iter().map(|s| publish_toolchain(&origin, &s.manifest, &s.archive(), issued)).collect();
    let cans = publish(Some(&origin), &fixtures("0.1.0", "0.2.0"), issued).unwrap();
    let catalog = Catalog { sequence: 1, issued, previous: None, toolchains: records.clone(), cans, files: vec![], before: None, before_cans: None };
    deploy(&origin, &catalog);
    let site = Site::new("e2e-consumer", &origin);
    let a = site.place("a");

    let found = a.rack(&rack, 0, &["search", "base"]);
    assert!(found["cans"].as_array().unwrap().iter().any(|p| p["name"] == "base"), "search: {found}");
    let info = a.rack(&rack, 0, &["info", "base", "--version", "1.1.0"]);
    assert!(info["version"] == "1.1.0" && info["state"] == "active", "info: {info}");
    assert_eq!(a.rack(&rack, 5, &["info", "phantom"])["code"], "RESOLUTION");

    for r in &records {
        let installed = a.rack(&rack, 0, &["toolchain", "install", &r.id]);
        assert!(installed["installed"] == true && installed["sha256"] == r.archive.sha256.as_str(), "install: {installed}");
    }
    a.rack(&rack, 0, &["toolchain", "default", "0.1.0"]);
    assert_eq!(a.rack(&rack, 2, &["toolchain", "remove", "0.1.0"])["code"], "INVALID_ARGUMENT", "the default toolchain was removed");
    a.rack(&rack, 0, &["toolchain", "remove", "0.2.0"]);
    // Offline, the installed toolchain is still there; online, a registry that is down is a failure.
    origin.server.stop();
    let list = a.rack(&rack, 0, &["--offline", "toolchain", "list"]);
    let installed = list["installed"].as_array().unwrap();
    assert!(installed.len() == 1 && installed[0]["id"] == "0.1.0" && installed[0]["default"] == true, "list: {list}");
    assert_eq!(a.rack(&rack, 4, &["search", "base"])["code"], "NETWORK");
    origin.server.resume().unwrap();

    // The next catalog with its signature changed is refused, and the trusted one stands.
    let next = catalog.next();
    let mut forged = rack_schema::Envelope::parse(&next.envelope()).unwrap();
    forged.signature[0] ^= 1;
    serve_envelopes(&origin, 2, rack_schema::canonical(&forged.value()).unwrap(), next.platforms_envelope(), next.cans_envelope());
    assert_eq!(a.rack(&rack, 4, &["search", "base"])["code"], "SIGNATURE");
    deploy(&origin, &next);
    a.rack(&rack, 0, &["search", "base"]);
    Ok(())
}
