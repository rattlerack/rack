//! Prepares, reviews and publishes registry cans (specification sections 7.3, 7.4, 8.4,
//! 8.5, 8.6 and 13.3; F06, F13–F15): the deterministic source archive and index entry of rack
//! can prepare, the index of cans and what a run does to follow it, the registry's append-only ledger of SDKs, releases and owners in
//! release/catalog-state, the maintainer's review, checked build, publication and status
//! changes, and the signed catalog snapshots generated from that ledger.

mod archive;
mod build;
mod flate;
mod index;
mod ledger;
mod policy;
mod prepare;
mod publication;
mod review;
mod snapshot;
mod state;
mod tree;

pub use archive::{archive_name, archive_root, file_hashes, pack};
pub use build::{CheckRequest, CheckResult, Checker, build};
pub use flate::Deflater;
pub use index::{CANS_DIR, Change as IndexChange, Index, Indexed, Listing, Next, Permission, Progress, Proposed, Refusal as IndexRefusal, Release as IndexRelease, Run, Step, check_change, follow, next, permit, plan};
pub use ledger::{Dep, Event, Facts, Ledger, MAX_RELEASES, Owner, Refusal, describe, event_of, refusal_of, step};
pub use policy::*;
pub use prepare::{Prepared, Source, VERSION_FILE, compare_with_commit, left_out, notice_outside, notice_remark, prepare, read_project, require_committed, source_of};
pub use publication::{Built, ENTRY_FILE, EVIDENCE_DIR, RELEASE_FILE, Uploads, add_sdk, publish, read_built, set_owner, set_release, set_sdk, write_built};
pub use review::{CHANNEL, Candidate, Listed, SDK_PRODUCT, SdkSource, asset_url, report_name, results_name, review};
pub use snapshot::{PAYLOAD_FILE, SEED_SIZE, envelope_size, make_snapshot, prepare_out, read_signing_key, sign, snapshot_file, write_new};
pub use state::{CONFIG_FILE, LEDGER_DIR, SNAPSHOTS_DIR, STATE_DIR, Snapshot, State, check_review_policy, create_file, init_state};
pub use tree::{Compared, Difference, File, FileState, Git, Tree, clean_path, github_repository, read_dir, read_regular};

#[cfg(test)]
mod fixture_test;
#[cfg(test)]
mod build_test;
#[cfg(test)]
mod can_test;
#[cfg(test)]
mod index_test;
#[cfg(test)]
mod registry_test;
#[cfg(test)]
mod seeds_test;
