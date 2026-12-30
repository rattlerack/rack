//! The T01 gate on the real toolchain.

use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{Duration, Instant};

use rack_bazel::{REGISTRY_LIMITS, Limits, Sandbox, Workspace, build, test};
use rack_e2e::*;
use rack_failure::Code;
use rack_registrytest::{Catalog, Outcome, REGISTRY_HOST, TOOLCHAIN_HOST, root};
use rack_toolchain::{Dirs, Host, Manager};
use rack_transport::{Cancel, archive_policy, catalog_policy};

fn limits() -> Limits {
    Limits { memory_bytes: Some(12 << 30), cpus: Some(4), timeout: Some(Duration::from_secs(20 * 60)), ..REGISTRY_LIMITS }
}

fn targets(t: &[&str]) -> Vec<String> {
    t.iter().map(|s| s.to_string()).collect()
}

/// The library and program of tests/toolchain, copied to a folder of their own, with the toolchain's `version` of its module.
fn crates(site: &Site, name: &str, version: &str) -> PathBuf {
    let to = site.path().join(name);
    copy_into(&[repository().join("tests/toolchain/w02_crates")], &to);
    let crates = to.join("w02_crates");
    edit(&crates.join("MODULE.bazel"), "version = \"0.1.0\"", &format!("version = \"{version}\""));
    crates
}

/// The CLI installs the verified toolchain at two places, with no bootstrap, Rust, Cargo or network
/// but the local origin; from each, a library and a program are built and proof-checked, the
/// library's tests run, and a false proof fails as a proof failure.
pub fn t01_toolchain_at_two_places() -> Outcome {
    let (rack, archive) = real_toolchain()?;
    for tool in ["cargo", "rustc", "rustup"] {
        for dir in ["/usr/bin", "/bin"] {
            assert!(!Path::new(dir).join(tool).exists(), "{tool} is in {dir}: T01's rack runs without Rust or Cargo");
        }
    }
    let sandbox = Sandbox::new(&std::env::temp_dir().join("rack-scratches")).unwrap_or_else(|e| panic!("the supported host cannot make a sandbox: {e}"));
    let origin = public_origin()?;
    let manifest = manifest_of(&archive);
    let issued = a_minute_ago();
    let record = publish_toolchain(&origin, &manifest, &archive, issued);
    deploy(&origin, &Catalog { sequence: 1, issued, previous: None, toolchains: vec![record.clone()], cans: vec![], files: vec![], before: None, before_cans: None });

    let site = Site::new("e2e-t01", &origin);
    let places = [site.place("first"), site.place("second/deeper/elsewhere")];
    for (i, p) in places.iter().enumerate() {
        let started = Instant::now();
        println!("place {}: {}", i + 1, p.home.display());
        let installed = p.rack(&rack, 0, &["toolchain", "install", &manifest.id]);
        assert!(installed["installed"] == true && installed["sha256"] == record.archive.sha256.as_str(), "install: {installed}");
        p.rack(&rack, 0, &["toolchain", "default", &manifest.id]);
        let list = p.rack(&rack, 0, &["--offline", "toolchain", "list"]);
        let first = &list["installed"][0];
        assert!(first["id"] == manifest.id.as_str() && first["default"] == true && first["status"] == "active", "list: {list}");
        assert_eq!(p.rack(&rack, 2, &["toolchain", "remove", &manifest.id])["code"], "INVALID_ARGUMENT", "the default toolchain was removed");

        let manager = Manager {
            dirs: Dirs::from_env(|k| p.getenv(k)).unwrap(),
            root: root(),
            host: Host::system(),
            catalog_policy: catalog_policy(&[REGISTRY_HOST]),
            archive_policy: archive_policy(&[REGISTRY_HOST]),
            toolchain_policy: archive_policy(rack_schema::DOWNLOAD_HOSTS),
            recorded_policy: archive_policy(&[TOOLCHAIN_HOST]),
            now: None,
            lock_wait: rack_toolchain::DEFAULT_LOCK_WAIT,
            told_old: Default::default(),
            progress: Default::default(),
        };
        let toolchain = manager.use_toolchain(&rack_transport::Cancel::new(), &manifest.id).unwrap_or_else(|e| panic!("use: {e}"));
        assert!(toolchain.dir.starts_with(&p.home), "the toolchain is at {}, not under {}", toolchain.dir.display(), p.home.display());
        let mut w = Workspace {
            toolchain: toolchain.dir.clone(),
            manifest: toolchain.manifest.clone(),
            input: crates(&site, &format!("crates-{i}"), &manifest.toolchain_module_version),
            cas: None,
            registries: vec![],
            jobs: 3,
            memory_mb: 8000,
            limits: limits(),
            links: Default::default(),
            progress: Default::default(),
            results: None,
            shared: None,
            run_under: None,
            slow_tests: None,
            validations: true,
            proof_files: None,
            compiles_library: false,
        };
        let out = |name: &str| site.path().join(format!("{name}-{i}"));
        let (o, ended) = build(&Cancel::new(), &sandbox, &w, &targets(&["//bounds", "//app"]), &targets(&["workspace/bazel-bin/app/app"]), &out("build"));
        ended.unwrap_or_else(|e| panic!("build from place {}: {e}\n{}", i + 1, o.map(|o| o.diagnostics).unwrap_or_default()));
        let status = Command::new(out("build").join("results/workspace/bazel-bin/app/app")).status().unwrap();
        assert_eq!(status.code(), Some(100), "the program from place {} exited with {status}, want 100", i + 1);
        let (o, ended) = test(&Cancel::new(), &sandbox, &w, &[], &targets(&["//bounds:bounds_test"]), &[], &out("test"));
        ended.unwrap_or_else(|e| panic!("test from place {}: {e}\n{}", i + 1, o.map(|o| o.diagnostics).unwrap_or_default()));
        if i == 1 {
            w.input = crates(&site, "broken", &manifest.toolchain_module_version);
            edit(&w.input.join("bounds/src/lib.rt"), "ensures { result ≡ specs.clamped value low high }", "ensures { result ≡ value }");
            let (_, ended) = test(&Cancel::new(), &sandbox, &w, &[], &targets(&["//bounds:bounds_test"]), &[], &out("false-proof"));
            assert_eq!(ended.as_ref().err().map(|e| e.code), Some(Code::ProofFailed), "a false proof from place {}: {ended:?}", i + 1);
        }
        toolchain.release().unwrap();
        println!("place {}: installed, built, checked, ran and tested in {:.0?}", i + 1, started.elapsed());
    }

    // The doctor on this host passes every check, or fails only disk, which it reports as it is: the
    // test host's scratch disk may have less than 10 GiB free.
    let doctor: Ran = places[0].command(&rack, &places[0].home, &["--json", "doctor"]).output().unwrap().into();
    println!("doctor: {}", doctor.stdout);
    let report: serde_json::Value = serde_json::from_str(&doctor.stdout).unwrap_or_else(|e| panic!("doctor: {e}: {doctor:?}"));
    if report["ok"] != true {
        assert_eq!(report["error"]["code"], "UNSUPPORTED_HOST", "doctor: {report}");
        for (name, message) in report["error"]["details"].as_object().expect("the failed checks") {
            assert!(name == "disk" && text(message).contains("free"), "doctor failed {name}: {message}");
        }
    }
    Ok(())
}
