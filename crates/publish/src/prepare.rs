//! An author's candidate submission (rack can prepare; sections 8.2 and 8.4, F13).

use std::fs;
use std::path::{Path, PathBuf};

use rack_failure::{Code, Error, Result};
use rack_schema::{SdkManifest, Submission};

use crate::archive::{archive_name, file_hashes, pack};
use crate::policy::{NOTICE_FILE, RULE_FILES, RULE_UNCOMMITTED, check_can, in_can, miscased, policy_error};
use crate::review::{SOURCE_DIR, SUBMISSION_FILE};
use crate::snapshot::prepare_out;
use crate::state::create_file;
use crate::tree::{Compared, Git, Tree, read_dir};

/// Reads a library project's can tree: the root files a can may have and everything in its
/// folders ([`in_can`]). What else the project has is not the can's: [`left_out`] names it. A
/// root entry whose name is a can's but for its case is refused, since a filesystem that ignores
/// case would take it for the can's own.
pub fn read_project(dir: &Path) -> Result<Tree> {
    for (name, _) in root_entries(dir)? {
        if let Some(want) = miscased(&name) {
            return Err(policy_error(RULE_FILES, &name, format!("{name} differs only in case from {want}, a can's own: rename one of them")));
        }
    }
    read_dir(dir, &|rel: &str| !in_can(rel))
}

/// What a project's folder has that is not its can's, sorted, a folder with a slash at its end.
/// Two are not named: .git, and .rack, which holds only what rack made.
pub fn left_out(dir: &Path) -> Result<Vec<String>> {
    let mut names: Vec<String> = root_entries(dir)?
        .into_iter()
        .filter(|(name, _)| !in_can(name) && name != ".git" && name != rack_project::STATE_DIR)
        .map(|(name, folder)| if folder { format!("{name}/") } else { name })
        .collect();
    names.sort();
    Ok(names)
}

/// The names in a project's folder, and whether each is a folder.
fn root_entries(dir: &Path) -> Result<Vec<(String, bool)>> {
    let fail = |e| Error::wrap(Code::Io, e, format!("cannot read {}", dir.display()));
    let mut names = Vec::new();
    for entry in fs::read_dir(dir).map_err(fail)? {
        let entry = entry.map_err(fail)?;
        names.push((entry.file_name().to_string_lossy().into_owned(), entry.file_type().map_err(fail)?.is_dir()));
    }
    Ok(names)
}

/// Whether something is at `p`, a link among them.
fn is_there(p: &Path) -> Result<bool> {
    match fs::symlink_metadata(p) {
        Ok(_) => Ok(true),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(false),
        Err(e) => Err(Error::wrap(Code::Io, e, format!("cannot inspect {}", p.display()))),
    }
}

/// A project's folder, resolved, and the root of the repository it is in: that folder, or the
/// nearest above it, that has a .git.
fn repository(dir: &Path) -> Result<(PathBuf, Option<PathBuf>)> {
    let dir = fs::canonicalize(dir).map_err(|e| Error::wrap(Code::Io, e, format!("cannot resolve {}", dir.display())))?;
    for above in dir.ancestors() {
        if is_there(&above.join(".git"))? {
            let root = above.to_path_buf();
            return Ok((dir, Some(root)));
        }
    }
    Ok((dir, None))
}

/// Compares a project's can tree, read from `dir`, with the commit its repository is at.
pub fn compare_with_commit(dir: &Path, t: &Tree) -> Result<Compared> {
    match repository(dir)? {
        (dir, Some(_)) => Git::new(dir).compare(t, &in_can),
        (_, None) => Ok(Compared::NoRepository),
    }
}

/// The NOTICE at the root of the repository of a can that has none of its own: what it says may
/// be of the can too, and the can's archive does not hold it.
pub fn notice_outside(dir: &Path, t: &Tree) -> Result<Option<PathBuf>> {
    let (dir, Some(root)) = repository(dir)? else { return Ok(None) };
    let notice = root.join(NOTICE_FILE);
    Ok((t.get(NOTICE_FILE).is_none() && root != dir && is_there(&notice)?).then_some(notice))
}

/// What rack says of a [`notice_outside`].
pub fn notice_remark(notice: &Path) -> String {
    format!("the can has no NOTICE, and its repository has {}: if that covers files of the can, put a NOTICE beside its rack.toml", notice.display())
}

/// Refuses a can whose files are not those of its repository's commit (section 8.4), so that
/// the commit packs to the same can on every machine. A project in no repository passes.
pub fn require_committed(c: &Compared) -> Result<()> {
    let differences = match c {
        Compared::NoRepository => return Ok(()),
        Compared::NoCommit => return Err(policy_error(RULE_UNCOMMITTED, "", "the project's repository has no commit yet: commit the can's files first")),
        Compared::Commit { differences, .. } => differences,
    };
    let Some(first) = differences.first() else { return Ok(()) };
    let each: Vec<String> = differences.iter().take(MAX_NAMED).map(|d| format!("{} {}", d.path, d.state.text())).collect();
    let more = if differences.len() > MAX_NAMED { format!("; and {} more", differences.len() - MAX_NAMED) } else { String::new() };
    Err(policy_error(RULE_UNCOMMITTED, &first.path, format!("the can's files are not those of the commit: {}{more}. Commit them, or restore the commit's", each.join("; "))))
}

/// The most files one refusal names.
const MAX_NAMED: usize = 10;

/// What rack can prepare made.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Prepared {
    pub archive_path: PathBuf,
    pub manifest_path: PathBuf,
    pub sha256: String,
}

/// Makes a library's candidate submission (sections 8.2 and 8.4, F13) from its can tree,
/// checked with the SDK it selects, whose lock has the digest `lock_sha256`: the canonical
/// archive, submission.json, and source/, the exact files packed, which the author submits with
/// submission.json. `out` must not exist or be empty.
pub fn prepare(t: &Tree, sdk: &SdkManifest, lock_sha256: &str, out: &Path) -> Result<Prepared> {
    let can = check_can(t, sdk)?;
    let m = &can.manifest;
    let archive = pack(&m.name, &m.version, t)?;
    let sub = Submission {
        name: m.name.clone(),
        version: m.version.clone(),
        archive_sha256: rack_project::sha256(&archive),
        size_bytes: archive.len() as i64,
        sdk_id: sdk.id.clone(),
        manifest_sha256: rack_project::manifest_sha256(m)?,
        lock_sha256: lock_sha256.to_string(),
        author_metadata: can.metadata.clone(),
        source_file_hashes: file_hashes(t),
    };
    let data = rack_schema::canonical(&sub.value()).map_err(|e| Error::wrap(Code::Internal, e, "cannot encode submission.json"))?;
    Submission::parse(&data).map_err(|e| Error::wrap(Code::Internal, e, "submission.json would be invalid"))?;
    prepare_out(out)?;
    let res = Prepared {
        archive_path: out.join(archive_name(&m.name, &m.version, &sub.archive_sha256)),
        manifest_path: out.join(SUBMISSION_FILE),
        sha256: sub.archive_sha256.clone(),
    };
    for f in &t.files {
        let target = out.join(SOURCE_DIR).join(&f.path);
        let parent = target.parent().unwrap_or(out);
        fs::create_dir_all(parent).map_err(|e| Error::wrap(Code::Io, e, format!("cannot create {}", parent.display())))?;
        create_file(&target, &f.data, 0o644)?;
    }
    create_file(&res.archive_path, &archive, 0o644)?;
    create_file(&res.manifest_path, &data, 0o644)?;
    Ok(res)
}
