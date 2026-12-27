//! A terminal of its own for a sandboxed command that a person talks to, such as a debugger. The sandbox gives a command pipes and a
//! session without a terminal, so that nothing in it can reach the user's. rack's executable, started inside with
//! [`TERMINAL_COMMAND`], makes a new terminal there, has the command run on it, and passes on what is typed and shown. Ctrl-C is a
//! key like others outside, and the terminal inside makes it the signal.
//!
//! What it reads on its stdin is what a [`Keyboard`] writes: each message is its kind, the length of the rest in two bytes, and
//! the rest.

use std::fs::File;
use std::io::{self, PipeWriter, Read, Write};
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
use std::os::unix::process::{CommandExt, ExitStatusExt};
use std::process::{Child, Command, Stdio};

use rack_failure::{Code, Error, Result};

use crate::init::FAILED;

/// The argument with which rack's executable runs a command on a terminal, inside the sandbox. It is not a command for people.
pub const TERMINAL_COMMAND: &str = "__rack-terminal";

const KEYS: u8 = 0;
const SIZE: u8 = 1;

/// A terminal's rows and columns.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Size {
    pub rows: u16,
    pub columns: u16,
}

impl Size {
    fn winsize(self) -> libc::winsize {
        libc::winsize { ws_row: self.rows, ws_col: self.columns, ws_xpixel: 0, ws_ypixel: 0 }
    }
}

/// What a command on a terminal inside is told from outside: it writes to the stdin of the sandbox.
pub struct Keyboard(PipeWriter);

impl Keyboard {
    pub fn new(to: PipeWriter) -> Keyboard {
        Keyboard(to)
    }

    pub fn keys(&mut self, typed: &[u8]) -> io::Result<()> {
        typed.chunks(usize::from(u16::MAX)).try_for_each(|part| self.send(KEYS, part))
    }

    pub fn size(&mut self, size: Size) -> io::Result<()> {
        let [a, b] = size.rows.to_be_bytes();
        let [c, d] = size.columns.to_be_bytes();
        self.send(SIZE, &[a, b, c, d])
    }

    fn send(&mut self, kind: u8, rest: &[u8]) -> io::Result<()> {
        let [high, low] = (rest.len() as u16).to_be_bytes();
        self.0.write_all(&[&[kind, high, low], rest].concat())
    }
}

/// `command` as a [`Spec`](crate::Spec) names it, to run on a terminal of this kind and size. The kind is a TERM.
pub fn on_terminal(kind: &str, size: Size, command: Vec<String>) -> Result<Vec<String>> {
    let mut all = vec![own_program()?, TERMINAL_COMMAND.into(), kind.into(), size.rows.to_string(), size.columns.to_string()];
    all.extend(command);
    Ok(all)
}

/// Where a sandboxed command finds the rack that started the sandbox.
#[cfg(target_os = "linux")]
fn own_program() -> Result<String> {
    Ok(crate::sandbox::INIT_PATH.into())
}

#[cfg(not(target_os = "linux"))]
fn own_program() -> Result<String> {
    Err(Error::new(Code::UnsupportedHost, "rack makes a terminal inside its sandbox on Linux alone"))
}

/// Runs a command on a new terminal, with the arguments that [`on_terminal`] gives after [`TERMINAL_COMMAND`], and returns its
/// status, or 128 plus the signal that ended it.
pub fn terminal(args: &[String]) -> i32 {
    match run(args) {
        Ok(status) => status,
        Err(e) => {
            let _ = writeln!(io::stderr(), "rack sandbox: {e}");
            FAILED
        }
    }
}

fn run(args: &[String]) -> Result<i32> {
    let bad = || Error::new(Code::Internal, "a command on a terminal needs the terminal's kind, rows and columns, and a program");
    let [kind, rows, columns, program, rest @ ..] = args else { return Err(bad()) };
    let size = Size { rows: rows.parse().map_err(|_| bad())?, columns: columns.parse().map_err(|_| bad())? };
    let failed = |what: &'static str| move |e: io::Error| Error::wrap(Code::Internal, e, what);
    let (outer, inner) = pair(size).map_err(failed("cannot make a terminal"))?;
    let copy = |fd: &OwnedFd| fd.try_clone().map(Stdio::from).map_err(failed("cannot give out a terminal"));
    let mut command = Command::new(program);
    command.args(rest).env("TERM", kind).stdin(copy(&inner)?).stdout(copy(&inner)?).stderr(copy(&inner)?);
    // SAFETY: setsid and ioctl are async-signal-safe, and the child's stdin is the terminal.
    unsafe {
        command.pre_exec(|| {
            if libc::setsid() < 0 || libc::ioctl(libc::STDIN_FILENO, libc::TIOCSCTTY as _, 0) < 0 {
                return Err(io::Error::last_os_error());
            }
            Ok(())
        });
    }
    let mut child = command.spawn().map_err(|e| Error::wrap(Code::Internal, e, format!("cannot run {program}")))?;
    // Only the command has the terminal's inner end now, so that the outer one ends with it.
    drop((command, inner));
    let typed = File::from(outer.try_clone().map_err(failed("cannot give out a terminal"))?);
    let session = child.id() as libc::pid_t;
    std::thread::spawn(move || {
        let _ = type_in(io::stdin().lock(), typed);
        // Nobody types any more: as when a terminal is closed.
        // SAFETY: sending a signal has no memory effects; the child was not waited for by whoever ends rack.
        unsafe { libc::kill(-session, libc::SIGHUP) };
    });
    let status = show(&mut child, File::from(outer)).map_err(failed("cannot pass on what a terminal shows"))?;
    Ok(status.signal().map_or(status.code().unwrap_or(FAILED), |signal| 128 + signal))
}

/// A new terminal's outer and inner end.
fn pair(size: Size) -> io::Result<(OwnedFd, OwnedFd)> {
    let (mut outer, mut inner) = (-1, -1);
    let size = size.winsize();
    // SAFETY: the call fills the two numbers, and reads the size; it is given no name and no settings.
    if unsafe { libc::openpty(&mut outer, &mut inner, std::ptr::null_mut(), std::ptr::null_mut(), &size) } != 0 {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: both are new descriptors that this process alone owns.
    let ends = unsafe { (OwnedFd::from_raw_fd(outer), OwnedFd::from_raw_fd(inner)) };
    for end in [&ends.0, &ends.1] {
        // SAFETY: end is open.
        if unsafe { libc::fcntl(end.as_raw_fd(), libc::F_SETFD, libc::FD_CLOEXEC) } < 0 {
            return Err(io::Error::last_os_error());
        }
    }
    Ok(ends)
}

/// Passes on what a [`Keyboard`] wrote, until it ends.
fn type_in(mut from: impl Read, mut to: File) -> io::Result<()> {
    let mut rest = Vec::new();
    loop {
        let mut head = [0u8; 3];
        from.read_exact(&mut head)?;
        rest.resize(usize::from(u16::from_be_bytes([head[1], head[2]])), 0);
        from.read_exact(&mut rest)?;
        match (head[0], &rest[..]) {
            (KEYS, keys) => to.write_all(keys)?,
            (SIZE, &[a, b, c, d]) => {
                let size = Size { rows: u16::from_be_bytes([a, b]), columns: u16::from_be_bytes([c, d]) }.winsize();
                // SAFETY: the call only reads the size.
                unsafe { libc::ioctl(to.as_raw_fd(), libc::TIOCSWINSZ as _, &size) };
            }
            _ => return Err(io::Error::new(io::ErrorKind::InvalidData, "no message of a keyboard")),
        }
    }
}

/// Passes on what the terminal shows until the command has ended and all of it was read. What the command left running may hold the
/// terminal still, and is not waited for.
fn show(child: &mut Child, mut from: File) -> io::Result<std::process::ExitStatus> {
    let (mut out, mut buf, mut ended) = (io::stdout().lock(), [0u8; 16 << 10], None);
    loop {
        let mut p = libc::pollfd { fd: from.as_raw_fd(), events: libc::POLLIN, revents: 0 };
        // SAFETY: p is one pollfd for the call.
        let ready = unsafe { libc::poll(&mut p, 1, if ended.is_some() { 0 } else { 50 }) };
        if ready > 0 {
            // The outer end cannot be read once the last inner one is closed.
            if let Some(n) = from.read(&mut buf).ok().filter(|n| *n > 0) {
                out.write_all(&buf[..n])?;
                out.flush()?;
                continue;
            }
            return ended.map_or_else(|| child.wait(), Ok);
        }
        if let Some(status) = ended {
            return Ok(status);
        }
        ended = child.try_wait()?;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keys_and_sizes_arrive_as_they_were_sent() {
        let size = Size { rows: 30, columns: 101 };
        let (outer, inner) = pair(Size { rows: 1, columns: 1 }).unwrap();
        // As the program that reads keys one by one has it: nothing is echoed or edited.
        // SAFETY: a zeroed termios is valid for the calls to fill and read.
        unsafe {
            let mut t: libc::termios = std::mem::zeroed();
            assert_eq!(libc::tcgetattr(inner.as_raw_fd(), &mut t), 0);
            libc::cfmakeraw(&mut t);
            assert_eq!(libc::tcsetattr(inner.as_raw_fd(), libc::TCSANOW, &t), 0);
        }
        let (r, w) = io::pipe().unwrap();
        let mut keyboard = Keyboard::new(w);
        keyboard.size(size).unwrap();
        keyboard.keys(b"n\x03\x1b[A").unwrap();
        drop(keyboard);
        assert_eq!(type_in(r, File::from(outer.try_clone().unwrap())).unwrap_err().kind(), io::ErrorKind::UnexpectedEof);
        let mut got = [0u8; 5];
        File::from(inner.try_clone().unwrap()).read_exact(&mut got).unwrap();
        assert_eq!(&got, b"n\x03\x1b[A");
        // SAFETY: a zeroed winsize is valid for the call to fill.
        let now = unsafe {
            let mut s: libc::winsize = std::mem::zeroed();
            libc::ioctl(inner.as_raw_fd(), libc::TIOCGWINSZ, &mut s);
            s
        };
        assert_eq!((now.ws_row, now.ws_col), (30, 101));
    }

    #[test]
    fn a_message_of_no_kind_is_refused() {
        let (outer, _inner) = pair(Size { rows: 1, columns: 1 }).unwrap();
        assert_eq!(type_in(&[7u8, 0, 1, b'x'][..], File::from(outer)).unwrap_err().kind(), io::ErrorKind::InvalidData);
    }
}
