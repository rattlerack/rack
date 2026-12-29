//! A registry that nobody has signed for a year (S03), on the real toolchain: its catalog is accepted, and
//! a program is locked, built, tested, verified and run on it, online and offline. Each command says
//! once how old the catalog is, and doctor shows it as a warning.

use rack_e2e::*;
use rack_registrytest::{Catalog, Outcome};
use rack_schema::Time;

const OLD: &str = "warning: catalog 1 is 365 days old";

pub fn a_year_old_catalog_stops_nothing() -> Outcome {
    let (rack, archive) = real_toolchain()?;
    let origin = public_origin()?;
    let manifest = manifest_of(&archive);
    let issued = Time::now().add(-365 * 24 * 60 * 60 - 60);
    let toolchain = publish_toolchain(&origin, &manifest, &archive, issued);
    deploy(&origin, &Catalog { sequence: 1, issued, previous: None, toolchains: vec![toolchain], cans: vec![], files: vec![], before: None, before_cans: None });
    let site = Site::new("e2e-old-catalog", &origin);
    let a = site.place("a");
    a.rack(&rack, 0, &["toolchain", "install", &manifest.id]);
    a.rack(&rack, 0, &["toolchain", "default", &manifest.id]);
    let work = a.work();
    a.cli(&rack, &work, 0, &["init", "demo", "--kind", "bin"]);
    let demo = work.join("demo");
    for args in [
        &["lock"][..],
        &["fetch"],
        &["build"],
        &["test"],
        &["verify"],
        &["run"],
        &["--offline", "build"],
        &["--offline", "test"],
        &["--offline", "verify"],
        &["--offline", "run"],
    ] {
        let ran = a.raw(&rack, &demo, args);
        assert!(ran.code == 0 && ran.stderr.matches(OLD).count() == 1, "rack {args:?} on a catalog a year old: {ran:?}");
    }
    let doctor = a.raw(&rack, &demo, &["doctor"]);
    let trust = doctor.stdout.lines().find(|l| l.starts_with("trust-state")).unwrap_or_else(|| panic!("doctor names no trust state: {doctor:?}"));
    assert!(trust.split_whitespace().nth(1) == Some("warning") && trust.contains("365 days old"), "{trust}");
    Ok(())
}
