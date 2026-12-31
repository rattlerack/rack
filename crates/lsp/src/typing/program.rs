//! The runs of rattle-names, as `rack lsp` has them: one for a crate that is asked about, started at the first question and given each
//! file again only when it changed. A run that is late, ends or answers what no answer can be costs the question it had, and [`decide`]
//! says when the next is started. Nothing here waits: what a run says comes through [`Hear`], from its threads.

use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::io::{self, BufRead, BufReader, Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, ExitStatus};
use std::sync::Arc;
use std::sync::mpsc::{Sender, channel};
use std::time::{Duration, Instant};

use super::answer::{self, Asked, Told};
use super::decide::{self, Asking, Event, Life, step};
use super::question::{MAX_CRATE, MAX_FILE, MAX_NAME, Question};

/// How long an answer may take, and the first of a run, which has its start and all of the crate before it. Measured over the protocol,
/// 95 of 100 come within 10 ms on a crate of 750 lines and 70 ms on one of 28,000, and the first within 0.7 s.
pub const ANSWER: Duration = Duration::from_secs(2);
pub const FIRST: Duration = Duration::from_secs(10);
/// How many run at once, each with 50 to 110 MB, and how long one is kept that nobody asks: to start one again takes less than a second.
pub const MOST: usize = 4;
pub const IDLE: Duration = Duration::from_secs(300);
/// The time in which too many ends turn a crate's program off.
const LATELY: Duration = Duration::from_secs(60);
/// How many texts that ended a run are remembered for a crate.
const REMEMBERED: usize = 256;
/// How long a run has to end by itself when it is told to. On a Mac it waits up to 5 s for its processes and then detaches its disk, which takes
/// half a second when nothing else is done: killed before that, it leaves the disk attached until another rack takes its place.
const GRACE: Duration = Duration::from_secs(if cfg!(target_os = "macos") { 10 } else { 2 });

/// The program in a toolchain.
pub const PROGRAM: &str = "bin/rattle-names";

/// The status with which a run ends that cannot begin until a check has prepared what the crate names.
pub const UNREADY: i32 = 75;
/// The one with which it ends where another rack holds the project for longer than [`super::confined::WAIT`].
pub const BUSY: i32 = 76;

/// A crate's files, by path from its folder, as a question finds them.
pub type Files = BTreeMap<String, Arc<str>>;

/// What a run says.
#[derive(Debug, PartialEq, Eq)]
pub enum Said {
    /// A line of its output, without the end, or as much of one as is too long.
    Line(Vec<u8>),
    /// It has ended, with the last that it wrote on its stderr.
    End(String),
}

/// Takes what the run of a number says, from another thread.
pub type Hear = Arc<dyn Fn(u64, Said) + Send + Sync>;
/// Starts a run for the crate of a folder, with all three of its streams piped.
pub type Start = Box<dyn Fn(&At) -> io::Result<Child>>;

/// A question by its number, with its answer or, where it is known that none comes, nothing.
pub type Settled = (u64, Option<Told>);

/// What is asked about a place.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum About {
    /// What is there.
    Place,
    /// What can stand there, as far as so many milliseconds tell. The program keeps to them by itself.
    List { within: u64 },
}

/// What became of a question that was put.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Put {
    /// Its number.
    Asked(u64),
    /// What holds the project has to end first.
    NotYet,
    No,
}

struct Waiting {
    number: u64,
    about: About,
    path: String,
    text: Arc<str>,
    version: i64,
    offset: usize,
}

struct Run {
    number: u64,
    /// What the interfaces it was given belong to.
    lock: String,
    child: Child,
    to: Sender<Vec<u8>>,
    sent: Files,
    waiting: VecDeque<Waiting>,
    /// Since when the first of them waits.
    since: Instant,
    has_answered: bool,
}

/// The program for one crate.
struct Program {
    life: Life,
    ends: VecDeque<Instant>,
    /// The texts at a question about which a run ended, the latest last.
    ended_on: VecDeque<String>,
    /// A run found nothing prepared, and no check has ended since.
    unready: bool,
    run: Option<Run>,
    last: Instant,
}

/// The crate that a program is asked about.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct At {
    /// Where it lies, as no other does.
    pub dir: PathBuf,
    /// The folder of its package, in which the program is started.
    pub folder: PathBuf,
    /// Its name, if it is a program: its package may have several.
    pub bin: Option<String>,
}

/// What the crate that is asked about is compiled with.
#[derive(Debug, Clone, Copy)]
pub struct With<'a> {
    /// What tells one rack.lock from another.
    pub lock: &'a str,
    /// The lock's toolchain, where it is known to have no such program.
    pub lacks: Option<&'a str>,
}

/// Those of every crate that is asked about, by where it lies.
pub struct Programs {
    start: Start,
    hear: Hear,
    all: BTreeMap<PathBuf, Program>,
    runs: u64,
    questions: u64,
    /// The toolchains without the program that the log was told of.
    lacking: BTreeSet<String>,
    /// What the log gets.
    said: Vec<String>,
}

impl Programs {
    pub fn new(start: Start, hear: Hear) -> Programs {
        Programs { start, hear, all: BTreeMap::new(), runs: 0, questions: 0, lacking: BTreeSet::new(), said: vec![] }
    }

    /// Asks about a byte of a file, if it is to be asked, and `checking` says whether a check of the project runs. A run that
    /// was given the interfaces of another lock is ended first. What that leaves unanswered is added to `settled`.
    #[allow(clippy::too_many_arguments)]
    pub fn ask(&mut self, now: Instant, at: &At, with: With, files: &Files, path: &str, version: i64, offset: usize, about: About, checking: bool, settled: &mut Vec<Settled>) -> Put {
        self.asked(now, at, with, files, path, version, offset, about, checking, settled).unwrap_or(Put::No)
    }

    #[allow(clippy::too_many_arguments)]
    fn asked(&mut self, now: Instant, at: &At, With { lock, lacks }: With, files: &Files, path: &str, version: i64, offset: usize, about: About, checking: bool, settled: &mut Vec<Settled>) -> Option<Put> {
        let (text, dir) = (files.get(path)?.clone(), at.dir.as_path());
        // The program would end at more than it takes.
        if text.len() > MAX_FILE || files.keys().any(|f| f.len() > MAX_NAME) || files.values().map(|t| t.len()).sum::<usize>() > MAX_CRATE {
            return None;
        }
        if let Some(id) = lacks
            && self.lacking.insert(id.into())
        {
            self.said.push(format!("toolchain {id} has no {PROGRAM}, which tells the types: the source alone says what is shown of a name"));
        }
        let p = self.all.entry(dir.into()).or_insert_with(|| Program { life: Life::On, ends: VecDeque::new(), ended_on: VecDeque::new(), unready: false, run: None, last: now });
        let ended_on_this = !p.ended_on.is_empty() && p.ended_on.contains(&digest(path, &text));
        let runs = p.run.as_ref().is_some_and(|r| r.lock == lock);
        match decide::put(Asking { has: lacks.is_none(), life: p.life, runs, checking, prepared: !p.unready, ended_on_this }) {
            decide::Put::Asked => {}
            decide::Put::NotYet => return Some(Put::NotYet),
            decide::Put::No => return None,
        }
        p.last = now;
        if p.run.as_ref().is_some_and(|r| r.lock != lock) {
            settled.extend(p.stop());
        }
        if p.run.is_none() {
            self.make_room(settled);
            self.runs += 1;
            let run = match (self.start)(at).and_then(|child| Run::new(self.runs, lock, child, now, self.hear.clone())) {
                Ok(run) => run,
                Err(e) => {
                    self.said.push(format!("cannot start rattle-names for {}: {e}", dir.display()));
                    let told = self.all.get_mut(dir)?.ended(now);
                    self.tell(dir, told);
                    return None;
                }
            };
            self.all.get_mut(dir)?.run = Some(run);
        }
        self.questions += 1;
        let number = self.questions;
        let run = self.all.get_mut(dir)?.run.as_mut()?;
        run.give(files);
        run.send(match about {
            About::Place => Question::At { path, number, version, offset },
            About::List { within } => Question::List { path, number, version, offset, within },
        });
        if run.waiting.is_empty() {
            run.since = now;
        }
        run.waiting.push_back(Waiting { number, about, path: path.into(), text, version, offset });
        Some(Put::Asked(number))
    }

    /// Takes what a run said, and gives the questions that this settles.
    pub fn heard(&mut self, now: Instant, number: u64, said: Said) -> Vec<Settled> {
        let Some((dir, p)) = self.all.iter_mut().find(|(_, p)| p.run.as_ref().is_some_and(|r| r.number == number)) else { return vec![] };
        let (dir, run) = (dir.clone(), p.run.as_mut().expect("it is this one's"));
        let why = match said {
            Said::Line(line) => {
                let Some(w) = run.waiting.front() else { return self.fail(now, &dir, "it answers what nobody asked") };
                let asked = Asked { number: w.number, version: w.version, text: &w.text, offset: w.offset };
                let read = match w.about {
                    About::Place => answer::read(&line, asked).map(Told::Place),
                    About::List { .. } => answer::read_list(&line, asked).map(Told::List),
                };
                match read {
                    Ok(a) => {
                        let number = w.number;
                        run.waiting.pop_front();
                        (run.since, run.has_answered) = (now, true);
                        return vec![(number, Some(a))];
                    }
                    Err(why) => format!("it gave {why}"),
                }
            }
            Said::End(stderr) => {
                let status = run.child.wait();
                if !run.has_answered && status.as_ref().is_ok_and(|s| s.code() == Some(UNREADY)) {
                    p.unready = true;
                    self.said.push(format!("no types are shown for {} until a check has ended: {}", dir.display(), tame(&stderr)));
                    return p.stop();
                }
                // The text is not at fault, and is asked about again.
                if !run.has_answered && status.as_ref().is_ok_and(|s| s.code() == Some(BUSY)) {
                    return p.stop().into_iter().map(|(number, _)| (number, Some(Told::NotYet))).collect();
                }
                format!("it ended with {}{}", ended(status), if stderr.is_empty() { String::new() } else { format!(": {}", tame(&stderr)) })
            }
        };
        self.fail(now, &dir, &why)
    }

    /// Ends the runs whose answer is late, and those that nobody has asked for a while.
    pub fn look(&mut self, now: Instant) -> Vec<Settled> {
        let late: Vec<PathBuf> = self.all.iter().filter(|(_, p)| p.run.as_ref().is_some_and(|r| r.due().is_some_and(|d| d <= now))).map(|(d, _)| d.clone()).collect();
        let mut settled: Vec<Settled> = late.iter().flat_map(|d| self.fail(now, d, "its answer is late")).collect();
        for p in self.all.values_mut() {
            if p.run.as_ref().is_some_and(|r| r.waiting.is_empty()) && now.duration_since(p.last) >= IDLE {
                settled.extend(p.stop());
            }
        }
        settled
    }

    /// When [`Programs::look`] has something to do next.
    pub fn next_look(&self) -> Option<Instant> {
        self.all.values().filter_map(|p| p.run.as_ref().map(|r| r.due().unwrap_or(p.last + IDLE))).min()
    }

    /// A file of the crate was saved.
    pub fn saved(&mut self, dir: &Path) {
        if let Some(p) = self.all.get_mut(dir) {
            p.life = step(p.life, Event::Saved).0;
        }
    }

    /// A check of the crate has ended, and may have prepared what a run needs.
    pub fn checked(&mut self, dir: &Path) {
        if let Some(p) = self.all.get_mut(dir) {
            p.unready = false;
        }
    }

    /// Ends every run, as the server ends.
    pub fn stop(&mut self) -> Vec<Settled> {
        self.all.values_mut().flat_map(Program::stop).collect()
    }

    /// How many run.
    pub fn running(&self) -> usize {
        self.all.values().filter(|p| p.run.is_some()).count()
    }

    /// What is to be logged since this was last asked.
    pub fn log(&mut self) -> Vec<String> {
        std::mem::take(&mut self.said)
    }

    /// Ends the run that was asked the longest ago, where one more would be too many.
    fn make_room(&mut self, settled: &mut Vec<Settled>) {
        while self.running() >= MOST {
            let oldest = self.all.values_mut().filter(|p| p.run.is_some()).min_by_key(|p| p.last).expect("one runs");
            settled.extend(oldest.stop());
        }
    }

    /// Ends a run that failed its first question, which is not asked again about the same text.
    fn fail(&mut self, now: Instant, dir: &Path, why: &str) -> Vec<Settled> {
        let Some(p) = self.all.get_mut(dir) else { return vec![] };
        if let Some(w) = p.run.as_ref().and_then(|r| r.waiting.front()) {
            p.ended_on.push_back(digest(&w.path, &w.text));
            let over = p.ended_on.len().saturating_sub(REMEMBERED);
            p.ended_on.drain(..over);
        }
        let settled = p.stop();
        self.said.push(format!("rattle-names for {}: {why}", dir.display()));
        let told = p.ended(now);
        self.tell(dir, told);
        settled
    }

    fn tell(&mut self, dir: &Path, told: bool) {
        if told {
            self.said.push(format!("rattle-names ended too often for {}, so types are not shown there until a file is saved; names still are", dir.display()));
        }
    }
}

impl Drop for Programs {
    fn drop(&mut self) {
        self.stop();
    }
}

impl Program {
    /// Counts an end, and says whether the log is told that it is left alone from now on.
    fn ended(&mut self, now: Instant) -> bool {
        self.ends.push_back(now);
        while self.ends.front().is_some_and(|t| now.duration_since(*t) > LATELY) {
            self.ends.pop_front();
        }
        let (life, tells) = step(self.life, Event::Ended { lately: self.ends.len() });
        self.life = life;
        tells
    }

    /// Ends its run, if it has one, and gives what that leaves without an answer.
    fn stop(&mut self) -> Vec<Settled> {
        let Some(run) = self.run.take() else { return vec![] };
        let settled = run.waiting.iter().map(|w| (w.number, None)).collect();
        end(run.child);
        settled
    }
}

impl Run {
    fn new(number: u64, lock: &str, mut child: Child, now: Instant, hear: Hear) -> io::Result<Run> {
        let (Some(mut stdin), Some(stdout), Some(mut stderr)) = (child.stdin.take(), child.stdout.take(), child.stderr.take()) else {
            end(child);
            return Err(io::Error::other("its streams are not piped"));
        };
        let (to, questions) = channel::<Vec<u8>>();
        // It ends when the run is dropped, and closes the pipe.
        std::thread::spawn(move || {
            for q in questions {
                if stdin.write_all(&q).and_then(|()| stdin.flush()).is_err() {
                    return;
                }
            }
        });
        let last = std::thread::spawn(move || {
            let mut kept = Vec::new();
            let mut some = [0; 1024];
            while let Ok(n @ 1..) = stderr.read(&mut some) {
                kept.extend_from_slice(&some[..n]);
                let over = kept.len().saturating_sub(2048);
                kept.drain(..over);
            }
            String::from_utf8_lossy(&kept).trim().to_string()
        });
        std::thread::spawn(move || {
            let mut stdout = BufReader::new(stdout);
            loop {
                let mut line = Vec::new();
                match stdout.by_ref().take(answer::MAX_LIST as u64 + 2).read_until(b'\n', &mut line) {
                    Ok(1..) if line.ends_with(b"\n") => {
                        line.pop();
                        hear(number, Said::Line(line));
                    }
                    // It broke off, or is longer than any answer.
                    Ok(1..) if line.len() > answer::MAX_LIST => return hear(number, Said::Line(line)),
                    _ => return hear(number, Said::End(last.join().unwrap_or_default())),
                }
            }
        });
        Ok(Run { number, lock: lock.into(), child, to, sent: Files::new(), waiting: VecDeque::new(), since: now, has_answered: false })
    }

    /// Sends what it lacks of the files.
    fn give(&mut self, files: &Files) {
        for gone in self.sent.keys().filter(|p| !files.contains_key(*p)).cloned().collect::<Vec<_>>() {
            self.send(Question::Drop(&gone));
            self.sent.remove(&gone);
        }
        for (path, text) in files {
            // One that is too large is a file that the program does not have.
            if self.sent.get(path) != Some(text) && text.len() <= MAX_FILE {
                self.send(Question::File { path, text });
                self.sent.insert(path.clone(), text.clone());
            }
        }
    }

    fn send(&self, q: Question) {
        let mut bytes = Vec::new();
        q.write(&mut bytes).expect("what is too long was left out before");
        // Where nobody takes it, the run has ended, which is heard of by itself.
        let _ = self.to.send(bytes);
    }

    fn due(&self) -> Option<Instant> {
        (!self.waiting.is_empty()).then(|| self.since + if self.has_answered { ANSWER } else { FIRST })
    }
}

/// What tells a file's text from every other of the crate.
fn digest(path: &str, text: &str) -> String {
    rack_project::sha256(format!("{}\n{path}{text}", path.len()).as_bytes())
}

/// Has a child end, without waiting for it: by itself if it can, so that it takes its sandbox down.
fn end(mut child: Child) {
    std::thread::spawn(move || {
        // SAFETY: the child was not waited for yet, or its status is known: only then is nothing sent.
        if matches!(child.try_wait(), Ok(None)) {
            unsafe { libc::kill(child.id() as libc::pid_t, libc::SIGINT) };
        }
        let until = Instant::now() + GRACE;
        while matches!(child.try_wait(), Ok(None)) {
            if Instant::now() >= until {
                let _ = child.kill();
                let _ = child.wait();
                return;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
    });
}

fn ended(status: io::Result<ExitStatus>) -> String {
    status.map_or_else(|e| e.to_string(), |s| s.to_string())
}

/// What a run wrote on its stderr, in one line that does nothing to a log.
fn tame(said: &str) -> String {
    said.chars().map(|c| if c.is_control() { ' ' } else { c }).take(400).collect::<String>().trim().to_string()
}
