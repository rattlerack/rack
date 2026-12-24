//! rack's Bazel (specification S05, F17): Bazel, and anything else rack builds or runs, run in a
//! confined sandbox, bubblewrap with user, mount, PID, IPC, UTS, cgroup and network namespaces,
//! a per-operation delegated cgroup v2 with memory, process and CPU limits, a bounded tmpfs for
//! every writable path, no inherited environment, home, secrets or host sockets, and a watchdog
//! that ends the sandbox's every process. It also adapts Bazel's results for rack: a proof that
//! does not check fails as a proof failure.

mod bazel;
mod cgroup;
#[cfg(test)]
mod cgroup_test;
mod init;
mod probe;
mod report;
mod sandbox;
mod seccomp;

pub use bazel::{EVENTS_LOG, FailedAction, KeptResults, Outcome, PROOF_MNEMONICS, RECORD_SUFFIX, Workspace, build, build_tree, can_repo, mod_graph, step_name, test};
pub use cgroup::{CONTROLLERS, Cgroups, Op, delegated, enter_scope, prepare};
pub use init::{Facts, init, init_with};
pub use probe::PROBE_LIMITS;
pub use report::compiler_error;
pub use sandbox::{
    BUILD_LIMITS, CAS_PATH, Confine, GATHERED, GIVEN_PATH, Gather, HOME_PATH, INIT_COMMAND, INPUT_PATH, Limits, PROGRAMS_PATH, RUN_LIMITS, RunResult, SCRATCH_PATH, TOOLCHAIN_PATH, Sandbox, Sink, Spec, TEMP_PATH, Tree, WORKSPACE_PATH, find_bwrap,
    look_path, read_links,
};
pub use seccomp::user_namespace_filter;
