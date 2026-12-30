//! The project's decisions about its lock and generated files. They follow the Lean model in
//! formal/RackFormal/Project.lean: [`decide_fresh`] is its decideFresh and [`decide_generated`]
//! its decideGenerated, check for check in the same order. tests/model checks the two against
//! each other; a defect is fixed in the model first.

use rack_failure::{Code, Error, Result};
use rack_schema::{Lock, ToolchainManifest};

use crate::generate::{BUILD_FILE, GeneratedState, MODULE_FILE, classify_generated, Linked, generate_build_of_script, generate_build_over, generate_module};
use crate::manifest::{LOCK_FILE, MANIFEST_FILE, manifest_sha256, sha256};
use crate::txn::Project;
use crate::workspace::{CanCode, WORKSPACE_FILE, Workspace, member_path};

/// What is compared of one member of the lock: the digest the lock has of its manifest, how each
/// generated file compares with what the manifest generates, and the digests the lock has of
/// those.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MemberFacts {
    pub folder: String,
    pub manifest_matches: bool,
    pub module: GeneratedState,
    pub build: GeneratedState,
    pub generated_in_lock: bool,
}

/// What decides whether a lock is fresh: whether it exists, whether it was written for these
/// members and their toolchain, and the facts of each. A project in no workspace is its one member.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LockFacts {
    pub lock_present: bool,
    pub members_match: bool,
    pub toolchain_matches: bool,
    pub members: Vec<MemberFacts>,
}

/// Whether a frozen operation may use the lock, and if not, why, with the folder of the first
/// member it is so of: the model's verdicts, in its order.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LockVerdict {
    Fresh,
    Missing,
    MembersChanged,
    ManifestChanged(String),
    ToolchainChanged,
    GeneratedModified(String),
    GeneratedOutdated(String),
    GeneratedMismatch(String),
}

/// The model's decideFresh: a lock is fresh only if it exists, was written for these members,
/// their manifests and their toolchain, and each generated file is what its manifest generates, with
/// the digests the lock records. A hand edit is told apart from a file that is only out of date.
pub fn decide_fresh(f: &LockFacts) -> LockVerdict {
    let first = |is: fn(&MemberFacts) -> bool| f.members.iter().find(|m| is(m)).map(|m| m.folder.clone());
    if !f.lock_present {
        LockVerdict::Missing
    } else if !f.members_match {
        LockVerdict::MembersChanged
    } else if let Some(folder) = first(|m| !m.manifest_matches) {
        LockVerdict::ManifestChanged(folder)
    } else if !f.toolchain_matches {
        LockVerdict::ToolchainChanged
    } else if let Some(folder) = first(|m| m.module == GeneratedState::Modified || m.build == GeneratedState::Modified) {
        LockVerdict::GeneratedModified(folder)
    } else if let Some(folder) = first(|m| m.module != GeneratedState::Current || m.build != GeneratedState::Current) {
        LockVerdict::GeneratedOutdated(folder)
    } else if let Some(folder) = first(|m| !m.generated_in_lock) {
        LockVerdict::GeneratedMismatch(folder)
    } else {
        LockVerdict::Fresh
    }
}

/// What rack lock does with the generated files: the model's verdicts, in its order.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GeneratedVerdict {
    /// Write what the manifests generate over each file.
    Write,
    /// --regenerate was given: keep a copy of each hand-edited file, then write.
    WriteWithBackup,
    /// A file was edited by hand and --regenerate was not given: change nothing.
    Refuse,
}

/// The model's decideGenerated (F07) over the states of every member's generated files: rack lock
/// replaces current, outdated and missing ones freely, and hand-edited ones only when told to.
pub fn decide_generated(files: &[GeneratedState], regenerate: bool) -> GeneratedVerdict {
    if !files.contains(&GeneratedState::Modified) {
        GeneratedVerdict::Write
    } else if regenerate {
        GeneratedVerdict::WriteWithBackup
    } else {
        GeneratedVerdict::Refuse
    }
}

/// A member's generated files: their bytes on disk (`None` when missing) and the bytes its
/// manifest generates now.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Generated {
    pub folder: String,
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

    /// The hand-edited generated files, by path from the lock's folder, with their bytes.
    pub fn modified(&self) -> Vec<(String, &[u8])> {
        let (module, build) = self.states();
        [(MODULE_FILE, module, &self.module), (BUILD_FILE, build, &self.build)]
            .into_iter()
            .filter(|(_, state, _)| *state == GeneratedState::Modified)
            .filter_map(|(name, _, data)| data.as_deref().map(|d| (member_path(&self.folder, name), d)))
            .collect()
    }
}

/// The hand-edited files of all the members, by path.
pub fn modified_files(all: &[Generated]) -> Vec<(String, &[u8])> {
    all.iter().flat_map(Generated::modified).collect()
}

impl Project {
    /// Reads each member's generated files and generates their expected bytes, in the members'
    /// order.
    ///
    /// `cans` is the foreign code of the cans below them. Without it, what each file names of theirs is taken for true:
    /// [`Project::check_foreign_code`] says whether it is, once they are at hand.
    pub fn read_generated(&self, w: &Workspace, toolchain: &ToolchainManifest, cans: Option<&CanCode>) -> Result<Vec<Generated>> {
        // The package's own program is built without the cans that only others of it name.
        let built = w.unrolled(&self.dir)?;
        let code = built.code(&self.dir, cans.unwrap_or(&CanCode::new()))?;
        w.members
            .iter()
            .map(|m| {
                let of_build = built.by_name(&m.manifest.name).expect("an unrolled workspace has its packages");
                let (shown, mut linked) = code[&m.manifest.name].clone();
                let on_disk = self.read_file(&member_path(&m.folder, BUILD_FILE))?;
                // Only a crate that names a can has any of one below it, itself or through a member.
                let below = || built.closure(std::slice::from_ref(&m.manifest.name)).iter().any(|m| m.manifest.asks(rack_schema::ReadFrom::Folder).keys().any(|n| built.by_name(n).is_none()));
                if let (None, Some(build)) = (cans, &on_disk)
                    && below()
                {
                    linked.extend_beyond(&|name| built.by_name(name).is_some(), &Linked::named_in(build));
                }
                Ok(Generated {
                    folder: m.folder.clone(),
                    want_module: generate_module(&m.manifest, toolchain)?,
                    want_build: if of_build.is_built() { generate_build_over(&of_build.manifest, shown, &linked)? } else { generate_build_of_script(&m.manifest, shown.script, false)? },
                    module: self.read_file(&member_path(&m.folder, MODULE_FILE))?,
                    build: on_disk,
                })
            })
            .collect()
    }

    /// Fails with STALE_LOCK where a member's BUILD.bazel names other foreign code than the cans below it have, whose code this is.
    pub fn check_foreign_code(&self, w: &Workspace, toolchain: &ToolchainManifest, cans: &CanCode) -> Result<()> {
        match self.read_generated(w, toolchain, Some(cans))?.iter().find(|g| g.build.as_deref() != Some(&g.want_build)) {
            None => Ok(()),
            Some(g) => {
                let file = member_path(&g.folder, BUILD_FILE);
                Err(Error::new(Code::StaleLock, format!("{file} does not name the crates below it that have foreign code as their sources have it: run `rack lock`")).with("lock", LOCK_FILE).with("file", file))
            }
        }
    }

    /// Decides whether a frozen operation may use the lock `l` (`None` when there is none) for
    /// these members with the toolchain whose toolchain.json is `toolchain`, and fails with STALE_LOCK, saying what
    /// to do, when it may not. rack never re-locks silently (F09).
    pub fn check_fresh(&self, w: &Workspace, l: Option<&Lock>, toolchain: &ToolchainManifest) -> Result<()> {
        let generated = self.read_generated(w, toolchain, None)?;
        let mut f = LockFacts { lock_present: l.is_some(), members_match: false, toolchain_matches: false, members: vec![] };
        if let Some(l) = l {
            let same = |m: &crate::Member| l.members.iter().any(|k| k.folder == m.folder && k.name == m.manifest.name);
            f.members_match = l.members.len() == w.members.len() && w.members.iter().all(same);
            f.toolchain_matches = l.toolchain_id == w.toolchain();
        }
        for (m, g) in w.members.iter().zip(&generated) {
            let (module, build) = g.states();
            let locked = l.and_then(|l| l.members.iter().find(|k| k.folder == m.folder));
            f.members.push(MemberFacts {
                folder: m.folder.clone(),
                manifest_matches: locked.is_some_and(|k| manifest_sha256(&m.manifest).is_ok_and(|sha| k.manifest_sha256 == sha)),
                module,
                build,
                generated_in_lock: locked.is_some_and(|k| k.generated_module_sha256 == sha256(&g.want_module) && k.generated_build_sha256 == sha256(&g.want_build)),
            });
        }
        let stale = |msg: String| Error::new(Code::StaleLock, msg).with("lock", LOCK_FILE);
        let file = |folder: &str, name: &str| member_path(folder, name);
        match decide_fresh(&f) {
            LockVerdict::Fresh => Ok(()),
            LockVerdict::Missing => Err(stale(format!("the {} has no {LOCK_FILE}: run `rack lock`", if w.listed { "workspace" } else { "project" }))),
            LockVerdict::MembersChanged => Err(stale(if w.listed {
                format!("{LOCK_FILE} was not written for the members {WORKSPACE_FILE} lists: run `rack lock`")
            } else {
                format!("{LOCK_FILE} was not written for this project alone, by the name {MANIFEST_FILE} gives it: run `rack lock`")
            })),
            LockVerdict::ManifestChanged(folder) => Err(stale(format!("{} changed since {LOCK_FILE} was written: run `rack lock`", file(&folder, MANIFEST_FILE)))),
            LockVerdict::ToolchainChanged => Err(stale(format!(
                "{LOCK_FILE} was written for toolchain {}, but {} selects toolchain {}: run `rack lock`",
                l.map(|l| l.toolchain_id.as_str()).unwrap_or_default(),
                file(&w.members[0].folder, MANIFEST_FILE),
                w.toolchain()
            ))),
            LockVerdict::GeneratedModified(_) => {
                let names: Vec<String> = modified_files(&generated).into_iter().map(|(name, _)| name).collect();
                Err(stale(format!("{} was edited by hand: review the change, then run `rack lock --regenerate`", names.join(" and "))).with("files", names.join(",")))
            }
            LockVerdict::GeneratedOutdated(folder) => {
                Err(stale(format!("{} and {} are not what {} and src/ generate: run `rack lock`", file(&folder, MODULE_FILE), file(&folder, BUILD_FILE), file(&folder, MANIFEST_FILE))))
            }
            LockVerdict::GeneratedMismatch(folder) => Err(stale(format!("{LOCK_FILE} records other generated files than {} generates: run `rack lock`", file(&folder, MANIFEST_FILE)))),
        }
    }
}
