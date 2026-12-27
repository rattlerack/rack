//! The terminal handed on whole to a program that talks to the user itself, such as a debugger: every key comes as it is typed, Ctrl-C and
//! Ctrl-Z among them, and nothing is echoed or edited. It is given back as a block's is, however the command ends.

use std::io;
use std::os::fd::RawFd;
use std::time::Duration;

use crate::block;

/// Hands the terminal on, which stdin reads. Give it back with [`give_back`](crate::give_back).
pub fn hand_on() -> io::Result<()> {
    let before = block::keep()?;
    let mut t = before;
    // SAFETY: t is a whole termios.
    unsafe { libc::cfmakeraw(&mut t) };
    block::set(&t)
}

/// The rows and columns of the terminal that stdin reads; 24 by 80 when it does not say.
pub fn rows_and_columns() -> (u16, u16) {
    // SAFETY: a zeroed winsize is valid, and the call fills it.
    let s = unsafe {
        let mut s: libc::winsize = std::mem::zeroed();
        libc::ioctl(libc::STDIN_FILENO, libc::TIOCGWINSZ, &mut s);
        s
    };
    if s.ws_row == 0 || s.ws_col == 0 { (24, 80) } else { (s.ws_row, s.ws_col) }
}

/// What is typed within `wait`, or nothing. A terminal that was closed is an error.
pub fn typed(wait: Duration) -> io::Result<Vec<u8>> {
    read_within(libc::STDIN_FILENO, wait)
}

fn read_within(fd: RawFd, wait: Duration) -> io::Result<Vec<u8>> {
    let mut p = libc::pollfd { fd, events: libc::POLLIN, revents: 0 };
    // SAFETY: p is one pollfd for the call.
    match unsafe { libc::poll(&mut p, 1, wait.as_millis() as libc::c_int) } {
        0 => return Ok(vec![]),
        n if n < 0 => return ignoring_a_signal(),
        _ => {}
    }
    let mut buf = [0u8; 4096];
    // SAFETY: buf has room for the bytes asked for.
    match unsafe { libc::read(fd, buf.as_mut_ptr().cast(), buf.len()) } {
        0 => Err(io::Error::new(io::ErrorKind::UnexpectedEof, "the terminal is gone")),
        n if n > 0 => Ok(buf[..n as usize].to_vec()),
        _ => ignoring_a_signal(),
    }
}

/// What a call that failed comes to: nothing, when a signal came between.
fn ignoring_a_signal() -> io::Result<Vec<u8>> {
    match io::Error::last_os_error() {
        e if e.kind() == io::ErrorKind::Interrupted => Ok(vec![]),
        e => Err(e),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;
    use std::os::fd::AsRawFd;

    #[test]
    fn what_is_typed_comes_and_an_end_is_an_error() {
        let (r, mut w) = io::pipe().unwrap();
        let soon = Duration::from_millis(5);
        assert_eq!(read_within(r.as_raw_fd(), soon).unwrap(), b"");
        w.write_all(b"\x03n").unwrap();
        assert_eq!(read_within(r.as_raw_fd(), soon).unwrap(), b"\x03n");
        drop(w);
        assert_eq!(read_within(r.as_raw_fd(), soon).unwrap_err().kind(), io::ErrorKind::UnexpectedEof);
    }
}
