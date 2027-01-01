//! How a command speaks, whichever form it takes: its progress, its answer, its failure, and what
//! it asks (specification section 8.1). `rack_terminal` decides the form, as the model does.

use std::cell::OnceCell;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Instant;

use rack_failure::{Code, Detail, Error, Missing, Result};
use rack_progress::{Event, Listener, Progress, Unit};
use rack_toolchain::Manager;
use rack_terminal::{Asker, Choice, Conflict, Form, Lines, Live, Outcome, Paint, Phase, Place, RECORD_EVERY, Settled, Stream, Style, Warnings, Ways, can_ask, outcome, settle, time_text, worth_telling};
use rack_trust::Catalog;

use crate::json::J;
use crate::line::{Global, Line};
use crate::{Context, Out, failures};

/// How to read the whole log of a command that failed.
const READ_LOG: &str = r#"to read it whole: less "$(rack path log)""#;

/// What a command came to.
pub struct Answer {
    /// The result a program gets.
    pub result: J,
    /// What was asked for, on stdout.
    pub text: String,
    /// The paths of what was made: on stdout, one a line.
    pub made: Vec<String>,
    /// What was done, in a few words, for the summary; `None` for a command that only shows.
    pub did: Option<String>,
    /// What the summary says more, a line each.
    pub more: Vec<String>,
}

impl Answer {
    /// The answer of a command that shows something.
    pub fn shows(result: J, text: impl Into<String>) -> Answer {
        Answer { result, text: text.into(), made: vec![], did: None, more: vec![] }
    }

    /// The answer of a command that does something.
    pub fn did(result: J, did: impl Into<String>) -> Answer {
        Answer { result, text: String::new(), made: vec![], did: Some(did.into()), more: vec![] }
    }

    pub fn made(mut self, made: Vec<String>) -> Answer {
        self.made = made;
        self
    }

    pub fn text(mut self, text: impl Into<String>) -> Answer {
        self.text = text.into();
        self
    }

    pub fn more(mut self, line: impl Into<String>) -> Answer {
        self.more.push(line.into());
        self
    }
}

/// How a command ended.
pub enum Ended {
    Answer(Box<Answer>),
    /// The program that rack ran ended with this status, which is rack's.
    Program(i32),
}

impl From<Answer> for Ended {
    fn from(a: Answer) -> Ended {
        Ended::Answer(Box::new(a))
    }
}

/// `{"type":"result","ok":true,"result":...}`, the last record of a command.
pub(crate) fn answered(result: J) -> J {
    J::obj([("type", J::str("result")), ("ok", J::Bool(true)), ("result", result)])
}

/// `{"type":"result","ok":false,"error":...}`.
pub(crate) fn refused(err: &Error) -> J {
    let error = J::obj([("code", J::str(rack_failure::code_of(err).as_str())), ("details", failures::details(err)), ("message", J::str(err.to_string()))]);
    J::obj([("type", J::str("result")), ("ok", J::Bool(false)), ("error", error)])
}

/// Writes one record. Whoever reads it sees it whole.
pub(crate) fn record(out: &Out, j: &J) -> std::io::Result<()> {
    let mut w = out.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    w.write_all(&j.encode()).and_then(|()| w.flush())
}

/// Progress as records on stdout.
struct Records {
    out: Out,
    steps: &'static [&'static str],
    verbose: bool,
    began: Instant,
    /// When the open step last had a record, and what it then worked on.
    last: Mutex<(u64, String)>,
}

impl Records {
    fn step(&self, step: &str, state: &str, mut more: Vec<(&str, J)>) {
        let mut members = vec![("type", J::str("step")), ("step", J::str(step))];
        if let Some(i) = self.steps.iter().position(|s| *s == step) {
            members.extend([("index", J::Int(i as i64 + 1)), ("of", J::Int(self.steps.len() as i64))]);
        }
        members.push(("state", J::str(state)));
        members.append(&mut more);
        self.write(J::obj(members));
    }

    fn write(&self, j: J) {
        // The answer says when stdout cannot be written.
        let _ = record(&self.out, &j);
    }

    fn mark(&self, what: &str) {
        *self.last.lock().expect("the last record's lock is never poisoned") = (self.now(), what.to_string());
    }

    fn now(&self) -> u64 {
        self.began.elapsed().as_millis() as u64
    }
}

impl Listener for Records {
    fn hear(&self, event: Event) {
        match event {
            Event::Began { step } => {
                self.mark("");
                self.step(step, "running", vec![]);
            }
            Event::Working { step, count, what } => {
                let worth = {
                    let last = self.last.lock().expect("the last record's lock is never poisoned");
                    worth_telling(RECORD_EVERY, self.verbose, last.1 != what, last.0, self.now())
                };
                if worth {
                    self.mark(&what);
                    let mut more = vec![];
                    if let Some(c) = count {
                        let unit = match c.unit {
                            Unit::Bytes => "bytes",
                            Unit::Files => "files",
                            Unit::Actions => "actions",
                        };
                        more.extend([("done", J::Int(c.done as i64)), ("total", J::Int(c.total as i64)), ("unit", J::str(unit))]);
                    }
                    if !what.is_empty() {
                        more.push(("what", J::str(what)));
                    }
                    self.step(step, "running", more);
                }
            }
            Event::Done { step, result } => self.step(step, "done", if result.is_empty() { vec![] } else { vec![("what", J::str(result))] }),
            Event::Failed { step } => self.step(step, "failed", vec![]),
            Event::Waiting { what } => self.write(J::obj([("type", J::str("waiting")), ("for", J::str(what))])),
            Event::Note(text) => self.write(J::obj([("type", J::str("note")), ("message", J::str(text))])),
            Event::Warning(text) => self.write(J::obj([("type", J::str("warning")), ("message", J::str(text))])),
            Event::About(_) | Event::Resumed | Event::Output(_) | Event::HandedOver => {}
        }
    }
}

/// The live view of a command, open while a step runs and closed while something is asked.
struct Viewed {
    /// Opens a view.
    view: Box<dyn Fn() -> std::io::Result<Live> + Send + Sync>,
    open: Mutex<Option<Live>>,
    /// No view is opened any more: a program has the terminal, or none could be drawn.
    over: AtomicBool,
    /// What tells of the command where there is no view.
    lines: Lines,
}

impl Viewed {
    fn open(&self) -> MutexGuard<'_, Option<Live>> {
        self.open.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    fn close(&self) {
        let live = self.open().take();
        if let Some(l) = live {
            l.end();
        }
    }
}

impl Listener for Viewed {
    fn hear(&self, event: Event) {
        if matches!(event, Event::HandedOver) {
            self.over.store(true, Ordering::SeqCst);
            return self.close();
        }
        // What a user should know is told beside a program too, and the progress of a command that no
        // view can be drawn for as well: a program runs in no step.
        if self.over.load(Ordering::SeqCst) {
            return self.lines.hear(event);
        }
        let mut open = self.open();
        if open.is_none() && matches!(event, Event::Began { .. } | Event::Waiting { .. }) {
            match (self.view)() {
                Ok(l) => *open = Some(l),
                Err(e) => {
                    self.over.store(true, Ordering::SeqCst);
                    self.lines.hear(Event::Warning(format!("the live view cannot be drawn, so progress is told as lines: {e}")));
                    return self.lines.hear(event);
                }
            }
        }
        match open.as_ref() {
            Some(l) => l.hear(event),
            None => match event {
                Event::Note(_) | Event::Warning(_) => self.lines.hear(event),
                _ => {}
            },
        }
    }
}

/// What a command that is over at once tells: what its user should know, and no step but the one that installs
/// a toolchain it lacks, which takes minutes.
struct Brief<L>(L);

impl<L: Listener> Listener for Brief<L> {
    fn hear(&self, event: Event) {
        let step = match &event {
            Event::Began { step } | Event::Working { step, .. } | Event::Done { step, .. } | Event::Failed { step } => Some(*step),
            _ => None,
        };
        if step.is_none_or(|s| s == rack_toolchain::TOOLCHAIN_STEP) {
            self.0.hear(event);
        }
    }
}

/// A listener that several hold.
struct Held(Arc<Viewed>);

impl Listener for Held {
    fn hear(&self, event: Event) {
        self.0.hear(event);
    }
}

/// How the streams of one command are written to.
#[derive(Clone, Copy)]
pub struct Styles {
    pub out: Style,
    pub err: Style,
}

/// One command under way.
pub struct Session<'a> {
    pub ctx: &'a Context<'a>,
    pub line: &'a Line,
    pub global: &'a Global,
    pub styles: Styles,
    pub progress: Progress,
    form: Form,
    /// Whether a person is there to answer.
    asks: bool,
    catalog: OnceCell<Catalog>,
    view: Option<Arc<Viewed>>,
    began: Instant,
    /// What was asked and answered.
    answers: Mutex<Vec<(&'static str, String)>>,
    manager: OnceCell<Manager>,
}

/// Where the command runs, as the model knows it.
pub fn place(ctx: &Context) -> Place {
    let dumb = (ctx.getenv)("TERM").is_none_or(|t| t.is_empty() || t == "dumb");
    Place { stdin_terminal: ctx.attached.stdin, stderr_terminal: ctx.attached.stderr, background: ctx.attached.background, ci: crate::updates::in_ci(ctx.getenv), dumb }
}

pub fn styles(ctx: &Context, global: &Global) -> Styles {
    let dumb = place(ctx).dumb;
    let no_color = (ctx.getenv)("NO_COLOR").is_some_and(|v| !v.is_empty());
    let unicode = rack_terminal::utf8_locale(|k| (ctx.getenv)(k).map(|v| v.to_string_lossy().into_owned()));
    let of = |terminal, machine| Style { colour: rack_terminal::colour(global.color, Stream { terminal, dumb, no_color, machine }), unicode };
    Styles { out: of(ctx.attached.stdout, global.asked.json), err: of(ctx.attached.stderr, false) }
}

/// Why the flags given cannot be followed.
pub fn conflict(ctx: &Context, global: &Global) -> Result<Form> {
    match rack_terminal::form(place(ctx), global.asked) {
        Form::Refused(why) => Err(Error::new(
            Code::InvalidArgument,
            match why {
                Conflict::QuietVerbose => "-q says less and -v says more: give one of them",
                Conflict::QuietProgress => "-q says only errors, so --progress live or plain cannot go with it",
                Conflict::JsonProgress => "with --json, progress is records: --progress takes auto or none",
                Conflict::CannotDraw => "--progress live needs stdin and stderr to be a terminal that can move its cursor, in the foreground: leave it out, or give --progress plain",
            },
        )),
        form => Ok(form),
    }
}

impl<'a> Session<'a> {
    pub fn new(ctx: &'a Context<'a>, line: &'a Line, global: &'a Global, form: Form) -> Session<'a> {
        let styles = styles(ctx, global);
        let verbose = global.asked.verbose;
        let steps = if line.on(crate::LIST) { &[] } else { line.command.steps };
        let lines = || Lines::new(ctx.stderr.clone(), styles.err, verbose, steps);
        let mut view = None;
        let records = || Records { out: ctx.stdout.clone(), steps, verbose, began: Instant::now(), last: Mutex::default() };
        let progress = match form {
            Form::Records if steps.is_empty() => Progress::to(Brief(records())),
            Form::Records => Progress::to(records()),
            Form::Lines if steps.is_empty() => Progress::to(Brief(lines())),
            Form::Lines => Progress::to(lines()),
            Form::Live => {
                let (out, title) = (ctx.stderr.clone(), line.words(&[]));
                let open_one = move || Live::open(out.clone(), styles.err, title.clone(), steps, verbose);
                let v = Arc::new(Viewed { view: Box::new(open_one), open: Mutex::new(None), over: AtomicBool::new(false), lines: lines() });
                view = Some(v.clone());
                Progress::to(Held(v))
            }
            Form::Silent if !global.asked.quiet => Progress::to(Warnings(lines())),
            Form::Silent | Form::Answer | Form::Refused(_) => Progress::default(),
        };
        Session { ctx, line, global, styles, progress, form, asks: can_ask(place(ctx), global.asked), view, began: Instant::now(), answers: Mutex::default(), manager: OnceCell::new(), catalog: OnceCell::new() }
    }

    /// The latest catalog, read once: every question of a command is about the same one.
    pub fn catalog(&self) -> Result<&Catalog> {
        if self.catalog.get().is_none() {
            let _ = self.catalog.set(self.manager()?.catalog(self.ctx.cancel, false)?);
        }
        Ok(self.catalog.get().expect("the catalog just read"))
    }

    fn close_view(&self) {
        if let Some(v) = &self.view {
            v.close();
        }
    }

    /// The toolchain manager the command runs with, reporting to this session.
    pub fn manager(&self) -> Result<&Manager> {
        if self.manager.get().is_none() {
            let _ = self.manager.set((self.ctx.environment)(self.ctx.getenv, &self.progress)?);
        }
        Ok(self.manager.get().expect("the manager just made"))
    }

    /// Whether a person is there to answer.
    pub fn asks(&self) -> bool {
        self.asks
    }

    pub fn verbose(&self) -> bool {
        self.global.asked.verbose
    }

    fn records(&self) -> bool {
        matches!(self.form, Form::Records | Form::Answer)
    }

    /// Ends the command as `ended` says, and returns its exit status.
    pub fn end(self, ended: Result<Ended>) -> i32 {
        self.close_view();
        let phase = if self.ctx.cancel.is_cancelled() { Phase::Cancelling } else { Phase::Running };
        let ended = match (outcome(phase, ended.is_ok()), ended) {
            (Outcome::Cancelled, Err(_)) => Err(Error::new(Code::Cancelled, format!("rack {} was cancelled before it was done", self.line.command.name))),
            (_, ended) => ended,
        };
        match ended {
            Ok(Ended::Program(status)) => status,
            Ok(Ended::Answer(a)) => self.answer(*a),
            Err(e) => fail(self.ctx, self.global, self.styles, &e, self.finds_log(&e)),
        }
    }

    /// Whether `rack path log`, run where this command was, prints the log that the failure names. It does not for a
    /// program that is installed, or a folder that a can is prepared in. Where that cannot be told, the failure stands as it is.
    fn finds_log(&self, err: &Error) -> bool {
        let (Some(Detail::Text(log)), Some(m), Ok(dir)) = (err.details.get("log"), self.manager.get(), self.ctx.cwd()) else { return false };
        rack_workflow::log_of(m, &dir).is_ok_and(|found| found.as_deref() == Some(Path::new(log)))
    }

    fn answer(&self, a: Answer) -> i32 {
        if self.records() {
            return wrote(self.ctx, self.styles, record(&self.ctx.stdout, &answered(a.result)), 0);
        }
        let mut out = a.text;
        a.made.iter().for_each(|p| out.push_str(&format!("{p}\n")));
        let status = wrote(self.ctx, self.styles, self.ctx.out(&out), 0);
        let (s, answers) = (self.styles.err, self.answers.lock().expect("the answers' lock is never poisoned"));
        if self.global.asked.quiet {
            return status;
        }
        if !answers.is_empty() {
            self.ctx.err(&format!("{}\n", s.paint(Paint::Aside, &format!("the same, asking nothing: {}", self.line.words(&answers)))));
        }
        if let Some(did) = a.did {
            let took = self.began.elapsed().as_secs();
            let took = if took > 0 { format!("{}{}", s.dot(), time_text(took)) } else { String::new() };
            self.ctx.err(&format!("{} {did}{}\n", s.paint(Paint::Good, s.tick()), s.paint(Paint::Aside, &took)));
            if !self.ctx.attached.stdout {
                a.made.iter().for_each(|p| self.ctx.err(&format!("  {} {p}\n", s.arrow())));
            }
        }
        a.more.iter().for_each(|l| self.ctx.err(&format!("  {l}\n")));
        status
    }

    /// What `field` is: what the line gives; or, of `options`, the only one if it `takes` that
    /// unasked, or the one a person chooses. Where nobody can be asked, the failure names each.
    /// `what` ends "Choose ...", and `none` says why there is nothing to choose.
    pub fn choose(&self, field: &'static str, what: &str, takes: bool, none: &str, options: impl FnOnce() -> Result<Vec<Choice>>) -> Result<String> {
        if let Some(v) = self.line.one(field) {
            return Ok(v.to_string());
        }
        self.chosen(field, what, takes, none, options())
    }

    /// [`Session::choose`], for a field that the line does not give whole.
    pub fn chosen(&self, field: &'static str, what: &str, takes: bool, none: &str, options: Result<Vec<Choice>>) -> Result<String> {
        let value = self.part(field, what, takes, none, options)?;
        self.answered(field, &value);
        Ok(value)
    }

    /// [`Session::chosen`], for a part of a field: the whole is remembered as the answer, not this.
    pub fn part(&self, field: &'static str, what: &str, takes: bool, none: &str, options: Result<Vec<Choice>>) -> Result<String> {
        let options = match options {
            // Where nobody is asked, what was left out is the failure, not that rack cannot say what
            // there is to give.
            Err(_) if !self.asks => return Err(self.missing(field, vec![])),
            options => options?,
        };
        let ways = match options.len() {
            0 => Ways::None,
            1 => Ways::One,
            _ => Ways::Open,
        };
        let i = match settle(self.asks, takes, ways) {
            Settled::Nothing => return Err(Error::new(Code::InvalidArgument, none)),
            Settled::Take => 0,
            Settled::Name => return Err(self.missing(field, options.into_iter().map(|c| (c.value, c.what)).collect())),
            Settled::Ask => {
                let flag = if self.line.command.flag(field).is_some() { format!("--{field}") } else { String::new() };
                self.asked(|a| a.pick(what, &flag, &options))?
            }
        };
        Ok(options[i].value.clone())
    }

    /// What `field` is: what the line gives, or what a person types. `forms` says what it looks like.
    pub fn typed(&self, field: &'static str, what: &str, forms: &str) -> Result<String> {
        if let Some(v) = self.line.one(field) {
            return Ok(v.to_string());
        }
        match settle(self.asks, false, Ways::Open) {
            Settled::Ask => {
                let v = self.asked(|a| a.value(what, forms))?;
                self.answered(field, &v);
                Ok(v)
            }
            _ => Err(self.missing(field, vec![])),
        }
    }

    /// The path given for `field`, read against the current folder.
    pub fn path(&self, field: &str, given: &str) -> Result<PathBuf> {
        if given.is_empty() {
            return Err(Error::new(Code::InvalidArgument, format!("{} is empty: give a path", self.label(field))));
        }
        let given = Path::new(given);
        Ok(if given.is_absolute() { given.into() } else { self.ctx.cwd()?.join(given) })
    }

    /// Remembers an answer, for the line that would have asked nothing.
    pub fn answered(&self, field: &'static str, value: &str) {
        self.answers.lock().expect("the answers' lock is never poisoned").push((field, value.to_string()));
    }

    /// Whether a person says to go on, of two choices of which the first keeps things as they are.
    /// Where nobody can be asked, `None`.
    pub fn confirm(&self, what: &str, keep: Choice, go_on: Choice) -> Result<Option<bool>> {
        match settle(self.asks, false, Ways::Open) {
            Settled::Ask => self.asked(|a| a.pick(what, "", &[keep, go_on])).map(|i| Some(i == 1)),
            _ => Ok(None),
        }
    }

    fn asked<T>(&self, ask: impl FnOnce(&Asker) -> std::io::Result<Option<T>>) -> Result<T> {
        self.close_view();
        let stop = || self.ctx.cancel.is_cancelled();
        let a = Asker { out: self.ctx.stderr.clone(), style: self.styles.err, stop: &stop };
        match ask(&a) {
            Ok(Some(answer)) => Ok(answer),
            Ok(None) => Err(Error::new(Code::Cancelled, "nothing was chosen, and nothing is changed")),
            Err(e) => Err(Error::wrap(Code::Io, e, "cannot ask on this terminal")),
        }
    }

    /// What the usage calls a field: `--out`, or an argument's name such as `FILE`.
    fn label(&self, field: &str) -> String {
        match self.line.command.params.iter().find(|p| p.field == field) {
            Some(p) => p.shown.to_string(),
            None => format!("--{field}"),
        }
    }

    /// The failure of a line that leaves `field` out where nobody can be asked.
    pub fn missing(&self, field: &str, choices: Vec<(String, String)>) -> Error {
        let (c, flag) = (self.line.command, self.label(field));
        Error::new(Code::InvalidArgument, format!("{} needs {flag}", c.name)).hint(format!("usage: {}", c.usage())).missing(Missing { flag, choices })
    }
}

/// Reports a failure in the form asked for, and returns its exit status. `finds_log`: `rack path log` prints the log it names.
pub fn fail(ctx: &Context, global: &Global, styles: Styles, err: &Error, finds_log: bool) -> i32 {
    let status = rack_failure::code_of(err).exit_status();
    if global.asked.json {
        return wrote(ctx, styles, record(&ctx.stdout, &refused(err)), status);
    }
    let s = styles.err;
    let mut text = format!("{} {err}\n", s.paint(Paint::Bad, "error:"));
    text.push_str(&failures::text(&err.failures, s));
    for (k, v) in &err.details {
        text.push_str(&format!("  {k}: {v}\n"));
    }
    if finds_log {
        text.push_str(&format!("  {READ_LOG}\n"));
    }
    if let Some(m) = err.left_out() {
        const SHOWN: usize = 12;
        for (value, what) in m.choices.iter().take(SHOWN) {
            let given = if m.flag.starts_with('-') { format!("{} {value}", m.flag) } else { value.clone() };
            text.push_str(&format!("  {}  {what}\n", s.paint(Paint::Name, &given)));
        }
        if m.choices.len() > SHOWN {
            text.push_str(&format!("  and {} more\n", m.choices.len() - SHOWN));
        }
    }
    if let Some(hint) = err.hinted() {
        text.push_str(&format!("{} {hint}\n", s.paint(Paint::Active, "hint:")));
    }
    ctx.err(&text);
    status
}

/// The exit status of a command that wrote its answer to stdout, or could not. A reader that went
/// away, as `rack search | head` does, had what it wanted.
pub fn wrote(ctx: &Context, styles: Styles, written: std::io::Result<()>, status: i32) -> i32 {
    match written {
        Err(e) if e.kind() != std::io::ErrorKind::BrokenPipe => {
            ctx.err(&format!("{} stdout cannot be written: {e}\n", styles.err.paint(Paint::Bad, "error:")));
            Code::Io.exit_status()
        }
        _ => status,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // A command whose view cannot be drawn tells its progress as lines, and warns as it would have.
    #[test]
    fn what_no_view_shows_is_told_as_lines() {
        let out = Arc::new(Mutex::new(Vec::<u8>::new()));
        let v = Viewed {
            view: Box::new(|| Err(std::io::Error::other("no such terminal"))),
            open: Mutex::new(None),
            over: AtomicBool::new(false),
            lines: Lines::new(out.clone(), Style::default(), false, &["inputs"]),
        };
        let progress = Progress::to(Held(Arc::new(v)));
        let step = progress.begin("inputs");
        progress.warning("toolchain 0.1.0 is yanked");
        step.done("");
        progress.hand_over();
        progress.warning("the program was ended: it ran past its time limit");
        assert_eq!(
            String::from_utf8(out.lock().unwrap().clone()).unwrap(),
            "warning: the live view cannot be drawn, so progress is told as lines: no such terminal\n[1/1] inputs  started\nwarning: toolchain 0.1.0 is yanked\n[1/1] inputs  done\nwarning: the program was ended: it ran past its time limit\n"
        );
    }
}
