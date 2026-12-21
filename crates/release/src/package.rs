//! How this rack was installed: by a package manager, or by itself.
//!
//! A package puts [`MARKER`] beside the `rack` it installs. It names the package manager, the path
//! the package's `rack` is reached by whatever version is installed, and the manager's commands
//! that update and remove it. rack then leaves both to the manager. A rack without the marker
//! installs itself.
//!
//! Adapted from QuickRust's src/package.rs; NOTICE records the copy.

use std::io;
use std::path::{Path, PathBuf};

use rack_failure::{Code, Error, Result};
use serde::Deserialize;

/// The file a package puts beside the `rack` it installs.
pub const MARKER: &str = "rack-installed-by.json";
const FORMAT: u32 = 1;

/// A package manager's install of rack, as its marker says.
#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Package {
    format: u32,
    /// The package manager, as people name it.
    pub manager: String,
    /// The package's `rack`, by the path that stays the same across its versions.
    pub program: PathBuf,
    /// The command that updates it.
    pub update: String,
    /// The command that removes it.
    pub uninstall: String,
}

impl Package {
    /// The package that installed `rack`, if one did. A marker that cannot be read, or that does
    /// not describe the executable beside it, is an error, never taken for rack's own install.
    pub fn of(rack: &Path) -> Result<Option<Package>> {
        let resolved = rack.canonicalize().map_err(|e| Error::wrap(Code::Io, e, format!("cannot find {}", rack.display())))?;
        let marker = resolved.with_file_name(MARKER);
        let bad = |why: String| Error::new(Code::Io, format!("{} does not say how rack was installed: {why}; reinstall the package", marker.display()));
        let data = match std::fs::read(&marker) {
            Ok(d) => d,
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
            Err(e) => return Err(bad(e.to_string())),
        };
        let p: Package = serde_json::from_slice(&data).map_err(|e| bad(e.to_string()))?;
        if p.format != FORMAT {
            return Err(bad(format!("its format is {}, not {FORMAT}", p.format)));
        }
        for (name, value) in [("manager", &p.manager), ("update", &p.update), ("uninstall", &p.uninstall)] {
            if value.trim().is_empty() {
                return Err(bad(format!("its {name} is empty")));
            }
        }
        if !p.program.is_absolute() || p.program.canonicalize().ok().as_ref() != Some(&resolved) {
            return Err(bad(format!("its program {} is not the executable beside it", p.program.display())));
        }
        Ok(Some(p))
    }
}
