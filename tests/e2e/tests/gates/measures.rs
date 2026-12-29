//! Section 11's measurements N03, N04 and N05 with the real toolchain, each held to its budget:
//!
//! - N03: rack --version and --help start in at most 250 ms, and a search of a warm cached catalog
//!   of 100 cans and 500 releases takes at most 500 ms, online (the catalog refreshed from the
//!   local origin) and offline;
//! - N04: installing the toolchain from an archive already verified in the local cache, with its smoke
//!   check, takes at most 5 minutes;
//! - N05: locking a program whose graph is 50 cans, with their metadata and archives prepared,
//!   takes at most 60 seconds, and gives the same lock every time.
//!
//! Each is the 95th percentile, by nearest rank, of ten repetitions. When RACK_MEASURES_OUT names a
//! folder, every raw time goes to its measures.json.

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::time::{Duration, Instant};

use rack_e2e::*;
use rack_registrytest::{Catalog, Outcome, publish};

/// The times taken, by measurement, and what was over its budget.
#[derive(Default)]
struct Measures {
    times: BTreeMap<String, Vec<f64>>,
    over: Vec<String>,
}

impl Measures {
    fn take(&mut self, name: &str, budget: Duration, mut run: impl FnMut() -> Duration) {
        let times: Vec<Duration> = (0..REPETITIONS).map(|_| run()).collect();
        let p95 = percentile95(&times);
        println!("{name}: p95 {p95:.1?} of {times:.1?} (budget {budget:?})");
        if p95 > budget {
            self.over.push(format!("{name}: p95 {p95:?} is over its budget of {budget:?}"));
        }
        self.record(name, &times);
    }

    fn record(&mut self, name: &str, times: &[Duration]) {
        self.times.insert(name.into(), times.iter().map(|d| d.as_micros() as f64 / 1000.0).collect());
    }
}

pub fn measures() -> Outcome {
    let (rack, archive) = real_toolchain()?;
    let origin = public_origin()?;
    let manifest = manifest_of(&archive);
    let issued = a_minute_ago();
    let toolchain = publish_toolchain(&origin, &manifest, &archive, issued);
    let cans_500 = publish(Some(&origin), &scale_libraries(&manifest.id), issued).unwrap();
    assert_eq!(cans_500.len(), 500, "the catalog's releases");
    deploy(&origin, &Catalog { sequence: 1, issued, previous: None, toolchains: vec![toolchain], cans: cans_500, files: vec![], before: None, before_cans: None });
    let site = Site::new("e2e-measures", &origin);
    let a = site.place("a");
    let mut m = Measures::default();

    // N03. The commands run as a user runs them: without --json, their output read.
    let timed = |args: &[&str]| {
        let mut command = a.command(&rack, &a.home, args);
        let started = Instant::now();
        let out = command.output().unwrap();
        let took = started.elapsed();
        assert!(out.status.success(), "rack {args:?}: {out:?}");
        took
    };
    let (startup, search) = (Duration::from_millis(250), Duration::from_millis(500));
    m.take("N03 rack --version", startup, || timed(&["--version"]));
    m.take("N03 rack --help", startup, || timed(&["--help"]));
    let found = a.rack(&rack, 0, &["search", "scale"]);
    assert_eq!(found["cans"].as_array().unwrap().len(), 100, "search found other than the catalog's 100 cans");
    m.take("N03 rack search (online, warm cache)", search, || timed(&["search", "scale"]));
    m.take("N03 rack --offline search", search, || timed(&["--offline", "search", "scale"]));

    // N04.
    let install = || {
        let started = Instant::now();
        let r = a.rack(&rack, 0, &["toolchain", "install", &manifest.id]);
        let took = started.elapsed();
        assert_eq!(r["installed"], true, "toolchain install: {r}");
        took
    };
    let first = install();
    m.record("N04 first toolchain install, with the download", &[first]);
    m.take("N04 toolchain install from the verified local cache", Duration::from_secs(5 * 60), || {
        a.rack(&rack, 0, &["toolchain", "remove", &manifest.id]);
        install()
    });
    a.rack(&rack, 0, &["toolchain", "default", &manifest.id]);

    // N05.
    let work = a.work();
    a.cli(&rack, &work, 0, &["init", "graph", "--kind", "bin"]);
    let program = work.join("graph");
    a.cli(&rack, &program, 0, &["add", "scale_049@1.0.4"]);
    let mut lock_sha256 = None;
    m.take("N05 rack lock, 50-can graph", Duration::from_secs(60), || {
        let started = Instant::now();
        let r = a.cli(&rack, &program, 0, &["lock"]);
        let took = started.elapsed();
        assert_eq!(cans(&r).len(), 50, "the graph's cans");
        let sha256 = text(&r["lockSha256"]).to_string();
        assert_eq!(*lock_sha256.get_or_insert(sha256.clone()), sha256, "two locks of the same graph differ");
        took
    });

    if let Some(folder) = std::env::var_os("RACK_MEASURES_OUT").map(PathBuf::from) {
        std::fs::create_dir_all(&folder).unwrap();
        let report = serde_json::json!({"unit": "milliseconds", "repetitions": REPETITIONS, "times": m.times});
        std::fs::write(folder.join("measures.json"), serde_json::to_string_pretty(&report).unwrap() + "\n").unwrap();
    }
    assert!(m.over.is_empty(), "{}", m.over.join("\n"));
    Ok(())
}
