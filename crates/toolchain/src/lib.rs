//! rack's toolchain store (specification sections 7.2, 7.6 and 8.2, F04): installing, selecting,
//! verifying and removing Rattle toolchains, and diagnosing the host (rack doctor, F19).

mod decide;
mod doctor;
mod host;
mod inventory;
mod smoke;
mod store;

pub use decide::{DefaultVerdict, InstallVerdict, InstalledToolchain, RemoveVerdict, Store, decide_default, decide_install, decide_remove, install, remove, set_default};
pub use doctor::{Check, FAIL, HostInfo, NOT_APPLICABLE, PASS, Report, WARNING};
pub use host::{Dirs, FreeBytes, HOST_FREE_GIB, HOST_MACOS, HOST_MEMORY_GIB, HOST_LIBRARIES, Host, LEFT_BY_KEPT_BYTES, LookPath, MIN_BUBBLEWRAP, MIN_FREE_BYTES, MIN_MEMORY_BYTES, TESTED_HOSTS, free_bytes};
pub use inventory::{Inventory, cancelled, check_extracted, parse_inventory, verify_tree};
pub use smoke::smoke;
pub use store::{AvailableToolchain, DEFAULT_LOCK_WAIT, DefaultResult, InstallResult, Installed, ListResult, ListedToolchain, Manager, RemoveResult, TOOLCHAIN_STEP, damaged, make_read_only, upstream_inputs_sha256, Promotions};

#[cfg(test)]
mod doctor_test;
#[cfg(test)]
mod store_test;
