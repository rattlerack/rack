//! A project's resolution, builds and tests in the sandbox (specification sections 8.2, 8.3 and
//! S05), and the consumer commands built on them: add, remove, toolchain use, lock, fetch, and the
//! frozen build, test, verify, run and deps; rack can prepare; and the check rack registry
//! build runs. Bazel resolves, builds and checks proofs; rack decides what Bazel may read and
//! validates what it chose.

mod archive;
mod consumer;
mod declared;
mod frozen;
mod can;
mod kept;
mod layout;
pub mod modules;
mod pick;
mod proofs;
mod quick;
mod staged;

pub use archive::{check_can_archive, generation_toolchain};
pub use consumer::{AddResult, Env, LockOptions, LockResult, CanRef, RemoveResult, UseResult, add, lock, parse_requirement, remove, use_toolchain};
pub use pick::Pick;
pub use frozen::{NOT_CHECKED, BuildResult, Built, CheckResult, DepsEntry, DepsMember, DepsResult, FetchResult, TestResult, Tested, VerifyResult, build, cache_prune, check, deps, fetch, run, test, verify};
pub use layout::{FmtResult, Formatters, Laid, ProofFiles, RATTLE_FORMATTER, fmt, fmt_text};
pub use can::{CanList, can_list, can_prepare, registry_check};
pub use proofs::{CAP, Counts, Moved, Origin, REPORT, Report, Reusing, Room, Step, Store, Using, proofs_export, proofs_import, proofs_remove};
pub use quick::{Quick, Trial};
pub use staged::{LIBRARY_OUTPUTS, Resolution, Staged, StagedRun, build_staged, check_staged, resolve, test_staged};

#[cfg(test)]
mod kept_test;
#[cfg(test)]
mod layout_test;
#[cfg(test)]
mod members_test;
#[cfg(test)]
mod proofs_test;
#[cfg(test)]
mod untested_test;
#[cfg(test)]
mod workflow_test;
