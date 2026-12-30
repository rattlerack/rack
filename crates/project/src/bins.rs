//! The programs of a package: `src/main.rt`, and each of `src/bin`, a crate of its own with its own specifications and proofs.
//! [`decide_bins`], [`chosen`] and [`started`] follow the Lean model in formal/RackFormal/Bins.lean, whose programs, chosen and started
//! they are; tests/model checks them against each other, and a defect is fixed in the model first.
//!
//! A build has each program of `src/bin` as a member beside its package ([`crate::Workspace::unrolled`]), laid out as a package of one
//! program is. rack.toml, rack.lock and the generated files stay the package's alone.

use std::collections::BTreeMap;
use std::fs;
use std::io;
use std::path::Path;

use rack_failure::{Code, Error, Result};

use crate::source::{Files, within};
use crate::workspace::member_path;

/// Where the programs of a package lie beside `src/main.rt`.
pub const BINS: &str = "src/bin";

/// The folders of a program of `src/bin` that are its specifications and proofs, and no module of it.
pub(crate) const PROOF_FOLDERS: [&str; 3] = ["specs", "proofs", "lemmas"];

/// What `src/bin` holds under one name.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Bin {
    /// The name of its crate: that of the file or folder, with an underscore for each hyphen. So two that would be one crate are one here, with two roots.
    pub name: String,
    /// The files that would be its root, from the package's folder: `src/bin/NAME.rt` and `src/bin/NAME/main.rt`, and those with `.rs`.
    pub roots: Vec<String>,
    /// What has the name and no root in it, from the package's folder: a folder, with a slash at its end, whose files would be no program's, or a file
    /// of another kind.
    pub rootless: Vec<String>,
}

/// Why a package has no programs to build.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BinsRefusal {
    None,
    /// The specifications and proofs at the package's top are no program's.
    Nobodys,
    NoRoot(String),
    TwoRoots(String),
    /// It has the package's name, whose program is `src/main.rt`.
    Packages(String),
    /// Another crate of the build has the name.
    Taken(String),
}

/// The names of a package's programs, its own first. `main` says that it has `src/main.rt`, and `proves` that it has specifications or proofs at
/// its top; `others` are the other crates of the build.
pub fn decide_bins(package: &str, main: bool, proves: bool, bins: &[Bin], others: &[&str]) -> std::result::Result<Vec<String>, BinsRefusal> {
    for b in bins {
        let name = || b.name.clone();
        match b.roots.len() {
            _ if !b.rootless.is_empty() => return Err(BinsRefusal::NoRoot(name())),
            0 => return Err(BinsRefusal::NoRoot(name())),
            1 => {}
            _ => return Err(BinsRefusal::TwoRoots(name())),
        }
        if b.name == package {
            return Err(BinsRefusal::Packages(name()));
        }
        if others.contains(&b.name.as_str()) {
            return Err(BinsRefusal::Taken(name()));
        }
    }
    let names = bins.iter().map(|b| b.name.clone());
    if main {
        return Ok([package.to_string()].into_iter().chain(names).collect());
    }
    if bins.is_empty() {
        return Err(BinsRefusal::None);
    }
    if proves {
        return Err(BinsRefusal::Nobodys);
    }
    Ok(names.collect())
}

/// Those of a package's programs that a command is for: the one that it names, or all. `None` where there is none of that name.
pub fn chosen(programs: &[String], asked: Option<&str>) -> Option<Vec<String>> {
    match asked {
        None => Some(programs.to_vec()),
        Some(name) => programs.iter().find(|p| *p == name).map(|p| vec![p.clone()]),
    }
}

/// The program that is run: the one named, or the only one.
pub fn started(programs: &[String], asked: Option<&str>) -> Option<String> {
    match &chosen(programs, asked)?[..] {
        [name] => Some(name.clone()),
        _ => None,
    }
}

fn cannot_read(path: &Path) -> impl Fn(io::Error) -> Error {
    let shown = path.display().to_string();
    move |e| Error::wrap(Code::Io, e, format!("cannot read {shown}"))
}

/// What `src/bin` of the package in this folder holds, by name.
pub(crate) fn read_bins(top: Files, folder: &str) -> Result<Vec<Bin>> {
    const ROOTS: [&str; 2] = ["main.rt", "main.rs"];
    enum Kind {
        File,
        /// With the roots in it.
        Folder(Vec<&'static str>),
        /// A link, or what else is no file: no program, whatever its name is.
        Other,
    }
    let mut entries: BTreeMap<String, Kind> = BTreeMap::new();
    match top {
        Files::Held(files) => {
            for (path, _) in within(files, &member_path(folder, BINS)) {
                match path.split_once('/') {
                    None => drop(entries.insert(path.into(), Kind::File)),
                    Some((name, rest)) => {
                        if let Kind::Folder(roots) = entries.entry(name.into()).or_insert(Kind::Folder(vec![])) {
                            roots.extend(ROOTS.into_iter().filter(|root| *root == rest));
                        }
                    }
                }
            }
        }
        Files::Folder(top) => {
            let at = top.join(folder).join(BINS);
            let found = match fs::read_dir(&at) {
                Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(vec![]),
                found => found.and_then(|d| d.collect::<io::Result<Vec<_>>>()).map_err(cannot_read(&at))?,
            };
            for e in found {
                let file = e.file_name().into_string().map_err(|name| Error::new(Code::Io, format!("{BINS}/{} has a name that is not UTF-8", name.to_string_lossy())))?;
                let kind = e.file_type().map_err(cannot_read(&e.path()))?;
                let is_there = |root: &&str| fs::symlink_metadata(e.path().join(root)).is_ok_and(|m| m.is_file());
                let kind = if kind.is_dir() { Kind::Folder(ROOTS.into_iter().filter(is_there).collect()) } else if kind.is_file() { Kind::File } else { Kind::Other };
                entries.insert(file, kind);
            }
        }
    }
    let mut bins: Vec<Bin> = vec![];
    for (entry, kind) in entries {
        let at = format!("{BINS}/{entry}");
        let source = entry.strip_suffix(".rt").or_else(|| entry.strip_suffix(".rs"));
        let (own, roots, rootless) = match (kind, source) {
            (Kind::Folder(roots), _) if !roots.is_empty() => (entry.as_str(), roots.iter().map(|root| format!("{at}/{root}")).collect(), vec![]),
            (Kind::Folder(_), _) => (entry.as_str(), vec![], vec![format!("{at}/")]),
            (Kind::File, Some(name)) => (name, vec![at], vec![]),
            (Kind::File | Kind::Other, _) => (entry.as_str(), vec![], vec![at]),
        };
        let name = own.replace('-', "_");
        match bins.iter_mut().find(|b| b.name == name) {
            Some(b) => {
                b.roots.extend(roots);
                b.rootless.extend(rootless);
            }
            None => bins.push(Bin { name, roots, rootless }),
        }
    }
    for b in &mut bins {
        b.roots.sort();
        b.rootless.sort();
    }
    bins.sort_by(|a, b| a.name.cmp(&b.name));
    Ok(bins)
}

/// The name of the program with this root: that of its file in `src/bin`, or of its folder there.
pub(crate) fn named_by(root: &str) -> &str {
    let own = root.rfind(&format!("{BINS}/")).map_or(root, |at| &root[at + BINS.len() + 1..]);
    own.split_once('/').or_else(|| own.rsplit_once('.')).map_or(own, |(name, _)| name)
}

/// Why the package `name` in `folder` has no programs to build, for its author.
pub(crate) fn refused(why: BinsRefusal, name: &str, file: &dyn Fn(&str) -> String, bins: &[Bin]) -> Error {
    let of = |bin: &str| bins.iter().find(|b| b.name == bin).map(|b| b.roots.iter().map(|r| file(r)).collect::<Vec<_>>()).unwrap_or_default();
    let (at, msg) = match &why {
        BinsRefusal::None => (file("src/main.rt"), format!("{name} is a program, and has neither {} nor a program in {}", file("src/main.rt"), file(BINS))),
        BinsRefusal::Nobodys => (
            file("src/main.rt"),
            format!("{name} has specs/, proofs/ or lemmas/ at its top, which are those of {}, and there is none: move them to the folder of the program that they are for, such as {}", file("src/main.rt"), file(&format!("{BINS}/{}/specs/", named_by(&bins[0].roots[0])))),
        ),
        BinsRefusal::NoRoot(bin) => {
            let stray = &bins.iter().find(|b| b.name == *bin).expect("what is refused is there").rootless[0];
            match of(bin).first().filter(|_| stray.ends_with('/')) {
                Some(root) => {
                    let ending = root.rsplit('.').next().unwrap_or_default();
                    (root.clone(), format!("nothing in {0} is part of the program {1}, which is the one file {root}: to give it specifications, proofs or modules of its own, move that file to {0}main.{ending}", file(stray), named_by(root)))
                }
                None => {
                    let stray = file(stray.trim_end_matches('/'));
                    (stray.clone(), format!("{stray} is no program: one is {} or {}", file(&format!("{BINS}/NAME.rt")), file(&format!("{BINS}/NAME/main.rt"))))
                }
            }
        }
        BinsRefusal::TwoRoots(bin) => (of(bin)[0].clone(), format!("the program {bin} has more than one root, {}: keep one", of(bin).join(" and "))),
        BinsRefusal::Packages(bin) => (of(bin)[0].clone(), format!("{} has the name of its package, whose program is {}: move it there, or give it another name", of(bin)[0], file("src/main.rt"))),
        BinsRefusal::Taken(bin) => (of(bin)[0].clone(), format!("{} has the name of another crate of the build, {bin}: give it another name", of(bin)[0])),
    };
    Error::new(Code::InvalidManifest, msg).with("file", at)
}
