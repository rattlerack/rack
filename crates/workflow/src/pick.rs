//! Which members of a workspace a command acts on (section 8.2).

use std::path::Path;

use rack_failure::{Code, Error, Result};
use rack_project::{Homes, Member, Place, Project, WORKSPACE_FILE, Workspace, chosen, locate, started};

/// The members a command is asked for.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub enum Pick {
    /// The project of the current folder; at the top of a workspace that is no member itself, all.
    #[default]
    Here,
    /// The member of a name.
    Member(String),
    All,
    /// The program of a name, of those that the packages picked have.
    Bin(Box<Pick>, String),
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

    /// The same for a command with another toolchain than the project's ([`Project::with`]): each rack.toml as `rack toolchain use` and `rack lock`
    /// would leave it, and nothing of that written in the project.
    pub fn with(self, toolchain: &str) -> Result<Open> {
        let Open { place, p, w } = self;
        let p = p.with(toolchain)?;
        let changed = (|| {
            let mut members = w.members.clone();
            for m in &mut members {
                let says = rack_schema::Manifest::says_const_eval(&m.text).map_err(|e| Error::wrap(Code::InvalidManifest, e, format!("{} is invalid", rack_project::member_path(&m.folder, rack_project::MANIFEST_FILE))))?;
                m.manifest.const_eval |= !says;
                m.manifest.toolchain = toolchain.into();
                m.text = rack_project::edit_manifest(&m.text, &m.manifest)?;
            }
            Workspace::new(w.listed, members)
        })();
        match changed {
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

    /// Has each program of the packages be a member ([`Workspace::unrolled`]), and returns the workspace as it was.
    pub fn unroll(&mut self) -> Result<Workspace> {
        let unrolled = self.w.unrolled(&self.p.dir)?;
        Ok(std::mem::replace(&mut self.w, unrolled))
    }

    /// The program that is run.
    pub fn picked_program(&self, pick: &Pick) -> Result<String> {
        let package = match pick {
            Pick::Bin(..) => return self.picked_one(pick, "a run"),
            _ => picked_packages(&self.place, &self.w, pick)?,
        };
        let crates = picked(&self.place, &self.w, pick)?;
        match (&package[..], started(&crates, None)) {
            (_, Some(name)) => Ok(name),
            ([package], None) => Err(Error::new(Code::InvalidArgument, format!("{package} has several programs, {}: name the one to run with --bin NAME", programs_of(&self.w, &crates).join(", ")))),
            _ => self.picked_one(pick, "a run"),
        }
    }

    /// The crates picked, by name, dependencies first.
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

/// The names by which these programs are asked for.
fn programs_of(w: &Workspace, crates: &[String]) -> Vec<String> {
    crates.iter().filter_map(|n| w.by_name(n)).map(|m| m.program().to_string()).collect()
}

/// The crates picked, by name, dependencies first, for a command that holds no project: of an unrolled workspace, the programs of each package picked,
/// or the one that is named.
pub(crate) fn picked(place: &Place, w: &Workspace, pick: &Pick) -> Result<Vec<String>> {
    let (of, name) = match pick {
        Pick::Bin(of, name) => (&**of, Some(name.as_str())),
        _ => (pick, None),
    };
    let packages = picked_packages(place, w, of)?;
    let crates: Vec<String> = packages.iter().flat_map(|package| w.crates_of(package)).collect();
    let crates: Vec<String> = crates.iter().filter(|n| name.is_none() || w.by_name(n).is_some_and(|m| m.manifest.kind == "bin")).cloned().collect();
    let programs = programs_of(w, &crates);
    chosen(&programs, name).map(|names| crates.iter().zip(&programs).filter(|(_, program)| names.contains(program)).map(|(n, _)| n.clone()).collect()).ok_or_else(|| {
        let name = name.unwrap_or_default();
        let there = if programs.is_empty() { "there is no program".into() } else { format!("there are {}", programs.join(", ")) };
        Error::new(Code::InvalidArgument, format!("{} has no program {name}: {there}", packages.join(", "))).with("bin", name)
    })
}

/// The packages picked, by name, dependencies first.
fn picked_packages(place: &Place, w: &Workspace, pick: &Pick) -> Result<Vec<String>> {
    let packages = || w.order.iter().filter(|n| w.by_name(n).is_some_and(|m| !m.is_bin())).cloned().collect::<Vec<_>>();
    if *pick != Pick::Here && !w.listed {
        return Err(Error::new(Code::InvalidArgument, format!("--member and --all choose among the members of a workspace, and no {WORKSPACE_FILE} is here or above")));
    }
    match pick {
        Pick::Here if place.here.is_some() => Ok(vec![here(place, w)?.manifest.name.clone()]),
        Pick::Bin(of, _) => picked_packages(place, w, of),
        Pick::Here | Pick::All => Ok(packages()),
        Pick::Member(name) if packages().contains(name) => Ok(vec![name.clone()]),
        Pick::Member(name) => {
            let mut names = packages();
            names.sort();
            Err(Error::new(Code::InvalidArgument, format!("the workspace has no member {name}: its members are {}", names.join(", "))).with("member", name))
        }
    }
}

/// The one member picked, for a command that takes one.
pub(crate) fn picked_one(place: &Place, w: &Workspace, pick: &Pick, what: &str) -> Result<String> {
    match &picked(place, w, pick)?[..] {
        [name] => Ok(name.clone()),
        names if picked_packages(place, w, pick)?.len() == 1 => Err(Error::new(Code::InvalidArgument, format!("{what} takes one program: name one with --bin NAME, of {}", programs_of(w, names).join(", ")))),
        _ => Err(Error::new(Code::InvalidArgument, format!("{what} takes one member: run it in the member's folder, or name it with --member NAME"))),
    }
}
