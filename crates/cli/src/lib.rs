//! The rack command: the RattleRack consumer and publisher CLI (specification section 8). [`run`]
//! executes one invocation and returns its exit status; the executable is a thin wrapper around
//! it.

use std::ffi::OsString;
use std::io::Write;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use rack_failure::{Code, Error, Result};
use rack_progress::Progress;
use rack_toolchain::Manager;
use rack_terminal::{Choice, Paint};
use rack_transport::Cancel;
use rack_trust::Root;

mod browse;
mod commands;
mod discover;
mod failures;
pub mod json;
mod line;
mod programs;
mod project;
mod registry;
pub mod signals;
mod speak;
mod system;
mod updates;

use json::J;
use line::{Asks, Global, parse};
use speak::{Answer, Ended, Session};
pub use browse::{Unshown, browse};
pub use updates::{ReleaseSource, start_background_check};

/// Where a command writes: stdout or stderr, shared with what reports progress.
pub type Out = Arc<Mutex<dyn Write + Send>>;

/// Reads the environment: a variable's value, if it is set.
pub type Getenv<'a> = &'a dyn Fn(&str) -> Option<OsString>;

/// Makes the toolchain manager a command runs with, from the environment, reporting its progress; tests
/// give one of their own.
pub type Environment<'a> = &'a dyn Fn(Getenv, &Progress) -> Result<Manager>;

/// Makes the sandbox the project and registry commands build in; tests give one that refuses,
/// as an unsupported host does, or one that plays a script.
pub type SandboxMaker<'a> = &'a (dyn Fn() -> Result<Box<dyn rack_bazel::Confine>> + Sync);

/// Which of a command's streams are terminals.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Attached {
    pub stdin: bool,
    pub stdout: bool,
    pub stderr: bool,
    /// Another job of the shell has the terminal.
    pub background: bool,
}

impl Attached {
    /// This process's.
    pub fn now() -> Attached {
        use std::io::IsTerminal;
        Attached {
            stdin: std::io::stdin().is_terminal(),
            stdout: std::io::stdout().is_terminal(),
            stderr: std::io::stderr().is_terminal(),
            background: rack_terminal::in_background(),
        }
    }
}

/// What one invocation runs with.
pub struct Context<'a> {
    pub stdout: Out,
    pub stderr: Out,
    pub getenv: Getenv<'a>,
    pub environment: Environment<'a>,
    pub sandbox: SandboxMaker<'a>,
    pub cancel: &'a Cancel,
    /// The folder the commands that work on a project, or make one, work in.
    pub cwd: std::result::Result<PathBuf, String>,
    /// The executable of the rack that runs.
    pub program: std::result::Result<PathBuf, String>,
    /// Where this rack's own releases are read from; `None` for a rack built from source.
    pub releases: Option<ReleaseSource>,
    /// The toolchain rack setup installs: [`toolchain`] but in a test, whose registry publishes a synthetic one.
    pub toolchain: ShippedToolchain<'a>,
    pub attached: Attached,
    /// Starts `rack self check --background`, detached, writing to the log it is given.
    pub background: &'a dyn Fn(&std::path::Path) -> std::io::Result<()>,
    /// Shows a page, a file on this machine, in the user's browser.
    pub browse: &'a dyn Fn(&std::path::Path) -> std::result::Result<(), Unshown>,
}

/// The registry trust root this build embeds (section 7.4, S02), set when it is built: the
/// registry's HTTPS origin, its UUID, and its Ed25519 public key as standard base64 of the raw 32
/// bytes; and whether it asks for a second person's review of each release, `required` or
/// `optional`. Nothing a project or a catalog says can change them.
const REGISTRY_ORIGIN: Option<&str> = option_env!("RACK_REGISTRY_ORIGIN");
const REGISTRY_ID: Option<&str> = option_env!("RACK_REGISTRY_ID");
const REGISTRY_KEY: Option<&str> = option_env!("RACK_REGISTRY_KEY");
const REGISTRY_REVIEW: Option<&str> = option_env!("RACK_REGISTRY_REVIEW");
/// The HTTPS origin that serves the toolchains the registry lists, set when this rack is built, as the trust root is.
const TOOLCHAIN_ORIGIN: Option<&str> = option_env!("RACK_TOOLCHAIN_ORIGIN");

/// This rack's version: the one its commit was given, which version.txt and the workspace's Cargo.toml hold.
pub const VERSION: &str = env!("CARGO_PKG_VERSION");
/// The commit a released rack was built from, in full, set when it is built (build.rs checks it). A rack built from source has none.
const COMMIT: Option<&str> = option_env!("RACK_COMMIT");

/// A published toolchain, by its id and its archive's SHA-256.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ShippedToolchain<'a> {
    pub id: &'a str,
    pub sha256: &'a str,
}

/// The toolchain this rack ships with, which rack setup installs: the published archive toolchain.txt names.
/// That is Linux's archive in a rack for every platform, as in a lock: it is compared with the catalog's
/// record, and the file for another platform is then the one that the signed platform list gives.
pub const TOOLCHAIN: ShippedToolchain<'static> = ShippedToolchain { id: env!("RACK_TOOLCHAIN_ID"), sha256: env!("RACK_TOOLCHAIN_SHA256") };

impl Context<'_> {
    fn write(to: &Out, text: &str) -> std::io::Result<()> {
        let mut w = to.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        w.write_all(text.as_bytes()).and_then(|()| w.flush())
    }

    pub(crate) fn out(&self, text: &str) -> std::io::Result<()> {
        Context::write(&self.stdout, text)
    }

    /// Writes to stderr. One that cannot be written has nobody to be told on.
    pub(crate) fn err(&self, text: &str) {
        let _ = Context::write(&self.stderr, text);
    }

    pub(crate) fn cwd(&self) -> Result<PathBuf> {
        match &self.cwd {
            Ok(p) => Ok(p.clone()),
            Err(e) => Err(Error::new(Code::Io, format!("cannot find the current folder: {e}"))),
        }
    }
}

/// Whether `args` ask for a command that runs something in the sandbox, and not for its help. rack lsp itself runs nothing
/// there, and has no scope: those that it starts for AnTT and for types, each with a flag of its own, do.
pub fn confines(args: &[String]) -> bool {
    matches!(parse(args).asks, Ok(Asks::Run(line)) if line.command.confines && !line.on(LIST) || line.on(ANTT) || line.on(TYPES))
}

/// Executes one rack invocation and returns its exit status.
pub fn run(ctx: &Context, args: &[String]) -> i32 {
    let parsed = parse(args);
    let global = parsed.global;
    if global.asked.json {
        signals::answer_on(Some(ctx.stdout.clone()));
    }
    let status = invoked(ctx, &global, parsed.command, parsed.asks);
    signals::answer_on(None);
    status
}

fn invoked(ctx: &Context, global: &Global, command: Option<&'static commands::Command>, asks: Result<Asks>) -> i32 {
    let styles = speak::styles(ctx, global);
    // A line that cannot be read is told how the command is used.
    let refused = |e: Error| {
        let e = match (command, e.hinted()) {
            (Some(c), None) => e.hint(format!("usage: {}", c.usage())),
            (None, None) => e.hint("`rack --help` lists the commands and flags"),
            _ => e,
        };
        speak::fail(ctx, global, styles, &e, false)
    };
    let shown = |result: J, text: String| {
        let written = if global.asked.json { speak::record(&ctx.stdout, &speak::answered(result)) } else { ctx.out(&text) };
        speak::wrote(ctx, styles, written, 0)
    };
    let mut line = match asks {
        Ok(Asks::Run(line)) => line,
        Ok(Asks::Version) => return shown(J::obj([("version", J::str(VERSION)), ("commit", J::opt(&COMMIT.map(String::from)))]), format!("rack {VERSION}\n")),
        Ok(Asks::Help(topic)) => return shown(topic.json(), topic.text()),
        Err(e) => return refused(e),
    };
    let given = global.input.as_ref().map_or(Ok(()), |from| read_input(from).and_then(|data| line.take(&data)));
    let form = match given.and_then(|()| speak::conflict(ctx, global)) {
        Ok(form) => form,
        Err(e) => return refused(e),
    };
    let check_off = match updates::check_is_off(ctx.getenv) {
        Ok(off) => off,
        Err(e) => return speak::fail(ctx, global, styles, &e, false),
    };
    let session = Session::new(ctx, &line, global, form);
    let ended = dispatch(&session);
    let status = session.end(ended);
    updates::after_command(ctx, &line, global, styles, check_off);
    status
}

/// Reads what `--input` names.
fn read_input(from: &str) -> Result<Vec<u8>> {
    use std::io::Read;
    let mut data = Vec::new();
    let read = if from == "-" { std::io::stdin().lock().read_to_end(&mut data) } else { std::fs::File::open(from).and_then(|mut f| f.read_to_end(&mut data)) };
    read.map_err(|e| Error::wrap(Code::InvalidArgument, e, format!("--input {from} cannot be read")))?;
    Ok(data)
}

/// The flag of rack install that only lists, and so needs nothing of what an install does.
pub(crate) const LIST: &str = "list";

/// The flag with which rack lsp starts AnTT's server for a project.
const ANTT: &str = "antt";
/// The one with which it starts the toolchain's rattle-names for the crate of the current folder.
const TYPES: &str = "types";

/// Serves an editor on stdin and stdout, and returns the status to exit with, as the protocol has it.
fn lsp(s: &Session) -> Result<i32> {
    let ctx = s.ctx;
    if ctx.attached.stdin {
        return Err(Error::new(Code::InvalidArgument, "rack lsp speaks with an editor, not with a person at a terminal").hint("have your editor start `rack lsp`; here, `rack check` says the same"));
    }
    let m = s.manager()?;
    let stdin = std::io::BufReader::new(std::io::stdin());
    if s.line.on(ANTT) {
        return rack_lsp::session::serve(&project::workflow_env(ctx, m)?, &ctx.cwd()?, stdin, std::io::stdout()).map(|()| 0);
    }
    if s.line.on(TYPES) {
        let e = rack_workflow::Env { lock_wait: rack_lsp::typing::confined::WAIT, ..project::workflow_env(ctx, m)? };
        return rack_lsp::typing::confined::serve(&e, &ctx.cwd()?, s.line.one("bin"), stdin, std::io::stdout());
    }
    let program = ctx.program.clone().map_err(|e| Error::new(Code::Io, format!("cannot find the rack that runs: {e}")))?;
    let cancel = ctx.cancel.clone();
    let setup = rack_lsp::Setup { program, version: VERSION, installs: m.dirs.installs(), stores: rack_lsp::Stores { cache: m.cache(), toolchains: m.dirs.toolchains(), homes: m.dirs.homes() }, stop: Box::new(move || cancel.is_cancelled()) };
    let ended_well = rack_lsp::serve(setup, stdin, std::io::stdout()).map_err(|e| Error::wrap(Code::Io, e, "cannot speak with the editor"))?;
    Ok(if ended_well { 0 } else { 1 })
}

fn dispatch(s: &Session) -> Result<Ended> {
    match s.line.command.name {
        "lsp" => lsp(s).map(Ended::Program),
        "run" => project::run(s).map(Ended::Program),
        "install" => programs::install(s).map(|came| match came {
            programs::Came::To(answer) => Ended::from(*answer),
            programs::Came::Told(status) => Ended::Program(status),
        }),
        name => match name.split_once(' ') {
            Some(("toolchain", sub)) => toolchain_command(s, sub),
            Some(("registry", sub)) => registry::registry_command(s, sub),
            Some(("self", sub)) => updates::self_command(s, sub),
            Some(("can", "list")) => project::can_list(s),
            Some(("can", _)) => project::can_prepare(s),
            Some(("proofs", sub)) => project::proofs(s, sub),
            Some(("cache", "list")) => project::cache_list(s),
            Some(_) => project::cache_prune(s),
            None => match name {
                "init" => project::init(s),
                "skills" => project::skills(s),
                "trace" => project::trace(s),
                "uninstall" => programs::uninstall(s),
                "setup" => updates::setup_command(s),
                "doctor" => doctor(s),
                "search" => discover::search(s),
                "info" => discover::info(s),
                _ => project::project_command(s),
            },
        }
        .map(Ended::from),
    }
}

/// The installed toolchains to choose from, but the default when it may not be chosen.
fn installed(m: &Manager, but_default: bool) -> Result<Vec<Choice>> {
    let (store, default) = (m.store()?, m.default_toolchain()?);
    let is_default = |id: &str| default.as_deref() == Some(id);
    Ok(store
        .installed
        .iter()
        .rev()
        .filter(|s| !but_default || !is_default(&s.id))
        .map(|s| Choice { value: s.id.clone(), what: if is_default(&s.id) { "the default toolchain".into() } else { "installed".into() } })
        .collect())
}

fn toolchain_command(s: &Session, sub: &str) -> Result<Answer> {
    let ctx = s.ctx;
    const NONE: &str = "no toolchain is installed: run `rack toolchain install`";
    match sub {
        "list" => s.manager()?.list(ctx.cancel, s.global.offline).map(|res| Answer::shows(list_json(&res), list_text(&res, s))),
        "install" => {
            let id = s.choose("id", "a toolchain to install", false, "every toolchain the catalog lists is installed", || {
                let m = s.manager()?;
                let have = m.store()?;
                let mut toolchains: Vec<Choice> = m
                    .catalog(ctx.cancel, false)?
                    .parsed
                    .toolchains
                    .iter()
                    .filter(|r| r.status == rack_schema::Status::Active && have.lookup(&r.id).is_none())
                    .map(|r| Choice { value: r.id.clone(), what: format!("{:.1} GB to download", r.archive.size_bytes as f64 / 1e9) })
                    .collect();
                toolchains.reverse();
                Ok(toolchains)
            })?;
            let res = s.manager()?.install(ctx.cancel, &id)?;
            Ok(Answer::did(J::obj([("id", J::str(&res.id)), ("sha256", J::str(&res.sha256)), ("installed", J::Bool(res.installed))]), format!("installed toolchain {}", res.id)).digest(s, &res.sha256))
        }
        "default" => {
            let none = match s.manager().and_then(|m| installed(m, false)) {
                Ok(all) if !all.is_empty() => "no toolchain but the default is installed: run `rack toolchain install` for another",
                _ => NONE,
            };
            let id = s.choose("id", "the default toolchain", false, none, || installed(s.manager()?, true))?;
            let res = s.manager()?.set_default(ctx.cancel, &id)?;
            Ok(Answer::did(J::obj([("id", J::str(&res.id))]), format!("toolchain {} is the default for new projects", res.id)))
        }
        "use" => {
            let id = s.choose("id", "the project's toolchain", false, NONE, || installed(s.manager()?, false))?;
            let env = project::workflow_env(ctx, s.manager()?)?;
            let res = rack_workflow::use_toolchain(&env, &ctx.cwd()?, &id)?;
            let result = J::obj([("id", J::str(&res.id)), ("lockStale", J::Bool(res.lock_stale)), ("skillsStale", J::Bool(res.skills_stale))]);
            let a = project::stale_note(Answer::did(result, format!("the project now uses toolchain {}", res.id)), res.lock_stale);
            Ok(if res.skills_stale { a.more("the skills for an AI agent are another toolchain's now: run `rack skills`") } else { a })
        }
        _ => {
            let id = s.choose("id", "a toolchain to remove", false, "no toolchain but the default is installed", || installed(s.manager()?, true))?;
            let res = s.manager()?.remove(ctx.cancel, &id)?;
            let did = if res.removed { format!("removed toolchain {}", res.id) } else { format!("toolchain {} is not installed", res.id) };
            Ok(Answer::did(J::obj([("id", J::str(&res.id)), ("removed", J::Bool(res.removed))]), did))
        }
    }
}

impl Answer {
    /// The answer with a digest in its summary, where the user asked for more.
    fn digest(self, s: &Session, sha256: &str) -> Answer {
        if s.verbose() { self.more(format!("sha256 {sha256}")) } else { self }
    }
}

fn list_json(res: &rack_toolchain::ListResult) -> J {
    let installed = J::Arr(
        res.installed
            .iter()
            .map(|s| J::obj([("id", J::str(&s.id)), ("target", J::str(&s.target)), ("status", J::str(&s.status)), ("default", J::Bool(s.default)), ("sha256", J::str(&s.sha256))]))
            .collect(),
    );
    let mut members = vec![("installed".to_string(), installed)];
    if let Some(available) = &res.available {
        members.push(("available".into(), J::Arr(available.iter().map(|a| J::obj([("id", J::str(&a.id)), ("status", J::str(&a.status))])).collect())));
    }
    members.push(("catalogSequence".into(), J::Int(res.catalog_sequence)));
    J::Obj(members)
}

fn list_text(res: &rack_toolchain::ListResult, s: &Session) -> String {
    let mut b = String::new();
    if res.installed.is_empty() {
        b.push_str("no toolchain is installed\n");
    }
    for toolchain in &res.installed {
        let mark = if toolchain.default { "*" } else { " " };
        let more = if s.verbose() { format!("  {}  {}", toolchain.target, toolchain.sha256) } else { String::new() };
        b.push_str(&format!("{mark} {}  {}{more}\n", s.styles.out.paint(Paint::Name, &toolchain.id), toolchain.status));
    }
    if !s.global.offline {
        b.push_str(&available_text(res));
    } else {
        b.push_str(&format!("statuses from cached catalog {}; offline, rack cannot learn of later revocations\n", res.catalog_sequence));
    }
    b
}

/// The catalog's toolchains that are out for this computer's platform: there may be none yet.
fn available_text(res: &rack_toolchain::ListResult) -> String {
    let available: Vec<String> = res.available.iter().flatten().map(|a| format!("{} ({})", a.id, a.status)).collect();
    if available.is_empty() {
        return format!("catalog {} lists no toolchain for this computer\n", res.catalog_sequence);
    }
    format!("catalog {} lists: {}\n", res.catalog_sequence, available.join(", "))
}

fn doctor(s: &Session) -> Result<Answer> {
    let (ctx, m) = (s.ctx, s.manager()?);
    let mut r = m.doctor(ctx.cancel);
    match updates::installation(ctx) {
        Ok(i) => r.checks.extend(i.checks(ctx.releases.as_ref(), rack_schema::Time::now())),
        Err(e) => r.checks.push(rack_toolchain::Check { name: "setup".into(), status: rack_toolchain::FAIL.into(), message: e.to_string() }),
    }
    r.checks.push(programs::checked(ctx, m));
    let failed = r.failed();
    let mut text = String::new();
    for c in &r.checks {
        let paint = match c.status.as_str() {
            rack_toolchain::PASS => Paint::Good,
            rack_toolchain::WARNING => Paint::Doubtful,
            rack_toolchain::FAIL => Paint::Bad,
            _ => Paint::Aside,
        };
        text.push_str(&format!("{:<14} {}{} {}\n", c.name, s.styles.out.paint(paint, &c.status), " ".repeat(11usize.saturating_sub(c.status.len())), c.message));
    }
    text.push_str("\nRattle is experimental research software: a proof rack reports is checked by that\nresearch toolchain under the trust assumptions its proof report states, not a\nproduction-safety guarantee.\n");
    if failed.is_empty() {
        let report = J::obj([
            ("host", J::obj([("os", J::str(&r.host.os)), ("arch", J::str(&r.host.arch))])),
            ("toolchain", J::opt(&r.toolchain)),
            ("checks", J::Arr(r.checks.iter().map(|c| J::obj([("name", J::str(&c.name)), ("status", J::str(&c.status)), ("message", J::str(&c.message))])).collect())),
        ]);
        return Ok(Answer::shows(report, text));
    }
    let names: Vec<&str> = failed.iter().map(|c| c.name.as_str()).collect();
    let mut e = Error::new(Code::UnsupportedHost, format!("host checks failed: {}", names.join(", ")));
    if s.global.asked.json {
        for c in &failed {
            e = e.with(c.name.clone(), c.message.clone());
        }
    } else {
        // The report is what was asked for, failed checks and all.
        let _ = ctx.out(&text);
    }
    Err(e)
}

/// The trust root this build embeds.
pub fn trust_root() -> Result<Root> {
    let (origin, id, key, review) = (REGISTRY_ORIGIN.unwrap_or(""), REGISTRY_ID.unwrap_or(""), REGISTRY_KEY.unwrap_or(""), REGISTRY_REVIEW.unwrap_or(""));
    if origin.is_empty() && id.is_empty() && key.is_empty() && review.is_empty() {
        return Err(Error::new(Code::Signature, "this rack build embeds no registry trust root: use a released rack"));
    }
    let key: [u8; 32] = rack_schema::base64::decode_canonical(key)
        .and_then(|k| k.try_into().ok())
        .ok_or_else(|| Error::new(Code::Signature, "this rack build's embedded registry key is not a base64 Ed25519 public key"))?;
    let review = rack_schema::ReviewPolicy::of(review)
        .ok_or_else(|| Error::new(Code::Signature, format!("this rack build's embedded trust root says its registry's review is {review:?}, neither required nor optional")))?;
    let root = Root { origin: origin.into(), registry_id: id.into(), public_key: key, review };
    root.validate().map_err(|e| Error::new(Code::Signature, format!("this rack build's embedded trust root is invalid: {e}")))?;
    Ok(root)
}

/// The manager of this user, with the trust root this build embeds.
pub fn system_manager(getenv: Getenv, progress: &Progress) -> Result<Manager> {
    let dirs = rack_toolchain::Dirs::from_env(getenv)?;
    manager(trust_root()?, TOOLCHAIN_ORIGIN.unwrap_or(""), dirs, progress)
}

/// The manager of a user's folders with a trust root. The catalog and the cans are fetched from the registry's own host and
/// the toolchains from GitHub, whichever release registry this rack's own releases come from. `toolchains` is the origin of
/// the addresses that the catalog itself gives of them.
fn manager(root: Root, toolchains: &str, dirs: rack_toolchain::Dirs, progress: &Progress) -> Result<Manager> {
    let host = |what: &str, origin: &str| rack_schema::parse_https_url(origin).map(|u| u.hostname().to_string()).map_err(|e| Error::new(Code::Signature, format!("this rack build's embedded {what} origin is invalid: {e}")));
    let (origin, toolchains) = (host("registry", &root.origin)?, host("toolchain", toolchains)?);
    Ok(Manager {
        dirs,
        catalog_policy: rack_transport::catalog_policy(&[&origin]),
        archive_policy: rack_transport::archive_policy(&[&origin]),
        toolchain_policy: rack_transport::archive_policy(rack_schema::DOWNLOAD_HOSTS),
        recorded_policy: rack_transport::archive_policy(&[&toolchains]),
        root,
        host: rack_toolchain::Host::system(),
        now: None,
        lock_wait: rack_toolchain::DEFAULT_LOCK_WAIT,
        progress: progress.clone(),
        told_old: Default::default(),
    })
}

#[cfg(test)]
mod cli_test;

#[cfg(test)]
mod notice_test;
