//! The rack executable. Started as the sandbox's init (section S05), it runs the init; otherwise
//! it runs one rack invocation, cancelled by SIGINT or SIGTERM, and exits with its status.

use std::io::{IsTerminal, Read};
use std::os::fd::FromRawFd;
use std::sync::atomic::{AtomicI32, Ordering};
use std::sync::{Arc, Mutex};

use rack_cli::{Context, Out};
use rack_transport::Cancel;

/// The write end of the pipe the signal handler writes to.
static SIGNALLED: AtomicI32 = AtomicI32::new(-1);

extern "C" fn on_signal(_: libc::c_int) {
    let fd = SIGNALLED.load(Ordering::Relaxed);
    if fd >= 0 {
        // SAFETY: write(2) is async-signal-safe, and the byte outlives the call.
        unsafe { libc::write(fd, b"!".as_ptr().cast(), 1) };
    }
}

/// Cancels `cancel` on SIGINT or SIGTERM: the handler writes to a pipe, which a thread reads.
/// A program rack starts gets the default dispositions back when it is executed.
fn cancel_on_signals(cancel: &Cancel) {
    let mut fds = [0; 2];
    // SAFETY: fds has room for the two descriptors pipe2 returns.
    if unsafe { libc::pipe2(fds.as_mut_ptr(), libc::O_CLOEXEC) } != 0 {
        return;
    }
    SIGNALLED.store(fds[1], Ordering::Relaxed);
    let cancel = cancel.clone();
    // SAFETY: fds[0] is the read end just made, owned by the file from here on.
    let mut read_end = unsafe { std::fs::File::from_raw_fd(fds[0]) };
    std::thread::spawn(move || {
        let mut byte = [0u8; 1];
        while read_end.read(&mut byte).is_ok_and(|n| n == 1) {
            cancel.cancel();
        }
    });
    for signal in [libc::SIGINT, libc::SIGTERM] {
        // SAFETY: the handler only loads an atomic and calls write(2).
        unsafe {
            let mut action: libc::sigaction = std::mem::zeroed();
            action.sa_sigaction = on_signal as *const () as usize;
            action.sa_flags = libc::SA_RESTART;
            libc::sigemptyset(&mut action.sa_mask);
            libc::sigaction(signal, &action, std::ptr::null_mut());
        }
    }
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    if args.get(1).map(String::as_str) == Some(rack_bazel::INIT_COMMAND) {
        std::process::exit(rack_bazel::init(&args[2..]));
    }
    let cancel = Cancel::new();
    cancel_on_signals(&cancel);
    let stdout: Out = Arc::new(Mutex::new(std::io::stdout()));
    let stderr: Out = Arc::new(Mutex::new(std::io::stderr()));
    let getenv = |k: &str| std::env::var_os(k);
    let releases = match rack_release::baked().map(rack_cli::ReleaseSource::new).transpose() {
        Ok(r) => r,
        Err(e) => {
            eprintln!("rack: {e}");
            std::process::exit(e.code.exit_status());
        }
    };
    let ctx = Context {
        stdout,
        stderr,
        getenv: &getenv,
        environment: &rack_cli::system_manager,
        sandbox: &rack_bazel::Sandbox::new,
        cancel: &cancel,
        cwd: std::env::current_dir().map_err(|e| e.to_string()),
        program: std::env::current_exe().map_err(|e| e.to_string()),
        releases,
        sdk: rack_cli::SDK,
        terminal: std::io::stderr().is_terminal(),
        background: &rack_cli::start_background_check,
    };
    let code = rack_cli::run(&ctx, &args[1..]);
    std::process::exit(code);
}
