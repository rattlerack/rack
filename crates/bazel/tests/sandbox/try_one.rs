//! What the Mac's tests try, the same inside a sandbox and out of it: this binary, started with
//! [`TRY`], tries one thing, says "reached" or "refused", and ends.

use std::ffi::{CString, c_char, c_int};
use std::fs;
use std::net::{TcpListener, TcpStream};
use std::os::unix::net::UnixStream;
use std::process::{Command, Stdio};

use rack_bazel::*;
use rack_transport::Cancel;

use crate::common::{cmd, run, test_limits};

pub const TRY: &str = "__try";

unsafe extern "C" {
    static bootstrap_port: libc::mach_port_t;
    fn sandbox_init(profile: *const c_char, flags: u64, error: *mut *mut c_char) -> c_int;
    fn bootstrap_look_up(bootstrap: libc::mach_port_t, name: *const c_char, service: *mut libc::mach_port_t) -> c_int;
}

/// Tries what the arguments name.
pub fn try_one(args: &[String]) -> i32 {
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    let reached = match &args[..] {
        ["read", path] => fs::read(path).is_ok(),
        ["list", path] => fs::read_dir(path).is_ok(),
        ["look-at", path] => fs::symlink_metadata(path).is_ok(),
        ["write", path] => fs::write(path, "planted").is_ok(),
        ["connect", port] => TcpStream::connect(("127.0.0.1", port.parse().unwrap())).is_ok(),
        ["listen"] => TcpListener::bind("127.0.0.1:0").is_ok(),
        ["connect-file", path] => UnixStream::connect(path).is_ok(),
        ["service", name] => {
            let (name, mut port) = (CString::new(*name).unwrap(), 0);
            // SAFETY: name is a NUL-terminated string and port a port for the call to fill.
            unsafe { bootstrap_look_up(bootstrap_port, name.as_ptr(), &mut port) == 0 }
        }
        // SAFETY: signal 0 only asks whether the process could be signalled.
        ["signal", pid] => unsafe { libc::kill(pid.parse().unwrap(), 0) == 0 },
        ["arguments", pid] => {
            let mut name = [libc::CTL_KERN, libc::KERN_PROCARGS2, pid.parse().unwrap()];
            let (mut buf, mut len) = (vec![0u8; 1 << 20], 1usize << 20);
            // SAFETY: name has three numbers, and buf the length given.
            unsafe { libc::sysctl(name.as_mut_ptr(), 3, buf.as_mut_ptr().cast(), &mut len, std::ptr::null_mut(), 0) == 0 }
        }
        ["shm"] => {
            let name = CString::new(format!("/rack-test-{}", std::process::id())).unwrap();
            // SAFETY: name is a NUL-terminated string, and the object is removed at once.
            unsafe { libc::shm_open(name.as_ptr(), libc::O_CREAT | libc::O_RDWR, 0o600) >= 0 && libc::shm_unlink(name.as_ptr()) == 0 }
        }
        ["sysv-shm"] => {
            // To make one is enough: a sandbox may be let make it and not remove it.
            // SAFETY: a segment of its own, removed at once where that is allowed.
            unsafe {
                let id = libc::shmget(libc::IPC_PRIVATE, 4096, libc::IPC_CREAT | 0o600);
                if id >= 0 {
                    libc::shmctl(id, libc::IPC_RMID, std::ptr::null_mut());
                }
                id >= 0
            }
        }
        ["another-profile"] => {
            let mut why = std::ptr::null_mut();
            // SAFETY: the profile is a NUL-terminated string, and why a pointer for the call to fill.
            unsafe { sandbox_init(c"(version 1)(allow default)".as_ptr(), 0, &mut why) == 0 }
        }
        ["another-sandbox"] => Command::new("/usr/bin/sandbox-exec").args(["-p", "(version 1)(allow default)", "/usr/bin/true"]).stderr(Stdio::null()).status().is_ok_and(|s| s.success()),
        // A sandbox that this process holds while it runs, for a test that kills it.
        ["hold", seconds] => {
            let spec = Spec { command: cmd(&format!("(trap '' TERM HUP; exec sleep {seconds}) & exec sleep {seconds}")), limits: test_limits(), ..Spec::default() };
            Sandbox::new(std::path::Path::new("")).unwrap().run(&Cancel::new(), &spec).is_ok()
        }
        _ => panic!("nothing to try: {args:?}"),
    };
    println!("{}", if reached { "reached" } else { "refused" });
    0
}

/// The command that tries this.
pub fn trying(what: &[&str]) -> Vec<String> {
    let itself = fs::canonicalize(std::env::current_exe().unwrap()).unwrap().display().to_string();
    [itself, TRY.into()].into_iter().chain(what.iter().map(|w| w.to_string())).collect()
}

/// Tries each of these outside, where it has to be reached, and in one sandbox, where it has not.
pub fn refused_inside(what: &[&[&str]], spec: Spec) {
    for w in what {
        let command = trying(w);
        let out = Command::new(&command[0]).args(&command[1..]).output().unwrap();
        assert_eq!(String::from_utf8_lossy(&out.stdout), "reached\n", "outside the sandbox, {w:?} has to work for this test to mean anything");
    }
    let quoted = |c: Vec<String>| c.iter().map(|a| format!("'{a}'")).collect::<Vec<_>>().join(" ");
    let script: Vec<String> = what.iter().map(|w| quoted(trying(w))).collect();
    let (res, out, err) = run(&Sandbox::new(std::path::Path::new("")).unwrap(), Spec { command: vec!["/bin/bash".into(), "-c".into(), script.join("; ")], limits: test_limits(), ..spec });
    assert_eq!(res.exit_code, 0, "{err}");
    let said: Vec<&str> = out.lines().collect();
    assert_eq!(said.len(), what.len(), "{out}{err}");
    let reached: Vec<_> = what.iter().zip(said).filter(|(_, said)| *said != "refused").collect();
    assert!(reached.is_empty(), "reached from inside: {reached:?}");
}
