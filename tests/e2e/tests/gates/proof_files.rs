//! The proof files that rack verify keeps, read by Rattle's own recheck, which trusts neither the compiler nor rack: it
//! passes on what rack left of a program, and fails once a byte of that is changed.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Instant;

use rack_e2e::*;
use rack_registrytest::{Catalog, Outcome, SyntheticToolchain, record};
use rack_schema::Status;

/// The program of Rattle's tests whose claim its recheck has.
const PROGRAM: &str = "cat";

/// Runs `recheck.sh` of Rattle's source on the folders that the program's list names, in its order.
fn recheck(rattle: &Path, core: &Path, antt: &Path, kept: &Path, output: &str, work: &Path) -> Ran {
    let started = Instant::now();
    let list = fs::read_to_string(kept.join(format!("{PROGRAM}.order"))).unwrap();
    let jobs = std::thread::available_parallelism().map_or(4, |n| n.get()).to_string();
    let ran: Ran = Command::new(rattle.join("bootstrap/recheck/recheck.sh"))
        .args([PROGRAM, output])
        .args(list.lines().map(|at| kept.join(at)))
        .env("ANTT", antt)
        .env("ANTT_CORE", core)
        .env("WORK", work)
        .env("JOBS", jobs)
        .output()
        .unwrap()
        .into();
    eprintln!("the recheck ended with {} after {} s", ran.code, started.elapsed().as_secs());
    ran
}

pub fn rattle_checks_the_kept_proof_files_again() -> Outcome {
    let (rack, archive) = real_toolchain()?;
    let given = |name: &str| std::env::var_os(name).map(|path| PathBuf::from(path).canonicalize().unwrap_or_else(|e| panic!("{name}: {e}")));
    let (Some(rattle), Some(core)) = (given("RACK_E2E_RATTLE"), given("RACK_E2E_ANTT_CORE")) else {
        return Err("needs RACK_E2E_RATTLE, the folder rattle of the source that the toolchain is built from, and RACK_E2E_ANTT_CORE, the antt-core built from that source".into());
    };
    let origin = public_origin()?;
    let (manifest, issued) = (manifest_of(&archive), a_minute_ago());
    let toolchain = publish_toolchain(&origin, &manifest, &archive, issued);
    let other = SyntheticToolchain::new("0.9.0");
    let other = record(&other.manifest, &other.archive(), Status::Active, issued);
    deploy(&origin, &Catalog { sequence: 1, issued, previous: None, toolchains: vec![toolchain, other], cans: vec![], files: vec![], before: None, before_cans: None });
    // The host needs its memory for the proofs.
    drop(archive);
    let site = Site::new("e2e-proof-files", &origin);
    let a = site.place("a");
    a.rack(&rack, 0, &["toolchain", "install", &manifest.id]);
    a.rack(&rack, 0, &["toolchain", "default", &manifest.id]);

    let work = a.work();
    a.cli(&rack, &work, 0, &["init", PROGRAM, "--kind", "bin"]);
    let project = work.join(PROGRAM);
    let source = rattle.join("tests/programs").join(PROGRAM);
    for folder in ["src", "specs", "proofs"] {
        fs::remove_dir_all(project.join(folder)).unwrap();
        copy_into(&[source.join(folder)], &project);
    }
    a.cli(&rack, &project, 0, &["lock"]);

    let kept = work.join("kept");
    let started = Instant::now();
    let verified = a.cli(&rack, &project, 0, &["verify", "--proof-files", kept.to_str().unwrap()]);
    assert!(verified["proofsChecked"] == true && verified["proofFilesPath"] == kept.to_str().unwrap(), "{verified}");
    let all = files(&kept);
    let bytes: u64 = all.keys().map(|f| fs::metadata(kept.join(f)).unwrap().len()).sum();
    eprintln!("verify kept {} files of {} MB after {} s", all.len(), bytes / 1_000_000, started.elapsed().as_secs());
    let list = fs::read_to_string(kept.join(format!("{PROGRAM}.order"))).unwrap();
    let steps: Vec<&str> = list.lines().collect();
    assert!(steps[0] == "rattle/bazel/checked_linux_logic" && steps[steps.len() - 2..] == ["cat/cat.theorem.cache", "cat/cat.verdict.cache"], "{list}");
    assert!(steps.contains(&"rattle/library/core/core.theorem.cache") && steps.contains(&"rattle/library/std/std.contracts.cache"), "{list}");
    let beside: Vec<_> = fs::read_dir(&work).unwrap().map(|e| e.unwrap().file_name()).filter(|n| n != PROGRAM && n != "kept").collect();
    assert!(beside.is_empty(), "verify left {beside:?} beside the folder");

    let antt = a.home.join("data/rattlerack/toolchains").join(&manifest.id).join("bin/antt");
    let (made, rechecks) = (work.join("rechecked"), work.join("rechecks"));
    fs::create_dir(&rechecks).unwrap();
    let whole = recheck(&rattle, &core, &antt, &kept, made.to_str().unwrap(), &rechecks.join("whole"));
    assert!(whole.code == 0 && made.is_file(), "the recheck of what rack kept: {}\n{}", last_lines(&whole.stdout, 20), last_lines(&whole.stderr, 40));

    // The largest file of the program's own proof, with one byte changed of what it proves: its items, which come right after
    // the line of its header that begins with `--@ body `. What a file only shows a reader comes later, and no recheck reads that.
    let theorem = kept.join("cat/cat.theorem.cache");
    let file = files(&theorem).into_keys().filter(|f| f.extension().is_some_and(|e| e == "oantt")).max_by_key(|f| fs::metadata(theorem.join(f)).unwrap().len()).unwrap();
    let file = theorem.join(file);
    let mut data = fs::read(&file).unwrap();
    let header = data.windows(9).position(|w| w == b"--@ body ").expect("a checked file has a body");
    let items = header + data[header..].iter().position(|b| *b == b'\n').expect("the header's line ends") + 1;
    data[items + 8] ^= 1;
    fs::write(&file, data).unwrap();
    let altered = recheck(&rattle, &core, &antt, &kept, "-", &rechecks.join("altered"));
    assert!(altered.code != 0, "the recheck passed on a proof file that was changed: {}", file.display());
    eprintln!("with {} changed: {}", file.display(), last_lines(&altered.stderr, 5));
    Ok(())
}
