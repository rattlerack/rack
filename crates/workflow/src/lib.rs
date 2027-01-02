//! A project's resolution, builds and tests in the sandbox (specification sections 8.2, 8.3 and
//! S05), and the consumer commands built on them: add, remove, toolchain use, lock, fetch, and the
//! frozen build, test, verify, run and deps; rack can prepare; and the check rack registry
//! build runs. Bazel resolves, builds and checks proofs; rack selects each can's
//! version, decides what Bazel may read, and refuses another graph of Bazel's.

mod archive;
mod asking;
mod authored;
mod built;
mod clear;
mod consumer;
mod declared;
mod doc;
mod explain;
mod foreign;
mod frozen;
mod can;
mod together;
mod kept;
mod lacks;
mod laid;
mod linked;
mod links;
mod named;
mod parcel;
mod path;
mod pick;
mod program;
mod proof_files;
mod proofs;
mod quick;
mod reach;
mod rounds;
mod script;
mod scripts;
mod staged;
mod trace;
mod turns;
mod without;

pub use archive::{CanFacts, Cans, check_can_archive, generation_toolchain};
pub use consumer::{AddResult, Env, LockOptions, LockResult, CanRef, RemoveResult, Table, UseResult, add, lock, parse_requirement, remove, use_toolchain};
pub use named::{did_not_run, listed};
pub use clear::{ClearedProject, Listed, Listing, Pruned, Which, cache_list, cache_prune, clear_projects, told_of};
pub use path::{What, Where, log_of, path};
pub use pick::Pick;
pub use explain::Whose;
pub use doc::{Documented, DocResult, Part, doc, registry_proved, registry_reference};
pub use built::clock;
pub use foreign::{Assumed, not_whole_over_foreign};
pub use frozen::{NOT_CHECKED, BuildResult, Built, CheckResult, Compiled, DepsEntry, DepsMember, DepsResult, FetchResult, TestResult, Tested, VerifyResult, build, check, compiled, deps, fetch, run, test, verify, without_tests_of};
pub use together::{Checked, Outcome, Together, can_prepare_together};
pub use can::{CanList, can_list, can_list_by_recipe, can_prepare, can_prepare_by_recipe, registry_prove, registry_shared, registry_test};
pub use parcel::{LeaveGiven, NotTakenOver, Parcel, hand_over, hand_over_failure, install_for_all, take_over, uninstall_for_all};
pub use program::{InstallOptions, InstallResult, ListedProgram, RevokedProgram, State, Taken, UninstallResult, Withdrawn, can_kind, install, install_project, parse_release, programs_list, programs_revoked, uninstall};
pub use rounds::NOT_BUILT;
pub use proofs::{CAP, Counts, Moved, Origin, REPORT, Report, Reusing, Room, Step, Store, Using, proofs_export, proofs_import, proofs_remove};
pub use script::{Script, script_record};
pub use scripts::Ran;
pub use lacks::{Lack, lack, missing_libraries};
pub use quick::{Quick, Trial, Written};
pub use reach::Reach;
pub use trace::{Asked, TRACER, Traced, trace};
pub use without::{CheckedWith, NotProved, PROVE_WHOLE, no_part_of_it, not_whole};
pub use staged::{Resolution, Staged, StagedRun, build_staged, check_staged, library_outputs, resolve, test_staged};

#[cfg(test)]
mod built_test;
#[cfg(test)]
mod doc_test;
#[cfg(test)]
mod asking_test;
#[cfg(test)]
mod explain_test;
#[cfg(test)]
mod fits_test;
#[cfg(test)]
mod foreign_test;
#[cfg(test)]
mod kept_test;
#[cfg(test)]
mod members_test;
#[cfg(test)]
mod rounds_test;
#[cfg(test)]
mod registry_rounds_test;
#[cfg(test)]
mod proofs_test;
#[cfg(test)]
mod proof_files_test;
#[cfg(test)]
mod recipe_test;
#[cfg(test)]
mod install_test;
#[cfg(test)]
mod script_test;
#[cfg(test)]
mod trace_test;
#[cfg(test)]
mod untested_test;
#[cfg(test)]
mod reach_test;
#[cfg(test)]
mod without_test;
#[cfg(test)]
mod workflow_test;
