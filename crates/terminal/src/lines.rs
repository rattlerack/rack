//! A command's progress as lines: what a pipe, a log and any terminal can take.

use std::io::Write;
use std::sync::{Arc, Mutex};
use std::time::Instant;

use rack_progress::{Count, Event, Listener, Unit};

use crate::decide::{LINE_EVERY, worth_telling};
use crate::style::{Paint, Style};

/// Where lines are written.
pub type Out = Arc<Mutex<dyn Write + Send>>;

/// Milliseconds since some moment; tests give one of their own.
pub type Clock = Box<dyn Fn() -> u64 + Send + Sync>;

/// Writes a line when a step begins, ends or fails, one about how far it is every so often, and
/// each note and warning.
pub struct Lines {
    out: Out,
    style: Style,
    verbose: bool,
    /// The command's steps, in order; empty for one with no steps worth numbering.
    steps: &'static [&'static str],
    clock: Clock,
    /// When the open step last had a line, and what it then worked on.
    last: Mutex<(u64, String)>,
}

impl Lines {
    pub fn new(out: Out, style: Style, verbose: bool, steps: &'static [&'static str]) -> Lines {
        let began = Instant::now();
        Lines::timed(out, style, verbose, steps, Box::new(move || began.elapsed().as_millis() as u64))
    }

    /// [`Lines::new`], with the time told by `clock`.
    pub fn timed(out: Out, style: Style, verbose: bool, steps: &'static [&'static str], clock: Clock) -> Lines {
        Lines { out, style, verbose, steps, clock, last: Mutex::default() }
    }

    fn write(&self, line: &str) {
        if let Ok(mut w) = self.out.lock() {
            // A stderr that is gone takes nothing more, and the command's work goes on.
            let _ = w.write_all(format!("{line}\n").as_bytes());
        }
    }

    /// `[2/3] build`
    fn head(&self, step: &str) -> String {
        match self.steps.iter().position(|s| *s == step) {
            Some(i) => format!("[{}/{}] {}", i + 1, self.steps.len(), self.style.paint(Paint::Name, step)),
            None => self.style.paint(Paint::Name, step),
        }
    }

    fn mark(&self, what: &str) {
        *self.last.lock().expect("the last line's lock is never poisoned") = ((self.clock)(), what.to_string());
    }
}

impl Listener for Lines {
    fn hear(&self, event: Event) {
        match event {
            Event::Began { step } => {
                self.mark("");
                self.write(&format!("{}  started", self.head(step)));
            }
            Event::Working { step, count, what } => {
                let worth = {
                    let last = self.last.lock().expect("the last line's lock is never poisoned");
                    worth_telling(LINE_EVERY, self.verbose, last.1 != what, last.0, (self.clock)())
                };
                if worth {
                    self.mark(&what);
                    let far = [count.map(count_text), Some(what)].into_iter().flatten().filter(|t| !t.is_empty()).collect::<Vec<_>>();
                    self.write(&format!("{}  {}", self.head(step), far.join(", ")));
                }
            }
            Event::Done { step, result } => {
                let result = if result.is_empty() { String::new() } else { format!(": {result}") };
                self.write(&format!("{}  {}{result}", self.head(step), self.style.paint(Paint::Good, "done")));
            }
            Event::Failed { step } => self.write(&format!("{}  {}", self.head(step), self.style.paint(Paint::Bad, "failed"))),
            Event::Waiting { what } => self.write(&format!("waiting for {what}")),
            Event::About(_) | Event::Resumed | Event::Output(_) | Event::HandedOver => {}
            Event::Note(text) => self.write(&text),
            Event::Warning(text) => self.write(&format!("{} {text}", self.style.paint(Paint::Doubtful, "warning:"))),
        }
    }
}

/// Tells only warnings and waits: the command's progress was not asked for.
pub struct Warnings(pub Lines);

impl Listener for Warnings {
    fn hear(&self, event: Event) {
        if matches!(event, Event::Warning(_) | Event::Waiting { .. }) {
            self.0.hear(event);
        }
    }
}

/// `128 of 209`, `512 of 903 MB`, `1.2 of 3.8 GB`.
pub fn count_text(c: Count) -> String {
    match c.unit {
        Unit::Actions => format!("{} of {}", c.done, c.total),
        Unit::Files => format!("{} of {} files", c.done, c.total),
        Unit::Bytes => {
            let (unit, name) = [(1e9, "GB"), (1e6, "MB"), (1e3, "kB")].into_iter().find(|(u, _)| c.total as f64 >= *u).unwrap_or((1.0, "bytes"));
            // A tenth says something only of a small number.
            let tenths = usize::from(unit > 1.0 && (c.total as f64) < 10.0 * unit);
            let shown = |n: u64| format!("{:.tenths$}", n as f64 / unit);
            format!("{} of {} {name}", shown(c.done), shown(c.total))
        }
    }
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicU64, Ordering};

    use rack_progress::Progress;

    use super::*;

    const STEPS: &[&str] = &["inputs", "build"];

    /// What `f` has written, its clock set by the function it is given.
    fn written(verbose: bool, f: impl FnOnce(&Progress, &dyn Fn(u64))) -> String {
        let (out, now) = (Arc::new(Mutex::new(Vec::<u8>::new())), Arc::new(AtomicU64::new(0)));
        let clock = now.clone();
        let lines = Lines::timed(out.clone(), Style::default(), verbose, STEPS, Box::new(move || clock.load(Ordering::SeqCst)));
        f(&Progress::to(lines), &|t| now.store(t, Ordering::SeqCst));
        String::from_utf8(std::mem::take(&mut *out.lock().unwrap())).unwrap()
    }

    #[test]
    fn a_step_has_a_line_when_it_starts_and_ends_and_every_ten_seconds() {
        let text = written(false, |p, at| {
            let build = p.begin("build");
            p.count(1, 209, Unit::Actions, "one");
            at(9_999);
            p.count(84, 209, Unit::Actions, "two");
            at(10_000);
            p.count(128, 209, Unit::Actions, "three");
            at(19_999);
            p.count(130, 209, Unit::Actions, "four");
            build.done("");
        });
        assert_eq!(text, "[2/2] build  started\n[2/2] build  128 of 209, three\n[2/2] build  done\n");
    }

    #[test]
    fn verbose_tells_each_new_thing_once() {
        let text = written(true, |p, _| {
            let build = p.begin("build");
            p.count(1, 9, Unit::Actions, "one");
            p.count(2, 9, Unit::Actions, "one");
            p.count(3, 9, Unit::Actions, "two");
            build.done("");
        });
        assert_eq!(text, "[2/2] build  started\n[2/2] build  1 of 9, one\n[2/2] build  3 of 9, two\n[2/2] build  done\n");
    }

    #[test]
    fn a_failed_step_and_a_warning_are_told() {
        let text = written(false, |p, _| {
            let _inputs = p.begin("inputs");
            p.warning("toolchain 0.1.0 is yanked");
        });
        assert_eq!(text, "[1/2] inputs  started\nwarning: toolchain 0.1.0 is yanked\n[1/2] inputs  failed\n");
    }

    #[test]
    fn a_wait_is_told_at_once() {
        let text = written(false, |p, _| drop(p.waiting("another rack, which holds /p/.rack/lock")));
        assert_eq!(text, "waiting for another rack, which holds /p/.rack/lock\n");
    }

    #[test]
    fn bytes_are_told_in_the_unit_of_the_total() {
        let bytes = |done, total| count_text(Count { done, total, unit: Unit::Bytes });
        assert_eq!(bytes(512_000_000, 903_200_000), "512 of 903 MB");
        assert_eq!(bytes(1_000, 3_800_000_000), "0.0 of 3.8 GB");
        assert_eq!(bytes(4, 999), "4 of 999 bytes");
    }
}
