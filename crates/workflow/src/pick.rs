//! Which members of a workspace a command acts on (section 8.2).

use std::path::Path;
use std::time::Duration;

use rack_failure::{Code, Error, Result};
use rack_project::{Member, Place, Project, WORKSPACE_FILE, Workspace, locate};

/// The members a command is asked for.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub enum Pick {
    /// The project of the current folder; at the top of a workspace that is no member itself, all.
    #[default]
    Here,
    /// The member of a name.
    Member(String),
    All,
}

/// A project or workspace held by one operation, with its members as they were read under its lock.
#[derive(Debug)]
pub(crate) struct Open {
    pub place: Place,
    pub p: Project,
    pub w: Workspace,
}

impl Open {
    /// Opens the project or workspace of `dir`.
    pub fn at(dir: &Path, wait: Duration) -> Result<Open> {
        let place = locate(dir)?;
        let p = Project::open(&place.top, wait)?;
        match place.read() {
            Ok(w) => Ok(Open { place, p, w }),
            Err(e) => {
                p.close()?;
                Err(e)
            }
        }
    }

    /// The member whose folder the command was run in, which is the one whose manifest it edits.
    pub fn here(&self) -> Result<&Member> {
        let Some(folder) = &self.place.here else {
            return Err(Error::new(Code::InvalidArgument, format!("this folder holds {WORKSPACE_FILE} and no project: run the command in a member's folder")));
        };
        self.w.by_folder(folder).ok_or_else(|| Error::new(Code::InvalidManifest, format!("{WORKSPACE_FILE} no longer lists {folder}")))
    }

    /// The members picked, by name, dependencies first.
    pub fn picked(&self, pick: &Pick) -> Result<Vec<String>> {
        if *pick != Pick::Here && !self.w.listed {
            return Err(Error::new(Code::InvalidArgument, format!("--member and --all choose among the members of a workspace, and no {WORKSPACE_FILE} is here or above")));
        }
        match pick {
            Pick::Here if self.place.here.is_some() => Ok(vec![self.here()?.manifest.name.clone()]),
            Pick::Here | Pick::All => Ok(self.w.order.clone()),
            Pick::Member(name) if self.w.by_name(name).is_some() => Ok(vec![name.clone()]),
            Pick::Member(name) => {
                let mut names = self.w.order.clone();
                names.sort();
                Err(Error::new(Code::InvalidArgument, format!("the workspace has no member {name}: its members are {}", names.join(", "))).with("member", name))
            }
        }
    }

    /// The one member picked, for a command that takes one.
    pub fn picked_one(&self, pick: &Pick, what: &str) -> Result<String> {
        match &self.picked(pick)?[..] {
            [name] => Ok(name.clone()),
            _ => Err(Error::new(Code::InvalidArgument, format!("{what} takes one member: run it in the member's folder, or name it with --member NAME"))),
        }
    }
}
