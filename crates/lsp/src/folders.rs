//! The folders in which rack lsp keeps files of its own in a project: `.rack`, `.rack/editor` and `.rack/editor/cans`.
//!
//! A project may be a stranger's, and a repository can hold a link in the place of any of them, to a person's own files. So each is
//! looked at on the way, and nothing is made, read or removed behind one that is no folder.

use std::fs;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};

/// Where AnTT's servers find a project's files, each in a folder of its own.
pub const EDITOR: [&str; 2] = [rack_project::STATE_DIR, "editor"];
/// Where the locked cans' files are for the editor to open.
pub const CANS: [&str; 3] = [EDITOR[0], EDITOR[1], "cans"];

/// What is in a folder's place.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Found {
    Folder(PathBuf),
    /// Nothing, there or on the way.
    None,
    /// Something else: this path, which is a link, a file or not to be read.
    Refused(PathBuf),
}

/// Whether a path is a folder itself, and no link to one.
pub fn is_folder(path: &Path) -> bool {
    fs::symlink_metadata(path).is_ok_and(|m| m.is_dir())
}

/// Looks for a folder below a project's top, by each name on the way.
pub fn find(top: &Path, names: &[&str]) -> Found {
    let mut at = top.to_path_buf();
    for name in names {
        at.push(name);
        match fs::symlink_metadata(&at) {
            Ok(m) if m.is_dir() => {}
            Err(e) if e.kind() == ErrorKind::NotFound => return Found::None,
            _ => return Found::Refused(at),
        }
    }
    Found::Folder(at)
}

/// The same, and makes what of it is not there. What it cannot make is refused.
pub fn make(top: &Path, names: &[&str]) -> Result<PathBuf, PathBuf> {
    let mut at = top.to_path_buf();
    for name in names {
        at.push(name);
        // Another server may make it at the same time. What is there then is looked at, whoever made it.
        let _ = fs::create_dir(&at);
        if !is_folder(&at) {
            return Err(at);
        }
    }
    Ok(at)
}

/// Why nothing is done behind a path that was refused.
pub fn refused(at: &Path) -> String {
    if fs::symlink_metadata(at).is_err_and(|e| e.kind() == ErrorKind::NotFound) {
        return format!("cannot make the folder {}", at.display());
    }
    format!("{} is not a folder: rack neither makes nor removes anything there", at.display())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_folder_is_found_and_made_only_through_folders() {
        let top = std::env::temp_dir().join(format!("rack-folders-{}", std::process::id()));
        let _ = fs::remove_dir_all(&top);
        fs::create_dir_all(top.join("home")).unwrap();
        assert_eq!(find(&top, &CANS), Found::None);
        for n in 1..=CANS.len() {
            let link = top.join(CANS[..n].join("/"));
            fs::create_dir_all(link.parent().unwrap()).unwrap();
            std::os::unix::fs::symlink(top.join("home"), &link).unwrap();
            assert_eq!((find(&top, &CANS), make(&top, &CANS)), (Found::Refused(link.clone()), Err(link.clone())));
            fs::remove_file(&link).unwrap();
            fs::write(&link, "").unwrap();
            assert_eq!((find(&top, &CANS), make(&top, &CANS)), (Found::Refused(link.clone()), Err(link.clone())));
            fs::remove_file(&link).unwrap();
        }
        assert_eq!(fs::read_dir(top.join("home")).unwrap().count(), 0);
        let made = top.join(".rack/editor/cans");
        assert_eq!((make(&top, &CANS), find(&top, &CANS)), (Ok(made.clone()), Found::Folder(made)));
        fs::remove_dir_all(&top).unwrap();
    }
}
