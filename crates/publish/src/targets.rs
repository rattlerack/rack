//! The platforms that a can's own source says it supports.

use rack_failure::{Code, Error, Result};
use rack_project::{Files, Workspace};
use rack_schema::Manifest;

/// What a crate's root file says of the platforms that it supports, where it leaves the asked one out.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OtherTargets {
    pub path: String,
    pub line: usize,
    pub targets: Vec<String>,
}

impl std::fmt::Display for OtherTargets {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "line {} of its {} names {} alone, in #![targets(…)]", self.line, self.path, self.targets.join(" and "))
    }
}

/// What Rattle calls this platform.
pub fn target_of(platform: &str) -> Result<&'static str> {
    rack_schema::platform(platform).map(|p| p.rattle_target.as_str()).ok_or_else(|| Error::new(Code::Internal, format!("no target of Rattle's is known for {platform}")))
}

/// The files that may be the root of a library.
pub const LIBRARY_ROOTS: [&str; 2] = ["src/lib.rt", "src/lib.rs"];

/// The root file of each program of the package with this manifest, or of its library, by its path in these files.
pub fn roots<'a>(m: &Manifest, files: impl Into<Files<'a>>) -> Result<Vec<String>> {
    let files = files.into();
    let w = Workspace::alone(m.clone(), vec![])?.unrolled(files)?;
    Ok(w.members.iter().filter(|c| c.is_built()).map(|c| c.authors_path(&c.root(files))).collect())
}

/// Whether a root file names the targets that its crate supports, and not this one. A crate that names no target supports each that its
/// dependencies do, and says nothing here.
pub fn other_targets(target: &str, path: &str, root: &[u8]) -> Option<OtherTargets> {
    let written = std::str::from_utf8(root).ok().and_then(rack_source::written_targets);
    written.filter(|(_, targets)| !targets.iter().any(|t| t == target)).map(|(line, targets)| OtherTargets { path: path.into(), line, targets })
}
