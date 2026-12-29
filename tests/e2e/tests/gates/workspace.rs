//! A workspace on the real toolchain, through the CLI: three members that use each other from source,
//! one of them not published and one with a can from the registry, locked, built, tested, checked,
//! verified and run, together and one at a time; an error in one that another uses; and what
//! publishing a member waits for.

use std::fs;
use std::path::Path;
use std::process::Command;

use rack_e2e::*;
use rack_registrytest::{Catalog, Library, Outcome, SyntheticToolchain, digest, fixtures, publish, record};
use rack_schema::{Lock, Status};
use serde_json::Value;

/// Not published: no can of the registry, and nothing in its manifest that publishing needs.
const FLOOR: &str = "//! The lowest level.\n\n/// Its level.\n#[total]\npub fn level() -> u8\n    ensures { result ≡ 7 }\n{\n    7\n}\n\n#[test]\nfn is_seven() {\n    assert!(level() == 7);\n}\n";
/// Uses floor and the can left, whose base is at level 10.
const MID: &str = "//! A level between two others.\n\n/// The lower of two levels.\n#[total]\npub fn level() -> u8 {\n    if floor::level() < left::left() { floor::level() } else { left::left() }\n}\n\n#[test]\nfn is_floors() {\n    assert!(level() == floor::level());\n}\n";
const TOP: &str = "//! Exits with mid's level.\n\n#[total]\nfn main() -> u8 {\n    mid::level()\n}\n\n#[test]\nfn is_mids() {\n    assert!(mid::level() == 7);\n}\n";
/// The members, by folder, each with its name and kind; the folders do not have the names.
const MEMBERS: [(&str, &str, &str); 3] = [("crates/floor", "ws_floor", "lib"), ("crates/mid", "ws_mid", "lib"), ("app", "ws_app", "bin")];

fn names(result: &Value) -> Vec<&str> {
    result["members"].as_array().unwrap_or_else(|| panic!("no members: {result}")).iter().map(|m| text(&m["name"])).collect()
}

/// The source with the members' names for the crates it uses.
fn named(source: &str) -> String {
    source.replace("floor::", "ws_floor::").replace("mid::", "ws_mid::")
}

pub fn a_workspace_builds_from_one_lock() -> Outcome {
    let (rack, archive) = real_toolchain()?;
    let origin = public_origin()?;
    let manifest = manifest_of(&archive);
    let issued = a_minute_ago();
    let toolchain = publish_toolchain(&origin, &manifest, &archive, issued);
    // A toolchain that one of the cans supports, so the catalog lists it, and no place installs.
    let other = SyntheticToolchain::new("0.9.0");
    let other = record(&other.manifest, &other.archive(), Status::Active, issued);
    let libraries = fixtures(&manifest.id, "0.9.0");
    let first = Catalog { sequence: 1, issued, previous: None, toolchains: vec![toolchain, other], cans: publish(Some(&origin), &libraries, issued).unwrap(), files: vec![], before: None, before_cans: None };
    deploy(&origin, &first);
    let site = Site::new("e2e-workspace", &origin);
    let a = site.place("a");
    a.rack(&rack, 0, &["toolchain", "install", &manifest.id]);
    a.rack(&rack, 0, &["toolchain", "default", &manifest.id]);
    let top = a.work().join("ws");
    let cli = |dir: &Path, want: i32, args: &[&str]| a.cli(&rack, dir, want, args);

    // Members made by rack init are listed; two then move to folders of other names.
    fs::create_dir_all(top.join("crates")).unwrap();
    let list = top.join("rack-workspace.toml");
    fs::write(&list, "# My workspace.\nschema = 1\nmembers = []\n").unwrap();
    for (folder, name, kind) in MEMBERS {
        let at = top.join(folder);
        cli(&top, 0, &["init", name, "--kind", kind]);
        fs::rename(top.join(name), &at).unwrap();
        edit(&list, &format!("{name:?}"), &format!("{folder:?}"));
    }
    assert_eq!(fs::read_to_string(&list).unwrap(), "# My workspace.\nschema = 1\nmembers = [\"crates/floor\", \"crates/mid\", \"app\"]\n");
    let (floor, mid, app) = (top.join("crates/floor"), top.join("crates/mid"), top.join("app"));
    for (dir, root, source) in [(&floor, "src/lib.rt", FLOOR), (&mid, "src/lib.rt", MID), (&app, "src/main.rt", TOP)] {
        fs::write(dir.join(root), named(source)).unwrap();
        fs::remove_dir_all(dir.join("specs")).unwrap();
    }
    rack_registrytest::fill_in(&mid);
    for field in ["description", "homepage", "license"] {
        edit(&floor.join("rack.toml"), &format!("{field} = "), &format!("# {field} = "));
    }
    cli(&mid, 0, &["add", "ws_floor@0.1.0"]);
    cli(&mid, 0, &["add", "left@1.0.0"]);
    cli(&app, 0, &["add", "ws_mid@0.1.0"]);

    // One lock, at the top, of the cans that all of them take.
    let locked = cli(&mid, 0, &["lock"]);
    assert_eq!(cans(&locked), ["base@1.0.0", "left@1.0.0"]);
    let lock = fs::read(top.join("rack.lock")).unwrap();
    let folders: Vec<String> = Lock::parse(&lock).unwrap().members.into_iter().map(|m| m.folder).collect();
    assert_eq!(folders, ["app", "crates/floor", "crates/mid"]);
    assert!(!mid.join("rack.lock").exists() && !top.join("MODULE.bazel").exists());
    assert_eq!(names(&cli(&top, 0, &["deps"])), ["ws_floor", "ws_mid", "ws_app"]);

    // All of them from the top, and one from its folder or by its name.
    let built = cli(&top, 0, &["build"]);
    assert!(names(&built) == ["ws_floor", "ws_mid", "ws_app"] && built["proofsChecked"] == true, "{built}");
    assert_eq!(Command::new(a.kept(&top, "out/ws_app")).status().unwrap().code(), Some(7), "the program's exit status, floor's level");
    let tested = cli(&top, 0, &["test"]);
    assert!(tested["passed"] == true && tested["members"][0]["tests"][0] == "ws_floor::is_seven" && tested["members"][2]["tests"][0] == "ws_app::is_mids", "{tested}");
    assert!(a.kept(&top, "reports/test.ws_mid.log").exists());
    assert_eq!(tested["testsNotProved"], serde_json::json!([]), "{tested}");
    // For one, the tests of the member below are no part of it.
    let one = cli(&mid, 0, &["test"]);
    assert!(names(&one) == ["ws_mid"] && one["testsNotProved"] == serde_json::json!(["ws_floor"]), "{one}");
    let ran = a.raw(&rack, &top, &["run", "--member", "ws_app"]);
    assert_eq!(ran.code, 7, "{ran:?}");
    let verified = cli(&mid, 0, &["verify", "--all"]);
    assert_eq!(verified["lockSha256"], digest(&lock).as_str());
    let report = fs::read_to_string(text(&verified["trustReportPath"])).unwrap();
    for part in ["ws_floor 0.1.0, from `crates/floor`", "ws_app 0.1.0, from `app`", "left@1.0.0"] {
        assert!(report.contains(part), "the trust report has no {part}:\n{report}");
    }
    assert!(!report.contains("without its tests"), "{report}");
    let verified = cli(&mid, 0, &["verify"]);
    assert_eq!(verified["testsNotProved"], serde_json::json!(["ws_floor"]), "{verified}");
    let report = fs::read_to_string(text(&verified["trustReportPath"])).unwrap();
    assert!(report.contains("- ws_floor 0.1.0, from `crates/floor`, without its tests\n") && report.contains("- ws_mid 0.1.0, from `crates/mid`\n"), "{report}");
    assert_eq!(names(&cli(&top, 0, &["check"])), ["ws_floor", "ws_mid", "ws_app"]);

    // An edit of one member reaches those that use it, with no new lock, and an error is named by
    // its file from the top.
    let source = floor.join("src/lib.rt");
    let good = fs::read_to_string(&source).unwrap();
    edit(&source, "{\n    7\n}", "{\n    8\n}");
    for command in ["check", "build"] {
        let e = cli(&floor, 6, &[command]);
        assert!(e["code"] == "PROOF_FAILED" && e["details"]["failures"][0]["file"] == "crates/floor/src/lib.rt", "{command}: {e}");
    }
    let e = cli(&top, 6, &["check"]);
    assert_eq!(e["details"]["notChecked"], "ws_mid,ws_app", "{e}");
    let e = cli(&mid, 6, &["build"]);
    assert!(e["code"] == "PROOF_FAILED" && e["details"]["failures"][0]["file"] == "crates/floor/src/lib.rt", "a build above a false contract: {e}");
    // A change that proves, but that mid's test does not hold for.
    fs::write(&source, good.replace('7', "9")).unwrap();
    edit(&mid.join("src/lib.rt"), "level() == ws_floor::level()", "level() == 7");
    cli(&mid, 0, &["check"]);
    let e = cli(&mid, 6, &["test"]);
    let failure = &e["details"]["failures"][0];
    assert!(e["code"] == "TEST_FAILED" && failure["declaredFile"] == "crates/mid/src/lib.rt" && text(&e["details"]["log"]).ends_with("/reports/test.ws_mid.log"), "{e}");
    fs::write(&source, &good).unwrap();
    cli(&mid, 0, &["test"]);

    // mid waits for floor to be published. Then its can is built against floor as the registry has
    // it, whatever the folder holds.
    let out = a.work().join("prepared");
    let prepare = ["can", "prepare", "--out", out.to_str().unwrap()];
    let e = cli(&mid, 8, &prepare);
    assert!(e["details"]["rule"] == "unpublished" && e["details"]["members"] == "ws_floor" && text(&e["message"]).contains("ws_mid depends on ws_floor 0.1.0"), "{e}");
    let mut libraries = libraries;
    libraries.push(Library::new("ws_floor", "0.1.0", &[], good.clone(), &[&manifest.id]));
    let second = Catalog { issued: a_minute_ago(), cans: publish(Some(&origin), &libraries, issued).unwrap(), ..first.next() };
    deploy(&origin, &second);
    edit(&source, "{\n    7\n}", "{\n    8\n}");
    cli(&mid, 0, &prepare);
    let alone = fs::read(out.join("rack.lock")).unwrap();
    assert_eq!(Lock::parse(&alone).unwrap().cans.iter().map(|c| c.name.as_str()).collect::<Vec<_>>(), ["base", "left", "ws_floor"]);
    assert_eq!(fs::read(top.join("rack.lock")).unwrap(), lock, "preparing a member changed the workspace's lock");
    Ok(())
}
