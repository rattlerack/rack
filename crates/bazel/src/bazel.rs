//! Bazel run in the sandbox, and its results read for rack: a proof that does not check fails
//! as a proof failure, a failing test as a test failure.

use std::collections::BTreeMap;
use std::fs::File;
use std::io::{self, BufRead, BufReader, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use rack_progress::{Progress, Unit};
use rack_failure::{Code, Error, Result};
use rack_schema::ToolchainManifest;
use rack_schema::names::{can_of_module, module_name};
use rack_transport::Cancel;
use serde::Deserialize;

use crate::report;
use crate::confine::MAX_EXPORTED;
use crate::spec::{GIVEN_PATH, Gather, Limits, RunResult, SCRATCH_PATH, SIZES, TOOLCHAIN_PATH, Confine, Sink, Spec, Told, Tree, no_answer, unfinished};

/// A Bazel workspace that an installed toolchain builds in a sandbox.
#[derive(Debug, Clone)]
pub struct Workspace {
    /// The installed toolchain's folder on the host.
    pub toolchain: PathBuf,
    /// Its toolchain.json.
    pub manifest: ToolchainManifest,
    /// The project folder, copied into the sandbox's workspace.
    pub input: PathBuf,
    /// The content-addressed archive cache, bound at /cas.
    pub cas: Option<PathBuf>,
    /// Index registries, by folder inside the sandbox ([`Confine::root`] comes before it), that Bazel reads before the toolchain's own.
    pub registries: Vec<String>,
    /// Bounds Bazel's parallel actions and the CPUs it plans for.
    pub jobs: i32,
    /// The memory Bazel plans for.
    pub memory_mb: i64,
    pub limits: Limits,
    /// Links made in the workspace before Bazel runs ([`Spec::links`]).
    pub links: BTreeMap<String, String>,
    /// Where a build reports how far it is.
    pub progress: Progress,
    /// The proof results that a build may take, or none: then every step runs but the toolchain's own.
    pub results: Option<KeptResults>,
    /// Compiled code that builds share, or none: then all is compiled here.
    pub shared: Option<Shared>,
    /// A script, by its path inside the sandbox ([`Confine::root`] comes before it), that runs each test program
    /// in its place, to choose among its tests or to watch them. What is built does not depend on it.
    pub run_under: Option<String>,
    /// The path under /scratch where that script writes the name of each test that takes long, as it does.
    pub slow_tests: Option<String>,
    /// Whether what a target has checked beside its files is part of a build: the tests' proofs of a program, and with them
    /// those of every library below it.
    pub validations: bool,
    /// Whether every step's proof files are gathered: all that AnTT checked in it, by which another program can check it again; and
    /// then where the toolchain's logic and library have their proofs from, since the toolchain comes without those files.
    pub proof_files: Option<LibraryProofs>,
    /// Whether the library is compiled here, all of it. Otherwise a build takes the interfaces that the toolchain comes with, where it has them.
    /// Where proof files are kept, [`LibraryProofs`] says it.
    pub compiles_library: bool,
}

/// Where a run that keeps the proof files has the proofs of the toolchain's logic and library from, and the interfaces of the
/// library: never from the toolchain.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LibraryProofs {
    /// They are made in the run.
    Here,
    /// They are made in the run, and each step's results are gathered, for later runs.
    Recorded,
    /// They are taken from this folder, which has what a run before this one recorded, each step's in a folder named by its key.
    Given(PathBuf),
}

/// The option of a toolchain's rules, as its build flags turn it off, by which a build that takes the library's results keeps the
/// proof files of the steps that it runs itself.
pub const KEEPS_PROOF_FILES: &str = "--define=caches=drop";

/// Where a toolchain keeps the recorded results of its logic and library, by path from its folder.
const RECORDED: &str = "rattle/build/checked";

/// Proof results kept from earlier builds, for a build to take.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct KeptResults {
    /// Folders of records, each by the name it has at /given, in the order that a step looks in them.
    pub folders: Vec<(String, PathBuf)>,
    /// Whether the build's own are exported, for the host to keep. Never where a project's code runs.
    pub gather: bool,
}

/// What a build's steps gave, in Bazel's own cache, for other builds with the same toolchain to take: a step whose
/// inputs and command are the same is not run again. The steps that `KeptResults` covers are never among them, since
/// the rules keep those out of the cache.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Shared {
    /// Fills an empty cache, which is exported as [`Shared::exported`] says.
    Make,
    /// Takes from the cache in this folder. The build has a copy of its own in the scratch, which goes with it: Bazel writes to
    /// the cache that it reads, and nothing of one build may reach another through it.
    Take(PathBuf),
}

/// The cache's folder under /scratch, and its name at /given.
const SHARED: &str = "shared";

impl Shared {
    /// Where the cache that a build made lies in its export folder.
    pub fn exported(export_dir: &Path) -> PathBuf {
        export_dir.join("trees").join(SHARED)
    }
}

impl KeptResults {
    /// Where a build finds the folder of this name, under the sandbox's root.
    pub fn inside(name: &str) -> String {
        format!("{GIVEN_PATH}/{name}")
    }
}

/// What ends the name of the folder in which each proof step leaves its record, beside its output.
pub const RECORD_SUFFIX: &str = ".record";
/// What the folder that a proof step leaves its proof files in is named after its output: AnTT's checked files.
pub const PROOF_FILES_SUFFIX: &str = ".cache";
/// The folder of the proof files of the logic, by its path in Bazel's folder for the module rattle: Linux's, which has the base's in it.
pub const LINUX_LOGIC: &str = "bazel/checked_linux_logic";

// Paths, under /scratch, of what Bazel writes besides the workspace.
const BAZEL_ROOT: &str = "/scratch/bazel";
/// Bazel's build event protocol file, relative to /scratch.
pub const EVENTS_LOG: &str = "events.json";

/// The most files that the export of a run with its proof files may hold. The library's and the logic's are about 8,000
/// with toolchain 0.27.376, and a crate of a project adds some hundreds, so this is room for several hundred crates; the
/// scratch bounds the bytes.
const MAX_PROOF_FILES: usize = 1 << 18;

/// The actions that check proofs: the rules label each "Checking the ... of" (contracts, theorem,
/// typing, verdict) or "Checking the antt library". A build that fails in one of them failed a
/// proof.
pub const PROOF_MNEMONICS: [&str; 5] = ["RattleContracts", "RattleTheorem", "RattleTyping", "RattleVerdict", "AnttCheck"];

/// `^(@[A-Za-z0-9_.+~-]*|@@[A-Za-z0-9_.+~-]+)?//[A-Za-z0-9_./+-]*(:[A-Za-z0-9_.+=,@~-]+)?$`.
fn target_label(t: &str) -> bool {
    let repo_char = |c: char| c.is_ascii_alphanumeric() || "_.+~-".contains(c);
    // `@@` begins a repository's own name, which the root module need not know.
    let rest = match t.strip_prefix("@@").or(t.strip_prefix('@')) {
        Some(r) => {
            let end = r.find("//").unwrap_or(r.len());
            if !r[..end].chars().all(repo_char) || (t.starts_with("@@") && end == 0) {
                return false;
            }
            &r[end..]
        }
        None => t,
    };
    let Some(rest) = rest.strip_prefix("//") else { return false };
    let (package, name) = match rest.split_once(':') {
        Some((p, n)) => (p, Some(n)),
        None => (rest, None),
    };
    package.chars().all(|c| c.is_ascii_alphanumeric() || "_./+-".contains(c)) && name.is_none_or(|n| !n.is_empty() && n.chars().all(|c| c.is_ascii_alphanumeric() || "_.+=,@~-".contains(c)))
}

/// Go's path.Clean has nothing to change in an absolute path exactly when it has no empty, "."
/// or ".." segment and no trailing slash.
fn clean_absolute(p: &str) -> bool {
    p == "/" || (p.starts_with('/') && p[1..].split('/').all(|s| !s.is_empty() && s != "." && s != ".."))
}

/// The most that Bazel lets one action say, less than its own bound of 1 GiB.
const MOST_SAID: i64 = (1 << 30) - 1024;

impl Workspace {
    fn validate(&self, targets: &[String]) -> Result<()> {
        if self.toolchain.as_os_str().is_empty() || self.input.as_os_str().is_empty() {
            return Err(Error::new(Code::Internal, "a workspace needs a toolchain, its manifest and an input folder"));
        }
        if self.jobs <= 0 || self.memory_mb <= 0 {
            return Err(Error::new(Code::Internal, "a workspace needs positive jobs and memory"));
        }
        if targets.is_empty() {
            return Err(Error::new(Code::Internal, "nothing to build"));
        }
        for t in targets {
            if !target_label(t) {
                return Err(Error::new(Code::InvalidArgument, format!("{t:?} is not a Bazel target label")));
            }
        }
        for r in &self.registries {
            if !clean_absolute(r) {
                return Err(Error::new(Code::Internal, format!("registry {r:?} is not a clean absolute path inside the sandbox")));
            }
        }
        Ok(())
    }

    fn startup(&self, root: &str) -> Vec<String> {
        [
            format!("{root}{TOOLCHAIN_PATH}/{}", self.manifest.tools.bazel),
            "--batch".into(),
            format!("--output_user_root={root}{BAZEL_ROOT}"),
            "--nosystem_rc".into(),
            "--nohome_rc".into(),
            "--noworkspace_rc".into(),
            "--host_jvm_args=-XX:ParallelGCThreads=2".into(),
            "--host_jvm_args=-XX:ConcGCThreads=1".into(),
            "--host_jvm_args=-XX:CICompilerCount=2".into(),
            // Java sizes its other pools by the processors it finds, which are the host's.
            format!("--host_jvm_args=-XX:ActiveProcessorCount={}", self.jobs),
        ]
        .into()
    }

    fn resolution(&self, root: &str) -> Vec<String> {
        let mut argv: Vec<String> = self.registries.iter().map(|r| format!("--registry=file://{root}{r}")).collect();
        argv.extend([
            format!("--registry=file://{root}{TOOLCHAIN_PATH}/{}", self.manifest.bazel.registry),
            format!("--distdir={root}{TOOLCHAIN_PATH}/{}", self.manifest.bazel.distdir),
            // Each archive is read from a file as it is, and a build ends with its scratch: a cache would hold them once more, in memory.
            "--repository_cache=".into(),
            "--lockfile_mode=update".into(),
            "--remote_cache=".into(),
            "--remote_executor=".into(),
            "--bes_backend=".into(),
        ]);
        argv
    }

    /// The Bazel command line for a command on targets: the toolchain's Bazel, in batch mode, reading
    /// no rc file, with its output under the scratch tmpfs, the registries and archives served
    /// from files, no remote cache, execution or event service, and the toolchain's adapter flags,
    /// which keep proofs checked. `root` is the sandbox's ([`Confine::root`]).
    pub fn argv(&self, root: &str, command: &str, targets: &[String]) -> Vec<String> {
        let jobs = self.jobs.to_string();
        let mut argv = self.startup(root);
        argv.extend([command.to_string(), "--color=no".into(), "--curses=no".into()]);
        argv.extend(self.resolution(root));
        argv.extend([
            format!("--jobs={jobs}"),
            // Bazel's thread pools are sized to the jobs, so that its threads fit the sandbox's
            // pids.max (cgroup v2 counts every thread). The globbing and CPU-heavy pools have
            // hidden flags in the pinned Bazel; without Skymeld, symlinks are planted eagerly,
            // with no pool of threads of their own.
            format!("--loading_phase_threads={jobs}"),
            format!("--legacy_globbing_threads={jobs}"),
            format!("--experimental_skyframe_cpu_heavy_skykeys_thread_pool_size={jobs}"),
            "--noexperimental_merged_skyframe_analysis_execution".into(),
            format!("--local_resources=cpu={jobs}"),
            format!("--local_resources=memory={}", self.memory_mb),
            "--incompatible_strict_action_env".into(),
            // The C compiler of a Mac needs it in each step that compiles or links C.
            #[cfg(target_os = "macos")]
            "--action_env=SDKROOT".into(),
            // Each action runs in Bazel's process-wrapper sandbox, a tree of its declared
            // inputs. Bazel's linux-sandbox would mount a sysfs, which the kernel refuses inside
            // rack's sandbox, where no sysfs is visible; rack's sandbox is the confinement
            // either way.
            "--spawn_strategy=processwrapper-sandbox".into(),
            format!("--build_event_json_file={root}{SCRATCH_PATH}/{EVENTS_LOG}"),
            // Bazel leaves out all of an action's output past this size, 1 MiB by default, and a
            // proof's message can be longer. Half of what the sandbox may write leaves room for
            // the rest of the build's.
            format!("--experimental_ui_max_stdouterr_bytes={}", self.limits.output_bytes.map_or(MOST_SAID, |most| (most / 2).min(MOST_SAID))),
        ]);
        argv.extend(self.manifest.bazel.build_flags.iter().cloned());
        if let Some(r) = &self.results {
            // After the toolchain's flags, which turn it off: the last one counts.
            argv.push(format!("--define=reuse={}", r.folders.iter().map(|(name, _)| format!("{root}{}", KeptResults::inside(name))).collect::<Vec<_>>().join(":")));
        }
        if self.results.as_ref().is_some_and(|r| !r.gather) {
            // Each step would leave its results a second time, for nobody.
            argv.push("--define=record=off".into());
        }
        if self.compiles_library {
            // After the toolchain's flags too, one of which has the library's interfaces taken; and before what says how the builds of a
            // run that keeps proof files share the library that the first of them compiled.
            argv.push("--define=compiled=off".into());
        }
        if let Some(library) = &self.proof_files {
            // After the toolchain's flags, by which the logic's and the library's results are taken, and the library's interfaces.
            let options = match library {
                LibraryProofs::Here => &["checked=off", "compiled=off"][..],
                LibraryProofs::Recorded => &["checked=record", "compiled=record"],
                LibraryProofs::Given(_) => &["checked=take", "compiled=take", "caches=keep"],
            };
            argv.extend(options.iter().map(|option| format!("--define={option}")));
        }
        if !self.validations {
            argv.push("--norun_validations".into());
        }
        if self.shared.is_some() {
            argv.push(format!("--disk_cache={root}{SCRATCH_PATH}/{SHARED}"));
        }
        if let Some(script) = self.run_under.as_ref().filter(|_| command == "test") {
            argv.push(format!("--run_under={root}{script}"));
        }
        if command == "test" {
            // The runner's own argument, for which 0 is none; Bazel has no word for that.
            argv.push(format!("--test_arg={}", self.limits.test_time.map_or(0, |t| t.as_secs())));
            argv.push(format!("--test_timeout={}", NO_TIMEOUT.as_secs()));
        }
        argv.push("--".into());
        argv.extend(targets.iter().cloned());
        argv
    }

    /// The command line that writes the workspace's module graph as JSON: Bazel resolves it from
    /// the same registries, archives and adapter flags as a build, with what `bazel mod` accepts
    /// of a build's flags.
    pub fn mod_argv(&self, root: &str) -> Vec<String> {
        let jobs = self.jobs.to_string();
        let mut argv = self.startup(root);
        argv.extend(["mod".to_string(), "graph".into(), "--output=json".into(), "--color=no".into(), "--curses=no".into()]);
        argv.extend(self.resolution(root));
        argv.extend([format!("--loading_phase_threads={jobs}"), format!("--legacy_globbing_threads={jobs}")]);
        argv.extend(self.manifest.bazel.build_flags.iter().cloned());
        argv
    }

    fn spec(&self, command: Vec<String>) -> Spec {
        Spec { toolchain: Some(self.toolchain.clone()), input: Some(self.input.clone()), cas: self.cas.clone(), command, limits: self.limits, links: self.links.clone(), watch_room: true, ..Spec::default() }
    }

    #[allow(clippy::too_many_arguments)]
    fn invoke(&self, cancel: &Cancel, s: &dyn Confine, wanted: Wanted, results: &[String], trees: Vec<Tree>, export_dir: &Path) -> (Option<Outcome>, Result<()>) {
        let Wanted { command, targets, tests } = wanted;
        if let Err(e) = self.validate(&targets) {
            return (None, Err(e));
        }
        // The sandbox bounds the output, so all of it is kept.
        let diagnostics = Arc::new(Mutex::new(Followed::new(self.progress.clone())));
        let mut spec = self.spec(self.argv(s.root(), command, &targets));
        spec.results = results.to_vec();
        spec.logs = vec![EVENTS_LOG.into()];
        let test_logs: BTreeMap<String, String> = tests.iter().map(|t| (t.clone(), test_log(t))).collect();
        spec.logs.extend(test_logs.values().cloned());
        let test_lists: BTreeMap<String, String> = tests.iter().filter(|_| self.run_under.is_some()).map(|t| (t.clone(), test_list(t))).collect();
        spec.logs.extend(test_lists.values().cloned());
        spec.trees = trees;
        if let Some(at) = self.slow_tests.clone().filter(|_| command == "test") {
            let progress = self.progress.clone();
            spec.told = Some(Told { at, to: Arc::new(move |test| progress.note(format!("{test} has been running for over a minute"))) });
        }
        if let Some(r) = &self.results {
            spec.given = r.folders.iter().cloned().collect();
        }
        let records = (self.results.as_ref().is_some_and(|r| r.gather) || self.proof_files == Some(LibraryProofs::Recorded)).then_some(RECORD_SUFFIX);
        // The logic's files are its result, so a build that takes it has links there, and the one that made it left the files.
        let logic = matches!(self.proof_files, Some(LibraryProofs::Here | LibraryProofs::Recorded)).then_some(LINUX_LOGIC);
        let files = self.proof_files.is_some().then_some(PROOF_FILES_SUFFIX);
        let suffixes: Vec<String> = records.into_iter().chain(files).chain(logic).map(String::from).collect();
        if !suffixes.is_empty() {
            spec.gather = Some(Gather { under: OUTPUTS.into(), suffixes, most: if self.proof_files.is_some() { MAX_PROOF_FILES } else { MAX_EXPORTED } });
        }
        if let Some(LibraryProofs::Given(folder)) = &self.proof_files {
            spec.over_toolchain = Some((RECORDED.into(), folder.clone()));
        }
        match &self.shared {
            None => {}
            Some(Shared::Make) => spec.trees.push(Tree { path: SHARED.into(), always: false }),
            Some(Shared::Take(from)) => {
                spec.given.insert(SHARED.into(), from.clone());
                spec.copies.insert(SHARED.into(), format!("{GIVEN_PATH}/{SHARED}"));
            }
        }
        spec.sizes = Some(format!("{OUTPUTS}/external"));
        spec.export_dir = Some(export_dir.to_path_buf());
        spec.stdout = Some(diagnostics.clone() as Sink);
        spec.stderr = Some(diagnostics.clone() as Sink);
        let res = match s.run(cancel, &spec) {
            Ok(r) => r,
            Err(e) => return (None, Err(e)),
        };
        let diag = String::from_utf8_lossy(&diagnostics.lock().unwrap().all).into_owned();
        let left = |files: BTreeMap<String, String>| files.into_iter().map(|(t, file)| (t, export_dir.join("logs").join(file))).filter(|(_, file)| file.exists()).collect();
        let mut o = Outcome { result: res, failed_actions: vec![], tests: BTreeMap::new(), diagnostics: diag, test_logs: left(test_logs), test_lists: left(test_lists), export_dir: Some(export_dir.to_path_buf()), sizes: BTreeMap::new() };
        match read_sizes(export_dir) {
            Ok(sizes) => o.sizes = sizes,
            Err(e) => return (Some(o), Err(e)),
        }
        if let Some(e) = o.result.watchdog_ended(&format!("bazel {command}"), &self.limits) {
            let e = e.with("diagnostics", report::plain(&last_lines(&o.diagnostics, 20)));
            return (Some(o), Err(e));
        }
        // Before the build events, which Bazel may have left half written, and before any action's own
        // failure: a proof step that a limit stopped refutes no proof, and Bazel ended by a signal says nothing of any.
        if let Some(e) = o.result.limit_reached(&format!("bazel {command}"), &self.limits, self.jobs, &o.diagnostics).or_else(|| o.result.without_answer(&format!("bazel {command}"), &o.diagnostics)) {
            let e = e.with("exitCode", i64::from(o.result.exit_code));
            return (Some(o), Err(e));
        }
        let events = match read_events(&export_dir.join("logs").join(EVENTS_LOG)) {
            Ok(ev) => ev,
            Err(e) => return (Some(o), Err(e)),
        };
        o.failed_actions = events.failed.clone();
        o.tests = events.tests.clone();
        let verdict = o.classify(command, &tests, &events).map_err(|e| o.result.near_full(e, &self.limits));
        (Some(o), verdict)
    }
}

/// Where Bazel's outputs lie, by path under /scratch.
const OUTPUTS: &str = "workspace/bazel-bin";

/// What an export says of the sizes of the outputs, by crate; nothing where it says none, as of a command that passed.
fn read_sizes(export_dir: &Path) -> Result<BTreeMap<String, u64>> {
    let data = match std::fs::read(export_dir.join(SIZES)) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(BTreeMap::new()),
        data => data.map_err(|e| Error::wrap(Code::Io, e, format!("cannot read the export's {SIZES}")))?,
    };
    let folders: BTreeMap<String, u64> = serde_json::from_slice(&data).map_err(|e| Error::wrap(Code::Internal, e, format!("the export's {SIZES} does not parse")))?;
    let name = |folder: &str| {
        let module = folder.trim_end_matches('+');
        can_of_module(module).unwrap_or(module).to_string()
    };
    Ok(folders.iter().map(|(folder, bytes)| (name(folder), *bytes)).collect())
}

/// What a run of Bazel is for: its command, the targets it builds, and those of them that are tests, which
/// have to run and pass.
struct Wanted {
    command: &'static str,
    targets: Vec<String>,
    tests: Vec<String>,
}

/// The folder, among those of the modules Bazel reads, of a can's or a workspace's member's module.
pub fn can_repo(name: &str) -> String {
    format!("{}+", module_name(name))
}

/// Where a test target's own files lie under Bazel's folder of a kind, with its name.
fn test_place(target: &str) -> (String, &str) {
    let (repo, label) = match target.strip_prefix('@').and_then(|t| t.split_once("//")) {
        Some((name, label)) => (format!("external/{}/", can_repo(name)), label),
        None => (String::new(), target.trim_start_matches("//")),
    };
    let (package, name) = label.split_once(':').unwrap_or((label, label.rsplit('/').next().unwrap_or(label)));
    let package = if package.is_empty() { String::new() } else { format!("{package}/") };
    (format!("{repo}{package}"), name)
}

/// The log Bazel keeps of a test target's run, by path under /scratch.
fn test_log(target: &str) -> String {
    let (folder, name) = test_place(target);
    format!("workspace/bazel-testlogs/{folder}{name}/test.log")
}

/// The compiler's list of the tests of a test target, NAME_test for the crate NAME, by path under /scratch.
fn test_list(target: &str) -> String {
    let (folder, name) = test_place(target);
    format!("workspace/bazel-bin/{folder}{}.tests.test-list", name.strip_suffix("_test").unwrap_or(name))
}

/// A Bazel command's result: how the sandbox ended, the actions and tests that failed, and what
/// Bazel and the tests wrote.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Outcome {
    pub result: RunResult,
    pub failed_actions: Vec<FailedAction>,
    pub tests: BTreeMap<String, String>,
    /// All that Bazel, and the compiler under it, wrote.
    pub diagnostics: String,
    /// The whole output of each test target that ran, a file under `export_dir`.
    pub test_logs: BTreeMap<String, PathBuf>,
    /// The compiler's list of each test target's tests, a file under `export_dir`, of a run that chose among them.
    pub test_lists: BTreeMap<String, PathBuf>,
    /// Holds the exported results/ and logs/.
    pub export_dir: Option<PathBuf>,
    /// Of a command that failed: how many bytes of the scratch the outputs of each crate below the root module take up, by its
    /// name: a can's, a workspace's member's, or `rattle` for the toolchain's own.
    pub sizes: BTreeMap<String, u64>,
}

/// An action that the build event protocol reports failed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FailedAction {
    pub label: String,
    pub mnemonic: String,
    /// The status that its command ended with, 128 plus the signal for one that a signal ended; `None` when Bazel tells none, as
    /// of a command that it could not run.
    pub status: Option<i32>,
}

/// The status with which the compiler and the prover refuse what they are given. No other is an answer of theirs.
const REFUSED: i32 = 1;

impl FailedAction {
    fn checks_a_proof(&self) -> bool {
        PROOF_MNEMONICS.contains(&self.mnemonic.as_str())
    }

    /// How it ended, when that is no answer: it says nothing about the code or its proofs then. A step that checks a proof
    /// answers with one status alone, and of any other step only a signal, or that it could not start, is told apart.
    pub fn no_answer(&self) -> Option<String> {
        match self.status {
            Some(status) => no_answer(status).or_else(|| (self.checks_a_proof() && status != REFUSED).then(|| format!("ended with status {status}, which is no answer of the prover's"))),
            None => self.checks_a_proof().then(|| "failed without an answer of the prover's".into()),
        }
    }
}

impl std::fmt::Display for FailedAction {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{} ({})", self.label, self.mnemonic)
    }
}

/// Builds targets, checking every proof, and exports the results given (paths under /scratch)
/// to `export_dir`. It fails with PROOF_FAILED when a proof does not check, UNFINISHED when
/// a step was ended before it had an answer, and BUILD_FAILED for any other failure. The outcome is given whenever the sandbox ran, with or without the failure.
pub fn build(cancel: &Cancel, s: &dyn Confine, w: &Workspace, targets: &[String], results: &[String], export_dir: &Path) -> (Option<Outcome>, Result<()>) {
    w.invoke(cancel, s, Wanted { command: "build", targets: targets.to_vec(), tests: vec![] }, results, vec![], export_dir)
}

/// Builds targets as [`build`] does, and exports a folder of what it made too, a path under /scratch.
pub fn build_tree(cancel: &Cancel, s: &dyn Confine, w: &Workspace, targets: &[String], results: &[String], tree: &str, export_dir: &Path) -> (Option<Outcome>, Result<()>) {
    w.invoke(cancel, s, Wanted { command: "build", targets: targets.to_vec(), tests: vec![] }, results, vec![Tree { path: tree.into(), always: false }], export_dir)
}

/// Runs test targets with proofs checked: rattle_test's harness on the crate's tests, which rests on
/// the proofs of the crate with its tests alone. `beside` are built too, with every proof checked: the
/// crates as they ship, and the results given are exported as [`build`] does. It fails with PROOF_FAILED when a proof does not check, TEST_FAILED when a test fails or any target's
/// tests did not all run and pass, UNFINISHED when a step was ended before it had an answer, and BUILD_FAILED for any other failure.
pub fn test(cancel: &Cancel, s: &dyn Confine, w: &Workspace, beside: &[String], tests: &[String], results: &[String], export_dir: &Path) -> (Option<Outcome>, Result<()>) {
    w.invoke(cancel, s, Wanted { command: "test", targets: [beside, tests].concat(), tests: tests.to_vec() }, results, vec![], export_dir)
}

impl Outcome {
    fn classify(&self, command: &str, tests: &[String], e: &Events) -> Result<()> {
        let res = &self.result;
        // What the compiler reports, or, when it reports nothing, the start of what Bazel does.
        let detail = |err: Error| {
            let err = err.with("exitCode", i64::from(res.exit_code));
            report::compiler_error(err, &self.diagnostics)
        };
        // One target may have two actions of a kind.
        let named = |mut all: Vec<String>| {
            all.sort();
            all.dedup();
            all.join(", ")
        };
        let (ended, answered): (Vec<&FailedAction>, Vec<&FailedAction>) = self.failed_actions.iter().partition(|a| a.no_answer().is_some());
        let proofs: Vec<String> = answered.iter().filter(|a| a.checks_a_proof()).map(|a| a.to_string()).collect();
        if !proofs.is_empty() {
            return Err(detail(Error::new(Code::ProofFailed, format!("a proof does not check: {}", named(proofs)))));
        }
        // An answer of another step is worth more than that this one has none.
        if answered.is_empty() && !ended.is_empty() {
            let how = ended.iter().filter_map(|a| Some(format!("{a} {}", a.no_answer()?))).collect();
            let status = ended.iter().find_map(|a| a.status);
            return Err(unfinished(&named(how), status).with("exitCode", i64::from(res.exit_code)).with("diagnostics", report::excerpt(&self.diagnostics)));
        }
        if res.exit_code != 0 {
            if command == "test" && res.exit_code == 3 {
                return Err(self.test_detail(Error::new(Code::TestFailed, format!("tests failed: {}", failed_tests(&self.tests))))?);
            }
            if command == "test" && res.exit_code == 4 {
                return Err(detail(Error::new(Code::TestFailed, "no tests ran")));
            }
            let actions: Vec<String> = answered.iter().map(|a| a.to_string()).collect();
            if !actions.is_empty() {
                return Err(detail(Error::new(Code::BuildFailed, format!("bazel {command} failed in {}", actions.join(", ")))));
            }
            return Err(detail(Error::new(Code::BuildFailed, format!("bazel {command} failed with status {}", res.exit_code))));
        }
        if !e.finished {
            return Err(detail(Error::new(Code::BuildFailed, format!("bazel {command} exited without finishing its build events"))));
        }
        for t in tests {
            let status = self.tests.get(t).map(String::as_str).unwrap_or("");
            if status != "PASSED" {
                let status = if status.is_empty() { "did not run".to_string() } else { status.to_lowercase() };
                return Err(detail(Error::new(Code::TestFailed, format!("test {t} {status}"))));
            }
        }
        Ok(())
    }
}

impl Outcome {
    /// The names of each target's tests that passed, in the order they ran, from the tests' logs.
    pub fn passed_tests(&self) -> Result<BTreeMap<String, Vec<String>>> {
        self.test_logs.iter().map(|(target, log)| Ok((target.clone(), read_log(log)?.passed))).collect()
    }

    /// The tests that are ignored and did not run, by name, of each target.
    pub fn ignored_tests(&self) -> Result<BTreeMap<String, Vec<String>>> {
        self.test_logs.iter().map(|(target, log)| Ok((target.clone(), read_log(log)?.ignored))).collect()
    }

    /// Of a run that chose among the tests: which there are and which ran, of each target.
    pub fn chosen_tests(&self) -> Result<BTreeMap<String, Chosen>> {
        let of = |(target, list): (&String, &PathBuf)| {
            let all = read_list(list)?;
            let found = self.test_logs.get(target).map(|log| read_log(log)).transpose()?.unwrap_or_default();
            let ran = found.passed.len() + found.failures.len() + found.more;
            Ok((target.clone(), Chosen { left_out: all.iter().filter(|t| !t.ignored).count().saturating_sub(ran), all, ran, ignored: found.ignored }))
        };
        self.test_lists.iter().map(of).collect()
    }

    fn read_tests(&self) -> Result<report::Found> {
        let mut found = report::Found::default();
        for log in self.test_logs.values() {
            found.extend(read_log(log)?);
        }
        Ok(found)
    }

    /// A failure of the tests with each test that failed, from the tests' logs, or, when no log
    /// names one, the end of what they wrote.
    fn test_detail(&self, err: Error) -> Result<Error> {
        let found = self.read_tests()?;
        let err = err.with("exitCode", i64::from(self.result.exit_code));
        if !found.failures.is_empty() {
            return Ok(found.into_error(err));
        }
        let output = if found.rest.is_empty() { report::plain(&last_lines(&self.diagnostics, 20)) } else { found.rest };
        Ok(err.with("diagnostics", output))
    }
}

/// A test, as the compiler lists it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Listed {
    pub name: String,
    pub ignored: bool,
}

/// What a run that chose among a target's tests did with them.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Chosen {
    /// Every test there is.
    pub all: Vec<Listed>,
    /// How many ran, whether they passed or failed.
    pub ran: usize,
    /// The names of those chosen that are ignored, and did not run.
    pub ignored: Vec<String>,
    /// How many were not chosen that would run with all of them.
    pub left_out: usize,
}

/// Reads the compiler's list of a crate's tests: a line `ID NAME EXPECTED TEXT` for each, where EXPECTED is
/// `ignored` for one that does not run.
fn read_list(list: &Path) -> Result<Vec<Listed>> {
    let text = std::fs::read_to_string(list).map_err(|e| Error::wrap(Code::Io, e, "cannot read the compiler's list of the tests"))?;
    let read = |line: &str| {
        let mut words = line.split_whitespace().skip(1);
        let name = words.next().ok_or_else(|| Error::new(Code::Internal, format!("the compiler's list of the tests has the line {line:?}, which names none")))?;
        Ok(Listed { name: name.into(), ignored: words.next() == Some("ignored") })
    };
    text.lines().map(read).collect()
}

fn read_log(log: &Path) -> Result<report::Found> {
    let failed = |e| Error::wrap(Code::Io, e, "cannot read the tests' log");
    report::test_failures(BufReader::new(File::open(log).map_err(failed)?)).map_err(failed)
}

fn failed_tests(tests: &BTreeMap<String, String>) -> String {
    let failed: Vec<String> = tests.iter().filter(|(_, s)| *s != "PASSED").map(|(l, s)| format!("{l} {}", s.to_lowercase())).collect();
    if failed.is_empty() { "no test reported its status".into() } else { failed.join(", ") }
}

/// What rack reads from the build event protocol.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Events {
    pub failed: Vec<FailedAction>,
    pub tests: BTreeMap<String, String>,
    pub finished: bool,
}

/// The bound on the event file rack reads.
const MAX_EVENTS_BYTES: u64 = 256 << 20;

/// How long Bazel lets the tests of one crate take, which are one test to it and which it would end after 5 minutes: three years, since it has no word for
/// none. It sets a timer of this length before it starts them, and macOS refuses one of more than 100,000,000 seconds. The limit that holds, where there
/// is one, is rack's on the whole run ([`Limits::timeout`]): its clock stands still while rack is stopped.
const NO_TIMEOUT: Duration = Duration::from_secs(3 * 365 * 24 * 60 * 60);

#[derive(Deserialize, Default)]
struct RawAction {
    #[serde(default)]
    success: bool,
    #[serde(default)]
    label: String,
    #[serde(default, rename = "type")]
    kind: String,
    #[serde(default, rename = "failureDetail")]
    detail: RawDetail,
}

/// Why an action failed. The event's own exitCode is 1 for one that a signal ended, too.
#[derive(Deserialize, Default)]
struct RawDetail {
    #[serde(default)]
    spawn: RawSpawn,
}

#[derive(Deserialize, Default)]
struct RawSpawn {
    #[serde(default, rename = "spawnExitCode")]
    status: Option<i32>,
}

#[derive(Deserialize, Default)]
struct RawLabel {
    #[serde(default)]
    label: String,
}

#[derive(Deserialize, Default)]
struct RawId {
    #[serde(default, rename = "testSummary")]
    test_summary: Option<RawLabel>,
}

#[derive(Deserialize, Default)]
struct RawSummary {
    #[serde(default, rename = "overallStatus")]
    overall_status: String,
}

#[derive(Deserialize, Default)]
struct RawEvent {
    #[serde(default)]
    action: Option<RawAction>,
    #[serde(default)]
    id: RawId,
    #[serde(default, rename = "testSummary")]
    test_summary: Option<RawSummary>,
    #[serde(default)]
    finished: Option<serde_json::Value>,
}

/// Reads Bazel's JSON build events: every failed action with its label and mnemonic, each test
/// target's overall status, and whether the build finished. A missing file means Bazel did not
/// start a build.
pub(crate) fn read_events(file: &Path) -> Result<Events> {
    let mut e = Events::default();
    let f = match File::open(file) {
        Ok(f) => f,
        Err(err) if err.kind() == io::ErrorKind::NotFound => return Ok(e),
        Err(err) => return Err(Error::wrap(Code::Io, err, "cannot read Bazel's build events")),
    };
    let mut r = BufReader::new(f.take(MAX_EVENTS_BYTES));
    let mut line = Vec::new();
    loop {
        line.clear();
        let n = r.read_until(b'\n', &mut line).map_err(|err| Error::wrap(Code::Io, err, "cannot read Bazel's build events"))?;
        if n == 0 {
            return Ok(e);
        }
        let ev: RawEvent = serde_json::from_slice(&line).map_err(|err| Error::wrap(Code::BuildFailed, err, "Bazel's build events do not parse"))?;
        if let Some(a) = ev.action.filter(|a| !a.success) {
            e.failed.push(FailedAction { label: main_label(&a.label), mnemonic: a.kind, status: a.detail.spawn.status });
        }
        if let (Some(id), Some(summary)) = (ev.id.test_summary, ev.test_summary) {
            e.tests.insert(main_label(&id.label), summary.overall_status);
        }
        if ev.finished.is_some_and(|f| !f.is_null()) {
            e.finished = true;
        }
    }
}

/// A proof step as rack names it, by its output's path in the outputs of a module, whose folder is
/// `repo`, or of the root module, which has none: @wire//:wire.theorem for can.wire+'s wire.theorem.
pub fn step_name(repo: &str, output: &str) -> String {
    let (package, name) = output.rsplit_once('/').unwrap_or(("", output));
    main_label(&if repo.is_empty() { format!("//{package}:{name}") } else { format!("@@{repo}//{package}:{name}") })
}

/// Writes a label of the main repository as rack names it: Bazel may spell //package:name as
/// @@//package:name or @//package:name.
/// And a can's or a member's label by its name: @name//package:name for @@can.name+//package:name.
pub(crate) fn main_label(label: &str) -> String {
    for prefix in ["@@//", "@//"] {
        if let Some(rest) = label.strip_prefix(prefix) {
            return format!("//{rest}");
        }
    }
    if let Some((repo, rest)) = label.strip_prefix("@@").and_then(|l| l.split_once("//"))
        && let Some(name) = repo.strip_suffix('+').and_then(can_of_module)
    {
        return format!("@{name}//{rest}");
    }
    label.to_string()
}

pub(crate) fn last_lines(s: &str, n: usize) -> String {
    let lines: Vec<&str> = s.trim_end_matches('\n').split('\n').collect();
    lines[lines.len().saturating_sub(n)..].join("\n")
}

/// How far a line of Bazel's says that a build is: `[DONE / TOTAL] WHAT; 18s STRATEGY`, without what
/// only Bazel's own user needs; or `Analyzing: WHAT (...)`, before it has actions to count.
fn told_progress(line: &str) -> Option<(Option<(u64, u64)>, String)> {
    if let Some(rest) = line.strip_prefix("Analyzing: ") {
        return Some((None, format!("reading {}", rest.split(" (").next().unwrap_or(rest))));
    }
    let (count, what) = line.strip_prefix('[')?.split_once("] ")?;
    let (done, total) = count.split_once(" / ")?;
    let number = |s: &str| s.trim().replace(',', "").parse::<u64>().ok();
    let what = what.strip_prefix("[Prepa] ").unwrap_or(what);
    let what = what.split("; ").next().unwrap_or(what);
    let what = what.split(" ... (").next().unwrap_or(what);
    Some((Some((number(done)?, number(total)?)), what.trim().to_string()))
}

/// Keeps all that Bazel writes, and reports from each whole line how far the build is.
struct Followed {
    all: Vec<u8>,
    /// Where the line that is still being written starts in `all`.
    line: usize,
    progress: Progress,
}

impl Followed {
    fn new(progress: Progress) -> Followed {
        Followed { all: Vec::new(), line: 0, progress }
    }
}

impl Write for Followed {
    fn write(&mut self, p: &[u8]) -> io::Result<usize> {
        self.all.extend_from_slice(p);
        while let Some(end) = self.all[self.line..].iter().position(|b| *b == b'\n') {
            let line = String::from_utf8_lossy(&self.all[self.line..self.line + end]).into_owned();
            self.line += end + 1;
            match told_progress(&line) {
                Some((Some((done, total)), what)) => self.progress.count(done, total, Unit::Actions, what),
                Some((None, what)) => self.progress.working_on(what),
                None => self.progress.output(line),
            }
        }
        Ok(p.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

/// Keeps the last bytes written to it, for a resolution's bounded diagnostics.
struct Tail {
    max: usize,
    buf: Vec<u8>,
}

impl Tail {
    fn text(&self) -> String {
        String::from_utf8_lossy(&self.buf).into_owned()
    }
}

impl Write for Tail {
    fn write(&mut self, p: &[u8]) -> io::Result<usize> {
        self.buf.extend_from_slice(p);
        if self.buf.len() > self.max {
            let extra = self.buf.len() - self.max;
            self.buf.drain(..extra);
        }
        Ok(p.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

/// Keeps up to `max` bytes and notes whether more came.
struct Capped {
    max: usize,
    buf: Vec<u8>,
    over: bool,
}

impl Write for Capped {
    fn write(&mut self, p: &[u8]) -> io::Result<usize> {
        let room = self.max.saturating_sub(self.buf.len());
        if p.len() > room {
            self.buf.extend_from_slice(&p[..room]);
            self.over = true;
        } else {
            self.buf.extend_from_slice(p);
        }
        Ok(p.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

/// The bound on the module graph Bazel may write.
const MAX_GRAPH_BYTES: usize = 16 << 20;

/// Resolves the workspace's module graph in the sandbox, without fetching any module's source,
/// and returns Bazel's JSON graph. It fails with RESOLUTION when Bazel cannot resolve the graph.
pub fn mod_graph(cancel: &Cancel, s: &dyn Confine, w: &Workspace) -> (Option<Outcome>, Result<Vec<u8>>) {
    if let Err(e) = w.validate(&["//...".to_string()]) {
        return (None, Err(e));
    }
    let diagnostics = Arc::new(Mutex::new(Tail { max: 64 << 10, buf: Vec::new() }));
    let graph = Arc::new(Mutex::new(Capped { max: MAX_GRAPH_BYTES, buf: Vec::new(), over: false }));
    let mut spec = w.spec(w.mod_argv(s.root()));
    spec.stdout = Some(graph.clone() as Sink);
    spec.stderr = Some(diagnostics.clone() as Sink);
    let res = match s.run(cancel, &spec) {
        Ok(r) => r,
        Err(e) => return (None, Err(e)),
    };
    let o = Outcome { result: res, failed_actions: vec![], tests: BTreeMap::new(), diagnostics: diagnostics.lock().unwrap().text(), test_logs: BTreeMap::new(), test_lists: BTreeMap::new(), export_dir: None, sizes: BTreeMap::new() };
    if let Some(e) = o.result.watchdog_ended("bazel mod graph", &w.limits) {
        let e = e.with("diagnostics", report::plain(&last_lines(&o.diagnostics, 20)));
        return (Some(o), Err(e));
    }
    if let Some(e) = o.result.limit_reached("bazel mod graph", &w.limits, w.jobs, &o.diagnostics).or_else(|| o.result.without_answer("bazel mod graph", &o.diagnostics)) {
        return (Some(o), Err(e));
    }
    let g = graph.lock().unwrap();
    if o.result.exit_code != 0 || g.over {
        let e = Error::new(Code::Resolution, format!("Bazel could not resolve the module graph (status {})", o.result.exit_code)).with("diagnostics", report::plain(&last_lines(&o.diagnostics, 20)));
        return (Some(o), Err(e));
    }
    let data = g.buf.clone();
    (Some(o), Ok(data))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bazels_lines_tell_how_far_a_build_is() {
        for (line, count, what) in [
            ("[41 / 201] Running the object step of @rattle//library/core:core; 1s processwrapper-sandbox ... (2 actions, 1 running)", Some((41, 201)), "Running the object step of @rattle//library/core:core"),
            ("[114 / 209] [Prepa] Taking the contracts of @rattle//library/global:global ... (2 actions, 0 running)", Some((114, 209)), "Taking the contracts of @rattle//library/global:global"),
            ("[1,234 / 5,841] checking cached actions", Some((1234, 5841)), "checking cached actions"),
            ("Analyzing: 28 targets (9 packages loaded, 6 targets configured)", None, "reading 28 targets"),
        ] {
            assert_eq!(told_progress(line), Some((count, what.to_string())), "{line}");
        }
        for line in ["INFO: Analyzed 28 targets", "error: `[1 / 2] x` is no progress", "[a / b] c", "", "[1 / 2]"] {
            assert_eq!(told_progress(line), None, "{line}");
        }
    }

    // Bazel's output comes in pieces of any length; all of it is kept, and each line read once.
    #[test]
    fn a_followed_build_keeps_all_its_output() {
        #[derive(Clone, Default)]
        struct Heard(Arc<Mutex<Vec<rack_progress::Event>>>);
        impl rack_progress::Listener for Heard {
            fn hear(&self, event: rack_progress::Event) {
                self.0.lock().unwrap().push(event);
            }
        }
        let output = "[1 / 9] one; 0s x\nerror: `f` ⟦n⟧\n[2 / 9] two\n";
        for piece in [1, 7, 1000] {
            let heard = Heard::default();
            let progress = Progress::to(heard.clone());
            let step = progress.begin("build");
            let mut f = Followed::new(progress);
            output.as_bytes().chunks(piece).for_each(|c| f.write_all(c).unwrap());
            step.done("");
            assert_eq!(String::from_utf8(f.all).unwrap(), output);
            assert_eq!(heard.0.lock().unwrap().len(), 5, "in pieces of {piece}: began, two counts, a line of output and done");
        }
    }

    #[test]
    fn target_labels() {
        for t in ["//bounds", "//app", "//:abuse", "//bounds:bounds_test", "@rattle//library/std", "//..."] {
            assert!(target_label(t), "{t}");
        }
        for t in ["bounds", "//a b", "//a:", "@r b//x", ":x", "//a:b:c", "@@//x:y"] {
            assert!(!target_label(t), "{t}");
        }
    }

    /// Java's threads grow with the processors it finds, which are the host's, unless it is told otherwise.
    #[test]
    fn bazel_is_told_the_jobs_for_the_hosts_processors() {
        let manifest = ToolchainManifest::parse(include_bytes!("../../../testdata/init/toolchain.json")).unwrap();
        let limits = crate::spec::REGISTRY_LIMITS;
        let w = Workspace { toolchain: "/x".into(), manifest, input: "/y".into(), cas: None, registries: vec![], jobs: 7, memory_mb: 1, limits, links: BTreeMap::new(), progress: Default::default(), results: None, shared: None, run_under: None, slow_tests: None, validations: true, proof_files: None, compiles_library: false };
        for argv in [w.argv("", "build", &["//:a".into()]), w.mod_argv("")] {
            assert!(argv.contains(&"--host_jvm_args=-XX:ActiveProcessorCount=7".to_string()), "{argv:?}");
        }
    }

    /// How long one test may take is said each time: the registry's minute, and none for a person's. Bazel ends none of them.
    #[test]
    fn bazel_and_the_runner_are_told_how_long_tests_may_take() {
        let manifest = ToolchainManifest::parse(include_bytes!("../../../testdata/init/toolchain.json")).unwrap();
        let of = |limits, command| {
            let w = Workspace { toolchain: "/x".into(), manifest: manifest.clone(), input: "/y".into(), cas: None, registries: vec![], jobs: 7, memory_mb: 1, limits, links: BTreeMap::new(), progress: Default::default(), results: None, shared: None, run_under: None, slow_tests: None, validations: true, proof_files: None, compiles_library: false };
            w.argv("", command, &["//:a".into()]).into_iter().filter(|a| a.starts_with("--test_")).collect::<Vec<_>>()
        };
        assert_eq!(of(crate::spec::REGISTRY_LIMITS, "test"), ["--test_arg=60", "--test_timeout=94608000"]);
        assert_eq!(of(crate::spec::NO_LIMITS, "test"), ["--test_arg=0", "--test_timeout=94608000"]);
        // macOS takes no timer of more: none of the tests would start.
        assert!(NO_TIMEOUT < Duration::from_secs(100_000_000), "a Mac has no timer of {NO_TIMEOUT:?}");
        assert!(of(crate::spec::NO_LIMITS, "build").is_empty());
    }

    /// The option comes after the toolchain's own flags, which turn it off, and only where results are given.
    #[test]
    fn a_build_takes_results_only_where_it_is_given_them() {
        let toolchain = include_bytes!("../../../testdata/init/toolchain.json");
        let mut manifest = ToolchainManifest::parse(toolchain).unwrap();
        manifest.bazel.build_flags.push("--define=reuse=off".into());
        let mut w = Workspace {
            toolchain: "/x".into(),
            manifest,
            input: "/y".into(),
            cas: None,
            registries: vec![],
            jobs: 1,
            memory_mb: 1,
            limits: crate::spec::REGISTRY_LIMITS,
            links: BTreeMap::new(),
            progress: Default::default(),
            results: None,
            shared: None,
            run_under: None,
            slow_tests: None,
            validations: true,
            proof_files: None,
            compiles_library: false,
        };
        let last = |w: &Workspace| w.argv("", "build", &["//:a".into()]).into_iter().rfind(|a| a.starts_with("--define=reuse="));
        assert_eq!(last(&w).unwrap(), "--define=reuse=off");
        w.results = Some(KeptResults { folders: vec![("own".into(), "/a".into()), ("imported".into(), "/b".into())], gather: true });
        assert_eq!(last(&w).unwrap(), "--define=reuse=/given/own:/given/imported");

        // Its steps pack their results only for a run that collects them.
        let packs = |w: &Workspace| !w.argv("", "test", &["//:a".into()]).contains(&"--define=record=off".to_string());
        assert!(packs(&w));
        w.results.as_mut().unwrap().gather = false;
        assert!(!packs(&w));
        w.results.as_mut().unwrap().gather = true;

        // The toolchain's interfaces of the library are taken, unless the run compiles it: the last flag counts.
        let interfaces = |w: &Workspace| w.argv("", "build", &["//:a".into()]).into_iter().rfind(|a| a.starts_with("--define=compiled=")).unwrap();
        w.manifest.bazel.build_flags.push("--define=compiled=take".into());
        assert_eq!(interfaces(&w), "--define=compiled=take");
        w.compiles_library = true;
        assert_eq!(interfaces(&w), "--define=compiled=off");

        // The library is proved here only for its proof files.
        w.manifest.bazel.build_flags.push("--define=checked=take".into());
        let library = |w: &Workspace| w.argv("", "build", &["//:a".into()]).into_iter().rfind(|a| a.starts_with("--define=checked="));
        assert_eq!(library(&w).unwrap(), "--define=checked=take");
        w.proof_files = Some(LibraryProofs::Here);
        assert_eq!(library(&w).unwrap(), "--define=checked=off");
        // Nor does it then rest on the library's interfaces as the toolchain brings them.
        assert_eq!(interfaces(&w), "--define=compiled=off");
        // Of several builds the first compiles the library, and the others take it from there, as they do its proofs.
        for (from, options) in [(LibraryProofs::Recorded, &["checked=record", "compiled=record"][..]), (LibraryProofs::Given("/r".into()), &["checked=take", "compiled=take", "caches=keep"])] {
            let argv = Workspace { proof_files: Some(from), ..w.clone() }.argv("", "build", &["//:a".into()]);
            for option in options {
                let name = format!("--define={}=", option.split_once('=').unwrap().0);
                assert_eq!(argv.iter().rfind(|a| a.starts_with(&name)), Some(&format!("--define={option}")));
            }
        }

        // Under a sandbox's root, each path that Bazel is told lies there, and nothing else changes.
        w.registries = vec!["/scratch/workspace/.rack/registry".into()];
        let rooted = |argv: Vec<String>| argv.iter().map(|a| ["/toolchain", "/scratch", "/given"].iter().fold(a.clone(), |a, p| a.replace(p, &format!("/r/0{p}")))).collect::<Vec<_>>();
        assert_eq!(w.argv("/r/0", "build", &["//:a".into()]), rooted(w.argv("", "build", &["//:a".into()])));
        assert_eq!(w.mod_argv("/r/0"), rooted(w.mod_argv("")));
    }

    #[test]
    fn test_logs_lie_under_bazels_testlogs() {
        assert_eq!(test_log("//:wire_test"), "workspace/bazel-testlogs/wire_test/test.log");
        assert_eq!(test_log("//bounds:bounds_test"), "workspace/bazel-testlogs/bounds/bounds_test/test.log");
        assert_eq!(test_log("//a/b"), "workspace/bazel-testlogs/a/b/b/test.log");
        assert_eq!(test_list("//:wire_test"), "workspace/bazel-bin/wire.tests.test-list");
        assert_eq!(test_list("@wire//:wire_test"), format!("workspace/bazel-bin/external/{}/wire.tests.test-list", can_repo("wire")));
    }

    // Only the prover's own no is one: what was ended decides nothing, and a no beside it is named alone.
    #[test]
    fn only_a_refusal_says_that_a_proof_does_not_check() {
        let failed = |kinds: &[(&str, Option<i32>)]| {
            let failed_actions = kinds.iter().map(|(mnemonic, status)| FailedAction { label: "//:a".into(), mnemonic: mnemonic.to_string(), status: *status }).collect();
            let result = RunResult { exit_code: 1, ..RunResult::default() };
            let o = Outcome { result, failed_actions, tests: BTreeMap::new(), diagnostics: "ERROR: it failed\n".into(), test_logs: BTreeMap::new(), test_lists: BTreeMap::new(), export_dir: None, sizes: BTreeMap::new() };
            o.classify("build", &[], &Events::default()).unwrap_err()
        };
        for kind in ["RattleContracts", "RattleTyping", "RattleTheorem", "RattleVerdict", "RattleInterface", "RattleObject"] {
            for (status, signal) in [(143, "SIGTERM"), (137, "SIGKILL"), (130, "SIGINT"), (139, "SIGSEGV"), (134, "SIGABRT"), (132, "SIGILL")] {
                let e = failed(&[(kind, Some(status))]);
                assert_eq!(e.code, Code::Unfinished, "{kind} {status}: {e}");
                assert!(e.message.starts_with(&format!("//:a ({kind}) was ended by {signal}, so it did not finish, and that decides nothing")), "{e}");
                assert_eq!(e.details["signal"].to_string(), signal);
            }
            let e = failed(&[(kind, Some(127))]);
            assert!(e.code == Code::Unfinished && e.message.contains("could not be started"), "{e}");
        }
        for status in [None, Some(0), Some(3)] {
            assert_eq!(failed(&[("RattleTheorem", status)]).code, Code::Unfinished, "{status:?}");
        }
        assert_eq!(failed(&[("RattleTheorem", Some(1))]).code, Code::ProofFailed);
        assert_eq!(failed(&[("RattleObject", Some(1))]).code, Code::BuildFailed);
        assert_eq!(failed(&[("CopyFile", None)]).code, Code::BuildFailed);
        let e = failed(&[("RattleTyping", Some(143)), ("RattleTheorem", Some(1))]);
        assert!(e.code == Code::ProofFailed && e.message == "a proof does not check: //:a (RattleTheorem)", "{e}");
        let e = failed(&[("RattleTheorem", Some(137)), ("RattleObject", Some(1))]);
        assert!(e.code == Code::BuildFailed && !e.message.contains("RattleTheorem"), "{e}");
    }

    /// A sandbox whose Bazel ends with this status and least room, says this and leaves these build events.
    struct Ends(i32, u64, &'static str, &'static str);

    impl Confine for Ends {
        fn run(&self, _: &Cancel, spec: &Spec) -> Result<RunResult> {
            assert!(spec.watch_room);
            spec.stderr.as_ref().unwrap().lock().unwrap().write_all(self.2.as_bytes()).unwrap();
            if let Some(dir) = &spec.export_dir {
                std::fs::create_dir_all(dir.join("logs")).unwrap();
                std::fs::write(dir.join("logs").join(EVENTS_LOG), self.3).unwrap();
            }
            Ok(RunResult { exit_code: self.0, least_room: Some(self.1), ..RunResult::default() })
        }
    }

    // The room alone tells a full scratch, whatever Bazel's status, a step's own answer or what is left of the build events. With
    // room left, or in a build that passed, nothing is told of it, and events that were cut are rack's own error.
    #[test]
    fn a_failure_is_the_full_scratchs_by_the_room_that_was_left() {
        const REFUSED_PROOF: &str = concat!(r#"{"action":{"success":false,"label":"//:a","type":"RattleTheorem","failureDetail":{"spawn":{"spawnExitCode":1}}}}"#, "\n");
        const DONE: &str = "{\"finished\":{}}\n";
        const CUT: &str = "{\"finished\":{\"exit";
        const NO_SPACE: &str = "error: cannot write a.theorem: No space left on device\n";
        let manifest = ToolchainManifest::parse(include_bytes!("../../../testdata/init/toolchain.json")).unwrap();
        let w = Workspace { toolchain: "/x".into(), manifest, input: "/y".into(), cas: None, registries: vec![], jobs: 1, memory_mb: 1, limits: crate::spec::REGISTRY_LIMITS, links: BTreeMap::new(), progress: Default::default(), results: None, shared: None, run_under: None, slow_tests: None, validations: true, proof_files: None, compiles_library: false };
        let dir = std::env::temp_dir().join(format!("rack-bazel-room-{}", std::process::id()));
        let ran = |ends: &Ends| {
            let _ = std::fs::remove_dir_all(&dir);
            build(&Cancel::new(), ends, &w, &["//:a".into()], &[], &dir).1
        };
        let bound = crate::spec::REGISTRY_LIMITS.scratch_bytes.unwrap() as u64;
        assert_eq!([false, true].map(|mac| crate::spec::full_below(Some(bound as i64), mac)), [16 << 20, 48 << 20]);
        // What a Mac's disk of each size still showed when it refused a write of 1 MiB.
        for (bytes, room) in [(64 << 20, 2_281_472), (1 << 30, 22_798_336), (4 << 30, 33_968_128), (16 << 30, 34_463_744)] {
            assert!(room < crate::spec::full_below(Some(bytes), true), "{bytes}");
        }
        let full = crate::spec::full_below(None, cfg!(target_os = "macos"));
        for (status, room, said, events) in [(38, 0, NO_SPACE, CUT), (1, 0, "", REFUSED_PROOF), (1, full - 1, NO_SPACE, REFUSED_PROOF), (135, 0, "", ""), (36, 0, "", "")] {
            let e = ran(&Ends(status, room, said, events)).unwrap_err();
            assert!(e.code == Code::Unfinished && e.message.starts_with("bazel build filled its scratch space of 16 GiB, so it did not finish, and that decides nothing"), "{status}: {e}");
            assert!(e.details["limit"].to_string() == "scratch" && e.details["scratchLeft"].to_string() == room.to_string(), "{e:?}");
        }
        for (status, room, said, events, code, says) in [
            (1, full, NO_SPACE, REFUSED_PROOF, Code::ProofFailed, "a proof does not check"),
            (1, bound / 2, NO_SPACE, REFUSED_PROOF, Code::ProofFailed, "a proof does not check"),
            (1, bound / 2, NO_SPACE, CUT, Code::BuildFailed, "Bazel's build events do not parse"),
            (0, 0, "", CUT, Code::BuildFailed, "Bazel's build events do not parse"),
        ] {
            let e = ran(&Ends(status, room, said, events)).unwrap_err();
            assert!(e.code == code && e.message.starts_with(says) && !e.details.contains_key("limit"), "{status} {room}: {e:?}");
            assert_eq!(e.details.contains_key("scratchLeft"), status == 1 && room < bound / 10, "{e:?}");
        }
        assert!(ran(&Ends(0, 0, "", DONE)).is_ok());
        let _ = std::fs::remove_dir_all(&dir);

        let e = mod_graph(&Cancel::new(), &Ends(37, 0, "", ""), &w).1.unwrap_err();
        assert!(e.code == Code::Unfinished && e.message.starts_with("bazel mod graph filled its scratch space"), "{e}");
        assert_eq!(mod_graph(&Cancel::new(), &Ends(37, bound, NO_SPACE, ""), &w).1.unwrap_err().code, Code::Resolution);
    }

    #[test]
    fn events_name_failed_actions_tests_and_the_end() {
        let dir = std::env::temp_dir().join(format!("rack-bazel-events-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("events.json");
        std::fs::write(
            &file,
            concat!(
                r#"{"id":{"actionCompleted":{}},"action":{"success":false,"label":"@@//bounds:bounds","type":"RattleTheorem","exitCode":1,"failureDetail":{"message":"bash failed","spawn":{"code":"NON_ZERO_EXIT","spawnExitCode":143}}}}"#,
                "\n",
                r#"{"id":{"testSummary":{"label":"@//bounds:bounds_test"}},"testSummary":{"overallStatus":"FAILED"}}"#,
                "\n",
                r#"{"id":{"buildFinished":{}},"finished":{"exitCode":{}}}"#,
                "\n"
            ),
        )
        .unwrap();
        let e = read_events(&file).unwrap();
        assert_eq!(e.failed, vec![FailedAction { label: "//bounds:bounds".into(), mnemonic: "RattleTheorem".into(), status: Some(143) }]);
        assert_eq!(e.tests, BTreeMap::from([("//bounds:bounds_test".to_string(), "FAILED".to_string())]));
        assert!(e.finished);
        assert_eq!(read_events(&dir.join("missing.json")).unwrap(), Events::default(), "a missing file means no build started");
        std::fs::write(&file, "{not json\n").unwrap();
        assert_eq!(read_events(&file).unwrap_err().code, Code::BuildFailed);
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
