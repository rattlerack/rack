//! The build scripts of what a command builds: each compiled in the sandbox, run outside it after those that it rests on, and only
//! where its last run does not hold any more ([`crate::script`]).

use std::collections::BTreeMap;

use rack_failure::{Code, Error, Result};
use rack_project::{SCRIPT_FILE, ScriptAction, Workspace, decide_script, member_path, project_has_script};
use rack_toolchain::Installed;

use crate::consumer::Env;
use crate::frozen::{Prepared, frozen_staged};
use crate::script::{self, Place, Script};
use crate::staged::Staged;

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

/// The members that have a script, of those that these are built from with their tests, each after what it uses.
fn with_scripts(pr: &Prepared) -> Result<Vec<String>> {
    let mut names = vec![];
    for m in pr.w.closure(&pr.picked) {
        if project_has_script(&pr.p.dir.join(&m.folder))? {
            names.push(m.manifest.name.clone());
        }
    }
    Ok(names)
}

fn place<'a>(e: &Env, st: &'a Staged, name: &str) -> Place<'a> {
    let m = st.member(name);
    // Without the dot of a project alone, since a script may print it.
    let folder = if m.folder == "." { st.top.clone() } else { st.top.join(&m.folder) };
    Place { manifest: &m.manifest, folder, target: &st.toolchain.target, jobs: e.jobs }
}

/// What the last runs left of all the scripts that the members picked need, if every one of them still holds. It runs none.
pub(crate) fn there(e: &Env, pr: &Prepared) -> Result<Option<Ran>> {
    let mut ran = Ran::new();
    for name in with_scripts(pr)? {
        let st = Staged { scripts: ran.clone(), ..frozen_staged(e, pr) };
        let script = script::of(&st.state, &name);
        let made_from = st.script_made_from(&name, &pr.inst().record.archive_sha256)?;
        if decide_script(false, &script.facts(&place(e, &st, &name), &made_from)?) != ScriptAction::Take {
            return Ok(None);
        }
        ran.insert(name, script);
    }
    Ok(Some(ran))
}

/// Has what the scripts of the members picked make ready for a build: it runs each that has to run, or, with `anew`, all of them.
/// Those of a crate below come first, since a script may use that crate. `check_toolchain` is called before Bazel reads the toolchain,
/// which it does only to compile one.
pub(crate) fn ready(e: &Env, pr: &Prepared, anew: bool, check_toolchain: &dyn Fn() -> Result<()>) -> Result<Ran> {
    let mut left = with_scripts(pr)?;
    let mut ran = Ran::new();
    if left.is_empty() {
        return Ok(ran);
    }
    let step = e.progress.begin("build script");
    let mut runs = 0;
    while !left.is_empty() {
        let st = Staged { scripts: ran.clone(), ..frozen_staged(e, pr) };
        // Those whose own crates below have what their scripts make: at least the first, as they are in order.
        let (now, later): (Vec<String>, Vec<String>) = left.iter().cloned().partition(|name| !st.script_uses(name).iter().any(|m| left.contains(&m.manifest.name)));
        let mut to_run = vec![];
        for name in now {
            let script = script::of(&st.state, &name);
            let made_from = st.script_made_from(&name, &pr.inst().record.archive_sha256)?;
            match decide_script(anew, &script.facts(&place(e, &st, &name), &made_from)?) {
                ScriptAction::Take => {}
                ScriptAction::Run(why) => to_run.push((script.clone(), made_from, why)),
            }
            ran.insert(name, script);
        }
        // From scratch, the program is made again too.
        let missing: Vec<_> = to_run.iter().filter(|(script, made_from, _)| anew || script.program(made_from).is_none()).collect();
        if !missing.is_empty() {
            e.progress.working_on(format!("compiling {}", missing.iter().map(|(s, ..)| file_of(&st, &s.name)).collect::<Vec<_>>().join(", ")));
            check_toolchain()?;
            compile(e, pr, &st, &missing)?;
        }
        for (script, made_from, why) in &to_run {
            e.progress.working_on(format!("running {}", file_of(&st, &script.name)));
            let program = script.program(made_from).ok_or_else(|| Error::new(Code::Internal, format!("the build script of {} was compiled, and is not there", script.name)))?;
            script.run(e.cancel, &place(e, &st, &script.name), made_from, &program, why.empties()).map_err(|err| named(&st, &script.name, err))?;
            runs += 1;
        }
        left = later;
    }
    let st = frozen_staged(e, pr);
    for script in ran.values() {
        check_links(&st, script)?;
        script.warnings()?.into_iter().for_each(|warning| e.progress.warning(format!("{}: {warning}", script.name)));
    }
    step.done(match (runs, ran.len()) {
        (0, _) => "nothing that it rests on has changed".into(),
        (runs, all) if runs == all => "run".into(),
        (runs, all) => format!("{runs} of {all} run"),
    });
    Ok(ran)
}

/// Refuses a script that links a library of which no source of its crate declares a function: Rattle would link nothing of it.
fn check_links(st: &Staged, script: &Script) -> Result<()> {
    let calls = st.code.get(&script.name).is_some_and(|(shown, _)| shown.calls_foreign());
    match script.links()? {
        Some(line) if !calls => Err(Error::new(Code::BuildFailed, format!("the build script of {} links foreign code ({line}), and no source of the crate declares a function of it: write an `unsafe extern \"C\" {{ .. }}` block with those that the crate calls", script.name)).with("file", file_of(st, &script.name))),
        _ => Ok(()),
    }
}

fn file_of(st: &Staged, name: &str) -> String {
    member_path(&st.member(name).folder, SCRIPT_FILE)
}

/// `err` with the file of the script as its author knows it.
fn named(st: &Staged, name: &str, err: Error) -> Error {
    if err.text("file") == Some(SCRIPT_FILE) { err.with("file", file_of(st, name)) } else { err }
}

/// Has Bazel compile these scripts, in the sandbox and together.
fn compile(e: &Env, pr: &Prepared, st: &Staged, missing: &[&(Script, String, rack_project::ScriptWhy)]) -> Result<()> {
    let s = (e.sandbox)()?;
    let parent = crate::archive::temp_dir(&st.state, "export-")?;
    let made = (|| {
        let out = parent.join("out");
        let st = Staged { targets: missing.iter().map(|(script, ..)| script.name.clone()).collect(), ..st.clone() };
        let (run, built) = st.compile_scripts(e.cancel, &*s, &out);
        crate::frozen::SCRIPT_REPORTS.keep(&pr.p, run.as_ref(), built)?;
        for (script, made_from, _) in missing {
            let files: Vec<_> = st.script_results(&script.name).iter().map(|file| out.join("results").join(file)).collect();
            script.keep_program(made_from, &files)?;
        }
        Ok(())
    })();
    let _ = rack_project::remove_tree(&parent);
    made
}
