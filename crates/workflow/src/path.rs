//! Where things of a project's are (rack path). It holds no project and waits for no other command, so it answers while one
//! runs, and it makes nothing.

use std::path::{Path, PathBuf};

use rack_failure::{Code, Error, Result};
use rack_schema::Time;
use rack_toolchain::Manager;

use crate::built::Records;
use crate::consumer::Env;
use crate::doc::{DOC, INDEX};
use crate::frozen::TRUST_REPORT;
use crate::pick::{self, Pick};
use crate::staged::first_artifact;

/// What rack path is asked for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum What {
    /// The program or the library's interface that the last build left.
    Built,
    /// The log of the last command that failed, or of the last one where none did.
    Log,
    /// The trust report of the last rack verify.
    Report,
    /// The first page that rack doc wrote.
    Docs,
    /// The folder of the toolchain that the project selects.
    Toolchain,
}

/// Where something is, and of what was built, when that was.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Where {
    pub path: PathBuf,
    pub built_at: Option<Time>,
}

/// The log that `rack path log` prints in `dir`, if there is one.
pub fn log_of(m: &Manager, dir: &Path) -> Result<Option<PathBuf>> {
    m.dirs.homes().of(&rack_project::locate(dir)?.top)?.log()
}

/// Where `what` of the project or workspace of `dir` is. One that is not there is CACHE_MISS, and says what makes it.
pub fn path(e: &Env, dir: &Path, pick: &Pick, what: What) -> Result<Where> {
    let place = rack_project::locate(dir)?;
    let w = place.read()?.unrolled(&place.top)?;
    if what != What::Built && *pick != Pick::Here {
        return Err(Error::new(Code::InvalidArgument, "--member and --bin pick what was built: a workspace has one log, report, toolchain and set of pages"));
    }
    let alone = |path: PathBuf| Where { path, built_at: None };
    if what == What::Toolchain {
        let inst = e.manager.hold_toolchain(w.toolchain())?;
        let path = inst.dir.clone();
        inst.release()?;
        return Ok(alone(path));
    }
    let home = e.manager.dirs.homes().of(&place.top)?;
    home.check()?;
    let none = |what: &str| Error::new(Code::CacheMiss, what.to_string());
    let there = |path: PathBuf, why: &str| if path.is_file() { Ok(alone(path)) } else { Err(none(why)) };
    match what {
        What::Built => {
            let name = pick::picked_one(&place, &w, pick, "rack path")?;
            let first = first_artifact(w.by_name(&name).expect("a picked member"));
            let (path, at) = Records::at(&home, &name, first).last_built().ok_or_else(|| none(&format!("no build of {name} is here: run `rack build`")))?;
            Ok(Where { path, built_at: Some(at) })
        }
        What::Log => home.log()?.map(alone).ok_or_else(|| none("no command has left a log of this project")),
        What::Report => there(home.at(rack_project::REPORTS).join(TRUST_REPORT), "there is no trust report of this project: run `rack verify`"),
        What::Docs => there(home.at(DOC).join(INDEX), "there are no pages of this project: run `rack doc`"),
        What::Toolchain => unreachable!("answered above"),
    }
}
