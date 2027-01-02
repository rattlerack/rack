//! What racks from before the list of cans make of a registry that has one (section 7.4). `RACK_E2E_OLDER_RACKS` names them,
//! parted by colons: each built from its released source with the fixture registry's trust root. They read the catalog alone,
//! so every can in it has to be of use to them, and one that is not there is said not to be listed.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use rack_e2e::{Ran, Site, a_minute_ago, deploy, manifest_of, on_supported_host, public_origin, publish_toolchain, rack_under_test, text};
use rack_registrytest::{Catalog, Library, Outcome, SyntheticToolchain, fixtures, publish};
use rack_schema::{CanRecord, Lock, LockedCan, LockedMember, Manifest};

/// The racks to look at, or why there is none.
fn older_racks() -> Result<Vec<PathBuf>, String> {
    let all = std::env::var_os("RACK_E2E_OLDER_RACKS").ok_or("needs RACK_E2E_OLDER_RACKS, older racks with the fixture registry's trust root")?;
    Ok(std::env::split_paths(&all).map(|p| p.canonicalize().unwrap_or_else(|e| panic!("{}: {e}", p.display()))).collect())
}

/// The fixture cans, and those of the list beside the catalog: `gnu`, under the GPL; `on_gnu`, under a licence that older
/// racks know, which needs it; `split`, whose 1.1.0 needs it and whose 1.0.0 does not; and
/// `preview`, a pre-release, whose version alone would make an older rack refuse the whole catalog.
fn cans(toolchain: &str, origin: &rack_registrytest::Origin) -> Vec<CanRecord> {
    let mut libraries = fixtures(toolchain, toolchain);
    let base = libraries[0].clone();
    let of = |name: &str, version: &str, deps: &[(&str, &str)]| Library {
        name: name.into(),
        version: version.into(),
        deps: deps.iter().map(|(n, v)| (n.to_string(), v.to_string())).collect(),
        ..base.clone()
    };
    libraries.extend([of("gnu", "1.0.0", &[]), of("on_gnu", "1.0.0", &[("gnu", "1.0.0")]), of("split", "1.0.0", &[("base", "1.0.0")]), of("split", "1.1.0", &[("gnu", "1.0.0")]), of("preview", "0.1.0-preview.23", &[])]);
    let mut records = publish(Some(origin), &libraries, a_minute_ago()).unwrap();
    records.iter_mut().filter(|r| r.name == "gnu").for_each(|r| r.license = "GPL-3.0-or-later".into());
    records
}

/// Writes a program that asks for these cans, and the lock that a rack makes of it from `catalog`.
fn locked_project(dir: &Path, toolchain: &rack_schema::ToolchainManifest, catalog: &Catalog, deps: &[(&str, &str)]) {
    let mut m = Manifest::new("app", "bin", "0.1.0", &toolchain.id);
    m.dependencies = deps.iter().map(|(n, v)| (n.to_string(), v.to_string())).collect();
    let (module, build) = (rack_project::generate_module(&m, toolchain).unwrap(), rack_project::generate_build(&m, rack_project::Shown::default()).unwrap());
    fs::create_dir_all(dir.join("src")).unwrap();
    fs::write(dir.join("src/main.rt"), "fn main() {}\n").unwrap();
    fs::write(dir.join("rack.toml"), m.text()).unwrap();
    fs::write(dir.join("MODULE.bazel"), &module).unwrap();
    fs::write(dir.join("BUILD.bazel"), &build).unwrap();
    let mut cans: BTreeMap<String, LockedCan> = BTreeMap::new();
    let mut asked: Vec<(String, String)> = m.dependencies.clone().into_iter().collect();
    while let Some((name, version)) = asked.pop() {
        let r = catalog.cans.iter().find(|r| r.name == name && r.version == version).unwrap();
        asked.extend(r.dependencies.clone());
        cans.insert(name.clone(), LockedCan { name, version, archive_sha256: r.archive.sha256.clone(), dependencies: r.dependencies.clone() });
    }
    let record = &catalog.toolchains[0];
    let lock = Lock {
        members: vec![LockedMember {
            folder: ".".into(),
            name: "app".into(),
            manifest_sha256: rack_project::manifest_sha256(&m).unwrap(),
            generated_module_sha256: rack_project::sha256(&module),
            generated_build_sha256: rack_project::sha256(&build),
        }],
        registry_id: rack_registrytest::REGISTRY_ID.into(),
        catalog_sequence: catalog.sequence,
        catalog_payload_sha256: rack_registrytest::digest(&catalog.payload()),
        toolchain_id: toolchain.id.clone(),
        toolchain_archive_sha256: record.archive.sha256.clone(),
        bazel_version: toolchain.bazel_version.clone(),
        cans: cans.into_values().collect(),
        upstream_inputs_sha256: catalog.files[0].upstream_inputs_sha256.clone(),
    };
    fs::write(dir.join("rack.lock"), rack_schema::canonical(&lock.value()).unwrap()).unwrap();
}

pub fn older_racks_read_the_catalog_alone() -> Outcome {
    let racks = older_racks()?;
    let origin = public_origin()?;
    let toolchain = SyntheticToolchain::new("0.1.0");
    let record = publish_toolchain(&origin, &toolchain.manifest, &toolchain.archive(), a_minute_ago());
    let file = rack_registrytest::platform_record(&toolchain.manifest, &toolchain.archive(), rack_schema::LINUX_X86_64, a_minute_ago());
    let catalog = Catalog { sequence: 1, issued: a_minute_ago(), previous: None, toolchains: vec![record], cans: cans("0.1.0", &origin), files: vec![file], before: None, before_cans: None };
    deploy(&origin, &catalog);
    let site = Site::new("e2e-older-racks", &origin);
    for (i, rack) in racks.iter().enumerate() {
        let place = site.place(&format!("rack-{i}"));
        let version = place.command(rack, &place.home, &["--version"]).output().unwrap();
        let version = String::from_utf8(version.stdout).unwrap().trim().to_string();
        println!("== {version}");
        let run = |dir: &Path, args: &[&str]| -> Ran { place.command(rack, dir, args).output().unwrap().into() };

        // It takes the catalog, with all that it had before, and does not know the others.
        let found = place.rack(rack, 0, &["search", ""]);
        let names: Vec<&str> = found["cans"].as_array().unwrap().iter().map(|c| text(&c["name"])).collect();
        assert!(names.contains(&"base") && names.contains(&"left") && !names.contains(&"gnu") && !names.contains(&"on_gnu") && !names.contains(&"preview"), "{version}: {names:?}");
        // Of a can with a later version that it could not use, it finds the last one that it can.
        assert_eq!(place.rack(rack, 0, &["info", "split"])["version"], "1.0.0", "{version}");
        let gone = place.rack(rack, 5, &["info", "gnu"]);
        assert_eq!((text(&gone["code"]), text(&gone["message"])), ("RESOLUTION", "the catalog lists no can gnu"), "{version}");

        let work = place.work();
        let app = work.join("app");
        locked_project(&app, &toolchain.manifest, &catalog, &[("left", "1.0.0")]);
        let added = run(&app, &["add", "split@1.0.0"]);
        assert_eq!(added.code, 0, "{version}: {added:?}");
        let refused = run(&app, &["add", "gnu@1.0.0"]);
        println!("rack add gnu@1.0.0: exit {}: {}", refused.code, refused.stderr.trim());
        assert!(refused.code == 5 && refused.stderr.contains("the catalog lists no release gnu@1.0.0"), "{version}: {refused:?}");

        let refused = run(&app, &["add", "preview@0.1.0-preview.23"]);
        println!("rack add preview@0.1.0-preview.23: exit {}: {}", refused.code, refused.stderr.trim());
        assert!(refused.code == 2 && refused.stderr.contains("is not NAME@MINIMUM, a can's name and a canonical version"), "{version}: {refused:?}");

        // A project that somebody with a newer rack locked. A rack that generates other files than the newer one asks for a new lock first, and
        // then that names the can.
        for (name, deps, missing) in [("shared", ("gnu", "1.0.0"), "gnu@1.0.0"), ("through", ("on_gnu", "1.0.0"), "on_gnu@1.0.0")] {
            let dir = work.join(name);
            locked_project(&dir, &toolchain.manifest, &catalog, &[deps]);
            let mut refused = run(&dir, &["fetch"]);
            println!("rack fetch with {missing} in the lock: exit {}: {}", refused.code, refused.stderr.trim());
            if refused.code == 5 && refused.stderr.contains("generate") && refused.stderr.contains("run `rack lock`") {
                place.rack(rack, 0, &["toolchain", "install", "0.1.0"]);
                refused = run(&dir, &["lock"]);
                println!("rack lock with {missing} in the lock: exit {}: {}", refused.code, refused.stderr.trim());
            }
            assert!(refused.code == 5 && refused.stderr.contains(&format!("{missing}, which the catalog does not list")), "{version}: {refused:?}");
        }
        // One whose own licence it does not know.
        let own = work.join("own");
        locked_project(&own, &toolchain.manifest, &catalog, &[]);
        let manifest = fs::read_to_string(own.join("rack.toml")).unwrap();
        fs::write(own.join("rack.toml"), manifest.replacen("toolchain = ", "license = \"GPL-3.0-or-later\"\ntoolchain = ", 1)).unwrap();
        let refused = run(&own, &["add", "base@1.0.0"]);
        println!("rack add in a project under the GPL: exit {}: {}", refused.code, refused.stderr.trim());
        assert!(refused.code != 0 && refused.stderr.contains("license: \"GPL-3.0-or-later\" is not one of"), "{version}: {refused:?}");
    }
    Ok(())
}

/// A registry that has a can of a later kind, whose record nobody knows the form of: the rack under test names the rack that it needs, and
/// every other can is found, added and fetched as before.
pub fn a_can_of_a_later_rack_stops_nothing() -> Outcome {
    let rack = rack_under_test()?;
    let origin = public_origin()?;
    let toolchain = SyntheticToolchain::new("0.1.0");
    let record = publish_toolchain(&origin, &toolchain.manifest, &toolchain.archive(), a_minute_ago());
    let file = rack_registrytest::platform_record(&toolchain.manifest, &toolchain.archive(), rack_schema::LINUX_X86_64, a_minute_ago());
    let catalog = Catalog { sequence: 1, issued: a_minute_ago(), previous: None, toolchains: vec![record], cans: cans("0.1.0", &origin), files: vec![file], before: None, before_cans: None };
    rack_registrytest::serve_envelopes(&origin, 1, catalog.envelope(), catalog.platforms_envelope(), catalog.cans_envelope_with(&[(rack_registrytest::LATER_RECORD, "somebody of a later kind")], &[rack_registrytest::LATER_PROOF]));
    let site = Site::new("e2e-later-rack", &origin);
    let place = site.place("a");
    let found = place.rack(&rack, 0, &["search", ""]);
    let names: Vec<&str> = found["cans"].as_array().unwrap().iter().map(|c| text(&c["name"])).collect();
    assert!(["base", "left", "gnu", "on_gnu", "preview"].iter().all(|n| names.contains(n)) && !names.contains(&"tools"), "{names:?}");
    let told = "tools 3.0.0 needs rack 999.0.0 or newer: update rack";
    assert_eq!(text(&place.rack(&rack, 5, &["info", "tools"])["message"]), told);
    let app = place.work().join("app");
    locked_project(&app, &toolchain.manifest, &catalog, &[("left", "1.0.0")]);
    for can in ["gnu@1.0.0", "preview@0.1.0-preview.23"] {
        let ran: Ran = place.command(&rack, &app, &["add", can]).output().unwrap().into();
        assert_eq!(ran.code, 0, "{can}: {ran:?}");
    }
    let refused: Ran = place.command(&rack, &app, &["add", "tools@3.0.0"]).output().unwrap().into();
    assert!(refused.code == 5 && refused.stderr.contains(told), "{refused:?}");
    Ok(())
}

/// A program that uses left, which needs base.
const USER: &str = "//! Exits with left's level.\n\n#[total]\nfn main() -> u8 {\n    left::left()\n}\n";

// On the real toolchain: a project that was locked before the registry had the list still builds once it has it, and a new lock
// comes to the same releases.
pub fn older_racks_build_as_before() -> Outcome {
    let racks = older_racks()?;
    if !on_supported_host() {
        return Err("needs a supported host".into());
    }
    let archive = std::env::var_os("RACK_E2E_ARCHIVE").ok_or("needs RACK_E2E_ARCHIVE, the toolchain that the older racks ship with")?;
    let archive = fs::read(&archive).unwrap_or_else(|e| panic!("{}: {e}", archive.display()));
    let manifest = manifest_of(&archive);
    let origin = public_origin()?;
    let toolchain = publish_toolchain(&origin, &manifest, &archive, a_minute_ago());
    drop(archive);
    let all = cans(&manifest.id, &origin);
    let plain: Vec<CanRecord> = all.iter().filter(|r| !matches!(r.name.as_str(), "gnu" | "on_gnu" | "split" | "preview")).cloned().collect();
    let before = Catalog { sequence: 1, issued: a_minute_ago(), previous: None, toolchains: vec![toolchain], cans: plain, files: vec![], before: None, before_cans: None };
    let after = Catalog { cans: all, before_cans: None, ..before.next() };
    let site = Site::new("e2e-older-builds", &origin);
    let mut built = 0;
    for (i, rack) in racks.iter().enumerate() {
        deploy(&origin, &before);
        origin.remove(&format!("{}/catalog/cans/1.json", rack_registrytest::ORIGIN));
        let place = site.place(&format!("rack-{i}"));
        let version = place.command(rack, &place.home, &["--version"]).output().unwrap();
        println!("== {}", String::from_utf8(version.stdout).unwrap().trim());
        place.rack(rack, 0, &["toolchain", "install", &manifest.id]);
        place.rack(rack, 0, &["toolchain", "default", &manifest.id]);
        place.cli(rack, &place.work(), 0, &["init", "demo", "--kind", "bin"]);
        let demo = place.work().join("demo");
        fs::write(demo.join("src/main.rt"), USER).unwrap();
        place.cli(rack, &demo, 0, &["add", "left@1.0.0"]);
        // A rack may be too old for this toolchain, which the registry of today does not change.
        let tried = place.raw(rack, &demo, &["--json", "lock"]);
        let builds = tried.code == 0 && place.raw(rack, &demo, &["--json", "build"]).code == 0;
        if !builds {
            println!("it builds nothing with toolchain {}, before the list too", manifest.id);
            rack_project::remove_tree(&place.home).unwrap();
            continue;
        }
        built += 1;
        let locked = place.cli(rack, &demo, 0, &["lock"]);
        assert_eq!((&locked["catalogSequence"], cans_of(&locked)), (&serde_json::json!(1), vec!["base@1.0.0".to_string(), "left@1.0.0".into()]));

        deploy(&origin, &after);
        place.cli(rack, &demo, 0, &["build"]);
        let again = place.cli(rack, &demo, 0, &["lock"]);
        assert_eq!((&again["catalogSequence"], cans_of(&again)), (&serde_json::json!(2), cans_of(&locked)), "a new lock comes to other releases");
        assert_eq!(text(&place.rack(rack, 5, &["info", "gnu"])["message"]), "the catalog lists no can gnu");
        // Each has a toolchain of its own, of several gigabytes.
        rack_project::remove_tree(&place.home).unwrap();
    }
    assert!(built > 0, "none of these racks builds anything with toolchain {}, so nothing was compared", manifest.id);
    Ok(())
}

fn cans_of(result: &serde_json::Value) -> Vec<String> {
    rack_e2e::cans(result)
}

/// A platform that no rack there is knows.
const LATER_PLATFORM: &str = "moon-riscv64";

/// What a command said and how it ended, without what the run alone has: how long it took and when something was built.
fn said(ran: &Ran) -> (i32, String) {
    let mut told = vec![];
    for line in ran.stdout.lines() {
        let record: serde_json::Value = serde_json::from_str(line).unwrap_or_else(|e| panic!("{line:?} is no record: {e}"));
        if record["type"] == "step" || record["type"] == "progress" {
            continue;
        }
        let mut record = record;
        if let Some(result) = record["result"].as_object_mut() {
            result.remove("builtAt");
            result.remove("unchangedSince");
        }
        told.push(record.to_string());
    }
    (ran.code, told.join("\n") + &ran.stderr)
}

/// The digests that differ between two registries, each with the word that stands for it.
type Differ = Vec<(String, &'static str)>;

/// These, and that of the project's lock, which names the catalog's.
fn with_lock(differ: &Differ, project: &Path) -> Differ {
    let lock = fs::read(project.join("rack.lock")).ok().map(|lock| (rack_project::sha256(&lock), "LOCK"));
    differ.iter().cloned().chain(lock).collect()
}

fn alike(text: String, differ: &Differ) -> String {
    differ.iter().fold(text, |text, (digest, word)| text.replace(digest, word))
}

/// What Bazel writes of each build, with its times and a number of its own, in the projects of the racks that kept it there.
const BUILD_LOGS: [&str; 4] = [".rack/reports/build-events.json", ".rack/reports/build.log", ".rack/reports/test-build.log", ".rack/reports/test-events.json"];

/// A project's files as [`rack_e2e::files`] gives them, those of text with the words in place of the digests. Of Bazel's logs only that
/// they are there.
fn files_alike(project: &Path, differ: &Differ) -> BTreeMap<PathBuf, (u32, String)> {
    let mut files = rack_e2e::files(project);
    for log in BUILD_LOGS {
        files.entry(log.into()).and_modify(|(_, sha256)| *sha256 = "LOG".into());
    }
    for (path, (_, sha256)) in &mut files {
        if sha256 == "LOG" {
            continue;
        }
        if let Ok(text) = fs::read_to_string(project.join(path)) {
            *sha256 = rack_project::sha256(alike(text, differ).as_bytes());
        }
    }
    files
}

// Released racks do the same, to the byte but for the digests of what differs in the registry itself, with a registry that has the promotion list, a file for one more platform and a toolchain with facts.json as with one
// that has none of these; and a newer rack's folder for another toolchain, in the home that the two share, is passed over and goes with the home.
// An old rack may be unable to do some of it, on both alike; the last one given, the newest released, has to do all. What each can do goes to the file that
// RACK_E2E_OLDER_DID names, a line for each rack, so that a later change for the worse is seen.
pub fn older_racks_do_the_same_beside_what_is_new() -> Outcome {
    let racks = older_racks()?;
    if !on_supported_host() {
        return Err("needs a supported host".into());
    }
    let archive = std::env::var_os("RACK_E2E_ARCHIVE").ok_or("needs RACK_E2E_ARCHIVE, a toolchain that the older racks can use")?;
    let archive = fs::read(&archive).unwrap_or_else(|e| panic!("{}: {e}", archive.display()));
    let manifest = manifest_of(&archive);
    let origin = public_origin()?;
    let issued = a_minute_ago();
    let real = publish_toolchain(&origin, &manifest, &archive, issued);
    drop(archive);
    // Each registry has the real toolchain and a small one, which only the second's says something of in facts.json.
    let small = |facts: bool| {
        let mut t = SyntheticToolchain::new("0.0.1");
        if facts {
            let text = r#"{"schema":1,"kind":"toolchain","needs":[],"toolchain":"0.0.1","seasons":{"best":"spring"}}"#;
            t.entries.insert(rack_schema::TOOLCHAIN_FACTS_NAME.into(), rack_registrytest::Entry::file(text));
        }
        t
    };
    let plain: Vec<CanRecord> = cans(&manifest.id, &origin).into_iter().filter(|r| !matches!(r.name.as_str(), "gnu" | "on_gnu" | "split" | "preview")).collect();
    let registry = |new: bool| {
        let t = small(new);
        let record = publish_toolchain(&origin, &t.manifest, &t.archive(), issued);
        let mut files = vec![rack_registrytest::linux_file(&real), rack_registrytest::linux_file(&record)];
        if new {
            files.push(rack_schema::PlatformFile { platform: LATER_PLATFORM.into(), ..rack_registrytest::linux_file(&real) });
        }
        files.sort_by(|a, b| (&a.toolchain, &a.platform).cmp(&(&b.toolchain, &b.platform)));
        // The small toolchain's archive has another digest where it has facts.json, and with it the catalog that lists it.
        let archive = record.archive.sha256.clone();
        let catalog = Catalog { sequence: 1, issued, previous: None, toolchains: vec![record, real.clone()], cans: plain.clone(), files, before: None, before_cans: None };
        let differ = vec![(archive, "ARCHIVE"), (rack_registrytest::digest(&catalog.payload()), "CATALOG")];
        (catalog, differ)
    };
    let latest = format!("{}/catalog/promotions/latest.json", rack_registrytest::ORIGIN);
    // Before the site, whose places have in their cache the toolchains that are published by then.
    let registries = [registry(false), registry(true)];
    let site = Site::new("e2e-older-beside-new", &origin);
    let (mut did, mut wrong): (Vec<String>, Vec<String>) = (vec![], vec![]);
    for (i, rack) in racks.iter().enumerate() {
        let (mut answers, mut projects) = (vec![], vec![]);
        let newest = i + 1 == racks.len();
        for (new, (catalog, differ)) in [false, true].into_iter().zip(&registries) {
            deploy(&origin, catalog);
            origin.remove(&latest);
            if new {
                let mut list = catalog.promotions(&[(rack_schema::LINUX_X86_64, "0.0.1", "0.1.0"), (rack_schema::LINUX_X86_64, &manifest.id, "0.1.0"), (LATER_PLATFORM, &manifest.id, "0.1.0")]);
                list.others = vec![rack_schema::m("seasons", rack_schema::Value::str("four"))];
                rack_registrytest::serve_promotions(&origin, &list);
            }
            // The same place for both, which the first leaves as it was: what rack keeps of a project is named after its path.
            let place = site.place(&format!("rack-{i}"));
            let work = place.work();
            let demo = work.join("demo");
            let (mut told, mut made) = (vec![], vec![]);
            let mut run = |dir: &Path, args: &[&str]| {
                let line: Vec<&str> = ["--json"].into_iter().chain(args.iter().copied()).collect();
                let (code, text) = said(&place.raw(rack, dir, &line));
                println!("rack {}: exit {code}{}", args.join(" "), if code == 0 { String::new() } else { format!(": {text}") });
                told.push((args.join(" "), code, alike(text, &with_lock(differ, dir))));
                code
            };
            run(&work, &["search", ""]);
            run(&work, &["info", "left"]);
            run(&work, &["toolchain", "list"]);
            for id in ["0.0.1", &manifest.id] {
                run(&work, &["toolchain", "install", id]);
            }
            run(&work, &["toolchain", "default", &manifest.id]);
            run(&work, &["toolchain", "list"]);
            let mut built = false;
            if run(&work, &["init", "demo", "--kind", "bin"]) == 0 {
                fs::write(demo.join("src/main.rt"), USER).unwrap();
                for args in [&["add", "left@1.0.0"][..], &["lock"], &["deps"]] {
                    run(&demo, args);
                }
                built = run(&demo, &["build"]) == 0;
                run(&demo, &["test"]);
                made.push(files_alike(&demo, &with_lock(differ, &demo)));
            }
            // A project without cans, since those of the fixture were checked with the real toolchain alone.
            if run(&work, &["init", "moved", "--kind", "bin"]) == 0 {
                let moved = work.join("moved");
                for args in [&["lock"][..], &["toolchain", "use", "0.0.1"], &["toolchain", "use", &manifest.id], &["lock"]] {
                    run(&moved, args);
                }
                made.push(files_alike(&moved, &with_lock(differ, &moved)));
            }
            if newest {
                wrong.extend(told.iter().filter(|(_, code, _)| *code != 0).map(|(line, ..)| format!("the newest released rack fails at rack {line}")));
            }
            answers.push(told);
            projects.push(made);
            if new {
                if built {
                    beside_another_toolchain(&place, rack, &demo);
                }
                assert_eq!(origin.hits(&latest), 0, "a rack from before the promotion list asked for it");
            }
            // Each has a toolchain of its own, of several gigabytes.
            rack_project::remove_tree(&place.home).unwrap();
        }
        let version = Command::new(rack).arg("--version").output().unwrap();
        let version = String::from_utf8(version.stdout).unwrap().trim().trim_start_matches("rack ").to_string();
        assert_eq!((answers[0].len(), projects[0].len()), (answers[1].len(), projects[1].len()), "rack {version} comes to another command beside what is new");
        for (before, after) in answers[0].iter().zip(&answers[1]).filter(|(before, after)| before != after) {
            wrong.push(format!("rack {version} says another thing beside what is new:\n  {before:?}\n  {after:?}"));
        }
        for (before, after) in projects[0].iter().zip(&projects[1]) {
            let paths: BTreeSet<&PathBuf> = before.keys().chain(after.keys()).filter(|path| before.get(*path) != after.get(*path)).collect();
            if !paths.is_empty() {
                wrong.push(format!("rack {version} leaves other files in a project beside what is new: {paths:?}"));
            }
        }
        // By the command alone: which toolchain and can it is given is the gate's affair.
        let mut can: Vec<String> = answers[0].iter().filter(|(_, code, _)| *code == 0).map(|(line, ..)| line.split(' ').take(if line.starts_with("toolchain") { 2 } else { 1 }).collect::<Vec<_>>().join("-")).collect();
        can.sort();
        can.dedup();
        did.push(format!("{version} {}", can.join(",")));
    }
    println!("{}", did.join("\n"));
    if let Some(file) = std::env::var_os("RACK_E2E_OLDER_DID") {
        fs::write(file, did.join("\n") + "\n").unwrap();
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
    Ok(())
}

/// What an older rack makes of a home in which a newer one has kept what it built with another toolchain: it uses its last build, lists the home, and clears that with it.
/// A rack from before homes keeps nothing there, and has nothing to do with it.
fn beside_another_toolchain(place: &rack_e2e::Place, rack: &Path, demo: &Path) {
    let home = place.kept(demo, "");
    if !home.is_dir() {
        return;
    }
    let with = place.kept(demo, "with/9.9.9/out");
    fs::create_dir_all(&with).unwrap();
    fs::write(with.join("demo"), vec![b'x'; 1000]).unwrap();
    let again = place.cli(rack, demo, 0, &["build"]);
    assert!(again["unchangedSince"].is_string(), "its last build no longer counts: {again}");
    let listed = place.raw(rack, demo, &["--json", "cache", "list"]);
    if listed.code == 2 {
        return; // from before the command
    }
    assert!(listed.code == 0 && listed.stdout.contains(home.to_str().unwrap()), "{listed:?}");
    let pruned = place.raw(rack, demo, &["--json", "cache", "prune"]);
    assert!(pruned.code == 0 && with.join("demo").exists(), "the home of a project that is there was cleared: {pruned:?}");
    let all = place.raw(rack, demo, &["--json", "cache", "prune", "--all"]);
    assert!(all.code == 2 || all.code == 0 && !home.exists(), "{all:?}");
}
