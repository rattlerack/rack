//! A project's resolution, builds and tests in the sandbox (sections 8.2, 8.3 and S05): Bazel
//! resolves, builds and checks proofs; rack decides what Bazel may read and validates what it
//! chose.

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

use rack_bazel::{Limits, Outcome, Sandbox, Workspace};
use rack_failure::{Code, Error, Result};
use rack_project::{BUILD_FILE, LOCK_FILE, MANIFEST_FILE, MODULE_FILE, STATE_DIR};
use rack_registry::Release;
use rack_schema::{LockedCan, Manifest, SdkManifest};
use rack_transport::Cancel;

use crate::archive::temp_dir;

/// A project to resolve, build or test in the sandbox: its folder and manifest, the installed
/// SDK, the registry of can releases Bazel may read, and the folder that holds their
/// archives.
#[derive(Debug, Clone)]
pub struct Staged {
    /// The project's folder on the host.
    pub project: PathBuf,
    pub manifest: Manifest,
    /// The installed SDK's folder, and its sdk.json.
    pub sdk_dir: PathBuf,
    pub sdk: SdkManifest,
    /// The registry's releases. Resolution checks Bazel's graph against them; the caller has
    /// already applied its policy to them.
    pub releases: Vec<Release>,
    /// Holds sha256/DIGEST for each release's archive, bound read-only at /cas. It may be absent
    /// when no release has an archive to read, as for a resolution, which reads none.
    pub cas_dir: Option<PathBuf>,
    /// Bazel's sizing, and the sandbox's bounds.
    pub jobs: i32,
    pub memory_mb: i64,
    pub limits: Limits,
    /// Replace managed files (rack.toml, rack.lock, MODULE.bazel, BUILD.bazel), by name, with
    /// new bytes not yet committed, as rack lock stages the files it is about to write.
    pub overrides: BTreeMap<String, Vec<u8>>,
    /// The graph the lock pins: a build or test fails with STALE_LOCK before Bazel builds
    /// anything if the resolution differs (section 8.3).
    pub expect: Option<Vec<LockedCan>>,
}

/// The registry's place in the project's state folder, and inside the sandbox.
const REGISTRY_REL: &str = ".rack/registry";

fn registry_in() -> String {
    format!("{}/{REGISTRY_REL}", rack_bazel::WORKSPACE_PATH)
}

/// The project folders a build reads (section 7.6).
const MANAGED_TREES: [&str; 4] = ["src", "specs", "proofs", "lemmas"];

/// The project files a build reads.
const MANAGED_FILES: [&str; 4] = [MANIFEST_FILE, LOCK_FILE, MODULE_FILE, BUILD_FILE];

/// Copies a regular file, mode 0644; a missing optional file is skipped.
pub(crate) fn copy_regular(from: &Path, to: &Path, required: bool) -> Result<()> {
    let meta = match fs::symlink_metadata(from) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound && !required => return Ok(()),
        Err(e) => return Err(Error::wrap(Code::Io, e, format!("cannot read {}", from.display()))),
        Ok(m) => m,
    };
    if !meta.file_type().is_file() {
        return Err(Error::new(Code::Io, format!("{} is not a regular file", from.display())));
    }
    let data = fs::read(from).map_err(|e| Error::wrap(Code::Io, e, format!("cannot read {}", from.display())))?;
    let parent = to.parent().unwrap_or(Path::new("."));
    fs::create_dir_all(parent).map_err(|e| Error::wrap(Code::Io, e, format!("cannot stage {}", from.display())))?;
    use std::io::Write;
    use std::os::unix::fs::OpenOptionsExt;
    let mut dst = fs::OpenOptions::new().write(true).create_new(true).mode(0o644).open(to).map_err(|e| Error::wrap(Code::Io, e, format!("cannot stage {}", from.display())))?;
    dst.write_all(&data).map_err(|e| Error::wrap(Code::Io, e, format!("cannot stage {}", from.display())))
}

impl Staged {
    /// Copies the project's managed files into a new folder under its state folder, with the
    /// registry at .rack/registry, and returns it. Only regular files and folders are copied: a
    /// link is refused.
    pub fn stage(&self) -> Result<PathBuf> {
        let state = self.project.join(STATE_DIR);
        fs::create_dir_all(&state).map_err(|e| Error::wrap(Code::Io, e, format!("cannot make {}", state.display())))?;
        let dir = temp_dir(&state, "stage-").map_err(|e| Error::wrap(Code::Io, e, "cannot stage the project"))?;
        match self.stage_into(&dir) {
            Ok(()) => Ok(dir),
            Err(e) => {
                let _ = rack_project::remove_tree(&dir);
                Err(e)
            }
        }
    }

    fn stage_into(&self, dir: &Path) -> Result<()> {
        for name in MANAGED_FILES {
            if let Some(data) = self.overrides.get(name) {
                fs::write(dir.join(name), data).map_err(|e| Error::wrap(Code::Io, e, format!("cannot stage {name}")))?;
                continue;
            }
            copy_regular(&self.project.join(name), &dir.join(name), name != LOCK_FILE)?;
        }
        for tree in MANAGED_TREES {
            let root = self.project.join(tree);
            if fs::symlink_metadata(&root).is_err_and(|e| e.kind() == std::io::ErrorKind::NotFound) {
                continue;
            }
            self.copy_tree(&root, dir)?;
        }
        fs::create_dir(dir.join(STATE_DIR)).map_err(|e| Error::wrap(Code::Io, e, "cannot stage the registry"))?;
        rack_registry::materialize(&dir.join(REGISTRY_REL), &self.releases, &self.sdk, rack_bazel::CAS_PATH)
    }

    fn copy_tree(&self, p: &Path, dir: &Path) -> Result<()> {
        let rel = p.strip_prefix(&self.project).unwrap_or(p).to_path_buf();
        let meta = fs::symlink_metadata(p).map_err(|e| Error::wrap(Code::Io, e, format!("cannot read {}", p.display())))?;
        if meta.is_dir() {
            fs::create_dir_all(dir.join(&rel)).map_err(|e| Error::wrap(Code::Io, e, format!("cannot stage {}", rel.display())))?;
            let mut entries: Vec<_> = fs::read_dir(p)
                .and_then(|d| d.collect::<std::io::Result<Vec<_>>>())
                .map_err(|e| Error::wrap(Code::Io, e, format!("cannot read {}", p.display())))?;
            entries.sort_by_key(|e| e.file_name());
            for e in entries {
                self.copy_tree(&e.path(), dir)?;
            }
            return Ok(());
        }
        if meta.file_type().is_file() {
            return copy_regular(p, &dir.join(&rel), true);
        }
        let shown = rel.to_string_lossy().into_owned();
        Err(Error::new(Code::Io, format!("{shown} is not a regular file or folder: a project's sources are its own files")).with("file", shown))
    }

    /// The Bazel workspace of a staged folder.
    fn workspace(&self, input: &Path) -> Workspace {
        Workspace {
            sdk: self.sdk_dir.clone(),
            manifest: self.sdk.clone(),
            input: input.to_path_buf(),
            cas: self.cas_dir.clone(),
            registries: vec![registry_in()],
            jobs: self.jobs,
            memory_mb: self.memory_mb,
            limits: self.limits,
            links: [(rack_project::SDK_LINK.to_string(), rack_bazel::SDK_PATH.to_string())].into(),
        }
    }

    fn validate(&self) -> Result<()> {
        if self.sdk_dir.as_os_str().is_empty() || self.project.as_os_str().is_empty() {
            return Err(Error::new(Code::Internal, "a staged project needs its folder, manifest and SDK"));
        }
        if self.sdk.id != self.manifest.sdk {
            return Err(Error::new(Code::Internal, format!("the project selects SDK {}, not {}", self.manifest.sdk, self.sdk.id)));
        }
        Ok(())
    }

    fn resolve_staged(&self, cancel: &Cancel, s: &Sandbox, input: &Path) -> Result<Resolution> {
        let records: Vec<_> = self.releases.iter().map(|r| r.record.clone()).collect();
        let d = rack_registry::walk(&records, &self.manifest.dependencies, None)?;
        let mut w = self.workspace(input);
        // A resolution reads no archive.
        w.cas = None;
        let (_, data) = rack_bazel::mod_graph(cancel, s, &w);
        let data = data?;
        let g = rack_registry::parse_graph(&data)?;
        let upstream = rack_registry::bundled_upstream(&self.sdk_dir.join(&self.sdk.bazel.registry), &self.sdk.bazel.module);
        let locked = rack_registry::check_graph(&g, &d, &self.manifest.dependencies, &upstream)?;
        Ok(Resolution { graph: locked, graph_json: data })
    }

    fn run(&self, cancel: &Cancel, s: &Sandbox, export_dir: &Path, kind: RunKind) -> (Option<StagedRun>, Result<()>) {
        if let Err(e) = self.validate() {
            return (None, Err(e));
        }
        if self.cas_dir.is_none() && !self.releases.is_empty() {
            return (None, Err(Error::new(Code::Internal, "a build of cans needs the folder of their archives")));
        }
        let input = match self.stage() {
            Ok(i) => i,
            Err(e) => return (None, Err(e)),
        };
        let result = self.run_staged(cancel, s, &input, export_dir, kind);
        let _ = rack_project::remove_tree(&input);
        result
    }

    fn run_staged(&self, cancel: &Cancel, s: &Sandbox, input: &Path, export_dir: &Path, kind: RunKind) -> (Option<StagedRun>, Result<()>) {
        let res = match self.resolve_staged(cancel, s, input) {
            Ok(r) => r,
            Err(e) => return (None, Err(e)),
        };
        if let Some(expect) = &self.expect
            && !same_graph(&res.graph, expect)
        {
            let err = Error::new(
                Code::StaleLock,
                format!("Bazel resolves the frozen inputs to {}, not the graph rack.lock pins ({}): run `rack lock`", graph_text(&res.graph), graph_text(expect)),
            );
            return (Some(StagedRun { graph: res.graph, outcome: None, events_log: None, artifacts: vec![] }), Err(err));
        }
        let mut r = StagedRun { graph: res.graph, outcome: None, events_log: Some(export_dir.join("logs").join(rack_bazel::EVENTS_LOG)), artifacts: vec![] };
        let w = self.workspace(input);
        let name = &self.manifest.name;
        let test_target = rack_project::root_target(&rack_project::test_target(name));
        let (outcome, mut err) = match kind {
            RunKind::Test => rack_bazel::test(cancel, s, &w, &[test_target], export_dir),
            RunKind::Check => rack_bazel::build(cancel, s, &w, &[rack_project::root_target(name), test_target], &[], export_dir),
            RunKind::Build => {
                let results = self.results();
                let (outcome, err) = rack_bazel::build(cancel, s, &w, &[rack_project::root_target(name)], &results, export_dir);
                if err.is_ok() {
                    r.artifacts = results.iter().map(|p| export_dir.join("results").join(p)).collect();
                }
                (outcome, err)
            }
        };
        if let Err(e) = &mut err {
            crate::declared::place_tests(input, &mut e.failures);
        }
        r.outcome = outcome;
        if r.events_log.as_ref().is_some_and(|p| !p.exists()) {
            r.events_log = None;
        }
        (Some(r), err)
    }

    /// The files, under /scratch, that a build of the project exports: the program, or the
    /// library's compiled crate.
    fn results(&self) -> Vec<String> {
        let bin = format!("workspace/bazel-bin/{}", self.manifest.name);
        if self.manifest.kind == "bin" {
            return vec![bin];
        }
        LIBRARY_OUTPUTS.iter().map(|ext| format!("{bin}{ext}")).collect()
    }
}

/// A resolved graph: the locked cans, validated, and the graph Bazel wrote.
#[derive(Debug, Clone)]
pub struct Resolution {
    pub graph: Vec<LockedCan>,
    pub graph_json: Vec<u8>,
}

/// Has Bazel resolve the project's module graph from the staged registry, in the sandbox, and
/// validates Bazel's selection against the releases ([`rack_registry::check_graph`]).
pub fn resolve(cancel: &Cancel, s: &Sandbox, st: &Staged) -> Result<Resolution> {
    st.validate()?;
    let input = st.stage()?;
    let res = st.resolve_staged(cancel, s, &input);
    let _ = rack_project::remove_tree(&input);
    res
}

/// A build's or a test's result: the graph it was resolved to, how Bazel ended, the build events
/// it wrote, and the files it exported.
#[derive(Debug, Clone)]
pub struct StagedRun {
    pub graph: Vec<LockedCan>,
    /// Bazel's exit status, failed actions and each test's status.
    pub outcome: Option<Outcome>,
    /// Bazel's build event file, under the export folder.
    pub events_log: Option<PathBuf>,
    /// The exported results, under the export folder.
    pub artifacts: Vec<PathBuf>,
}

/// The files of a compiled library crate that rack build exports: its interface, codegen
/// interface, bodies, objects, dev objects and exports, as upstream's rattle_library makes them.
pub const LIBRARY_OUTPUTS: [&str; 6] = [".rti", ".rtg", ".rtb", ".rto", ".rtc", ".rts"];

#[derive(Debug, Clone, Copy)]
enum RunKind {
    Build,
    Test,
    Check,
}

/// Resolves the project's graph and builds its crate in the sandbox, with every proof checked,
/// exporting its results and logs to `export_dir`, which must not exist. A program is built with
/// every pass (o3).
pub fn build_staged(cancel: &Cancel, s: &Sandbox, st: &Staged, export_dir: &Path) -> (Option<StagedRun>, Result<()>) {
    st.run(cancel, s, export_dir, RunKind::Build)
}

/// Resolves the project's graph and runs its tests, NAME_test, in the sandbox with every proof
/// checked.
pub fn test_staged(cancel: &Cancel, s: &Sandbox, st: &Staged, export_dir: &Path) -> (Option<StagedRun>, Result<()>) {
    st.run(cancel, s, export_dir, RunKind::Test)
}

/// Builds the project's crate and its tests' harness, checking every proof of the graph, the
/// root and its tests, and exports nothing but the build's logs (rack verify).
pub fn check_staged(cancel: &Cancel, s: &Sandbox, st: &Staged, export_dir: &Path) -> (Option<StagedRun>, Result<()>) {
    st.run(cancel, s, export_dir, RunKind::Check)
}

pub(crate) fn graph_text(g: &[LockedCan]) -> String {
    if g.is_empty() {
        return "no can".into();
    }
    g.iter().map(|p| rack_registry::key(&p.name, &p.version)).collect::<Vec<_>>().join(", ")
}

/// Compares two graphs, can by can.
pub(crate) fn same_graph(a: &[LockedCan], b: &[LockedCan]) -> bool {
    a.len() == b.len() && a.iter().zip(b).all(|(x, y)| x.name == y.name && x.version == y.version && x.archive_sha256 == y.archive_sha256 && x.dependencies == y.dependencies)
}
