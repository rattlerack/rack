//! The sources that the names of a project lead to: its own as the editor has them, its locked cans' and the library's of its
//! toolchain. They are read as they lie on this machine: no check runs for it, and the network is never asked.
//!
//! A can's files are laid out in the project's home, read-only, for the editor to open: rack has them in archives otherwise. Those of the
//! library are the toolchain's own, each checked against its digest.

use std::collections::{BTreeMap, HashMap};
use std::fs;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::SystemTime;

use rack_project::Homes;
use rack_project::folders::is_folder;
use rack_schema::{Lock, LockedCan};
use rack_source::{Known, Led, Library, Stand, World};
use rack_transport::Cas;

use crate::lies::Lies;
use crate::goals::{Member, Texts};
use crate::typing::program::PROGRAM;

/// Where the locked cans' files are for the editor to open, in the project's home.
pub const CANS: &str = "editor/cans";
/// The same, in the folder there that is the editor's.
const CANS_THERE: &str = "cans";
/// What the folder starts with in which a can is laid out before it gets its name.
const NEW: &str = ".new-";
/// How many cans this process has begun to lay out.
static LAID_OUT: AtomicU64 = AtomicU64::new(0);
const LIBRARY: &str = "rattle/library";
/// The library's crates that a program names. It has more, which these are made of.
const NAMED: [&str; 2] = ["core", "std"];

/// Where rack keeps what it has fetched and installed.
pub struct Stores {
    /// The archives of the cans.
    pub cache: Cas,
    /// The installed toolchains, each a folder of its name.
    pub toolchains: PathBuf,
    /// What it makes for each project.
    pub homes: Homes,
}

/// Whether a file is a can's or the toolchain's, or another that rack laid out: it is no project's own.
pub fn is_laid_out(file: &Path, stores: &Stores) -> bool {
    file.starts_with(&stores.toolchains) || file.starts_with(&stores.homes.projects)
}

/// The project that a can's file was laid out for, by its top. Where it is one of the `known`, it is called as it is there: an
/// editor may have opened it through a link.
pub fn laid_out_for<'a>(file: &Path, stores: &Stores, mut known: impl Iterator<Item = &'a PathBuf>) -> Option<PathBuf> {
    let (project, rest) = stores.homes.whose(file)?;
    rest.starts_with(CANS).then(|| known.find(|top| top.canonicalize().is_ok_and(|real| real == project)).cloned().unwrap_or(project))
}

/// The toolchain that a file is of, by its name.
pub fn toolchain_of(file: &Path, stores: &Stores) -> Option<String> {
    Some(file.strip_prefix(&stores.toolchains).ok()?.components().next()?.as_os_str().to_str()?.to_string())
}

/// The library of a toolchain: its crates and what each is called.
type Shelf = Rc<Vec<(String, Rc<Known>)>>;

/// What was read of the toolchains, by their ids: projects share it.
#[derive(Default)]
pub struct Libraries {
    shelves: HashMap<String, Shelf>,
    /// Whether each has the program that tells types.
    tells_types: HashMap<String, bool>,
}

impl Libraries {
    fn get(&mut self, id: &str, stores: &Stores) -> Result<Shelf, String> {
        if let Some(known) = self.shelves.get(id) {
            return Ok(known.clone());
        }
        let read = Rc::new(library(id, &stores.toolchains.join(id))?);
        self.shelves.insert(id.into(), read.clone());
        Ok(read)
    }

    /// Whether a toolchain is installed whose inventory has no program that tells types. Of one that cannot be read nothing is known.
    pub fn lacks_types(&mut self, id: &str, stores: &Stores) -> bool {
        if let Some(tells) = self.tells_types.get(id) {
            return !tells;
        }
        let Ok(inventory) = inventory(&stores.toolchains.join(id)) else { return false };
        let tells = inventory.contains_key(PROGRAM);
        self.tells_types.insert(id.into(), tells);
        !tells
    }
}

/// The files of a toolchain, with their digests, as it was installed.
fn inventory(dir: &Path) -> Result<rack_toolchain::Inventory, String> {
    let data = fs::read(dir.join(rack_schema::TOOLCHAIN_INVENTORY_NAME)).map_err(|_| format!("no toolchain is installed in {}", dir.display()))?;
    rack_toolchain::parse_inventory(&data).map_err(|e| e.to_string())
}

/// Reads the library's crates in a toolchain's folder.
fn library(id: &str, dir: &Path) -> Result<Vec<(String, Rc<Known>)>, String> {
    let damaged = |file: &str| rack_toolchain::damaged(id, format!("its {file} is not as it was installed")).to_string();
    let inventory = inventory(dir)?;
    let mut crates: BTreeMap<&str, BTreeMap<String, String>> = BTreeMap::new();
    for (path, digest) in &inventory {
        let Some((name, file)) = path.strip_prefix(LIBRARY).and_then(|p| p.strip_prefix('/')).and_then(|p| p.split_once('/')) else { continue };
        if !file.starts_with("src/") || !(file.ends_with(".rt") || file.ends_with(".rs")) {
            continue;
        }
        let data = fs::read(dir.join(path)).map_err(|_| damaged(path))?;
        if rack_project::sha256(&data) != *digest {
            return Err(damaged(path));
        }
        crates.entry(name).or_default().insert(file.into(), String::from_utf8(data).map_err(|_| damaged(path))?);
    }
    let mut out = Vec::new();
    for (name, files) in crates.into_iter().filter(|(_, f)| ["src/lib.rt", "src/lib.rs"].iter().any(|root| f.contains_key(*root))) {
        out.push((name.to_string(), Rc::new(Known::read(name, files, false).map_err(|e| format!("{name} of the library: {}", e.why))?)));
    }
    Ok(out)
}

/// The files of a can's `src`, by path from its folder.
fn texts(dir: &Path) -> BTreeMap<String, String> {
    fn walk(at: &Path, path: &str, out: &mut BTreeMap<String, String>) {
        for e in fs::read_dir(at).into_iter().flatten().flatten() {
            let Ok(name) = e.file_name().into_string() else { continue };
            let path = format!("{path}/{name}");
            if e.file_type().is_ok_and(|t| t.is_dir()) {
                walk(&e.path(), &path, out);
            } else if let Ok(text) = fs::read_to_string(e.path()) {
                out.insert(path, text);
            }
        }
    }
    let mut out = BTreeMap::new();
    walk(&dir.join("src"), "src", &mut out);
    out
}

/// The name of a can's folder in [`CANS`].
fn folder(can: &LockedCan) -> String {
    format!("{}-{}-{}", can.name, can.version, can.archive_sha256.get(..12).unwrap_or(&can.archive_sha256))
}

/// Lays a can's files out from its archive, which is checked against its digest, and reads them. Another server may do the same at the same time, so
/// they get their place at once and whole.
fn lay_out(all: &Path, can: &LockedCan, cache: &Cas) -> Result<BTreeMap<String, String>, String> {
    let key = format!("{}@{}", can.name, can.version);
    let size = fs::metadata(cache.path(&can.archive_sha256)).map_err(|_| format!("{key} is not in the cache: run `rack fetch`"))?.len();
    let archive = cache.open(&can.archive_sha256, size).map_err(|e| format!("{key}: {e}"))?;
    let (place, new) = (all.join(folder(can)), all.join(format!("{NEW}{}-{}", std::process::id(), LAID_OUT.fetch_add(1, Ordering::Relaxed))));
    let cannot = |e: &dyn std::fmt::Display| format!("cannot lay out {key} in {}: {e}", all.display());
    let read = (|| {
        rack_project::remove_tree(&new).map_err(|e| cannot(&e))?;
        rack_transport::extract_unsynced(archive, &new, rack_transport::CAN_LIMITS, &format!("{}-{}", can.name, can.version)).map_err(|e| cannot(&e))?;
        let read = texts(&new);
        if is_folder(&place) && texts(&place) == read {
            return Ok(read);
        }
        rack_toolchain::make_read_only(&new).map_err(|e| cannot(&e))?;
        rack_project::remove_tree(&place).map_err(|e| cannot(&e))?;
        match fs::rename(&new, &place) {
            // Another server was sooner.
            Err(_) if texts(&place) == read => Ok(read),
            moved => moved.map(|()| read).map_err(|e| cannot(&e)),
        }
    })();
    let removed = rack_project::remove_tree(&new);
    read.and_then(|r| removed.map(|()| r).map_err(|e| cannot(&e)))
}

/// Removes the files of cans that the lock does not name, and what a server that was killed left half laid out.
fn clear(all: &Path, cans: &[LockedCan]) {
    for e in fs::read_dir(all).into_iter().flatten().flatten() {
        let name = e.file_name().to_string_lossy().into_owned();
        let kept = match name.strip_prefix(NEW) {
            // SAFETY: signal 0 is sent to no process; it only asks whether one is there.
            Some(rest) => rest.split('-').next().and_then(|p| p.parse::<libc::pid_t>().ok()).is_some_and(|p| unsafe { libc::kill(p, 0) } == 0),
            None => cans.iter().any(|c| folder(c) == name),
        };
        if !kept {
            let _ = rack_project::remove_tree(&e.path());
        }
    }
}

type Stamp = Option<(SystemTime, u64)>;

fn stamp(path: &Path) -> Stamp {
    fs::metadata(path).ok().and_then(|m| Some((m.modified().ok()?, m.len())))
}

/// A crate of the project, with the texts it was read from.
struct Own {
    member: Member,
    texts: Texts,
    known: Option<Rc<Known>>,
}

/// What the names of a project lead to.
pub struct Names {
    world: World,
    /// Where each crate lies and what it is called, by its place in the world.
    places: Vec<(Lies, String, Whose)>,
    own: Vec<Own>,
    cans: HashMap<String, Rc<Known>>,
    /// The files that decide what is read, as they were then.
    looked: Vec<(PathBuf, Stamp)>,
    /// Keeps the cans' files from being cleared while an editor may have them open.
    _open: Option<rack_project::Lock>,
    /// What could not be read, and why.
    pub missing: Vec<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Whose {
    Own,
    Can,
    Library,
}

/// A member's sources among the texts.
fn sources(m: &Member, texts: &Texts) -> Texts {
    texts.iter().filter(|(p, _)| m.lies.is_source(p)).map(|(p, t)| (p.clone(), t.clone())).collect()
}

impl Names {
    /// Whether the lock, its cans and the toolchain are as they were read.
    pub fn are_current(&self) -> bool {
        self.looked.iter().all(|(p, was)| stamp(p) == *was)
    }

    /// Whether these are still what the project at hand has.
    pub fn are_of(&self, members: &[Member], texts: &Texts) -> bool {
        self.are_current() && self.own.len() == members.len() && self.own.iter().zip(members).all(|(o, m)| o.member == *m && o.texts == sources(m, texts))
    }

    /// Reads what the members of the project at `top` may name, but nothing again that did not change since `before`.
    pub fn read(top: &Path, members: Vec<Member>, texts: &Texts, stores: &Stores, libraries: &mut Libraries, before: Option<Names>) -> Names {
        let lock_file = top.join(rack_project::LOCK_FILE);
        let mut looked = vec![(lock_file.clone(), stamp(&lock_file))];
        let mut missing = Vec::new();
        let lock: Option<Lock> = rack_project::read_lock(top).unwrap_or_else(|e| {
            missing.push(e.to_string());
            None
        }).map(|(l, _)| l);
        let toolchain = lock.as_ref().map(|l| l.toolchain_id.clone()).or_else(|| members.first().map(|m| m.toolchain.clone()));
        let cans = lock.map(|l| l.cans).unwrap_or_default();
        let (kept_own, kept_cans) = before.map_or_else(Default::default, |b| (b.own, b.cans));
        let mut known_cans = HashMap::new();
        // Nothing is made for a project that has no cans, but what it had is cleared.
        let made = stores.homes.of(top).and_then(|home| {
            if cans.is_empty() && !home.at(CANS).exists() {
                return Ok(None);
            }
            let (editor, open) = home.open_editor()?;
            let all = editor.join(CANS_THERE);
            rack_project::ensure_private_dir(&all).map(|()| Some((all, open)))
        });
        let (all, open) = made.unwrap_or_else(|e| {
            missing.push(e.to_string());
            None
        }).unzip();
        for can in &cans {
            let archive = stores.cache.path(&can.archive_sha256);
            looked.push((archive.clone(), stamp(&archive)));
            let Some(all) = &all else { continue };
            let kept = kept_cans.get(&can.archive_sha256).filter(|_| is_folder(&all.join(folder(can)))).cloned();
            let read = kept.map_or_else(|| lay_out(all, can, &stores.cache).and_then(|files| Known::read(&can.name, files, false).map(Rc::new).map_err(|e| format!("{}@{} does not read: {}:{}: {}", can.name, can.version, e.place.file, e.place.line, e.why))), Ok);
            match read {
                Ok(known) => drop(known_cans.insert(can.archive_sha256.clone(), known)),
                Err(why) => missing.push(why),
            }
        }
        if let Some(all) = &all {
            clear(all, &cans);
        }
        let own = members.into_iter().map(|member| {
            let texts = sources(&member, texts);
            let known = kept_own.iter().find(|o| o.member == member && o.texts == texts).map(|o| o.known.clone());
            let known = known.unwrap_or_else(|| {
                let files = texts.iter().filter_map(|(p, t)| Some((member.lies.holds(p)?, t.to_string()))).collect();
                let read = Known::read(&member.name, files, member.program);
                read.map_err(|e| missing.push(format!("{} cannot be read: {}", member.name, e.why))).ok().map(Rc::new)
            });
            Own { member, texts, known }
        });
        let own = own.collect();
        let mut names = Names::joined(&all.unwrap_or_default(), toolchain, stores, libraries, own, &cans, known_cans, looked, missing);
        names._open = open;
        names
    }

    /// Those of a toolchain's library alone.
    pub fn of_library(id: &str, stores: &Stores, libraries: &mut Libraries) -> Names {
        Names::joined(Path::new(""), Some(id.into()), stores, libraries, vec![], &[], HashMap::new(), vec![], vec![])
    }

    #[allow(clippy::too_many_arguments)]
    fn joined(laid_out: &Path, toolchain: Option<String>, stores: &Stores, libraries: &mut Libraries, own: Vec<Own>, cans: &[LockedCan], known_cans: HashMap<String, Rc<Known>>, mut looked: Vec<(PathBuf, Stamp)>, mut missing: Vec<String>) -> Names {
        let dir = toolchain.as_ref().map(|id| stores.toolchains.join(id)).unwrap_or_default();
        let inventory = dir.join(rack_schema::TOOLCHAIN_INVENTORY_NAME);
        looked.push((inventory.clone(), stamp(&inventory)));
        let shelf = match &toolchain {
            Some(id) => libraries.get(id, stores).unwrap_or_else(|why| {
                missing.push(why);
                Shelf::default()
            }),
            None => Shelf::default(),
        };
        let mut places = Vec::new();
        let mut index: HashMap<String, Option<usize>> = HashMap::new();
        for (n, (name, _)) in shelf.iter().enumerate() {
            index.insert(name.clone(), Some(n));
            places.push((Lies::alone(dir.join(LIBRARY).join(name)), format!("Rattle {}", toolchain.as_deref().unwrap_or("")), Whose::Library));
        }
        let of = |name: &str| index.get(name).copied().flatten();
        let as_seen = |std| of("core").map(|core| Library { core, std });
        let mut all: Vec<_> = shelf.iter().map(|(name, known)| (known.clone(), index.clone(), as_seen(of("std").filter(|_| name == "std")))).collect();

        // The cans and the members, whose places come after the library's.
        let mut others: Vec<(String, Rc<Known>, Vec<String>)> = Vec::new();
        for can in cans {
            if let Some(known) = known_cans.get(&can.archive_sha256) {
                others.push((can.name.clone(), known.clone(), can.dependencies.keys().cloned().collect()));
                places.push((Lies::alone(laid_out.join(folder(can))), format!("{} {}", can.name, can.version), Whose::Can));
            }
        }
        for o in &own {
            if let Some(known) = &o.known {
                others.push((o.member.name.clone(), known.clone(), o.member.dependencies.clone()));
                places.push((o.member.lies.clone(), format!("{} {}", o.member.name, o.member.version), Whose::Own));
            }
        }
        let first = shelf.len();
        let by_name: HashMap<&str, usize> = others.iter().enumerate().map(|(n, (name, ..))| (name.as_str(), first + n)).collect();
        for (_, known, dependencies) in &others {
            // One that is not there is known to be missing.
            let library = NAMED.iter().map(|n| (n.to_string(), of(n)));
            let uses = library.chain(dependencies.iter().map(|d| (d.clone(), by_name.get(d.as_str()).copied()))).collect();
            all.push((known.clone(), uses, as_seen(of("std"))));
        }
        Names { world: World::new(all), places, own, cans: known_cans, looked, _open: None, missing }
    }

    /// What the name at a byte of a file leads to, when the source settles it. `text` is the file as the editor has it: another than was read has no answer.
    pub fn at(&self, file: &Path, text: &str, byte: usize) -> Option<Led> {
        let (k, path) = self.place_of(file, text)?;
        self.world.at(k, &path, byte)
    }

    /// The names that surely can stand at a byte of a file, or the macros among them, by the source alone.
    pub fn standing_at(&self, file: &Path, text: &str, byte: usize, only_macros: bool) -> Option<Stand> {
        let (k, path) = self.place_of(file, text)?;
        self.world.names_at(k, &path, byte, only_macros)
    }

    /// The crate of a file and its path there, if this is the text that was read.
    fn place_of(&self, file: &Path, text: &str) -> Option<(usize, String)> {
        let (k, path) = self.places.iter().enumerate().filter_map(|(k, (lies, ..))| Some((k, lies.dir.components().count(), lies.holds(file)?))).max_by_key(|(_, depth, _)| *depth).map(|(k, _, path)| (k, path))?;
        (self.world.known(k).file(&path)? == text).then_some((k, path))
    }

    pub fn world(&self) -> &World {
        &self.world
    }

    /// The crate that has a name, by its place in the world.
    pub fn named(&self, name: &str) -> Option<usize> {
        let mut all = (0..self.places.len()).filter(|k| self.world.known(*k).name == name);
        all.next().filter(|_| all.next().is_none())
    }

    /// Where a crate lies, its name and version, and whose it is.
    pub fn place(&self, led: Led) -> (&Lies, &str, Whose) {
        let (lies, name, whose) = &self.places[led.known];
        (lies, name, *whose)
    }
}
