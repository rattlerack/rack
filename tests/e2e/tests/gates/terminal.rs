//! What a person at a terminal and a program see of real builds: rack's long commands with the real
//! Toolchain, Bazel and sandbox. How rack speaks in every place is tests/journeys's, on a scripted sandbox.

use std::fs;
use std::path::Path;
use std::time::{Duration, Instant};

use rack_e2e::*;
use rack_journeys::Session;
use rack_registrytest::{Catalog, Outcome};
use serde_json::Value;

use crate::failures::in_order;

/// How long a step of a real build may take to come.
const LONG: Duration = Duration::from_secs(15 * 60);

pub fn a_real_build_is_seen_told_and_cancelled() -> Outcome {
    let (rack, archive) = real_toolchain()?;
    let origin = public_origin()?;
    let manifest = manifest_of(&archive);
    let issued = a_minute_ago();
    let toolchain = publish_toolchain(&origin, &manifest, &archive, issued);
    deploy(&origin, &Catalog { sequence: 1, issued, previous: None, toolchains: vec![toolchain], cans: vec![], files: vec![], before: None, before_cans: None });
    let site = Site::new("e2e-terminal", &origin);
    let mut a = site.place("a");
    a.set("TERM", "xterm-256color");
    let shown = |dir: &Path, args: &[&str]| Session::start(a.scoped(&rack, dir, args), [true, false, true], "", (100, 30));

    // The one toolchain of the catalog is asked about, and its download and unpacking are shown, with a row
    // for each step. Trying its tools can take less time than there is between two frames.
    let mut s = shown(&a.home, &["toolchain", "install"]);
    s.sees(&format!("› {}", manifest.id)).types("\r");
    s.sees_within(LONG, "›◐ download").sees_within(LONG, " MB/s · ").sees_within(LONG, "›◐ unpack").sees(" · try tools");
    let e = s.end_within(LONG);
    assert!(e.code == 0 && e.given_back && e.screen.iter().any(|l| l.starts_with(&format!("✓ installed toolchain {}", manifest.id))), "{e:?}");
    // As lines, every step is told, however short it is.
    let b = site.place("b");
    let ran = b.raw(&rack, &b.home, &["toolchain", "install", &manifest.id]);
    in_order(&ran.stderr, &["[3/5] unpack  done", "[4/5] try tools  started", "[4/5] try tools  done: Bazel, the compiler and AnTT run", "[5/5] install  done", &format!("✓ installed toolchain {}", manifest.id)]);
    assert_eq!(ran.code, 0, "{ran:?}");
    a.rack(&rack, 0, &["toolchain", "default", &manifest.id]);
    let work = a.work();
    a.cli(&rack, &work, 0, &["init", "seen", "--kind", "bin"]);
    let project = work.join("seen");

    // A lock can be over before its steps are drawn.
    for (args, step) in [(&["lock"][..], None), (&["check"], Some("◐ check")), (&["build"], Some(" of ")), (&["test"], Some(" of "))] {
        let began = Instant::now();
        let mut s = shown(&project, args);
        if let Some(step) = step {
            s.sees_within(LONG, step).sees_within(LONG, "Ctrl-C cancel");
        }
        let e = s.end_within(LONG);
        println!("rack {}: {:.0?}", args.join(" "), began.elapsed());
        assert!(e.code == 0 && e.given_back && e.screen.iter().any(|l| l.starts_with("✓ ")) && !e.screen.iter().any(|l| l.contains("Ctrl-C cancel")), "{args:?}: {e:?}");
    }

    // Cancelled in the middle, a build ends at once, with every process of it, and the next one works.
    let main = project.join("src/main.rt");
    fs::write(&main, fs::read_to_string(&main).unwrap() + "\n").unwrap();
    let mut s = shown(&project, &["build"]);
    s.sees_within(LONG, "›◐ build").sees_within(LONG, " of ").types("\x03");
    let pressed = Instant::now();
    let e = s.end();
    assert!(e.code == 130 && e.given_back && pressed.elapsed() < Duration::from_secs(8), "after {:?}: {e:?}", pressed.elapsed());

    // A program reads how far a build is, and the answer last.
    let ran: Ran = a.scoped(&rack, &project, &["--json", "build"]).output().expect("systemd-run").into();
    let records: Vec<Value> = ran.stdout.lines().map(|l| serde_json::from_str(l).unwrap_or_else(|e| panic!("{l:?}: {e}"))).collect();
    let far: Vec<(u64, u64)> = records.iter().filter(|r| r["unit"] == "actions").map(|r| (r["done"].as_u64().unwrap(), r["total"].as_u64().unwrap())).collect();
    assert!(far.len() > 1 && far.iter().all(|(done, total)| done <= total) && far.windows(2).all(|w| w[0].0 <= w[1].0), "{far:?}");
    let last = records.last().unwrap();
    assert!(ran.code == 0 && ran.stderr.is_empty() && last["type"] == "result" && last["result"]["proofsChecked"] == true, "{ran:?}");

    // As lines: each step, and how far the build is.
    let ran = a.raw(&rack, &project, &["verify"]);
    in_order(&ran.stderr, &["[1/3] inputs  started", "[2/3] proofs  started", "[2/3] proofs  done: each checked from scratch", "[3/3] trust report  done", "✓ checked every proof of seen from scratch"]);
    assert!(ran.code == 0 && ran.stderr.lines().any(|l| l.starts_with("[2/3] proofs  ") && l.contains(" of ")), "{ran:?}");
    Ok(())
}
