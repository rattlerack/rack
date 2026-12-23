//! What the terminal's signals do to a command. Ctrl-C goes to the user's own program once `rack
//! run` has started it; before that, and in every other command, the first cancels what runs and
//! the next ends rack at once. Ctrl-Z stops the command with what it runs.

use std::fs::File;
use std::io::Read;
use std::os::fd::FromRawFd;
use std::sync::atomic::{AtomicI32, Ordering};
use std::sync::Mutex;

use rack_failure::{Code, Error};
use rack_terminal::{Act, Phase, interrupt};
use rack_transport::Cancel;

use crate::Out;
use crate::speak::{record, refused};

/// The write end of the pipe the signal handler writes to.
static SIGNALLED: AtomicI32 = AtomicI32::new(-1);
/// Where a command that is ended at once answers a program: its stdout, under `--json`.
static ANSWERS: Mutex<Option<Out>> = Mutex::new(None);

extern "C" fn on_signal(signal: libc::c_int) {
    let fd = SIGNALLED.load(Ordering::Relaxed);
    if fd >= 0 {
        // SAFETY: write(2) is async-signal-safe, and the byte outlives the call.
        unsafe { libc::write(fd, (&(signal as u8) as *const u8).cast(), 1) };
    }
}

/// Has a command that is ended at once answer on `out`, or no longer.
pub(crate) fn answer_on(out: Option<Out>) {
    *ANSWERS.lock().unwrap_or_else(std::sync::PoisonError::into_inner) = out;
}

/// Ends rack now: whatever it leaves, the next command puts in order.
fn end_now() -> ! {
    rack_terminal::give_back();
    if let Ok(mut answers) = ANSWERS.try_lock()
        && let Some(out) = answers.take()
        // A stdout that is being written, to a reader that does not read, is not waited for.
        && let Ok(free) = out.try_lock().map(drop)
    {
        let () = free;
        let _ = record(&out, &refused(&Error::new(Code::Cancelled, "rack was ended before it was done")));
    }
    std::process::exit(Code::Cancelled.exit_status());
}

/// Stops this process, and what it runs, until the shell has it go on.
fn stop(cancel: &Cancel) {
    rack_terminal::suspend(|| {
        cancel.freeze(true);
        // As a command that handles nothing stops, for the shell to say so. In a job that no shell
        // could have go on again, the kernel ignores it.
        // SAFETY: raising a signal has no memory effects, and its default action stops the process.
        unsafe {
            libc::signal(libc::SIGTSTP, libc::SIG_DFL);
            libc::raise(libc::SIGTSTP);
        }
        handle(libc::SIGTSTP);
        cancel.freeze(false);
    });
}

/// Handles SIGINT, SIGTERM and SIGTSTP for the command that `cancel` cancels: the handler writes to
/// a pipe, which a thread reads. A program that rack starts gets the default dispositions back when it
/// is executed.
pub fn watch(cancel: &Cancel) {
    let mut fds = [0; 2];
    // SAFETY: fds has room for the two descriptors pipe2 returns.
    if unsafe { libc::pipe2(fds.as_mut_ptr(), libc::O_CLOEXEC) } != 0 {
        return;
    }
    SIGNALLED.store(fds[1], Ordering::Relaxed);
    let cancel = cancel.clone();
    // SAFETY: fds[0] is the read end just made, owned by the file from here on.
    let mut read_end = unsafe { File::from_raw_fd(fds[0]) };
    std::thread::spawn(move || {
        let (mut byte, mut phase) = ([0u8; 1], Phase::Running);
        while read_end.read(&mut byte).is_ok_and(|n| n == 1) {
            match i32::from(byte[0]) {
                libc::SIGTSTP => stop(&cancel),
                libc::SIGINT if cancel.interrupt() => {}
                _ => {
                    let act;
                    (act, phase) = interrupt(phase);
                    match act {
                        Act::Cancel => cancel.cancel(),
                        Act::EndNow => end_now(),
                    }
                }
            }
        }
    });
    for signal in [libc::SIGINT, libc::SIGTERM, libc::SIGTSTP] {
        // SAFETY: a zeroed action is valid for the call to fill.
        let ignored = unsafe {
            let mut action: libc::sigaction = std::mem::zeroed();
            libc::sigaction(signal, std::ptr::null(), &mut action);
            action.sa_sigaction == libc::SIG_IGN
        };
        // A signal that rack was started to ignore, as a shell with no job control has it for what it
        // runs in the background, stays ignored.
        if !ignored {
            handle(signal);
        }
    }
}

/// Has [`on_signal`] handle `signal`.
fn handle(signal: libc::c_int) {
    // SAFETY: the handler only loads an atomic and calls write(2).
    unsafe {
        let mut action: libc::sigaction = std::mem::zeroed();
        action.sa_sigaction = on_signal as *const () as usize;
        action.sa_flags = libc::SA_RESTART;
        libc::sigemptyset(&mut action.sa_mask);
        libc::sigaction(signal, &action, std::ptr::null_mut());
    }
}
