//! What a rack command reports while it works: the steps it takes, how far each is, and what its
//! user should know meanwhile. The crates that do the work report here, and the command decides
//! how it is shown (specification section 8.1).

use std::fmt;
use std::io::{self, Read};
use std::sync::{Arc, Mutex, MutexGuard};

/// What a count counts.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Unit {
    Bytes,
    Files,
    /// The actions of a Bazel build.
    Actions,
}

/// How far a step is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Count {
    pub done: u64,
    /// All there is, as far as is known: Bazel's total grows while it finds work.
    pub total: u64,
    pub unit: Unit,
}

/// One thing a command reports.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Event {
    /// A step began.
    Began { step: &'static str },
    /// A step is so far, or works on `what`.
    Working { step: &'static str, count: Option<Count>, what: String },
    /// A step is done, with what came of it.
    Done { step: &'static str, result: String },
    /// A step ended with the failure the command reports.
    Failed { step: &'static str },
    /// What the command is about, once it is known: the members it builds and their toolchain.
    About(Vec<String>),
    /// The command waits for something outside it, such as another rack.
    Waiting { what: String },
    /// It waits no longer.
    Resumed,
    /// A line that Bazel or the compiler wrote, which is no measure of progress.
    Output(String),
    /// A program takes the terminal over: nothing more is shown until the command ends.
    HandedOver,
    /// Something the user should know that is nobody's fault.
    Note(String),
    /// Something the user should look into.
    Warning(String),
}

/// Receives what a command reports.
pub trait Listener: Send + Sync {
    fn hear(&self, event: Event);
}

/// Where a command's crates report to. A copy reports to the same place.
#[derive(Clone, Default)]
pub struct Progress(Option<Arc<Shared>>);

struct Shared {
    listener: Box<dyn Listener>,
    /// The step the command is in.
    open: Mutex<Option<&'static str>>,
}

impl fmt::Debug for Progress {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(if self.0.is_some() { "Progress(heard)" } else { "Progress(unheard)" })
    }
}

impl Shared {
    fn open(&self) -> MutexGuard<'_, Option<&'static str>> {
        self.open.lock().expect("the open step's lock is never poisoned")
    }
}

impl Progress {
    /// Reports to `listener`.
    pub fn to(listener: impl Listener + 'static) -> Progress {
        Progress(Some(Arc::new(Shared { listener: Box::new(listener), open: Mutex::new(None) })))
    }

    fn tell(&self, event: Event) {
        if let Some(s) = &self.0 {
            s.listener.hear(event);
        }
    }

    /// Begins a step, which ends when what this returns does. A step begun inside another is part
    /// of it: only what it works on is reported, as the outer one's.
    pub fn begin(&self, step: &'static str) -> Step {
        let outer = match &self.0 {
            None => false,
            Some(s) => {
                let mut open = s.open();
                let outer = open.is_none();
                if outer {
                    *open = Some(step);
                }
                outer
            }
        };
        if outer {
            self.tell(Event::Began { step });
        }
        Step { progress: self.clone(), step, outer, ended: false }
    }

    /// The open step works on `what`. Outside a step there is nothing to report it of.
    pub fn working_on(&self, what: impl Into<String>) {
        self.working(None, what.into());
    }

    /// The open step is so far, working on `what`.
    pub fn count(&self, done: u64, total: u64, unit: Unit, what: impl Into<String>) {
        self.working(Some(Count { done, total, unit }), what.into());
    }

    fn working(&self, count: Option<Count>, what: String) {
        let Some(s) = &self.0 else { return };
        let Some(step) = *s.open() else { return };
        self.tell(Event::Working { step, count, what });
    }

    /// Says what the command is about, once that is known.
    pub fn about(&self, what: Vec<String>) {
        self.tell(Event::About(what));
    }

    /// Says that the command waits for `what`, until what this returns is dropped.
    pub fn waiting(&self, what: impl Into<String>) -> Waiting {
        self.tell(Event::Waiting { what: what.into() });
        Waiting(self.clone())
    }

    /// Passes on a line that Bazel or the compiler wrote.
    pub fn output(&self, line: impl Into<String>) {
        self.tell(Event::Output(line.into()));
    }

    /// Gives the terminal to a program that the command runs.
    pub fn hand_over(&self) {
        self.tell(Event::HandedOver);
    }

    pub fn note(&self, text: impl Into<String>) {
        self.tell(Event::Note(text.into()));
    }

    pub fn warning(&self, text: impl Into<String>) {
        self.tell(Event::Warning(text.into()));
    }

    /// Reads `from`, of `total` bytes, reporting how many were read.
    pub fn reading<R: Read>(&self, from: R, total: u64, what: impl Into<String>) -> Reading<R> {
        Reading { from, progress: self.clone(), done: 0, total, what: what.into() }
    }
}

/// A step under way. Dropped before [`Step::done`], it failed.
#[must_use = "a step ends when this is dropped"]
pub struct Step {
    progress: Progress,
    step: &'static str,
    /// Whether it is the command's step, and not a part of one.
    outer: bool,
    ended: bool,
}

impl Step {
    /// Ends the step, with what came of it.
    pub fn done(mut self, result: impl Into<String>) {
        self.end(Event::Done { step: self.step, result: result.into() });
    }

    fn end(&mut self, event: Event) {
        if self.outer && !self.ended {
            if let Some(s) = &self.progress.0 {
                *s.open() = None;
            }
            self.progress.tell(event);
        }
        self.ended = true;
    }
}

impl Drop for Step {
    fn drop(&mut self) {
        self.end(Event::Failed { step: self.step });
    }
}

/// A wait under way ([`Progress::waiting`]).
#[must_use = "a wait ends when this is dropped"]
pub struct Waiting(Progress);

impl Drop for Waiting {
    fn drop(&mut self) {
        self.0.tell(Event::Resumed);
    }
}

/// A reader that reports how much was read ([`Progress::reading`]).
pub struct Reading<R> {
    from: R,
    progress: Progress,
    done: u64,
    total: u64,
    what: String,
}

impl<R: Read> Read for Reading<R> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        let n = self.from.read(buf)?;
        if n > 0 {
            self.done += n as u64;
            self.progress.count(self.done, self.total, Unit::Bytes, self.what.clone());
        }
        Ok(n)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[derive(Clone, Default)]
    struct Heard(Arc<Mutex<Vec<Event>>>);

    impl Listener for Heard {
        fn hear(&self, event: Event) {
            self.0.lock().unwrap().push(event);
        }
    }

    fn heard(f: impl FnOnce(&Progress)) -> Vec<Event> {
        let h = Heard::default();
        f(&Progress::to(h.clone()));
        std::mem::take(&mut *h.0.lock().unwrap())
    }

    #[test]
    fn a_step_inside_another_is_part_of_it() {
        let events = heard(|p| {
            let outer = p.begin("inputs");
            let inner = p.begin("catalog");
            p.working_on("the catalog");
            inner.done("number 4");
            outer.done("checked");
        });
        assert_eq!(
            events,
            [
                Event::Began { step: "inputs" },
                Event::Working { step: "inputs", count: None, what: "the catalog".into() },
                Event::Done { step: "inputs", result: "checked".into() },
            ]
        );
    }

    #[test]
    fn a_step_that_is_not_done_failed() {
        let events = heard(|p| drop(p.begin("download")));
        assert_eq!(events, [Event::Began { step: "download" }, Event::Failed { step: "download" }]);
    }

    #[test]
    fn a_step_can_follow_one_that_failed() {
        let events = heard(|p| {
            drop(p.begin("download"));
            p.begin("install").done("");
        });
        assert_eq!(events[2..], [Event::Began { step: "install" }, Event::Done { step: "install", result: String::new() }]);
    }

    #[test]
    fn reading_counts_the_bytes_read() {
        let events = heard(|p| {
            let _step = p.begin("download");
            let mut r = p.reading(&b"abcdef"[..], 6, "toolchain 0.1.0");
            let mut buf = [0; 4];
            assert_eq!(r.read(&mut buf).unwrap(), 4);
            assert_eq!(r.read(&mut buf).unwrap(), 2);
            assert_eq!(r.read(&mut buf).unwrap(), 0);
        });
        let count = |done| Event::Working { step: "download", count: Some(Count { done, total: 6, unit: Unit::Bytes }), what: "toolchain 0.1.0".into() };
        assert_eq!(events[1..3], [count(4), count(6)]);
        assert_eq!(events[3], Event::Failed { step: "download" }, "the end of the bytes reports nothing more");
    }

    #[test]
    fn nothing_is_reported_of_no_step() {
        assert_eq!(heard(|p| p.working_on("nothing")), []);
    }
}
