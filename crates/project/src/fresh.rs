//! The project's decisions about its lock and generated files. They follow the Lean model in
//! formal/RackFormal/Project.lean: [`decide_fresh`] is its decideFresh and [`decide_generated`]
//! its decideGenerated, check for check in the same order. tests/model checks the two against
//! each other; a defect is fixed in the model first.

use rack_failure::{Code, Error, Result};
use rack_schema::{Lock, Manifest, SdkManifest};

use crate::generate::{BUILD_FILE, GeneratedState, MODULE_FILE, classify_generated, generate_build, generate_module};
use crate::manifest::{LOCK_FILE, MANIFEST_FILE, manifest_sha256, sha256};
use crate::txn::Project;

/// What decides whether a project's lock is fresh: whether it exists, whether it was written for
/// this manifest and SDK, how each generated file compares with what the manifest generates, and
/// whether the lock's digests of the generated files are those of what it generates.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LockFacts {
    pub lock_present: bool,
    pub manifest_matches: bool,
    pub sdk_matches: bool,
    pub module: GeneratedState,
    pub build: GeneratedState,
    pub generated_in_lock: bool,
}

/// Whether a frozen operation may use the lock, and if not, why: the model's verdicts, in its
/// order.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LockVerdict {
    Fresh,
    Missing,
    ManifestChanged,
    SdkChanged,
    GeneratedModified,
    GeneratedOutdated,
    GeneratedMismatch,
}

/// The model's decideFresh: a lock is fresh only if it exists, was written for this manifest and
/// SDK, and each generated file is what the manifest generates, with the digests the lock
/// records. A hand edit is told apart from a file that is only out of date.
pub fn decide_fresh(f: LockFacts) -> LockVerdict {
    if !f.lock_present {
        LockVerdict::Missing
    } else if !f.manifest_matches {
        LockVerdict::ManifestChanged
    } else if !f.sdk_matches {
        LockVerdict::SdkChanged
    } else if f.module == GeneratedState::Modified || f.build == GeneratedState::Modified {
        LockVerdict::GeneratedModified
    } else if f.module != GeneratedState::Current || f.build != GeneratedState::Current {
        LockVerdict::GeneratedOutdated
    } else if !f.generated_in_lock {
        LockVerdict::GeneratedMismatch
    } else {
        LockVerdict::Fresh
    }
}

/// What rack lock does with the generated files: the model's verdicts, in its order.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GeneratedVerdict {
    /// Write what the manifest generates over each file.
    Write,
    /// --regenerate was given: keep a copy of each hand-edited file, then write.
    WriteWithBackup,
    /// A file was edited by hand and --regenerate was not given: change nothing.
    Refuse,
}

/// The model's decideGenerated (F07): rack lock replaces a current, outdated or missing
/// generated file freely, and a hand-edited one only when told to.
pub fn decide_generated(module: GeneratedState, build: GeneratedState, regenerate: bool) -> GeneratedVerdict {
    if module != GeneratedState::Modified && build != GeneratedState::Modified {
        GeneratedVerdict::Write
    } else if regenerate {
        GeneratedVerdict::WriteWithBackup
    } else {
        GeneratedVerdict::Refuse
    }
}

/// The generated files' bytes on disk (`None` when missing) and the bytes the manifest
/// generates now.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Generated {
    pub module: Option<Vec<u8>>,
    pub build: Option<Vec<u8>>,
    pub want_module: Vec<u8>,
    pub want_build: Vec<u8>,
}

impl Generated {
    /// The generated files' states.
    pub fn states(&self) -> (GeneratedState, GeneratedState) {
        (classify_generated(self.module.as_deref(), &self.want_module), classify_generated(self.build.as_deref(), &self.want_build))
    }

    /// The hand-edited generated files.
    pub fn modified(&self) -> Vec<&'static str> {
        let (module, build) = self.states();
        let mut names = Vec::new();
        if module == GeneratedState::Modified {
            names.push(MODULE_FILE);
        }
        if build == GeneratedState::Modified {
            names.push(BUILD_FILE);
        }
        names
    }
}

impl Project {
    /// Reads the generated files and generates their expected bytes.
    pub fn read_generated(&self, m: &Manifest, sdk: &SdkManifest) -> Result<Generated> {
        Ok(Generated {
            want_module: generate_module(m, sdk)?,
            want_build: generate_build(m)?,
            module: self.read_file(MODULE_FILE)?,
            build: self.read_file(BUILD_FILE)?,
        })
    }

    /// Decides whether a frozen operation may use the lock `l` (`None` when there is none) for
    /// manifest `m` with the SDK whose sdk.json is `sdk`, and fails with STALE_LOCK, saying what
    /// to do, when it may not. rack never re-locks silently (F09).
    pub fn check_fresh(&self, m: &Manifest, l: Option<&Lock>, sdk: &SdkManifest) -> Result<()> {
        let g = self.read_generated(m, sdk)?;
        let manifest_sha = manifest_sha256(m)?;
        let (module, build) = g.states();
        let mut f = LockFacts { lock_present: l.is_some(), manifest_matches: false, sdk_matches: false, module, build, generated_in_lock: false };
        if let Some(l) = l {
            f.manifest_matches = l.manifest_sha256 == manifest_sha;
            f.sdk_matches = l.sdk_id == m.sdk;
            f.generated_in_lock = l.generated_module_sha256 == sha256(&g.want_module) && l.generated_build_sha256 == sha256(&g.want_build);
        }
        let stale = |msg: String| Error::new(Code::StaleLock, msg).with("lock", LOCK_FILE);
        match decide_fresh(f) {
            LockVerdict::Fresh => Ok(()),
            LockVerdict::Missing => Err(stale(format!("the project has no {LOCK_FILE}: run `rack lock`"))),
            LockVerdict::ManifestChanged => Err(stale(format!("{MANIFEST_FILE} changed since {LOCK_FILE} was written: run `rack lock`"))),
            LockVerdict::SdkChanged => Err(stale(format!(
                "{LOCK_FILE} was written for SDK {}, but {MANIFEST_FILE} selects SDK {}: run `rack lock`",
                l.map(|l| l.sdk_id.as_str()).unwrap_or_default(),
                m.sdk
            ))),
            LockVerdict::GeneratedModified => {
                let names = g.modified();
                Err(stale(format!("{} was edited by hand: review the change, then run `rack lock --regenerate`", names.join(" and "))).with("files", names.join(",")))
            }
            LockVerdict::GeneratedOutdated => Err(stale(format!("{MODULE_FILE} and {BUILD_FILE} are not what {MANIFEST_FILE} generates: run `rack lock`"))),
            LockVerdict::GeneratedMismatch => Err(stale(format!("{LOCK_FILE} records other generated files than {MANIFEST_FILE} generates: run `rack lock`"))),
        }
    }
}
