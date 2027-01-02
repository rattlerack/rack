//! Cans whose versions have more than three numbers, on the real toolchain, through the CLI: a pre-release and one with build metadata are found,
//! added, locked, proved and built. rack selects the versions by the rule of Semantic Versioning and a build refuses another graph of Bazel's, so
//! the build shows that the two order them alike.

use std::fs;

use rack_e2e::*;
use rack_registrytest::{Catalog, Library, Outcome, publish};

/// A library whose level is this number, proved.
fn level(n: u8) -> String {
    format!("//! A level.\n\n/// The level.\n#[total]\npub fn level() -> u8\n    ensures {{ result ≡ {n} }}\n{{\n    {n}\n}}\n")
}

/// One that has the level of wire.
const USES: &str = "//! wire's level.\n\n/// The level.\n#[total]\npub fn level() -> u8 {\n    wire::level()\n}\n";
/// A program that ends with the level that wire has here, once it has seen that uses has the same and that zlib is there.
const MAIN: &str = "//! Ends with two levels.\n\n#[total]\nfn main() -> u8 {\n    if uses::level() == wire::level() { if zlib::level() == 9 { wire::level() } else { 1 } } else { 2 }\n}\n";

pub fn a_pre_release_is_added_locked_and_built() -> Outcome {
    let (rack, archive) = real_toolchain()?;
    let manifest = manifest_of(&archive);
    let origin = public_origin()?;
    let issued = a_minute_ago();
    let toolchain = publish_toolchain(&origin, &manifest, &archive, issued);
    let on = [manifest.id.as_str()];
    let lib = |name: &str, version: &str, deps: &[(&str, &str)], source: String| Library::new(name, version, deps, source, &on);
    // As text 9 is after 23, and rc.1 is of other numbers.
    let cans = [
        lib("wire", "0.1.0-preview.9", &[], level(9)),
        lib("wire", "0.1.0-preview.23", &[], level(23)),
        lib("wire", "0.2.0-rc.1", &[], level(21)),
        lib("uses", "1.0.0", &[("wire", "0.1.0-preview.9")], USES.into()),
        lib("asks", "1.0.0", &[("wire", "0.2.0-rc.1")], USES.into()),
        lib("zlib", "1.1.23+zlib.1.3.1", &[], level(9)),
    ];
    let records = publish(Some(&origin), &cans, issued).unwrap();
    deploy(&origin, &Catalog { sequence: 1, issued, previous: None, toolchains: vec![toolchain], cans: records, files: vec![], before: None, before_cans: None });
    let site = Site::new("e2e-pre-releases", &origin);
    let a = site.place("a");
    a.rack(&rack, 0, &["toolchain", "install", &manifest.id]);
    a.rack(&rack, 0, &["toolchain", "default", &manifest.id]);
    assert_eq!(a.rack(&rack, 0, &["info", "wire"])["version"], "0.2.0-rc.1", "the newest, where no release is");

    a.cli(&rack, &a.work(), 0, &["init", "app", "--kind", "bin"]);
    let app = a.work().join("app");
    fs::write(app.join("src/main.rt"), MAIN).unwrap();
    a.cli(&rack, &app, 0, &["add", "uses@1.0.0", "wire@0.1.0-preview.23", "zlib@1.1.23"]);
    let locked = a.cli(&rack, &app, 0, &["lock"]);
    assert_eq!(cans_of(&locked), ["uses@1.0.0", "wire@0.1.0-preview.23", "zlib@1.1.23+zlib.1.3.1"]);
    let built = a.cli(&rack, &app, 0, &["build"]);
    assert_eq!(built["proofsChecked"], true, "{built}");
    assert_eq!(a.raw(&rack, &app, &["run"]).code, 23);

    // One of other numbers, which uses does not name: Cargo finds no version for both, and says so.
    let before = fs::read(app.join("rack.lock")).unwrap();
    a.cli(&rack, &app, 0, &["add", "asks@1.0.0"]);
    let e = a.cli(&rack, &app, 5, &["lock"]);
    assert!(e["code"] == "RESOLUTION" && text(&e["message"]).contains("asks@1.0.0 asks for wire@0.2.0-rc.1, a pre-release, and"), "{e}");
    assert_eq!(fs::read(app.join("rack.lock")).unwrap(), before);
    Ok(())
}

fn cans_of(result: &serde_json::Value) -> Vec<String> {
    rack_e2e::cans(result)
}
