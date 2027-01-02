//! The registry's step for each event that changes the platform list, as the Lean model states it
//! (`formal/RackFormal/Platforms.lean`): [`step_platforms`] is its `apply`, in the same order of checks.
//! `tests/model` checks the two against each other. A defect is fixed in the model first.

use std::fmt;

use rack_failure::{Code, Error, Result};
use rack_schema::Change;
use rack_trust::{FileFact, ProofFact, Status, UseVerdict, Use, file_fact_of, file_use, locked_state, proof_fact_of};

use crate::ledger::{Facts, find_release, find_toolchain};
use crate::policy::{RULE_DUPLICATE, RULE_STATUS, RULE_TOOLCHAIN};

/// The model's `Records`.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct PlatformFacts {
    pub files: Vec<FileFact>,
    pub proofs: Vec<ProofFact>,
}

/// The model's `Event`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PlatformEvent {
    AddFile(FileFact),
    SetFile { toolchain: String, platform: String, status: Status },
    Prove(ProofFact),
}

/// Why the registry refuses an event, as the model's `Refusal`, in its order.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PlatformRefusal {
    PlatformUnknown,
    ToolchainUnknown,
    FileExists,
    FileNotActive,
    FileUnknown,
    RevokedIsFinal,
    Unchanged,
    ReleaseUnknown,
    ReleaseRevoked,
    FileUnusable,
    AlreadyProved,
}

/// The names of the platforms that this registry publishes for.
pub fn known_platforms() -> Vec<&'static str> {
    rack_schema::platforms().iter().map(|p| p.name.as_str()).collect()
}

impl PlatformRefusal {
    /// The policy rule a refusal breaks.
    pub fn rule(self) -> &'static str {
        match self {
            PlatformRefusal::FileExists | PlatformRefusal::AlreadyProved => RULE_DUPLICATE,
            PlatformRefusal::PlatformUnknown | PlatformRefusal::ToolchainUnknown | PlatformRefusal::FileUnknown | PlatformRefusal::FileUnusable => RULE_TOOLCHAIN,
            _ => RULE_STATUS,
        }
    }
}

impl fmt::Display for PlatformRefusal {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let known = known_platforms().join(" and ");
        f.write_str(match self {
            PlatformRefusal::PlatformUnknown => return write!(f, "this registry publishes for no such platform, but for {known}"),
            PlatformRefusal::ToolchainUnknown => "the ledger has no toolchain with this id: add the toolchain first",
            PlatformRefusal::FileExists => "the toolchain has a file for this platform, and a published file is never replaced",
            PlatformRefusal::FileNotActive => "a new file must be active",
            PlatformRefusal::FileUnknown => "the toolchain has no file for this platform",
            PlatformRefusal::RevokedIsFinal => "the file is revoked, and a revoked file never changes",
            PlatformRefusal::Unchanged => "the file already has this status",
            PlatformRefusal::ReleaseUnknown => "the ledger has no such release",
            PlatformRefusal::ReleaseRevoked => "the release is revoked",
            PlatformRefusal::FileUnusable => "the toolchain has no active file for this platform",
            PlatformRefusal::AlreadyProved => "the release is already proved with this toolchain on this platform",
        })
    }
}

/// A refusal is the cause of the policy failure that reports it.
impl std::error::Error for PlatformRefusal {}

/// The model's `isFile`.
fn is_file(toolchain: &str, platform: &str) -> impl Fn(&FileFact) -> bool {
    let (toolchain, platform) = (toolchain.to_string(), platform.to_string());
    move |f| f.toolchain == toolchain && f.platform == platform
}

/// The model's `apply`: the records after an event, or why it is refused. `known` are the platforms that the
/// registry publishes for.
pub fn step_platforms(known: &[&str], l: &Facts, r: &PlatformFacts, e: &PlatformEvent) -> std::result::Result<PlatformFacts, PlatformRefusal> {
    let mut n = r.clone();
    match e {
        PlatformEvent::AddFile(f) => {
            if !known.contains(&f.platform.as_str()) {
                return Err(PlatformRefusal::PlatformUnknown);
            }
            if find_toolchain(l, &f.toolchain).is_none() {
                return Err(PlatformRefusal::ToolchainUnknown);
            }
            if r.files.iter().any(is_file(&f.toolchain, &f.platform)) {
                return Err(PlatformRefusal::FileExists);
            }
            if f.status != Status::Active {
                return Err(PlatformRefusal::FileNotActive);
            }
            n.files.push(f.clone());
        }
        PlatformEvent::SetFile { toolchain, platform, status } => {
            let is = is_file(toolchain, platform);
            let f = r.files.iter().find(|f| is(f)).ok_or(PlatformRefusal::FileUnknown)?;
            if f.status == Status::Revoked {
                return Err(PlatformRefusal::RevokedIsFinal);
            }
            if f.status == *status {
                return Err(PlatformRefusal::Unchanged);
            }
            // The model's `setStatus`: a revoked file stays as it is.
            for f in n.files.iter_mut().filter(|f| is(f) && f.status != Status::Revoked) {
                f.status = *status;
            }
        }
        PlatformEvent::Prove(p) => {
            let c = find_release(l, &p.name, &p.version).ok_or(PlatformRefusal::ReleaseUnknown)?;
            if c.state == Status::Revoked {
                return Err(PlatformRefusal::ReleaseRevoked);
            }
            let file = r.files.iter().find(|f| is_file(&p.toolchain, &p.platform)(f)).map(|f| f.status);
            if file_use(find_toolchain(l, &p.toolchain).map(|t| t.status), file, Use::Fresh) != UseVerdict::Allow {
                return Err(PlatformRefusal::FileUnusable);
            }
            if r.proofs.iter().any(|q| (&q.name, &q.version, &q.toolchain, &q.platform) == (&p.name, &p.version, &p.toolchain, &p.platform)) {
                return Err(PlatformRefusal::AlreadyProved);
            }
            n.proofs.push(p.clone());
        }
    }
    Ok(n)
}

/// The model's event for a change of the platform list; none for a change of the catalog.
pub fn platform_event_of(c: &Change) -> Result<Option<PlatformEvent>> {
    Ok(match c {
        Change::AddFile(f) => Some(PlatformEvent::AddFile(file_fact_of(f).map_err(|e| Error::wrap(Code::Internal, e, format!("cannot compute the facts of toolchain {} for {}", f.toolchain, f.platform)))?)),
        Change::SetFile { toolchain, platform, status, .. } => Some(PlatformEvent::SetFile { toolchain: toolchain.clone(), platform: platform.clone(), status: locked_state(*status) }),
        Change::Prove(p) => Some(PlatformEvent::Prove(proof_fact_of(p))),
        _ => None,
    })
}
