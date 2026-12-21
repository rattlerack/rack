//! rack's catalog trust: verification of signed catalogs and the decision whether to accept
//! them (specification sections 7.4 and 12, S02 and S03), and whether a yanked or revoked
//! record may be used (F15).

mod decide;
mod store;

pub use decide::*;
pub use store::*;

#[cfg(test)]
mod store_test;
