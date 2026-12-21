//! A package's source tree: read from a folder without following links, or from a commit of the
//! registry repository with git.

use std::fs;
use std::io::Read;
use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::process::Command;

use rack_failure::{Code, Error, Result};

use crate::policy::{MAX_FILE_BYTES, MAX_FILES, MAX_TREE_BYTES, RULE_FILES, RULE_LIMITS, RULE_UNCOMMITTED, policy_error};

/// One file of a package's source tree, by its path relative to the package's root.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct File {
    pub path: String,
    pub data: Vec<u8>,
}

/// A package's source tree, sorted by path.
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

/// Reads the package tree under `root`, without following links. `skip` names the paths,
/// relative to root, that are not part of the package at all (a project's lock and local state);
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
            return Err(policy_error(RULE_FILES, &rel, format!("{rel} is a link: a package holds regular files only")));
        }
        if ft.is_dir() {
            walk(root, &p, skip, files, total)?;
            continue;
        }
        if !ft.is_file() {
            return Err(policy_error(RULE_FILES, &rel, format!("{rel} is not a regular file")));
        }
        if meta.permissions().mode() & 0o111 != 0 {
            return Err(policy_error(RULE_FILES, &rel, format!("{rel} is executable: a package holds no executable file")));
        }
        if meta.len() > MAX_FILE_BYTES as u64 {
            return Err(policy_error(RULE_LIMITS, &rel, format!("{rel} has {} bytes, more than {}", meta.len(), MAX_FILE_BYTES)));
        }
        *total += meta.len();
        if *total > MAX_TREE_BYTES as u64 {
            return Err(policy_error(RULE_LIMITS, "", format!("the package has more than {MAX_TREE_BYTES} bytes")));
        }
        if files.len() >= MAX_FILES {
            return Err(policy_error(RULE_LIMITS, "", format!("the package has more than {MAX_FILES} files")));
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

/// Reads a repository with the git command, with no user or system configuration and nothing of
/// the caller's environment but PATH.
#[derive(Debug, Clone)]
pub struct Git {
    pub dir: PathBuf,
}

impl Git {
    fn run(&self, args: &[&str]) -> Result<Vec<u8>> {
        let out = Command::new("git")
            .arg("-C")
            .arg(&self.dir)
            .args(args)
            .env_clear()
            .env("PATH", std::env::var_os("PATH").unwrap_or_default())
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .env("GIT_TERMINAL_PROMPT", "0")
            .env("HOME", "/nonexistent")
            .env("LC_ALL", "C")
            .output();
        let out = match out {
            Ok(out) => out,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                return Err(Error::new(Code::UnsupportedHost, "git is not installed: the maintainer's commands read the registry repository with git"));
            }
            Err(e) => return Err(Error::wrap(Code::Io, e, format!("cannot run git in {}", self.dir.display()))),
        };
        if !out.status.success() {
            return Err(Error::new(Code::Io, format!("git {} failed in {}: {}", args[0], self.dir.display(), String::from_utf8_lossy(&out.stderr).trim())));
        }
        Ok(out.stdout)
    }

    /// The repository's root folder.
    pub fn toplevel(&self) -> Result<String> {
        Ok(String::from_utf8_lossy(&self.run(&["rev-parse", "--show-toplevel"])?).trim().to_string())
    }

    /// The commit that last changed the path, as of HEAD, after checking that the path has no
    /// uncommitted change: the reviewed, merged commit of a submission.
    pub fn last_commit(&self, rel: &str) -> Result<String> {
        let status = self.run(&["status", "--porcelain", "--untracked-files=all", "--", rel])?;
        let status = String::from_utf8_lossy(&status);
        if !status.trim().is_empty() {
            return Err(policy_error(RULE_UNCOMMITTED, rel, format!("{rel} has uncommitted changes: review and build only committed sources")).with("status", status.trim()));
        }
        let out = self.run(&["log", "-1", "--format=%H", "HEAD", "--", rel])?;
        let commit = String::from_utf8_lossy(&out).trim().to_string();
        if commit.len() != 40 {
            return Err(Error::new(Code::InvalidArgument, format!("{rel} is not committed in {}", self.dir.display())));
        }
        Ok(commit)
    }

    /// Reads the tree at `rel` in a commit, refusing anything but regular, non-executable files.
    pub fn read_tree(&self, commit: &str, rel: &str) -> Result<Tree> {
        let out = self.run(&["ls-tree", "-r", "-z", "--full-tree", commit, "--", &format!("{rel}/")])?;
        let out = out.strip_suffix(&[0]).unwrap_or(&out);
        let mut files = Vec::new();
        let mut total = 0u64;
        let prefix = format!("{rel}/");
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
            let p = full.strip_prefix(&prefix).map(str::to_string).unwrap_or(full);
            let (mode, kind, object) = (fields[0], fields[1], fields[2]);
            if kind != "blob" {
                return Err(policy_error(RULE_FILES, &p, format!("{p} is a {kind}, not a file")));
            }
            match mode {
                "120000" => return Err(policy_error(RULE_FILES, &p, format!("{p} is a link: a package holds regular files only"))),
                "100755" => return Err(policy_error(RULE_FILES, &p, format!("{p} is executable: a package holds no executable file"))),
                "100644" => {}
                _ => return Err(policy_error(RULE_FILES, &p, format!("{p} has git mode {mode}, not a regular file's"))),
            }
            if files.len() >= MAX_FILES {
                return Err(policy_error(RULE_LIMITS, "", format!("the package has more than {MAX_FILES} files")));
            }
            let data = self.run(&["cat-file", "blob", object])?;
            if data.len() > MAX_FILE_BYTES {
                return Err(policy_error(RULE_LIMITS, &p, format!("{p} has {} bytes, more than {}", data.len(), MAX_FILE_BYTES)));
            }
            total += data.len() as u64;
            if total > MAX_TREE_BYTES as u64 {
                return Err(policy_error(RULE_LIMITS, "", format!("the package has more than {MAX_TREE_BYTES} bytes")));
            }
            files.push(File { path: p, data });
        }
        if files.is_empty() {
            return Err(Error::new(Code::InvalidArgument, format!("commit {commit} has no files under {rel}")));
        }
        Ok(Tree::new(files))
    }

    /// Reads one file of a commit.
    pub fn read_file(&self, commit: &str, rel: &str) -> Result<Vec<u8>> {
        self.run(&["show", &format!("{commit}:{}", clean_path(rel))])
    }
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
