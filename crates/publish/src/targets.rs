//! The platforms that a can's own source says it supports.

use rack_failure::{Code, Error, Result};

/// What a crate's root file says of the platforms that it supports, where it leaves the asked one out.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OtherTargets {
    pub path: &'static str,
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
    rack_schema::rattle_target(platform).ok_or_else(|| Error::new(Code::Internal, format!("no target of Rattle's is known for {platform}")))
}

/// Whether a library's root file names the targets that it supports, and not this one. `read` gives a file of the library, or
/// none. A crate that names no target supports each that its dependencies do, and says nothing here.
pub fn other_targets(target: &str, mut read: impl FnMut(&str) -> Result<Option<Vec<u8>>>) -> Result<Option<OtherTargets>> {
    for path in ["src/lib.rt", "src/lib.rs"] {
        let Some(root) = read(path)? else { continue };
        let written = std::str::from_utf8(&root).ok().and_then(rack_source::written_targets);
        return Ok(written.filter(|(_, targets)| !targets.iter().any(|t| t == target)).map(|(line, targets)| OtherTargets { path, line, targets }));
    }
    Ok(None)
}
