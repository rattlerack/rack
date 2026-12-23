//! How a command speaks and to whom. It follows `formal/RackFormal/Terminal.lean` definition by
//! definition; a defect is fixed there first.

/// Where a command runs, as rack finds it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Place {
    pub stdin_terminal: bool,
    pub stderr_terminal: bool,
    /// Another job of the shell has the terminal.
    pub background: bool,
    /// One of the variables that say so is set.
    pub ci: bool,
    /// `TERM` is `dumb`, or not set: the cursor cannot be moved.
    pub dumb: bool,
}

/// `--progress`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ProgressChoice {
    #[default]
    Auto,
    Live,
    Plain,
    None,
}

/// The flags that say how a command speaks.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Asked {
    pub progress: ProgressChoice,
    /// `-q`
    pub quiet: bool,
    /// `-v`
    pub verbose: bool,
    /// `--json`
    pub json: bool,
    /// `--no-input`
    pub no_input: bool,
}

/// Whether a live view can be drawn, and its keys read.
pub fn can_draw(p: Place) -> bool {
    p.stdin_terminal && p.stderr_terminal && !p.background && !p.dumb
}

/// Whether a person is there to answer a question.
pub fn can_ask(p: Place, a: Asked) -> bool {
    can_draw(p) && !p.ci && !a.json && !a.no_input
}

/// Flags that cannot be followed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Conflict {
    /// `-q` with `-v`.
    QuietVerbose,
    /// `-q` with `--progress live` or `plain`.
    QuietProgress,
    /// `--json` with `--progress live` or `plain`.
    JsonProgress,
    /// `--progress live` where no live view can be drawn.
    CannotDraw,
}

/// How a command speaks.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Form {
    /// The live view, on stderr.
    Live,
    /// A line for each thing worth one, on stderr.
    Lines,
    /// No progress.
    Silent,
    /// Records on stdout, the answer last.
    Records,
    /// The answer alone, a record on stdout.
    Answer,
    Refused(Conflict),
}

pub fn form(p: Place, a: Asked) -> Form {
    let shown = matches!(a.progress, ProgressChoice::Live | ProgressChoice::Plain);
    if a.quiet && a.verbose {
        return Form::Refused(Conflict::QuietVerbose);
    }
    if a.json {
        return match (shown, a.quiet || a.progress == ProgressChoice::None) {
            (true, _) => Form::Refused(Conflict::JsonProgress),
            (false, true) => Form::Answer,
            (false, false) => Form::Records,
        };
    }
    if a.quiet {
        return if shown { Form::Refused(Conflict::QuietProgress) } else { Form::Silent };
    }
    match a.progress {
        ProgressChoice::None => Form::Silent,
        ProgressChoice::Plain => Form::Lines,
        ProgressChoice::Live if can_draw(p) => Form::Live,
        ProgressChoice::Live => Form::Refused(Conflict::CannotDraw),
        ProgressChoice::Auto if can_ask(p, a) => Form::Live,
        ProgressChoice::Auto => Form::Lines,
    }
}

/// What there is to give for a value the command line leaves out.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Ways {
    /// Nothing would do.
    None,
    /// One thing.
    One,
    /// Several, or whatever a person types.
    Open,
}

/// What is done about a value the command line leaves out.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Settled {
    Take,
    Ask,
    /// Fail, naming what gives it.
    Name,
    /// Fail: there is nothing to give.
    Nothing,
}

/// `takes`: the only way may be taken unasked. It may not be where the command removes something
/// or changes a setting.
pub fn settle(asks: bool, takes: bool, w: Ways) -> Settled {
    match w {
        Ways::None => Settled::Nothing,
        Ways::One if takes => Settled::Take,
        Ways::One | Ways::Open if asks => Settled::Ask,
        Ways::One | Ways::Open => Settled::Name,
    }
}

/// `--color`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ColorChoice {
    #[default]
    Auto,
    Always,
    Never,
}

/// What rack finds of a stream it writes to.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Stream {
    pub terminal: bool,
    /// `TERM` is `dumb`, or not set.
    pub dumb: bool,
    /// `NO_COLOR` is set to something.
    pub no_color: bool,
    /// The stream holds a program's result: stdout under `--json`.
    pub machine: bool,
}

pub fn colour(c: ColorChoice, s: Stream) -> bool {
    !s.machine
        && match c {
            ColorChoice::Always => true,
            ColorChoice::Never => false,
            ColorChoice::Auto => s.terminal && !s.dumb && !s.no_color,
        }
}

/// Milliseconds between two lines about one step's progress.
pub const LINE_EVERY: u64 = 10_000;

/// Milliseconds between two records about one step's progress.
pub const RECORD_EVERY: u64 = 1_000;

/// Whether progress of a step at `now` is worth telling, `last` being when the step was last told
/// of and `every` how often it may be. Its start and its end always are, and are not asked here.
/// With `-v` so is each new thing it works on.
pub fn worth_telling(every: u64, verbose: bool, new: bool, last: u64, now: u64) -> bool {
    (verbose && new) || last.saturating_add(every) <= now
}

/// What a command has done about being interrupted.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Phase {
    #[default]
    Running,
    /// Told to stop, and putting things in order.
    Cancelling,
}

/// What an interrupt does.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Act {
    /// End what runs, and report the command cancelled.
    Cancel,
    /// End rack at once.
    EndNow,
}

pub fn interrupt(p: Phase) -> (Act, Phase) {
    match p {
        Phase::Running => (Act::Cancel, Phase::Cancelling),
        Phase::Cancelling => (Act::EndNow, Phase::Cancelling),
    }
}

/// How a command ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Outcome {
    Succeeded,
    Failed,
    Cancelled,
}

/// A command that was interrupted and did not finish its work was cancelled, whatever error the
/// interrupt showed as; one that finished it succeeded.
pub fn outcome(p: Phase, finished: bool) -> Outcome {
    match (finished, p) {
        (true, _) => Outcome::Succeeded,
        (false, Phase::Running) => Outcome::Failed,
        (false, Phase::Cancelling) => Outcome::Cancelled,
    }
}
