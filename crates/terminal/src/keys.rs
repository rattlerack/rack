//! The keys typed while a block is open.

use std::io;
use std::time::Duration;

/// A key. Ctrl-C and Ctrl-Z are signals, and never come here.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Key {
    Up,
    Down,
    Enter,
    Esc,
    Backspace,
    Char(char),
    /// One that means nothing to rack.
    Other,
}

/// Reads keys from stdin.
#[derive(Default)]
pub struct Keys {
    /// What was read and is not a key yet, or not looked at.
    read: Vec<u8>,
}

/// How long the rest of a key's bytes may take: past it, an escape is the key Esc.
const REST: Duration = Duration::from_millis(40);

/// The first key of these bytes, and how many it takes; `None` while they may be the start of a
/// longer one. `last` says that nothing more comes.
fn first(b: &[u8], last: bool) -> Option<(Key, usize)> {
    let whole = |key, n| Some((key, n));
    match *b.first()? {
        b'\r' | b'\n' => whole(Key::Enter, 1),
        0x7f | 0x08 => whole(Key::Backspace, 1),
        0x1b => match b.get(1) {
            None if last => whole(Key::Esc, 1),
            None => None,
            // ESC [ PARAMETERS LETTER, or ESC O LETTER.
            Some(b'[' | b'O') => match b[2..].iter().position(|c| (0x40..0x7f).contains(c)) {
                Some(0) if b[2] == b'A' => whole(Key::Up, 3),
                Some(0) if b[2] == b'B' => whole(Key::Down, 3),
                Some(n) => whole(Key::Other, n + 3),
                None if last => whole(Key::Other, b.len()),
                None => None,
            },
            Some(_) => whole(Key::Esc, 1),
        },
        0x00..0x20 => whole(Key::Other, 1),
        lead => {
            let n = match lead {
                0x00..0x80 => 1,
                0xc0..0xe0 => 2,
                0xe0..0xf0 => 3,
                0xf0..=0xff => 4,
                _ => return whole(Key::Other, 1),
            };
            match b.get(..n) {
                Some(c) => match std::str::from_utf8(c).ok().and_then(|s| s.chars().next()) {
                    Some(c) => whole(Key::Char(c), n),
                    None => whole(Key::Other, 1),
                },
                None if last => whole(Key::Other, b.len()),
                None => None,
            }
        }
    }
}

/// Whether stdin has something to read within `wait`.
fn ready(wait: Duration) -> bool {
    let mut p = libc::pollfd { fd: libc::STDIN_FILENO, events: libc::POLLIN, revents: 0 };
    // SAFETY: p is one pollfd for the call.
    unsafe { libc::poll(&mut p, 1, wait.as_millis() as libc::c_int) == 1 && p.revents & libc::POLLIN != 0 }
}

impl Keys {
    /// The next key typed within `wait`.
    pub fn next(&mut self, wait: Duration) -> io::Result<Option<Key>> {
        if self.read.is_empty() {
            if !ready(wait) {
                return Ok(None);
            }
            self.more()?;
        }
        loop {
            if let Some((key, n)) = first(&self.read, false) {
                self.read.drain(..n);
                return Ok(Some(key));
            }
            if self.read.is_empty() {
                return Ok(None);
            }
            if !ready(REST) || self.more()? == 0 {
                let (key, n) = first(&self.read, true).expect("the last bytes are a key");
                self.read.drain(..n);
                return Ok(Some(key));
            }
        }
    }

    fn more(&mut self) -> io::Result<usize> {
        let mut buf = [0u8; 256];
        // SAFETY: buf has room for the bytes asked for.
        let n = unsafe { libc::read(libc::STDIN_FILENO, buf.as_mut_ptr().cast(), buf.len()) };
        match n {
            0 => Err(io::Error::new(io::ErrorKind::UnexpectedEof, "the terminal is gone")),
            n if n > 0 => {
                self.read.extend_from_slice(&buf[..n as usize]);
                Ok(n as usize)
            }
            _ => match io::Error::last_os_error() {
                e if e.kind() == io::ErrorKind::Interrupted => Ok(0),
                e => Err(e),
            },
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keys_are_read_from_their_bytes() {
        for (bytes, key, n) in [
            (&b"\x1b[A"[..], Key::Up, 3),
            (b"\x1bOB", Key::Down, 3),
            (b"\x1b[6~x", Key::Other, 4),
            (b"\x1b[1;5A", Key::Other, 6),
            (b"\r", Key::Enter, 1),
            (b"\x7f", Key::Backspace, 1),
            (b"ab", Key::Char('a'), 1),
            ("é".as_bytes(), Key::Char('é'), 2),
            (b"\xff\xff\xff\xff", Key::Other, 1),
            (b"\x01", Key::Other, 1),
        ] {
            assert_eq!(first(bytes, false), Some((key, n)), "{bytes:?}");
        }
    }

    #[test]
    fn a_key_whose_bytes_are_not_all_there_is_waited_for() {
        for part in [&b"\x1b"[..], b"\x1b[", b"\x1b[1;", &"é".as_bytes()[..1]] {
            assert_eq!(first(part, false), None, "{part:?}");
            assert_eq!(first(part, true).map(|(_, n)| n), Some(part.len()), "{part:?} at last");
        }
        assert_eq!(first(b"\x1b", true), Some((Key::Esc, 1)));
    }
}
