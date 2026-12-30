//! Cans that the registry packages by a recipe (specification section 8.4): a rack.toml kept
//! beside the index's entries, and a build script where one is needed, for a crate whose author's repository has none. [`take`] follows
//! formal/RackFormal/Recipe.lean, definition by definition; a defect is fixed there first.

use std::path::{Path, PathBuf};

use rack_failure::{Code, Error, Result};
use rack_project::{BUILD_FILE, MANIFEST_FILE, MODULE_FILE, SCRIPT_FILE, SOURCE_FOLDERS, sha256};
use rack_schema::{MAX_ENTRY_BYTES, MAX_MANIFEST_BYTES, Manifest, ROOT_FOLDER, ToolchainManifest};

use crate::policy::{LICENSE_FILE, NOTICE_FILE, README_FILE, RULE_FILES, RULE_MANIFEST, RULE_RECIPE, RULE_SOURCE, Extent, miscased, policy_error};
use crate::prepare::Source;
use crate::tree::{File, Git, Tree};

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
    License,
    Notice,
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
}

/// Why a recipe is refused.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RecipeRefusal {
    PackagedByAuthor,
    ScriptByAuthor,
    NoLicense,
}

/// Whether a file is the crate's own, taken from its folder and nowhere else.
fn own(n: &Name) -> bool {
    matches!(n, Name::Readme | Name::Script | Name::Source(_))
}

/// Where a file that covers the whole repository is taken from.
fn pick(folder: &[Name], top: &[Name], n: &Name) -> Option<Origin> {
    if folder.contains(n) {
        Some(Origin::Folder)
    } else if top.contains(n) {
        Some(Origin::Top)
    } else {
        None
    }
}

/// What a can is made of by a recipe, which may have a build script, from the names that the crate's folder and the root of its
/// repository have.
pub fn take(script: bool, folder: &[Name], top: &[Name]) -> std::result::Result<Vec<(Name, Origin)>, RecipeRefusal> {
    if folder.contains(&Name::Manifest) {
        return Err(RecipeRefusal::PackagedByAuthor);
    }
    if script && folder.contains(&Name::Script) {
        return Err(RecipeRefusal::ScriptByAuthor);
    }
    let license = pick(folder, top, &Name::License).ok_or(RecipeRefusal::NoLicense)?;
    let mut files = vec![(Name::Manifest, Origin::Recipe), (Name::Module, Origin::Generated), (Name::Build, Origin::Generated), (Name::License, license)];
    files.extend(script.then_some((Name::Script, Origin::Recipe)));
    files.extend(pick(folder, top, &Name::Notice).map(|o| (Name::Notice, o)));
    files.extend(folder.iter().filter(|n| own(n)).map(|n| (n.clone(), Origin::Folder)));
    Ok(files)
}

// --- The author's files -------------------------------------------------------------------

impl Name {
    /// The can's file at a path from the crate's folder, if it is the can's.
    fn of(path: &str, extent: &Extent) -> Option<Name> {
        Some(match path {
            MANIFEST_FILE => Name::Manifest,
            MODULE_FILE => Name::Module,
            BUILD_FILE => Name::Build,
            LICENSE_FILE => Name::License,
            NOTICE_FILE => Name::Notice,
            README_FILE => Name::Readme,
            SCRIPT_FILE => Name::Script,
            _ if SOURCE_FOLDERS.contains(&top_of(path)) || extent.has(path) => Name::Source(path.to_string()),
            _ => return None,
        })
    }
}

fn top_of(path: &str) -> &str {
    path.split('/').next().unwrap_or_default()
}

/// Whether a file's name says that it is a licence, though it is not the one a can has.
fn like_a_license(name: &str) -> bool {
    let name = name.to_ascii_uppercase();
    ["LICENSE", "LICENCE", "COPYING", "UNLICENSE"].iter().any(|l| name.starts_with(l))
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
}

impl Packaged {
    /// The can's whole tree. `foreign` are the cans below it that call C, which its BUILD.bazel names.
    pub fn tree(&self, toolchain: &ToolchainManifest, foreign: &[String]) -> Result<Tree> {
        let module = rack_project::generate_module(&self.manifest, toolchain)?;
        let mut linked = rack_project::Linked::alone(&self.manifest.name, self.files.shows());
        for code in [&mut linked.program, &mut linked.tests] {
            code.crates.extend(foreign.iter().cloned());
        }
        let build = rack_project::generate_build_over(&self.manifest, self.files.shows(), &linked)?;
        Ok(self.files.set(MODULE_FILE, &module).set(BUILD_FILE, &build))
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
        let here = self.entries(commit, &prefix, true)?;
        let beside = self.entries(commit, &prefix, false)?;
        let root = self.entries(commit, "", false)?;
        // A source folder in another case would be missed, and with it what it proves.
        for e in &beside {
            if let Some(want) = miscased(&e.path).filter(|want| SOURCE_FOLDERS.contains(want)) {
                return Err(policy_error(RULE_FILES, &e.path, format!("{} differs only in case from {want}, a can's own", e.path)));
            }
        }
        // The recipe's script may read any file of the crate, as its author's own could.
        let extent = Extent::of(here.iter().map(|e| e.path.as_str()).chain(recipe.script.as_ref().map(|_| SCRIPT_FILE)));
        let names = |entries: &[crate::tree::Entry]| entries.iter().filter_map(|e| Name::of(&e.path, &extent)).collect::<Vec<_>>();
        // The root is listed without what its folders hold: a folder there is no file of the can.
        let top: Vec<_> = root.iter().filter(|e| e.kind != "tree").filter_map(|e| Name::of(&e.path, &Extent::default())).collect();
        let taken = take(recipe.script.is_some(), &names(&here), &top).map_err(|r| match r {
            RecipeRefusal::PackagedByAuthor => policy_error(
                RULE_RECIPE,
                MANIFEST_FILE,
                format!("the crate's folder {folder} has a {MANIFEST_FILE} at commit {commit}: its author packages it, and its version is listed without a recipe"),
            ),
            RecipeRefusal::ScriptByAuthor => policy_error(
                RULE_RECIPE,
                SCRIPT_FILE,
                format!("the crate's folder {folder} has a {SCRIPT_FILE} at commit {commit}, and the recipe {file} brings another: take the recipe's away, and the author's is used"),
            ),
            RecipeRefusal::NoLicense => {
                let like = |entries: &[crate::tree::Entry]| entries.iter().map(|e| e.path.clone()).filter(|n| like_a_license(n)).collect::<Vec<_>>().join(", ");
                let (in_folder, in_root) = (like(&beside), like(&root));
                let mut why = if folder == ROOT_FOLDER {
                    format!("the repository's root has no {LICENSE_FILE}")
                } else {
                    format!("the crate's folder and the root of its repository have no {LICENSE_FILE}")
                };
                if folder != ROOT_FOLDER && !in_folder.is_empty() {
                    why.push_str(&format!("; the folder has {in_folder}"));
                }
                if !in_root.is_empty() {
                    why.push_str(&format!("; the root has {in_root}"));
                }
                policy_error(RULE_FILES, LICENSE_FILE, why)
            }
        })?;
        let from = |origin: Origin| move |path: &str, extent: &Extent| Name::of(path, extent).is_some_and(|n| taken.contains(&(n, origin)));
        let (of_folder, of_top) = (from.clone()(Origin::Folder), from(Origin::Top));
        let here: Vec<_> = here.into_iter().filter(|e| of_folder(&e.path, &extent)).collect();
        if !here.iter().any(|e| e.path.contains('/')) {
            return Err(policy_error(RULE_SOURCE, "", format!("commit {commit} has no crate in the folder {folder}")));
        }
        let root: Vec<_> = root.into_iter().filter(|e| of_top(&e.path, &Extent::default())).collect();
        let from_root: Vec<String> = root.iter().map(|e| e.path.clone()).collect();
        let left_out = beside
            .iter()
            .filter(|b| !here.iter().any(|e| top_of(&e.path) == b.path))
            .map(|b| if b.kind == "blob" { b.path.clone() } else { format!("{}/", b.path) })
            .collect();
        let mut files = self.read_files(here, "")?;
        files.extend(self.read_files(root, " at the repository's root")?);
        files.push(File { path: MANIFEST_FILE.into(), data: recipe.manifest.clone() });
        files.extend(recipe.script.as_ref().map(|script| File { path: SCRIPT_FILE.into(), data: script.clone() }));
        Ok(Packaged { manifest, files: Tree::new(files), from_root, left_out })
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
    let packaged = git.package(&commit, &folder, recipe, file)?;
    let source = match git.origin() {
        None => None,
        Some(repository) => {
            let pushed = git.is_on(&commit, &["refs/remotes/origin", "refs/tags"])?;
            Some(Source { repository, folder, commit: commit.clone(), pushed, recipe: Some(recipe.digest()), foreign: vec![] })
        }
    };
    Ok((packaged, commit, source))
}
