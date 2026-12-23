//! The rack command: the RattleRack consumer and publisher CLI (specification section 8). [`run`]
//! executes one invocation and returns its exit status; the executable is a thin wrapper around
//! it.

use std::ffi::OsString;
use std::io::Write;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use rack_failure::{Code, Error, Result};
use rack_sdk::Manager;
use rack_transport::Cancel;
use rack_trust::Root;

mod discover;
mod failures;
pub mod json;
mod project;
mod registry;
mod updates;
mod usage;

use json::J;
pub use updates::{ReleaseSource, start_background_check};
pub use usage::*;

/// Where a command writes: stdout or stderr, shared with what reports progress.
pub type Out = Arc<Mutex<dyn Write + Send>>;

/// Reads the environment: a variable's value, if it is set.
pub type Getenv<'a> = &'a dyn Fn(&str) -> Option<OsString>;

/// Makes the SDK manager a command runs with, from the environment, reporting progress on
/// stderr; tests give one of their own.
pub type Environment<'a> = &'a dyn Fn(Getenv, &Out, bool) -> Result<Manager>;

/// Makes the sandbox the project and registry commands build in; tests give one that refuses,
/// as an unsupported host does.
pub type SandboxMaker<'a> = &'a (dyn Fn() -> Result<rack_bazel::Sandbox> + Sync);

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
    /// The SDK rack setup installs: [`SDK`] but in a test, whose registry publishes a synthetic one.
    pub sdk: ShippedSdk<'a>,
    /// Whether stderr is a terminal: a newer release is told to a person, not to a script.
    pub terminal: bool,
    /// Starts `rack self check --background`, detached, writing to the log it is given.
    pub background: &'a dyn Fn(&std::path::Path) -> std::io::Result<()>,
}

pub const EXIT_OK: i32 = 0;

/// The registry trust root this build embeds (section 7.4, S02), set when it is built: the
/// registry's HTTPS origin, its UUID, and its Ed25519 public key as standard base64 of the raw 32
/// bytes; and whether it asks for a second person's review of each release, `required` or
/// `optional`. Nothing a project or a catalog says can change them.
const REGISTRY_ORIGIN: Option<&str> = option_env!("RACK_REGISTRY_ORIGIN");
const REGISTRY_ID: Option<&str> = option_env!("RACK_REGISTRY_ID");
const REGISTRY_KEY: Option<&str> = option_env!("RACK_REGISTRY_KEY");
const REGISTRY_REVIEW: Option<&str> = option_env!("RACK_REGISTRY_REVIEW");

/// This rack's version: the one its commit was given, which version.txt and the workspace's Cargo.toml hold.
pub const VERSION: &str = env!("CARGO_PKG_VERSION");

/// A published SDK, by its id and its archive's SHA-256.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ShippedSdk<'a> {
    pub id: &'a str,
    pub sha256: &'a str,
}

/// The SDK this rack ships with, which rack setup installs: the published archive sdk.txt names.
pub const SDK: ShippedSdk<'static> = ShippedSdk { id: env!("RACK_SDK_ID"), sha256: env!("RACK_SDK_SHA256") };

/// A parsed command line: the global flags, the command's words (its name, arguments and own
/// flags, in order), and what follows "--".
#[derive(Default)]
pub(crate) struct Invocation {
    pub json: bool,
    pub offline: bool,
    pub help: bool,
    pub version: bool,
    pub words: Vec<String>,
    /// The arguments after "--", which only run takes.
    pub passthrough: Vec<String>,
    pub dashdash: bool,
}

/// Reads the global flags wherever they stand, and leaves every other word, a command's own
/// flags among them, to the command. --version is global only before a command: after one it is
/// the command's (rack info --version).
fn parse(args: &[String]) -> (Invocation, Result<()>) {
    let mut inv = Invocation::default();
    for (i, a) in args.iter().enumerate() {
        match a.as_str() {
            "--" => {
                inv.dashdash = true;
                inv.passthrough = args[i + 1..].to_vec();
                return (inv, Ok(()));
            }
            "--json" => inv.json = true,
            "--offline" => inv.offline = true,
            "--help" | "-h" => inv.help = true,
            "--version" if inv.words.is_empty() => inv.version = true,
            _ if a.starts_with('-') && inv.words.is_empty() => {
                return (inv, Err(Error::new(Code::InvalidArgument, format!("unknown flag {}", rack_publish::go_quote(a)))));
            }
            _ => inv.words.push(a.clone()),
        }
    }
    (inv, Ok(()))
}

/// A command's words split into its arguments and its flags.
#[derive(Default)]
pub(crate) struct CommandLine {
    pub args: Vec<String>,
    pub values: std::collections::BTreeMap<String, String>,
    pub set: std::collections::BTreeSet<String>,
}

/// Splits a command's words (after its name) into arguments and flags: those in `valued` take a
/// value, as --name VALUE or --name=VALUE, and those in `boolean` take none. Any other flag, or a
/// flag given twice, is an invalid invocation.
pub(crate) fn split_command(words: &[String], valued: &[&str], boolean: &[&str]) -> Result<CommandLine> {
    let mut c = CommandLine::default();
    let mut i = 0;
    while i < words.len() {
        let w = &words[i];
        i += 1;
        if !w.starts_with('-') {
            c.args.push(w.clone());
            continue;
        }
        let (name, value) = match w.split_once('=') {
            Some((n, v)) => (n, Some(v.to_string())),
            None => (w.as_str(), None),
        };
        if valued.contains(&name) {
            let value = match value {
                Some(v) => v,
                None => {
                    let Some(v) = words.get(i) else {
                        return Err(Error::new(Code::InvalidArgument, format!("{name} needs a value")));
                    };
                    i += 1;
                    v.clone()
                }
            };
            if c.values.contains_key(name) {
                return Err(Error::new(Code::InvalidArgument, format!("{name} is given twice")));
            }
            c.values.insert(name.to_string(), value);
        } else if boolean.contains(&name) && value.is_none() {
            if !c.set.insert(name.to_string()) {
                return Err(Error::new(Code::InvalidArgument, format!("{name} is given twice")));
            }
        } else {
            return Err(Error::new(Code::InvalidArgument, format!("unknown flag {}", rack_publish::go_quote(w))));
        }
    }
    Ok(c)
}

impl Context<'_> {
    pub(crate) fn out(&self, text: &str) {
        if let Ok(mut w) = self.stdout.lock() {
            let _ = w.write_all(text.as_bytes());
        }
    }

    pub(crate) fn err(&self, text: &str) {
        if let Ok(mut w) = self.stderr.lock() {
            let _ = w.write_all(text.as_bytes());
        }
    }

    pub(crate) fn manager(&self, json: bool) -> Result<Manager> {
        (self.environment)(self.getenv, &self.stderr, json)
    }

    pub(crate) fn cwd(&self) -> Result<PathBuf> {
        match &self.cwd {
            Ok(p) => Ok(p.clone()),
            Err(e) => Err(Error::new(Code::Io, format!("cannot find the current folder: {e}"))),
        }
    }

    /// Writes a result: as the JSON envelope on stdout, or as its text.
    pub(crate) fn succeed(&self, json: bool, result: J, text: &str) -> i32 {
        if json {
            let envelope = J::obj([("ok", J::Bool(true)), ("result", result)]);
            if let Ok(mut w) = self.stdout.lock() {
                let _ = w.write_all(&envelope.encode());
            }
        } else {
            self.out(text);
        }
        EXIT_OK
    }

    /// Reports a failure: as the JSON error envelope on stdout, or as a message on stderr,
    /// followed by help text for an invalid invocation.
    pub(crate) fn fail(&self, json: bool, err: &Error, help: &str) -> i32 {
        let code = rack_failure::code_of(err);
        let message = err.to_string();
        if json {
            let error = J::obj([("code", J::str(code.as_str())), ("details", failures::details(err)), ("message", J::str(message))]);
            let envelope = J::obj([("error", error), ("ok", J::Bool(false))]);
            if let Ok(mut w) = self.stdout.lock() {
                let _ = w.write_all(&envelope.encode());
            }
        } else {
            let mut text = format!("rack: {message}\n");
            text.push_str(&failures::text(&err.failures));
            for (k, v) in &err.details {
                text.push_str(&format!("  {k}: {v}\n"));
            }
            if code == Code::InvalidArgument && !help.is_empty() {
                text.push('\n');
                text.push_str(help);
            }
            self.err(&text);
        }
        code.exit_status()
    }
}

/// Executes one rack invocation and returns its exit status.
pub fn run(ctx: &Context, args: &[String]) -> i32 {
    let (inv, parsed) = parse(args);
    if let Err(e) = parsed {
        return ctx.fail(inv.json, &e, USAGE);
    }
    if inv.version {
        if !inv.words.is_empty() || inv.help {
            return ctx.fail(inv.json, &Error::new(Code::InvalidArgument, "--version takes no command"), USAGE);
        }
        if inv.json {
            return ctx.succeed(true, J::obj([("version", J::str(VERSION))]), "");
        }
        ctx.out(&format!("rack {VERSION}\n"));
        return EXIT_OK;
    }
    let Some(command) = inv.words.first().cloned() else {
        if inv.help {
            ctx.out(USAGE);
            return EXIT_OK;
        }
        return ctx.fail(inv.json, &Error::new(Code::InvalidArgument, "no command given"), USAGE);
    };
    if inv.dashdash && command != "run" {
        return ctx.fail(inv.json, &Error::new(Code::InvalidArgument, "only rack run takes arguments after --"), USAGE);
    }
    if inv.help {
        return help(ctx, &inv, &command);
    }
    let check_off = match updates::check_is_off(ctx.getenv) {
        Ok(off) => off,
        Err(e) => return ctx.fail(inv.json, &e, ""),
    };
    let status = dispatch(ctx, &inv, &command);
    updates::after_command(ctx, &inv, check_off);
    status
}

/// Prints a command's help.
fn help(ctx: &Context, inv: &Invocation, command: &str) -> i32 {
    ctx.out(match command {
        c if project::is_project_command(c) => PROJECT_USAGE,
        "init" => INIT_USAGE,
        "doctor" => DOCTOR_USAGE,
        "cache" => CACHE_USAGE,
        "sdk" => SDK_USAGE,
        "can" => CAN_USAGE,
        "search" => SEARCH_USAGE,
        "info" => INFO_USAGE,
        "registry" => REGISTRY_USAGE,
        "setup" => SETUP_USAGE,
        "self" => SELF_USAGE,
        _ => return unknown_command(ctx, inv, command),
    });
    EXIT_OK
}

fn unknown_command(ctx: &Context, inv: &Invocation, command: &str) -> i32 {
    ctx.fail(inv.json, &Error::new(Code::InvalidArgument, format!("unknown command {}", rack_publish::go_quote(command))), USAGE)
}

fn dispatch(ctx: &Context, inv: &Invocation, command: &str) -> i32 {
    match command {
        c if project::is_project_command(c) => project::project_command(ctx, inv),
        "init" => project::init_command(ctx, inv),
        "doctor" => {
            if inv.words.len() != 1 {
                return ctx.fail(inv.json, &Error::new(Code::InvalidArgument, "doctor takes no arguments"), DOCTOR_USAGE);
            }
            match ctx.manager(inv.json) {
                Ok(m) => doctor(ctx, &m, inv),
                Err(e) => ctx.fail(inv.json, &e, ""),
            }
        }
        "cache" => project::cache_command(ctx, inv),
        "sdk" => sdk_command(ctx, inv),
        "can" => project::can_command(ctx, inv),
        "search" | "info" => discover::discover_command(ctx, inv),
        "registry" => registry::registry_command(ctx, inv),
        "setup" => updates::setup_command(ctx, inv),
        "self" => updates::self_command(ctx, inv),
        _ => unknown_command(ctx, inv, command),
    }
}

fn sdk_command(ctx: &Context, inv: &Invocation) -> i32 {
    let words = &inv.words[1..];
    let Some(sub) = words.first() else {
        return ctx.fail(inv.json, &Error::new(Code::InvalidArgument, "sdk needs a subcommand"), SDK_USAGE);
    };
    let cl = match split_command(&words[1..], &[], &[]) {
        Ok(cl) => cl,
        Err(e) => return ctx.fail(inv.json, &e, SDK_USAGE),
    };
    let want = match sub.as_str() {
        "list" => 0,
        "install" | "default" | "remove" | "use" => 1,
        _ => return ctx.fail(inv.json, &Error::new(Code::InvalidArgument, format!("unknown sdk subcommand {}", rack_publish::go_quote(sub))), SDK_USAGE),
    };
    if cl.args.len() != want {
        return ctx.fail(inv.json, &Error::new(Code::InvalidArgument, format!("sdk {sub} takes {want} argument(s), got {}", cl.args.len())), SDK_USAGE);
    }
    if inv.offline && sub != "list" {
        return ctx.fail(inv.json, &Error::new(Code::InvalidArgument, format!("--offline is not allowed with sdk {sub}")), SDK_USAGE);
    }
    let m = match ctx.manager(inv.json) {
        Ok(m) => m,
        Err(e) => return ctx.fail(inv.json, &e, ""),
    };
    match sub.as_str() {
        "list" => match m.list(ctx.cancel, inv.offline) {
            Ok(res) => ctx.succeed(inv.json, list_json(&res), &list_text(&res, inv.offline)),
            Err(e) => ctx.fail(inv.json, &e, ""),
        },
        "install" => match m.install(ctx.cancel, &cl.args[0]) {
            Ok(res) => ctx.succeed(
                inv.json,
                J::obj([("id", J::str(&res.id)), ("sha256", J::str(&res.sha256)), ("installed", J::Bool(res.installed))]),
                &format!("installed SDK {} (sha256 {})\n", res.id, res.sha256),
            ),
            Err(e) => ctx.fail(inv.json, &e, ""),
        },
        "default" => match m.set_default(ctx.cancel, &cl.args[0]) {
            Ok(res) => ctx.succeed(inv.json, J::obj([("id", J::str(&res.id))]), &format!("SDK {} is the default for new projects\n", res.id)),
            Err(e) => ctx.fail(inv.json, &e, ""),
        },
        "use" => {
            let dir = match ctx.cwd() {
                Ok(d) => d,
                Err(e) => return ctx.fail(inv.json, &e, ""),
            };
            let env = project::workflow_env(ctx, &m);
            match rack_workflow::use_sdk(&env, &dir, &cl.args[0]) {
                Ok(res) => ctx.succeed(
                    inv.json,
                    J::obj([("id", J::str(&res.id)), ("lockStale", J::Bool(res.lock_stale))]),
                    &format!("the project now uses SDK {}{}\n", res.id, project::stale_note(res.lock_stale)),
                ),
                Err(e) => ctx.fail(inv.json, &e, SDK_USAGE),
            }
        }
        _ => match m.remove(&cl.args[0]) {
            Ok(res) => {
                let text = if res.removed { format!("removed SDK {}\n", res.id) } else { format!("SDK {} is not installed\n", res.id) };
                ctx.succeed(inv.json, J::obj([("id", J::str(&res.id)), ("removed", J::Bool(res.removed))]), &text)
            }
            Err(e) => ctx.fail(inv.json, &e, ""),
        },
    }
}

fn list_json(res: &rack_sdk::ListResult) -> J {
    let installed = J::Arr(
        res.installed
            .iter()
            .map(|s| J::obj([("id", J::str(&s.id)), ("target", J::str(&s.target)), ("status", J::str(&s.status)), ("default", J::Bool(s.default)), ("sha256", J::str(&s.sha256))]))
            .collect(),
    );
    let mut members = vec![("installed".to_string(), installed)];
    if let Some(available) = res.available.as_ref().filter(|a| !a.is_empty()) {
        members.push(("available".into(), J::Arr(available.iter().map(|a| J::obj([("id", J::str(&a.id)), ("status", J::str(&a.status))])).collect())));
    }
    members.push(("catalogSequence".into(), J::Int(res.catalog_sequence)));
    J::Obj(members)
}

fn list_text(res: &rack_sdk::ListResult, offline: bool) -> String {
    let mut b = String::new();
    if res.installed.is_empty() {
        b.push_str("no SDK is installed\n");
    }
    for s in &res.installed {
        let mark = if s.default { "*" } else { " " };
        b.push_str(&format!("{mark} {}  {}  {}  {}\n", s.id, s.target, s.status, s.sha256));
    }
    if !offline {
        let avail: Vec<String> = res.available.iter().flatten().map(|a| format!("{} ({})", a.id, a.status)).collect();
        b.push_str(&format!("catalog {} lists: {}\n", res.catalog_sequence, avail.join(", ")));
    } else {
        b.push_str(&format!("statuses from cached catalog {}; offline, rack cannot learn of later revocations\n", res.catalog_sequence));
    }
    b
}

fn doctor(ctx: &Context, m: &Manager, inv: &Invocation) -> i32 {
    let mut r = m.doctor(ctx.cancel);
    match updates::installation(ctx) {
        Ok(i) => r.checks.extend(i.checks(ctx.releases.as_ref(), rack_schema::Time::now())),
        Err(e) => r.checks.push(rack_sdk::Check { name: "setup".into(), status: rack_sdk::FAIL.into(), message: e.to_string() }),
    }
    let failed = r.failed();
    if !inv.json {
        let mut text = String::new();
        for c in &r.checks {
            text.push_str(&format!("{:<14} {:<11} {}\n", c.name, c.status, c.message));
        }
        text.push_str("\nRattle is experimental research software: a proof rack reports is checked by that\nresearch toolchain under the trust assumptions its proof report states, not a\nproduction-safety guarantee.\n");
        ctx.out(&text);
    }
    if failed.is_empty() {
        if inv.json {
            let report = J::obj([
                ("host", J::obj([("os", J::str(&r.host.os)), ("arch", J::str(&r.host.arch))])),
                ("sdk", J::opt(&r.sdk)),
                ("checks", J::Arr(r.checks.iter().map(|c| J::obj([("name", J::str(&c.name)), ("status", J::str(&c.status)), ("message", J::str(&c.message))])).collect())),
            ]);
            return ctx.succeed(true, report, "");
        }
        return EXIT_OK;
    }
    let names: Vec<&str> = failed.iter().map(|c| c.name.as_str()).collect();
    let mut e = Error::new(Code::UnsupportedHost, format!("host checks failed: {}", names.join(", ")));
    for c in &failed {
        e = e.with(c.name.clone(), c.message.clone());
    }
    if inv.json {
        return ctx.fail(true, &e, "");
    }
    ctx.err(&format!("rack: {}\n", e.message));
    e.code.exit_status()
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

/// The host SDKs and cans are fetched from: the release registry's in this build's release
/// line. A rack built from source has no line, and fetches none.
fn release_hosts() -> Result<Vec<String>> {
    let Some(line) = rack_release::baked() else { return Ok(vec![]) };
    let anchor = rack_schema::parse_https_url(&line.registry).map_err(|e| Error::new(Code::Signature, format!("this rack's release registry {:?} is not an HTTPS URL: {e}", line.registry)))?;
    Ok(vec![anchor.hostname().to_string()])
}

/// The manager of this user, with the trust root this build embeds.
pub fn system_manager(getenv: Getenv, stderr: &Out, _json: bool) -> Result<Manager> {
    let dirs = rack_sdk::Dirs::from_env(getenv)?;
    let root = trust_root()?;
    let origin = rack_schema::gourl::parse(&root.origin).map_err(|e| Error::new(Code::Signature, format!("this rack's registry origin is invalid: {e}")))?;
    Ok(Manager {
        dirs,
        catalog_policy: rack_transport::catalog_policy(&[origin.hostname()]),
        archive_policy: rack_transport::archive_policy(&release_hosts()?),
        root,
        host: rack_sdk::Host::system(),
        now: None,
        lock_wait: rack_sdk::DEFAULT_LOCK_WAIT,
        progress: Some(stderr.clone()),
        told_old: Default::default(),
    })
}

#[cfg(test)]
mod cli_test;
