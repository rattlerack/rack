//! rack's catalog trust: verification of signed catalogs and the decision whether to accept
//! them (specification sections 7.4 and 12, S02 and S03), and whether a yanked or revoked
//! record may be used (F15); and the same of the platform list and the list of cans that stand beside a catalog, and of the promotion list.

mod cans;
mod decide;
mod platforms;
mod promotions;
mod store;

pub use cans::*;
pub use decide::*;
pub use platforms::*;
pub use promotions::*;
pub use store::*;

#[cfg(test)]
mod platforms_test;
#[cfg(test)]
mod promotions_test;
#[cfg(test)]
mod store_test;
