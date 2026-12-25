//! macOS, where rack has nothing that confines a command: it refuses to build, test or run there.

use std::convert::Infallible;

use rack_failure::{Code, Error, Result};
use rack_transport::Cancel;

use crate::spec::{Confine, Limits, RunResult, Spec};

/// Runs commands confined. No value of it can be made, so nothing runs unconfined in its place.
#[derive(Debug, Clone)]
pub struct Sandbox(Infallible);

impl Sandbox {
    /// Fails closed with UNSUPPORTED_HOST.
    pub fn new() -> Result<Sandbox> {
        Err(Error::new(Code::UnsupportedHost, "rack cannot confine a build on macOS, and runs none unconfined").with("check", "sandbox"))
    }

    /// Checks from inside that the confinement holds.
    pub fn probe(&self, _: &Cancel, _: Limits) -> Result<String> {
        match self.0 {}
    }
}

impl Confine for Sandbox {
    fn run(&self, _: &Cancel, _: &Spec) -> Result<RunResult> {
        match self.0 {}
    }
}
