//! The builds that a command takes a workspace's members in, one after another (section 8.3; `rack_project::builds` decides
//! which), and what they proved so far. Each has a scratch of its own, so a workspace may be larger than one; what a build
//! proved is given to those after it from a folder that is the command's own, whatever the user's store has room for.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};

use rack_bazel::KeptResults;
use rack_failure::{Code, Error, Result};
use rack_project::{Build, PlannedMember, Purpose, builds};
use rack_schema::ReadFrom;

use crate::consumer::Env;
use crate::frozen::{Prepared, frozen_staged};
use crate::kept::io_err;
use crate::proofs::{Origin, Step, left_by_steps, member_proved_here, note_member, takes_results};
use crate::staged::{Staged, StagedRun};
use crate::without;

/// One build of a command: the members it is for, and whether for their own sake, with their tests, or for the proofs that
/// the builds after it need.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Round {
    pub members: Vec<String>,
    pub asked: bool,
    /// It is for one large member.
    pub alone: bool,
}

impl Round {
    pub fn staged(&self, e: &Env, pr: &Prepared) -> Staged {
        Staged { targets: self.members.clone(), proofs_alone: !self.asked, ..frozen_staged(e, pr) }
    }
}

/// A build of all these members at once.
pub(crate) fn at_once(names: &[String]) -> Vec<Round> {
    vec![Round { members: names.to_vec(), asked: true, alone: false }]
}

fn rounds_of(ms: &[PlannedMember]) -> Vec<Round> {
    let asked = |b: &Build| ms.iter().any(|m| m.asked && b.members.contains(&m.name));
    builds(ms).into_iter().map(|b| Round { asked: asked(&b), alone: b.alone, members: b.members }).collect()
}

/// The members that a run for `names` reaches, dependencies first; none where one build takes them all: none is large, or the
/// toolchain cannot take results, so that each build would prove everything again.
fn planned(e: &Env, pr: &Prepared, names: &[String], purpose: Purpose) -> Result<Vec<PlannedMember>> {
    let reached = pr.w.closure(names);
    if !takes_results(&pr.inst().manifest) || !reached.iter().any(|m| m.manifest.large) {
        return Ok(vec![]);
    }
    let below: Vec<String> = reached.iter().map(|m| &m.manifest).filter(|m| m.large && !names.contains(&m.name)).map(|m| m.name.clone()).collect();
    // From scratch nothing is at hand.
    let made_from = if purpose == Purpose::Verify || below.is_empty() { BTreeMap::new() } else { Staged { targets: below, ..frozen_staged(e, pr) }.made_from_now()? };
    let of = |m: &rack_project::Member| {
        let m = &m.manifest;
        let (one, asked) = ([m.name.clone()], names.contains(&m.name));
        let uses = if asked { pr.w.closure(&one) } else { pr.w.closure_without_tests(&one) };
        PlannedMember {
            name: m.name.clone(),
            large: m.large,
            asked,
            proved: made_from.get(&m.name).is_some_and(|of| member_proved_here(e, &pr.inst().record.archive_sha256, of)),
            uses: uses.iter().map(|u| u.manifest.name.clone()).filter(|u| *u != m.name).collect(),
        }
    };
    Ok(reached.into_iter().map(of).collect())
}

/// The builds that prove cans before that of the one crate that `st` stages, which is not among them: each of the large ones that it uses alone,
/// after all that it uses itself. What is small is proved in the first build that uses it. `reads` says whether the cans of the crate's tests are
/// used too, and `proved` which cans have all their results at hand. The cans stand for members here, in the same decision.
pub(crate) fn rounds_of_cans(st: &Staged, reads: ReadFrom, proved: &BTreeSet<String>) -> Vec<Round> {
    let graph = st.expect.as_deref().unwrap_or_default();
    let owned = |names: BTreeSet<&str>| names.into_iter().map(String::from).collect::<Vec<_>>();
    let (name, large) = {
        let m = &st.member(&st.targets[0]).manifest;
        (m.name.clone(), m.large)
    };
    let mut used = owned(without::reached_from(st.targets.iter().flat_map(|n| st.member(n).manifest.is_made_of(reads)), graph));
    let uses = |can: &String| {
        let direct = graph.iter().find(|c| c.name == *can).into_iter().flat_map(|c| c.dependencies.keys());
        without::reached_from(direct, graph)
    };
    // One that uses another reaches all that the other does, and it: so it comes after it.
    used.sort_by_key(|can| uses(can).len());
    let mut ms: Vec<PlannedMember> = used.iter().map(|can| PlannedMember { name: can.clone(), large: st.cans.get(can).is_some_and(|c| c.manifest.large), asked: false, proved: proved.contains(can), uses: owned(uses(can)) }).collect();
    ms.push(PlannedMember { name: name.clone(), large, asked: true, proved: false, uses: used });
    rounds_of(&ms).into_iter().filter(|r| !r.members.contains(&name)).collect()
}

/// The builds of a command that is for these members.
pub(crate) fn rounds(e: &Env, pr: &Prepared, names: &[String], purpose: Purpose) -> Result<Vec<Round>> {
    let ms = planned(e, pr, names, purpose)?;
    Ok(if ms.is_empty() { at_once(names) } else { rounds_of(&ms) })
}

/// The builds of a run of the tests of these members: those that prove what others need, and after them those that run the
/// tests. A build in which the project's code runs leaves no result, so what another needs is proved in one that runs none.
pub(crate) fn rounds_of_tests(e: &Env, pr: &Prepared, names: &[String]) -> Result<(Vec<Round>, Vec<Round>)> {
    let ms = planned(e, pr, names, Purpose::Test)?;
    if ms.is_empty() {
        return Ok((vec![], at_once(names)));
    }
    let used: BTreeSet<&String> = ms.iter().flat_map(|m| &m.uses).collect();
    let mut asked_and_used = Staged { targets: ms.iter().filter(|m| m.large && m.asked && used.contains(&m.name)).map(|m| m.name.clone()).collect(), proofs_alone: true, ..frozen_staged(e, pr) };
    let made_from = if asked_and_used.targets.is_empty() { BTreeMap::new() } else { asked_and_used.made_from_now()? };
    asked_and_used.targets.retain(|n| !member_proved_here(e, &pr.inst().record.archive_sha256, &made_from[n]));
    let first: Vec<PlannedMember> = ms.iter().map(|m| PlannedMember { asked: false, proved: if m.asked { !asked_and_used.targets.contains(&m.name) } else { m.proved }, ..m.clone() }).collect();
    let then: Vec<PlannedMember> = ms.iter().map(|m| PlannedMember { proved: true, ..m.clone() }).collect();
    Ok((rounds_of(&first), rounds_of(&then)))
}

/// Says which of the builds begins, where there are several.
pub(crate) fn say(e: &Env, round: &Round, (n, of): (usize, usize)) {
    if of > 1 {
        let without = if round.asked { "" } else { ", without its tests" };
        e.progress.note(format!("build {} of {of}: {}{without}", n + 1, round.members.join(", ")));
    }
}

/// In a failure's details: the members that the command did not get to.
pub const NOT_BUILT: &str = "notBuilt";

/// The failure of a build, with the members asked for that the builds after it were for.
pub(crate) fn not_built(err: Error, after: &[Round]) -> Error {
    let names: Vec<&str> = after.iter().filter(|r| r.asked).flat_map(|r| &r.members).map(String::as_str).collect();
    if names.is_empty() { err } else { err.with(NOT_BUILT, names.join(",")) }
}

/// What the builds of one command proved so far.
pub(crate) struct SoFar {
    /// Holds their records, which each build after them is given.
    folder: PathBuf,
    keys: BTreeSet<String>,
    /// Each proof step once, as the build that had it first left it.
    pub steps: Vec<Step>,
    /// The imported results that they took, as [`crate::proofs::imported_now`] gives them.
    pub imported: BTreeMap<String, String>,
}

impl SoFar {
    /// Nothing yet; its records are to lie in `parent`.
    pub fn new(parent: &Path) -> Result<SoFar> {
        let folder = parent.join(Origin::Now.folder());
        rack_project::ensure_private_dir(&folder)?;
        Ok(SoFar { folder, keys: BTreeSet::new(), steps: vec![], imported: BTreeMap::new() })
    }

    /// What an earlier command left in `parent`, or nothing yet: a build takes that as if this command had proved it.
    pub fn left_in(parent: &Path) -> Result<SoFar> {
        let mut so_far = SoFar::new(parent)?;
        for e in fs::read_dir(&so_far.folder).map_err(io_err("cannot read", &so_far.folder))? {
            let path = e.map_err(io_err("cannot read", &so_far.folder))?.path();
            so_far.keys.extend(path.file_stem().map(|key| key.to_string_lossy().into_owned()).filter(|key| rack_transport::is_digest(key)));
        }
        Ok(so_far)
    }

    /// What a build is given: what those before it proved, and then these results, if it may take any.
    pub fn given(&self, others: Option<KeptResults>, gather: bool) -> KeptResults {
        let now = (Origin::Now.folder().to_string(), self.folder.clone());
        KeptResults { folders: [now].into_iter().chain(others.into_iter().flat_map(|o| o.folders)).collect(), gather }
    }

    /// Takes in what a build left under its export folder: it returns the build's steps, and the records that it made at their
    /// place now. A result that it took as proved by this command and that no build of it proved is an error.
    pub fn take_in(&mut self, export_dir: &Path, passed: bool) -> Result<(Vec<Step>, Vec<PathBuf>)> {
        let (steps, left) = left_by_steps(&export_dir.join(rack_bazel::GATHERED), passed)?;
        if let Some(s) = steps.iter().find(|s| s.taken == Some(Origin::Now) && !self.keys.contains(&s.key)) {
            return Err(Error::new(Code::Integrity, format!("the proof step {} took a result that this command did not prove", s.step)).with("key", s.key.clone()));
        }
        let mut made = Vec::new();
        for from in left {
            let to = self.folder.join(from.file_name().expect("a record has a name"));
            fs::rename(&from, &to).map_err(io_err("cannot keep", &from))?;
            made.push(to);
        }
        self.keys.extend(steps.iter().filter(|s| s.taken.is_none()).map(|s| s.key.clone()));
        let known: BTreeSet<String> = self.steps.iter().map(|s| s.step.clone()).collect();
        self.steps.extend(steps.iter().filter(|s| !known.contains(&s.step)).cloned());
        Ok((steps, made))
    }

    /// Notes that this computer proved the large member that a build which passed was for.
    pub fn note(&self, e: &Env, pr: &Prepared, round: &Round, run: Option<&StagedRun>) -> Result<()> {
        for (name, made_from) in run.iter().flat_map(|r| &r.made_from).filter(|_| round.alone) {
            note_member(e, &pr.inst().record.archive_sha256, name, made_from, &self.steps)?;
        }
        Ok(())
    }
}
