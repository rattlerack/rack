//! rack's Bazel (specification S05, F17): Bazel, and anything else rack builds or runs, run in a
//! confined sandbox: on Linux, bubblewrap with user, mount, PID, IPC, UTS, cgroup and network namespaces,
//! a per-operation delegated cgroup v2 with memory, process and CPU limits, a bounded tmpfs for
//! every writable path, no inherited environment, home, secrets or host sockets, and a watchdog
//! that ends the sandbox's every process. On macOS rack has no sandbox, and refuses to run anything
//! rather than run it unconfined. It also adapts Bazel's results for rack: a proof that does not
//! check fails as a proof failure.

mod bazel;
#[cfg(target_os = "linux")]
mod cgroup;
#[cfg(all(test, target_os = "linux"))]
mod cgroup_test;
#[cfg(target_os = "linux")]
mod init;
#[cfg(target_os = "macos")]
mod macos;
#[cfg(target_os = "linux")]
mod probe;
mod report;
#[cfg(target_os = "linux")]
mod sandbox;
#[cfg(target_os = "linux")]
mod seccomp;
mod spec;

pub use bazel::{EVENTS_LOG, FailedAction, KeptResults, Outcome, PROOF_MNEMONICS, RECORD_SUFFIX, Workspace, build, build_tree, can_repo, mod_graph, step_name, test};
#[cfg(target_os = "linux")]
pub use cgroup::{CONTROLLERS, Cgroups, Op, delegated, enter_scope, prepare};
#[cfg(target_os = "linux")]
pub use init::{Facts, init, init_with};
#[cfg(target_os = "macos")]
pub use macos::Sandbox;
pub use report::compiler_error;
#[cfg(target_os = "linux")]
pub use sandbox::{INIT_COMMAND, Sandbox, find_bwrap};
#[cfg(target_os = "linux")]
pub use seccomp::user_namespace_filter;
pub use spec::{
    BUILD_LIMITS, CAS_PATH, Confine, GATHERED, GIVEN_PATH, Gather, HOME_PATH, INPUT_PATH, Limits, PROBE_LIMITS, PROGRAMS_PATH, RUN_LIMITS, RunResult, SCRATCH_PATH, Sink, Spec, TEMP_PATH, TOOLCHAIN_PATH, Tree, WORKSPACE_PATH, look_path, read_links,
};
