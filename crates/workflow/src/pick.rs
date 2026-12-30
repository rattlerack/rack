//! Which members of a workspace a command acts on (section 8.2).

use std::path::Path;

use rack_failure::{Code, Error, Result};
use rack_project::{Homes, Member, Place, Project, WORKSPACE_FILE, Workspace, locate};

/// The members a command is asked for.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub enum Pick {
    /// The project of the current folder; at the top of a workspace that is no member itself, all.
    #[default]
    Here,
    /// The member of a name.
    Member(String),
    /// The members of these names.
    These(Vec<String>),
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
    pub fn at(dir: &Path, homes: &Homes, wait: rack_project::Wait) -> Result<Open> {
        let place = locate(dir)?;
        let p = Project::open(&place.top, homes, wait)?;
        // A member may have been a project alone, with an earlier rack's state of its own.
        let read = place.read().and_then(|w| {
            w.members.iter().filter(|m| m.folder != ".").try_for_each(|m| p.end_old_state(&place.top.join(&m.folder), wait))?;
            Ok(w)
        });
        match read {
            Ok(w) => Ok(Open { place, p, w }),
            Err(e) => {
                p.close()?;
                Err(e)
            }
        }
    }

    /// The member whose folder the command was run in, which is the one whose manifest it edits.
    pub fn here(&self) -> Result<&Member> {
        here(&self.place, &self.w)
    }

    /// The members picked, by name, dependencies first.
    pub fn picked(&self, pick: &Pick) -> Result<Vec<String>> {
        picked(&self.place, &self.w, pick)
    }

    /// The one member picked, for a command that takes one.
    pub fn picked_one(&self, pick: &Pick, what: &str) -> Result<String> {
        picked_one(&self.place, &self.w, pick, what)
    }
}

/// The member whose folder `place` was found from.
fn here<'a>(place: &Place, w: &'a Workspace) -> Result<&'a Member> {
    let Some(folder) = &place.here else {
        return Err(Error::new(Code::InvalidArgument, format!("this folder holds {WORKSPACE_FILE} and no project: run the command in a member's folder")));
    };
    w.by_folder(folder).ok_or_else(|| Error::new(Code::InvalidManifest, format!("{WORKSPACE_FILE} no longer lists {folder}")))
}

/// The members picked, by name, dependencies first, for a command that holds no project.
pub(crate) fn picked(place: &Place, w: &Workspace, pick: &Pick) -> Result<Vec<String>> {
    if !matches!(pick, Pick::Here | Pick::These(_)) && !w.listed {
        return Err(Error::new(Code::InvalidArgument, format!("--member and --all choose among the members of a workspace, and no {WORKSPACE_FILE} is here or above")));
    }
    match pick {
        Pick::Here if place.here.is_some() => Ok(vec![here(place, w)?.manifest.name.clone()]),
        Pick::Here | Pick::All => Ok(w.order.clone()),
        Pick::These(names) => Ok(w.order.iter().filter(|n| names.contains(n)).cloned().collect()),
        Pick::Member(name) if w.by_name(name).is_some() => Ok(vec![name.clone()]),
        Pick::Member(name) => {
            let mut names = w.order.clone();
            names.sort();
            Err(Error::new(Code::InvalidArgument, format!("the workspace has no member {name}: its members are {}", names.join(", "))).with("member", name))
        }
    }
}

/// The one member picked, for a command that takes one.
pub(crate) fn picked_one(place: &Place, w: &Workspace, pick: &Pick, what: &str) -> Result<String> {
    match &picked(place, w, pick)?[..] {
        [name] => Ok(name.clone()),
        _ => Err(Error::new(Code::InvalidArgument, format!("{what} takes one member: run it in the member's folder, or name it with --member NAME"))),
    }
}
