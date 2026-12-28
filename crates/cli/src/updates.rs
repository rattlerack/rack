//! rack setup, rack self check, update and uninstall, and what every command does for them: the
//! daily background check for a newer release, and the note that tells it.

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use rack_failure::{Code, Error, Result};
use rack_release::{Installation, Setting, Version};
use rack_schema::Time;
use rack_toolchain::Dirs;
use rack_terminal::{Choice, Paint};

use crate::json::J;
use crate::line::{Global, Line};
use crate::speak::{Answer, Session, Styles};
use crate::{Context, Getenv, ShippedToolchain, VERSION};

pub use rack_release::Source as ReleaseSource;

/// Turns the background check off.
const CHECK_VARIABLE: &str = "RACK_SELF_UPDATE_CHECK";
/// The variables any of which says that rack runs in CI.
const CI_VARIABLES: [&str; 7] = ["CI", "GITHUB_ACTIONS", "GITLAB_CI", "BUILDKITE", "JENKINS_URL", "TF_BUILD", "TEAMCITY_VERSION"];

pub(crate) fn in_ci(getenv: Getenv) -> bool {
    CI_VARIABLES.iter().any(|k| getenv(k).is_some_and(|v| !v.is_empty() && v != "false" && v != "0"))
}

/// Whether the user turned the background check off.
pub(crate) fn check_is_off(getenv: Getenv) -> Result<bool> {
    match getenv(CHECK_VARIABLE).filter(|v| !v.is_empty()) {
        None => Ok(false),
        Some(v) if v == "off" => Ok(true),
        Some(v) if v == "on" => Ok(false),
        Some(v) => Err(Error::new(Code::InvalidArgument, format!("{CHECK_VARIABLE} is {v:?}: it is on or off"))),
    }
}

fn current() -> Version {
    Version::parse(VERSION).expect("the build checked rack's version")
}

/// This user's installation of rack.
pub(crate) fn installation(ctx: &Context) -> Result<Installation> {
    let home = (ctx.getenv)("HOME").map(PathBuf::from).filter(|h| h.is_absolute()).ok_or_else(|| Error::new(Code::InvalidArgument, "HOME is not set to an absolute path"))?;
    let running = ctx.program.clone().map_err(|e| Error::new(Code::Io, format!("cannot find the rack that runs: {e}")))?;
    Ok(Installation { dirs: Dirs::from_env(ctx.getenv)?, home, path: (ctx.getenv)("PATH").unwrap_or_default(), running })
}

/// After a command: tells a newer release an earlier check found, and starts a check when one is
/// due. The command's own result stands whatever goes wrong here, and `rack self check` says it.
pub(crate) fn after_command(ctx: &Context, line: &Line, global: &Global, styles: Styles, off: bool) {
    tell_revoked(ctx, line, global, styles);
    let Some(source) = &ctx.releases else { return };
    let looks = !global.offline && !ctx.cancel.is_cancelled() && !matches!(line.command.name.split(' ').next(), Some("run" | "lsp" | "setup" | "self"));
    let setting = Setting { released: true, ci: in_ci(ctx.getenv), off, looks };
    let Ok(rack) = installation(ctx) else { return };
    let (state, now) = (rack.dirs.update_state(), Time::now());
    if ctx.attached.stderr
        && !global.asked.json
        && !global.asked.quiet
        && let Ok(update) = rack.update_command()
        && let Some(newest) = rack_release::note(&state, &source.line, setting, current(), now)
    {
        ctx.err(&format!("{} {}\n", styles.err.paint(Paint::Active, "hint:"), available(newest, &update)));
    }
    if rack_release::start_check(&state, &source.line, setting, now) {
        let _ = (ctx.background)(&rack.dirs.update_log());
    }
}

/// Tells a person that a program they installed was revoked, at most once a day. It needs no network and is no check for a
/// newer rack, so turning that off leaves it.
fn tell_revoked(ctx: &Context, line: &Line, global: &Global, styles: Styles) {
    let reads = ctx.attached.stderr && !global.asked.json && !global.asked.quiet && !in_ci(ctx.getenv);
    // The list says it anyway, and what a program or an editor writes is not to be written into.
    if !reads || line.on(crate::LIST) || ctx.cancel.is_cancelled() || matches!(line.command.name, "run" | "lsp" | "self uninstall") {
        return;
    }
    if let Some(says) = crate::programs::revoked_line(ctx, Time::now()) {
        ctx.err(&format!("{} {says}\n", styles.err.paint(Paint::Doubtful, "warning:")));
    }
}

fn available(newest: Version, update: &str) -> String {
    format!("rack {newest} is available (this is {VERSION}): run `{update}` to update")
}

/// Starts `rack self check --background` as a process of its own: it outlives this one, no signal
/// of this terminal reaches it, it runs at the lowest priority, and it holds nothing of this
/// process's open.
// The process outlives this one on purpose.
#[allow(clippy::zombie_processes)]
pub fn start_background_check(log: &Path) -> std::io::Result<()> {
    use std::os::unix::process::CommandExt;
    let log = std::fs::File::create(log)?;
    let mut c = Command::new(std::env::current_exe()?);
    c.args(["self", "check", "--background"]).current_dir("/").stdin(Stdio::null()).stdout(log.try_clone()?).stderr(log);
    // SAFETY: setsid and setpriority are async-signal-safe and touch only the new process.
    unsafe {
        c.pre_exec(|| {
            libc::setsid();
            libc::setpriority(libc::PRIO_PROCESS, 0, 19);
            Ok(())
        });
    }
    c.spawn().map(|_| ())
}

fn paths(files: &[PathBuf]) -> Vec<String> {
    files.iter().map(|f| f.display().to_string()).collect()
}

pub(crate) fn setup_command(s: &Session) -> Result<Answer> {
    let toolchain = match s.line.one("toolchain") {
        None => SetupToolchain::Shipped(s.ctx.toolchain),
        Some("none") => SetupToolchain::None,
        Some(id) => {
            rack_schema::check_version_string(id).map_err(|e| Error::wrap(Code::InvalidArgument, e, format!("--toolchain {id:?} is neither a toolchain id nor none")))?;
            SetupToolchain::Named(id.into())
        }
    };
    set_up(s, &toolchain, !s.line.on("no-modify-path"))
}

/// The toolchain rack setup installs.
enum SetupToolchain<'a> {
    /// The one this rack ships with, from its archive alone.
    Shipped(ShippedToolchain<'a>),
    /// The one --toolchain names, from the archive the catalog lists.
    Named(String),
    None,
}

fn set_up(s: &Session, toolchain: &SetupToolchain, modify_path: bool) -> Result<Answer> {
    let ctx = s.ctx;
    let rack = installation(ctx)?;
    let id = match toolchain {
        SetupToolchain::Shipped(s) => Some(s.id),
        SetupToolchain::Named(id) => Some(id.as_str()),
        SetupToolchain::None => None,
    };
    // A rack that can reach no registry says so before it changes anything.
    let manager = id.map(|id| s.manager().map(|m| (m, id))).transpose()?;
    let step = s.progress.begin("program");
    let done = rack.setup(VERSION, modify_path, Time::now())?;
    let program = done.program.display().to_string();
    step.done(&program);
    let did = match &done.package {
        Some(p) => format!("rack {VERSION} is set up: it links to the rack {} installed, which `{}` keeps current", p.manager, p.update),
        None => format!("rack {VERSION} is installed"),
    };
    let mut more = vec![];
    if !done.path_edits.is_empty() {
        more.push(format!("{} is first on PATH, in {}", rack.dirs.bin().display(), paths(&done.path_edits).join(", ")));
    }
    if let Some((m, id)) = &manager {
        let store = m.store()?;
        match (toolchain, store.lookup(id)) {
            (SetupToolchain::Shipped(toolchain), Some(Some(installed))) if installed == toolchain.sha256 => m.ensure_whole(ctx.cancel, id, Some(toolchain.sha256))?,
            (SetupToolchain::Shipped(toolchain), _) => {
                m.install_shipped(ctx.cancel, id, toolchain.sha256)?;
            }
            (SetupToolchain::Named(_), Some(_)) => m.ensure_whole(ctx.cancel, id, None)?,
            (SetupToolchain::Named(_), None) => {
                m.install(ctx.cancel, id)?;
            }
            (SetupToolchain::None, _) => {}
        }
        if m.default_toolchain()?.is_none() {
            m.set_default(ctx.cancel, id)?;
        }
        more.push(format!("toolchain {id} is installed, and new projects use toolchain {}", m.default_toolchain()?.unwrap_or_default()));
    }
    if !done.path_edits.is_empty() {
        let line = |f: &str| rack.source_line(&rack.dirs.data.join(f));
        more.push(format!("open a new shell, or run: {}  (fish: {})", line("env"), line("env.fish")));
    }
    let result = J::obj([
        ("version", J::str(VERSION)),
        ("program", J::str(&program)),
        ("manager", J::opt(&done.package.map(|p| p.manager))),
        ("pathEdits", J::strs(&paths(&done.path_edits))),
        ("toolchain", J::opt(&id.map(str::to_string))),
    ]);
    Ok(more.into_iter().fold(Answer::did(result, did).made(vec![program]), Answer::more))
}

pub(crate) fn self_command(s: &Session, sub: &str) -> Result<Answer> {
    match sub {
        "check" => {
            if s.line.on("background") {
                crate::programs::refresh(s.ctx);
            }
            self_check(s.ctx)
        }
        "update" => self_update(s.ctx),
        _ => self_uninstall(s),
    }
}

/// Where this rack's releases are read from, or why nowhere.
fn source<'a>(ctx: &'a Context) -> Result<&'a ReleaseSource> {
    ctx.releases.as_ref().ok_or_else(|| Error::new(Code::InvalidArgument, "this rack was built from source, so it has no release line: build the newer source, or install a release"))
}

fn self_check(ctx: &Context) -> Result<Answer> {
    let source = source(ctx)?;
    let rack = installation(ctx)?;
    let update = rack.update_command()?;
    let newest = rack_release::check(&rack.dirs.update_state(), &source.bounded(), ctx.cancel, Time::now())?.map(|r| r.version);
    let newer = newest.filter(|v| rack_release::newer(*v, current()));
    let text = match (newer, newest) {
        (Some(v), _) => available(v, &update),
        (None, Some(_)) => format!("rack {VERSION} is the newest on the {} channel", source.line.channel),
        (None, None) => format!("no rack release is published on the {} channel at {} yet", source.line.channel, source.line.registry),
    };
    let result = J::obj([
        ("version", J::str(VERSION)),
        ("newest", J::opt(&newest.map(|v| v.to_string()))),
        ("update", J::opt(&newer.map(|_| update))),
    ]);
    Ok(Answer::shows(result, format!("{text}\n")))
}

fn self_update(ctx: &Context) -> Result<Answer> {
    let source = source(ctx)?;
    let done = installation(ctx)?.update(source, current(), ctx.cancel, Time::now())?;
    let text = if done.from == done.to { format!("rack {} is the newest on the {} channel", done.to, source.line.channel) } else { format!("rack {} is installed (it was {})", done.to, done.from) };
    Ok(Answer::did(J::obj([("from", J::str(done.from.to_string())), ("to", J::str(done.to.to_string()))]), text))
}

/// The names of the installed programs, which go with rack's data folder. One that cannot be read is no reason to keep rack.
fn programs_of(rack: &Installation) -> Vec<String> {
    rack_programs::Programs::new(&rack.dirs).all().unwrap_or_default().into_iter().map(|p| p.name).collect()
}

fn self_uninstall(s: &Session) -> Result<Answer> {
    let rack = installation(s.ctx)?;
    if !s.line.on("yes") {
        let d = &rack.dirs;
        let package = rack.package()?;
        let programs = programs_of(&rack);
        let programs = if programs.is_empty() { String::new() } else { format!(", and the installed programs {}", programs.join(", ")) };
        let holds = if package.is_some() { "its toolchains, cache and settings" } else { "rack, its toolchains, cache and settings" };
        let left = package.map_or_else(String::new, |p| format!("; the rack {} installed stays until `{}`", p.manager, p.uninstall));
        let left = format!("{left}. Copies of files that you edited by hand stay");
        let all = format!("{}, {} and {} with everything in them ({holds}{programs}), and the lines rack setup added to your shell's startup files{left}", d.data.display(), d.cache.display(), d.config.display());
        if s.asks() {
            s.progress.note(format!("this removes {all}"));
        }
        let keep = Choice { value: "keep".into(), what: "remove nothing".into() };
        match s.confirm("what to do", keep, Choice { value: "remove".into(), what: "remove all of it".into() })? {
            Some(true) => s.answered("yes", ""),
            Some(false) => return Err(Error::new(Code::Cancelled, "nothing is removed")),
            None => return Err(Error::new(Code::InvalidArgument, format!("`rack self uninstall --yes` removes {all}")).hint("give --yes to remove it")),
        }
    }
    let programs = programs_of(&rack);
    let done = rack.uninstall()?;
    let did = match (&done.package, done.removed.is_empty()) {
        (_, true) => "rack keeps nothing here",
        (None, _) => "removed rack and what it kept",
        (Some(_), _) => "removed what rack kept",
    };
    let next = done.package.map(|p| p.uninstall);
    let result = J::obj([("removed", J::strs(&done.removed)), ("programs", J::strs(&programs)), ("left", J::strs(&done.left.iter().map(|(p, _)| p.display().to_string()).collect::<Vec<_>>())), ("uninstall", J::opt(&next))]);
    let answer = done.removed.iter().fold(Answer::did(result, did), |a, r| a.more(r.clone()));
    let answer = if programs.is_empty() { answer } else { answer.more(format!("the installed programs {} went with it", programs.join(", "))) };
    let answer = done.left.iter().fold(answer, |a, (path, why)| a.more(format!("left {}: {why}", path.display())));
    Ok(match next {
        Some(command) => answer.more(format!("rack itself is still installed: remove it with `{command}`")),
        None => answer,
    })
}
