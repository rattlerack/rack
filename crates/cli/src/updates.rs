//! rack setup, rack self check, update and uninstall, and what every command does for them: the
//! daily background check for a newer release, and the note that tells it.

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use rack_failure::{Code, Error, Result};
use rack_release::{Installation, Setting, Version};
use rack_schema::Time;
use rack_sdk::Dirs;

use crate::json::J;
use crate::{Context, Getenv, Invocation, SELF_USAGE, SETUP_USAGE, ShippedSdk, VERSION, split_command};

pub use rack_release::Source as ReleaseSource;

/// Turns the background check off.
const CHECK_VARIABLE: &str = "RACK_SELF_UPDATE_CHECK";
/// The variables any of which says that rack runs in CI.
const CI_VARIABLES: [&str; 7] = ["CI", "GITHUB_ACTIONS", "GITLAB_CI", "BUILDKITE", "JENKINS_URL", "TF_BUILD", "TEAMCITY_VERSION"];

fn in_ci(getenv: Getenv) -> bool {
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
pub(crate) fn after_command(ctx: &Context, inv: &Invocation, off: bool) {
    let Some(source) = &ctx.releases else { return };
    let looks = !inv.offline && !ctx.cancel.is_cancelled() && !matches!(inv.words[0].as_str(), "run" | "setup" | "self");
    let setting = Setting { released: true, ci: in_ci(ctx.getenv), off, looks };
    let Ok(rack) = installation(ctx) else { return };
    let (state, now) = (rack.dirs.update_state(), Time::now());
    if ctx.terminal
        && let Ok(update) = rack.update_command()
        && let Some(newest) = rack_release::note(&state, &source.line, setting, current(), now)
    {
        ctx.err(&format!("rack: {}\n", available(newest, &update)));
    }
    if rack_release::start_check(&state, &source.line, setting, now) {
        let _ = (ctx.background)(&rack.dirs.update_log());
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

pub(crate) fn setup_command(ctx: &Context, inv: &Invocation) -> i32 {
    let parsed = split_command(&inv.words[1..], &["--sdk"], &["--no-modify-path"]).and_then(|cl| {
        if inv.offline {
            return Err(Error::new(Code::InvalidArgument, "--offline is not allowed with setup"));
        }
        if !cl.args.is_empty() {
            return Err(Error::new(Code::InvalidArgument, "setup takes options only"));
        }
        let sdk = match cl.values.get("--sdk").map(String::as_str) {
            None => SetupSdk::Shipped(ctx.sdk),
            Some("none") => SetupSdk::None,
            Some(id) => {
                rack_schema::check_version_string(id).map_err(|e| Error::wrap(Code::InvalidArgument, e, format!("--sdk {id:?} is neither an SDK id nor none")))?;
                SetupSdk::Named(id.into())
            }
        };
        Ok((sdk, !cl.set.contains("--no-modify-path")))
    });
    let (sdk, modify_path) = match parsed {
        Ok(p) => p,
        Err(e) => return ctx.fail(inv.json, &e, SETUP_USAGE),
    };
    match set_up(ctx, inv.json, &sdk, modify_path) {
        Ok((result, text)) => ctx.succeed(inv.json, result, &text),
        Err(e) => ctx.fail(inv.json, &e, ""),
    }
}

/// The SDK rack setup installs.
enum SetupSdk<'a> {
    /// The one this rack ships with, from its archive alone.
    Shipped(ShippedSdk<'a>),
    /// The one --sdk names, from the archive the catalog lists.
    Named(String),
    None,
}

fn set_up(ctx: &Context, json: bool, sdk: &SetupSdk, modify_path: bool) -> Result<(J, String)> {
    let rack = installation(ctx)?;
    let id = match sdk {
        SetupSdk::Shipped(s) => Some(s.id),
        SetupSdk::Named(id) => Some(id.as_str()),
        SetupSdk::None => None,
    };
    // A rack that can reach no registry says so before it changes anything.
    let manager = id.map(|id| ctx.manager(json).map(|m| (m, id))).transpose()?;
    let done = rack.setup(VERSION, modify_path, Time::now())?;
    let program = done.program.display().to_string();
    let mut text = match &done.package {
        Some(p) => format!("rack {VERSION} is set up: {program} links to the rack {} installed, which `{}` keeps current\n", p.manager, p.update),
        None => format!("rack {VERSION} is installed at {program}\n"),
    };
    if !done.path_edits.is_empty() {
        text.push_str(&format!("put {} first on PATH, in {}\n", rack.dirs.bin().display(), paths(&done.path_edits).join(", ")));
    }
    if let Some((m, id)) = &manager {
        let store = m.store()?;
        match (sdk, store.lookup(id)) {
            (SetupSdk::Shipped(s), installed) if installed != Some(s.sha256) => {
                m.install_shipped(ctx.cancel, id, s.sha256)?;
            }
            (SetupSdk::Named(_), None) => {
                m.install(ctx.cancel, id)?;
            }
            _ => {}
        }
        if m.default_sdk()?.is_none() {
            m.set_default(ctx.cancel, id)?;
        }
        text.push_str(&format!("SDK {id} is installed, and new projects use SDK {}\n", m.default_sdk()?.unwrap_or_default()));
    }
    if !done.path_edits.is_empty() {
        let line = |f: &str| rack.source_line(&rack.dirs.data.join(f));
        text.push_str(&format!("open a new shell, or run: {}  (fish: {})\n", line("env"), line("env.fish")));
    }
    let result = J::obj([
        ("version", J::str(VERSION)),
        ("program", J::str(&program)),
        ("manager", J::opt(&done.package.map(|p| p.manager))),
        ("pathEdits", J::strs(&paths(&done.path_edits))),
        ("sdk", J::opt(&id.map(str::to_string))),
    ]);
    Ok((result, text))
}

pub(crate) fn self_command(ctx: &Context, inv: &Invocation) -> i32 {
    let usage = |message: String| ctx.fail(inv.json, &Error::new(Code::InvalidArgument, message), SELF_USAGE);
    let Some(sub) = inv.words.get(1).map(String::as_str) else {
        return usage("self needs a subcommand".into());
    };
    let flags: &[&str] = match sub {
        "check" => &["--background"],
        "update" => &[],
        "uninstall" => &["--yes"],
        _ => return usage(format!("unknown self subcommand {}", rack_publish::go_quote(sub))),
    };
    let line = match split_command(&inv.words[2..], &[], flags) {
        Ok(l) => l,
        Err(e) => return ctx.fail(inv.json, &e, SELF_USAGE),
    };
    if !line.args.is_empty() {
        return usage(format!("self {sub} takes no arguments"));
    }
    if inv.offline {
        return usage(format!("--offline is not allowed with self {sub}"));
    }
    let done = match sub {
        "check" => self_check(ctx),
        "update" => self_update(ctx),
        _ => self_uninstall(ctx, line.set.contains("--yes")),
    };
    match done {
        Ok((result, text)) => ctx.succeed(inv.json, result, &text),
        Err(e) => ctx.fail(inv.json, &e, ""),
    }
}

/// Where this rack's releases are read from, or why nowhere.
fn source<'a>(ctx: &'a Context) -> Result<&'a ReleaseSource> {
    ctx.releases.as_ref().ok_or_else(|| Error::new(Code::InvalidArgument, "this rack was built from source, so it has no release line: build the newer source, or install a release"))
}

fn self_check(ctx: &Context) -> Result<(J, String)> {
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
    Ok((result, format!("{text}\n")))
}

fn self_update(ctx: &Context) -> Result<(J, String)> {
    let source = source(ctx)?;
    let done = installation(ctx)?.update(source, current(), ctx.cancel, Time::now())?;
    let text = if done.from == done.to { format!("rack {} is the newest on the {} channel\n", done.to, source.line.channel) } else { format!("rack {} is installed (it was {})\n", done.to, done.from) };
    Ok((J::obj([("from", J::str(done.from.to_string())), ("to", J::str(done.to.to_string()))]), text))
}

fn self_uninstall(ctx: &Context, yes: bool) -> Result<(J, String)> {
    let rack = installation(ctx)?;
    if !yes {
        let d = &rack.dirs;
        return Err(Error::new(
            Code::InvalidArgument,
            format!("`rack self uninstall --yes` removes {}, {} and {} with everything in them (rack, its SDKs, cache and settings), and the lines rack setup added to your shell's startup files", d.data.display(), d.cache.display(), d.config.display()),
        ));
    }
    let removed = rack.uninstall()?;
    let text = if removed.is_empty() { "rack keeps nothing here\n".into() } else { removed.iter().map(|r| format!("removed {r}\n")).collect() };
    Ok((J::obj([("removed", J::strs(&removed))]), text))
}
