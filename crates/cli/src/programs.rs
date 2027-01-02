//! rack install and rack uninstall.

use std::path::{Path, PathBuf};

use rack_failure::{Code, Error, Result};
use rack_progress::Progress;
use rack_schema::Time;
use rack_terminal::{Choice, Paint};
use rack_toolchain::{Check, Manager};
use rack_workflow::{InstallOptions, InstallResult, LeaveGiven, ListedProgram, State, Taken};

use crate::Context;
use crate::json::J;
use crate::line::Line;
use crate::project::{counts_json, taken, workflow_env};
use crate::speak::{Answer, Session};
use crate::system;

/// What rack install came to: an answer, or the status of another rack that has told it.
pub(crate) enum Came {
    To(Box<Answer>),
    Told(i32),
}

pub(crate) fn install(s: &Session) -> Result<Came> {
    let (line, offline) = (s.line, s.global.offline);
    let (given, path) = (line.one("program"), line.one("path"));
    let excluded = |a: &str, b: &str| Err(Error::new(Code::InvalidArgument, format!("{a} and {b} exclude each other")));
    if line.on("list") {
        return match (given, path) {
            (Some(_), _) => excluded("--list", "NAME"),
            (_, Some(_)) => excluded("--list", "--path"),
            _ if line.on("force") || line.on("verify") || line.on("system") || line.on(system::NAMESPACES) || line.one("bin").is_some() || line.one("toolchain").is_some() => excluded("--list", "every other option"),
            _ => list(s).map(|a| Came::To(a.into())),
        };
    }
    if given.is_some() && path.is_some() {
        return excluded("--path", "NAME");
    }
    if line.one("bin").is_some() && path.is_none() {
        return Err(Error::new(Code::InvalidArgument, "--bin picks a program of a project: give --path DIR with it"));
    }
    if line.one("toolchain").is_some() && path.is_some() {
        return Err(Error::new(Code::InvalidArgument, "--toolchain is for a program from the registry: a project is installed from its rack.lock, with the toolchain that this names"));
    }
    if line.on(system::NAMESPACES) && !line.on("system") {
        return Err(Error::new(Code::InvalidArgument, format!("--{0} goes with --system: the leave is given to a program by its place, where root alone can write. `sudo rack install --system --{0} ...`", system::NAMESPACES)));
    }
    let opts = InstallOptions { verify: line.on("verify"), force: line.on("force"), offline, hand_over: false };
    let dir = path.map(|dir| s.path("path", dir)).transpose()?;
    if line.on("hand-over") {
        return system::build_and_hand_over(s, given, dir.as_deref(), opts).map(Came::Told);
    }
    if line.on("system") {
        let typed = if given.is_none() && dir.is_none() { Some(s.typed("program", "The program to install", "NAME, or NAME@VERSION")?) } else { None };
        return Ok(match system::install(s, given.or(typed.as_deref()), dir.as_deref(), opts)? {
            system::Installed::Told(status) => Came::Told(status),
            system::Installed::Done(r, leave) => Came::To(installed(s, &r, given.or(typed.as_deref()), Some(&leave))?.into()),
        });
    }
    let r = built(s, given, dir.as_deref(), opts)?;
    Ok(Came::To(installed(s, &r, given, None)?.into()))
}

/// Builds the program `given`, or that of the project `path`, and puts it in place or hands it over, as `opts` has it.
pub(crate) fn built(s: &Session, given: Option<&str>, path: Option<&Path>, opts: InstallOptions) -> Result<InstallResult> {
    if let Some(dir) = path {
        return rack_workflow::install_project(&workflow_env(s.ctx, s.manager()?)?, dir, s.line.one("path").unwrap_or("."), s.line.one("bin"), opts);
    }
    let given = given.map_or_else(|| s.typed("program", "The program to install", "NAME, or NAME@VERSION"), |g| Ok(g.to_string()))?;
    let (name, version) = rack_workflow::parse_release(&given)?;
    rack_workflow::install(&workflow_env(s.ctx, s.manager()?)?, &name, version.as_deref(), s.line.one("toolchain"), opts)
}

/// The options of an install, for the command that installs the program again.
#[derive(Clone, Copy)]
pub(crate) struct Given<'a> {
    pub system: bool,
    /// It goes with `system` alone.
    pub namespaces: bool,
    pub verify: bool,
    pub force: bool,
    pub toolchain: Option<&'a str>,
}

impl<'a> Given<'a> {
    pub(crate) fn to(line: &'a Line) -> Given<'a> {
        Given { toolchain: line.one("toolchain"), system: line.on("system"), namespaces: line.on(system::NAMESPACES), verify: line.on("verify"), force: line.on("force") }
    }

    /// The command that installs `of` with them.
    pub(crate) fn command(self, of: &str) -> String {
        let mut words = vec![if self.system { "sudo rack install --system" } else { "rack install" }.to_string()];
        words.extend([(system::NAMESPACES, self.system && self.namespaces), ("verify", self.verify), ("force", self.force)].iter().filter(|(_, on)| *on).map(|(option, _)| format!("--{option}")));
        words.extend(self.toolchain.map(|id| format!("--toolchain {id}")));
        words.push(of.into());
        words.join(" ")
    }
}

/// A project's program, as an install names it.
pub(crate) fn of_project(dir: &str, bin: Option<&str>) -> String {
    format!("--path {dir}{}", bin.map_or(String::new(), |bin| format!(" --bin {bin}")))
}

/// What to do if a program that has no leave to make user namespaces is refused them: said only where this Linux keeps them from it.
fn refused_namespaces(s: &Session, name: &str, of: &str) -> Result<Option<String>> {
    if !rack_programs::AppArmor::new(&s.manager()?.host.root).restricts_now() {
        return Ok(None);
    }
    let install = Given { system: true, namespaces: true, force: false, ..Given::to(s.line) }.command(of);
    let how = if s.line.on("system") {
        install
    } else {
        // This user's own copy would still come first on PATH. It goes last, since root takes that build.
        let copy = system::copy_for_root(&s.ctx.program)?.map_or(String::new(), |copy| format!("{copy} && "));
        format!("{copy}{install} && rack uninstall {name}")
    };
    Ok(Some(format!("if it says that it may not make user namespaces, which this Linux keeps from programs: `{how}` lets it")))
}

fn installed(s: &Session, r: &InstallResult, given: Option<&str>, leave: Option<&LeaveGiven>) -> Result<Answer> {
    let of = s.line.one("path").map_or_else(|| given.unwrap_or(&r.name).to_string(), |dir| of_project(dir, s.line.one("bin")));
    let command = r.command.to_string_lossy().into_owned();
    let name = r.command.file_name().unwrap_or_default().to_string_lossy().into_owned();
    let reach = reach(s, &name, &r.command);
    let profile = leave.and_then(|l| if let LeaveGiven::By(p) = l { Some(p) } else { None });
    let result = J::obj([
        ("name", J::str(&r.name)),
        ("version", J::str(&r.version)),
        ("toolchain", J::str(&r.toolchain)),
        ("command", J::str(&command)),
        ("otherCommands", J::strs(&r.other_commands)),
        ("installed", J::Bool(r.installed)),
        ("replaced", J::opt(&r.replaced)),
        ("proofsChecked", J::Bool(r.not_proved.is_empty())),
        ("notProved", crate::project::not_proved_json(&r.not_proved)),
        ("checkedWith", crate::project::left_out_json(&r.not_proved)),
        ("provedHere", J::Bool(r.proved)),
        ("foreign", J::strs(&r.foreign)),
        ("system", J::Bool(s.line.on("system"))),
        ("profile", J::opt(&profile.map(|p| p.file.display().to_string()))),
        ("proofResults", counts_json(r.results)),
        ("onPath", J::Bool(matches!(reach, Reach::First { .. }))),
    ]);
    let did = match (&r.replaced, r.installed) {
        (_, false) => format!("{} {} is installed already", r.name, r.version),
        (Some(old), true) => format!("installed {} {} in place of {old}", r.name, r.version),
        (None, true) => format!("installed {} {}", r.name, r.version),
    };
    let a = Answer::did(result, did).made(vec![command.clone()]);
    let a = if r.installed { a } else { a.more("`--force` builds it again") };
    let a = r.results.as_ref().and_then(|c| taken(c, "--verify")).into_iter().fold(a, Answer::more);
    let a = if r.not_proved.is_empty() {
        a
    } else {
        let verified = Given { verify: true, force: false, ..Given::to(s.line) }.command(&of);
        let said = rack_workflow::no_part_of_it(&r.not_proved, &r.toolchain, &format!("`{verified}`"));
        a.more(said.unwrap_or_else(|| rack_workflow::not_whole(&r.name, &r.not_proved, &format!("`{verified}` proves everything here, and installs it so"))))
    };
    let a = if r.foreign.is_empty() { a } else { a.more(not_rattles(&r.foreign)) };
    let a = profile.iter().fold(a, |a, p| a.more(format!("AppArmor lets it make user namespaces, by {}, which goes with it", p.file.display())));
    let a = match leave {
        Some(LeaveGiven::No { lost: true }) => a.more(format!("it may no longer make user namespaces, as the version before might: `{}` lets it", Given { namespaces: true, force: false, ..Given::to(s.line) }.command(&of))),
        Some(LeaveGiven::NotNeeded) => a.more("this Linux keeps user namespaces from no program by its place, so it needs no profile"),
        Some(LeaveGiven::By(_)) => a,
        Some(LeaveGiven::No { lost: false }) | None => refused_namespaces(s, &r.name, &of)?.into_iter().fold(a, Answer::more),
    };
    let a = if r.other_commands.is_empty() { a } else { a.more(format!("its other commands are {}", r.other_commands.join(", "))) };
    Ok(match reach {
        Reach::First { hides: None } => a.more(format!("run it with `{name}`")),
        Reach::First { hides: Some(other) } => a.more(format!("run it with `{name}`, which was {} until now", other.display())),
        Reach::Behind(other) => a.more(format!("`{}` still runs {}, which comes first on PATH: `rack setup` puts rack's folder before it", name, other.display())),
        Reach::Nowhere => a.more(format!("its folder is not on this shell's PATH: `rack setup` puts it there; until then, run {command}")),
    })
}

/// What is told of the programs in one that are not Rattle's.
fn not_rattles(foreign: &[String]) -> String {
    let (are, they) = if foreign.len() == 1 { ("is", "it is") } else { ("are", "they are") };
    format!("{} {are} not proved: {they} not written in Rattle", foreign.join(", "))
}

/// What a shell runs by a program's name.
enum Reach {
    /// The program, in place of another further on.
    First { hides: Option<PathBuf> },
    /// Another command.
    Behind(PathBuf),
    /// Nothing.
    Nowhere,
}

fn reach(s: &Session, name: &str, command: &Path) -> Reach {
    let path = (s.ctx.getenv)("PATH").unwrap_or_default();
    let folders: Vec<PathBuf> = std::env::split_paths(&path).collect();
    let own = command.parent().expect("a command lies in a folder");
    let find = |among: &[PathBuf]| std::env::join_paths(among).ok().and_then(|p| rack_bazel::look_path(name, &p));
    let at = folders.iter().position(|f| f == own);
    match find(&folders[..at.unwrap_or(folders.len())]) {
        Some(other) => Reach::Behind(other),
        None => at.map_or(Reach::Nowhere, |at| Reach::First { hides: find(&folders[at + 1..]).filter(|p| p.parent() != Some(own)) }),
    }
}

fn list(s: &Session) -> Result<Answer> {
    let m = s.manager()?;
    // What the last command that read the catalog left: the list needs no network.
    let catalog = match m.catalog(s.ctx.cancel, true) {
        Err(e) if e.code == Code::CacheMiss => None,
        cat => Some(cat?),
    };
    let all = rack_workflow::programs_list(&workflow_env(s.ctx, m)?, catalog.as_ref())?;
    let of = |p: &ListedProgram| {
        let state = match p.state {
            State::Whole => "installed",
            State::Damaged => "damaged",
            State::NoCommand => "no-command",
        };
        let withdrawn = p.withdrawn.iter().map(|w| J::obj([("what", J::str(&w.what)), ("state", J::str(if w.revoked { "revoked" } else { "yanked" })), ("reason", J::str(&w.reason))]));
        let project = match &p.taken {
            Some(Taken::Project(dir)) => Some(dir.to_string_lossy().into_owned()),
            _ => None,
        };
        J::obj([
            ("name", J::str(&p.name)),
            ("version", J::opt(&p.version)),
            ("toolchain", J::opt(&p.toolchain)),
            ("project", J::opt(&project)),
            ("command", J::str(p.command.to_string_lossy())),
            ("otherCommands", J::strs(&p.other_commands)),
            ("system", J::Bool(p.system)),
            ("state", J::str(state)),
            ("provedHere", J::Bool(p.proved)),
            ("notProved", J::strs(&p.not_proved)),
            ("foreign", J::strs(&p.foreign)),
            ("newer", J::opt(&p.newer)),
            ("withdrawn", J::Arr(withdrawn.collect())),
        ])
    };
    let result = J::obj([("programs", J::Arr(all.iter().map(of).collect())), ("catalogSequence", catalog.as_ref().map_or(J::Null, |c| J::Int(c.parsed.sequence)))]);
    let mut text = if all.is_empty() { "no program is installed: `rack install NAME` installs one\n".to_string() } else { String::new() };
    all.iter().for_each(|p| text.push_str(&shown(s, p)));
    if let Some(c) = catalog.filter(|_| !all.is_empty()) {
        text.push_str(&format!("by catalog {}, the last one fetched\n", c.parsed.sequence));
    }
    Ok(Answer::shows(result, text))
}

/// A program in the list: a line, and one more for each thing to know of it.
fn shown(s: &Session, p: &ListedProgram) -> String {
    let paint = |p: Paint, text: &str| s.styles.out.paint(p, text);
    let from = match &p.taken {
        Some(Taken::Project(dir)) => format!("  from {}", dir.display()),
        _ => String::new(),
    };
    let from = if p.system { format!("{from}  for the whole computer") } else { from };
    let (rack, all) = if p.system { ("sudo rack", " --system") } else { ("rack", "") };
    let more = if s.verbose() { p.toolchain.as_ref().map_or(String::new(), |t| format!("  toolchain {t}{}  {}", if p.proved { ", every proof checked here" } else { "" }, p.command.display())) } else { String::new() };
    let mut out = format!("{}  {}{from}{more}\n", paint(Paint::Name, &p.name), p.version.as_deref().unwrap_or("of a version that rack cannot read"));
    let mut say = |how: Paint, text: String| out.push_str(&format!("    {}\n", paint(how, &text)));
    // A project's program is built again from where it is, and not from the registry, and each keeps what it was installed with.
    let of = match &p.taken {
        Some(Taken::Project(dir)) => of_project(&dir.to_string_lossy(), p.bin.as_deref()),
        _ => p.name.clone(),
    };
    let given = Given { system: p.system, namespaces: p.namespaces, verify: p.verify, force: false, toolchain: None };
    let again = Given { force: true, ..given }.command(&of);
    match p.state {
        State::Whole => {}
        State::Damaged => say(Paint::Bad, format!("its files are not those that were built: `{again}` builds it again")),
        State::NoCommand => say(Paint::Bad, format!("{} is not its command: `{again}` builds it again, and `{rack} uninstall{all} {}` removes what is left", p.command.display(), p.name)),
    }
    if !p.not_proved.is_empty() {
        let verified = Given { verify: true, ..given }.command(&of);
        say(Paint::Doubtful, format!("it is not proved as a whole, without the proofs of {}: `{verified}` proves everything here", p.not_proved.join(", ")));
    }
    if s.verbose() && !p.foreign.is_empty() {
        say(Paint::Doubtful, not_rattles(&p.foreign));
    }
    for w in &p.withdrawn {
        let state = if w.revoked { "revoked" } else { "yanked" };
        let what = if p.version.as_ref().is_some_and(|v| w.what == format!("{} {v}", p.name)) { String::new() } else { format!("{} in it is ", w.what) };
        let remedy = if w.revoked { format!(": `{rack} uninstall{all} {}` removes it", p.name) } else { String::new() };
        say(if w.revoked { Paint::Bad } else { Paint::Doubtful }, format!("{what}{state}: {}{remedy}", w.reason));
    }
    if let Some(newer) = &p.newer {
        say(Paint::Active, format!("{newer} is there: `{}` installs it", given.command(&p.name)));
    }
    out
}

pub(crate) fn uninstall(s: &Session) -> Result<Answer> {
    let name = match s.line.one("program") {
        Some(name) => name.to_string(),
        None => {
            let programs = rack_workflow::programs_list(&workflow_env(s.ctx, s.manager()?)?, None)?;
            let choices = programs.into_iter().filter(|p| p.system == s.line.on("system")).map(|p| Choice { what: p.version.unwrap_or_default(), value: p.name }).collect();
            s.chosen("program", "a program to uninstall", false, "no program is installed", Ok(choices))?
        }
    };
    let r = if s.line.on("system") { system::uninstall(s, &name)? } else { rack_workflow::uninstall(&workflow_env(s.ctx, s.manager()?)?, &name)? };
    let result = J::obj([("name", J::str(&r.name)), ("version", J::opt(&r.version)), ("runs", J::Bool(r.runs)), ("mayRun", J::Bool(r.untold))]);
    let a = Answer::did(result, format!("uninstalled {}{}", r.name, r.version.map_or(String::new(), |v| format!(" {v}"))));
    let a = if r.runs { a.more("it still runs, so its files stay until rack next installs or uninstalls a program") } else { a };
    let a = if r.untold { a.more("it may still run, which this Linux cannot tell of a program that hides, so its files stay until rack next installs or uninstalls a program") } else { a };
    Ok(match r.other {
        Some(file) => a.more(format!("{} stays: rack did not put it there", file.display())),
        None => a,
    })
}

/// Whether every installed program is as it was built and nothing in it was revoked, as rack doctor tells it.
pub(crate) fn checked(ctx: &Context, m: &Manager) -> Check {
    let check = |status: &str, message: String| Check { name: "programs".into(), status: status.into(), message };
    let all = match m.catalog(ctx.cancel, true) {
        Err(e) if e.code == Code::CacheMiss => workflow_env(ctx, m).and_then(|env| rack_workflow::programs_list(&env, None)),
        cat => cat.and_then(|cat| rack_workflow::programs_list(&workflow_env(ctx, m)?, Some(&cat))),
    };
    let all = match all {
        Err(e) => return check(rack_toolchain::WARNING, format!("rack cannot tell how the installed programs are: {e}")),
        Ok(all) => all,
    };
    let wrong = |p: &ListedProgram| match p.state {
        State::Damaged => Some(format!("the files of {} are not those that were built", p.name)),
        State::NoCommand => Some(format!("{} is not the command of {}", p.command.display(), p.name)),
        State::Whole => p.withdrawn.iter().find(|w| w.revoked).map(|w| format!("in {}, {} was revoked: {}", p.name, w.what, w.reason)),
    };
    let found: Vec<String> = all.iter().filter_map(wrong).collect();
    match (all.len(), found.is_empty()) {
        (0, _) => check(rack_toolchain::NOT_APPLICABLE, "none is installed".into()),
        (_, true) => check(rack_toolchain::PASS, all.iter().map(|p| format!("{} {}", p.name, p.version.as_deref().unwrap_or_default())).collect::<Vec<_>>().join(", ")),
        (_, false) => check(rack_toolchain::WARNING, format!("{}; `rack install --list` says what to do", found.join("; "))),
    }
}

/// After a command: the line that says that an installed program was revoked, by the catalog that was fetched last, if it is
/// to be said now. It is marked said first; where that cannot be done it is not said, or it would be after every command.
pub(crate) fn revoked_line(ctx: &Context, now: Time) -> Option<String> {
    let m = (ctx.environment)(ctx.getenv, &Progress::default()).ok()?;
    let (at, now) = (m.dirs.revoked_told(), u64::try_from(now.unix()).ok()?);
    // What is there of a file that is not rack's says nothing.
    let told_at = std::fs::read_to_string(&at).ok().and_then(|t| t.trim().parse().ok()).unwrap_or(0);
    // Most users have no program, and nothing is said twice a day: neither needs the catalog.
    if !rack_programs::tell(true, true, told_at, now).0 || none_installed(&m) {
        return None;
    }
    let cat = m.catalog(ctx.cancel, true).ok()?;
    let found = rack_workflow::programs_revoked(&workflow_env(ctx, &m).ok()?, &cat).ok()?;
    let (says, told_at) = rack_programs::tell(true, !found.is_empty(), told_at, now);
    if !says {
        return None;
    }
    rack_project::write_file_atomic(&at, told_at.to_string().as_bytes(), 0o600).ok()?;
    let rack_workflow::RevokedProgram { name, version, system, what: w } = found.first()?;
    let (rack, all) = if *system { ("sudo rack", " --system") } else { ("rack", "") };
    let what = if w.what == format!("{name} {version}") { format!("the installed {} was revoked", w.what) } else { format!("{}, which the installed {name} {version} was built with, was revoked", w.what) };
    let more = if found.len() > 1 { format!("; {} more: `rack install --list`", found.len() - 1) } else { String::new() };
    Some(format!("{what}: {}: `{rack} uninstall{all} {name}` removes it{more}", w.reason))
}

fn none_installed(m: &Manager) -> bool {
    [rack_programs::Programs::new(&m.dirs), rack_programs::Programs::system(&m.host.root)].iter().all(|place| place.all().is_ok_and(|all| all.is_empty()))
}

/// Has the catalog at hand say what was revoked lately, where a program is installed: once a day, in the background.
pub(crate) fn refresh(ctx: &Context) {
    if let Ok(m) = (ctx.environment)(ctx.getenv, &Progress::default())
        && !none_installed(&m)
    {
        // What it could not learn today, it asks again tomorrow.
        let _ = m.catalog(ctx.cancel, false);
    }
}
