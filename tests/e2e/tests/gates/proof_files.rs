//! The proof files that rack verify keeps, read by Rattle's own recheck, which trusts neither the compiler nor rack: it
//! passes on what rack left of a program, and fails once a byte of that is changed.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Instant;

use rack_e2e::*;
use rack_registrytest::{Catalog, Origin, Outcome, SyntheticToolchain, record};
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

/// A user whose rack has the real toolchain from a catalog of its own, with the folder that their projects are in.
struct User {
    rack: PathBuf,
    toolchain: String,
    /// Whether its rules let a program of several builds keep its proof files.
    several: bool,
    a: Place,
    work: PathBuf,
    // They last as long as the user does.
    _site: Site,
    _origin: Origin,
}

/// The memory that a host needs for the proofs of the toolchain's library, whose largest steps take over 8 GB each beside what the run writes.
const LEAST_MEMORY: u64 = 20 << 30;

/// Why a host of this much memory proves no library here, if it is too small.
fn too_small(memory: u64) -> Option<String> {
    let gib = |bytes: u64| bytes as f64 / (1u64 << 30) as f64;
    (memory < LEAST_MEMORY).then(|| format!("needs a host with {:.0} GiB of memory for the proofs of the toolchain's library: this one has {:.1}", gib(LEAST_MEMORY), gib(memory)))
}

fn host_memory() -> u64 {
    let info = fs::read_to_string("/proc/meminfo").expect("Linux tells its memory");
    let kib = info.lines().find_map(|l| l.strip_prefix("MemTotal:")?.trim().strip_suffix(" kB")).expect("the memory of the host");
    kib.parse::<u64>().expect("a number of KiB") << 10
}

impl User {
    fn new(name: &str) -> Result<User, String> {
        if let Some(why) = too_small(host_memory()) {
            return Err(why);
        }
        let (rack, archive) = real_toolchain()?;
        let origin = public_origin()?;
        let (manifest, issued) = (manifest_of(&archive), a_minute_ago());
        let toolchain = publish_toolchain(&origin, &manifest, &archive, issued);
        let other = SyntheticToolchain::new("0.9.0");
        let other = record(&other.manifest, &other.archive(), Status::Active, issued);
        deploy(&origin, &Catalog { sequence: 1, issued, previous: None, toolchains: vec![toolchain, other], cans: vec![], files: vec![], before: None, before_cans: None });
        // The host needs its memory for the proofs.
        drop(archive);
        let site = Site::new(name, &origin);
        let a = site.place("a");
        a.rack(&rack, 0, &["toolchain", "install", &manifest.id]);
        a.rack(&rack, 0, &["toolchain", "default", &manifest.id]);
        let work = a.work();
        Ok(User { rack, toolchain: manifest.id, several: manifest.bazel.build_flags.iter().any(|f| f == rack_bazel::KEEPS_PROOF_FILES), a, work, _site: site, _origin: origin })
    }

    /// Makes the program `name` of the sources in `source`, by itself or, for `several` builds, in a workspace where it uses a library that is
    /// large by its rack.toml. It has rack verify it and keep its proof files in the folder that this returns. The list for a recheck names the
    /// logic, the library, what it uses and its own steps, and each folder in it holds a file.
    fn verify(&self, name: &str, source: &Path, several: bool) -> PathBuf {
        let top = if several { self.work.join("ws") } else { self.work.clone() };
        let cli = |dir: &Path, args: &[&str]| self.a.cli(&self.rack, dir, 0, args);
        if several {
            fs::create_dir(&top).unwrap();
            fs::write(top.join("rack-workspace.toml"), "schema = 1\nmembers = []\n").unwrap();
            cli(&top, &["init", LARGE, "--kind", "lib"]);
            edit(&top.join(LARGE).join("rack.toml"), "[dependencies]", "large = true\n\n[dependencies]");
        }
        cli(&top, &["init", name, "--kind", "bin"]);
        let project = top.join(name);
        for folder in ["src", "specs", "proofs"] {
            fs::remove_dir_all(project.join(folder)).unwrap();
            copy_into(&[source.join(folder)], &project);
        }
        if several {
            cli(&project, &["add", &format!("{LARGE}@0.1.0")]);
        }
        cli(&project, &["lock"]);
        let kept = self.work.join("kept");
        let started = Instant::now();
        let verified = cli(&project, &["verify", "--proof-files", kept.to_str().unwrap()]);
        assert!(verified["proofsChecked"] == true && verified["proofFilesPath"] == kept.to_str().unwrap(), "{verified}");
        let all = files(&kept);
        let bytes: u64 = all.keys().map(|f| fs::metadata(kept.join(f)).unwrap().len()).sum();
        eprintln!("verify kept {} files of {} MB after {} s", all.len(), bytes / 1_000_000, started.elapsed().as_secs());
        let list = fs::read_to_string(kept.join(format!("{name}.order"))).unwrap();
        let steps: Vec<&str> = list.lines().collect();
        assert!(steps[0] == "rattle/bazel/checked_linux_logic" && steps[steps.len() - 2..] == [format!("{name}/{name}.theorem.cache"), format!("{name}/{name}.verdict.cache")], "{list}");
        assert!(steps.contains(&"rattle/library/core/core.theorem.cache") && steps.contains(&"rattle/library/std/std.contracts.cache"), "{list}");
        for step in &steps {
            assert!(all.keys().any(|f| f.starts_with(step)), "{step} holds no file");
        }
        let report = fs::read_to_string(text(&verified["trustReportPath"])).unwrap();
        // The library, the large member and the program.
        assert_eq!(report.contains("It was proved in 3 builds, one after another. The first proved the standard library and logic."), several, "{report}");
        for step in ["contracts", "theorem", "typing"] {
            assert_eq!(steps.contains(&format!("{LARGE}/{LARGE}.{step}.cache").as_str()), several, "{list}");
        }
        let made = if several { "ws" } else { name };
        let beside: Vec<_> = fs::read_dir(&self.work).unwrap().map(|e| e.unwrap().file_name()).filter(|n| n != made && n != "kept").collect();
        assert!(beside.is_empty(), "verify left {beside:?} beside the folder");
        kept
    }
}

/// The library that has a build of its own where a program is proved in several.
const LARGE: &str = "roomy";

/// rack verify keeps the proof files of a small program with the real toolchain.
pub fn verify_keeps_the_proof_files() -> Outcome {
    let user = User::new("e2e-keeps-proof-files")?;
    user.verify("echo", &Path::new(env!("CARGO_MANIFEST_DIR")).join("testdata/echo"), false);
    Ok(())
}

/// So it does of a program that takes several builds, each step's from the build that ran it.
pub fn several_builds_keep_the_proof_files() -> Outcome {
    let user = User::new("e2e-several-builds")?;
    if !user.several {
        return Err(format!("needs a toolchain whose rules can keep the proof files of several builds: {} cannot", user.toolchain));
    }
    user.verify("echo", &Path::new(env!("CARGO_MANIFEST_DIR")).join("testdata/echo"), true);
    Ok(())
}

/// What a recheck reads is the same from several builds as from one, so it is given those of several where the toolchain can keep them.
pub fn rattle_checks_the_kept_proof_files_again() -> Outcome {
    let given = |name: &str| std::env::var_os(name).map(|path| PathBuf::from(path).canonicalize().unwrap_or_else(|e| panic!("{name}: {e}")));
    let (Some(rattle), Some(core)) = (given("RACK_E2E_RATTLE"), given("RACK_E2E_ANTT_CORE")) else {
        return Err("needs RACK_E2E_RATTLE, the folder rattle of the source that the toolchain is built from, and RACK_E2E_ANTT_CORE, the antt-core built from that source".into());
    };
    let user = User::new("e2e-proof-files")?;
    let kept = user.verify(PROGRAM, &rattle.join("tests/programs").join(PROGRAM), user.several);

    let antt = user.a.home.join("data/rattlerack/toolchains").join(&user.toolchain).join("bin/antt");
    let work = &user.work;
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
