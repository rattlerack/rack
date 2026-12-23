//! The live view of a command: a row for each of its steps, drawn while it works.

use std::collections::VecDeque;
use std::io;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use rack_progress::{Count, Event, Listener, Unit};

use crate::block::{Block, size};
use crate::keys::{Key, Keys};
use crate::lines::{Out, count_text};
use crate::style::{Paint, Row, Style, time_text, width};

/// How often the view is drawn, and looks for a key.
const EVERY: Duration = Duration::from_millis(100);

/// How many of the last lines that Bazel and the compiler wrote are kept and shown.
const LOG: usize = 6;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Is {
    Waiting,
    Running,
    Done,
    Failed,
}

/// One step, as the view shows it.
#[derive(Debug, Clone)]
struct Shown {
    step: &'static str,
    is: Is,
    count: Option<Count>,
    /// The furthest its bar was: a total that grows moves it back otherwise.
    furthest: f64,
    /// What it works on, and since when; or what came of it.
    what: String,
    since: Instant,
    began: Instant,
    took: Duration,
}

impl Shown {
    fn new(step: &'static str, now: Instant) -> Shown {
        Shown { step, is: Is::Waiting, count: None, furthest: 0.0, what: String::new(), since: now, began: now, took: Duration::ZERO }
    }
}

/// What the view shows of a command.
struct State {
    title: String,
    /// What the command is about, once it is known.
    about: Vec<String>,
    began: Instant,
    steps: Vec<Shown>,
    /// The step a person selected; until then the one that runs is.
    selected: Option<usize>,
    log: VecDeque<String>,
    show_log: bool,
    waiting: Option<(String, Instant)>,
}

impl State {
    fn new(title: String, steps: &[&'static str], show_log: bool, now: Instant) -> State {
        State { title, about: vec![], began: now, steps: steps.iter().map(|s| Shown::new(s, now)).collect(), selected: None, log: VecDeque::new(), show_log, waiting: None }
    }

    /// The step of this name, which a command with other steps than it declared gets after those begun.
    fn step(&mut self, step: &'static str, now: Instant) -> &mut Shown {
        let at = match self.steps.iter().position(|s| s.step == step) {
            Some(at) => at,
            None => {
                let at = self.steps.iter().rposition(|s| s.is != Is::Waiting).map_or(0, |i| i + 1);
                self.steps.insert(at, Shown::new(step, now));
                at
            }
        };
        &mut self.steps[at]
    }

    fn hear(&mut self, event: &Event, now: Instant) {
        match event {
            Event::Began { step } => *self.step(step, now) = Shown { is: Is::Running, ..Shown::new(step, now) },
            Event::Working { step, count, what } => {
                let s = self.step(step, now);
                if s.what != *what {
                    (s.what, s.since) = (what.clone(), now);
                }
                s.count = *count;
                if let Some(c) = count.filter(|c| c.total > 0) {
                    s.furthest = s.furthest.max(c.done.min(c.total) as f64 / c.total as f64);
                }
            }
            Event::Done { step, result } => {
                let s = self.step(step, now);
                (s.is, s.what, s.count, s.took) = (Is::Done, result.clone(), None, now - s.began);
            }
            Event::Failed { step } => {
                let s = self.step(step, now);
                (s.is, s.count, s.took) = (Is::Failed, None, now - s.began);
            }
            Event::About(what) => self.about = what.clone(),
            Event::Waiting { what } => self.waiting = Some((what.clone(), now)),
            Event::Resumed => self.waiting = None,
            Event::Output(line) => {
                if !line.trim().is_empty() {
                    self.log.push_back(line.clone());
                    if self.log.len() > LOG {
                        self.log.pop_front();
                    }
                }
            }
            Event::HandedOver | Event::Note(_) | Event::Warning(_) => {}
        }
    }

    /// The step the pointer is at.
    fn at(&self) -> Option<usize> {
        self.selected.or_else(|| self.steps.iter().rposition(|s| s.is != Is::Waiting))
    }

    fn press(&mut self, key: Key) {
        let last = self.steps.len().saturating_sub(1);
        match (key, self.at()) {
            (Key::Char('l'), _) if !self.log.is_empty() => self.show_log = !self.show_log,
            (Key::Up, Some(at)) if at > 0 => self.selected = Some(at - 1),
            (Key::Down, Some(at)) if at < last => self.selected = Some(at + 1),
            _ => {}
        }
    }

    fn rows(&self, style: Style, columns: usize, now: Instant) -> Vec<Row> {
        // The last column stays free.
        let room = columns.saturating_sub(1);
        let mut head = Row::new().with(Paint::Name, &self.title);
        for about in &self.about {
            head = head.with(Paint::Plain, &format!("{}{about}", style.dot()));
        }
        let mut rows = vec![head.right(room, Paint::Aside, &time_text((now - self.began).as_secs()))];
        let pad = self.steps.iter().map(|s| width(s.step)).max().unwrap_or(0).max(9) + 3;
        let at = self.at();
        for (i, s) in self.steps.iter().enumerate() {
            let (mark, paint) = match s.is {
                Is::Waiting => (style.mark("·", "."), Paint::Aside),
                Is::Running => (style.mark("◐", "*"), Paint::Active),
                Is::Done => (style.tick(), Paint::Good),
                Is::Failed => (style.cross(), Paint::Bad),
            };
            let pointer = if at == Some(i) { style.pointer() } else { " " };
            let row = Row::new().with(Paint::Plain, pointer).with(paint, mark).with(Paint::Plain, &format!(" {}{}", s.step, " ".repeat(pad - width(s.step))));
            rows.push(match s.is {
                Is::Running => running(row, s, style, room, now),
                _ => row.with(Paint::Aside, &s.what),
            });
            if self.selected == Some(i) {
                rows.extend(detail(s, style, now).map(|d| Row::new().with(Paint::Plain, &" ".repeat(pad + 3)).with(Paint::Aside, &d)));
            }
        }
        if let Some((what, since)) = &self.waiting {
            let waited = time_text((now - *since).as_secs());
            rows.push(Row::new().with(Paint::Plain, " ").with(Paint::Active, style.mark("◐", "*")).with(Paint::Plain, &format!(" {:pad$}{what}{}{waited}", "waiting", style.dot())));
        }
        if self.show_log {
            rows.extend(self.log.iter().map(|l| Row::new().with(Paint::Aside, &format!("   {l}"))));
        }
        rows.push(Row::new().with(Paint::Aside, &format!(" {}", self.keys(style))));
        rows
    }

    /// The keys that do something now.
    fn keys(&self, style: Style) -> String {
        let mut keys = vec!["Ctrl-C cancel"];
        if !self.log.is_empty() {
            keys.push(if self.show_log { "l hide log" } else { "l log" });
        }
        let at = self.at();
        match (at.is_some_and(|a| a > 0), at.is_some_and(|a| a + 1 < self.steps.len())) {
            (true, true) => keys.push(style.mark("↑ ↓ step", "Up/Down step")),
            (true, false) => keys.push(style.mark("↑ step", "Up step")),
            (false, true) => keys.push(style.mark("↓ step", "Down step")),
            (false, false) => {}
        }
        keys.join(style.dot())
    }
}

/// How fast a step's bytes come, in bytes a second, once that says something.
fn rate(s: &Shown, now: Instant) -> Option<(f64, u64)> {
    let (c, seconds) = (s.count.filter(|c| c.unit == Unit::Bytes)?, (now - s.began).as_secs_f64());
    (c.done > 0 && seconds >= 1.0).then(|| (c.done as f64 / seconds, c.total.saturating_sub(c.done)))
}

/// The row of a step that runs: its bar, how far it is, and what it works on.
fn running(mut row: Row, s: &Shown, style: Style, room: usize, now: Instant) -> Row {
    let mut far = s.count.map(count_text).unwrap_or_default();
    if let Some((rate, left)) = rate(s, now) {
        far.push_str(&format!("{}{:.0} MB/s{}{} left", style.dot(), rate / 1e6, style.dot(), time_text((left as f64 / rate).ceil() as u64)));
    }
    let mut what = s.what.clone();
    let since = (now - s.since).as_secs();
    if since >= 2 && s.count.is_none_or(|c| c.unit != Unit::Bytes) && !what.is_empty() {
        what.push_str(&format!("{}{}", style.dot(), time_text(since)));
    }
    if s.count.is_some() {
        // The bar takes what the words leave, and is never less than a glance shows.
        let words = width(&far) + width(&what) + 4;
        let cells = room.saturating_sub(row.width() + words).clamp(10, 36);
        let full = ((cells as f64) * s.furthest) as usize;
        row = row.with(Paint::Active, &style.mark("━", "#").repeat(full)).with(Paint::Aside, &style.mark("─", "-").repeat(cells - full)).with(Paint::Plain, " ").with(Paint::Plain, &far);
        if !what.is_empty() {
            row = row.with(Paint::Plain, "   ");
        }
    }
    row.with(Paint::Aside, &what)
}

/// What a selected step says beside its row.
fn detail(s: &Shown, style: Style, now: Instant) -> Option<String> {
    let took = time_text(s.took.as_secs());
    match s.is {
        Is::Waiting => None,
        Is::Running if s.what.is_empty() => Some(format!("for {}", time_text((now - s.began).as_secs()))),
        Is::Running => Some(format!("for {}{}{}", time_text((now - s.began).as_secs()), style.dot(), s.what)),
        Is::Done => Some(format!("took {took}")),
        Is::Failed => Some(format!("failed after {took}")),
    }
}

struct Shared {
    state: Mutex<State>,
    style: Style,
    /// Open while the view is shown.
    block: Mutex<Option<Block>>,
    ended: AtomicBool,
    drawing: Mutex<Option<JoinHandle<()>>>,
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
}

impl Shared {
    fn draw(&self) -> io::Result<()> {
        let rows = lock(&self.state).rows(self.style, size().0, Instant::now());
        match lock(&self.block).as_ref() {
            Some(b) => b.draw(rows),
            None => Ok(()),
        }
    }

    /// Clears the view and gives the terminal back.
    fn end(&self) {
        self.ended.store(true, Ordering::SeqCst);
        let drawing = lock(&self.drawing).take();
        if let Some(d) = drawing {
            let _ = d.join();
        }
        drop(lock(&self.block).take());
    }
}

/// The live view. It ends when [`Live::end`] is called, a program takes the terminal over, or it is
/// dropped.
#[derive(Clone)]
pub struct Live(Arc<Shared>);

impl Live {
    /// Opens the view of a command, called `title`, with these steps. `log` opens it with the last
    /// lines of Bazel's and the compiler's output.
    pub fn open(out: Out, style: Style, title: String, steps: &[&'static str], log: bool) -> io::Result<Live> {
        let block = Block::open(out, style)?;
        let shared = Arc::new(Shared {
            state: Mutex::new(State::new(title, steps, log, Instant::now())),
            style,
            block: Mutex::new(Some(block)),
            ended: AtomicBool::new(false),
            drawing: Mutex::new(None),
        });
        let s = shared.clone();
        *lock(&shared.drawing) = Some(std::thread::spawn(move || {
            let mut keys = Keys::default();
            while !s.ended.load(Ordering::SeqCst) {
                // A terminal that is gone is drawn on no more, and the command goes on.
                if s.draw().is_err() {
                    return;
                }
                match keys.next(EVERY) {
                    Ok(Some(key)) => lock(&s.state).press(key),
                    Ok(None) => {}
                    Err(_) => return,
                }
            }
        }));
        Ok(Live(shared))
    }

    pub fn end(&self) {
        self.0.end();
    }
}

impl Listener for Live {
    fn hear(&self, event: Event) {
        lock(&self.0.state).hear(&event, Instant::now());
        let line = match event {
            Event::HandedOver => return self.end(),
            Event::Note(text) => text,
            Event::Warning(text) => format!("{} {text}", self.0.style.paint(Paint::Doubtful, "warning:")),
            _ => return,
        };
        if let Some(b) = lock(&self.0.block).as_ref() {
            let _ = b.above(&line);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const PLAIN: Style = Style { colour: false, unicode: true };

    /// The view after these events, each at a second of its own, `at` seconds in.
    fn shown(steps: &[&'static str], events: &[(u64, Event)], keys: &[Key], at: u64, columns: usize, style: Style) -> Vec<String> {
        let start = Instant::now();
        let mut s = State::new("rack build".into(), steps, false, start);
        s.hear(&Event::About(vec!["wire".into(), "toolchain 0.1.0".into()]), start);
        for (t, e) in events {
            s.hear(e, start + Duration::from_secs(*t));
        }
        keys.iter().for_each(|k| s.press(*k));
        s.rows(style, columns, start + Duration::from_secs(at)).iter().map(|r| r.render(style, columns - 1)).collect()
    }

    fn build() -> Vec<(u64, Event)> {
        let count = |done, total| Some(Count { done, total, unit: Unit::Actions });
        vec![
            (0, Event::Began { step: "inputs" }),
            (2, Event::Done { step: "inputs", result: "lock, toolchain and 2 cans checked".into() }),
            (2, Event::Began { step: "build" }),
            (54, Event::Working { step: "build", count: count(128, 209), what: "Checking the theorem of @wire//:wire".into() }),
        ]
    }

    const STEPS: &[&str] = &["inputs", "build", "result"];

    #[test]
    fn a_build_under_way_on_a_wide_terminal() {
        assert_eq!(
            shown(STEPS, &build(), &[], 72, 111, PLAIN),
            [
                &format!("rack build · wire · toolchain 0.1.0{}1 min 12 s", " ".repeat(65)),
                " ✓ inputs      lock, toolchain and 2 cans checked",
                "›◐ build       ━━━━━━━━━━━━━━━━━━━━━━────────────── 128 of 209   Checking the theorem of @wire//:wire · 18 s",
                " · result      ",
                " Ctrl-C cancel · ↑ ↓ step",
            ]
        );
    }

    #[test]
    fn a_narrow_terminal_keeps_the_count_and_cuts_the_words() {
        let rows = shown(STEPS, &build(), &[], 72, 80, PLAIN);
        assert_eq!(rows[2], "›◐ build       ━━━━━━──── 128 of 209   Checking the theorem of @wire//:wire · …");
        assert!(rows.iter().all(|r| width(r) <= 79), "a row fills the last column: {rows:?}");
    }

    #[test]
    fn a_download_says_how_fast_it_comes_and_how_long_it_takes_in_ascii_too() {
        let events = [
            (0, Event::Began { step: "download" }),
            (37, Event::Working { step: "download", count: Some(Count { done: 518_000_000, total: 903_000_000, unit: Unit::Bytes }), what: "toolchain 0.1.0".into() }),
        ];
        let rows = shown(&["catalog", "download"], &events, &[], 37, 90, Style::default());
        assert_eq!(rows[2], ">* download    ############---------- 518 of 903 MB, 14 MB/s, 28 s left   toolchain 0.1.0");
        assert_eq!(rows[1], " . catalog     ");
    }

    // Bazel's total grows while it finds work.
    #[test]
    fn a_bar_never_moves_back() {
        let count = |done, total| (3, Event::Working { step: "build", count: Some(Count { done, total, unit: Unit::Actions }), what: String::new() });
        let bar = |events: &[(u64, Event)]| shown(&["build"], events, &[], 3, 80, PLAIN)[1].matches('━').count();
        let began = (0, Event::Began { step: "build" });
        let half = bar(&[began.clone(), count(50, 100)]);
        assert!(half > 0);
        assert_eq!(bar(&[began, count(50, 100), count(51, 400)]), half);
    }

    #[test]
    fn a_selected_step_says_more_and_the_log_opens() {
        let mut events = build();
        events.push((55, Event::Output("warning: unused variable `x`".into())));
        let rows = shown(STEPS, &events, &[Key::Up, Key::Char('l')], 72, 80, PLAIN);
        assert_eq!(rows[1..3], ["›✓ inputs      lock, toolchain and 2 cans checked", "               took 2 s"]);
        assert_eq!(rows[5..], ["   warning: unused variable `x`", " Ctrl-C cancel · l hide log · ↓ step"]);
    }

    #[test]
    fn a_wait_for_another_rack_is_shown_while_it_lasts() {
        let mut events = vec![(0, Event::Began { step: "inputs" }), (1, Event::Waiting { what: "another rack, which holds /p/.rack/lock".into() })];
        let rows = shown(STEPS, &events, &[], 13, 80, PLAIN);
        assert_eq!(rows[4], " ◐ waiting     another rack, which holds /p/.rack/lock · 12 s");
        events.push((14, Event::Resumed));
        assert_eq!(shown(STEPS, &events, &[], 15, 80, PLAIN).len(), 5);
    }
}
