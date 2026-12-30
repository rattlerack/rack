//! rack's Bazel (specification S05, F17): Bazel, and anything else rack builds or runs, run in a
//! confined sandbox: on Linux, bubblewrap with user, mount, PID, IPC, UTS, cgroup and network namespaces,
//! a per-operation delegated cgroup v2 with memory, process and CPU limits, a bounded tmpfs or a folder of its own on the disk for
//! every writable path, no inherited environment, home, secrets or host sockets, and a watchdog
//! that ends the sandbox's every process. On a Mac, the system's own sandbox, a disk image
//! for every writable path, and a watchdog that finds the sandbox's every process by its
//! profile, ends it, and watches its memory and processes. What cannot be confined is not run. It also adapts Bazel's results for rack: a proof that does not
//! check fails as a proof failure.

mod bazel;
mod confine;
#[cfg(target_os = "linux")]
mod cgroup;
#[cfg(all(test, target_os = "linux"))]
mod cgroup_test;
mod init;
#[cfg_attr(target_os = "linux", path = "inside_linux.rs")]
#[cfg_attr(target_os = "macos", path = "inside_macos.rs")]
mod inside;
#[cfg(target_os = "macos")]
mod macos;
mod passage;
#[cfg(target_os = "linux")]
mod probe;
mod report;
#[cfg(target_os = "linux")]
mod sandbox;
#[cfg(target_os = "linux")]
mod scratches;
#[cfg(target_os = "linux")]
mod seccomp;
#[cfg(target_os = "macos")]
mod slot;
mod spec;
#[cfg(target_os = "macos")]
mod watch;

pub use bazel::{Chosen, EVENTS_LOG, FailedAction, KEEPS_PROOF_FILES, KeptResults, LINUX_LOGIC, LibraryProofs, Listed, Outcome, PROOF_FILES_SUFFIX, PROOF_MNEMONICS, RECORD_SUFFIX, Shared, Workspace, build, build_tree, can_repo, mod_graph, step_name, test};
#[cfg(target_os = "linux")]
pub use cgroup::{CONTROLLERS, Cgroups, Op, delegated, enter_scope, memory_cap, prepare};
/// Set for the rack that starts itself in a scope of its own on Linux, which starts no other. A program that rack becomes has no use for it.
pub const SCOPED: &str = "RACK_IN_SCOPE";

pub use confine::{INIT_COMMAND, env_name};
pub use init::{init, init_with};
pub use inside::Facts;
#[cfg(target_os = "macos")]
pub use macos::Sandbox;
pub use passage::check_passage;
pub use report::{compiler_error, errors_of, excerpt};
#[cfg(target_os = "linux")]
pub use sandbox::{Sandbox, find_bwrap};
#[cfg(target_os = "linux")]
pub use seccomp::user_namespace_filter;
pub use spec::{
    CAS_PATH, Confine, GATHERED, GIVEN_PATH, Gather, HOME_PATH, INIT_SAID, INPUT_PATH, KEPT_PATH, Limits, MemoryBy, NO_LIMITS, Over, PROBE_LIMITS, PROGRAMS_PATH, REGISTRY_LIMITS, REGISTRY_PLANNED_MEMORY, RunResult, SCRATCH, SCRATCH_PATH, SIZES, Sink, Spec, Started, Told, TEMP_PATH, TOOLCHAIN_PATH, Tree, WORKSPACE_PATH, look_path, read_links, unfinished, without_root,
};
