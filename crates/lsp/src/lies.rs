//! Where the files of a crate lie, and where each has its place in the crate, as the compiler and rack's readers of source know it. The two are the
//! same but for a program of `src/bin`: that of `src/bin/NAME/` has its sources in that folder itself, and that of `src/bin/NAME.rt` is one file.

use std::path::{Path, PathBuf};

use rack_project::BINS;

/// The folders of a crate that hold its proofs and what those are about.
const PROOF_FOLDERS: [&str; 3] = ["specs", "lemmas", "proofs"];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum How {
    /// A crate's own folder. In that of a program `src/bin` is none of its files.
    Crate { program: bool },
    /// The folder of a program of `src/bin`.
    Folder,
    /// The file of one.
    File,
}

/// Where a crate lies.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Lies {
    /// Its folder, or its one file: no other crate has the same.
    pub dir: PathBuf,
    how: How,
}

impl Lies {
    /// A crate in a folder of its own, such as a can.
    pub fn alone(dir: PathBuf) -> Lies {
        Lies { dir, how: How::Crate { program: false } }
    }

    /// A crate of the workspace at `top`.
    pub fn of(top: &Path, m: &rack_project::Member) -> Lies {
        let folder = |folder: &str| if folder == "." { top.to_path_buf() } else { top.join(folder) };
        if !m.is_bin() {
            return Lies { dir: folder(&m.folder), how: How::Crate { program: m.manifest.kind == "bin" } };
        }
        match m.own_folder() {
            own if own != m.folder => Lies { dir: folder(&own), how: How::Folder },
            _ => Lies { dir: top.join(m.authors_path(&m.sources()[0].to)), how: How::File },
        }
    }

    /// The place in the crate of a file, if it is the crate's.
    pub fn holds(&self, file: &Path) -> Option<String> {
        let rest = file.strip_prefix(&self.dir).ok()?;
        match self.how {
            How::Crate { program: true } if rest.starts_with(BINS) => None,
            How::Crate { .. } => rest.to_str().map(String::from),
            How::Folder if PROOF_FOLDERS.iter().any(|folder| rest.starts_with(folder)) => rest.to_str().map(String::from),
            How::Folder => Some(format!("src/{}", rest.to_str()?)),
            How::File => Some(format!("src/main.{}", file.extension()?.to_str()?)),
        }
    }

    /// The file that has this place in the crate.
    pub fn at(&self, place: &str) -> PathBuf {
        match (self.how, place.strip_prefix("src/")) {
            (How::Folder, Some(rest)) => self.dir.join(rest),
            (How::File, _) => self.dir.clone(),
            _ => self.dir.join(place),
        }
    }

    /// Whether a file is one of the crate's sources.
    pub fn is_source(&self, file: &Path) -> bool {
        self.holds(file).is_some_and(|place| place.starts_with("src/"))
    }

    /// Whether it can have proofs: a program of one file has no folder for them.
    pub fn takes_proofs(&self) -> bool {
        self.how != How::File
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_file_has_one_place_and_each_place_one_file() {
        let lies = |dir: &str, how| Lies { dir: dir.into(), how };
        let (package, folder, file) = (lies("/p", How::Crate { program: true }), lies("/p/src/bin/worker", How::Folder), lies("/p/src/bin/tiny.rt", How::File));
        for (of, at, place) in [
            (&package, "/p/src/deep/a.rt", "src/deep/a.rt"),
            (&package, "/p/proofs/Lib.antt", "proofs/Lib.antt"),
            (&folder, "/p/src/bin/worker/main.rt", "src/main.rt"),
            (&folder, "/p/src/bin/worker/deep/a.rt", "src/deep/a.rt"),
            (&folder, "/p/src/bin/worker/specs/Lib.antt", "specs/Lib.antt"),
            (&file, "/p/src/bin/tiny.rt", "src/main.rt"),
        ] {
            assert_eq!((of.holds(Path::new(at)).as_deref(), of.at(place)), (Some(place), at.into()));
        }
        assert_eq!((package.holds(Path::new("/p/src/bin/tiny.rt")), folder.holds(Path::new("/p/src/main.rt"))), (None, None));
        assert!(folder.is_source(Path::new("/p/src/bin/worker/main.rt")) && !folder.is_source(Path::new("/p/src/bin/worker/proofs/Lib.antt")));
        // A library may have a module of that name.
        assert_eq!(Lies::alone("/l".into()).holds(Path::new("/l/src/bin/a.rt")).as_deref(), Some("src/bin/a.rt"));
    }
}
