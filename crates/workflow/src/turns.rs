//! The runs of a can's checked build and of its tests. A package of several programs with `large = true` has one for each program, so that they never
//! need their memory at once, as `rack build` has; any other has one for all. What such a build proved is given to those after it.

use std::fs;
use std::path::{Path, PathBuf};

use rack_bazel::Confine;
use rack_failure::Result;

use crate::consumer::Env;
use crate::kept::io_err;
use crate::proofs::{Step, left_by_steps, recording, takes_results};
use crate::rounds::SoFar;
use crate::staged::{Staged, StagedRun, build_staged, test_staged};

/// The proof steps of a build that kept their results, and the records of those that it proved.
pub(crate) type Records = (Vec<Step>, Vec<PathBuf>);

/// What each run is for, one after another.
fn turns(st: &Staged) -> Vec<Vec<String>> {
    let apart = st.targets.iter().any(|n| st.member(n).manifest.large) && takes_results(&st.toolchain);
    if apart { st.targets.iter().map(|n| vec![n.clone()]).collect() } else { vec![st.targets.clone()] }
}

/// `last` with all that the runs before it gave: their events, one run's after another's, are in the file of its own.
pub(crate) fn together(mut last: StagedRun, before: Vec<StagedRun>) -> Result<StagedRun> {
    let mut events = vec![];
    for run in &before {
        events.extend(run.events_log.as_ref().map(|log| fs::read(log).map_err(io_err("cannot read", log))).transpose()?.unwrap_or_default());
    }
    if let Some(log) = &last.events_log {
        events.extend(fs::read(log).map_err(io_err("cannot read", log))?);
        fs::write(log, events).map_err(io_err("cannot write", log))?;
    }
    for run in before.into_iter().rev() {
        last.artifacts.splice(0..0, run.artifacts);
        last.untested.splice(0..0, run.untested);
        last.left_out.extend(run.left_out);
        last.reach.extend(run.reach);
        last.assumed.extend(run.assumed);
        last.read.extend(run.read);
        last.made_from.extend(run.made_from);
        if let (Some(all), Some(one)) = (&mut last.outcome, run.outcome) {
            all.tests.extend(one.tests);
            all.test_logs.extend(one.test_logs);
            all.test_lists.extend(one.test_lists);
        }
    }
    Ok(last)
}

/// Builds what `st` is for with every proof checked, which runs none of its code, and exports its logs to `export_dir`. Where `st` keeps results, it
/// gives the records too. `earlier` is what the command proved before this, which the build takes, and to which what it proves is added.
pub(crate) fn prove(e: &Env, s: &dyn Confine, st: &Staged, export_dir: &Path, earlier: Option<&mut SoFar>) -> (Option<StagedRun>, Result<Option<Records>>) {
    let turns = turns(st);
    if turns.len() == 1 {
        let Some(earlier) = earlier else {
            let (run, err) = build_staged(e.cancel, s, st, export_dir);
            let records = err.and_then(|()| st.results.as_ref().map(|_| left_by_steps(&export_dir.join(rack_bazel::GATHERED), true)).transpose());
            return (run, records);
        };
        let (run, err) = build_staged(e.cancel, s, &Staged { results: Some(earlier.given(None, true)), ..st.clone() }, export_dir);
        return (run, err.and_then(|()| earlier.take_in(export_dir, true)).map(|records| st.results.is_some().then_some(records)));
    }
    let mut before: Vec<StagedRun> = vec![];
    let mut records: Records = (vec![], vec![]);
    let (mut own, fresh);
    let so_far = match earlier {
        Some(earlier) => {
            fresh = None;
            earlier
        }
        None => {
            let begun = rack_project::ensure_private_dir(export_dir).and_then(|()| SoFar::new(export_dir)).and_then(|so_far| Ok((so_far, recording(&st.toolchain, &st.state)?)));
            (own, fresh) = match begun {
                Ok(begun) => begun,
                Err(err) => return (None, Err(err)),
            };
            &mut own
        }
    };
    if let Err(err) = rack_project::ensure_private_dir(export_dir) {
        return (None, Err(err));
    }
    for (n, names) in turns.into_iter().enumerate() {
        e.progress.working_on(names.join(", "));
        let (one, out) = (Staged { targets: names, results: Some(so_far.given(fresh.clone(), true)), ..st.clone() }, export_dir.join(format!("turn-{n}")));
        let (run, err) = build_staged(e.cancel, s, &one, &out);
        if let Err(err) = err {
            return (run, Err(err));
        }
        match so_far.take_in(&out, true) {
            Ok((_, made)) => records.1.extend(made),
            Err(err) => return (run, Err(err)),
        }
        before.extend(run);
    }
    records.0 = so_far.steps.clone();
    ended(before, st.results.is_some().then_some(records))
}

/// Runs the tests of what `st` is for, one program's after another's: nothing is taken out of a run of its code.
pub(crate) fn test(e: &Env, s: &dyn Confine, st: &Staged, export_dir: &Path) -> (Option<StagedRun>, Result<()>) {
    let turns = turns(st);
    if turns.len() == 1 {
        return test_staged(e.cancel, s, st, export_dir);
    }
    if let Err(err) = rack_project::ensure_private_dir(export_dir) {
        return (None, Err(err));
    }
    let mut before = vec![];
    for (n, names) in turns.into_iter().enumerate() {
        e.progress.working_on(names.join(", "));
        let (run, err) = test_staged(e.cancel, s, &Staged { targets: names, ..st.clone() }, &export_dir.join(format!("turn-{n}")));
        if err.is_err() {
            return (run, err);
        }
        before.extend(run);
    }
    let (run, done) = ended(before, None);
    (run, done.map(drop))
}

/// The runs that passed as one.
fn ended(mut runs: Vec<StagedRun>, records: Option<Records>) -> (Option<StagedRun>, Result<Option<Records>>) {
    let last = runs.pop().expect("there is something to build");
    match together(last, runs) {
        Ok(run) => (Some(run), Ok(records)),
        Err(err) => (None, Err(err)),
    }
}
