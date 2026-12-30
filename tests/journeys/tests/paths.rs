//! The paths a person gives on the command line: a relative one is read against the current folder, and
//! one that cannot be used is refused by its option's name.

use std::fs;
use std::path::Path;
use std::process::Command;

use rack_journeys::World;
use rack_registrytest::{ORIGIN, REGISTRY_ID, RELEASES, SyntheticToolchain, key, platform_record, record};
use rack_schema::{Review, Status};

fn git(dir: &Path, args: &[&str]) {
    let out = Command::new("git")
        .arg("-C")
        .arg(dir)
        .args(["-c", "user.name=rack test", "-c", "user.email=test@rattlerack.test", "-c", "commit.gpgsign=false"])
        .args(args)
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .output()
        .unwrap();
    assert!(out.status.success(), "git {args:?}: {}", String::from_utf8_lossy(&out.stderr));
}

/// Runs rack with --json in the world's folder `dir`, checks its exit status, and returns its answer.
#[track_caller]
fn answer(w: &World, dir: &str, want: i32, args: &[&str]) -> serde_json::Value {
    // An empty TMPDIR is as one that is not set.
    let e = w.rack(dir, &[&["--json"], args].concat()).env("TMPDIR", Some("")).terminals(false, false, false).run();
    assert_eq!(e.code, want, "{args:?}: {} {}", e.stdout, e.stderr);
    serde_json::from_str(e.stdout.lines().last().unwrap()).unwrap()
}

/// A world with a maintainer's registry in `registry`, and `frames` 0.1.0 prepared, committed and listed in
/// `index`; every path on the way is given relative to the folder the command runs in.
fn maintained(name: &str) -> World {
    let w = World::new(env!("CARGO_BIN_EXE_rack-on-a-world"), name);
    let public = rack_schema::base64::encode(&key().verifying_key().to_bytes());
    answer(&w, "", 0, &["registry", "init", "--repo", "registry", "--registry-id", REGISTRY_ID, "--origin", ORIGIN, "--release-registry", RELEASES, "--public-key", &public, "--review", "required"]);
    let toolchain = SyntheticToolchain::new("0.1.0");
    let rec = record(&toolchain.manifest, &toolchain.archive(), Status::Active, w.issued);
    fs::write(w.at("toolchain.json"), rack_schema::canonical(&rec.value()).unwrap()).unwrap();
    answer(&w, "", 0, &["registry", "add-toolchain", "--repo", "registry", "--record", "toolchain.json"]);
    let file = platform_record(&toolchain.manifest, &toolchain.archive(), rack_schema::LINUX_X86_64, w.issued);
    fs::write(w.at("platform.json"), rack_schema::canonical(&file.value()).unwrap()).unwrap();
    answer(&w, "", 0, &["registry", "add-platform", "--repo", "registry", "--record", "platform.json"]);

    answer(&w, "frames", 0, &["lock"]);
    let frames = w.at("frames");
    git(&frames, &["init", "-q", "-b", "main"]);
    git(&frames, &["remote", "add", "origin", "https://github.com/alice/frames"]);
    git(&frames, &["add", "-A"]);
    git(&frames, &["commit", "-q", "-m", "frames"]);
    answer(&w, "frames", 0, &["can", "prepare", "--out", "../prepared"]);
    fs::create_dir_all(w.at("index/cans")).unwrap();
    let table = fs::read_to_string(w.at("prepared/version.toml")).unwrap();
    fs::write(w.at("index/cans/frames.toml"), format!("schema = 1\nowner = \"alice\"\nowner-id = 11\n\n{table}")).unwrap();
    w
}

/// The version `maintained` lists, as the options of a command that reviews it.
fn version(w: &World) -> String {
    let table = fs::read_to_string(w.at("prepared/version.toml")).unwrap();
    table.lines().find_map(|l| l.strip_prefix("version = \"")).unwrap().trim_end_matches('"').to_string()
}

// The first cans' publish failed with INTERNAL, given `--out out/build`: the sandbox takes only
// absolute folders.
#[test]
fn a_registry_build_writes_to_a_relative_out_in_the_folder_it_runs_in() {
    let w = maintained("relative-out");
    fs::create_dir(w.at("work")).unwrap();
    let v = version(&w);
    let built = answer(
        &w,
        "work",
        0,
        &["registry", "build", "--repo", "../registry", "--index", "../index", "--name", "frames", "--version", &v, "--source", "../frames", "--toolchain", "0.1.0", "--out", "out/build"],
    );
    let out = w.at("work/out/build");
    assert_eq!(built["result"]["out"], out.to_str().unwrap());
    assert!(rack_publish::read_built(&out).unwrap().parsed.test.is_none(), "a build runs no tests");
    let tested = answer(&w, "work", 0, &["registry", "test", "--repo", "../registry", "--index", "../index", "--source", "../frames", "--build", "out/build"]);
    assert_eq!(tested["result"]["out"], out.to_str().unwrap());
    let b = rack_publish::read_built(&out).unwrap();
    assert!(b.parsed.test.is_some(), "the tests' run is not in the report");
    assert_eq!((b.record.name.as_str(), b.record.version.as_str()), ("frames", v.as_str()));
    assert!(out.join("evidence").is_dir(), "no evidence in {}", out.display());
}

// The registry's builds and tests of a can have the limits that its own commands name, and so has what shows a person beforehand that the registry
// will take it. A person's build of the same can has none.
#[test]
fn the_registrys_commands_name_its_limits() {
    let w = maintained("registry-limits");
    let v = version(&w);
    let asked = |dir: &str, args: &[&str]| -> Vec<String> {
        let _ = fs::remove_file(w.at(rack_journeys::LIMITS));
        answer(&w, dir, 0, args);
        fs::read_to_string(w.at(rack_journeys::LIMITS)).unwrap().lines().map(String::from).collect()
    };
    let build = ["registry", "build", "--repo", "registry", "--index", "index", "--name", "frames", "--version", &v, "--source", "frames", "--toolchain", "0.1.0", "--out", "out"];
    let test = ["registry", "test", "--repo", "registry", "--index", "index", "--source", "frames", "--build", "out"];
    for ran in [asked("frames", &["can", "prepare", "--out", "../again"]), asked("", &build), asked("", &test)] {
        // The memory and the scratch may be less, where these tests have less.
        let held = |l: &String| ["memory_bytes: Some(", "pids: Some(1024)", "cpus: Some(12)", "scratch_bytes: Some(", "file_bytes: Some(10737418240)", "output_bytes: Some(67108864)", "timeout: Some(14400s)", "test_time: Some(60s)"].iter().all(|says| l.contains(says));
        assert!(!ran.is_empty() && ran.iter().all(held), "{ran:?}");
    }
    for command in [&["build"][..], &["test"], &["verify"], &["check"]] {
        let ran = asked("frames", command);
        assert!(!ran.is_empty() && ran.iter().all(|l| ["cpus: None", "scratch_bytes: None", "file_bytes: None", "output_bytes: None", "timeout: None", "test_time: None"].iter().all(|says| l.contains(says))), "{command:?}: {ran:?}");
    }
}

// What the path is wrong for: one that is empty, one below a file, which can be neither read nor made, and
// one that is something else.
#[test]
fn a_path_that_cannot_be_used_is_refused_by_its_options_name() {
    let w = maintained("bad-paths");
    let v = version(&w);
    fs::write(w.at("file"), "x").unwrap();
    fs::write(w.at("frames/file"), "x").unwrap();
    fs::create_dir(w.at("empty")).unwrap();
    answer(&w, "", 0, &["registry", "snapshot", "--repo", "registry", "--sequence", "1", "--out", "snapshot"]);
    fs::write(w.at("signing.key"), key().to_bytes()).unwrap();
    fs::set_permissions(w.at("signing.key"), std::os::unix::fs::PermissionsExt::from_mode(0o600)).unwrap();
    let public = rack_schema::base64::encode(&key().verifying_key().to_bytes());

    let init = ["registry", "init", "--repo", "new", "--registry-id", REGISTRY_ID, "--origin", ORIGIN, "--release-registry", RELEASES, "--public-key", &public, "--review", "required"];
    let validate = ["registry", "validate", "--repo", "registry", "--index", "index", "--name", "frames", "--version", &v, "--source", "frames"];
    let build = ["registry", "build", "--repo", "registry", "--index", "index", "--name", "frames", "--version", &v, "--source", "frames", "--toolchain", "0.1.0", "--out", "out"];
    let test = ["registry", "test", "--repo", "registry", "--index", "index", "--source", "frames", "--build", "empty"];
    let review = Review { name: "frames".into(), version: v.clone(), submitter: "alice".into(), index_commit: "3".repeat(40), reviewer: Some("reviewer".into()), recipe: None };
    fs::write(w.at("review.json"), rack_schema::canonical(&review.value()).unwrap()).unwrap();
    let publish = ["registry", "publish", "--repo", "registry", "--index", "index", "--source", "frames", "--build", "empty", "--review", "review.json"];
    let snapshot = ["registry", "snapshot", "--repo", "registry", "--sequence", "1", "--out", "out"];
    let sign = ["registry", "sign", "--payload", "snapshot/payload.json", "--key", "signing.key", "--previous", "file", "--out", "signed.json"];
    let sign_first = ["registry", "sign", "--payload", "snapshot/payload.json", "--key", "signing.key", "--out", "signed.json"];
    let record = ["registry", "add-toolchain", "--repo", "registry", "--record", "toolchain.json"];
    let prepare = ["can", "prepare", "--out", "../out"];
    let export = ["proofs", "export", "--out", "../out"];
    // Each command, the folder it runs in, and the options of it that take a path.
    let commands: [(&[&str], &str, &[&str]); 13] = [
        (&init, "", &["--repo"]),
        (&["registry", "plan", "--repo", "registry", "--index", "index"], "", &["--repo", "--index"]),
        (&["registry", "news", "--index", "index", "--seen", "review.json"], "", &["--index", "--seen"]),
        (&validate, "", &["--repo", "--index", "--source"]),
        (&build, "", &["--repo", "--index", "--source", "--out"]),
        (&test, "", &["--repo", "--index", "--build"]),
        (&publish, "", &["--repo", "--index", "--build", "--review"]),
        (&snapshot, "", &["--repo", "--out"]),
        (&sign, "", &["--payload", "--key", "--previous"]),
        (&sign_first, "", &["--out"]),
        (&record, "", &["--repo", "--record"]),
        (&prepare, "frames", &["--out"]),
        (&export, "frames", &["--out"]),
    ];
    for (line, dir, options) in commands {
        for option in options {
            for bad in ["", "file/below"] {
                // What a build left decides whether there is anything to export: only then is its file made.
                if line[0] == "proofs" && !bad.is_empty() {
                    continue;
                }
                let at = line.iter().position(|a| a == option).unwrap() + 1;
                let mut args = line.to_vec();
                args[at] = bad;
                refused(&w, dir, &args, option, bad);
            }
        }
    }
    for bad in ["", "file/below"] {
        refused(&w, "", &["proofs", "import", bad], "FILE", bad);
    }
}

#[track_caller]
fn refused(w: &World, dir: &str, args: &[&str], option: &str, bad: &str) {
    let e = w.rack(dir, &[&["--json"], args].concat()).terminals(false, false, false).run();
    let said: serde_json::Value = serde_json::from_str(e.stdout.lines().last().unwrap()).unwrap();
    let (code, message) = (said["error"]["code"].as_str().unwrap_or_default(), said["error"]["message"].as_str().unwrap_or_default());
    assert!(code == "INVALID_ARGUMENT" || code == "IO", "{args:?}: {said}");
    let named = if bad.is_empty() { format!("{option} is empty") } else { format!("{option} {}", w.at(dir).join(bad).display()) };
    assert!(message.contains(&named), "{args:?}: no {named:?} in {said}");
}

// rack path toolchain gives the path alone, in a project, a workspace and a member, with no lock, and says what is missing
// where the toolchain is not installed. It writes nothing.
#[test]
fn a_script_gets_the_toolchains_folder() {
    let w = World::new(env!("CARGO_BIN_EXE_rack-on-a-world"), "path-toolchain");
    fs::remove_file(w.at("app/rack.lock")).unwrap();
    let before = w.files("app");
    let of = |dir: &str, args: &[&str]| w.rack(dir, args).terminals(false, false, false).run();
    for dir in ["app", "site", "site/wire"] {
        let e = of(dir, &["path", "toolchain"]);
        let path = Path::new(e.stdout.strip_suffix('\n').unwrap_or_else(|| panic!("{dir}: {e:?}")));
        assert!(e.code == 0 && e.stderr.is_empty() && path.is_absolute() && path.join("toolchain.json").is_file() && path.ends_with("toolchains/0.1.0"), "{dir}: {e:?}");
    }
    let e = of("app", &["--json", "path", "toolchain"]);
    assert!(e.stdout.contains(r#""result":{"path":"/"#) && e.stdout.lines().count() == 1, "{e:?}");
    assert_eq!(w.files("app"), before, "it writes into the project");

    let manifest = fs::read_to_string(w.at("app/rack.toml")).unwrap();
    fs::write(w.at("app/rack.toml"), manifest.replace("toolchain = \"0.1.0\"", "toolchain = \"0.9.0\"")).unwrap();
    let e = of("app", &["path", "toolchain"]);
    assert!(e.code == 3 && e.stdout.is_empty() && e.stderr.contains("toolchain 0.9.0 is not installed"), "{e:?}");
}
