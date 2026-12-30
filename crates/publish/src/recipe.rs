//! Cans that the registry packages by a recipe (specification section 8.4): a rack.toml kept
//! beside the index's entries, and a build script where one is needed, for a crate whose author's repository has none; and which licence
//! files any can has. [`take`] and [`packed`] follow formal/RackFormal/Recipe.lean, definition by definition; a defect is fixed there first.

use std::path::{Path, PathBuf};

use rack_failure::{Code, Error, Result};
use rack_licenses::{File as Licence, Table, fits, is_licence_file, lacking, table};
use rack_project::{BUILD_FILE, MANIFEST_FILE, MODULE_FILE, NotTaken, SCRIPT_FILE, SOURCE_FOLDERS, sha256};
use rack_schema::{Expr, MAX_ENTRY_BYTES, MAX_MANIFEST_BYTES, Manifest, ROOT_FOLDER, ToolchainManifest};

use crate::policy::{
    Extent, LICENSE_FILE, NOTICE_FILE, README_FILE, RULE_FILES, RULE_LICENSE, RULE_MANIFEST, RULE_RECIPE, RULE_SOURCE, lacking_text, licence_of, miscased, policy_error, terms_of,
};
use crate::prepare::Source;
use crate::tree::{AuthorsBuild, File, Git, LicenceFile, Tree};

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

/// A file of a can that is no licence's, by what it is.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Name {
    Manifest,
    Module,
    Build,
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

/// Why a recipe, or the licence files of an author's own can, are refused.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RecipeRefusal {
    PackagedByAuthor,
    ScriptByAuthor,
    NoLicense,
    /// This file is not made of known licence texts alone, and is not named as left out.
    UnknownTerms(Origin, String),
    /// This file is named as left out, and there is none of that name that is not known.
    NothingToLeave(Origin, String),
    /// No file there that is made of the declared licences' texts alone has these.
    Lacking(Vec<String>),
}

/// A licence file of the can: its name there, and the author's file that it is.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Terms {
    pub name: String,
    pub file: Licence,
    pub origin: Origin,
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

/// The licence files that there are: the folder's, and each of the root's whose name the folder lacks.
fn found(folder: &[Licence], top: &[Licence]) -> Vec<Terms> {
    let of = |f: &Licence, origin| Terms { name: f.name.clone(), file: f.clone(), origin };
    let beside = top.iter().filter(|f| !folder.iter().any(|g| g.name == f.name));
    folder.iter().map(|f| of(f, Origin::Folder)).chain(beside.map(|f| of(f, Origin::Top))).collect()
}

/// Those that the can takes: each that is made of texts that it needs and of nothing else. A can under one of the first
/// licences by itself has the one file LICENSE, so it takes one, that of this name first, and gives it this name.
fn terms(alone: bool, needed: &[String], there: Vec<Terms>) -> Vec<Terms> {
    let fit: Vec<Terms> = there.into_iter().filter(|x| fits(needed, &x.file)).collect();
    if !alone {
        return fit;
    }
    let one = fit.iter().find(|x| x.name == LICENSE_FILE).or(fit.first()).cloned();
    one.into_iter().map(|x| Terms { name: LICENSE_FILE.into(), ..x }).collect()
}

/// What is wrong with what is left out, if anything is: an unknown file that is not named, or a name that no such file has.
fn unsaid(leave: &[(Origin, String)], folder: &[Licence], top: &[Licence]) -> Option<RecipeRefusal> {
    let of = |files: &[Licence], origin| files.iter().filter(|f| f.holds.is_empty()).map(|f| (origin, f.name.clone())).collect::<Vec<_>>();
    let unknown = [of(folder, Origin::Folder), of(top, Origin::Top)].concat();
    if let Some((origin, name)) = unknown.iter().find(|f| !leave.contains(f)) {
        return Some(RecipeRefusal::UnknownTerms(*origin, name.clone()));
    }
    leave.iter().find(|l| !unknown.contains(l)).map(|(origin, name)| RecipeRefusal::NothingToLeave(*origin, name.clone()))
}

/// What a can is made of: its files that are no licence's, each with where it is from, and its licence files.
pub type Taken = (Vec<(Name, Origin)>, Vec<Terms>);

/// What a can is made of by a recipe that declares the licence `e` and may have a build `script`. `folder` and `top` are the names that the crate's
/// folder and the root of its repository have, `folder_terms` and `top_terms` their licence files, and `leave` those
/// that the version's entry names as left out.
#[allow(clippy::too_many_arguments)]
pub fn take(script: bool, t: &Table, e: &Expr, leave: &[(Origin, String)], folder: &[Name], top: &[Name], folder_terms: &[Licence], top_terms: &[Licence]) -> std::result::Result<Taken, RecipeRefusal> {
    if folder.contains(&Name::Manifest) {
        return Err(RecipeRefusal::PackagedByAuthor);
    }
    if script && folder.contains(&Name::Script) {
        return Err(RecipeRefusal::ScriptByAuthor);
    }
    let there = found(folder_terms, top_terms);
    if there.is_empty() {
        return Err(RecipeRefusal::NoLicense);
    }
    if let Some(why) = unsaid(leave, folder_terms, top_terms) {
        return Err(why);
    }
    let needed = t.texts(e);
    let taken = terms(e.is_first(), &needed, there);
    let missing = lacking(&needed, &taken.iter().map(|x| x.file.clone()).collect::<Vec<_>>());
    if !missing.is_empty() {
        return Err(RecipeRefusal::Lacking(missing));
    }
    let mut files = vec![(Name::Manifest, Origin::Recipe), (Name::Module, Origin::Generated), (Name::Build, Origin::Generated)];
    files.extend(script.then_some((Name::Script, Origin::Recipe)));
    files.extend(pick(folder, top, &Name::Notice).map(|o| (Name::Notice, o)));
    files.extend(folder.iter().filter(|n| own(n)).map(|n| (n.clone(), Origin::Folder)));
    Ok((files, taken))
}

/// The licence files of a can that its author packages, from those beside rack.toml. They keep their names, so one of the
/// first licences by itself has to stand in LICENSE already.
pub fn packed(t: &Table, e: &Expr, leave: &[(Origin, String)], there: &[Licence]) -> std::result::Result<Vec<Licence>, RecipeRefusal> {
    if there.is_empty() {
        return Err(RecipeRefusal::NoLicense);
    }
    if let Some(why) = unsaid(leave, there, &[]) {
        return Err(why);
    }
    let needed = t.texts(e);
    let files: Vec<Licence> = there.iter().filter(|f| fits(&needed, f) && (!e.is_first() || f.name == LICENSE_FILE)).cloned().collect();
    let missing = lacking(&needed, &files);
    if missing.is_empty() { Ok(files) } else { Err(RecipeRefusal::Lacking(missing)) }
}

// --- The author's files -------------------------------------------------------------------

impl Name {
    /// The can's file at a path from the crate's folder, if it is the can's and no licence's: [`take`] tells of those by what they hold.
    fn of(path: &str, extent: &Extent) -> Option<Name> {
        Some(match path {
            MANIFEST_FILE => Name::Manifest,
            MODULE_FILE => Name::Module,
            BUILD_FILE => Name::Build,
            NOTICE_FILE => Name::Notice,
            README_FILE => Name::Readme,
            SCRIPT_FILE => Name::Script,
            _ if is_licence_file(path) => return None,
            _ if SOURCE_FOLDERS.contains(&top_of(path)) || extent.has(path) => Name::Source(path.to_string()),
            _ => return None,
        })
    }
}

fn top_of(path: &str) -> &str {
    path.split('/').next().unwrap_or_default()
}

/// Which of its licence files a crate that `folder` holds leaves out, by the paths from the repository's root that the
/// version's entry gives.
fn leaving(folder: &str, left_out: &[String]) -> Result<Vec<(Origin, String)>> {
    let prefix = if folder == ROOT_FOLDER { String::new() } else { format!("{folder}/") };
    left_out
        .iter()
        .map(|path| match (path.strip_prefix(&prefix), path.contains('/')) {
            (Some(name), _) if !name.contains('/') => Ok((Origin::Folder, name.to_string())),
            (_, false) => Ok((Origin::Top, path.clone())),
            _ => Err(policy_error(RULE_LICENSE, path, format!("{path} is named as left out, and is neither in the crate's folder nor at the root of its repository"))),
        })
        .collect()
}

/// A licence file of the author's: where it is, the known texts that it is made of, and its bytes, or what it is instead of a file.
type ReadTerms = (Origin, Licence, std::result::Result<Vec<u8>, String>);

/// The refusal of a crate's licence files. `there` are all of them, with what is a file, and `folder` is the crate's.
fn refuse_terms(why: &RecipeRefusal, e: &Expr, folder: &str, there: &[ReadTerms]) -> Error {
    let path = |origin: Origin, name: &str| if origin == Origin::Folder && folder != ROOT_FOLDER { format!("{folder}/{name}") } else { name.to_string() };
    match why {
        RecipeRefusal::UnknownTerms(origin, name) => {
            let whence = if *origin == Origin::Top { " at the repository's root" } else { "" };
            let path = path(*origin, name);
            let (_, _, data) = there.iter().find(|(o, f, _)| o == origin && f.name == *name).expect("a refused file is one of those read");
            let data = match data {
                Ok(data) => data,
                Err(what) => return policy_error(RULE_FILES, &path, format!("{path}{whence} {what}")),
            };
            let line = table().made_of(&table().texts(e), data).err().unwrap_or(1);
            let said: String = String::from_utf8_lossy(data).lines().skip(line - 1).map(str::trim).find(|l| !l.is_empty()).unwrap_or_default().chars().take(MAX_QUOTED).collect();
            let what = format!("is no licence's text that rack knows from line {line} on: {said:?}");
            policy_error(
                RULE_LICENSE,
                &path,
                format!("{path} {what}. It may hold a condition that the can would not show. If it holds none, and the can is right without it, leave it out by name: `--leave-out {path}`"),
            )
        }
        RecipeRefusal::NothingToLeave(origin, name) => {
            let path = path(*origin, name);
            policy_error(RULE_LICENSE, &path, format!("{path} is named as left out, and there is no such licence file, or its text is known: do not name it"))
        }
        RecipeRefusal::Lacking(texts) => {
            let has: Vec<String> = there.iter().flat_map(|(_, f, _)| f.holds.clone()).collect();
            policy_error(RULE_LICENSE, LICENSE_FILE, lacking_text(e, texts, &has)).with("license", e.to_string())
        }
        RecipeRefusal::NoLicense => policy_error(RULE_FILES, LICENSE_FILE, if folder == ROOT_FOLDER { format!("the repository's root has no {LICENSE_FILE}") } else { format!("the crate's folder and the root of its repository have no {LICENSE_FILE}") }),
        RecipeRefusal::PackagedByAuthor | RecipeRefusal::ScriptByAuthor => unreachable!("a crate that its author packages, or has a build script for, is refused by that file"),
    }
}

/// The most characters that a refusal gives of an unknown text.
const MAX_QUOTED: usize = 120;

/// The licence files that the can of a crate has which its author packages, of the files beside its rack.toml: `files` are
/// those with a licence's name, each with its bytes, or what it is instead of a file. `folder` is the crate's from the
/// repository's root. A rack.toml that declares no licence, or none that a can may be under, is refused by the policy; until
/// then the can has its LICENSE.
pub(crate) fn author_terms(manifest: Option<&[u8]>, folder: &str, left_out: &[String], files: &[LicenceFile]) -> Result<Vec<String>> {
    let declared = manifest.and_then(|m| Manifest::parse(m).ok()).and_then(|m| m.license).and_then(|l| licence_of(&l).ok());
    let Some(e) = declared else {
        return Ok(files.iter().map(|(name, _)| name.clone()).filter(|name| name == LICENSE_FILE).collect());
    };
    let needed = table().texts(&e);
    let there: Vec<_> = files.iter().map(|(name, data)| (Origin::Folder, terms_of(&needed, name, data.as_deref().ok()), data.clone())).collect();
    let read: Vec<Licence> = there.iter().map(|(_, f, _)| f.clone()).collect();
    let leave = leaving(folder, left_out)?;
    match packed(table(), &e, &leave, &read) {
        Ok(files) => Ok(files.into_iter().map(|f| f.name).collect()),
        // Which file a can lacks is the policy's to say, in the author's words of its files.
        Err(RecipeRefusal::NoLicense) => Ok(vec![]),
        Err(why) => Err(refuse_terms(&why, &e, folder, &there)),
    }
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
    /// The author's licence files that are not in the can, in the crate's folder and at the root, by their paths from the
    /// repository's root: known texts of licences that the recipe does not declare, and those named as left out.
    pub licences_left_out: Vec<String>,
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
    /// `left_out` are the licence files that the version's entry names.
    pub(crate) fn package(&self, commit: &str, folder: &str, recipe: &Recipe, file: &str, left_out: &[String]) -> Result<Packaged> {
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
        if names(&here).contains(&Name::Manifest) {
            return Err(policy_error(
                RULE_RECIPE,
                MANIFEST_FILE,
                format!("the crate's folder {folder} has a {MANIFEST_FILE} at commit {commit}: its author packages it, and its version is listed without a recipe"),
            ));
        }
        if recipe.script.is_some() && names(&here).contains(&Name::Script) {
            return Err(policy_error(
                RULE_RECIPE,
                SCRIPT_FILE,
                format!("the crate's folder {folder} has a {SCRIPT_FILE} at commit {commit}, and the recipe {file} brings another: take the recipe's away, and the author's is used"),
            ));
        }
        // The root is listed without what its folders hold: a folder there is no file of the can.
        let top: Vec<_> = root.iter().filter(|e| e.kind != "tree").filter_map(|e| Name::of(&e.path, &Extent::default())).collect();
        let declared = manifest.license.as_deref().ok_or_else(|| policy_error(RULE_MANIFEST, file, format!("the recipe {file} has no license")))?;
        let e = licence_of(declared)?;
        let needed = table().texts(&e);
        let mut there = Vec::new();
        // A crate at the root has its licence files there and no others.
        for (origin, entries) in [(Origin::Folder, &beside), (Origin::Top, &root)].into_iter().take(if folder == ROOT_FOLDER { 1 } else { 2 }) {
            for (name, data) in self.licence_files(entries)? {
                there.push((origin, terms_of(&needed, &name, data.as_deref().ok()), data));
            }
        }
        let of = |origin| there.iter().filter(|(o, ..)| *o == origin).map(|(_, f, _)| f.clone()).collect::<Vec<_>>();
        let (taken, terms) = take(recipe.script.is_some(), table(), &e, &leaving(folder, left_out)?, &names(&here), &top, &of(Origin::Folder), &of(Origin::Top)).map_err(|why| refuse_terms(&why, &e, folder, &there))?;
        let from = |origin: Origin| move |path: &str, extent: &Extent| Name::of(path, extent).is_some_and(|n| taken.contains(&(n, origin)));
        let (of_folder, of_top) = (from.clone()(Origin::Folder), from(Origin::Top));
        let here: Vec<_> = here.into_iter().filter(|e| of_folder(&e.path, &extent)).collect();
        if !here.iter().any(|e| e.path.contains('/')) {
            return Err(policy_error(RULE_SOURCE, "", format!("commit {commit} has no crate in the folder {folder}")));
        }
        let all_of_root = root.clone();
        let root: Vec<_> = root.into_iter().filter(|e| of_top(&e.path, &Extent::default())).collect();
        let mut from_root: Vec<String> = root.iter().map(|e| e.path.clone()).collect();
        from_root.extend(terms.iter().filter(|x| x.origin == Origin::Top).map(|x| x.file.name.clone()));
        from_root.sort();
        let not_in_can = beside
            .iter()
            .filter(|b| !here.iter().any(|e| top_of(&e.path) == b.path) && !terms.iter().any(|x| x.origin == Origin::Folder && x.file.name == b.path))
            .map(|b| if b.kind == "blob" { b.path.clone() } else { format!("{}/", b.path) })
            .collect();
        let mut files = self.read_files(here, "")?;
        files.extend(self.read_files(root, " at the repository's root")?);
        files.push(File { path: MANIFEST_FILE.into(), data: recipe.manifest.clone() });
        files.extend(recipe.script.as_ref().map(|script| File { path: SCRIPT_FILE.into(), data: script.clone() }));
        let mut licences_left_out = Vec::new();
        for (origin, f, _) in there {
            let Some(x) = terms.iter().find(|x| x.origin == origin && x.file.name == f.name) else {
                licences_left_out.push(if origin == Origin::Folder { format!("{prefix}{}", f.name) } else { f.name });
                continue;
            };
            // Read as every file of a can is: a link or an executable is refused.
            let (entries, whence) = if origin == Origin::Folder { (&beside, "") } else { (&all_of_root, " at the repository's root") };
            let read = self.read_files(entries.iter().filter(|e| e.path == f.name).cloned().collect(), whence)?;
            files.extend(read.into_iter().map(|file| File { path: x.name.clone(), ..file }));
        }
        Ok(Packaged { manifest, files: Tree::new(files), from_root, left_out: not_in_can, licences_left_out, build: None })
    }
}

/// A crate packaged by the recipe `recipe`, whose file is `file`, from what HEAD has of the folder
/// `dir` in a clone of its author's repository; HEAD; and where that is for the index, when the
/// repository is on GitHub.
pub fn package_head(dir: &Path, recipe: &Recipe, file: &str, left_out: &[String]) -> Result<(Packaged, String, Option<Source>)> {
    let git = Git::new(dir);
    let Some(commit) = git.head()? else {
        return Err(Error::new(Code::InvalidArgument, format!("{} is in no git repository with a commit: a recipe is for a crate in a clone of its author's repository", dir.display())));
    };
    let folder = git.folder()?;
    let mut packaged = git.package(&commit, &folder, recipe, file, left_out)?;
    let prefix = if folder == ROOT_FOLDER { String::new() } else { format!("{folder}/") };
    packaged.build = git.authors_build(&git.entries(&commit, &prefix, false)?);
    let source = match git.origin() {
        None => None,
        Some(repository) => {
            let pushed = git.is_on(&commit, &["refs/remotes/origin", "refs/tags"])?;
            Some(Source { repository, folder, commit: commit.clone(), pushed, recipe: Some(recipe.digest()), foreign: vec![], libraries: Default::default(), left_out: left_out.to_vec() })
        }
    };
    Ok((packaged, commit, source))
}
