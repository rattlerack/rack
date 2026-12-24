//! The sandbox's probe (S05): an empty sandbox that checks from inside that its confinement
//! holds.

use std::sync::{Arc, Mutex};
use std::time::Duration;

use rack_failure::{Code, Error, Result};
use rack_transport::Cancel;

use crate::init::Facts;
use crate::sandbox::{BUILD_LIMITS, Limits, SCRATCH_PATH, Sandbox, Sink, Spec};

/// The limits of the sandbox the probe makes: the build's, for ten seconds, so that a probe
/// establishes exactly the limits a build gets.
pub const PROBE_LIMITS: Limits = Limits { timeout: Duration::from_secs(10), ..BUILD_LIMITS };

/// Why a sandbox that did not start failed, from its exit status and what bubblewrap said; when the
/// host withholds namespaces, with where to allow them.
fn why_it_failed(exit_code: i32, said: &str) -> String {
    let namespaces = ["new namespace", "new cgroup namespace", "uid map"].iter().any(|w| said.contains(w));
    let how = if namespaces {
        ". This user needs user namespaces: allow them in the sysctls user.max_user_namespaces, kernel.unprivileged_userns_clone and kernel.apparmor_restrict_unprivileged_userns, those that this host has"
    } else {
        ""
    };
    format!("its probe exited with {exit_code} ({said}){how}")
}

impl Sandbox {
    /// Runs the sandbox with nothing in it and checks from inside that its confinement holds
    /// (S05): only a loopback interface and no route, no host process, home or socket in sight,
    /// no capability, a cgroup namespace of its own, and a writable scratch tmpfs of the size
    /// asked for. Any of these failing is an unsupported host, named in the failure.
    pub fn probe(&self, cancel: &Cancel, limits: Limits) -> Result<Facts> {
        let stdout = Arc::new(Mutex::new(Vec::<u8>::new()));
        let stderr = Arc::new(Mutex::new(Vec::<u8>::new()));
        let spec = Spec { limits, stdout: Some(stdout.clone() as Sink), stderr: Some(stderr.clone() as Sink), ..Spec::default() };
        let res = self.run_as(cancel, &spec, true)?;
        let fail = |msg: String| Error::new(Code::UnsupportedHost, format!("the sandbox does not hold: {msg}")).with("check", "sandbox");
        let said = String::from_utf8_lossy(&stderr.lock().unwrap()).trim().to_string();
        if res.exit_code != 0 || res.ended().is_some() {
            return Err(fail(why_it_failed(res.exit_code, &said)));
        }
        let f: Facts = serde_json::from_slice(&stdout.lock().unwrap()).map_err(|e| fail(format!("its probe's report does not parse: {e}")))?;
        // SAFETY: getuid has no preconditions and cannot fail.
        let uid = unsafe { libc::getuid() };
        if f.interfaces != ["lo"] {
            return Err(fail(format!("it has the network interfaces [{}]; it must have only lo", f.interfaces.join(" "))));
        }
        if f.routes != 0 {
            return Err(fail(format!("it has {} network routes; it must have none", f.routes)));
        }
        if f.processes > 3 {
            return Err(fail(format!("it sees {} processes; a PID namespace of its own shows only the sandbox's", f.processes)));
        }
        if f.cgroup != "0::/" {
            return Err(fail(format!("its cgroup is {:?}; a cgroup namespace of its own shows 0::/", f.cgroup)));
        }
        if !f.host_paths_seen.is_empty() {
            return Err(fail(format!("it sees the host's {}", f.host_paths_seen.join(", "))));
        }
        if f.cap_effective != "0000000000000000" {
            return Err(fail(format!("it holds capabilities {}", f.cap_effective)));
        }
        if f.uid != uid {
            return Err(fail(format!("it runs as uid {}, not {uid}", f.uid)));
        }
        if !f.scratch_writable {
            return Err(fail(format!("its scratch {SCRATCH_PATH} is not writable")));
        }
        // tmpfs rounds its size down to whole pages.
        let want = limits.scratch_bytes & !4095;
        if f.scratch_bytes != want {
            return Err(fail(format!(
                "its scratch tmpfs holds {} bytes, not {want}: bubblewrap 0.7 or later is needed for a bounded tmpfs (--size)",
                f.scratch_bytes
            )));
        }
        Ok(f)
    }
}

#[cfg(test)]
mod tests {
    use super::why_it_failed;

    // A host without user namespaces is told so and where to allow them, in each of the words
    // bubblewrap has for it; another failure is passed on as it is.
    #[test]
    fn a_host_without_user_namespaces_is_told_how_to_allow_them() {
        for said in [
            "bwrap: No permissions to create a new namespace, likely because the kernel does not allow non-privileged user namespaces.",
            "bwrap: No permissions to creating new namespace, likely because the kernel does not allow non-privileged user namespaces.",
            "bwrap: Creating new namespace failed: nesting depth or /proc/sys/user/max_*_namespaces exceeded (ENOSPC)",
            "bwrap: setting up uid map: Permission denied",
        ] {
            let why = why_it_failed(1, said);
            assert!(why.contains(said) && why.contains("user.max_user_namespaces") && why.contains("apparmor_restrict_unprivileged_userns"), "{why}");
        }
        assert_eq!(why_it_failed(127, "bwrap: execvp: No such file"), "its probe exited with 127 (bwrap: execvp: No such file)");
    }
}
