//! A block of rows drawn under the command, in the normal scrollback.
//!
//! The terminal is never asked anything: the block is drawn again by moving up the rows it has.
//! A row is never wider than the terminal, so each takes one line. Ctrl-C and Ctrl-Z stay signals
//! of the terminal's; only echo and line editing are off while a block is open. However the
//! command ends, by an error, a panic or a second Ctrl-C, the terminal is given back as it was.

use std::io;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, Once};
use std::time::Duration;

use crate::lines::Out;
use crate::style::{Row, Style};

/// The terminal's settings before a block changed them, while one is open.
static SAVED: Mutex<Option<libc::termios>> = Mutex::new(None);
/// Whether the terminal was given back with a block open: nothing is drawn any more.
static GIVEN_BACK: AtomicBool = AtomicBool::new(false);
/// The open block.
static OPEN: Mutex<Option<Arc<Mutex<Drawn>>>> = Mutex::new(None);

struct Drawn {
    out: Out,
    style: Style,
    /// The rows last drawn, and how many of them are on the screen now.
    rows: Vec<Row>,
    shown: usize,
}

/// The terminal's columns and rows.
pub fn size() -> (usize, usize) {
    // SAFETY: a zeroed winsize is valid, and the call fills it.
    let s = unsafe {
        let mut s: libc::winsize = std::mem::zeroed();
        libc::ioctl(libc::STDERR_FILENO, libc::TIOCGWINSZ, &mut s);
        s
    };
    match (s.ws_col, s.ws_row) {
        (0, _) | (_, 0) => (80, 24),
        (c, r) => (c.into(), r.into()),
    }
}

/// Whether this process's job has the terminal, so that it may change its settings.
pub fn in_background() -> bool {
    // SAFETY: both calls only read the process's and the terminal's state.
    unsafe { libc::isatty(libc::STDERR_FILENO) == 1 && libc::tcgetpgrp(libc::STDERR_FILENO) != libc::getpgrp() }
}

fn lock<T: ?Sized>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    // What a panicking thread left of a drawing is drawn over whole.
    m.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// Turns echo and line editing off.
fn quieten(from: &libc::termios) -> io::Result<()> {
    let mut t = *from;
    t.c_lflag &= !(libc::ICANON | libc::ECHO);
    t.c_cc[libc::VMIN] = 1;
    t.c_cc[libc::VTIME] = 0;
    set(&t)
}

/// Notes the terminal's settings, for [`give_back`] to put back, and returns them.
pub(crate) fn keep() -> io::Result<libc::termios> {
    give_back_on_panic();
    // SAFETY: a zeroed termios is valid for the call to fill.
    let before = unsafe {
        let mut t: libc::termios = std::mem::zeroed();
        if libc::tcgetattr(libc::STDIN_FILENO, &mut t) != 0 {
            return Err(io::Error::last_os_error());
        }
        t
    };
    *lock(&SAVED) = Some(before);
    GIVEN_BACK.store(false, Ordering::SeqCst);
    Ok(before)
}

pub(crate) fn set(t: &libc::termios) -> io::Result<()> {
    // SAFETY: t is a whole termios, and the call only reads it.
    if unsafe { libc::tcsetattr(libc::STDIN_FILENO, libc::TCSADRAIN, t) } == 0 { Ok(()) } else { Err(io::Error::last_os_error()) }
}

impl Drawn {
    fn write(&self, text: &str) -> io::Result<()> {
        let mut out = lock(&self.out);
        out.write_all(text.as_bytes())?;
        out.flush()
    }

    /// What puts the cursor on the block's first column and row.
    fn to_top(&self) -> String {
        match self.shown {
            0 | 1 => "\r".into(),
            n => format!("\r\x1b[{}A", n - 1),
        }
    }

    /// Clears the block: what is written next starts on the row it began on.
    fn clear(&mut self) -> io::Result<()> {
        if self.shown > 0 {
            self.write(&format!("{}\x1b[J", self.to_top()))?;
            self.shown = 0;
        }
        Ok(())
    }

    fn draw(&mut self) -> io::Result<()> {
        if GIVEN_BACK.load(Ordering::SeqCst) {
            return Ok(());
        }
        let (columns, lines) = size();
        // One row stays free, so that the block never scrolls itself away.
        let first = self.rows.len().saturating_sub(lines.saturating_sub(1).max(1));
        let mut text = self.to_top();
        for (i, row) in self.rows[first..].iter().enumerate() {
            if i > 0 {
                text.push_str("\r\n");
            }
            // The last column is left free: a terminal may wrap once it is filled.
            text.push_str(&row.render(self.style, columns.saturating_sub(1)));
            text.push_str("\x1b[K");
        }
        text.push_str("\x1b[J");
        self.write(&text)?;
        self.shown = self.rows.len() - first;
        Ok(())
    }
}

/// An open block. Dropped, it is cleared and the terminal given back.
pub struct Block(Arc<Mutex<Drawn>>);

impl Block {
    /// Opens a block on `out`, which is the terminal that stdin reads. One may be open at a time.
    pub fn open(out: Out, style: Style) -> io::Result<Block> {
        let before = keep()?;
        let drawn = Arc::new(Mutex::new(Drawn { out, style, rows: vec![], shown: 0 }));
        *lock(&OPEN) = Some(drawn.clone());
        let block = Block(drawn);
        quieten(&before)?;
        lock(&block.0).write("\x1b[?25l")?;
        Ok(block)
    }

    /// Draws these rows in place of those there.
    pub fn draw(&self, rows: Vec<Row>) -> io::Result<()> {
        let mut d = lock(&self.0);
        d.rows = rows;
        d.draw()
    }

    /// Writes `line` above the block, as an ordinary line that the terminal wraps.
    pub fn above(&self, line: &str) -> io::Result<()> {
        let mut d = lock(&self.0);
        d.clear()?;
        d.write(&format!("{line}\r\n"))?;
        d.draw()
    }
}

impl Drop for Block {
    fn drop(&mut self) {
        let _ = lock(&self.0).clear();
        *lock(&OPEN) = None;
        give_back();
    }
}

/// Gives the terminal back as it was before a block was opened or it was handed on, if either is so: for a command that
/// ends without closing it.
pub fn give_back() {
    // A thread that panics or ends the command may hold any of the locks already.
    let Ok(Some(before)) = SAVED.try_lock().map(|mut s| s.take()) else { return };
    GIVEN_BACK.store(true, Ordering::SeqCst);
    let open = OPEN.try_lock().ok().and_then(|o| o.clone());
    if let Some(open) = open {
        // Another thread that is drawing is done in a moment; this one, if it is what draws, never.
        for _ in 0..50 {
            if let Ok(mut d) = open.try_lock() {
                let _ = d.clear();
                break;
            }
            std::thread::sleep(Duration::from_millis(2));
        }
    }
    let show = b"\x1b[?25h";
    // SAFETY: the bytes outlive the call.
    unsafe { libc::write(libc::STDERR_FILENO, show.as_ptr().cast(), show.len()) };
    let _ = set(&before);
}

/// Gives the terminal back, runs `stop`, which returns when the command goes on, and draws the
/// block again.
pub fn suspend(stop: impl FnOnce()) {
    let open = lock(&OPEN).clone();
    let before = *lock(&SAVED);
    let (Some(open), Some(before)) = (open, before) else { return stop() };
    // Held, so that nothing is drawn meanwhile.
    let mut d = lock(&open);
    let _ = d.clear();
    let _ = d.write("\x1b[?25h");
    let _ = set(&before);
    stop();
    let _ = quieten(&before);
    let _ = d.write("\x1b[?25l");
    let _ = d.draw();
}

/// A panic gives the terminal back before it is reported, so that the report can be read.
fn give_back_on_panic() {
    static ONCE: Once = Once::new();
    ONCE.call_once(|| {
        let report = std::panic::take_hook();
        std::panic::set_hook(Box::new(move |info| {
            give_back();
            report(info);
        }));
    });
}
