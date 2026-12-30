//! What rack keeps for all projects, listed and cleared (rack cache, and what commands tidy at their end; sections 7.6 and 11).

use std::path::{Path, PathBuf};

use rack_failure::{Code, Error, Result};
use rack_project::{Asker, Cleared, Homes, Kept, OUT, StaysWhy, bytes_under};
use rack_schema::Time;
use rack_transport::PruneResult;

use crate::consumer::Env;

/// How much what quick checks keep may take, of all projects together.
const CHECKS_CAP: u64 = 10 << 30;

/// What rack keeps for one project.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Listed {
    /// None where the folder does not say, or says it of another.
    pub project: Option<PathBuf>,
    pub folder: PathBuf,
    /// The project is still where it was.
    pub there: bool,
    pub used: Option<Time>,
    pub built_bytes: u64,
    pub checks_bytes: u64,
    pub bytes: u64,
}

/// What rack keeps in its cache, and the copies of edited files beside it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Listing {
    pub projects: Vec<Listed>,
    pub archives_bytes: u64,
    pub prepared_bytes: u64,
    /// What projects downloaded.
    pub downloads_bytes: u64,
    pub proofs_bytes: u64,
    /// Where the copies of files edited by hand are, and how many.
    pub replaced: PathBuf,
    pub replaced_files: u64,
}

fn measured(path: &Path) -> Result<u64> {
    bytes_under(path).map_err(|e| Error::wrap(Code::Io, e, format!("cannot measure {}", path.display())))
}

/// How many files are under a folder.
fn files_under(dir: &Path) -> u64 {
    std::fs::read_dir(dir).into_iter().flatten().flatten().map(|e| if e.file_type().is_ok_and(|t| t.is_dir()) { files_under(&e.path()) } else { 1 }).sum()
}

/// Lists what rack keeps (rack cache list). It holds nothing and changes nothing.
pub fn cache_list(m: &rack_toolchain::Manager) -> Result<Listing> {
    let homes = m.dirs.homes();
    let of = |k: Kept| {
        Ok(Listed {
            there: k.is_there(),
            built_bytes: measured(&k.home.at(OUT))?,
            checks_bytes: measured(&k.home.at("check"))?,
            bytes: measured(&k.home.dir)?,
            folder: k.home.dir,
            project: k.project,
            used: k.used,
        })
    };
    Ok(Listing {
        projects: homes.all()?.into_iter().map(of).collect::<Result<_>>()?,
        archives_bytes: measured(&m.dirs.cas())?,
        prepared_bytes: measured(&m.dirs.prepared())?,
        downloads_bytes: measured(&m.dirs.downloads())?,
        proofs_bytes: measured(&m.dirs.proofs())?,
        replaced_files: files_under(&homes.replaced),
        replaced: homes.replaced,
    })
}

/// Which projects a prune is told to clear.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Which {
    /// The one at this path, which may be gone.
    At(PathBuf),
    All,
}

/// What came of one project's folder.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ClearedProject {
    pub project: Option<PathBuf>,
    pub folder: PathBuf,
    pub cleared: Cleared,
}

/// What a prune removed, and what the cache keeps.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Pruned {
    pub removed_bytes: u64,
    pub retained_bytes: u64,
    /// The projects whose folders went, in part or whole, and those that would have gone and stay.
    pub projects: Vec<ClearedProject>,
}

fn now(e: &Env) -> Time {
    e.manager.now.as_ref().map_or_else(Time::now, |now| now())
}

fn clear(e: &Env, kept: &[Kept], asker: Asker) -> Result<Vec<ClearedProject>> {
    kept.iter().map(|k| Ok(ClearedProject { project: k.project.clone(), folder: k.home.dir.clone(), cleared: k.clear(asker, now(e))? })).collect()
}

fn removed(projects: &[ClearedProject]) -> u64 {
    projects.iter().map(|p| if let Cleared::Gone { bytes, .. } = p.cleared { bytes } else { 0 }).sum()
}

/// Removes the cached archives that no installed toolchain came from and nothing uses, what projects downloaded and none is using, what quick checks prepared of toolchains
/// that none is using, the proof results of toolchains that are not installed, and the folders of projects that are gone (rack
/// cache prune).
pub fn cache_prune(e: &Env) -> Result<Pruned> {
    let homes = e.manager.dirs.homes();
    let mut projects = clear(e, &homes.all()?, Asker::Prune)?;
    let kept: std::collections::BTreeSet<String> = e.manager.installed_archives()?.into_iter().collect();
    let cas = e.manager.cache();
    let mut all = if cas.dir.exists() { cas.prune(|d| kept.contains(d))? } else { PruneResult { removed_bytes: 0, retained_bytes: 0 } };
    let (gone, stay) = crate::quick::prune(&e.manager.dirs.prepared())?;
    let downloads = e.manager.downloads().prune()?;
    let proofs = crate::proofs::prune(e, &kept)?;
    all.removed_bytes += gone + downloads.0 + proofs.removed_bytes + removed(&projects) + crate::program::prune(e)?;
    all.retained_bytes += stay + downloads.1 + proofs.retained_bytes + measured(&homes.projects)? + measured(&e.manager.dirs.installing())?;
    projects.retain(|p| !matches!(p.cleared, Cleared::Left(StaysWhy::There)));
    Ok(Pruned { removed_bytes: all.removed_bytes, retained_bytes: all.retained_bytes, projects })
}

/// Clears what rack keeps for the projects named, and nothing else (rack cache prune --here, --project and --all).
pub fn clear_projects(e: &Env, which: &Which) -> Result<Pruned> {
    let homes = e.manager.dirs.homes();
    let kept = match which {
        Which::All => homes.all()?,
        Which::At(path) => vec![homes.find(path)?.ok_or_else(|| Error::new(Code::InvalidArgument, format!("rack keeps nothing for a project at {}: `rack cache list` shows for which it does", path.display())))?],
    };
    let projects = clear(e, &kept, Asker::Named)?;
    Ok(Pruned { removed_bytes: removed(&projects), retained_bytes: measured(&homes.projects)?, projects })
}

/// Tidies what rack keeps for projects, at the end of a command that holds its own: the folders of those that are gone for long,
/// and what quick checks keep beyond its room. It never fails the command.
pub(crate) fn tidy(e: &Env) {
    if e.cancel.is_cancelled() {
        return;
    }
    let homes = e.manager.dirs.homes();
    if let Err(why) = tidy_gone(e, &homes).and_then(|()| tidy_checks(e, &homes)) {
        e.progress.warning(format!("what rack keeps for other projects is not tidied: {why}"));
    }
}

fn tidy_gone(e: &Env, homes: &Homes) -> Result<()> {
    for p in clear(e, &homes.all()?, Asker::Tidy)? {
        let (Cleared::Gone { bytes, change, .. }, Some(project)) = (&p.cleared, &p.project) else { continue };
        // What has to stay was told of when the rest went. Nobody asked now, and nothing is cleared.
        if *bytes == 0 {
            continue;
        }
        e.progress.note(format!("cleared what rack kept for {}, which is gone", project.display()));
        if let Some(c) = change {
            e.progress.warning(told_of(c));
        }
    }
    Ok(())
}

/// What a person is told of a change that cannot be finished.
pub fn told_of(c: &rack_project::Unfinished) -> String {
    format!("rack was cut off while it changed {} there, and cannot finish it: {}. What it would have written stays in {}", c.files.join(" and "), c.why, c.at.display())
}

fn tidy_checks(e: &Env, homes: &Homes) -> Result<()> {
    let cannot = |err: std::io::Error| Error::wrap(Code::Io, err, "cannot measure the room for what quick checks keep");
    let gone = homes.trim_checks(|used| {
        let (need, free) = (rack_toolchain::MIN_FREE_BYTES, (e.manager.host.free_bytes)(&homes.projects).map_err(cannot)?);
        // What else rack holds is measured only where it decides: it is thousands of files.
        let held = if free >= need { 0 } else { e.manager.dirs.held_bytes().map_err(cannot)?.saturating_sub(used) };
        Ok(rack_project::budget(CHECKS_CAP, need, free, used, held))
    })?;
    if !gone.is_empty() {
        let bytes: u64 = gone.iter().map(|(_, bytes)| bytes).sum();
        e.progress.note(format!("cleared what quick checks kept for {}, {:.1} GB, the least recently used first: the next check there prepares it again", crate::consumer::count_of(gone.len(), "project"), bytes as f64 / 1e9));
    }
    Ok(())
}

#[cfg(test)]
#[path = "clear_test.rs"]
mod clear_test;
