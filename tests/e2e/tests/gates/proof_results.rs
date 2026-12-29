//! Proof results kept for reuse, on the real toolchain, through the CLI: two projects that use one can prove
//! it once; what one place exported another imports and takes; rack verify takes none; and nothing that
//! a project brings, in its sources or in a test that runs, leaves a result or changes one.
//!
//! With a toolchain whose rules cannot take results, everything is proved each time, and rack says so once.

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

use rack_e2e::*;
use rack_registrytest::{Catalog, Outcome, SyntheticToolchain, digest, fixtures, publish, record};
use rack_schema::Status;
use serde_json::Value;

/// A library that uses the can base, with a word of its own.
fn uses_base(word: &str) -> String {
    format!("//! {word}\n\n/// Base's level.\n#[total]\npub fn level() -> u8 {{\n    base::level()\n}}\n\n#[test]\nfn is_bases() {{\n    assert!(level() == 10);\n}}\n")
}

/// Makes the library `name`, which uses base 1.0.0, and locks it.
fn project(a: &Place, rack: &Path, name: &str) -> PathBuf {
    let dir = a.work().join(name);
    a.cli(rack, &a.work(), 0, &["init", name, "--kind", "lib"]);
    fs::remove_dir_all(dir.join("specs")).unwrap();
    fs::write(dir.join("src/lib.rt"), uses_base(name)).unwrap();
    a.cli(rack, &dir, 0, &["add", "base@1.0.0"]);
    a.cli(rack, &dir, 0, &["lock"]);
    dir
}

/// The store of a place's kept proof results.
pub fn store(a: &Place) -> PathBuf {
    PathBuf::from(a.getenv("XDG_CACHE_HOME").expect("a place has a cache of its own")).join("rattlerack/proofs")
}

/// The records of a place's store, by path, each with its digest.
pub fn records(a: &Place) -> BTreeMap<PathBuf, String> {
    if !store(a).exists() {
        return BTreeMap::new();
    }
    files(&store(a)).into_iter().filter(|(path, _)| path.extension().is_some_and(|e| e == "tar")).map(|(path, (_, sha256))| (path, sha256)).collect()
}

/// The last build's proof steps, each with where its result was taken from.
fn steps(a: &Place, dir: &Path) -> BTreeMap<String, Value> {
    let report: Value = serde_json::from_slice(&fs::read(a.kept(dir, "reports/proof-results.json")).unwrap()).unwrap();
    report["steps"].as_array().unwrap().iter().map(|s| (text(&s["step"]).to_string(), s.clone())).collect()
}

/// Puts other bytes in a kept record's theorem, and seals it as rack would: a false result under its
/// right key.
fn forge(record: &Path) {
    let mut out = tar::Builder::new(Vec::new());
    for entry in tar::Archive::new(&fs::read(record).unwrap()[..]).entries().unwrap() {
        let mut entry = entry.unwrap();
        let path = entry.path().unwrap().into_owned();
        let mut data = Vec::new();
        std::io::Read::read_to_end(&mut entry, &mut data).unwrap();
        if path.extension().is_some_and(|e| e == "theorem") {
            data = b"forged".to_vec();
        }
        let mut h = tar::Header::new_gnu();
        h.set_size(data.len() as u64);
        h.set_mode(0o644);
        out.append_data(&mut h, &path, &data[..]).unwrap();
    }
    fs::write(record, out.into_inner().unwrap()).unwrap();
    let seal = record.with_extension("json");
    let mut v: Value = serde_json::from_slice(&fs::read(&seal).unwrap()).unwrap();
    v["sha256"] = file_sha256(record).into();
    v["boot"] = "".into();
    fs::write(&seal, v.to_string()).unwrap();
}

pub fn proof_results_are_reused() -> Outcome {
    let (rack, archive) = real_toolchain()?;
    let origin = public_origin()?;
    let manifest = manifest_of(&archive);
    let issued = a_minute_ago();
    let toolchain = publish_toolchain(&origin, &manifest, &archive, issued);
    // A toolchain that one of the cans supports, so the catalog lists it, and no place installs.
    let other = SyntheticToolchain::new("0.9.0");
    let other = record(&other.manifest, &other.archive(), Status::Active, issued);
    let libraries = fixtures(&manifest.id, "0.9.0");
    deploy(&origin, &Catalog { sequence: 1, issued, previous: None, toolchains: vec![toolchain, other], cans: publish(Some(&origin), &libraries, issued).unwrap(), files: vec![], before: None, before_cans: None });
    let site = Site::new("e2e-proofs", &origin);
    let a = site.place("a");
    a.rack(&rack, 0, &["toolchain", "install", &manifest.id]);
    a.rack(&rack, 0, &["toolchain", "default", &manifest.id]);
    let one = project(&a, &rack, "one");

    if !manifest.bazel.build_flags.iter().any(|f| f == "--define=reuse=off") {
        println!("toolchain {} cannot take results: only that rack goes on without is checked", manifest.id);
        let told = "cannot take proof results from earlier builds";
        let ran = a.raw(&rack, &one, &["build"]);
        assert!(ran.code == 0 && ran.stderr.contains(told) && ran.stderr.contains("every proof checked"), "{}\n{}", ran.stdout, ran.stderr);
        // A build of the same is used again with this toolchain too, and the next one proves everything.
        let ran = a.raw(&rack, &one, &["build"]);
        assert!(ran.code == 0 && ran.stderr.contains("one has not changed since the build at "), "{}", ran.stderr);
        fs::write(one.join("src/lib.rt"), uses_base("one, again")).unwrap();
        let ran = a.raw(&rack, &one, &["build"]);
        assert!(ran.code == 0 && !ran.stderr.contains(told) && ran.stderr.contains("every proof checked"), "{}", ran.stderr);
        assert!(a.cli(&rack, &one, 0, &["build"])["proofResults"].is_null() && records(&a).is_empty());
        let e = a.cli(&rack, &one, 3, &["proofs", "export", "--out", "x.tar.gz"]);
        assert!(text(&e["message"]).contains("run `rack build` first"), "{e}");
        return Ok(());
    }

    // The first project proves the can and itself, the second only itself, and neither anything again.
    let built = a.cli(&rack, &one, 0, &["build"]);
    assert!(built["proofResults"]["taken"] == 0 && built["proofResults"]["proved"].as_u64() > Some(0), "{built}");
    // They lie in the sandbox's scratch, which is memory, beside the outputs they repeat.
    let sizes: Vec<u64> = records(&a).keys().map(|p| fs::metadata(store(&a).join(p)).unwrap().len()).collect();
    println!("the first build left {} records of {} bytes", sizes.len(), sizes.iter().sum::<u64>());
    let two = project(&a, &rack, "two");
    let built = a.cli(&rack, &two, 0, &["build"]);
    let did = steps(&a, &two);
    let of_base: Vec<&String> = did.keys().filter(|s| s.starts_with("@base//")).collect();
    assert!(["contracts", "theorem", "typing"].iter().all(|k| of_base.iter().any(|s| **s == format!("@base//:base.{k}"))), "{did:?}");
    for (step, s) in &did {
        let want = if step.starts_with("@base//") { Value::from("own") } else { Value::Null };
        assert_eq!(s["taken"], want, "{step}: base is taken, and the project proved");
    }
    assert_eq!(built["proofResults"]["taken"], of_base.len());
    // With what it built gone, the build is made again, and takes every result; with it there, none is made.
    let built_again = |want: i32| {
        fs::remove_file(a.kept(&two, "out/two.rti")).unwrap();
        a.cli(&rack, &two, want, &["build"])
    };
    assert_eq!(built_again(0)["proofResults"]["proved"], 0);
    let same = a.cli(&rack, &two, 0, &["build"]);
    assert!(same["unchangedSince"].is_string() && same["proofResults"].is_null(), "{same}");

    // The same library is the same proof wherever it is built: the project becomes a member of a
    // workspace, in a folder of another name, and proves nothing again; a member that uses it proves
    // only itself, and one whose body alone changed costs the member above it nothing.
    let ws = a.work().join("ws");
    fs::create_dir_all(&ws).unwrap();
    fs::write(ws.join("rack-workspace.toml"), "schema = 1\nmembers = [\"lower\"]\n").unwrap();
    copy_into(&["src", "proofs", "rack.toml", "LICENSE", "README.md"].map(|f| two.join(f)), &ws.join("lower"));
    a.cli(&rack, &ws, 0, &["lock"]);
    let built = a.cli(&rack, &ws, 0, &["build"]);
    assert!(built["proofResults"]["proved"] == 0 && built["proofResults"]["taken"] == did.len(), "a project made a member: {built}");
    a.cli(&rack, &ws, 0, &["init", "upper", "--kind", "lib"]);
    let upper = ws.join("upper");
    fs::remove_dir_all(upper.join("specs")).unwrap();
    fs::write(upper.join("src/lib.rt"), "//! Upper.\n\n/// Two's level.\n#[total]\npub fn level() -> u8 {\n    two::level()\n}\n\n#[test]\nfn is_twos() {\n    assert!(level() == two::level());\n}\n").unwrap();
    a.cli(&rack, &upper, 0, &["add", "two@0.1.0"]);
    a.cli(&rack, &ws, 0, &["lock"]);
    let proved = |dir: &Path| -> Vec<String> { steps(&a, dir).into_iter().filter(|(_, s)| s["taken"].is_null()).map(|(step, _)| step).collect() };
    a.cli(&rack, &ws, 0, &["build"]);
    assert!(!proved(&ws).is_empty() && proved(&ws).iter().all(|s| s.starts_with("@upper//")), "{:?}", proved(&ws));
    edit(&ws.join("lower/src/lib.rt"), "    base::level()", "    let level = base::level();\n    level");
    a.cli(&rack, &ws, 0, &["build"]);
    assert!(!proved(&ws).is_empty() && proved(&ws).iter().all(|s| s.starts_with("@two//")), "{:?}", proved(&ws));

    // Another place takes what this one exported.
    let file = a.work().join("results.tar.gz");
    let sent = a.cli(&rack, &two, 0, &["proofs", "export", "--out", text(&file.to_str().unwrap().into())]);
    let b = site.place("b");
    b.rack(&rack, 0, &["toolchain", "install", &manifest.id]);
    b.rack(&rack, 0, &["toolchain", "default", &manifest.id]);
    let there = project(&b, &rack, "two");
    let name = file.to_str().unwrap();
    let wrong = digest(b"another file");
    let e = b.cli(&rack, &there, 4, &["proofs", "import", name, "--sha256", &wrong]);
    assert!(text(&e["message"]).contains(&wrong) && text(&e["message"]).contains(text(&sent["sha256"])) && records(&b).is_empty(), "{e}");
    b.cli(&rack, &there, 0, &["proofs", "import", name, "--sha256", text(&sent["sha256"])]);
    let built = b.cli(&rack, &there, 0, &["build"]);
    assert!(built["proofResults"]["proved"] == 0 && built["proofResults"]["imported"] == did.len(), "{built}");

    // A test that runs can read the results and change none, and what it plants among the build's
    // outputs is not taken out.
    let (key, before) = (text(&did["@base//:base.theorem"]["key"]).to_string(), records(&a));
    let planted = digest(b"planted");
    let hostile = format!(
        "{}\n#[test]\n#[unconfined]\nfn tampers() {{\n    assert!(std::fs::read(\"/given/own/{key}.tar\").is_ok());\n    assert!(std::fs::write(\"/given/own/{key}.tar\", \"forged\").is_err());\n    assert!(std::fs::write(\"/given/own/{planted}.tar\", \"forged\").is_err());\n    assert!(std::fs::remove_file(\"/given/own/{key}.tar\").is_err());\n    assert!(std::fs::create_dir_all(\"/scratch/workspace/bazel-bin/one.planted.record\").is_ok());\n    assert!(std::fs::write(\"/scratch/workspace/bazel-bin/one.planted.record/{planted}.tar\", \"forged\").is_ok());\n}}\n",
        uses_base("one")
    );
    fs::write(one.join("src/lib.rt"), hostile).unwrap();
    let tested = a.cli(&rack, &one, 0, &["test"]);
    assert!(tested.to_string().contains("tampers"), "the test that tampers ran: {tested}");
    assert_eq!(records(&a), before, "rack test adds and changes no result");

    // A record among the sources is no result, and a source reads no file outside its folder.
    fs::write(one.join("src/lib.rt"), uses_base("one, with a record")).unwrap();
    fs::create_dir_all(one.join("src/one.theorem.record")).unwrap();
    fs::write(one.join(format!("src/one.theorem.record/{planted}.tar")), "forged").unwrap();
    a.cli(&rack, &one, 0, &["build"]);
    assert!(!records(&a).keys().any(|p| p.to_string_lossy().contains(&planted)), "a planted record was kept");
    fs::remove_dir_all(one.join("src/one.theorem.record")).unwrap();
    let kept = records(&a);
    for outside in [format!("/given/own/{key}.tar"), "../rack.toml".into(), "/scratch/workspace/rack.toml".into()] {
        fs::write(one.join("src/lib.rt"), format!("{}\n/// A file.\npub const FILE: &str = include_str!({outside:?});\n", uses_base("one"))).unwrap();
        let e = a.cli(&rack, &one, 6, &["build"]);
        assert_eq!(e["code"], "BUILD_FAILED", "{outside}: {e}");
    }
    assert!(records(&a).iter().all(|(path, sha256)| kept.get(path).is_none_or(|k| k == sha256)), "a failed build changed a result");

    // A false result under its right key: a build takes it, and fails on it here; rack verify, with the
    // same results at hand, proves the can itself.
    let record = records(&a).into_keys().find(|p| p.to_string_lossy().contains(&key)).expect("base's theorem is kept");
    let record = if record.is_absolute() { record } else { store(&a).join(record) };
    forge(&record);
    built_again(6);
    assert_eq!(steps(&a, &two)["@base//:base.theorem"]["taken"], "own", "the build took the forged theorem");
    assert_eq!(a.cli(&rack, &two, 0, &["verify"])["proofsChecked"], true);
    // Once they are forgotten, everything is proved again.
    a.cli(&rack, &two, 0, &["proofs", "remove", "--all"]);
    assert_eq!(a.cli(&rack, &two, 0, &["build"])["proofResults"]["taken"], 0);
    Ok(())
}
