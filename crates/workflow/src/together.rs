//! Several members of a workspace prepared for the registry by one command (rack can prepare --all and --member; section 8.2): each in the order in
//! which the registry takes them, against what is published and the members that were prepared before it. What is done with each is
//! [`rack_project::turn`]'s to say.

use std::collections::BTreeSet;
use std::path::Path;

use rack_failure::{Code, Detail, Error, Result};
use rack_project::{MemberInfo, Turn, below, turn};
use rack_publish::Prepared;
use rack_trust::Catalog;

use crate::archive::temp_dir;
use crate::can::{Proving, member_prepared, outside};
use crate::consumer::{Env, count_of, lockable_toolchain, record_of};
use crate::pick::Open;

/// The members that a command prepares.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Together {
    All,
    /// These, and the members that they use, for their tests too.
    Named(Vec<String>),
}

/// One member, and what came of it.
#[derive(Debug)]
pub struct Checked {
    pub name: String,
    pub version: String,
    /// Its folder from the workspace's top.
    pub folder: String,
    pub outcome: Outcome,
}

#[derive(Debug)]
pub enum Outcome {
    /// Its can passes the policy, is as its commit has it, resolves and builds as whoever uses it will build it, with every proof checked, and its
    /// tests passed.
    Prepared {
        made: Prepared,
        /// The members of this command that it uses itself, by name and version: they are not published yet, and the registry has to take them first.
        first: Vec<(String, String)>,
        tests: bool,
        /// Whether a branch or tag of its repository is known here to have the commit; none where it is in no repository on GitHub.
        pushed: Option<bool>,
    },
    /// The registry has it in this version.
    Published,
    /// It was not checked: these members, in the versions that it asks for, are neither published nor prepared.
    Waits(Vec<(String, String)>),
    /// It cannot be a can as it is.
    Refused(Error),
}

/// Whether a failure is the member's own, so that the command goes on with those that do not use it. Any other would meet the next one too.
fn is_its_own(e: &Error) -> bool {
    matches!(e.code, Code::Policy | Code::Resolution | Code::InvalidManifest | Code::ProofFailed | Code::BuildFailed | Code::TestFailed | Code::Unfinished | Code::Yanked | Code::Revoked)
}

/// The members of a command, in the order that has dependencies first.
fn picked<'a>(infos: &'a [MemberInfo], order: &[String], which: &Together) -> Result<Vec<&'a MemberInfo>> {
    let of = |name: &String| infos.iter().find(|i| i.name == *name);
    let mut wanted: BTreeSet<&str> = match which {
        Together::All => infos.iter().map(|i| i.name.as_str()).collect(),
        Together::Named(names) => names.iter().map(|n| of(n).map(|i| i.name.as_str()).ok_or_else(|| Error::new(Code::InvalidArgument, format!("--member {n}: the workspace has no member of that name")))).collect::<Result<_>>()?,
    };
    for name in order.iter().rev() {
        if wanted.contains(name.as_str()) {
            wanted.extend(below(infos, of(name).expect("a name of the order")));
        }
    }
    Ok(order.iter().filter(|n| wanted.contains(n.as_str())).filter_map(of).collect())
}

/// Prepares members of the workspace in `dir` for the registry, each in a folder of its name in `out`, which must not exist or be empty. The proofs of
/// each are checked once: a member takes what the command itself proved before it, and no other result.
///
/// A member that is refused, or that waits for one that is not there, does not stop those that do not use it. An error is this computer's, or the
/// command's.
pub fn can_prepare_together(e: &Env, dir: &Path, which: &Together, licences_left_out: &[String], out: &Path) -> Result<Vec<Checked>> {
    let place = rack_project::locate(dir)?;
    if !place.listed {
        return Err(Error::new(Code::InvalidArgument, "--all and --member are for the members of a workspace, and there is none here: run `rack can prepare` without them"));
    }
    let o = e.open(dir)?;
    let result = (|| {
        let abs = outside(out, &o.p.dir, "the workspace")?;
        let infos = o.w.infos();
        let members = picked(&infos, &o.w.order, which)?;
        let left_out = each_ones(&o, &members, licences_left_out)?;
        rack_publish::prepare_out(&abs)?;
        let step = e.progress.begin("inputs");
        let cat = e.manager.catalog(e.cancel, false)?;
        let (record, inst) = lockable_toolchain(e, &cat, o.w.toolchain(), false)?;
        step.done(format!("toolchain {} checked, {}", inst.id, count_of(members.len(), "member")));
        let work = temp_dir(&o.p.state(""), "together-").map_err(|err| Error::wrap(Code::Io, err, "cannot make a folder for the proof results"))?;
        let done = in_turn(e, &o, &members, &infos, (&record, &inst), &cat, &left_out, &abs, &work);
        let _ = rack_project::remove_tree(&work);
        inst.release()?;
        done
    })();
    o.p.close()?;
    result
}

/// The licence files that each of these members leaves out: those of its folder, among paths from the repository's root.
fn each_ones(o: &Open, members: &[&MemberInfo], left_out: &[String]) -> Result<Vec<Vec<String>>> {
    if left_out.is_empty() {
        return Ok(vec![vec![]; members.len()]);
    }
    let top = std::fs::canonicalize(&o.p.dir).map_err(|e| Error::wrap(Code::Io, e, "cannot resolve the workspace's folder"))?;
    let root = rack_publish::repository_root(&top)?;
    let folder_of = |path: &String| Path::new(path).parent().map(|folder| root.join(folder));
    let of = |m: &&MemberInfo| {
        let folder = if m.folder == "." { top.clone() } else { top.join(&m.folder) };
        left_out.iter().filter(|path| folder_of(path).as_ref() == Some(&folder)).cloned().collect::<Vec<_>>()
    };
    let each: Vec<Vec<String>> = members.iter().map(of).collect();
    match left_out.iter().find(|path| !each.iter().flatten().any(|p| p == *path)) {
        Some(path) => Err(Error::new(Code::InvalidArgument, format!("--leave-out {path}: it is in the folder of no member that is prepared here"))),
        None => Ok(each),
    }
}

#[allow(clippy::too_many_arguments)]
fn in_turn(e: &Env, o: &Open, members: &[&MemberInfo], infos: &[MemberInfo], (record, inst): (&rack_schema::ToolchainRecord, &rack_toolchain::Installed), cat: &Catalog, left_out: &[Vec<String>], out: &Path, work: &Path) -> Result<Vec<Checked>> {
    let published = |name: &str, version: &str| record_of(cat, name, version).is_some();
    // What the registry has once it took those that this command has prepared.
    let mut to_come = cat.clone();
    let mut proving = Proving::new(inst, work)?;
    let mut held = vec![];
    let mut done: Vec<Checked> = vec![];
    for (n, info) in members.iter().enumerate() {
        let prepared = |name: &str, version: &str| !published(name, version) && record_of(&to_come, name, version).is_some();
        let outcome = match turn(infos, &published, &prepared, info) {
            Turn::Published => Outcome::Published,
            Turn::Waits(awaited) => Outcome::Waits(awaited),
            Turn::Check => {
                e.progress.note(format!("member {} of {}: {} {}", n + 1, members.len(), info.name, info.version));
                let first = info.dependencies.iter().filter(|(name, version)| infos.iter().any(|i| i.name == **name) && prepared(name, version)).map(|(n, v)| (n.clone(), v.clone())).collect();
                let m = o.w.by_name(&info.name).expect("a member of the workspace");
                match member_prepared(e, o, m, (record, inst), &to_come, &left_out[n], &out.join(&info.name), proving.as_mut()) {
                    Ok(made) => {
                        let (can, archive) = rack_publish::record_to_come(&made.tree, &inst.manifest, rack_schema::Time::now())?;
                        let cas = e.manager.cache();
                        let digest = cas.put(&archive)?;
                        held.push(cas.hold(&[(digest, archive.len() as u64)].into())?);
                        to_come.parsed.cans.push(can);
                        if let Some(proving) = &mut proving {
                            proving.cans.insert(info.name.clone());
                        }
                        Outcome::Prepared { made: made.prepared, first, tests: rack_project::project_shows_tests(&o.p.dir.join(&info.folder))?, pushed: made.pushed }
                    }
                    Err(err) if is_its_own(&err) && !e.cancel.is_cancelled() => Outcome::Refused(with_its_logs(err, &o.p.reports(""), &out.join(&info.name))?),
                    Err(err) => return Err(err),
                }
            }
        };
        done.push(Checked { name: info.name.clone(), version: info.version.clone(), folder: info.folder.clone(), outcome });
    }
    held.into_iter().for_each(|h| h.release());
    Ok(done)
}

/// The failure of a member, with a copy of its log in `to`: the next member's take the place of the workspace's own.
fn with_its_logs(mut err: Error, reports: &Path, to: &Path) -> Result<Error> {
    let Some(Detail::Text(log)) = err.details.get_mut("log") else { return Ok(err) };
    if let Some(name) = Path::new(log.as_str()).strip_prefix(reports).ok().and_then(|p| p.file_name()) {
        let copy = to.join(name);
        std::fs::create_dir_all(to).and_then(|()| std::fs::copy(reports.join(name), &copy)).map_err(|e| Error::wrap(Code::Io, e, format!("cannot keep the log in {}", to.display())))?;
        *log = copy.to_string_lossy().into_owned();
    }
    Ok(err)
}

#[cfg(test)]
#[path = "together_test.rs"]
mod together_test;
