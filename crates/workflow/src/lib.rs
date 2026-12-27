//! A project's resolution, builds and tests in the sandbox (specification sections 8.2, 8.3 and
//! S05), and the consumer commands built on them: add, remove, toolchain use, lock, fetch, and the
//! frozen build, test, verify, run and deps; rack can prepare; and the check rack registry
//! build runs. Bazel resolves, builds and checks proofs; rack decides what Bazel may read and
//! validates what it chose.

mod archive;
mod built;
mod consumer;
mod debug;
mod declared;
mod doc;
mod editor;
mod frozen;
mod can;
mod kept;
mod named;
mod pick;
mod proofs;
mod quick;
mod reach;
mod staged;
pub mod wire;

pub use archive::{check_can_archive, generation_toolchain};
pub use consumer::{AddResult, Env, LockOptions, LockResult, CanRef, RemoveResult, UseResult, add, lock, parse_requirement, remove, use_toolchain};
pub use named::{did_not_run, listed};
pub use pick::Pick;
pub use debug::{Asked, Debugger, Screen, debug, of_the_system};
pub use editor::{Editor, Served, debug_for_editor, gdb_version};
pub use doc::{Documented, DocResult, doc, registry_reference};
pub use frozen::{NOT_CHECKED, BuildResult, Built, CheckResult, Compiled, DepsEntry, DepsMember, DepsResult, FetchResult, TestResult, Tested, VerifyResult, build, cache_prune, check, compiled, deps, fetch, run, test, verify};
pub use can::{CanList, can_list, can_list_by_recipe, can_prepare, can_prepare_by_recipe, registry_check};
pub use proofs::{CAP, Counts, Moved, Origin, REPORT, Report, Reusing, Room, Step, Store, Using, proofs_export, proofs_import, proofs_remove};
pub use quick::{Quick, Trial};
pub use reach::Reach;
pub use staged::{LIBRARY_OUTPUTS, Resolution, Staged, StagedRun, build_staged, check_staged, resolve, test_staged};

#[cfg(test)]
mod built_test;
#[cfg(test)]
mod debug_test;
#[cfg(test)]
mod doc_test;
#[cfg(test)]
mod kept_test;
#[cfg(test)]
mod members_test;
#[cfg(test)]
mod proofs_test;
#[cfg(test)]
mod recipe_test;
#[cfg(test)]
mod untested_test;
#[cfg(test)]
mod reach_test;
#[cfg(test)]
mod workflow_test;
