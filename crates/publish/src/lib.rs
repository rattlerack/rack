//! Prepares, reviews and publishes registry cans (specification sections 7.3, 7.4, 8.4,
//! 8.5, 8.6 and 13.3; F06, F13–F15): the deterministic source archive and index entry of rack
//! can prepare, the index of cans and what a run does to follow it, the registry's append-only ledger of toolchains, releases and owners in
//! release/catalog-state, the maintainer's review, checked build, publication and status
//! changes, and the signed catalog snapshots generated from that ledger.

mod archive;
mod build;
mod flate;
mod index;
mod ledger;
mod platforms;
mod policy;
mod prepare;
mod promotions;
mod news;
mod proof;
mod proved;
mod recipe;
mod publication;
mod review;
mod snapshot;
mod state;
mod targets;
mod tree;

pub use archive::{archive_name, archive_root, file_hashes, pack};
pub use build::{CheckRequest, Proved, Prover, Tested, Tester, build, select_toolchain, test};
pub use flate::Deflater;
pub use index::{CANS_DIR, Index, IndexSource, Indexed, Listing, RECIPES_DIR, RecipeFile, Refusal as IndexRefusal, Release as IndexRelease, Step, follow, plan};
pub use ledger::{Dep, Event, Facts, Ledger, MAX_RELEASES, Owner, Refusal, describe, event_of, refusal_of, step};
pub use promotions::{Change as PromotionChange, NextPromotions, PromotionEvent, PromotionRefusal, make_promotions, promoted_now, sign_promotions, step_promotions};
pub use platforms::{PlatformEvent, PlatformFacts, PlatformRefusal, platform_event_of, step_platforms};
pub use policy::*;
pub use prepare::{Prepared, Project, Reader, Source, VERSION_FILE, allowances_remark, compare_with_commit, left_out, prepare, read_project, repository_root, require_committed, source_of, terms_of, write_prepared};
pub use publication::{Built, ENTRY_FILE, EVIDENCE_DIR, RELEASE_FILE, Uploads, add_platform_file, add_toolchain, publish, read_built, set_owner, set_platform_file, set_release, set_toolchain, write_built};
pub use news::{Brought, Can as KnownCan, Followed, Listed as ListedVersion, News, Next, Tag, followed, match_seen, next};
pub use proof::{PROOF_FILE, add_proof, prove};
pub use proved::{Contracted, Derived, ProvedFacts, ProvedRefusal, TRUSTED, decide_statement, derive};
pub use recipe::{Name as CanFile, Origin, Packaged, Recipe, RecipeRefusal, given, package_head, take};
pub use review::{CHANNEL, Candidate, Listed, TOOLCHAIN_PRODUCT, ToolchainSource, asset_url, no_test_dependencies, record_to_come, report_name, results_name, review};
pub use snapshot::{CANS_FILE, Made, PAYLOAD_FILE, PLATFORMS_FILE, SEED_SIZE, envelope_size, make_snapshot, prepare_out, read_signing_key, sign, sign_cans, sign_platforms, snapshot_file, unwritable, write_new};
pub use state::{CAN_LISTS_DIR, check_review_policy, CONFIG_FILE, create_file, init_state, LEDGER_DIR, PLATFORMS_DIR, PROMOTIONS_DIR, SignedPromotions, Snapshot, SNAPSHOTS_DIR, State, STATE_DIR};
pub use targets::{LIBRARY_ROOTS, OtherTargets, other_targets, roots, target_of};
pub use tree::{Compared, Difference, File, FileState, Git, NotHeld, Tree, clean_path, github_repository, read_dir, read_regular};

#[cfg(test)]
mod fixture_test;
#[cfg(test)]
mod build_test;
#[cfg(test)]
mod can_test;
#[cfg(test)]
mod index_test;
#[cfg(test)]
mod news_test;
#[cfg(test)]
mod proof_test;
#[cfg(test)]
mod proved_test;
#[cfg(test)]
mod recipe_test;
#[cfg(test)]
mod registry_test;
#[cfg(test)]
mod promotions_test;
#[cfg(test)]
mod seeds_test;
