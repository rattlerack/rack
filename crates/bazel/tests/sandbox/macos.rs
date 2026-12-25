//! macOS, where rack has no sandbox.

use rack_bazel::Sandbox;
use rack_failure::Code;
use rack_registrytest::{Outcome, Test};

pub const TESTS: [Test; 1] = [("a_mac_fails_closed", a_mac_fails_closed)];

// Nothing runs unconfined: there is no sandbox to run it in, and the failure says so.
fn a_mac_fails_closed() -> Outcome {
    let err = Sandbox::new().unwrap_err();
    assert!(err.code == Code::UnsupportedHost && err.to_string().contains("macOS"), "{err}");
    Ok(())
}
