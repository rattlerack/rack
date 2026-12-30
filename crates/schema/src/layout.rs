//! Whether the files that a rack.toml names make a folder that can be installed, and whether a program that it names is there
//! to be a part of it. It follows the Lean model in formal/RackFormal/Layout.lean, check for check in the same order: [`decide_layout`]
//! is its decide, and [`stands`] its stands. tests/model checks the two against each other; a defect is fixed in the model first.

/// A path's parts, as a disk that does not tell upper from lower case has them.
pub type LaidPath = Vec<String>;

/// Where an installed file or folder is from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LaidFrom {
    /// The executable of a program, the project's own or one that it names.
    Program(String),
    Script,
    Download(String),
    /// The project's own folder.
    Own,
}

/// What a rack.toml says of the folder that is installed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Layout {
    pub name: String,
    pub programs: Vec<String>,
    pub downloads: Vec<String>,
    pub files: Vec<(LaidPath, LaidFrom)>,
}

/// Why nothing can be installed of it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum NotLaid {
    /// No file has the project's name, which is its command's.
    NoCommand,
    /// One path is the other, or lies inside it.
    Inside { outer: LaidPath, inner: LaidPath },
    UnknownProgram(String),
    UnknownDownload(String),
    /// A program, the project's own or one that it names, is no file's.
    Unplaced(String),
}

/// The first two paths that share a place, the outer first.
fn clash(files: &[(LaidPath, LaidFrom)]) -> Option<(&LaidPath, &LaidPath)> {
    files.iter().enumerate().find_map(|(i, (e, _))| {
        files[i + 1..].iter().find_map(|(f, _)| if f.starts_with(e) { Some((e, f)) } else { e.starts_with(f).then_some((f, e)) })
    })
}

pub fn decide_layout(p: &Layout) -> Result<(), NotLaid> {
    if let Some((outer, inner)) = clash(&p.files) {
        return Err(NotLaid::Inside { outer: outer.clone(), inner: inner.clone() });
    }
    for (_, from) in &p.files {
        match from {
            LaidFrom::Program(n) if *n != p.name && !p.programs.contains(n) => return Err(NotLaid::UnknownProgram(n.clone())),
            LaidFrom::Download(n) if !p.downloads.contains(n) => return Err(NotLaid::UnknownDownload(n.clone())),
            _ => {}
        }
    }
    if !p.files.iter().any(|(path, _)| path[..] == [p.name.clone()]) {
        return Err(NotLaid::NoCommand);
    }
    let placed = |n: &String| p.files.iter().any(|(_, from)| *from == LaidFrom::Program(n.clone()));
    match std::iter::once(&p.name).chain(&p.programs).find(|n| !placed(n)) {
        Some(n) => Err(NotLaid::Unplaced(n.clone())),
        None => Ok(()),
    }
}

/// What the workspace has by the name of a program.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Beside {
    pub is_program: bool,
    pub version: String,
    /// It is one of several programs and files itself.
    pub several: bool,
}

/// Whether a program that is named at a version is there.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Stands {
    Fits,
    NotThere,
    ALibrary,
    OtherVersion,
    /// Its executable alone does not run.
    OfSeveral,
}

pub fn stands(asked: &str, beside: Option<&Beside>) -> Stands {
    match beside {
        None => Stands::NotThere,
        Some(b) if !b.is_program => Stands::ALibrary,
        Some(b) if b.version != asked => Stands::OtherVersion,
        Some(b) if b.several => Stands::OfSeveral,
        Some(_) => Stands::Fits,
    }
}
