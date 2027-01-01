//! Cans that the registry packages by a recipe (specification section 8.4): a rack.toml kept
//! beside the index's entries, and a build script where one is needed, for a crate whose author's repository has none; and which of its
//! author's files of terms any can has. [`take`] and [`given`] follow formal/RackFormal/Recipe.lean, definition by definition; a defect is fixed there first.

use std::path::{Path, PathBuf};

use rack_failure::{Code, Error, Result};
use rack_project::{BUILD_FILE, MANIFEST_FILE, MODULE_FILE, NotTaken, SCRIPT_FILE, SOURCE_FOLDERS, sha256};
use rack_schema::{MAX_ENTRY_BYTES, MAX_MANIFEST_BYTES, Manifest, ROOT_FOLDER, ToolchainManifest};

use crate::policy::{Extent, README_FILE, RULE_FILES, RULE_MANIFEST, RULE_RECIPE, RULE_SOURCE, miscased, policy_error};
use crate::prepare::Source;
use crate::tree::{AuthorsBuild, File, Git, NotHeld, Tree};

/// The end of the name of a recipe's file, after the version, and of the build script's beside it.
pub(crate) const RECIPE_SUFFIX: &str = ".toml";
pub(crate) const SCRIPT_SUFFIX: &str = ".build.rt";

/// The most that a recipe's build script may hold, as an entry of the index may.
pub(crate) const MAX_SCRIPT_BYTES: usize = MAX_ENTRY_BYTES;

/// What packages a crate whose author does not.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Recipe {
    /// The can's rack.toml.
    pub manifest: Vec<u8>,
    /// The can's build.rt, for a crate that needs one and whose author has none.
    pub script: Option<Vec<u8>>,
}

impl Recipe {
    /// The digest that a version of the index names its recipe by: that of the rack.toml, and where there is a build script, that of
    /// the list of both, as `sha256sum` writes it. No rack.toml reads as such a list.
    pub fn digest(&self) -> String {
        match &self.script {
            None => sha256(&self.manifest),
            Some(script) => sha256(format!("{}  {MANIFEST_FILE}\n{}  {SCRIPT_FILE}\n", sha256(&self.manifest), sha256(script)).as_bytes()),
        }
    }

    /// Reads the recipe whose rack.toml is the file `path`, with the build script that lies beside it, if one does. None where that file is not there.
    pub fn read(path: &Path) -> Result<Option<Recipe>> {
        let Some(manifest) = rack_project::read_bounded(path, MAX_MANIFEST_BYTES as u64)? else { return Ok(None) };
        let script = script_beside(path).map(|script| rack_project::read_bounded(&script, MAX_SCRIPT_BYTES as u64)).transpose()?.flatten();
        Ok(Some(Recipe { manifest, script }))
    }
}

/// Where the build script of the recipe in the file `path` lies: VERSION.build.rt beside VERSION.toml.
fn script_beside(path: &Path) -> Option<PathBuf> {
    let version = path.file_name()?.to_str()?.strip_suffix(RECIPE_SUFFIX)?;
    Some(path.with_file_name(format!("{version}{SCRIPT_SUFFIX}")))
}

// --- The model's decision -----------------------------------------------------------------

/// A file of a can, by what it is.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Name {
    Manifest,
    Module,
    Build,
    /// A file of terms or a folder of them, by its name in small letters: a file system may take two names that differ in case alone for one.
    Terms(String),
    /// A file of terms that the can's rack.toml names, by its path from the repository's root. It lies in the can's folder of them, under that path.
    Named(String),
    Readme,
    Script,
    /// A file under src/, specs/, proofs/ or lemmas/, and where there is a build script, any other that it may read.
    Source(String),
}

/// Where a file of the can is from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Origin {
    Recipe,
    /// Made by rack from the recipe.
    Generated,
    /// The crate's folder at the author's commit.
    Folder,
    /// The root of the author's repository at that commit.
    Top,
    /// Where the rack.toml says, in the author's repository at that commit.
    Repository,
}

/// Why a recipe is refused.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RecipeRefusal {
    PackagedByAuthor,
    ScriptByAuthor,
}

/// Whether a file is the crate's own, taken from its folder and nowhere else.
fn own(n: &Name) -> bool {
    matches!(n, Name::Readme | Name::Script | Name::Source(_))
}

/// The files of terms that a can has, whoever packages it: those of the crate's folder, each of the repository's root whose name the
/// folder lacks, and those that its rack.toml has `named`. They are taken as they are. What they say is the author's to answer for, and refuses no can.
pub fn given(folder: &[Name], top: &[Name], named: &[String]) -> Vec<(Name, Origin)> {
    let of = |names: &[Name], origin, lacks: &dyn Fn(&Name) -> bool| names.iter().filter(|n| matches!(n, Name::Terms(_)) && lacks(n)).map(|n| (n.clone(), origin)).collect::<Vec<_>>();
    [of(folder, Origin::Folder, &|_| true), of(top, Origin::Top, &|n| !folder.contains(n)), named.iter().map(|p| (Name::Named(p.clone()), Origin::Repository)).collect()].concat()
}

/// What a can is made of by a recipe that may have a build `script`. `folder` and `top` are the names that the crate's
/// folder and the root of its repository have, and `named` the files of terms that the recipe names.
pub fn take(script: bool, folder: &[Name], top: &[Name], named: &[String]) -> std::result::Result<Vec<(Name, Origin)>, RecipeRefusal> {
    if folder.contains(&Name::Manifest) {
        return Err(RecipeRefusal::PackagedByAuthor);
    }
    if script && folder.contains(&Name::Script) {
        return Err(RecipeRefusal::ScriptByAuthor);
    }
    let mut files = vec![(Name::Manifest, Origin::Recipe), (Name::Module, Origin::Generated), (Name::Build, Origin::Generated)];
    files.extend(script.then_some((Name::Script, Origin::Recipe)));
    files.extend(given(folder, top, named));
    files.extend(folder.iter().filter(|n| own(n)).map(|n| (n.clone(), Origin::Folder)));
    Ok(files)
}

// --- The author's files -------------------------------------------------------------------

impl Name {
    /// The can's file at a path from the crate's folder or the repository's root, if it is the can's.
    pub(crate) fn of(path: &str, extent: &Extent) -> Option<Name> {
        Some(match path {
            MANIFEST_FILE => Name::Manifest,
            MODULE_FILE => Name::Module,
            BUILD_FILE => Name::Build,
            README_FILE => Name::Readme,
            SCRIPT_FILE => Name::Script,
            _ => match rack_licenses::terms(path) {
                Some(name) => Name::Terms(name.to_ascii_lowercase()),
                None => Name::Source(Some(path).filter(|p| extent.has(p))?.to_string()),
            },
        })
    }
}

fn top_of(path: &str) -> &str {
    path.split('/').next().unwrap_or_default()
}

/// A crate's files at its author's commit with the recipe that packages it: its can, but for the
/// Bazel files, which [`Packaged::tree`] makes for the toolchain that the recipe selects.
#[derive(Debug, Clone)]
pub struct Packaged {
    pub manifest: Manifest,
    files: Tree,
    /// The can's files that are from the root of the repository and not from the crate's folder.
    pub from_root: Vec<String>,
    /// What the crate's folder has that is not in the can, sorted, a folder with a slash at its end.
    pub left_out: Vec<String>,
    /// What the can would have and cannot hold, each with the reason.
    pub not_held: Vec<NotHeld>,
    /// The author's own build file, for whoever packages the crate: the registry has no use for it.
    build: Option<AuthorsBuild>,
}

impl Packaged {
    /// The can's whole tree. `foreign` are the cans below it that call C, which its BUILD.bazel names, and `given` what its crates are given of the
    /// toolchain's library.
    pub fn tree(&self, toolchain: &ToolchainManifest, foreign: &[String], given: &std::collections::BTreeMap<String, rack_project::Given>) -> Result<Tree> {
        let module = rack_project::generate_module(&self.manifest, toolchain)?;
        let build = rack_project::Workspace::build_of_package(&self.manifest, &self.files.held(), given, |linked| {
            for code in [&mut linked.program, &mut linked.tests] {
                code.crates.extend(foreign.iter().cloned());
            }
        })?;
        Ok(self.files.set(MODULE_FILE, &module).set(BUILD_FILE, &build))
    }

    /// What the author's own build file says of the crate that this can does not take over.
    pub fn not_taken(&self) -> Result<Vec<NotTaken>> {
        match &self.build {
            None => Ok(vec![]),
            Some((name, Err(why))) => Ok(vec![rack_project::unreadable(name, why)]),
            Some((name, Ok(data))) => rack_project::not_taken(&self.manifest, &self.files.held(), (name, data), "the recipe"),
        }
    }
}

/// Reads a recipe, which is the rack.toml of a crate. `file` names it in what is wrong with it.
pub fn read_recipe(data: &[u8], file: &str) -> Result<Manifest> {
    Manifest::parse(data).map_err(|e| Error::wrap(Code::Policy, e, format!("the recipe {file} is invalid")).with("rule", RULE_MANIFEST).with("file", file))
}

impl Git {
    /// Puts a can together from the crate in `folder` at `commit` and the recipe `recipe`, whose
    /// file is `file`. It reads git's objects alone, and nothing of the author's that packages the
    /// crate: his Bazel files are left out, and a rack.toml of his refuses the recipe.
    pub(crate) fn package(&self, commit: &str, folder: &str, recipe: &Recipe, file: &str) -> Result<Packaged> {
        let manifest = read_recipe(&recipe.manifest, file)?;
        let prefix = if folder == ROOT_FOLDER { String::new() } else { format!("{folder}/") };
        let beside = self.entries(commit, &prefix, false)?;
        // A source folder in another case would be missed, and with it what it proves.
        for e in &beside {
            if let Some(want) = miscased(&e.path).filter(|want| SOURCE_FOLDERS.contains(want)) {
                return Err(policy_error(RULE_FILES, &e.path, format!("{} differs only in case from {want}, a can's own", e.path)));
            }
        }
        // The recipe's script may read any file of the crate, as its author's own could.
        let a = self.authored(commit, folder, recipe.script.is_some())?;
        let names = |entries: &[crate::tree::Entry]| entries.iter().filter_map(|e| Name::of(&e.path, &a.extent)).collect::<Vec<_>>();
        let named: Vec<String> = manifest.license_files.iter().cloned().collect();
        let taken = take(recipe.script.is_some(), &names(&a.here), &names(&a.top), &named).map_err(|why| {
            let (its, why) = match why {
                RecipeRefusal::PackagedByAuthor => (MANIFEST_FILE, ": its author packages it, and its version is listed without a recipe".to_string()),
                RecipeRefusal::ScriptByAuthor => (SCRIPT_FILE, format!(", and the recipe {file} brings another: take the recipe's away, and the author's is used")),
            };
            policy_error(RULE_RECIPE, its, format!("the crate's folder {folder} has a {its} at commit {commit}{why}"))
        })?;
        let from = |origin: Origin, entries: Vec<crate::tree::Entry>| -> Vec<_> { entries.into_iter().filter(|e| Name::of(&e.path, &a.extent).is_some_and(|n| taken.contains(&(n, origin)))).collect() };
        let (here, top) = (from(Origin::Folder, a.here), from(Origin::Top, a.top));
        if !here.iter().any(|e| e.path.contains('/') && rack_licenses::terms(&e.path).is_none()) {
            return Err(policy_error(RULE_SOURCE, "", format!("commit {commit} has no crate in the folder {folder}")));
        }
        let named = self.named(commit, taken.iter().filter_map(|(n, _)| if let Name::Named(path) = n { Some(path.as_str()) } else { None }), here.iter().chain(&top))?;
        let from_root = top.iter().map(|e| e.path.clone()).collect();
        let left_out = beside
            .iter()
            .filter(|b| !here.iter().any(|e| top_of(&e.path) == b.path))
            .map(|b| if b.kind == "blob" { b.path.clone() } else { format!("{}/", b.path) })
            .collect();
        let mut files = self.read_files(here, "")?;
        files.extend(self.read_files(top, " at the repository's root")?);
        files.extend(self.read_files(named, "")?);
        files.push(File { path: MANIFEST_FILE.into(), data: recipe.manifest.clone() });
        files.extend(recipe.script.as_ref().map(|script| File { path: SCRIPT_FILE.into(), data: script.clone() }));
        Ok(Packaged { manifest, files: Tree::new(files), from_root, left_out, not_held: a.not_held, build: None })
    }
}

/// A crate packaged by the recipe `recipe`, whose file is `file`, from what HEAD has of the folder
/// `dir` in a clone of its author's repository; HEAD; and where that is for the index, when the
/// repository is on GitHub.
pub fn package_head(dir: &Path, recipe: &Recipe, file: &str) -> Result<(Packaged, String, Option<Source>)> {
    let git = Git::new(dir);
    let Some(commit) = git.head()? else {
        return Err(Error::new(Code::InvalidArgument, format!("{} is in no git repository with a commit: a recipe is for a crate in a clone of its author's repository", dir.display())));
    };
    let folder = git.folder()?;
    let mut packaged = git.package(&commit, &folder, recipe, file)?;
    let prefix = if folder == ROOT_FOLDER { String::new() } else { format!("{folder}/") };
    packaged.build = git.authors_build(&git.entries(&commit, &prefix, false)?);
    let source = match git.origin() {
        None => None,
        Some(repository) => {
            let pushed = git.is_on(&commit, &["refs/remotes/origin", "refs/tags"])?;
            Some(Source { repository, folder, commit: commit.clone(), pushed, recipe: Some(recipe.digest()), foreign: vec![], libraries: Default::default() })
        }
    };
    Ok((packaged, commit, source))
}
