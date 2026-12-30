//! A can's source tree: read from a folder without following links, or from a commit of the
//! can's own repository with git.

use std::collections::BTreeMap;
use std::ffi::OsString;
use std::fs;
use std::io::Read;
use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::process::Command;

use rack_failure::{Code, Error, Result};
use rack_schema::{EntryVersion, ROOT_FOLDER};

use crate::policy::{MAX_FILE_BYTES, MAX_FILES, MAX_TREE_BYTES, RULE_FILES, RULE_LIMITS, RULE_SOURCE, Extent, in_can, miscased, policy_error};

/// One file of a can's source tree, by its path relative to the can's root.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct File {
    pub path: String,
    pub data: Vec<u8>,
}

/// A can's source tree, sorted by path.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Tree {
    pub files: Vec<File>,
}

impl Tree {
    /// A tree of these files, sorted.
    pub fn new(mut files: Vec<File>) -> Tree {
        files.sort_by(|a, b| a.path.cmp(&b.path));
        Tree { files }
    }

    /// A file's contents, if the tree has it.
    pub fn get(&self, p: &str) -> Option<&[u8]> {
        self.files.binary_search_by(|f| f.path.as_str().cmp(p)).ok().map(|i| self.files[i].data.as_slice())
    }

    /// Its files by their paths, as [`rack_project::Workspace::unrolled`] reads those of a project's folder.
    pub fn held(&self) -> std::collections::BTreeMap<String, &[u8]> {
        self.files.iter().map(|f| (f.path.clone(), f.data.as_slice())).collect()
    }

    /// What the can's files show, as [`rack_project::project_shows`] says of a project's.
    pub fn shows(&self) -> rack_project::Shown {
        rack_project::Shown::of(self.files.iter().map(|f| (f.path.as_str(), f.data.as_slice())))
    }

    /// Whether any of the can's sources shows a test, as [`rack_project::project_shows_tests`] says of a
    /// project's.
    pub fn shows_tests(&self) -> bool {
        self.files.iter().any(|f| f.path.starts_with("src/") && rack_source::shows_tests(&f.data))
    }

    /// A copy of the tree with a file replaced or added.
    pub fn set(&self, p: &str, data: &[u8]) -> Tree {
        let mut files: Vec<File> = self.files.iter().filter(|f| f.path != p).cloned().collect();
        files.push(File { path: p.to_string(), data: data.to_vec() });
        Tree::new(files)
    }

    /// A copy of the tree without a file.
    pub fn without(&self, p: &str) -> Tree {
        Tree { files: self.files.iter().filter(|f| f.path != p).cloned().collect() }
    }
}

/// Reads the can tree under `root`, without following links. `skip` names the paths,
/// relative to root, that are not part of the can at all (a project's lock and local state);
/// everything else must be a regular, non-executable file or a folder, or the tree is refused.
pub fn read_dir(root: &Path, skip: &dyn Fn(&str) -> bool) -> Result<Tree> {
    let mut files = Vec::new();
    let mut total = 0u64;
    walk(root, root, skip, &mut files, &mut total)?;
    Ok(Tree::new(files))
}

fn walk(root: &Path, dir: &Path, skip: &dyn Fn(&str) -> bool, files: &mut Vec<File>, total: &mut u64) -> Result<()> {
    let mut entries: Vec<_> = fs::read_dir(dir)
        .map_err(|e| Error::wrap(Code::Io, e, format!("cannot read {}", dir.display())))?
        .collect::<std::io::Result<Vec<_>>>()
        .map_err(|e| Error::wrap(Code::Io, e, format!("cannot read {}", dir.display())))?;
    // Lexical order, as Go's WalkDir visits.
    entries.sort_by_key(|e| e.file_name());
    for entry in entries {
        let p = entry.path();
        let rel = p.strip_prefix(root).map_err(|_| Error::new(Code::Internal, format!("cannot name {} under {}", p.display(), root.display())))?;
        let rel = rel.to_string_lossy().into_owned();
        if skip(&rel) {
            continue;
        }
        let meta = fs::symlink_metadata(&p).map_err(|e| Error::wrap(Code::Io, e, format!("cannot read {}", p.display())))?;
        let ft = meta.file_type();
        if ft.is_symlink() {
            return Err(policy_error(RULE_FILES, &rel, format!("{rel} is a link: a can holds regular files only")));
        }
        if ft.is_dir() {
            walk(root, &p, skip, files, total)?;
            continue;
        }
        if !ft.is_file() {
            return Err(policy_error(RULE_FILES, &rel, format!("{rel} is not a regular file")));
        }
        // What only a build script reads may be a program of its own, such as a configure. The archive has it as any other file.
        if meta.permissions().mode() & 0o111 != 0 && plain(&rel) {
            return Err(policy_error(RULE_FILES, &rel, format!("{rel} is executable: a can holds no executable file")));
        }
        if meta.len() > MAX_FILE_BYTES as u64 {
            return Err(policy_error(RULE_LIMITS, &rel, format!("{rel} has {} bytes, more than {}", meta.len(), MAX_FILE_BYTES)));
        }
        *total += meta.len();
        if *total > MAX_TREE_BYTES as u64 {
            return Err(policy_error(RULE_LIMITS, "", format!("the can has more than {MAX_TREE_BYTES} bytes")));
        }
        if files.len() >= MAX_FILES {
            return Err(policy_error(RULE_LIMITS, "", format!("the can has more than {MAX_FILES} files")));
        }
        let data = read_regular(&p, meta.len())?;
        files.push(File { path: rel, data });
    }
    Ok(())
}

/// Reads a file that must still be the regular file of the size seen, opened without following a
/// link.
pub fn read_regular(p: &Path, size: u64) -> Result<Vec<u8>> {
    let f = fs::OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW)
        .open(p)
        .map_err(|e| Error::wrap(Code::Io, e, format!("cannot open {}", p.display())))?;
    let mut data = Vec::new();
    f.take(size + 1).read_to_end(&mut data).map_err(|e| Error::wrap(Code::Io, e, format!("cannot read {}", p.display())))?;
    if data.len() as u64 != size {
        return Err(Error::new(Code::Io, format!("{} changed while it was read", p.display())));
    }
    Ok(data)
}

/// How a can file on disk differs from the commit's.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FileState {
    /// The commit has no such file.
    NotCommitted,
    /// The commit's file has other bytes.
    Changed,
    /// The commit has the file as an executable, a link or a submodule.
    Mode,
    /// The commit has the file, and the folder does not.
    Missing,
}

impl FileState {
    /// The state as `rack can list --json` names it.
    pub fn name(self) -> &'static str {
        match self {
            FileState::NotCommitted => "not-committed",
            FileState::Changed => "changed",
            FileState::Mode => "mode",
            FileState::Missing => "missing",
        }
    }

    /// The state in words that follow the file's path.
    pub fn text(self) -> &'static str {
        match self {
            FileState::NotCommitted => "is not committed",
            FileState::Changed => "is not what the commit has",
            FileState::Mode => "is committed as an executable, a link or a submodule",
            FileState::Missing => "is committed, but is missing here",
        }
    }
}

/// A can file that is not what the commit has.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Difference {
    pub path: String,
    pub state: FileState,
}

/// A project's can files against its repository's HEAD.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Compared {
    /// The project is in no repository.
    NoRepository,
    /// The repository has no commit yet.
    NoCommit,
    /// The files that are not the commit's, sorted by path.
    Commit { commit: String, differences: Vec<Difference> },
}

/// Reads a repository with the git command, with no user or system configuration and nothing of
/// the caller's environment but PATH.
#[derive(Debug, Clone)]
pub struct Git {
    pub dir: PathBuf,
    /// The git command: "git", which PATH finds.
    program: OsString,
}

/// A file with a licence's name: its bytes, or what it is instead of a file.
pub(crate) type LicenceFile = (String, std::result::Result<Vec<u8>, String>);

/// The name of an author's build file, with its bytes or why they cannot be read.
pub(crate) type AuthorsBuild = (String, std::result::Result<Vec<u8>, String>);

/// One entry of a commit's tree, by its path under the folder listed.
#[derive(Clone)]
pub(crate) struct Entry {
    pub path: String,
    mode: String,
    pub kind: String,
    object: String,
}

/// Whether a file is one that no can has executable: only what a build script reads may be.
fn plain(p: &str) -> bool {
    in_can(p) || rack_licenses::is_licence_file(p)
}

impl Git {
    /// The repository that holds `dir`.
    pub fn new(dir: impl Into<PathBuf>) -> Git {
        Git { dir: dir.into(), program: "git".into() }
    }

    /// The same, read with another git command.
    #[cfg(test)]
    pub(crate) fn with_program(dir: impl Into<PathBuf>, program: impl Into<OsString>) -> Git {
        Git { dir: dir.into(), program: program.into() }
    }

    fn run(&self, args: &[&str]) -> Result<Vec<u8>> {
        let out = Command::new(&self.program)
            .arg("-C")
            .arg(&self.dir)
            .args(args)
            .env_clear()
            .env("PATH", std::env::var_os("PATH").unwrap_or_default())
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .env("GIT_TERMINAL_PROMPT", "0")
            // A replacement is this clone's own: another one reads the commit's true objects.
            .env("GIT_NO_REPLACE_OBJECTS", "1")
            // An object the clone lacks is missing, not fetched.
            .env("GIT_NO_LAZY_FETCH", "1")
            .env("HOME", "/nonexistent")
            .env("LC_ALL", "C")
            .output();
        let out = match out {
            Ok(out) => out,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                return Err(Error::new(Code::UnsupportedHost, format!("git is not installed: rack reads the repository of {} with git", self.dir.display())));
            }
            Err(e) => return Err(Error::wrap(Code::Io, e, format!("cannot run git in {}", self.dir.display()))),
        };
        if !out.status.success() {
            return Err(Error::new(Code::Io, format!("git {} failed in {}: {}", args[0], self.dir.display(), String::from_utf8_lossy(&out.stderr).trim())));
        }
        Ok(out.stdout)
    }

    /// What a commit has below `prefix`, a folder's path from the repository's root with a slash
    /// at its end, or "" for the root itself: every file, or, not `deep`, what is directly there.
    pub(crate) fn entries(&self, commit: &str, prefix: &str, deep: bool) -> Result<Vec<Entry>> {
        let mut args = vec!["ls-tree", "-z", "--full-tree"];
        if deep {
            args.push("-r");
        }
        args.push(commit);
        if !prefix.is_empty() {
            args.extend(["--", prefix]);
        }
        let out = self.run(&args)?;
        let mut entries = Vec::new();
        for entry in out.split(|&b| b == 0) {
            if entry.is_empty() {
                continue;
            }
            let tab = entry.iter().position(|&b| b == b'\t');
            let meta = tab.map(|t| String::from_utf8_lossy(&entry[..t]).into_owned()).unwrap_or_default();
            let fields: Vec<&str> = meta.split_whitespace().collect();
            let Some(t) = tab.filter(|_| fields.len() == 3) else {
                return Err(Error::new(Code::Io, format!("git ls-tree wrote an entry rack cannot read: {:?}", String::from_utf8_lossy(entry))));
            };
            let full = String::from_utf8_lossy(&entry[t + 1..]).into_owned();
            let path = full.strip_prefix(prefix).map(str::to_string).unwrap_or(full);
            entries.push(Entry { path, mode: fields[0].into(), kind: fields[1].into(), object: fields[2].into() });
        }
        Ok(entries)
    }

    /// The files of the folder `self.dir`, by their paths from it, that git has or would add: not those that it is told to ignore.
    pub(crate) fn listed(&self) -> Result<Vec<String>> {
        let out = self.run(&["ls-files", "-z", "--cached", "--others", "--exclude-standard"])?;
        Ok(out.split(|&b| b == 0).filter(|p| !p.is_empty()).map(|p| String::from_utf8_lossy(p).into_owned()).collect())
    }

    /// Whether HEAD names a branch that does not exist yet, as in a new repository.
    fn has_no_commit(&self) -> Result<bool> {
        let Ok(branch) = self.run(&["symbolic-ref", "HEAD"]) else { return Ok(false) };
        let branch = String::from_utf8_lossy(&branch).trim().to_string();
        Ok(self.run(&["for-each-ref", "--format=%(refname)", &branch])?.is_empty())
    }

    /// How the can files `t`, read from this repository's folder `self.dir`, differ from the
    /// ones that HEAD has there: their bytes and modes, whatever git's index, filters and
    /// configuration say of them.
    pub fn compare(&self, t: &Tree, licence: &dyn Fn(&str) -> bool) -> Result<Compared> {
        let prefix = self.run(&["rev-parse", "--show-prefix"])?;
        let prefix = String::from_utf8_lossy(prefix.strip_suffix(b"\n").unwrap_or(&prefix)).into_owned();
        let commit = match self.run(&["rev-parse", "--verify", "HEAD^{commit}"]) {
            Ok(out) => String::from_utf8_lossy(&out).trim().to_string(),
            Err(_) if self.has_no_commit()? => return Ok(Compared::NoCommit),
            Err(e) => return Err(e),
        };
        let entries = self.entries(&commit, &prefix, true)?;
        // The files here say whether there is a build script: where the commit lacks it, that is the difference to tell.
        let extent = Extent::of(entries.iter().map(|e| e.path.as_str()).chain(t.files.iter().map(|f| f.path.as_str())));
        let mut entries: BTreeMap<String, Entry> = entries.into_iter().filter(|e| if rack_licenses::is_licence_file(&e.path) { licence(&e.path) } else { extent.has(&e.path) }).map(|e| (e.path.clone(), e)).collect();
        let mut differences = Vec::new();
        for f in &t.files {
            let state = match entries.remove(&f.path) {
                None => FileState::NotCommitted,
                Some(e) if e.kind != "blob" || !(e.mode == "100644" || (e.mode == "100755" && !plain(&e.path))) => FileState::Mode,
                Some(e) if self.run(&["cat-file", "blob", &e.object])? != f.data => FileState::Changed,
                Some(_) => continue,
            };
            differences.push(Difference { path: f.path.clone(), state });
        }
        differences.extend(entries.into_keys().map(|path| Difference { path, state: FileState::Missing }));
        differences.sort_by(|a, b| a.path.cmp(&b.path));
        Ok(Compared::Commit { commit, differences })
    }

    /// The address of the GitHub repository this one is a clone of, `https://github.com/OWNER/REPO`,
    /// when its remote `origin` is one.
    pub fn origin(&self) -> Option<String> {
        github_repository(String::from_utf8_lossy(&self.run(&["config", "--get", "remote.origin.url"]).ok()?).trim())
    }

    /// Whether a commit is on one of the branches or tags under these prefixes.
    pub(crate) fn is_on(&self, commit: &str, refs: &[&str]) -> Result<bool> {
        let contains = format!("--contains={commit}");
        let mut args = vec!["for-each-ref", "--count=1", "--format=%(refname)", contains.as_str()];
        args.extend(refs);
        Ok(!self.run(&args)?.is_empty())
    }

    /// The folder this one was opened at, from the repository's root: [`ROOT_FOLDER`] for the root.
    pub(crate) fn folder(&self) -> Result<String> {
        let prefix = self.run(&["rev-parse", "--show-prefix"])?;
        let prefix = String::from_utf8_lossy(&prefix).trim_end_matches(['\n', '/']).to_string();
        Ok(if prefix.is_empty() { ROOT_FOLDER.to_string() } else { prefix })
    }

    /// The commit HEAD is at, or none in no repository or one with no commit yet.
    pub(crate) fn head(&self) -> Result<Option<String>> {
        match self.run(&["rev-parse", "--verify", "HEAD^{commit}"]) {
            Ok(out) => Ok(Some(String::from_utf8_lossy(&out).trim().to_string())),
            Err(e) if e.code == Code::UnsupportedHost => Err(e),
            Err(_) => Ok(None),
        }
    }

    /// Reads the can that a version of the index names from this clone of its repository: the files
    /// of a can in its folder at its commit, which must be on a branch or tag. GitHub serves the
    /// commits of a repository's forks, and of pull requests nobody merged, as the repository's own;
    /// only a branch or tag says that its owners took one. What else the folder has is not the can's.
    pub fn read_version(&self, v: &EntryVersion) -> Result<Tree> {
        self.check_source(v)?;
        let prefix = if v.folder == ROOT_FOLDER { String::new() } else { format!("{}/", v.folder) };
        let entries = self.entries(&v.commit, &prefix, true)?;
        for e in &entries {
            let top = e.path.split('/').next().unwrap_or_default();
            if let Some(want) = miscased(top) {
                return Err(policy_error(RULE_FILES, top, format!("{top} differs only in case from {want}, a can's own")));
            }
        }
        let extent = Extent::of(entries.iter().map(|e| e.path.as_str()));
        let manifest = entries.iter().find(|e| e.path == rack_project::MANIFEST_FILE && e.kind == "blob").map(|e| self.run(&["cat-file", "blob", &e.object])).transpose()?;
        let beside = self.entries(&v.commit, &prefix, false)?;
        let terms = crate::recipe::author_terms(manifest.as_deref(), &v.folder, &v.left_out, &self.licence_files(&beside)?)?;
        let ours = |p: &str| if rack_licenses::is_licence_file(p) { terms.iter().any(|t| t == p) } else { extent.has(p) };
        let files = self.read_files(entries.into_iter().filter(|e| ours(&e.path)).collect(), "")?;
        if files.is_empty() {
            return Err(policy_error(RULE_SOURCE, "", format!("commit {} of {} has no can in the folder {}", v.commit, v.repository, v.folder)));
        }
        Ok(Tree::new(files))
    }

    /// Those of a folder's entries that have a licence's name, each with its bytes, or what it is instead of a file.
    pub(crate) fn licence_files(&self, entries: &[Entry]) -> Result<Vec<LicenceFile>> {
        let named = entries.iter().filter(|e| rack_licenses::is_licence_file(&e.path));
        named
            .map(|e| {
                let data = match (e.kind.as_str(), e.mode.as_str()) {
                    ("blob", "120000") => Err("is a link: a can holds regular files only".to_string()),
                    ("blob", _) => Ok(self.run(&["cat-file", "blob", &e.object])?),
                    ("tree", _) => Err("is a folder, not a file".to_string()),
                    (kind, _) => Err(format!("is a {kind}, not a file")),
                };
                Ok((e.path.clone(), data))
            })
            .collect()
    }

    /// The build file that the author of a crate has, of the entries of its folder: its name, with its bytes or why they cannot be read. It is in no
    /// can, so whatever it is refuses none.
    pub(crate) fn authors_build(&self, entries: &[Entry]) -> Option<AuthorsBuild> {
        let e = rack_project::BUILD_FILES.iter().find_map(|name| entries.iter().find(|e| e.path == *name && e.kind == "blob"))?;
        let text = |out: Vec<u8>| String::from_utf8_lossy(&out).trim().to_string();
        let read = || {
            if e.mode == "120000" {
                return Err("it is a link".to_string());
            }
            let size = self.run(&["cat-file", "-s", &e.object]).map(text).map_err(|err| err.message)?;
            if size.parse::<usize>().map_or(true, |size| size > MAX_FILE_BYTES) {
                return Err(format!("it has {size} bytes"));
            }
            self.run(&["cat-file", "blob", &e.object]).map_err(|err| err.message)
        };
        Some((e.path.clone(), read()))
    }

    /// Checks that this is a clone of the repository that a version names, and that its commit is on a
    /// branch or tag there.
    pub(crate) fn check_source(&self, v: &EntryVersion) -> Result<()> {
        if !self.dir.is_dir() {
            return Err(Error::new(Code::InvalidArgument, format!("--source {} is not a folder", self.dir.display())));
        }
        let origin = self.origin();
        if origin.as_ref() != Some(&v.repository) {
            let what = origin.unwrap_or_else(|| "no GitHub repository".to_string());
            return Err(policy_error(RULE_SOURCE, "", format!("--source {} is a clone of {what}, not of {}", self.dir.display(), v.repository)));
        }
        let commit = format!("{}^{{commit}}", v.commit);
        if self.run(&["rev-parse", "--verify", "--quiet", &commit]).is_err() {
            return Err(policy_error(RULE_SOURCE, "", format!("{} has no commit {}", v.repository, v.commit)));
        }
        if !self.is_on(&v.commit, &["refs/heads", "refs/remotes", "refs/tags"])? {
            return Err(policy_error(RULE_SOURCE, "", format!("commit {} is on no branch or tag of {}: it may be a fork's or a pull request's", v.commit, v.repository)));
        }
        Ok(())
    }

    /// Reads these files of a commit, each of which must be regular and not executable. `whence` follows a
    /// file's name in what is wrong with it.
    pub(crate) fn read_files(&self, entries: Vec<Entry>, whence: &str) -> Result<Vec<File>> {
        let mut files = Vec::new();
        let mut total = 0u64;
        for Entry { path: p, mode, kind, object } in entries {
            if kind != "blob" {
                return Err(policy_error(RULE_FILES, &p, format!("{p}{whence} is a {kind}, not a file")));
            }
            match mode.as_str() {
                "120000" => return Err(policy_error(RULE_FILES, &p, format!("{p}{whence} is a link: a can holds regular files only"))),
                "100755" if plain(&p) => return Err(policy_error(RULE_FILES, &p, format!("{p}{whence} is executable: a can holds no executable file"))),
                "100644" | "100755" => {}
                _ => return Err(policy_error(RULE_FILES, &p, format!("{p}{whence} has git mode {mode}, not a regular file's"))),
            }
            if files.len() >= MAX_FILES {
                return Err(policy_error(RULE_LIMITS, "", format!("the can has more than {MAX_FILES} files")));
            }
            let data = self.run(&["cat-file", "blob", &object])?;
            if data.len() > MAX_FILE_BYTES {
                return Err(policy_error(RULE_LIMITS, &p, format!("{p} has {} bytes, more than {}", data.len(), MAX_FILE_BYTES)));
            }
            total += data.len() as u64;
            if total > MAX_TREE_BYTES as u64 {
                return Err(policy_error(RULE_LIMITS, "", format!("the can has more than {MAX_TREE_BYTES} bytes")));
            }
            files.push(File { path: p, data });
        }
        Ok(files)
    }
}

/// `https://github.com/OWNER/REPO` for the address of a GitHub repository in any form git takes.
pub fn github_repository(url: &str) -> Option<String> {
    let rest = ["https://github.com/", "ssh://git@github.com/", "git@github.com:"].iter().find_map(|p| url.strip_prefix(p))?;
    let rest = rest.trim_end_matches('/');
    let address = format!("https://github.com/{}", rest.strip_suffix(".git").unwrap_or(rest));
    rack_schema::check_repository_string(&address).ok().map(|()| address)
}

/// Go's path.Clean for a relative, slash-separated path.
pub fn clean_path(p: &str) -> String {
    let rooted = p.starts_with('/');
    let mut out: Vec<&str> = Vec::new();
    for part in p.split('/') {
        match part {
            "" | "." => {}
            ".." => {
                if out.last().is_some_and(|l| *l != "..") {
                    out.pop();
                } else if !rooted {
                    out.push("..");
                }
            }
            _ => out.push(part),
        }
    }
    let joined = out.join("/");
    match (rooted, joined.is_empty()) {
        (true, _) => format!("/{joined}"),
        (false, true) => ".".to_string(),
        (false, false) => joined,
    }
}
