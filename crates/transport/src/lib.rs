//! rack's transport (specification sections 7.6 and 8.6, S04): fetches over HTTPS under a host
//! policy, the content-addressed cache of verified archives, and safe archive extraction.

mod cas;
mod downloads;
mod extract;
mod fetch;
mod hold;
mod unpack;

pub use cas::{Cas, DEFAULT_CACHE_CAP, DEFAULT_LOCK_WAIT, free_bytes, is_digest, sha256_hex, sha256_of, sha256_unless};
pub use downloads::{Download, Downloads, InUse, MAX_DOWNLOAD};
pub use extract::{CAN_LIMITS, File, Limits, TOOLCHAIN_LIMITS, extract, extract_unsynced, read_member, read_plain_tar};
pub use fetch::{Cancel, Hosts, Known, MAX_REDIRECTS, Policy, Running, Transport, archive_policy, catalog_policy, fetch_bytes};
pub use hold::{Held, PruneResult, VIEW_PREFIX};

#[cfg(test)]
mod extract_test;
#[cfg(test)]
mod unpack_test;
#[cfg(test)]
mod hold_test;
