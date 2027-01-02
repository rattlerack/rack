//! The commands that make a project or work on the project in the current folder.

use std::collections::BTreeMap;
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};

use rack_failure::{Code, Error, Result};
use rack_project::{Member, Skills};
use rack_publish::{Compared, Difference};
use rack_toolchain::{Installed, Manager};
use rack_terminal::Choice;
use rack_project::{Cleared, StaysWhy};
use rack_workflow::{CanList, CanRef, Env, LockOptions, Outcome, Part, Pick, Together, What, Which};

use crate::{Context, Unshown};
use crate::discover::{cans, versions};
use crate::json::J;
use crate::promoted::{self, Chosen};
use crate::speak::{Answer, Session};

/// The CPUs this process may run on.
#[cfg(target_os = "macos")]
fn cpus() -> i32 {
    std::thread::available_parallelism().map_or(1, |n| n.get() as i32)
}

/// The CPUs this process may run on.
#[cfg(target_os = "linux")]
fn cpus() -> i32 {
    // SAFETY: a zeroed cpu_set_t is a valid empty set for sched_getaffinity to fill.
    unsafe {
        let mut set: libc::cpu_set_t = std::mem::zeroed();
        if libc::sched_getaffinity(0, std::mem::size_of::<libc::cpu_set_t>(), &mut set) == 0 {
            return libc::CPU_COUNT(&set).max(1);
        }
    }
    1
}

/// What the project commands run with on this host: as much as it has.
pub(crate) fn workflow_env<'a>(ctx: &'a Context, m: &'a Manager) -> Result<Env<'a>> {
    env_within(ctx, m, rack_bazel::NO_LIMITS, None)
}

/// The same for a command that may be given another toolchain than the project's, by --toolchain.
fn env_of_line<'a>(s: &'a Session, m: &'a Manager) -> Result<Env<'a>> {
    let with = s.line.one("toolchain");
    if let Some(id) = with {
        rack_schema::check_version_string(id).map_err(|e| Error::wrap(Code::InvalidArgument, e, format!("--toolchain {} is not a toolchain id", rack_publish::go_quote(id))))?;
    }
    Ok(Env { with, ..workflow_env(s.ctx, m)? })
}

/// What the registry's builds and tests of a can run with, and `rack can prepare` before them: the registry's limits.
pub(crate) fn registry_env<'a>(ctx: &'a Context, m: &'a Manager) -> Result<Env<'a>> {
    env_within(ctx, m, rack_bazel::REGISTRY_LIMITS, Some(rack_bazel::REGISTRY_PLANNED_MEMORY))
}

/// What a command runs with within `limits`, its steps planned for no more than `planned` bytes of memory.
fn env_within<'a>(ctx: &'a Context, m: &'a Manager, limits: rack_bazel::Limits, planned: Option<u64>) -> Result<Env<'a>> {
    Ok(Env {
        manager: m,
        sandbox: ctx.sandbox,
        jobs: limits.cpus.map_or(cpus(), |most| cpus().min(most)),
        memory_mb: m.host.memory_to_plan(&limits, planned)?,
        limits: m.host.bounds(limits)?,
        progress: m.progress.clone(),
        lock_wait: m.lock_wait,
        downloads: None,
        with: None,
        cancel: ctx.cancel,
    })
}

/// The answer, saying that the lock no longer fits when it does not.
pub(crate) fn stale_note(a: Answer, stale: bool) -> Answer {
    if stale { a.more("rack.lock is stale now: run `rack lock`") } else { a }
}

fn refs_json(ps: &[CanRef]) -> J {
    J::Arr(ps.iter().map(|p| J::obj([("name", J::str(&p.name)), ("version", J::str(&p.version)), ("sha256", J::str(&p.sha256))])).collect())
}

/// A command's result: a project's own fields with the rest; or, in a workspace, or of a package with several programs, a list of the
/// crates, each by its name with its fields, whether one or many.
fn results<'a>(workspace: bool, each: impl Iterator<Item = (&'a String, Vec<(&'static str, J)>)>, rest: Vec<(&'static str, J)>) -> J {
    let mut out = Vec::new();
    if workspace {
        out.push(("members", J::Arr(each.map(|(name, fields)| J::obj([("name", J::str(name))].into_iter().chain(fields))).collect())));
    } else {
        out.extend(each.flat_map(|(_, fields)| fields));
    }
    out.extend(rest);
    J::obj(out)
}

/// The skills of an AI agent for an installed toolchain: those that it brings, or rack's where it is from before that.
fn skills_for(inst: &Installed) -> Result<Skills> {
    match Skills::of(&inst.id) {
        Some(skills) => Ok(skills),
        None => Skills::brought(&inst.id, inst.skills()?),
    }
}

/// Verifies the toolchain of the new project `name`: the one --toolchain or its workspace names, or else the one that a new project takes
/// ([`promoted::for_init`]). One that is not installed is installed first.
fn select_toolchain(s: &Session, m: &Manager, cwd: &Path, name: &str, kind: &str, given: Option<&String>) -> Result<(Installed, Option<Skills>)> {
    let cancel = s.ctx.cancel;
    let chosen = match given.filter(|g| !g.is_empty()) {
        Some(id) => Chosen { id: id.clone(), default: false, catalog: None },
        None => promoted::for_init(s)?,
    };
    let id = &chosen.id;
    rack_schema::check_version_string(id).map_err(|e| Error::wrap(Code::InvalidArgument, e, format!("--toolchain {} is not a toolchain id", rack_publish::go_quote(id))))?;
    if m.store()?.lookup(id).is_none() {
        rack_project::check_new(cwd, name, kind, id)?;
        m.ensure_installed(cancel, id, false)?;
    }
    if chosen.default {
        m.set_default_by(cancel, id, chosen.catalog.as_ref())?;
    }
    let inst = m.use_toolchain(cancel, id)?;
    match s.line.on("skills").then(|| skills_for(&inst)).transpose() {
        Ok(skills) => Ok((inst, skills)),
        Err(e) => {
            inst.release()?;
            Err(e)
        }
    }
}

pub(crate) fn init(s: &Session) -> Result<Answer> {
    let ctx = s.ctx;
    let name = s.typed("name", "The project's name", "a-z, then up to 47 of a-z, 0-9 and _")?;
    let kind = s.choose("kind", &format!("what {name} is"), false, "", || {
        Ok(vec![Choice { value: "bin".into(), what: "a program".into() }, Choice { value: "lib".into(), what: "a library crate, for other crates to use".into() }])
    })?;
    let (m, cwd) = (s.manager()?, ctx.cwd()?);
    // Below a workspace, the project becomes its member, and has its toolchain.
    let top = rack_project::workspace_above(&cwd)?;
    let mut toolchain = s.line.one("toolchain").map(str::to_string);
    if let (None, Some(top)) = (&toolchain, &top)
        && !rack_project::lists_none(top)?
    {
        toolchain = Some(rack_project::Place { top: top.clone(), listed: true, here: None }.read()?.toolchain().to_string());
    }
    if toolchain.is_none() && m.default_toolchain()?.is_none() {
        let have = crate::installed(m, false)?;
        if !have.is_empty() {
            let chosen = s.chosen("toolchain", "the project's toolchain", true, "", Ok(have));
            // The code that a project with no toolchain to use has always had.
            toolchain = Some(chosen.map_err(|e| if e.left_out().is_some() { Error { code: Code::ToolchainMissing, ..e } } else { e })?);
        }
    }
    let (installed, skills) = select_toolchain(s, m, &cwd, &name, &kind, toolchain.as_ref())?;
    let made = installed.names().and_then(|names| match names.clash(&name, true) {
        Some(why) => Err(Error::new(Code::InvalidArgument, format!("{name:?} is not a valid project name: it {why} {}", installed.id)).with("name", &name)),
        None => match &top {
            Some(top) => {
                let wait = rack_project::Wait { limit: m.lock_wait, progress: &s.progress, stop: &|| ctx.cancel.is_cancelled() };
                rack_project::init_member(top, &cwd, &name, &kind, &installed.manifest, skills.as_ref(), &m.dirs.homes(), wait)
            }
            None => rack_project::init_with_skills(&cwd, &name, &kind, &installed.manifest, skills.as_ref()),
        },
    });
    let offers_skills = Skills::of(&installed.id).is_some() || installed.brings_skills();
    installed.release()?;
    let made = made?;
    let path = made.path.to_string_lossy().into_owned();
    let what = if kind == "bin" { "program" } else { "library crate" };
    let whose = if top.is_some() { ", a member of the workspace" } else { "" };
    let mut result = vec![("path", J::str(&path)), ("name", J::str(&made.name)), ("toolchain", J::str(&made.toolchain))];
    if skills.is_some() {
        result.push(("skills", J::Arr(made.skills.iter().map(|p| J::str(p.to_string_lossy())).collect())));
    }
    let a = Answer::did(J::obj(result), format!("made the {what} {} for toolchain {}{whose}", made.name, made.toolchain)).made(vec![path]);
    Ok(match made.skills.len() {
        0 if skills.is_none() && offers_skills => a.more("run `rack skills` in it if an AI agent will work there: it writes what the agent has to know"),
        0 => a,
        n => a.more(format!("wrote {n} files of the skills for an AI agent")),
    })
}

/// Writes the skills of an AI agent into the project or workspace here. A toolchain that brings them is installed first if it is not; for one from before
/// that, nothing of a registry or a toolchain is asked.
pub(crate) fn skills(s: &Session) -> Result<Answer> {
    let place = rack_project::locate(&s.ctx.cwd()?)?;
    let id = place.read()?.toolchain().to_string();
    let skills = match Skills::of(&id) {
        Some(skills) => skills,
        None => {
            let m = s.manager()?;
            m.ensure_installed(s.ctx.cancel, &id, false)?;
            let inst = m.hold_toolchain(&id)?;
            let skills = skills_for(&inst);
            inst.release()?;
            skills?
        }
    };
    let wait = rack_project::Wait { limit: rack_project::DEFAULT_PROJECT_WAIT, progress: &s.progress, stop: &|| s.ctx.cancel.is_cancelled() };
    let p = {
        // The folders alone: nothing of the registry is read, so a rack that knows none writes them too.
        let dirs = rack_toolchain::Dirs::from_env(s.ctx.getenv)?;
        rack_project::Project::open(&place.top, &dirs.homes(), wait)?
    };
    let did = p.write_skills(&skills);
    p.close()?;
    let did = did?;
    let paths = |all: &[String]| all.iter().map(|path| place.top.join(path).to_string_lossy().into_owned()).collect::<Vec<_>>();
    let (written, removed) = (paths(&did.written), paths(&did.removed));
    let result = J::obj([("toolchain", J::str(&skills.toolchain)), ("written", J::strs(&written)), ("unchanged", J::strs(&paths(&did.unchanged))), ("removed", J::strs(&removed))]);
    let names = rack_project::SKILLS.join(", ");
    let said = if written.is_empty() { format!("the skills {names} are those for toolchain {} already", skills.toolchain) } else { format!("wrote the skills {names} for toolchain {}", skills.toolchain) };
    let a = Answer::did(result, said).made(written);
    Ok(removed.iter().fold(a, |a, path| a.more(format!("removed {path}, which these skills do not have"))))
}

/// The project here, and the workspace it is a member of.
struct Near {
    here: Member,
    /// The other members, by name.
    others: BTreeMap<String, Member>,
}

impl Near {
    fn read(s: &Session) -> Result<Near> {
        let place = rack_project::locate(&s.ctx.cwd()?)?;
        let w = place.read()?;
        let here = place.here.as_ref().and_then(|f| w.by_folder(f)).cloned();
        // The command itself refuses to run where no project is, in its own words.
        let here = here.ok_or_else(|| Error::new(Code::InvalidArgument, format!("this folder holds {} and no project: run the command in a member's folder", rack_project::WORKSPACE_FILE)))?;
        let others = w.members.iter().filter(|m| m.folder != here.folder).map(|m| (m.manifest.name.clone(), m.clone())).collect();
        Ok(Near { here, others })
    }

    /// The direct dependencies of the project, to choose from.
    fn dependencies(&self) -> Vec<Choice> {
        let member = |n: &str| if self.others.contains_key(n) { ", a member of the workspace" } else { "" };
        let m = &self.here.manifest;
        let of = |(n, v): (&String, &String), tests: &str| Choice { value: n.clone(), what: format!("{v} or later{}{tests}", member(n)) };
        let script = m.build_dependencies.iter().filter(|(name, _)| !m.dependencies.contains_key(*name)).map(|d| of(d, ", for the build script"));
        m.dependencies.iter().map(|d| of(d, "")).chain(script).chain(m.test_dependencies.iter().map(|d| of(d, ", for the tests"))).collect()
    }

    /// What the project can come to depend on: the workspace's other libraries, and the cans of the
    /// catalog. A name of both is the member's.
    fn libraries(&self, catalog: &rack_schema::Payload) -> Vec<Choice> {
        let members = self.others.values().filter(|m| m.manifest.kind == "lib");
        let mut all: Vec<Choice> = members.map(|m| Choice { value: m.manifest.name.clone(), what: format!("a member of the workspace, {}", m.manifest.version) }).collect();
        all.extend(cans(catalog).into_iter().filter(|c| c.value != self.here.manifest.name && !self.others.contains_key(&c.value)));
        all
    }
}

/// Each NAME@MINIMUM the line gives; where it gives none, the user chooses the can. A name alone is
/// completed with a version: a member's own, or, of a can, one the user chooses.
fn requirements(s: &Session, what: &str, none: &str, names: impl FnOnce(&Near) -> Result<Vec<Choice>>) -> Result<Vec<String>> {
    let mut given = s.line.all("cans").to_vec();
    if !given.is_empty() && given.iter().all(|r| r.contains('@')) {
        return Ok(given);
    }
    if given.is_empty() {
        given.push(s.part("cans", what, false, none, Near::read(s).and_then(|n| names(&n)))?);
    }
    let near = Near::read(s)?;
    let platform = s.manager()?.host.platform();
    let running = rack_registry::Running::for_user(&near.here.manifest.toolchain, &platform);
    // An update starts from the version that is asked for now.
    let current = if s.line.command.name == "update" { near.here.manifest.asks(rack_schema::ReadFrom::Folder) } else { Default::default() };
    for r in given.iter_mut().filter(|r| !r.contains('@')) {
        if let Some(m) = near.others.get(r.as_str()) {
            *r = format!("{r}@{}", m.manifest.version);
            s.answered("cans", r);
            continue;
        }
        let all = s.catalog().and_then(|c| {
            let all: Vec<Choice> = versions(c, r, &running, current.get(r.as_str()).map(String::as_str)).into_iter().map(|v| Choice { value: format!("{r}@{}", v.value), ..v }).collect();
            // A can may have none but those of a later kind than this rack knows.
            match c.needs_later_rack(r, None).filter(|_| all.is_empty()) {
                Some(e) => Err(e),
                None => Ok(all),
            }
        });
        *r = s.chosen("cans", &format!("the least version of {r}"), true, &format!("the catalog has no active release of {r} whose check counts"), all)?;
    }
    Ok(given)
}

/// What the command does with `cans` cans, in words.
fn names<T>(cans: &[(String, T)]) -> String {
    cans.iter().map(|(n, _)| n.as_str()).collect::<Vec<_>>().join(", ")
}

/// `pick`, or of what it picks the one program that --bin names.
fn with_bin(s: &Session, pick: Pick) -> Pick {
    match s.line.one("bin") {
        Some(name) => Pick::Bin(Box::new(pick), name.to_string()),
        None => pick,
    }
}

/// The member a command that takes one is for: the one here or named, or, at a workspace's top, the
/// one chosen of its programs.
fn program(s: &Session, dir: &Path) -> Result<Pick> {
    if let Some(name) = s.line.one("member") {
        return Ok(with_bin(s, Pick::Member(name.to_string())));
    }
    if s.line.one("bin").is_some() {
        return Ok(with_bin(s, Pick::Here));
    }
    let place = rack_project::locate(dir)?;
    if place.here.is_some() || !place.listed {
        return Ok(Pick::Here);
    }
    let programs = place.read()?.ordered().filter(|m| m.manifest.kind == "bin").map(|m| Choice { value: m.manifest.name.clone(), what: m.folder.clone() }).collect();
    s.chosen("member", "a program to run", true, "no member of the workspace is a program", Ok(programs)).map(Pick::Member)
}

/// Runs the project's program. It returns only where that could not be started.
pub(crate) fn run(s: &Session) -> Result<i32> {
    let (ctx, m) = (s.ctx, s.manager()?);
    let dir = ctx.cwd()?;
    let pick = program(s, &dir)?;
    rack_workflow::run(&env_of_line(s, m)?, &dir, &pick, s.global.offline, &|program| {
        // rack becomes the program, as a shell's exec does: the terminal, the folder, the variables and the status are its own.
        let e = std::process::Command::new(program).args(&s.line.rest).env_remove(rack_bazel::SCOPED).exec();
        Err(Error::wrap(Code::Io, e, format!("cannot start {}", program.display())))
    })
}

/// What rack path is asked for.
fn what(asked: Option<&str>) -> Result<What> {
    Ok(match asked {
        None => What::Built,
        Some("log") => What::Log,
        Some("report") => What::Report,
        Some("docs") => What::Docs,
        Some("toolchain") => What::Toolchain,
        Some(other) => return Err(Error::new(Code::InvalidArgument, format!("rack has no path of {}: ask for log, report, docs or toolchain, or for nothing, which is what was built", rack_publish::go_quote(other)))),
    })
}

/// Runs a copy of the project's program with probes, and shows what the trace says.
pub(crate) fn trace(s: &Session) -> Result<Answer> {
    let (ctx, line) = (s.ctx, s.line);
    let dir = ctx.cwd()?;
    let rows = line.one("rows").map(|n| match n.parse::<u64>() {
        Ok(rows) if rows > 0 => Ok(rows),
        _ => Err(Error::new(Code::InvalidArgument, format!("--rows {} is not a number from 1", rack_publish::go_quote(n)))),
    });
    let file = |flag: &str| line.one(flag).map(|path| dir.join(path));
    let asked = rack_workflow::Asked { args: line.rest.clone(), as_built: line.on("as-built"), probes: file("probes"), viewer: file("viewer"), rows: rows.transpose()? };
    let m = s.manager()?;
    let pick = program(s, &dir)?;
    // Its report is the command's answer, so what the program writes is kept apart from it.
    let t = rack_workflow::trace(&workflow_env(ctx, m)?, &dir, &pick, s.global.offline, &asked, ctx.stderr.clone(), ctx.stderr.clone())?;
    let viewer = t.viewer.as_ref().map(|p| p.to_string_lossy().into_owned());
    let result = J::obj([
        ("program", J::str(&t.program)),
        ("status", J::Int(t.status.into())),
        ("stopped", t.stopped.as_ref().map_or(J::Null, J::str)),
        ("asBuilt", J::Bool(t.as_built)),
        ("proved", J::Bool(false)),
        ("notes", J::strs(&t.notes)),
        ("report", J::str(&t.report)),
        ("viewer", viewer.as_ref().map_or(J::Null, J::str)),
    ]);
    Ok(Answer::shows(result, traced(&t, viewer.as_deref())))
}

/// A trace for a person: what ran and what no proof says of it, how it ended, and the report.
fn traced(t: &rack_workflow::Traced, viewer: Option<&str>) -> String {
    let name = &t.program;
    let mut text = match t.as_built {
        true => format!("No proof covers what ran here: a copy of the finished {name} with probes added. The program that rack build made has none.\n"),
        false => format!("No proof covers what ran here: a build of {name} for the trace, with its functions kept apart. The program that rack build made is unchanged.\n"),
    };
    match &t.stopped {
        Some(why) => text.push_str(&format!("{name} was ended: {why}. The report covers what ran until then.\n")),
        None if t.status != 0 => text.push_str(&format!("{name} exited with status {}.\n", t.status)),
        None => {}
    }
    text.extend(t.notes.iter().map(|n| format!("note: {n}\n")));
    text.extend(viewer.map(|path| format!("The trace for a viewer is {path}.\n")));
    text + "\n" + &t.report
}

pub(crate) fn project_command(s: &Session) -> Result<Answer> {
    let (ctx, line, offline) = (s.ctx, s.line, s.global.offline);
    let pick = match (line.one("member"), line.on("all")) {
        (Some(_), true) => return Err(Error::new(Code::InvalidArgument, "--member and --all exclude each other")),
        (Some(member), false) => Pick::Member(member.to_string()),
        (None, true) => Pick::All,
        (None, false) => Pick::Here,
    };
    let pick = with_bin(s, pick);
    let dir = ctx.cwd()?;
    // What the line leaves out comes first: it needs less of the host than the command does.
    let asked = match line.command.name {
        "add" => requirements(s, "a can to add", "there is no can to add", |n| Ok(n.libraries(&s.catalog()?.parsed)))?,
        "update" => requirements(s, "a dependency to update", "rack.toml has no dependency", |n| Ok(n.dependencies()))?,
        "remove" if line.all("cans").is_empty() => vec![s.chosen("cans", "a dependency to remove", false, "rack.toml has no dependency", Near::read(s).map(|n| n.dependencies()))?],
        "path" => what(line.one("what")).map(|_| vec![])?,
        _ => line.all("cans").to_vec(),
    };
    let m = s.manager()?;
    let e = env_of_line(s, m)?;
    match line.command.name {
        "add" => {
            let table = match (line.on("build"), line.on("test")) {
                (true, true) => return Err(Error::new(Code::InvalidArgument, "a can is added for the build script or for the tests, not for both at once: give --build or --test")),
                (true, false) => rack_workflow::Table::Build,
                (false, true) => rack_workflow::Table::Tests,
                (false, false) => rack_workflow::Table::Crate,
            };
            let r = rack_workflow::add(&e, &dir, &asked, table)?;
            // None where the can was there already, or is another member of the workspace.
            let licence = |n: &str, v: &str| r.brought.iter().find(|b| b.name == n && b.version == v).map(|b| b.license.clone());
            let of = |(n, v): &(String, String)| vec![("name", J::str(n)), ("minimum", J::str(v)), ("license", J::opt(&licence(n, v)))];
            let did = r.cans.iter().map(|(n, v)| format!("{n} {v} or later{}", licence(n, v).map(|l| format!(", under {l}")).unwrap_or_default())).collect::<Vec<_>>().join("; ");
            // A program that is passed on has nothing of what its tests alone use. What a build script uses may leave its own words in what it writes.
            let passed_on = if line.on("test") { &[][..] } else { &r.brought[..] };
            let asks = passed_on.iter().map(|b| (b, rack_licenses::Asks::of(&b.license))).filter(|(_, a)| !a.is_nothing()).collect::<Vec<_>>();
            let mut result = one_or_all(&r.cans, of, r.lock_stale);
            if let J::Obj(fields) = &mut result {
                let each = asks.iter().map(|(b, a)| J::obj([("name", J::str(&b.name)), ("version", J::str(&b.version)), ("license", J::str(&b.license)), ("asking", J::strs(&a.asking)), ("unknown", J::strs(&a.unknown))]));
                fields.push(("licencesThatAsk".into(), J::Arr(each.collect())));
                fields.push(("checkedWith".into(), checked_with_json(&r.checked_with)));
            }
            let said = asks.iter().filter_map(|(b, a)| a.remark(&format!("{} {}", b.name, b.version), &b.license));
            Ok(stale_note(said.fold(Answer::did(result, format!("rack.toml requires {did}")), Answer::more), r.lock_stale))
        }
        "remove" => {
            let r = rack_workflow::remove(&e, &dir, &asked)?;
            let of = |(n, removed): &(String, bool)| vec![("name", J::str(n)), ("removed", J::Bool(*removed))];
            let (gone, never): (Vec<_>, Vec<_>) = r.cans.iter().cloned().partition(|(_, removed)| *removed);
            let mut did = vec![];
            if !gone.is_empty() {
                did.push(format!("removed {} from rack.toml", names(&gone)));
            }
            if !never.is_empty() {
                did.push(format!("{} {} no dependency of rack.toml", names(&never), if never.len() == 1 { "is" } else { "are" }));
            }
            Ok(stale_note(Answer::did(one_or_all(&r.cans, of, r.lock_stale), did.join("; ")), r.lock_stale))
        }
        "update" => lock(s, &e, &dir, LockOptions { regenerate: false, update: asked, offline: false }),
        "lock" => lock(s, &e, &dir, LockOptions { regenerate: line.on("regenerate"), update: vec![], offline: false }),
        "deps" => rack_workflow::deps(&e, &dir).map(|r| deps(s, &r)),
        "fetch" => rack_workflow::fetch(&e, &dir).map(|r| {
            let result = J::obj([("toolchain", J::str(&r.toolchain)), ("cans", refs_json(&r.cans)), ("prepared", J::Bool(r.prepared))]);
            Answer::did(result, format!("toolchain {} and {} can(s) are ready for offline use", r.toolchain, r.cans.len()))
        }),
        "path" => {
            let at = rack_workflow::path(&e, &dir, &pick, what(line.one("what"))?)?;
            at.built_at.iter().for_each(|at| s.progress.note(format!("built at {}", rack_workflow::clock(*at))));
            let path = at.path.to_string_lossy().into_owned();
            Ok(Answer::shows(J::obj([("path", J::str(&path)), ("builtAt", at.built_at.map_or(J::Null, |at| J::str(rack_schema::format_time(at))))]), format!("{path}\n")))
        }
        "build" => rack_workflow::build(&e, &dir, &pick, offline).map(|r| built(&r)),
        "check" => check(s, &e, &dir, &pick),
        "doc" => {
            let out = line.one("out").map(|out| s.path("out", out)).transpose()?.map(|out| PathBuf::from(rack_publish::clean_path(&out.to_string_lossy())));
            let r = rack_workflow::doc(&e, &dir, &pick, offline, line.on("private"), out.as_deref())?;
            let path = |p: &Path| p.to_string_lossy().into_owned();
            let of = |c: &rack_workflow::Documented| J::obj([("name", J::str(&c.name)), ("version", J::str(&c.version)), ("own", J::Bool(c.part == Part::Own)), ("tests", J::Bool(c.part == Part::TestCan)), ("path", J::str(path(&c.path)))]);
            let result = J::obj([("path", J::str(path(&r.index))), ("crates", J::Arr(r.crates.iter().map(of).collect()))]);
            let named = |part: Part| r.crates.iter().filter(|c| c.part == part).map(|c| c.name.as_str()).collect::<Vec<_>>().join(", ");
            let cans = |part: Part, what: &str| Some(named(part)).filter(|names| !names.is_empty()).map(|names| format!("{what} {names}"));
            let with: Vec<String> = [cans(Part::Can, "its cans"), cans(Part::TestCan, "the cans of its tests")].into_iter().flatten().collect();
            let with = if with.is_empty() { String::new() } else { format!(", with {}", with.join(" and ")) };
            let a = Answer::did(result, format!("wrote the reference of {}{with}", named(Part::Own))).made(vec![path(&r.index)]);
            if line.on("open") {
                (ctx.browse)(&r.index).map_err(|e| match e {
                    Unshown::Failed(e) => Error::wrap(Code::Io, e, format!("the pages are written, and no browser could be started: open {} in one", r.index.display())),
                    Unshown::Closed(browser) => Error::new(Code::Io, format!("the pages are written to {}, which your browser, the snap {browser}, may not read", r.index.display()))
                        .hint("write them where it may: `rack doc --open --out ~/NAME-pages`"),
                })?;
            }
            Ok(a)
        }
        "test" => rack_workflow::test(&e, &dir, &pick, offline, line.one("name"), line.on("again")).map(|r| tested(&r)),
        _ => {
            let files = line.one("proof-files").map(|out| s.path("proof-files", out)).transpose()?.map(|out| rack_publish::clean_path(&out.to_string_lossy()));
            let r = rack_workflow::verify(&e, &dir, &pick, offline, files.as_deref().map(Path::new))?;
            let path = r.trust_report_path.to_string_lossy().into_owned();
            let rest = vec![("toolchain", J::str(&r.toolchain)), ("lockSha256", J::str(&r.lock_sha256)), ("proofsChecked", J::Bool(r.proofs_checked)), ("testsNotProved", J::strs(&r.tests_not_proved)), ("assumed", assumed_json(&r)), ("notWhole", J::strs(&r.over_foreign)), ("buildScripts", J::strs(&r.scripts)), ("trustReportPath", J::str(&path)), ("proofFilesPath", files.as_ref().map_or(J::Null, J::str))];
            let result = results(r.workspace, r.verified.iter().map(|name| (name, vec![])), rest);
            let made = [Some(path), files].into_iter().flatten().collect();
            let a = Answer::did(result, format!("checked every proof of {} from scratch with toolchain {}{}", r.verified.join(", "), r.toolchain, rack_workflow::without_tests_of(&r.tests_not_proved))).made(made);
            let a = verified_over(&r).into_iter().fold(a, Answer::more);
            Ok(a)
        }
    }
}

/// The foreign contracts that the proofs of each member take on trust.
fn assumed_json(r: &rack_workflow::VerifyResult) -> J {
    let of = |(name, a): (&String, &rack_workflow::Assumed)| J::obj([("by", J::str(name)), ("crate", J::str(&a.krate)), ("function", J::str(&a.function)), ("symbol", J::str(&a.symbol)), ("declaration", J::str(&a.declared))]);
    J::Arr(r.assumed.iter().flat_map(|(name, all)| all.iter().map(move |a| (name, a))).map(of).collect())
}

/// What rack verify says beside its result: on what the proofs rest that nothing here checks.
fn verified_over(r: &rack_workflow::VerifyResult) -> Vec<String> {
    let mut said = vec![];
    for (name, all) in r.assumed.iter().filter(|(_, all)| !all.is_empty()) {
        let mut crates: std::collections::BTreeMap<&str, Vec<&str>> = Default::default();
        all.iter().for_each(|a| crates.entry(&a.krate).or_default().push(&a.function));
        let functions: Vec<String> = crates.into_values().map(|functions| functions.join(", ")).collect();
        said.push(format!("the proofs of {name} take the contract{} of {} on trust, which {} foreign code: the trust report has {}", if all.len() == 1 { "" } else { "s" }, functions.join("; "), if all.len() == 1 { "is" } else { "are" }, if all.len() == 1 { "it" } else { "them" }));
    }
    said.extend(r.over_foreign.iter().map(|name| rack_workflow::not_whole_over_foreign(name)));
    if !r.scripts.is_empty() {
        said.push(format!("the build script{} of {} ran outside the sandbox", if r.scripts.len() == 1 { "" } else { "s" }, r.scripts.join(", ")));
    }
    said
}

/// What rack build says of what it built.
fn built(r: &rack_workflow::BuildResult) -> Answer {
    let path = |b: &rack_workflow::Built| b.artifact_path.to_string_lossy().into_owned();
    let of = |b: &rack_workflow::Built| {
        let mut members = vec![("target", J::str(&b.target)), ("artifactPath", J::str(path(b))), ("unchangedSince", b.unchanged_since.map_or(J::Null, |at| J::str(rack_schema::format_time(at)))), ("verdict", b.verdict.map_or(J::Null, J::Bool))];
        // Only a macOS program's verdict says how far it reaches.
        members.extend(b.reach.as_ref().map(|r| {
            let threads = r.starts_threads.then(|| ("threadNotes", J::strs(r.thread_notes())));
            ("reach", J::obj([("target", J::str(&r.target)), ("startsThreads", J::Bool(r.starts_threads)), ("notes", J::strs(&r.notes))].into_iter().chain(threads)))
        }));
        members
    };
    let result = results(r.workspace, r.built.iter().map(|b| (&b.name, of(b))), vec![("toolchain", J::str(&r.toolchain)), ("proofsChecked", J::Bool(r.proofs_checked)), ("proofResults", counts_json(r.results)), ("notProved", not_proved_json(&r.not_proved)), ("checkedWith", left_out_json(&r.not_proved)), ("testsNotProved", J::strs(&r.tests_not_proved))]);
    let taken = r.results.as_ref().and_then(|c| taken(c, "rack verify"));
    let names = r.built.iter().filter(|b| b.unchanged_since.is_none()).map(|b| b.name.as_str()).collect::<Vec<_>>().join(", ");
    let without = rack_workflow::without_tests_of(&r.tests_not_proved);
    let made = (!names.is_empty()).then(|| match (r.not_proved.is_empty(), taken.is_some()) {
        (false, _) => format!("built {names}: your own proofs are checked, not those of {}{without}", libraries(&r.not_proved)),
        (true, true) => format!("built {names}{without}"),
        (true, false) => format!("built {names}, every proof checked{without}"),
    });
    let unchanged = r.built.iter().filter_map(|b| Some(format!("{} has not changed since the build at {}", b.name, rack_workflow::clock(b.unchanged_since?))));
    let a = Answer::did(result, made.into_iter().chain(unchanged).collect::<Vec<_>>().join("; ")).made(r.built.iter().map(path).collect());
    let a = taken.into_iter().fold(a, Answer::more);
    let partly: Vec<&str> = r.built.iter().filter(|b| b.verdict == Some(false) && !b.over_foreign).map(|b| b.name.as_str()).collect();
    let a = r.built.iter().filter(|b| b.over_foreign).fold(a, |a, b| a.more(rack_workflow::not_whole_over_foreign(&b.name)));
    let programs = partly.join(", ");
    if let Some(said) = rack_workflow::no_part_of_it(&r.not_proved, &r.toolchain, "`rack verify`") {
        return a.more(if partly.is_empty() { said } else { format!("{said}, and then `rack build` proves {programs} as a whole") });
    }
    if partly.is_empty() {
        return a;
    }
    // Where something was built, the line above names them.
    a.more(if r.built.iter().any(|b| b.unchanged_since.is_none()) {
        format!("{programs} as a whole is not proved, since those libraries are not: `rack verify` proves them here, and then `rack build` proves the whole")
    } else {
        rack_workflow::not_whole(&programs, &r.not_proved, rack_workflow::PROVE_WHOLE)
    })
}

fn libraries(cans: &[rack_workflow::NotProved]) -> String {
    cans.iter().map(|c| c.name.as_str()).collect::<Vec<_>>().join(", ")
}

/// The libraries whose proofs were not part of a run, each with the platforms that have them.
pub(crate) fn not_proved_json(cans: &[rack_workflow::NotProved]) -> J {
    J::Arr(cans.iter().map(|c| J::obj([("name", J::str(&c.name)), ("version", J::str(&c.version)), ("provedOn", J::strs(&c.platforms))])).collect())
}

/// The cans that the registry checked with another toolchain than the one that runs, each with the nearest that it was checked with.
pub(crate) fn checked_with_json(cans: &[rack_workflow::CheckedWith]) -> J {
    J::Arr(cans.iter().map(|c| J::obj([("name", J::str(&c.name)), ("version", J::str(&c.version)), ("toolchain", J::str(&c.toolchain))])).collect())
}

/// Those of them whose proofs were not part of a run.
pub(crate) fn left_out_json(cans: &[rack_workflow::NotProved]) -> J {
    checked_with_json(&cans.iter().filter_map(rack_workflow::NotProved::as_checked_with).collect::<Vec<_>>())
}

/// How many proof steps ran and how many results were taken, or null where none could be.
pub(crate) fn counts_json(c: Option<rack_workflow::Counts>) -> J {
    let count = |n: usize| J::Int(n as i64);
    c.map_or(J::Null, |c| J::obj([("proved", count(c.proved)), ("taken", count(c.taken)), ("imported", count(c.imported)), ("published", count(c.published))]))
}

/// What rack test says of the tests that passed, and, when they were named, of those that did not run.
fn tested(r: &rack_workflow::TestResult) -> Answer {
    let count = |n: usize| J::Int(n as i64);
    let of = |t: &rack_workflow::Tested| vec![("target", t.target.as_deref().map_or(J::Null, J::str)), ("tests", J::strs(&t.tests)), ("notRun", count(t.left_out)), ("unchangedSince", t.unchanged_since.map_or(J::Null, |at| J::str(rack_schema::format_time(at))))];
    let result = results(r.workspace, r.tested.iter().map(|t| (&t.name, of(t))), vec![("passed", J::Bool(r.passed)), ("only", J::opt(&r.only)), ("notProved", not_proved_json(&r.not_proved)), ("checkedWith", left_out_json(&r.not_proved)), ("testsNotProved", J::strs(&r.tests_not_proved))]);
    let of_one = |t: &rack_workflow::Tested| {
        let (ran, all) = (t.tests.len(), t.tests.len() + t.left_out);
        let count = if r.only.is_some() { format!("{ran} of {all}") } else { ran.to_string() };
        format!("{}: {count} test{}", t.name, if all == 1 { "" } else { "s" })
    };
    let say = |all: Vec<&rack_workflow::Tested>, passed: &str| {
        let (ran, none): (Vec<_>, Vec<_>) = all.into_iter().partition(|t| t.target.is_some());
        let ran = (!ran.is_empty()).then(|| format!("{} {passed}", ran.into_iter().map(of_one).collect::<Vec<_>>().join(", ")));
        let none = (!none.is_empty()).then(|| format!("{} {} no tests", none.iter().map(|t| t.name.as_str()).collect::<Vec<_>>().join(", "), if none.len() == 1 { "has" } else { "have" }));
        ran.into_iter().chain(none).collect::<Vec<_>>().join("; ")
    };
    let now: Vec<_> = r.tested.iter().filter(|t| t.unchanged_since.is_none()).collect();
    let ran_now = !now.is_empty();
    let how = if r.not_proved.is_empty() { "every proof checked".to_string() } else { format!("your own proofs checked, not those of {}", libraries(&r.not_proved)) };
    let how = how + &rack_workflow::without_tests_of(&r.tests_not_proved);
    let mut said = if ran_now { vec![format!("{}, {how}", say(now, "passed"))] } else { vec![] };
    for t in &r.tested {
        let Some(at) = t.unchanged_since.map(rack_workflow::clock) else { continue };
        said.push(format!("{}, and nothing has changed since", if t.target.is_some() { say(vec![t], &format!("passed at {at}")) } else { format!("{} had no tests at {at}", t.name) }));
    }
    let a = Answer::did(result, said.join("; "));
    let a = if r.tested.iter().any(|t| t.unchanged_since.is_some() && t.target.is_some()) { a.more("`rack test --again` runs them again") } else { a };
    if r.only.is_none() {
        return a;
    }
    let names: Vec<&str> = r.tested.iter().flat_map(|t| &t.tests).map(String::as_str).collect();
    let a = a.more(format!("{} {}", if ran_now { "ran" } else { "passed then:" }, rack_workflow::listed(&names)));
    match r.tested.iter().map(|t| t.left_out).sum() {
        0 => a,
        left => a.more(rack_workflow::did_not_run(left)),
    }
}

/// The result of a command on one can or several: one's own fields at the top, or a list of each.
fn one_or_all<T>(cans: &[T], of: impl Fn(&T) -> Vec<(&'static str, J)>, stale: bool) -> J {
    let mut fields = match cans {
        [one] => of(one),
        all => vec![("cans", J::Arr(all.iter().map(|c| J::obj(of(c))).collect()))],
    };
    fields.push(("lockStale", J::Bool(stale)));
    J::obj(fields)
}

/// Locks; where a generated file was edited by hand, a person says whether to replace it.
fn lock(s: &Session, e: &Env, dir: &Path, opts: LockOptions) -> Result<Answer> {
    let r = match rack_workflow::lock(e, dir, &opts) {
        // The one failure of a lock that names files is of those that were edited.
        Err(err) if !opts.regenerate && opts.update.is_empty() && err.code == Code::InvalidManifest && err.text("files").is_some() => {
            let files = err.text("files").unwrap_or_default().replace(',', " and ");
            let keep = Choice { value: "keep".into(), what: "leave the edit as it is, and lock nothing".into() };
            let replace = Choice { value: "replace".into(), what: "generate it again, and keep a copy of the edit".into() };
            match s.confirm(&format!("what to do about {files}, which was edited by hand"), keep, replace)? {
                Some(true) => {
                    s.answered("regenerate", "");
                    rack_workflow::lock(e, dir, &LockOptions { regenerate: true, ..opts })?
                }
                _ => return Err(err),
            }
        }
        done => done?,
    };
    let mut text = String::new();
    for p in &r.cans {
        let digest = if s.verbose() { format!("  {}", p.sha256) } else { String::new() };
        text.push_str(&format!("{}@{}{digest}\n", p.name, p.version));
    }
    let result = J::obj([("toolchain", J::str(&r.toolchain)), ("catalogSequence", J::Int(r.catalog_sequence)), ("cans", refs_json(&r.cans)), ("lockSha256", J::str(&r.lock_sha256)), ("checkedWith", checked_with_json(&r.checked_with)), ("notTaken", not_taken(&r.not_taken))]);
    let a = Answer::did(result, format!("locked {} can(s) from catalog {} for toolchain {}", r.cans.len(), r.catalog_sequence, r.toolchain)).text(text);
    Ok(if s.verbose() { a.more(format!("rack.lock sha256 {}", r.lock_sha256)) } else { a })
}

fn deps(s: &Session, r: &rack_workflow::DepsResult) -> Answer {
    let requires = |deps: &BTreeMap<String, String>| deps.iter().map(|(d, v)| format!("             requires {d}@{v}\n")).collect::<String>();
    let only_for = |deps: &BTreeMap<String, String>, what: &str| deps.iter().map(|(d, v)| format!("             requires {d}@{v} for its {what}\n")).collect::<String>();
    let mut text = format!("toolchain {}\n", r.toolchain);
    for m in &r.members {
        text.push_str(&format!("member     {}@{}  {}\n{}{}{}", m.name, m.version, m.folder, requires(&m.dependencies), only_for(&m.build_dependencies, "build script"), only_for(&m.test_dependencies, "tests")));
    }
    if r.cans.is_empty() {
        text.push_str("no can\n");
    }
    for p in &r.cans {
        let digest = if s.verbose() { format!("  {}", p.sha256) } else { String::new() };
        text.push_str(&format!("{:<10} {}@{}{digest}\n{}", p.label.to_string(), p.name, p.version, requires(&p.dependencies)));
    }
    let can = |p: &rack_workflow::DepsEntry| {
        J::obj([("name", J::str(&p.name)), ("version", J::str(&p.version)), ("sha256", J::str(&p.sha256)), ("label", J::str(p.label.to_string())), ("dependencies", J::map(&p.dependencies))])
    };
    let mut j = vec![("toolchain", J::str(&r.toolchain)), ("cans", J::Arr(r.cans.iter().map(can).collect()))];
    if !r.members.is_empty() {
        let member = |m: &rack_workflow::DepsMember| J::obj([("name", J::str(&m.name)), ("version", J::str(&m.version)), ("folder", J::str(&m.folder)), ("dependencies", J::map(&m.dependencies)), ("buildDependencies", J::map(&m.build_dependencies)), ("testDependencies", J::map(&m.test_dependencies))]);
        j.push(("members", J::Arr(r.members.iter().map(member).collect())));
    }
    Answer::shows(J::obj(j), text)
}

/// The hint of a check whose first failure is a function's open goals: that function's own check is the quickest way
/// round. It says what the command takes for a name, as its help does.
fn named_check(failures: &[rack_failure::Failure]) -> Option<String> {
    let [rack_failure::Failure::Compiler { message, goals, .. }, ..] = failures else { return None };
    let function = message.split('`').nth(1).filter(|_| !goals.is_empty())?;
    Some(format!("`rack check {function}` checks only the functions whose names start with {function}, and what they use"))
}

/// A failed check with that hint, unless it was for a name already. What rack says of the cause comes before it.
fn with_named_check(err: Error, only: Option<&str>) -> Error {
    let Some(named) = named_check(&err.failures).filter(|_| only.is_none()) else { return err };
    let hint = err.hinted().map_or(named.clone(), |said| format!("{said}. {named}"));
    err.hint(hint)
}

fn check(s: &Session, e: &Env, dir: &Path, pick: &Pick) -> Result<Answer> {
    let only = s.line.one("name");
    let r = rack_workflow::check(e, dir, pick, s.global.offline, only).map_err(|err| with_named_check(err, only))?;
    let whose = r.checked.iter().map(|(name, _)| name.as_str()).collect::<Vec<_>>().join(", ");
    let what = match &r.only {
        Some(name) => format!("the functions of {whose} whose names start with {name}"),
        None => format!("{whose}, tests included"),
    };
    let rest = vec![("only", J::opt(&r.only)), ("toolchain", J::str(&r.toolchain)), ("openGoals", J::Int(0)), ("proofsChecked", J::Bool(false))];
    let result = results(r.workspace, r.checked.iter().map(|(name, target)| (name, vec![("target", J::str(target))])), rest);
    Ok(Answer::did(result, format!("no open goals in {what}")).more("a quick check is not a build: `rack build` checks every proof"))
}

/// What a build's summary says of the proof results that it took, when it took any; `all` is the command that takes none.
pub(crate) fn taken(c: &rack_workflow::Counts, all: &str) -> Option<String> {
    let from = [(c.taken - c.imported - c.published, "of your earlier builds"), (c.imported, "you imported"), (c.published, "the registry publishes")];
    let from: Vec<String> = from.iter().filter(|(n, _)| *n > 0).map(|(n, what)| format!("{n} {what}")).collect();
    let steps = |n: usize| format!("{n} proof step{}", if n == 1 { "" } else { "s" });
    (c.taken > 0).then(|| format!("proved {} and took the results of {}: {}; `{all}` proves everything itself", steps(c.proved), steps(c.taken), from.join(", ")))
}

pub(crate) fn proofs(s: &Session, sub: &str) -> Result<Answer> {
    let bad = |m: String| Error::new(Code::InvalidArgument, m);
    let digest = s.line.one("sha256");
    if let Some(d) = digest.filter(|d| !rack_transport::is_digest(d)) {
        return Err(bad(format!("--sha256 {} is not a SHA-256 digest: 64 of 0-9 and a-f", rack_publish::go_quote(d))));
    }
    if sub == "remove" && s.line.on("imported") == s.line.on("all") {
        return Err(bad("proofs remove needs one of --imported and --all".into()));
    }
    // What the line leaves out comes first: it needs less of the host than the command does.
    let named = match sub {
        "export" => s.typed("out", "The file for the proof results", "a new file")?,
        "import" => s.typed("file", "The file with the proof results", "one that rack proofs export wrote")?,
        _ => String::new(),
    };
    let path = match sub {
        "export" => s.path("out", &named)?,
        "import" => s.path("file", &named)?,
        _ => PathBuf::new(),
    };
    let m = s.manager()?;
    let env = workflow_env(s.ctx, m)?;
    let moved = |r: &rack_workflow::Moved| J::obj([("sha256", J::str(&r.sha256)), ("toolchainArchiveSha256", J::str(&r.toolchain_archive_sha256)), ("records", J::Int(r.records as i64)), ("bytes", J::Int(r.bytes as i64))]);
    Ok(match sub {
        "export" => {
            let r = rack_workflow::proofs_export(&env, &s.ctx.cwd()?, &path)?;
            Answer::did(moved(&r), format!("exported {} proof results", r.records)).made(vec![path.to_string_lossy().into_owned()]).more(format!("the file's SHA-256 is {}", r.sha256))
        }
        "import" => {
            let r = rack_workflow::proofs_import(&env, &path, digest)?;
            Answer::did(moved(&r), format!("imported {} proof results", r.records)).more("a build takes them where they fit, and `rack verify` never does")
        }
        _ => {
            let r = rack_workflow::proofs_remove(&env, s.line.on("imported"))?;
            let result = J::obj([("removedBytes", J::Int(r.removed_bytes as i64)), ("retainedBytes", J::Int(r.retained_bytes as i64))]);
            Answer::did(result, format!("removed {} of proof results; {} are kept", size(r.removed_bytes), size(r.retained_bytes)))
        }
    })
}

/// A size for a person.
pub(crate) fn size(bytes: u64) -> String {
    if bytes < 1_000_000 { format!("{bytes} bytes") } else { format!("{:.1} MB", bytes as f64 / 1e6) }
}

/// Whose a project's folder in the cache is, for a person.
pub(crate) fn whose(project: Option<&PathBuf>, folder: &Path) -> String {
    project.map_or_else(|| format!("a project that {} does not name", folder.display()), |p| p.display().to_string())
}

pub(crate) fn cache_list(s: &Session) -> Result<Answer> {
    let l = rack_workflow::cache_list(s.manager()?)?;
    let int = |bytes: u64| J::Int(bytes as i64);
    let of = |p: &rack_workflow::Listed| {
        J::obj([
            ("project", p.project.as_ref().map_or(J::Null, |p| J::str(p.to_string_lossy()))),
            ("folder", J::str(p.folder.to_string_lossy())),
            ("there", J::Bool(p.there)),
            ("lastUsed", p.used.map_or(J::Null, |at| J::str(rack_schema::format_time(at)))),
            ("builtBytes", int(p.built_bytes)),
            ("checksBytes", int(p.checks_bytes)),
            ("bytes", int(p.bytes)),
        ])
    };
    let result = J::obj([
        ("projects", J::Arr(l.projects.iter().map(of).collect())),
        ("archivesBytes", int(l.archives_bytes)),
        ("preparedBytes", int(l.prepared_bytes)),
        ("proofResultsBytes", int(l.proofs_bytes)),
        ("replacedFiles", int(l.replaced_files)),
        ("replacedPath", J::str(l.replaced.to_string_lossy())),
    ]);
    let mut rows = vec![["PROJECT".to_string(), "LAST USED".into(), "BUILT".into(), "CHECKS".into(), "TOTAL".into()]];
    for p in &l.projects {
        let gone = if p.there { "" } else { " (gone)" };
        rows.push([format!("{}{gone}", whose(p.project.as_ref(), &p.folder)), p.used.map_or("not known".into(), rack_workflow::clock), size(p.built_bytes), size(p.checks_bytes), size(p.bytes)]);
    }
    let width = |n: usize| rows.iter().map(|r| r[n].chars().count()).max().unwrap_or(0);
    let widths = [width(0), width(1), width(2), width(3), width(4)];
    let mut text = String::new();
    if !l.projects.is_empty() {
        for [project, used, built, checks, total] in &rows {
            text.push_str(&format!("{project:<0$}  {used:<1$}  {built:>2$}  {checks:>3$}  {total:>4$}\n", widths[0], widths[1], widths[2], widths[3], widths[4]));
        }
    }
    text.push_str(&format!("For all projects: archives {}, prepared toolchains {}, proof results {}\n", size(l.archives_bytes), size(l.prepared_bytes), size(l.proofs_bytes)));
    if l.replaced_files > 0 {
        text.push_str(&format!("Copies of files edited by hand: {} in {}, which rack never clears\n", l.replaced_files, l.replaced.display()));
    }
    Ok(Answer::shows(result, text))
}

/// The projects whose folders a prune is told to clear, if it is told any.
fn which(s: &Session) -> Result<Option<Which>> {
    match (s.line.on("here"), s.line.one("project"), s.line.on("all")) {
        (false, None, false) => Ok(None),
        (true, None, false) => Ok(Some(Which::At(rack_project::locate(&s.ctx.cwd()?)?.top))),
        (false, Some(path), false) => Ok(Some(Which::At(s.path("project", path)?))),
        (false, None, true) => Ok(Some(Which::All)),
        _ => Err(Error::new(Code::InvalidArgument, "--here, --project and --all exclude each other")),
    }
}

pub(crate) fn cache_prune(s: &Session) -> Result<Answer> {
    let which = which(s)?;
    let e = workflow_env(s.ctx, s.manager()?)?;
    let r = match &which {
        None => rack_workflow::cache_prune(&e)?,
        Some(which) => rack_workflow::clear_projects(&e, which)?,
    };
    let (mut lines, mut projects) = (vec![], vec![]);
    for p in &r.projects {
        let who = whose(p.project.as_ref(), &p.folder);
        let (mut bytes, mut stays, mut why) = (0, vec![], J::Null);
        match &p.cleared {
            Cleared::Left(reason) => {
                let said = match reason {
                    StaysWhy::Unknown => "nobody can tell whose it is: `rack cache prune --all` clears it",
                    StaysWhy::There => "the project is there",
                    StaysWhy::Recent => "the project was used in the last 7 days",
                    StaysWhy::InUse => "a command is using it",
                    StaysWhy::NothingMore => "nothing more may go",
                };
                lines.push(format!("left what rack keeps for {who}: {said}"));
                (stays, why) = (vec![p.folder.clone()], J::str(said));
            }
            Cleared::Gone { bytes: went, finished, change, editor } => {
                bytes = *went;
                if !finished.is_empty() {
                    lines.push(format!("finished a change of {} in {who}, which rack was cut off in", finished.join(" and ")));
                }
                if *went > 0 {
                    lines.push(format!("cleared what rack kept for {who}, {}", size(*went)));
                }
                if let Some(c) = change {
                    s.progress.warning(rack_workflow::told_of(c));
                    stays.push(c.at.clone());
                }
                if let Some(at) = editor {
                    lines.push(format!("left {}, which an editor has open", at.display()));
                    stays.push(at.clone());
                }
            }
        }
        projects.push(J::obj([
            ("project", p.project.as_ref().map_or(J::Null, |p| J::str(p.to_string_lossy()))),
            ("removedBytes", J::Int(bytes as i64)),
            ("left", J::strs(&stays.iter().map(|p| p.to_string_lossy().into_owned()).collect::<Vec<_>>())),
            ("why", why),
        ]));
    }
    let result = J::obj([("removedBytes", J::Int(r.removed_bytes as i64)), ("retainedBytes", J::Int(r.retained_bytes as i64)), ("projects", J::Arr(projects))]);
    // Named projects are cleared alone, so what is told of the rest is only of the projects'.
    let keeps = if which.is_none() { "the cache keeps" } else { "for projects it keeps" };
    Ok(lines.into_iter().fold(Answer::did(result, format!("removed {}; {keeps} {}", size(r.removed_bytes), size(r.retained_bytes))), Answer::more))
}

/// The recipe that a can is made by, when the line gives one.
fn recipe(s: &Session) -> Result<Option<PathBuf>> {
    s.line.one("recipe").map(|file| s.path("recipe", file)).transpose()
}

/// What an author's own BUILD.bazel says and rack does not take over.
fn not_taken(all: &[rack_project::NotTaken]) -> J {
    J::Arr(all.iter().map(|n| J::obj([("file", J::str(&n.file)), ("line", n.line.map_or(J::Null, |line| J::Int(line as i64))), ("name", J::opt(&n.name)), ("why", J::str(&n.why))])).collect())
}

/// What a can would have of its author's files and cannot hold.
pub(crate) fn not_held(all: &[rack_publish::NotHeld]) -> J {
    J::Arr(all.iter().map(|n| J::obj([("path", J::str(&n.path)), ("atRoot", J::Bool(n.at_root)), ("why", J::str(&n.why))])).collect())
}

/// The attributes of the author's BUILD.bazel that the line names as left out of a recipe's can.
fn leave_out(s: &Session) -> Result<Vec<String>> {
    let Some(names) = s.line.one("leave-out") else { return Ok(vec![]) };
    if s.line.one("recipe").is_none() {
        return Err(Error::new(Code::InvalidArgument, "--leave-out is for --recipe: it names what the can goes without of the BUILD.bazel of a crate's author"));
    }
    Ok(names.split(',').map(str::to_string).collect())
}

/// The members that rack can prepare is asked for, where it is for several.
fn together(s: &Session) -> Result<Option<Together>> {
    let which = match (s.line.on("all"), s.line.one("member")) {
        (true, Some(_)) => return Err(Error::new(Code::InvalidArgument, "--all is every member: leave --member out")),
        (true, None) => Together::All,
        (false, Some(names)) => Together::Named(names.split(',').map(str::to_string).collect()),
        (false, None) => return Ok(None),
    };
    if s.line.one("recipe").is_some() {
        return Err(Error::new(Code::InvalidArgument, "a recipe packages one crate: leave --all and --member out"));
    }
    Ok(Some(which))
}

/// `floor 0.1.0 and mid 0.2.0`.
fn named(all: &[(String, String)]) -> String {
    let all: Vec<String> = all.iter().map(|(name, version)| format!("{name} {version}")).collect();
    match &all[..] {
        [] => String::new(),
        [one] => one.clone(),
        [first @ .., last] => format!("{} and {last}", first.join(", ")),
    }
}

/// A member's version, with what was checked of it and what was not, or why it was not prepared.
fn said_of(m: &rack_workflow::Checked) -> String {
    let what = match &m.outcome {
        Outcome::Published => "published in this version already, so there is nothing to prepare".into(),
        Outcome::Waits(awaited) => format!("not checked: it uses {}, which {} neither published nor prepared here", named(awaited), if awaited.len() == 1 { "is" } else { "are" }),
        Outcome::Refused(err) => format!("refused: {err}"),
        Outcome::Prepared { first, tests, pushed, .. } => {
            let tests = if *tests { "its tests passed" } else { "it has no tests" };
            let first = if first.is_empty() { String::new() } else { format!(", with {} as prepared here: the registry takes {} first", named(first), if first.len() == 1 { "that" } else { "those" }) };
            let pushed = match pushed {
                Some(true) => "",
                Some(false) => ". Not pushed: no branch or tag of its repository is known here to have the commit",
                None => ". It is in no repository on GitHub, so it has no table",
            };
            format!("every proof checked, and {tests}{first}{pushed}")
        }
    };
    format!("{}: {what}", m.version)
}

/// Prepares several members of a workspace. The tables are the answer's text, in the order in which the registry takes them.
fn prepare_together(e: &Env, dir: &Path, which: &Together, out: &Path) -> Result<Answer> {
    let members = rack_workflow::can_prepare_together(e, dir, which, out)?;
    let (mut tables, mut made, mut each) = (String::new(), vec![], vec![]);
    for m in &members {
        let mut fields = vec![("name", J::str(&m.name)), ("version", J::str(&m.version)), ("folder", J::str(&m.folder))];
        match &m.outcome {
            Outcome::Prepared { made: r, first, tests, pushed } => {
                let version = r.version.as_ref().map(|(p, _)| p.to_string_lossy().into_owned());
                fields.extend([("state", J::str("prepared")), ("archivePath", J::str(r.archive_path.to_string_lossy())), ("versionPath", J::opt(&version)), ("sha256", J::str(&r.sha256))]);
                fields.extend([("uses", J::Arr(first.iter().map(|(name, _)| J::str(name)).collect())), ("tests", J::Bool(*tests)), ("pushed", pushed.map_or(J::Null, J::Bool))]);
                if let Some((_, table)) = &r.version {
                    tables.push_str(&format!("# cans/{}.toml\n{table}\n", m.name));
                }
                made.extend(version);
            }
            _ => fields.push(("state", J::str("published"))),
        }
        each.push(J::obj(fields));
    }
    let names = |of: fn(&Outcome) -> bool| members.iter().filter(|m| of(&m.outcome)).map(|m| m.name.as_str()).collect::<Vec<_>>();
    let (prepared, lacking) = (names(|o| matches!(o, Outcome::Prepared { .. })), names(|o| matches!(o, Outcome::Refused(_) | Outcome::Waits(_))));
    if let Some(m) = members.iter().find(|m| matches!(m.outcome, Outcome::Refused(_) | Outcome::Waits(_))) {
        let code = match &m.outcome {
            Outcome::Refused(err) => err.code,
            _ => Code::Policy,
        };
        let mut err = Error::new(code, format!("{} of {} members {} not prepared: {}", lacking.len(), members.len(), if lacking.len() == 1 { "is" } else { "are" }, lacking.join(", ")));
        for m in &members {
            err = err.with(m.name.clone(), said_of(m));
        }
        if !prepared.is_empty() {
            err = err.with("prepared", prepared.join(",")).with("out", out.to_string_lossy());
        }
        return Err(err);
    }
    let done = Answer::did(J::obj([("members", J::Arr(each))]), format!("prepared {}", if prepared.len() == 1 { "1 can".into() } else { format!("{} cans", prepared.len()) })).made(made).text(tables);
    let done = members.iter().fold(done, |a, m| a.more(format!("{} {}", m.name, said_of(m))));
    Ok(if prepared.is_empty() { done } else { done.more("add each table to its can's entry in the index of cans, all in one pull request: the registry takes them in this order") })
}

pub(crate) fn can_prepare(s: &Session) -> Result<Answer> {
    let which = together(s)?;
    let out = s.typed("out", "The folder for the can's archive and its table for the index", "outside the project, new or empty")?;
    let out = s.path("out", &out)?;
    let m = s.manager()?;
    let left_out = leave_out(s)?;
    let downloads = s.line.one("downloads").map(|dir| s.path("downloads", dir)).transpose()?;
    // It shows what the registry will see, so it has the registry's limits.
    let (e, dir) = (Env { downloads: downloads.as_deref(), ..registry_env(s.ctx, m)? }, s.ctx.cwd()?);
    if let Some(which) = which {
        return prepare_together(&e, &dir, &which, &out);
    }
    let r = match recipe(s)? {
        None => rack_workflow::can_prepare(&e, &dir, &out)?,
        Some(recipe) => rack_workflow::can_prepare_by_recipe(&e, &dir, &recipe, &left_out, &out)?,
    };
    let archive = r.archive_path.to_string_lossy().into_owned();
    let version = r.version.as_ref().map(|(p, _)| p.to_string_lossy().into_owned());
    let result = J::obj([("archivePath", J::str(&archive)), ("versionPath", J::opt(&version)), ("sha256", J::str(&r.sha256)), ("notTaken", not_taken(&r.not_taken))]);
    let a = Answer::did(result, "prepared the can").made([Some(archive), version].into_iter().flatten().collect());
    Ok(match &r.version {
        Some((_, table)) => a.text(table.clone()).more("add this table to the can's entry in the index of cans, by a pull request"),
        None => a.more("it is in no repository on GitHub, so there is nothing for the index of cans to name"),
    })
}

pub(crate) fn can_list(s: &Session) -> Result<Answer> {
    let dir = s.ctx.cwd()?;
    let left_out = leave_out(s)?;
    let list = match recipe(s)? {
        None => rack_workflow::can_list(&dir)?,
        Some(recipe) => rack_workflow::can_list_by_recipe(&dir, &recipe, &left_out)?,
    };
    let (repository, commit, differences) = match &list.compared {
        Compared::NoRepository => (false, J::Null, &[][..]),
        Compared::NoCommit => (true, J::Null, &[][..]),
        Compared::Commit { commit, differences } => (true, J::str(commit), differences.as_slice()),
    };
    let result = J::obj([
        ("name", J::str(&list.name)),
        ("version", J::str(&list.version)),
        ("files", J::Arr(list.tree.files.iter().map(|f| J::obj([("path", J::str(&f.path)), ("sizeBytes", J::Int(f.data.len() as i64))])).collect())),
        ("leftOut", J::strs(&list.left_out)),
        ("notHeld", not_held(&list.not_held)),
        ("fromRoot", J::strs(&list.from_root)),
        ("repository", J::Bool(repository)),
        ("commit", commit),
        ("notAsCommitted", J::Arr(differences.iter().map(|d| J::obj([("path", J::str(&d.path)), ("state", J::str(d.state.name()))])).collect())),
    ]);
    Ok(Answer::shows(result, can_list_text(&list, differences)))
}

fn can_list_text(list: &CanList, differences: &[Difference]) -> String {
    let mut b = format!("{}@{} holds:\n", list.name, list.version);
    for f in &list.tree.files {
        let from = if list.from_root.contains(&f.path) { "  (from the root of the repository)" } else { "" };
        b.push_str(&format!("  {}{from}\n", f.path));
    }
    if !list.left_out.is_empty() || !list.not_held.is_empty() {
        b.push_str("not in the can:\n");
        for p in &list.left_out {
            // The can has a file of this name that rack made of the recipe.
            let whose = if list.tree.get(p).is_some() { "  (the author's own)" } else { "" };
            b.push_str(&format!("  {p}{whose}\n"));
        }
        for n in &list.not_held {
            b.push_str(&format!("  {}\n", n.told()));
        }
    }
    if let Some(remark) = rack_publish::no_licence_remark(&list.tree) {
        b.push_str(&format!("{remark}\n"));
    }
    match &list.compared {
        Compared::NoRepository => b.push_str("The project is in no git repository: rack can prepare packs the files as they are here.\n"),
        Compared::NoCommit => b.push_str("The repository has no commit yet: rack can prepare refuses the can until its files are committed.\n"),
        Compared::Commit { .. } if differences.is_empty() => {}
        Compared::Commit { .. } => {
            b.push_str("rack can prepare refuses the can until these are as committed:\n");
            for d in differences {
                b.push_str(&format!("  {} {}\n", d.path, d.state.text()));
            }
        }
    }
    b
}

#[cfg(test)]
mod tests {
    use super::*;

    // The hint names what the command takes, in the words of its help, so that neither says less than the other.
    #[test]
    fn a_failed_checks_hint_says_what_a_named_check_takes() {
        let failed = |goals| rack_failure::Failure::Compiler { message: "`is_space` has goals that its tactic doesn't prove".into(), place: None, goals, text: String::new(), advice: String::new(), more_goals: 0, note: String::new() };
        let goal = rack_failure::Goal { name: "returns".into(), line: Some(435), text: String::new(), parts: rack_failure::GoalParts::default() };
        let takes = crate::commands::Command::named("check").unwrap().params[0].what.strip_prefix("check ").unwrap();
        assert_eq!(named_check(&[failed(vec![goal])]).unwrap(), format!("`rack check is_space` checks {}", takes.replace("NAME", "is_space")));
        assert_eq!(named_check(&[failed(vec![])]), None);
        assert_eq!(named_check(&[]), None);
    }

    #[test]
    fn what_rack_says_of_a_failed_checks_cause_stays_before_the_hint_of_a_named_check() {
        let goal = rack_failure::Goal { name: "returns".into(), line: None, text: String::new(), parts: rack_failure::GoalParts::default() };
        let err = || {
            let mut err = Error::new(Code::ProofFailed, "a proof does not check");
            err.failures = vec![rack_failure::Failure::Compiler { message: "`f` has goals".into(), place: None, goals: vec![goal.clone()], text: String::new(), advice: String::new(), more_goals: 0, note: String::new() }];
            err
        };
        const NAMED: &str = "`rack check f` checks only the functions whose names start with f, and what they use";
        assert_eq!(with_named_check(err(), None).hinted(), Some(NAMED));
        assert_eq!(with_named_check(err().hint("write it"), None).hinted(), Some(format!("write it. {NAMED}").as_str()));
        assert_eq!(with_named_check(err().hint("write it"), Some("f")).hinted(), Some("write it"));
    }

    #[test]
    fn a_test_by_name_says_what_ran_and_that_not_every_test_did() {
        let of = |name: &str, tests: &[&str], left_out| rack_workflow::Tested { name: name.into(), target: Some(format!("//:{name}_test")), tests: tests.iter().map(|t| t.to_string()).collect(), left_out, unchanged_since: None };
        let result = |workspace, tested, only: Option<&str>| tested_text(&rack_workflow::TestResult { workspace, tested, passed: true, only: only.map(str::to_string), not_proved: vec![], tests_not_proved: vec![] });
        let (did, more, json) = result(false, vec![of("wire", &["wire::adds"], 4)], Some("adds"));
        assert_eq!(did, "wire: 1 of 5 tests passed, every proof checked");
        assert_eq!(more, ["ran wire::adds", "4 other tests did not run: `rack test` runs them all"]);
        assert_eq!(json, "{\"target\":\"//:wire_test\",\"tests\":[\"wire::adds\"],\"notRun\":4,\"unchangedSince\":null,\"passed\":true,\"only\":\"adds\",\"notProved\":[],\"checkedWith\":[],\"testsNotProved\":[]}\n");
        let (did, more, _) = result(true, vec![of("wire", &["wire::adds"], 0), of("site", &[], 1)], Some("adds"));
        assert_eq!((did.as_str(), more.len()), ("wire: 1 of 1 test, site: 0 of 1 test passed, every proof checked", 2));
        let (did, more, json) = result(false, vec![of("wire", &["wire::adds", "wire::ends"], 0)], None);
        assert_eq!((did.as_str(), more.len()), ("wire: 2 tests passed, every proof checked", 0));
        assert!(json.contains("\"notRun\":0") && json.contains("\"only\":null"), "{json}");
    }

    // Tests that did not run again are told apart from those that did, with when they passed and how to run them.
    #[test]
    fn a_test_says_what_passed_before() {
        let at = rack_schema::Time::from_unix(1_700_000_000);
        let clock = rack_workflow::clock(at);
        let of = |name: &str, tests: &[&str], left_out, unchanged_since| rack_workflow::Tested { name: name.into(), target: (!tests.is_empty()).then(|| format!("//:{name}_test")), tests: tests.iter().map(|t| t.to_string()).collect(), left_out, unchanged_since };
        let result = |workspace, tested, only: Option<&str>| tested_text(&rack_workflow::TestResult { workspace, tested, passed: true, only: only.map(str::to_string), not_proved: vec![], tests_not_proved: vec![] });
        let again = "`rack test --again` runs them again";
        let (did, more, json) = result(false, vec![of("wire", &["wire::adds", "wire::ends"], 0, Some(at))], None);
        assert_eq!((did, more), (format!("wire: 2 tests passed at {clock}, and nothing has changed since"), vec![again.to_string()]));
        assert!(json.contains("\"notRun\":0,\"unchangedSince\":\"2023-11-14T22:13:20Z\",\"passed\":true"), "{json}");
        let (did, more, _) = result(false, vec![of("wire", &["wire::adds"], 1, Some(at))], Some("adds"));
        assert_eq!(did, format!("wire: 1 of 2 tests passed at {clock}, and nothing has changed since"));
        assert_eq!(more, [again, "passed then: wire::adds", "1 other test did not run: `rack test` runs them all"]);
        let (did, _, _) = result(true, vec![of("wire", &["wire::adds"], 0, None), of("site", &["site::is"], 0, Some(at))], None);
        assert_eq!(did, format!("wire: 1 test passed, every proof checked; site: 1 test passed at {clock}, and nothing has changed since"));
        let (did, more, _) = result(false, vec![of("wire", &[], 0, Some(at))], None);
        assert_eq!((did, more.len()), (format!("wire had no tests at {clock}, and nothing has changed since"), 0));
    }

    // The tests of the members below those asked for are no part of the run, and each command says so.
    #[test]
    fn a_run_says_whose_tests_it_left_out() {
        let tests_not_proved = |names: &[&str]| names.iter().map(|n| n.to_string()).collect::<Vec<_>>();
        let wire = || rack_workflow::Tested { name: "wire".into(), target: Some("//:wire_test".into()), tests: vec!["wire::adds".into()], left_out: 0, unchanged_since: None };
        let test = |names| tested_text(&rack_workflow::TestResult { workspace: true, tested: vec![wire()], passed: true, only: None, not_proved: vec![], tests_not_proved: tests_not_proved(names) });
        let (did, _, json) = test(&["base"]);
        assert_eq!(did, "wire: 1 test passed, every proof checked, without the tests of 1 member below");
        assert!(json.contains("\"testsNotProved\":[\"base\"]"), "{json}");
        assert_eq!(test(&["base", "frames"]).0, "wire: 1 test passed, every proof checked, without the tests of 2 members below");
        let of = || rack_workflow::Built { name: "wire".into(), target: "//:wire".into(), artifact_path: "/h/out/wire.rti".into(), unchanged_since: None, reach: None, verdict: None, over_foreign: false };
        let a = built(&rack_workflow::BuildResult { workspace: true, built: vec![of()], toolchain: "0.1.0".into(), proofs_checked: true, not_proved: vec![], tests_not_proved: tests_not_proved(&["base"]), results: None });
        assert_eq!(a.did.as_deref(), Some("built wire, every proof checked, without the tests of 1 member below"));
        assert!(String::from_utf8(a.result.encode()).unwrap().contains("\"testsNotProved\":[\"base\"]"));
    }

    fn tested_text(r: &rack_workflow::TestResult) -> (String, Vec<String>, String) {
        let a = tested(r);
        (a.did.unwrap(), a.more, String::from_utf8(a.result.encode()).unwrap())
    }

    // A program above a library with no proofs says at the end that it is not proved as a whole, and a library does not.
    #[test]
    fn a_build_without_a_librarys_proofs_says_so_and_what_to_do() {
        let of = |verdict, unchanged_since: Option<rack_schema::Time>| {
            let app = rack_workflow::Built { name: "app".into(), target: "//:app".into(), artifact_path: "/h/out/app".into(), unchanged_since, reach: None, verdict, over_foreign: false };
            let wire = rack_workflow::NotProved { name: "wire".into(), version: "1.0.0".into(), platforms: vec!["linux-x86_64".into()], tests_alone: false, checked_with: None };
            let a = built(&rack_workflow::BuildResult { workspace: false, built: vec![app], toolchain: "0.1.0".into(), proofs_checked: false, not_proved: vec![wire], tests_not_proved: vec![], results: None });
            assert_eq!(a.did.as_deref() == Some("built app: your own proofs are checked, not those of wire"), unchanged_since.is_none());
            (a.more, String::from_utf8(a.result.encode()).unwrap())
        };
        let (more, json) = of(Some(false), None);
        assert_eq!(more, ["app as a whole is not proved, since those libraries are not: `rack verify` proves them here, and then `rack build` proves the whole"]);
        assert!(json.contains("\"verdict\":false") && json.ends_with("\"proofsChecked\":false,\"proofResults\":null,\"notProved\":[{\"name\":\"wire\",\"version\":\"1.0.0\",\"provedOn\":[\"linux-x86_64\"]}],\"checkedWith\":[],\"testsNotProved\":[]}\n"), "{json}");
        // A build that does nothing has no line above that names them.
        let (more, _) = of(Some(false), Some(rack_schema::Time::from_unix(1_700_000_000)));
        assert_eq!(more, ["app as a whole is not proved, since wire is not: `rack verify` proves everything here, and then `rack build` proves the whole"]);
        let (more, json) = of(None, None);
        assert!(more.is_empty() && json.contains("\"verdict\":null"), "{more:?} {json}");
    }

    // A Mac's program has its reach in --json, and a build for Linux has no such member.
    #[test]
    fn a_program_over_foreign_code_is_said_to_be_unchecked_as_a_whole_each_time() {
        for unchanged_since in [None, Some(rack_schema::Time::from_unix(1_700_000_000))] {
            let app = rack_workflow::Built { name: "app".into(), target: "//:app".into(), artifact_path: "/h/out/app".into(), unchanged_since, reach: None, verdict: Some(false), over_foreign: true };
            let r = rack_workflow::BuildResult { workspace: false, built: vec![app], toolchain: "0.1.0".into(), proofs_checked: true, not_proved: vec![], tests_not_proved: vec![], results: None };
            let a = built(&r);
            assert!(a.more.len() == 1 && a.more[0].starts_with("app as a whole is not proved, and nothing here can prove it") && !a.more[0].contains("rack verify"), "{:?}", a.more);
        }
    }

    #[test]
    fn a_verification_says_on_what_its_proofs_rest() {
        let assumed = |krate: &str, function: &str| rack_workflow::Assumed { krate: krate.into(), function: function.into(), symbol: "f".into(), declared: "safe fn f();\n".into() };
        let r = rack_workflow::VerifyResult {
            workspace: false,
            verified: vec!["app".into()],
            toolchain: "0.1.0".into(),
            lock_sha256: String::new(),
            proofs_checked: true,
            tests_not_proved: vec![],
            trust_report_path: "/r".into(),
            assumed: [("app".to_string(), vec![assumed("crc", "crc::ffi::crc32"), assumed("crc", "crc::ffi::crc64"), assumed("zlib", "zlib::deflate")])].into(),
            over_foreign: vec!["other".into()],
            scripts: vec!["crc".into()],
        };
        let said = verified_over(&r);
        assert_eq!(said[0], "the proofs of app take the contracts of crc::ffi::crc32, crc::ffi::crc64; zlib::deflate on trust, which are foreign code: the trust report has them");
        assert!(said[1].starts_with("other as a whole is not proved"), "{said:?}");
        assert_eq!(said[2], "the build script of crc ran outside the sandbox");
        let json = String::from_utf8(assumed_json(&r).encode()).unwrap();
        assert!(json.contains("{\"by\":\"app\",\"crate\":\"zlib\",\"function\":\"zlib::deflate\",\"symbol\":\"f\",\"declaration\":\"safe fn f();\\n\"}"), "{json}");
    }

    #[test]
    fn a_build_gives_a_reach_only_where_the_verdict_has_one() {
        let json = |reach: Option<&str>| {
            let reach = reach.map(|text| serde_json::from_str(text).unwrap());
            let app = rack_workflow::Built { name: "app".into(), target: "//:app".into(), artifact_path: "/h/out/app".into(), unchanged_since: None, reach, verdict: Some(true), over_foreign: false };
            let a = built(&rack_workflow::BuildResult { workspace: false, built: vec![app], toolchain: "0.1.0".into(), proofs_checked: true, not_proved: vec![], tests_not_proved: vec![], results: None });
            assert_eq!(a.did.as_deref(), Some("built app, every proof checked"));
            String::from_utf8(a.result.encode()).unwrap()
        };
        assert_eq!(json(None), "{\"target\":\"//:app\",\"artifactPath\":\"/h/out/app\",\"unchangedSince\":null,\"verdict\":true,\"toolchain\":\"0.1.0\",\"proofsChecked\":true,\"proofResults\":null,\"notProved\":[],\"checkedWith\":[],\"testsNotProved\":[]}\n");
        assert!(json(Some(r#"{"format": 1, "target": "aarch64-macos", "starts_threads": false, "notes": ["whole"]}"#)).contains("\"startsThreads\":false,\"notes\":[\"whole\"]},"));
        assert_eq!(
            json(Some(r#"{"format": 1, "target": "aarch64-macos", "starts_threads": true, "notes": ["whole"], "thread_notes": ["threads"]}"#)),
            "{\"target\":\"//:app\",\"artifactPath\":\"/h/out/app\",\"unchangedSince\":null,\"verdict\":true,\"reach\":{\"target\":\"aarch64-macos\",\"startsThreads\":true,\"notes\":[\"whole\"],\"threadNotes\":[\"threads\"]},\"toolchain\":\"0.1.0\",\"proofsChecked\":true,\"proofResults\":null,\"notProved\":[],\"checkedWith\":[],\"testsNotProved\":[]}\n"
        );
    }

    // What was not built again is said apart from what was, and since when it has not changed.
    #[test]
    fn a_build_says_what_it_used_again() {
        let at = rack_schema::Time::from_unix(1_700_000_000);
        let of = |name: &str, unchanged_since| rack_workflow::Built { name: name.into(), target: format!("//:{name}"), artifact_path: format!("/p/{name}").into(), unchanged_since, reach: None, verdict: Some(true), over_foreign: false };
        let answer = |workspace, all| built(&rack_workflow::BuildResult { workspace, built: all, toolchain: "0.1.0".into(), proofs_checked: true, not_proved: vec![], tests_not_proved: vec![], results: None });
        let since = format!("has not changed since the build at {}", rack_workflow::clock(at));
        let a = answer(false, vec![of("app", Some(at))]);
        assert_eq!((a.did.unwrap(), a.made), (format!("app {since}"), vec!["/p/app".to_string()]));
        assert!(String::from_utf8(a.result.encode()).unwrap().contains("\"unchangedSince\":\"2023-11-14T22:13:20Z\",\"verdict\":true,\"toolchain\""));
        let a = answer(true, vec![of("app", Some(at)), of("wire", None)]);
        assert_eq!((a.did.unwrap(), a.made.len()), (format!("built wire, every proof checked; app {since}"), 2));
    }

    #[test]
    fn a_summary_tells_only_of_results_that_were_taken() {
        let c = rack_workflow::Counts { proved: 3, taken: 0, imported: 0, published: 0 };
        assert_eq!(taken(&c, "rack verify"), None);
        let c = rack_workflow::Counts { proved: 1, taken: 6, imported: 2, published: 3 };
        assert_eq!(taken(&c, "rack verify").unwrap(), "proved 1 proof step and took the results of 6 proof steps: 1 of your earlier builds, 2 you imported, 3 the registry publishes; `rack verify` proves everything itself");
        let c = rack_workflow::Counts { proved: 0, taken: 4, imported: 0, published: 4 };
        assert!(taken(&c, "rack verify").unwrap().contains("results of 4 proof steps: 4 the registry publishes;"));
    }
}
