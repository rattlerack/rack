//! What an author submits (rack can prepare; sections 8.2 and 8.4, F13).

use std::fs;
use std::path::{Path, PathBuf};

use rack_failure::{Code, Error, Result};
use rack_licenses::terms;
use rack_project::NotTaken;
use rack_schema::{EntryVersion, Manifest, ToolchainManifest, Status};

use crate::archive::{archive_name, pack};
use crate::policy::{RULE_FILES, RULE_UNCOMMITTED, Extent, check_can, in_can, is_stray, miscased, named_in, place_named, policy_error};
use crate::recipe::{Name, Origin, given};
use crate::snapshot::{prepare_out, unwritable};
use crate::state::create_file;
use crate::tree::{Compared, File, Git, NotHeld, Sieve, Tree, read_dir, read_regular};

/// What a project's folder gives its can.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Project {
    pub tree: Tree,
    /// The files of terms in it that are from the root of the repository and not from the project's folder.
    pub from_root: Vec<String>,
    /// What the can would have and cannot hold, each with the reason.
    pub not_held: Vec<NotHeld>,
}

/// Reads a project's can: the root files a can may have and everything in its
/// folders ([`in_can`]), the files of terms at the root of its repository whose names it lacks, and beside a build script every other file that
/// git has or would add ([`Extent`]). What else the project has is not the can's: [`left_out`] names it. A
/// root entry whose name is a can's but for its case is refused, since a filesystem that ignores
/// case would take it for the can's own.
pub fn read_project(dir: &Path) -> Result<Project> {
    for (name, _) in root_entries(dir)? {
        if let Some(want) = miscased(&name) {
            return Err(policy_error(RULE_FILES, &name, format!("{name} differs only in case from {want}, a can's own: rename one of them")));
        }
    }
    let (resolved, root) = repository(dir)?;
    let mut taken = std::collections::BTreeSet::new();
    let script = rack_project::project_has_script(dir)?;
    if script {
        let paths = if root.is_some() { Git::new(resolved.clone()).listed()? } else { files_below(&resolved)? };
        let extent = Extent::of(paths.iter().map(String::as_str));
        for p in paths.iter().filter(|p| extent.has(p)) {
            // With each folder on the way, which is read for them.
            taken.extend(p.match_indices('/').map(|(i, _)| p[..i].to_string()).chain([p.clone()]));
        }
    }
    let (here, mut not_held) = read_held(dir, false, script, &|rel| in_can(rel) || taken.contains(rel))?;
    let manifest = here.get(rack_project::MANIFEST_FILE).map(<[u8]>::to_vec);
    let Some(root) = root.filter(|root| *root != resolved) else {
        return Ok(Project { tree: with_named(&resolved, here, manifest.as_deref())?, from_root: vec![], not_held });
    };
    let (top, not_at_root) = given_by_root(&root, &here)?;
    let has = |path: &str| here.files.iter().any(|f| terms(&f.path).map(str::to_lowercase) == terms(path).map(str::to_lowercase));
    not_held.extend(not_at_root.into_iter().filter(|n| !has(&n.path)));
    Ok(Project { from_root: top.iter().map(|f| f.path.clone()).collect(), tree: with_named(&root, Tree::new([here.files, top].concat()), manifest.as_deref())?, not_held })
}

/// The files of terms that a project's can has, from the project's folder and from the root of its repository.
pub fn terms_of(dir: &Path) -> Result<Tree> {
    let (resolved, root) = repository(dir)?;
    let (here, _) = read_held(dir, false, false, &|rel| terms(rel).is_some())?;
    let top = root.as_ref().filter(|root| **root != resolved).map(|root| given_by_root(root, &here)).transpose()?;
    let manifest = rack_project::read_bounded(&resolved.join(rack_project::MANIFEST_FILE), rack_schema::MAX_MANIFEST_BYTES as u64)?;
    with_named(root.as_ref().unwrap_or(&resolved), Tree::new([here.files, top.map_or_else(Vec::new, |(top, _)| top)].concat()), manifest.as_deref())
}

/// A can's files with those of terms that its rack.toml, `manifest`, names from the folder `root`, which is the repository's, or the project's own in none.
fn with_named(root: &Path, t: Tree, manifest: Option<&[u8]>) -> Result<Tree> {
    let mut named = Vec::new();
    for path in named_in(manifest) {
        let size = size_below(root, &path)?;
        let place = place_named(&path, size, t.files.iter().map(|f| f.path.as_str()))?;
        named.push(File { path: place, data: read_regular(&root.join(&path), size.expect("it has a place"))? });
    }
    Ok(Tree::new([t.files, named].concat()))
}

/// The size of the file at a path below a folder, or what is there instead of one. No link on the way is followed.
fn size_below(root: &Path, path: &str) -> Result<std::result::Result<u64, &'static str>> {
    let ends = path.match_indices('/').map(|(i, _)| i).chain([path.len()]);
    for at in ends {
        let meta = match fs::symlink_metadata(root.join(&path[..at])) {
            Ok(meta) => meta,
            Err(e) if matches!(e.kind(), std::io::ErrorKind::NotFound | std::io::ErrorKind::NotADirectory) => return Ok(Err("is not in the repository")),
            Err(e) => return Err(Error::wrap(Code::Io, e, format!("cannot inspect {path}"))),
        };
        if meta.is_symlink() {
            return Ok(Err(if at == path.len() { "is a link" } else { "is behind a link" }));
        }
        if at == path.len() {
            return Ok(if meta.is_file() { Ok(meta.len()) } else if meta.is_dir() { Err("is a folder") } else { Err("is not a regular file") });
        }
    }
    unreachable!("a path has an end")
}

/// The files of terms at a repository's root that a can has beside those `here`, which are from its own folder; and those there that no can holds.
fn given_by_root(root: &Path, here: &Tree) -> Result<(Vec<File>, Vec<NotHeld>)> {
    let (top, not_held) = read_held(root, true, false, &|rel| terms(rel).is_some())?;
    let names = |t: &Tree| t.files.iter().filter_map(|f| Name::of(&f.path, &Extent::default())).collect::<Vec<_>>();
    let from_top = given(&names(here), &names(&top), &[]);
    let is_given = |path: &str| Name::of(path, &Extent::default()).is_some_and(|n| from_top.contains(&(n, Origin::Top)));
    Ok((top.files.into_iter().filter(|f| is_given(&f.path)).collect(), not_held))
}

/// Reads those files below a folder that `wanted` names, but for what is hidden, for files of terms that a can cannot hold, without a build `script` for
/// what is no source in the can's folders, and with one for what only it may read and no can holds by its name. These are given beside them.
fn read_held(dir: &Path, at_root: bool, script: bool, wanted: &dyn Fn(&str) -> bool) -> Result<(Tree, Vec<NotHeld>)> {
    let (sieve, strays) = (std::cell::RefCell::new(Sieve::new(at_root)), std::cell::RefCell::new(Vec::new()));
    let skip = |rel: &str| {
        let name = rel.rsplit('/').next().unwrap_or_default();
        if name.starts_with('.') {
            // Only a folder that the can has is read: what is hidden beside the can's files is no more its own than what else is there.
            if rel != name {
                sieve.borrow_mut().hidden(rel);
            }
            return true;
        }
        if !wanted(rel) {
            return true;
        }
        let is_folder = || fs::symlink_metadata(dir.join(rel)).is_ok_and(|meta| meta.is_dir());
        if !script && is_stray(rel) && !is_folder() {
            strays.borrow_mut().push(rel.to_string());
            return true;
        }
        if script && !is_folder() && sieve.borrow_mut().unnameable(rel) {
            return true;
        }
        let Some(meta) = terms(rel).and_then(|_| fs::symlink_metadata(dir.join(rel)).ok()).filter(|meta| !meta.is_dir()) else { return false };
        let size = if meta.is_symlink() { Err("is a link") } else if meta.is_file() { Ok(meta.len()) } else { Err("is not a regular file") };
        !sieve.borrow_mut().holds(rel, size)
    };
    let tree = read_dir(dir, &skip)?;
    let mut sieve = sieve.into_inner();
    sieve.strays(&strays.into_inner(), tree.files.iter().filter(|f| f.path.starts_with("src/")).map(|f| f.data.as_slice()))?;
    Ok((tree, sieve.not_held))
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
        .filter(|(name, _)| !packed.contains(name.as_str()) && (!in_can(name) || terms(name).is_some()))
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
        (dir, Some(_)) => Git::new(dir).compare(t),
        (_, None) => Ok(Compared::NoRepository),
    }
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
}

/// Where the can of the project at `dir` is, when that is a commit of a GitHub repository.
pub fn source_of(dir: &Path, c: &Compared) -> Result<Option<Source>> {
    let Compared::Commit { commit, .. } = c else { return Ok(None) };
    let git = Git::new(dir);
    let Some(repository) = git.origin() else { return Ok(None) };
    Ok(Some(Source { repository, folder: git.folder()?, commit: commit.clone(), pushed: git.is_on(commit, &["refs/remotes/origin"])?, recipe: None, foreign: vec![], libraries: Default::default() }))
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
