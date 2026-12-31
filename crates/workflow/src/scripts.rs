//! The build scripts of what a command builds, those of its members and of the cans below them: each compiled in the sandbox, run outside
//! it after those that it rests on, and only where its last run does not hold any more ([`crate::script`]). What is checked for the registry has
//! them run in the sandbox too, each time ([`How`]).

use std::collections::{BTreeMap, BTreeSet};

use rack_bazel::Confine;
use rack_failure::{Code, Error, Result};
use rack_project::{SCRIPT_FILE, ScriptAction, ScriptWhy, Speaker, Workspace, decide_script, member_path, project_has_script, told};
use rack_schema::{Manifest, in_variable};
use rack_toolchain::Installed;

use crate::archive::Cans;
use crate::consumer::Env;
use crate::frozen::{Prepared, frozen_staged};
use crate::script::{self, How, Place, Script};
use crate::staged::{Staged, StagedRun};
use crate::without::reached_from;

/// The scripts that ran, each by its crate's name, with what they left.
pub type Ran = BTreeMap<String, Script>;

/// Why a toolchain cannot be used for a crate with a build script.
pub(crate) fn needs_another_toolchain(folder: &str, id: &str) -> Error {
    let file = member_path(folder, SCRIPT_FILE);
    Error::new(Code::InvalidManifest, format!("{file} needs a toolchain that can run a build script, and {id} cannot. Select a newer one with `rack toolchain use`")).with("toolchain", id).with("file", file)
}

/// Refuses a toolchain that cannot run the build scripts that these members have.
pub(crate) fn check_toolchain(top: &std::path::Path, w: &Workspace, inst: &Installed) -> Result<()> {
    for m in &w.members {
        if project_has_script(&top.join(&m.folder))? && !inst.can_run_build_scripts()? {
            return Err(needs_another_toolchain(&m.folder, &inst.id));
        }
    }
    Ok(())
}

/// The first of the libraries that a crate, its tests or its script is given and this toolchain does not have. Every script is given the one by
/// which it starts programs, and a toolchain that runs scripts has that.
fn lacks(given: rack_project::Given, script: bool, inst: &Installed) -> Result<Option<&'static str>> {
    let has = inst.names()?.crates;
    let asked = given.own.and(given.tests).and(if script { given.script } else { Default::default() });
    Ok(asked.iter().find(|l| !has.contains(l.name)).map(|l| l.name))
}

/// Refuses a toolchain that does not have a library which one of these members is given.
pub(crate) fn check_libraries(code: &rack_project::CrateCode, inst: &Installed) -> Result<()> {
    for (name, (shown, _)) in code {
        if let Some(library) = lacks(shown.given, shown.script, inst)? {
            return Err(needs_library(name, library, &inst.id));
        }
    }
    Ok(())
}

/// Why a toolchain cannot be used for a crate that names a library which it does not have.
pub(crate) fn needs_library(name: &str, library: &str, id: &str) -> Error {
    Error::new(Code::InvalidManifest, format!("{name} uses `{library}` of Rattle's library, and toolchain {id} has none. Select a newer one with `rack toolchain use`")).with("toolchain", id).with("crate", name)
}

/// Refuses a toolchain that lacks what these cans need of it.
pub(crate) fn check_toolchain_for_cans(cans: &Cans, inst: &Installed) -> Result<()> {
    for (name, can) in cans {
        let why = if can.shown.script && !inst.can_run_build_scripts()? {
            format!("the can {name} has a build script, which toolchain {} cannot run", inst.id)
        } else if let Some(library) = lacks(can.shown.given, can.shown.script, inst)? {
            format!("the can {name} uses `{library}` of Rattle's library, which toolchain {} does not have", inst.id)
        } else {
            continue;
        };
        return Err(Error::new(Code::Resolution, format!("{why}. Select a newer one with `rack toolchain use`")).with("toolchain", &inst.id).with("can", name));
    }
    Ok(())
}

/// The members and cans that have a script, of those that the members asked for are built from with their tests: the cans first, each after
/// what it uses.
fn with_scripts(st: &Staged) -> Result<Vec<String>> {
    let members = st.workspace.closure(&st.workspace.with_packages(&st.targets));
    let graph = st.expect.as_deref().unwrap_or_default();
    let asked: Vec<String> = members.iter().flat_map(|m| m.asks().into_keys()).collect();
    let used = reached_from(asked.iter(), graph);
    let mut left: Vec<_> = graph.iter().filter(|c| used.contains(c.name.as_str())).collect();
    let (mut names, mut met) = (vec![], BTreeSet::new());
    while !left.is_empty() {
        let (now, later): (Vec<_>, Vec<_>) = left.iter().copied().partition(|c: &&rack_schema::LockedCan| c.dependencies.keys().all(|d| met.contains(d) || !left.iter().any(|l| l.name == *d)));
        if now.is_empty() {
            return Err(Error::new(Code::Internal, "the locked graph has a cycle"));
        }
        for can in now {
            met.insert(can.name.clone());
            if st.can(&can.name)?.shown.script {
                names.push(can.name.clone());
            }
        }
        left = later;
    }
    for m in members {
        if project_has_script(&st.top.join(&m.folder))? && !names.iter().any(|name| name == m.package()) {
            names.push(m.package().to_string());
        }
    }
    Ok(names)
}

fn is_member(st: &Staged, name: &str) -> bool {
    st.workspace.by_name(name).is_some()
}

/// Where a script runs. `confined` is the root of the sandbox that it runs in, if it runs in one.
fn place<'a>(e: &Env, st: &'a Staged, script: &Script, confined: Option<&str>) -> Result<Place<'a>> {
    let (target, jobs) = (st.toolchain.target.as_str(), e.jobs);
    let (told, rests_on) = told_to(st, &script.name, confined)?;
    let Some(m) = st.workspace.by_name(&script.name) else {
        return Ok(Place { manifest: &st.can(&script.name)?.manifest, programs: vec![], folder: script.source(), target, jobs, told, rests_on, unpacked: true });
    };
    // Without the dot of a project alone, since a script may print it.
    let folder = if m.folder == "." { st.top.clone() } else { st.top.join(&m.folder) };
    let programs = st.workspace.members.iter().filter(|p| p.is_bin() && p.package() == script.name).map(|p| p.program().to_string()).collect();
    Ok(Place { manifest: m.whole(), programs, folder, target, jobs, told, rests_on, unpacked: false })
}

/// What a member or a can says in its rack.toml.
fn manifest_of<'a>(st: &'a Staged, name: &str) -> Result<&'a Manifest> {
    st.workspace.by_name(name).map_or_else(|| st.can(name).map(|can| &can.manifest), |m| Ok(m.whole()))
}

/// The crates that this one uses itself and that say which library they bring: their scripts tell its script of it.
fn tell(st: &Staged, name: &str) -> Result<Vec<String>> {
    let mut found = vec![];
    for used in manifest_of(st, name)?.dependencies.keys() {
        if manifest_of(st, used)?.links.is_some() {
            found.push(used.clone());
        }
    }
    Ok(found)
}

/// What the script of a crate is told by those below, whose last runs hold: the variables, and what stands for all that they left.
fn told_to(st: &Staged, name: &str, confined: Option<&str>) -> Result<(BTreeMap<String, String>, String)> {
    let (mut speakers, mut rests_on) = (vec![], String::new());
    let below = tell(st, name)?;
    for used in &below {
        if let Some(script) = st.scripts.get(used) {
            speakers.push(Speaker { name: used.clone(), links: manifest_of(st, used)?.links.clone(), words: confined.map_or_else(|| script.words(), |root| script.words_confined(root))? });
            rests_on.push_str(&format!("{used} left {}\n", script.left()?));
        }
    }
    let below: Vec<&str> = below.iter().map(String::as_str).collect();
    let told = told(&speakers, &below).into_iter().map(|(library, key, value)| (format!("DEP_{}_{}", in_variable(library), in_variable(key)), value.to_string()));
    Ok((told.collect(), rests_on))
}

/// The scripts below this one that a word which it is told may come from: those of the crates that tell it, and of those that tell theirs.
fn speak_below<'a>(st: &'a Staged, name: &str) -> Result<Vec<&'a Script>> {
    let (mut left, mut met) = (tell(st, name)?, BTreeSet::new());
    while let Some(used) = left.pop() {
        if met.insert(used.clone()) {
            left.extend(tell(st, &used)?);
        }
    }
    Ok(met.iter().filter_map(|used| st.scripts.get(used)).collect())
}

/// What the last runs left of all the scripts that the members picked need, if every one of them still holds. It runs none.
pub(crate) fn there(e: &Env, pr: &Prepared) -> Result<Option<Ran>> {
    let mut st = Staged { targets: pr.picked.clone(), ..frozen_staged(e, pr) };
    for name in with_scripts(&st)? {
        let script = script::of(&st.state, &name);
        let made_from = st.script_made_from(&name, &pr.inst().record.archive_sha256)?;
        if decide_script(false, &script.facts(&place(e, &st, &script, None)?, &made_from)?) != ScriptAction::Take {
            return Ok(None);
        }
        st.scripts.insert(name, script);
    }
    Ok(Some(st.scripts))
}

/// Has what the scripts of the members picked make ready for a build ([`ready_for`]).
pub(crate) fn ready(e: &Env, pr: &Prepared, anew: bool, check_toolchain: &dyn Fn() -> Result<()>) -> Result<Ran> {
    let st = Staged { targets: pr.picked.clone(), ..frozen_staged(e, pr) };
    ready_for(e, &st, &pr.inst().record.archive_sha256, anew, How::AsTheUser, check_toolchain, &|run, result| crate::frozen::SCRIPT_REPORTS.keep(&pr.p, run, result))
}

/// Keeps the reports of a run of Bazel, and returns its result.
type Keep<'a> = &'a dyn Fn(Option<&StagedRun>, Result<()>) -> Result<()>;

/// Has what the scripts make ready that a build for the members of `st` needs: it runs each that has to run, or, with `anew`, all of them, as `how`
/// says. A script that is to be confined always runs: what one left that ran with the user's rights is not taken for it.
/// Those of a crate below come first, since a script may use that crate. `toolchain` is the digest of the toolchain's archive, and
/// `check_toolchain` is called before Bazel reads the toolchain, which it does only to compile one.
pub(crate) fn ready_for(e: &Env, st: &Staged, toolchain: &str, anew: bool, how: How, check_toolchain: &dyn Fn() -> Result<()>, keep: Keep) -> Result<Ran> {
    let mut st = Staged { scripts: Ran::new(), ..st.clone() };
    let mut left = with_scripts(&st)?;
    if left.is_empty() {
        return Ok(Ran::new());
    }
    let step = e.progress.begin("build script");
    let (confined, files): (Option<Box<dyn Confine>>, _) = match how {
        How::AsTheUser => (None, None),
        How::Confined { files } => (Some((e.sandbox)()?), files),
    };
    let anew = anew || confined.is_some();
    let mut runs = 0;
    while !left.is_empty() {
        // Those whose own crates below have what their scripts make, and which nothing more is to be told: at least the first, as they are in order.
        let mut now = vec![];
        let mut later = vec![];
        for name in &left {
            let mut uses = st.script_uses(name)?;
            uses.extend(tell(&st, name)?);
            if left.iter().any(|other| uses.contains(other)) { later.push(name.clone()) } else { now.push(name.clone()) }
        }
        let (mut to_run, mut there) = (vec![], vec![]);
        for name in now {
            let script = script::of(&st.state, &name);
            let made_from = st.script_made_from(&name, toolchain)?;
            match decide_script(anew, &script.facts(&place(e, &st, &script, None)?, &made_from)?) {
                ScriptAction::Take => {}
                ScriptAction::Run(why) => to_run.push((script.clone(), made_from, why)),
            }
            there.push(script);
        }
        // From scratch, the program is made again too.
        let missing: Vec<_> = to_run.iter().filter(|(script, made_from, _)| anew || script.program(made_from).is_none()).collect();
        if !missing.is_empty() {
            e.progress.working_on(format!("compiling {}", missing.iter().map(|(s, ..)| file_of(&st, &s.name)).collect::<Vec<_>>().join(", ")));
            check_toolchain()?;
            compile(e, &st, &missing, keep)?;
        }
        for (script, made_from, why) in &to_run {
            e.progress.working_on(format!("running {}", file_of(&st, &script.name)));
            let program = script.program(made_from).ok_or_else(|| Error::new(Code::Internal, format!("the build script of {} was compiled, and is not there", script.name)))?;
            if !is_member(&st, &script.name) {
                // Its own copy, as the archive has it: a script may write among its files, as under Cargo.
                script.clear_source()?;
                st.unpack(st.release(&script.name)?, &script.source())?;
            }
            let ran = match &confined {
                None => script.run(e.cancel, &place(e, &st, script, None)?, made_from, &program, why.empties()),
                Some(s) => {
                    let place = place(e, &st, script, Some(s.root()))?;
                    if is_member(&st, &script.name) {
                        script.lay_source(&place.folder, files)?;
                    }
                    script.run_confined(e, &**s, &place, made_from, &program, &speak_below(&st, &script.name)?)
                }
            };
            ran.map_err(|err| named(&st, &script.name, err))?;
            runs += 1;
        }
        st.scripts.extend(there.into_iter().map(|script| (script.name.clone(), script)));
        left = later;
    }
    for script in st.scripts.values() {
        check_links(&st, script)?;
        // Nobody who builds a project can mend a can of somebody else's, so its warnings are not shown, as Cargo has it.
        if is_member(&st, &script.name) {
            script.warnings()?.into_iter().for_each(|warning| e.progress.warning(format!("{}: {warning}", script.name)));
        }
    }
    crate::links::check_static(&st)?;
    step.done(match (runs, st.scripts.len()) {
        (0, _) => "nothing that it rests on has changed".into(),
        (runs, all) if runs == all => "run".into(),
        (runs, all) => format!("{runs} of {all} run"),
    });
    Ok(st.scripts)
}

/// Refuses a script that links a library of which no source of its crate declares a function: Rattle would link nothing of it.
fn check_links(st: &Staged, script: &Script) -> Result<()> {
    let of_package: Vec<_> = st.workspace.members.iter().filter(|m| m.package() == script.name).filter_map(|m| st.code.get(&m.manifest.name)).collect();
    let calls_foreign = if of_package.is_empty() { st.can(&script.name)?.shown.calls_foreign() } else { of_package.iter().any(|(shown, _)| shown.calls_foreign()) };
    match script.links()? {
        Some(line) if !calls_foreign => Err(Error::new(Code::BuildFailed, format!("the build script of {} links foreign code ({line}), and no source of the crate declares a function of it: write an `unsafe extern \"C\" {{ .. }}` block with those that the crate calls", script.name)).with("file", file_of(st, &script.name))),
        _ => Ok(()),
    }
}

/// The script of a member by its path, and that of a can by the can's name.
pub(crate) fn file_of(st: &Staged, name: &str) -> String {
    match st.workspace.by_name(name) {
        Some(m) => member_path(&m.folder, SCRIPT_FILE),
        None => format!("{SCRIPT_FILE} of the can {name}"),
    }
}

/// `err` with the file of the script as its author knows it.
fn named(st: &Staged, name: &str, err: Error) -> Error {
    if err.text("file") == Some(SCRIPT_FILE) { err.with("file", file_of(st, name)) } else { err }
}

/// Has Bazel compile these scripts, in the sandbox and together.
fn compile(e: &Env, st: &Staged, missing: &[&(Script, String, ScriptWhy)], keep: Keep) -> Result<()> {
    let s = (e.sandbox)()?;
    let parent = crate::archive::temp_dir(&st.state, "export-")?;
    let made = (|| {
        let out = parent.join("out");
        let names: Vec<&str> = missing.iter().map(|(script, ..)| script.name.as_str()).collect();
        let (run, built) = st.compile_scripts(e.cancel, &*s, &names, &out);
        keep(run.as_ref(), built)?;
        for (script, made_from, _) in missing {
            let files: Vec<_> = st.script_results(&script.name).iter().map(|file| out.join("results").join(file)).collect();
            script.keep_program(made_from, &files)?;
        }
        Ok(())
    })();
    let _ = rack_project::remove_tree(&parent);
    made
}
