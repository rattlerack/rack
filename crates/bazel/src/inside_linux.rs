//! What the init needs of Linux: whether it is in the sandbox, how it keeps itself from the command, and
//! what the sandbox's probe finds.

use std::ffi::CString;
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::os::unix::fs::OpenOptionsExt;
use std::path::Path;

use serde::{Deserialize, Serialize};

use crate::confine::InitConfig;
use crate::init::FAILED;
use crate::sandbox::SANDBOX_HOSTNAME;
use crate::spec::SCRATCH_PATH;

/// Where a process finds its own descriptors.
pub(crate) const DESCRIPTORS: &str = "/proc/self/fd";

/// No other process in the sandbox may read this one's descriptors.
pub(crate) fn guard() {
    // SAFETY: prctl with PR_SET_DUMPABLE takes plain integers.
    unsafe { libc::prctl(libc::PR_SET_DUMPABLE, 0, 0, 0, 0) };
}

/// What the sandbox's probe reports from inside.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "PascalCase")]
pub struct Facts {
    #[serde(rename = "UID")]
    pub uid: u32,
    #[serde(rename = "GID")]
    pub gid: u32,
    #[serde(rename = "PID")]
    pub pid: u32,
    pub processes: usize,
    pub interfaces: Vec<String>,
    pub routes: usize,
    pub scratch_bytes: i64,
    pub cgroup: String,
    pub host_paths_seen: Vec<String>,
    pub cap_effective: String,
    pub scratch_writable: bool,
}

impl std::fmt::Display for Facts {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "interfaces [{}], {} routes, {} processes, cgroup {:?}, {}-byte scratch", self.interfaces.join(" "), self.routes, self.processes, self.cgroup, self.scratch_bytes)
    }
}

/// Host paths that must not exist in the sandbox.
const PROBED_HOST_PATHS: [&str; 8] = ["/home", "/root", "/run", "/var", "/mnt", "/media", "/srv", "/opt"];

pub(crate) fn probe(_: &InitConfig) -> i32 {
    // SAFETY: these calls have no preconditions and cannot fail.
    let (uid, gid) = unsafe { (libc::getuid(), libc::getgid()) };
    let mut f = Facts { uid, gid, pid: std::process::id(), ..Facts::default() };
    if let Ok(entries) = fs::read_dir("/proc") {
        f.processes = entries.flatten().filter(|e| e.file_name().to_string_lossy().parse::<u64>().is_ok()).count();
    }
    if let Ok(data) = fs::read_to_string("/proc/net/dev") {
        for line in data.split('\n').skip(2) {
            if let Some((name, _)) = line.trim().split_once(':') {
                f.interfaces.push(name.to_string());
            }
        }
    }
    for table in ["/proc/net/route", "/proc/net/ipv6_route"] {
        if let Ok(data) = fs::read_to_string(table) {
            for (i, line) in data.trim().split('\n').enumerate() {
                if line.is_empty() || (table == "/proc/net/route" && i == 0) {
                    continue;
                }
                // The loopback's own IPv6 routes are not a way out.
                if line.split_whitespace().last() == Some("lo") {
                    continue;
                }
                f.routes += 1;
            }
        }
    }
    if let Ok(c) = CString::new(SCRATCH_PATH) {
        // SAFETY: an all-zero statfs is a valid value for the call to fill.
        let mut st: libc::statfs = unsafe { std::mem::zeroed() };
        // SAFETY: c is a NUL-terminated path and st a valid statfs, both alive for the call.
        if unsafe { libc::statfs(c.as_ptr(), &mut st) } == 0 {
            // f_bsize is signed in glibc and unsigned in musl.
            #[allow(clippy::unnecessary_cast)]
            let block = st.f_bsize as i64;
            f.scratch_bytes = st.f_blocks as i64 * block;
        }
    }
    if let Ok(data) = fs::read_to_string("/proc/self/cgroup") {
        f.cgroup = data.trim().to_string();
    }
    f.host_paths_seen = PROBED_HOST_PATHS.iter().filter(|p| fs::symlink_metadata(p).is_ok()).map(|p| p.to_string()).collect();
    if let Ok(data) = fs::read_to_string("/proc/self/status")
        && let Some(v) = data.lines().find_map(|l| l.strip_prefix("CapEff:")) {
            f.cap_effective = v.trim().to_string();
        }
    f.scratch_writable = OpenOptions::new().write(true).create(true).truncate(true).mode(0o600).open(Path::new(SCRATCH_PATH).join("probe")).and_then(|mut p| p.write_all(b"probe")).is_ok();
    match serde_json::to_string(&f) {
        Ok(s) => {
            println!("{s}");
            0
        }
        Err(_) => FAILED,
    }
}

/// Whether this process is in rack's sandbox: its host name is the sandbox's, and process 1 of
/// its PID namespace is bubblewrap, as only a namespace of the sandbox's own has it.
pub(crate) fn in_sandbox() -> bool {
    let mut name = [0u8; 256];
    // SAFETY: name is a buffer of the length given.
    if unsafe { libc::gethostname(name.as_mut_ptr().cast(), name.len()) } != 0 {
        return false;
    }
    let end = name.iter().position(|b| *b == 0).unwrap_or(name.len());
    if &name[..end] != SANDBOX_HOSTNAME.as_bytes() {
        return false;
    }
    let Ok(first) = fs::read("/proc/1/cmdline") else { return false };
    let program = first.split(|b| *b == 0).next().unwrap_or_default();
    Path::new(std::ffi::OsStr::new(std::str::from_utf8(program).unwrap_or_default())).file_name().is_some_and(|n| n == "bwrap")
}
