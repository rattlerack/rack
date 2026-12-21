//! A project's resolution, builds and tests in the sandbox (specification sections 8.2, 8.3 and
//! S05), and the consumer commands built on them: add, remove, sdk use, lock, fetch, and the
//! frozen build, test, verify, run and deps; rack package prepare; and the check rack registry
//! build runs. Bazel resolves, builds and checks proofs; rack decides what Bazel may read and
//! validates what it chose.

mod archive;
mod consumer;
mod frozen;
mod package;
mod staged;

pub use archive::{check_package_archive, generation_sdk};
pub use consumer::{AddResult, Env, LockOptions, LockResult, PackageRef, RemoveResult, UseResult, add, lock, parse_requirement, remove, use_sdk};
pub use frozen::{BuildResult, DepsEntry, DepsResult, FetchResult, TestResult, VerifyResult, build, cache_prune, deps, fetch, run, test, verify};
pub use package::{package_prepare, registry_check};
pub use staged::{LIBRARY_OUTPUTS, Resolution, Staged, StagedRun, build_staged, check_staged, resolve, test_staged};

#[cfg(test)]
mod workflow_test;
