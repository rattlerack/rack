//! rack's transport (specification sections 7.6 and 8.6, S04): fetches over HTTPS under a host
//! policy, the content-addressed cache of verified archives, and safe archive extraction.

mod cas;
mod extract;
mod fetch;
mod hold;

pub use cas::{Cas, DEFAULT_CACHE_CAP, DEFAULT_LOCK_WAIT, free_bytes, is_digest, sha256_hex};
pub use extract::{File, Limits, PACKAGE_LIMITS, SDK_LIMITS, extract};
pub use fetch::{Cancel, GITHUB_ASSET_HOSTS, MAX_REDIRECTS, Policy, Transport, archive_policy, catalog_policy, fetch_bytes};
pub use hold::{Held, PruneResult, VIEW_PREFIX};

#[cfg(test)]
mod extract_test;
#[cfg(test)]
mod hold_test;
