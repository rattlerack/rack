//! Cans that the registry packages by a recipe (specification section 8.4): a rack.toml kept
//! beside the index's entries, for a library whose author's repository has none. [`take`] follows
//! formal/RackFormal/Recipe.lean, definition by definition; a defect is fixed there first.

use rack_failure::{Code, Error, Result};
use rack_project::{BUILD_FILE, MANIFEST_FILE, MODULE_FILE, SOURCE_FOLDERS};
use rack_schema::{Manifest, ROOT_FOLDER, ToolchainManifest};

use crate::policy::{LICENSE_FILE, NOTICE_FILE, README_FILE, RULE_FILES, RULE_MANIFEST, RULE_RECIPE, RULE_SOURCE, miscased, policy_error};
use crate::prepare::Source;
use crate::tree::{File, Git, Tree};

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
    /// A file under src/, specs/, proofs/ or lemmas/.
    Source(String),
}

/// Where a file of the can is from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Origin {
    Recipe,
    /// Made by rack from the recipe.
    Generated,
    /// The library's folder at the author's commit.
    Folder,
    /// The root of the author's repository at that commit.
    Top,
}

/// Why a recipe is refused.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RecipeRefusal {
    PackagedByAuthor,
    NoLicense,
}

/// Whether a file is the library's own, taken from its folder and nowhere else.
fn own(n: &Name) -> bool {
    matches!(n, Name::Readme | Name::Source(_))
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

/// What a can is made of by a recipe, from the names that the library's folder and the root of its
/// repository have.
pub fn take(folder: &[Name], top: &[Name]) -> std::result::Result<Vec<(Name, Origin)>, RecipeRefusal> {
    if folder.contains(&Name::Manifest) {
        return Err(RecipeRefusal::PackagedByAuthor);
    }
    let license = pick(folder, top, &Name::License).ok_or(RecipeRefusal::NoLicense)?;
    let mut files = vec![(Name::Manifest, Origin::Recipe), (Name::Module, Origin::Generated), (Name::Build, Origin::Generated), (Name::License, license)];
    files.extend(pick(folder, top, &Name::Notice).map(|o| (Name::Notice, o)));
    files.extend(folder.iter().filter(|n| own(n)).map(|n| (n.clone(), Origin::Folder)));
    Ok(files)
}

// --- The author's files -------------------------------------------------------------------

impl Name {
    /// The can's file at a path from the library's folder, if a can may have one there.
    fn of(path: &str) -> Option<Name> {
        Some(match path {
            MANIFEST_FILE => Name::Manifest,
            MODULE_FILE => Name::Module,
            BUILD_FILE => Name::Build,
            LICENSE_FILE => Name::License,
            NOTICE_FILE => Name::Notice,
            README_FILE => Name::Readme,
            _ if SOURCE_FOLDERS.contains(&top_of(path)) => Name::Source(path.to_string()),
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

/// A library's files at its author's commit with the recipe that packages it: its can, but for the
/// Bazel files, which [`Packaged::tree`] makes for the toolchain that the recipe selects.
#[derive(Debug, Clone)]
pub struct Packaged {
    pub manifest: Manifest,
    files: Tree,
    /// The can's files that are from the root of the repository and not from the library's folder.
    pub from_root: Vec<String>,
    /// What the library's folder has that is not in the can, sorted, a folder with a slash at its end.
    pub left_out: Vec<String>,
}

impl Packaged {
    /// The can's whole tree.
    pub fn tree(&self, toolchain: &ToolchainManifest) -> Result<Tree> {
        let module = rack_project::generate_module(&self.manifest, toolchain)?;
        let build = rack_project::generate_build(&self.manifest, self.files.shows_tests())?;
        Ok(self.files.set(MODULE_FILE, &module).set(BUILD_FILE, &build))
    }
}

/// Reads a recipe, which is the rack.toml of a library. `file` names it in what is wrong with it.
pub fn read_recipe(data: &[u8], file: &str) -> Result<Manifest> {
    let m = Manifest::parse(data).map_err(|e| Error::wrap(Code::Policy, e, format!("the recipe {file} is invalid")).with("rule", RULE_MANIFEST).with("file", file))?;
    if m.kind != "lib" {
        return Err(policy_error(RULE_MANIFEST, file, format!("the recipe {file} is of a program: only a library crate is published")));
    }
    Ok(m)
}

impl Git {
    /// Puts a can together from the library in `folder` at `commit` and the recipe `recipe`, whose
    /// file is `file`. It reads git's objects alone, and nothing of the author's that packages the
    /// library: his Bazel files are left out, and a rack.toml of his refuses the recipe.
    pub(crate) fn package(&self, commit: &str, folder: &str, recipe: &[u8], file: &str) -> Result<Packaged> {
        let manifest = read_recipe(recipe, file)?;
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
        let names = |entries: &[crate::tree::Entry]| entries.iter().filter_map(|e| Name::of(&e.path)).collect::<Vec<_>>();
        // The root is listed without what its folders hold: a folder there is no file of the can.
        let top: Vec<_> = root.iter().filter(|e| e.kind != "tree").filter_map(|e| Name::of(&e.path)).collect();
        let taken = take(&names(&here), &top).map_err(|r| match r {
            RecipeRefusal::PackagedByAuthor => policy_error(
                RULE_RECIPE,
                MANIFEST_FILE,
                format!("the library's folder {folder} has a {MANIFEST_FILE} at commit {commit}: its author packages it, and its version is listed without a recipe"),
            ),
            RecipeRefusal::NoLicense => {
                let like = |entries: &[crate::tree::Entry]| entries.iter().map(|e| e.path.clone()).filter(|n| like_a_license(n)).collect::<Vec<_>>().join(", ");
                let (in_folder, in_root) = (like(&beside), like(&root));
                let mut why = if folder == ROOT_FOLDER {
                    format!("the repository's root has no {LICENSE_FILE}")
                } else {
                    format!("the library's folder and the root of its repository have no {LICENSE_FILE}")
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
        let from = |origin: Origin| move |path: &str| Name::of(path).is_some_and(|n| taken.contains(&(n, origin)));
        let (of_folder, of_top) = (from.clone()(Origin::Folder), from(Origin::Top));
        let here: Vec<_> = here.into_iter().filter(|e| of_folder(&e.path)).collect();
        if !here.iter().any(|e| e.path.contains('/')) {
            return Err(policy_error(RULE_SOURCE, "", format!("commit {commit} has no library in the folder {folder}")));
        }
        let root: Vec<_> = root.into_iter().filter(|e| of_top(&e.path)).collect();
        let from_root: Vec<String> = root.iter().map(|e| e.path.clone()).collect();
        let left_out = beside
            .iter()
            .filter(|b| !here.iter().any(|e| top_of(&e.path) == b.path))
            .map(|b| if b.kind == "blob" { b.path.clone() } else { format!("{}/", b.path) })
            .collect();
        let mut files = self.read_files(here, "")?;
        files.extend(self.read_files(root, " at the repository's root")?);
        files.push(File { path: MANIFEST_FILE.into(), data: recipe.to_vec() });
        Ok(Packaged { manifest, files: Tree::new(files), from_root, left_out })
    }
}

/// A library packaged by the recipe `recipe`, whose file is `file`, from what HEAD has of the folder
/// `dir` in a clone of its author's repository; HEAD; and where that is for the index, when the
/// repository is on GitHub.
pub fn package_head(dir: &std::path::Path, recipe: &[u8], file: &str) -> Result<(Packaged, String, Option<Source>)> {
    let git = Git::new(dir);
    let Some(commit) = git.head()? else {
        return Err(Error::new(Code::InvalidArgument, format!("{} is in no git repository with a commit: a recipe is for a library in a clone of its author's repository", dir.display())));
    };
    let folder = git.folder()?;
    let packaged = git.package(&commit, &folder, recipe, file)?;
    let source = match git.origin() {
        None => None,
        Some(repository) => {
            let pushed = git.is_on(&commit, &["refs/remotes/origin", "refs/tags"])?;
            Some(Source { repository, folder, commit: commit.clone(), pushed, recipe: Some(rack_project::sha256(recipe)) })
        }
    };
    Ok((packaged, commit, source))
}
