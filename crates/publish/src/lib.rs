//! Prepares, reviews and publishes registry cans (specification sections 7.3, 7.4, 8.4,
//! 8.5, 8.6 and 13.3; F06, F13–F15): the deterministic source archive and submission of rack
//! can prepare, the registry's append-only ledger of SDKs, releases and owners in
//! release/catalog-state, the maintainer's review, checked build, publication and status
//! changes, and the signed catalog snapshots and static site generated from that ledger.

mod archive;
mod build;
mod flate;
mod ledger;
mod policy;
mod prepare;
mod publication;
mod review;
mod site;
mod snapshot;
mod state;
mod tree;

pub use archive::{archive_name, archive_root, file_hashes, pack};
pub use build::{CheckRequest, CheckResult, Checker, build};
pub use flate::Deflater;
pub use ledger::{Dep, Event, Facts, Ledger, MAX_RELEASES, Owner, Refusal, describe, event_of, refusal_of, step};
pub use policy::*;
pub use prepare::{Prepared, compare_with_commit, left_out, notice_outside, notice_remark, prepare, read_project, require_committed};
pub use publication::{Built, EVIDENCE_DIR, RELEASE_FILE, Uploads, add_sdk, publish, read_built, set_owner, set_release, set_sdk, write_built};
pub use review::{CHANNEL, Candidate, REVIEW_FILE, SDK_PRODUCT, SOURCE_DIR, SUBMISSION_FILE, SdkSource, asset_url, report_name, review, submission_rel};
pub use site::{LATEST_PATH, MAX_SITE_BYTES, SEARCH_INDEX_PATH, Site, build_site, latest_active, snapshot_file, snapshot_path};
pub use snapshot::{PAYLOAD_FILE, SEED_SIZE, SITE_DIR, envelope_size, make_snapshot, prepare_out, read_signing_key, sign, write_new};
pub use state::{CONFIG_FILE, LEDGER_DIR, SNAPSHOTS_DIR, STATE_DIR, Snapshot, State, check_review_policy, create_file, init_state};
pub use tree::{Compared, Difference, File, FileState, Git, Tree, clean_path, read_dir, read_regular};

#[cfg(test)]
mod fixture_test;
#[cfg(test)]
mod build_test;
#[cfg(test)]
mod can_test;
#[cfg(test)]
mod registry_test;
#[cfg(test)]
mod seeds_test;
