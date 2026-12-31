//! What an author submits (rack can prepare; sections 8.2 and 8.4, F13).

use std::fs;
use std::path::{Path, PathBuf};

use rack_failure::{Code, Error, Result};
use rack_licenses::is_licence_file;
use rack_project::NotTaken;
use rack_schema::{EntryVersion, Manifest, ToolchainManifest, Status};

use crate::archive::{archive_name, pack};
use crate::policy::{NOTICE_FILE, RULE_FILES, RULE_UNCOMMITTED, Extent, check_can, in_can, miscased, policy_error};
use crate::recipe::author_terms;
use crate::snapshot::{prepare_out, unwritable};
use crate::state::create_file;
use crate::tree::{Compared, Git, Tree, read_dir, read_regular};

/// Reads a library project's can tree: the root files a can may have and everything in its
/// folders ([`in_can`]), and beside a build script every other file that git has or would add ([`Extent`]). What else the project has is not the can's: [`left_out`] names it. A
/// root entry whose name is a can's but for its case is refused, since a filesystem that ignores
/// case would take it for the can's own. `licences_left_out` are the licence files, by their paths from the repository's
/// root, that are not known texts and that the author leaves out knowingly.
pub fn read_project(dir: &Path, licences_left_out: &[String]) -> Result<Tree> {
    let mut licences = Vec::new();
    for (name, _) in root_entries(dir)? {
        if let Some(want) = miscased(&name) {
            return Err(policy_error(RULE_FILES, &name, format!("{name} differs only in case from {want}, a can's own: rename one of them")));
        }
        if is_licence_file(&name) {
            let path = dir.join(&name);
            let meta = fs::symlink_metadata(&path).map_err(|e| Error::wrap(Code::Io, e, format!("cannot inspect {}", path.display())))?;
            let data = match meta.file_type() {
                t if t.is_file() => Ok(read_regular(&path, meta.len())?),
                t if t.is_dir() => Err("is a folder, not a file".to_string()),
                t if t.is_symlink() => Err("is a link: a can holds regular files only".to_string()),
                _ => Err("is no regular file".to_string()),
            };
            licences.push((name, data));
        }
    }
    licences.sort();
    let manifest = rack_project::read_bounded(&dir.join(rack_project::MANIFEST_FILE), rack_schema::MAX_MANIFEST_BYTES as u64)?;
    let terms = author_terms(manifest.as_deref(), &folder_of(dir)?, licences_left_out, &licences)?;
    // Which licence files the can has is the licence's to say, whatever a build script may read.
    let unlicensed = |rel: &str| is_licence_file(rel) && !terms.iter().any(|t| t == rel);
    let licence = |rel: &str| is_licence_file(rel) && terms.iter().any(|t| t == rel);
    if !rack_project::project_has_script(dir)? {
        return read_dir(dir, &|rel: &str| unlicensed(rel) || !(licence(rel) || in_can(rel)));
    }
    let paths = match repository(dir)? {
        (dir, Some(_)) => Git::new(dir).listed()?,
        (dir, None) => files_below(&dir)?,
    };
    let extent = Extent::of(paths.iter().map(String::as_str));
    let mut taken = std::collections::BTreeSet::new();
    for p in paths.iter().filter(|p| extent.has(p)) {
        // With each folder on the way, which is read for them.
        taken.extend(p.match_indices('/').map(|(i, _)| p[..i].to_string()).chain([p.clone()]));
    }
    read_dir(dir, &|rel: &str| unlicensed(rel) || !(licence(rel) || in_can(rel) || taken.contains(rel)))
}

/// A project's folder from the root of its repository, or the root itself, also for a project in none.
fn folder_of(dir: &Path) -> Result<String> {
    let (dir, root) = repository(dir)?;
    let below = root.as_ref().and_then(|root| dir.strip_prefix(root).ok()).map(|p| p.to_string_lossy().into_owned()).unwrap_or_default();
    Ok(if below.is_empty() { rack_schema::ROOT_FOLDER.to_string() } else { below })
}

/// The files below a folder, by their paths from it, but for what is hidden.
fn files_below(dir: &Path) -> Result<Vec<String>> {
    fn walk(dir: &Path, rel: &str, out: &mut Vec<String>) -> Result<()> {
        for (name, folder) in root_entries(dir)?.into_iter().filter(|(name, _)| !name.starts_with('.')) {
            let at = format!("{rel}{name}");
            if folder { walk(&dir.join(&name), &format!("{at}/"), out)? } else { out.push(at) }
        }
        Ok(())
    }
    let mut out = Vec::new();
    walk(dir, "", &mut out)?;
    Ok(out)
}

/// What a project's folder has that is not in its can `t`, sorted, a folder with a slash at its end.
/// Two are not named: .git, and .rack, which holds only what rack made.
pub fn left_out(dir: &Path, t: &Tree) -> Result<Vec<String>> {
    let packed: std::collections::BTreeSet<&str> = t.files.iter().filter_map(|f| f.path.split('/').next()).collect();
    let mut names: Vec<String> = root_entries(dir)?
        .into_iter()
        .filter(|(name, _)| if is_licence_file(name) { t.get(name).is_none() } else { !in_can(name) && !packed.contains(name.as_str()) })
        .filter(|(name, _)| name != ".git" && name != rack_project::STATE_DIR)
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

/// The root of the repository that `dir` is in, resolved, or `dir` itself in none.
pub fn repository_root(dir: &Path) -> Result<PathBuf> {
    let (dir, root) = repository(dir)?;
    Ok(root.unwrap_or(dir))
}

/// Compares a project's can tree, read from `dir`, with the commit its repository is at.
pub fn compare_with_commit(dir: &Path, t: &Tree) -> Result<Compared> {
    match repository(dir)? {
        (dir, Some(_)) => {
            // A licence file that the can leaves out is there; one that the commit has and the folder lacks is missing.
            let licence = |p: &str| t.get(p).is_some() || !dir.join(p).exists();
            Git::new(dir.clone()).compare(t, &licence)
        }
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

/// The file in which a crate declares what its functions may do beside giving their results: Rattle's table of
/// allowances.
pub(crate) const ALLOWANCES_FILE: &str = "specs/Allows.antt";

/// The file with the least there is, for an author who has none.
const ALLOWANCES_LEAST: &str = "from Prim.Native.String use String
from RattleDescriptions.Mode use Allowance, allocations, no_more, unrestricted
from std.List use List, [], ◌∷◌

abbrev pub allowances {𝓁} : List (String × Allowance {𝓁})
allowances = [ (\"\", no_more) ]
";

/// Who reads what rack says of a can.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Reader {
    /// The library's author.
    Author,
    /// Whoever packages another's library by a recipe, and cannot change its files.
    Packager,
}

/// What rack says of a can that does not declare its allowances. It is no reason to refuse the can: Rattle leaves the
/// table to the author, who may also leave a function open in it. So only the file is looked for, and the compiler
/// reads what it says. Nothing calls the functions of a program, so none is asked of it.
pub fn allowances_remark(m: &Manifest, t: &Tree, reader: Reader) -> Option<String> {
    if m.kind == "bin" || t.get(ALLOWANCES_FILE).is_some() {
        return None;
    }
    let remedy = match reader {
        Reader::Author => format!("Write it as below, and the line `pub mod Allows` in specs/Lib.antt, above its imports. (\"\", no_more) is for functions that do nothing besides: put (\"\", allocations) there if they use the heap, or (\"\", unrestricted) if they may do anything\n\n{ALLOWANCES_LEAST}"),
        Reader::Packager => "The library is usable as it is, and its author can add it".to_string(),
    };
    let name = &m.name;
    Some(format!("{name} has no {ALLOWANCES_FILE}, the file that declares what its functions may do beside giving their results. Rattle takes them as able to do anything, so a crate that proves such limits of its own cannot call them. {remedy}"))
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

/// Where a can's source is: what the index needs of it beside the can's version and digest.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Source {
    /// `https://github.com/OWNER/REPO`.
    pub repository: String,
    /// The can's folder in it, or `.` for its root.
    pub folder: String,
    pub commit: String,
    /// Whether a branch or tag that this clone knows the repository to have holds the commit.
    pub pushed: bool,
    /// The digest of the recipe that packages the can, when its author does not.
    pub recipe: Option<String>,
    /// The cans below it that call C, where a recipe packages it.
    pub foreign: Vec<String>,
    /// What its crates are given of the toolchain's library, where a recipe packages it, as [`rack_project::Given::table`] has it.
    pub libraries: std::collections::BTreeMap<String, rack_schema::Libraries>,
    /// The author's licence files that are not known texts and are left out knowingly.
    pub left_out: Vec<String>,
}

/// Where the can of the project at `dir` is, when that is a commit of a GitHub repository.
pub fn source_of(dir: &Path, c: &Compared, licences_left_out: &[String]) -> Result<Option<Source>> {
    let Compared::Commit { commit, .. } = c else { return Ok(None) };
    let git = Git::new(dir);
    let Some(repository) = git.origin() else { return Ok(None) };
    Ok(Some(Source { repository, folder: git.folder()?, commit: commit.clone(), pushed: git.is_on(commit, &["refs/remotes/origin"])?, recipe: None, foreign: vec![], libraries: Default::default(), left_out: licences_left_out.to_vec() }))
}

/// The version's table for the can's entry in the index, in a prepared can's folder.
pub const VERSION_FILE: &str = "version.toml";

/// What rack can prepare made.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Prepared {
    pub archive_path: PathBuf,
    pub sha256: String,
    /// The version's table for the can's entry in the index, and its file; none when the project
    /// is not in a GitHub repository.
    pub version: Option<(PathBuf, String)>,
    /// What the crate's author says in a build file of their own and a recipe's can does not take over.
    pub not_taken: Vec<NotTaken>,
}

/// Makes what a library's author submits (sections 8.2 and 8.4, F13) from its can tree, checked
/// with the toolchain it selects: the canonical archive, to look into and compare, and the version's
/// table for the index, which names the source and the archive's digest. `out` must not exist or
/// be empty.
pub fn prepare(t: &Tree, toolchain: &ToolchainManifest, source: Option<&Source>, out: &Path) -> Result<Prepared> {
    check_can(t, toolchain)?;
    prepare_out(out)?;
    write_prepared(t, toolchain, source, out)
}

/// The same, in the folder `out`, which is there and may hold other files.
pub fn write_prepared(t: &Tree, toolchain: &ToolchainManifest, source: Option<&Source>, out: &Path) -> Result<Prepared> {
    let can = check_can(t, toolchain)?;
    let m = &can.manifest;
    let archive = pack(&m.name, &m.version, t)?;
    let sha256 = rack_project::sha256(&archive);
    let archive_path = out.join(archive_name(&m.name, &m.version, &sha256));
    create_file(&archive_path, &archive, 0o644).map_err(unwritable(out))?;
    let version = match source {
        None => None,
        Some(s) => {
            let v = EntryVersion {
                version: m.version.clone(),
                repository: s.repository.clone(),
                folder: s.folder.clone(),
                commit: s.commit.clone(),
                sha256: sha256.clone(),
                recipe: s.recipe.clone(),
                foreign: s.foreign.clone(),
                libraries: s.libraries.clone(),
                // Whoever submits it knows what its script looks for.
                packages: vec![],
                left_out: s.left_out.clone(),
                state: Status::Active,
                reason: None,
            };
            let (path, text) = (out.join(VERSION_FILE), v.text());
            create_file(&path, text.as_bytes(), 0o644)?;
            Some((path, text))
        }
    };
    Ok(Prepared { archive_path, sha256, version, not_taken: vec![] })
}
