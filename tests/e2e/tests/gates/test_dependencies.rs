//! Cans that only a crate's tests need, on the real toolchain, through the CLI: in the crate's own project they are locked, given to its tests
//! and to nothing else of it; and whoever uses the published crate locks, fetches and proves none of them, which it shows by their being
//! gone from the registry. Whoever installs a published program is spared the cans of its tests too.

use std::fs;

use rack_e2e::*;
use rack_registrytest::{Catalog, Library, Outcome, publish};
use rack_schema::names::can_leave_tests_out;

/// A library whose tests alone use the can gauge.
const TESTED: &str = "//! A level, which its tests measure with gauge.\n\n/// The level.\n#[total]\npub fn level() -> u8 {\n    7\n}\n\n#[test]\nfn is_what_gauge_says() {\n    assert!(level() == gauge::seven());\n}\n";
const GAUGE: &str = "//! What a level should be.\n\n/// Seven.\n#[total]\npub fn seven() -> u8\n    ensures { result ≡ 7 }\n{\n    7\n}\n";
const USER: &str = "//! Exits with tested's level.\n\n#[total]\nfn main() -> u8 {\n    tested::level()\n}\n";
/// A program that ends with tested's level, and whose tests alone use gauge.
const RUNNER: &str = "//! Ends with tested's level.\n\n#[total]\nfn main() -> u8 {\n    tested::level()\n}\n\n#[test]\nfn is_what_gauge_says() {\n    assert!(tested::level() == gauge::seven());\n}\n";

/// The text of a file in an archive of the toolchain, or none.
fn rules(archive: &[u8], id: &str) -> String {
    let at = format!("{}{id}/rattle/bazel/rules.bzl", rack_schema::TOOLCHAIN_ARCHIVE_TOP_PREFIX);
    let data = rack_transport::read_member(archive, &at, 1 << 20).expect("the toolchain's archive").expect("the toolchain's rules");
    String::from_utf8(data).expect("the rules are text")
}

pub fn cans_of_the_tests_are_spared_to_a_user() -> Outcome {
    let (rack, archive) = real_toolchain()?;
    let manifest = manifest_of(&archive);
    if !can_leave_tests_out(&rules(&archive, &manifest.id)) {
        return Err(format!("needs a toolchain that can leave a crate's tests out, and {} cannot", manifest.id));
    }
    let origin = public_origin()?;
    let issued = a_minute_ago();
    let toolchain = publish_toolchain(&origin, &manifest, &archive, issued);
    let on = [manifest.id.as_str()];
    let gauge = Library::new("gauge", "1.0.0", &[], GAUGE.into(), &on);
    let mut tested = Library::new("tested", "1.0.0", &[], TESTED.into(), &on);
    tested.test_deps.insert("gauge".into(), "1.0.0".into());
    let mut runner = Library::new("runner", "1.0.0", &[("tested", "1.0.0")], RUNNER.into(), &on).as_program(Default::default());
    runner.test_deps.insert("gauge".into(), "1.0.0".into());
    let records = publish(Some(&origin), &[gauge, tested, runner], issued).unwrap();
    let of_gauge = records[0].archive.url.clone();
    deploy(&origin, &Catalog { sequence: 1, issued, previous: None, toolchains: vec![toolchain], cans: records, files: vec![], before: None, before_cans: None });
    let site = Site::new("e2e-test-dependencies", &origin);
    let a = site.place("a");
    a.rack(&rack, 0, &["toolchain", "install", &manifest.id]);
    a.rack(&rack, 0, &["toolchain", "default", &manifest.id]);
    let project = |name: &str, kind: &str, root: &str, source: &str| {
        a.cli(&rack, &a.work(), 0, &["init", name, "--kind", kind]);
        let dir = a.work().join(name);
        fs::write(dir.join(root), source).unwrap();
        if kind == "lib" {
            fs::remove_dir_all(dir.join("specs")).unwrap();
        }
        dir
    };

    // The author's own project: the tests have the can.
    let mine = project("mine", "lib", "src/lib.rt", TESTED);
    a.cli(&rack, &mine, 0, &["add", "--test", "gauge@1.0.0"]);
    assert_eq!(cans(&a.cli(&rack, &mine, 0, &["lock"])), ["gauge@1.0.0"]);
    assert_eq!(a.cli(&rack, &mine, 0, &["deps"])["cans"][0]["label"], "test");
    a.cli(&rack, &mine, 0, &["check"]);
    let ran = a.cli(&rack, &mine, 0, &["test"]);
    assert!(ran["passed"] == true && ran["tests"][0] == "mine::is_what_gauge_says", "{ran}");
    // The crate itself has not, where it would build with the can among its own.
    let source = mine.join("src/lib.rt");
    edit(&source, "{\n    7\n}", "{\n    gauge::seven()\n}");
    let e = a.cli(&rack, &mine, 6, &["build"]);
    assert!(e["code"] == "BUILD_FAILED" && e["details"]["failures"][0]["file"] == "src/lib.rt" && text(&e["details"]["failures"][0]["message"]) == "nothing named `gauge` is in scope", "{e}");
    a.cli(&rack, &mine, 0, &["remove", "gauge"]);
    a.cli(&rack, &mine, 0, &["add", "gauge@1.0.0"]);
    a.cli(&rack, &mine, 0, &["lock"]);
    a.cli(&rack, &mine, 0, &["build"]);

    // Somebody else's project, with the can of the tests nowhere to be had.
    origin.remove(&of_gauge);
    let b = site.place("b");
    b.rack(&rack, 0, &["toolchain", "install", &manifest.id]);
    b.rack(&rack, 0, &["toolchain", "default", &manifest.id]);
    b.cli(&rack, &b.work(), 0, &["init", "user", "--kind", "bin"]);
    let user = b.work().join("user");
    fs::write(user.join("src/main.rt"), USER).unwrap();
    b.cli(&rack, &user, 0, &["add", "tested@1.0.0"]);
    assert_eq!(cans(&b.cli(&rack, &user, 0, &["lock"])), ["tested@1.0.0"]);
    b.cli(&rack, &user, 0, &["fetch"]);
    let built = b.cli(&rack, &user, 0, &["build"]);
    assert_eq!(built["proofsChecked"], true, "{built}");
    b.cli(&rack, &user, 0, &["check"]);
    b.cli(&rack, &user, 0, &["verify"]);
    assert_eq!(b.raw(&rack, &user, &["run"]).code, 7, "tested's level");

    // A program whose own tests need the can, which is still nowhere to be had: as it is, and with every proof checked anew.
    for how in [&["install", "runner"][..], &["install", "runner", "--verify", "--force"]] {
        let installed = b.cli(&rack, &b.work(), 0, how);
        assert!(installed["installed"] == true && installed["proofsChecked"] == true, "{installed}");
        let status = std::process::Command::new(text(&installed["command"])).env_clear().status().unwrap();
        assert_eq!(status.code(), Some(7), "tested's level, from the installed program");
    }
    Ok(())
}
