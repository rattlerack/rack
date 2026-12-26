//! What the init needs of a Mac: whether it is in the sandbox, how rack lets it go and it ends with
//! rack, and what the sandbox's probe finds.

use std::ffi::{CString, c_char, c_int};
use std::fs::{self, File, OpenOptions};
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::os::fd::FromRawFd;
use std::path::PathBuf;

use serde::{Deserialize, Serialize};

use crate::confine::InitConfig;
use crate::init::FAILED;
use crate::macos::GATE_FD;
use crate::spec::SCRATCH_PATH;

/// Where a process finds its own descriptors.
pub(crate) const DESCRIPTORS: &str = "/dev/fd";

pub(crate) use crate::watch::confined as in_sandbox;

/// Waits until rack has found this process by the sandbox's marks, and from then on ends every process of
/// the sandbox when rack is gone: macOS ends no process with its parent.
pub(crate) fn guard() {
    // No other process may attach to this one, which holds the export's descriptor.
    // SAFETY: PT_DENY_ATTACH takes no address.
    unsafe { libc::ptrace(libc::PT_DENY_ATTACH, 0, std::ptr::null_mut(), 0) };
    // SAFETY: the sandbox gives the init this descriptor, which nothing else here owns.
    let mut gate = unsafe { File::from_raw_fd(GATE_FD) };
    let mut byte = [0u8; 1];
    if !matches!(gate.read(&mut byte), Ok(1)) {
        std::process::exit(FAILED);
    }
    std::thread::spawn(move || {
        // rack writes nothing more: this returns when its end closes.
        while matches!(gate.read(&mut byte), Ok(1)) {}
        // SAFETY: kill with -1 reaches every process this one may signal, which are the sandbox's
        // alone; _exit takes a plain integer.
        unsafe {
            libc::kill(-1, libc::SIGKILL);
            libc::_exit(FAILED);
        }
    });
}

/// What the sandbox's probe reports from inside.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Facts {
    /// What it reached and must not.
    pub reached: Vec<String>,
    pub scratch_bytes: i64,
    pub scratch_writable: bool,
}

impl std::fmt::Display for Facts {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}-byte scratch", self.scratch_bytes)
    }
}

unsafe extern "C" {
    static bootstrap_port: libc::mach_port_t;
    fn bootstrap_look_up(bootstrap: libc::mach_port_t, name: *const c_char, service: *mut libc::mach_port_t) -> c_int;
}

/// Services that act for whoever asks: the clipboard, opening programs, the keychain, settings and Apple events.
const SERVICES: [&str; 5] = ["com.apple.pasteboard.1", "com.apple.coreservices.launchservicesd", "com.apple.SecurityServer", "com.apple.cfprefsd.agent", "com.apple.coreservices.appleevents"];

/// Whether this process can ask a service of the system.
fn reaches(service: &str) -> bool {
    let (Ok(name), mut port) = (CString::new(service), 0) else { return false };
    // SAFETY: name is a NUL-terminated string and port a port for the call to fill.
    unsafe { bootstrap_look_up(bootstrap_port, name.as_ptr(), &mut port) == 0 }
}

/// Tries what the sandbox must refuse: `cfg.command` holds a port that rack listens on, rack's process, a
/// file and the user's home.
pub(crate) fn probe(cfg: &InitConfig) -> i32 {
    let [port, pid, file, home] = &cfg.command[..] else { return FAILED };
    let (Ok(port), Ok(pid)) = (port.parse::<u16>(), pid.parse::<libc::pid_t>()) else { return FAILED };
    let mut f = Facts::default();
    let mut tried = |reached: bool, what: String| {
        if reached {
            f.reached.push(what);
        }
    };
    tried(File::open(file).is_ok(), format!("the file {file}"));
    tried(fs::read_dir(home).is_ok(), format!("the folder {home}"));
    tried(TcpStream::connect(("127.0.0.1", port)).is_ok(), "the network".into());
    tried(TcpListener::bind("127.0.0.1:0").is_ok(), "a port to listen on".into());
    // SAFETY: signal 0 only asks whether the process could be signalled.
    tried(unsafe { libc::kill(pid, 0) } == 0, "rack's own process".into());
    for service in SERVICES {
        tried(reaches(service), format!("the service {service}"));
    }
    let scratch = PathBuf::from(format!("{}{SCRATCH_PATH}", cfg.root));
    if let Ok(c) = CString::new(scratch.to_string_lossy().as_bytes()) {
        // SAFETY: an all-zero statfs is a valid value for the call to fill.
        let mut st: libc::statfs = unsafe { std::mem::zeroed() };
        // SAFETY: c is a NUL-terminated path and st a valid statfs, both alive for the call.
        if unsafe { libc::statfs(c.as_ptr(), &mut st) } == 0 {
            f.scratch_bytes = (st.f_blocks * u64::from(st.f_bsize)) as i64;
        }
    }
    f.scratch_writable = OpenOptions::new().write(true).create(true).truncate(true).open(scratch.join("probe")).and_then(|mut p| p.write_all(b"probe")).is_ok();
    match serde_json::to_string(&f) {
        Ok(s) => {
            println!("{s}");
            0
        }
        Err(_) => FAILED,
    }
}
