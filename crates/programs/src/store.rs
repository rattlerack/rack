//! The installed programs on disk (specification section 7.6): `programs/NAME/VERSION/` with the program's files, beside
//! it `VERSION.json`, which says what they were built from, and `bin/NAME`, a link into that folder. The link alone says
//! which version is installed, so that putting it in place is one step, before which a crash leaves the version that was
//! there and after which the new one. A package without a file of its own name has a link for each of its programs: a crash between two leaves
//! both versions, and what is installed is then not whole. A folder that no link leads to is removed once nothing runs from it.

use std::collections::BTreeMap;
use std::fs;
use std::io;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::time::Duration;

use rack_failure::{Code, Error, Result};
use rack_project::{Lock, TEMP_PREFIX, Wait};
use rack_schema::Version;
use rack_toolchain::Dirs;
use serde::{Deserialize, Serialize};

use crate::decide::{At, Folder, Used, goes, used};
use crate::running::{Processes, processes};

/// The bound on a record.
const LIMIT: u64 = 16 << 20;

/// A can that a program was built from.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RecordedCan {
    pub name: String,
    pub version: String,
}

/// What an installed version was built from, and what is there of it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Record {
    pub schema: u32,
    pub name: String,
    pub version: String,
    pub toolchain: String,
    /// The can's archive, for a program from the registry.
    pub archive_sha256: Option<String>,
    /// The project's folder, for one that --path named.
    pub project: Option<String>,
    /// The one program of that project that --bin named.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bin: Option<String>,
    /// It was installed with --verify.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub verify: bool,
    pub cans: Vec<RecordedCan>,
    /// The SHA-256 of each file, by its path in the folder.
    pub files: BTreeMap<String, String>,
    /// Those of them that can be started. A program of one file has none on record: it is that file.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub executables: Vec<String>,
    /// Those of these that are not Rattle's, of which nothing is proved.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub foreign: Vec<String>,
    /// Its commands, where they are others than the one of its name.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub commands: Vec<String>,
    /// Every proof was checked on this computer, for this very build.
    pub proved: bool,
    /// The cans whose proofs were no part of the build: with any, the program is not proved as a whole.
    pub not_proved: Vec<RecordedCan>,
    /// When it was installed, as rack writes times.
    pub installed_at: String,
}

impl Record {
    /// Its commands, by name.
    pub fn commands(&self) -> Vec<String> {
        if self.commands.is_empty() { vec![self.name.clone()] } else { self.commands.clone() }
    }

    /// Whether the file `rel` of it can be started.
    fn starts(&self, rel: &String) -> bool {
        self.files.len() == 1 || self.executables.contains(rel)
    }
}

/// A file to install, which is read when it is staged.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct File {
    pub from: PathBuf,
    pub executable: bool,
}

/// A file that is staged.
#[derive(Debug, Clone, PartialEq, Eq)]
struct StagedFile {
    size: u64,
    sha256: String,
    executable: bool,
}

/// The files of a version that is to be installed, in a folder of their own on the disk, so that what they were made in can go before they are put
/// in place. Those that are not put in place are removed with this.
#[derive(Debug)]
pub struct Staged {
    dir: PathBuf,
    /// Everybody may read them, whatever the umask is.
    shared: bool,
    files: BTreeMap<String, StagedFile>,
}

impl Staged {
    /// None yet, in the folder `dir`, which is made anew.
    fn empty(dir: PathBuf, shared: bool) -> Result<Staged> {
        rack_project::remove_tree(&dir).map_err(io_err("cannot replace", &dir))?;
        Ok(Staged { dir, shared, files: BTreeMap::new() })
    }

    /// These files, copied to the folder `dir` of this user's own, which is made anew.
    pub fn aside(dir: PathBuf, files: &BTreeMap<String, File>) -> Result<Staged> {
        Staged::empty(dir, false)?.with(files)
    }

    fn with(mut self, files: &BTreeMap<String, File>) -> Result<Staged> {
        for (rel, file) in files {
            self.add(rel, &mut fs::File::open(&file.from).map_err(io_err("cannot read", &file.from))?, file.executable)?;
        }
        Ok(self)
    }

    /// Adds a file with all that `from` gives, of which only a part is in memory at a time, and returns its size. Its path was found to stay in the
    /// folder.
    pub fn add(&mut self, rel: &str, from: &mut dyn io::Read, executable: bool) -> Result<u64> {
        let to = self.dir.join(rel);
        let parent = to.parent().expect("a file lies in a folder");
        if self.shared { rack_project::make_shared_dir(parent)? } else { fs::create_dir_all(parent).map_err(io_err("cannot make", parent))? }
        let (size, sha256) = rack_project::copy_file_atomic(&to, from, if executable { 0o755 } else { 0o644 })?;
        self.files.insert(rel.into(), StagedFile { size, sha256, executable });
        Ok(size)
    }

    /// Where each of them is, by its path in the folder, and its size.
    pub fn files(&self) -> BTreeMap<String, (File, u64)> {
        self.files.iter().map(|(rel, f)| (rel.clone(), (File { from: self.dir.join(rel), executable: f.executable }, f.size))).collect()
    }
}

impl Drop for Staged {
    fn drop(&mut self) {
        // One that was put in place is there no more. What cannot be removed goes with the next install.
        let _ = rack_project::remove_tree(&self.dir);
        // The program's own, where nothing else is in it.
        let _ = self.dir.parent().map(fs::remove_dir);
    }
}

/// The version of a program that its command leads to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Installed {
    /// The name of its folder: its version, or, where a version was built again, that with a number.
    pub folder: String,
    /// None where it cannot be read.
    pub record: Option<Record>,
}

/// What is there of a program.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Program {
    pub name: String,
    /// What is where its command goes.
    pub at: At,
    pub installed: Option<Installed>,
    /// The commands that are there, each with the folder that it leads to: but for a crash, that of the version installed.
    pub links: BTreeMap<String, String>,
    /// Every folder of its versions.
    pub folders: Vec<String>,
}

/// What an uninstall did.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Removed {
    /// The version that was installed, where that can be told.
    pub version: Option<String>,
    /// A program still runs from its folder, which goes with the next install or uninstall.
    pub runs: bool,
    /// The same, but that one runs cannot be told, and so may not be so.
    pub untold: bool,
    /// The file where its command would be, which is not rack's and stays.
    pub other: Option<PathBuf>,
}

/// Where programs are installed.
#[derive(Debug, Clone)]
struct Place {
    programs: PathBuf,
    /// The folder of the commands.
    bin: PathBuf,
    locks: PathBuf,
    /// It is the whole computer's: root's to write, and everybody's to read. Else it is one user's, and nobody else's.
    system: bool,
}

/// The programs of one user, or of the whole computer.
#[derive(Debug, Clone)]
pub struct Programs {
    place: Place,
    pub(crate) processes: fn() -> io::Result<Processes>,
}

fn io_err(what: &str, path: &Path) -> impl FnOnce(io::Error) -> Error {
    let what = format!("{what} {}", path.display());
    move |e| Error::wrap(Code::Io, e, what)
}

/// The names in a folder, sorted, or none where it is not there.
fn names(dir: &Path) -> Result<Vec<String>> {
    let entries = match fs::read_dir(dir) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(vec![]),
        entries => entries.and_then(|d| d.collect::<io::Result<Vec<_>>>()).map_err(io_err("cannot read", dir))?,
    };
    let mut names: Vec<String> = entries.iter().map(|e| e.file_name().to_string_lossy().into_owned()).collect();
    names.sort();
    Ok(names)
}

/// The path of every file and link below a folder, but for what a Mac's Finder leaves in one that it shows; none where it cannot be read.
fn files_in(dir: &Path) -> Option<Vec<String>> {
    let mut found = vec![];
    for e in fs::read_dir(dir).ok()? {
        let e = e.ok()?;
        let name = e.file_name().into_string().ok()?;
        if e.file_type().ok()?.is_dir() {
            found.extend(files_in(&e.path())?.into_iter().map(|rel| format!("{name}/{rel}")));
        } else if name != ".DS_Store" {
            found.push(name);
        }
    }
    Some(found)
}

impl Programs {
    pub fn new(dirs: &Dirs) -> Programs {
        Programs { place: Place { programs: dirs.programs(), bin: dirs.bin(), locks: dirs.locks(), system: false }, processes }
    }

    /// The programs of the whole computer, whose files lie below `root`: in opt/rattlerack, with their commands in usr/local/bin.
    pub fn system(root: &Path) -> Programs {
        let own = root.join("opt/rattlerack");
        Programs { place: Place { programs: own.join("programs"), bin: root.join("usr/local/bin"), locks: own.join("locks"), system: true }, processes }
    }

    /// Whether anything is there of the program `name`.
    pub fn is_there(&self, name: &str) -> bool {
        self.folder(name).exists()
    }

    /// Whether nobody but root and this user can change what lies where the programs do, which is made where it is not there.
    pub fn is_closed(&self) -> Result<bool> {
        rack_project::make_shared_dir(&self.place.programs)?;
        Ok(rack_project::written_by_others(&self.place.programs)?.is_none())
    }

    pub fn is_system(&self) -> bool {
        self.place.system
    }

    /// Every path that these commands of the program `name` can really have, whatever its version, as AppArmor names it.
    pub fn attachment(&self, name: &str, commands: &[String]) -> String {
        let command = if let [one] = commands { one.clone() } else { format!("{{{}}}", commands.join(",")) };
        format!("{}/{name}/*/{command}", self.place.programs.display())
    }

    /// Makes a folder of the place: private to its user, or everybody's to read.
    fn ensure(&self, dir: &Path) -> Result<()> {
        if self.place.system { rack_project::ensure_shared_dir(dir) } else { rack_project::ensure_private_dir(dir) }
    }

    /// Where the command of the program `name` is.
    pub fn command(&self, name: &str) -> PathBuf {
        self.place.bin.join(name)
    }

    pub(crate) fn folder(&self, name: &str) -> PathBuf {
        self.place.programs.join(name)
    }

    /// Where a command's link leads: from the folder that it is in, where that lies beside the programs'.
    fn target(&self, name: &str, folder: &str, command: &str) -> PathBuf {
        let programs = if self.place.system { &self.place.programs } else { Path::new("../programs") };
        programs.join(name).join(folder).join(command)
    }

    fn locks(&self) -> Result<()> {
        let above = self.place.locks.parent().expect("the locks lie in a folder");
        [above, &self.place.locks].into_iter().try_for_each(|dir| self.ensure(dir))
    }

    fn lock_of(&self, name: &str) -> PathBuf {
        self.place.locks.join(format!("program-{name}.lock"))
    }

    /// Holds the program `name` for one operation, telling when that waits for another.
    pub fn hold(&self, name: &str, wait: Wait) -> Result<Lock> {
        self.locks()?;
        rack_project::acquire_telling(&self.lock_of(name), wait)
    }

    /// Looks at the program `name`.
    pub fn look(&self, name: &str) -> Result<Program> {
        let dir = self.folder(name);
        let folders = names(&dir)?.into_iter().filter(|n| !n.starts_with(TEMP_PREFIX) && dir.join(n).is_dir()).collect();
        let records = names(&dir)?;
        let known = records.iter().filter_map(|n| self.record(name, n.strip_suffix(".json")?)).flat_map(|r| r.commands());
        let known: std::collections::BTreeSet<String> = known.chain([name.to_string()]).collect();
        let (mut links, mut other) = (BTreeMap::new(), false);
        for command in known {
            match self.leads_to(name, &command)? {
                (At::Ours, Some(folder)) => drop(links.insert(command, folder)),
                (At::Other, _) => other = true,
                _ => {}
            }
        }
        let folder = links.get(name).or_else(|| links.values().next()).cloned();
        let at = if folder.is_some() { At::Ours } else if other { At::Other } else { At::Nothing };
        Ok(Program { name: name.into(), at, installed: folder.map(|folder| Installed { record: self.record(name, &folder), folder }), links, folders })
    }

    /// What is where a command of the program `name` goes, and the version's folder that it leads to, if it is the program's.
    fn leads_to(&self, name: &str, command: &str) -> Result<(At, Option<String>)> {
        let at = self.command(command);
        let to = match fs::symlink_metadata(&at) {
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok((At::Nothing, None)),
            Err(e) => return Err(io_err("cannot read", &at)(e)),
            Ok(m) if m.is_symlink() => fs::read_link(&at).map_err(io_err("cannot read", &at))?,
            Ok(_) => return Ok((At::Other, None)),
        };
        let folder = to.parent().and_then(|p| p.file_name()).and_then(|f| f.to_str()).map(String::from);
        Ok(match folder.filter(|folder| self.target(name, folder, command) == to) {
            Some(folder) => (At::Ours, Some(folder)),
            None => (At::Other, None),
        })
    }

    /// The refusal of a command of the program `name` that would replace something else: another program's, or a file that rack did not put there.
    pub fn refuse_other(&self, name: &str, command: &str) -> Result<()> {
        if self.leads_to(name, command)?.0 != At::Other {
            return Ok(());
        }
        for of in names(&self.place.programs)?.iter().filter(|n| *n != name) {
            if self.leads_to(of, command)?.0 == At::Ours {
                return Err(Error::new(Code::InvalidArgument, format!("{command} is a command of the installed program {of}: nothing is installed over it")).hint(format!("uninstall {of}, then install again")));
            }
        }
        Err(in_the_way(&self.command(command)))
    }

    /// What a version's record says; none where it is not there or is not one, as after something else than rack wrote there.
    fn record(&self, name: &str, folder: &str) -> Option<Record> {
        let data = rack_project::read_bounded(&self.folder(name).join(format!("{folder}.json")), LIMIT).ok()??;
        let r: Record = serde_json::from_slice(&data).ok()?;
        (r.schema == 1 && r.name == name && Version::parse(&r.version).is_ok()).then_some(r)
    }

    fn remove_record(&self, name: &str, folder: &str) -> Result<()> {
        let at = self.folder(name).join(format!("{folder}.json"));
        match fs::remove_file(&at) {
            Err(e) if e.kind() != io::ErrorKind::NotFound => Err(io_err("cannot remove", &at)(e)),
            _ => Ok(()),
        }
    }

    /// Every program that is installed, by name, one whose command is gone among them. What an uninstall had to leave of
    /// a program that still runs has no record, and is none.
    pub fn all(&self) -> Result<Vec<Program>> {
        let all = names(&self.place.programs)?.into_iter().filter(|n| rack_schema::names::is_name(n)).map(|n| self.look(&n)).collect::<Result<Vec<_>>>()?;
        Ok(all.into_iter().filter(|p| p.at == At::Ours || p.folders.iter().any(|f| self.record(&p.name, f).is_some())).collect())
    }

    /// What is on record of a program: of the version that its command leads to, or, where that is gone, of the one that was installed last.
    pub fn on_record(&self, p: &Program) -> Option<Record> {
        match &p.installed {
            Some(installed) => installed.record.clone(),
            None => p.folders.iter().filter_map(|folder| self.record(&p.name, folder)).max_by(|a, b| a.installed_at.cmp(&b.installed_at)),
        }
    }

    /// Whether the files of an installed version are those that were built, each as it was, with none more.
    pub fn whole(&self, name: &str, installed: &Installed) -> bool {
        let Some(record) = &installed.record else { return false };
        let dir = self.folder(name).join(&installed.folder);
        let same = |(rel, sha256): (&String, &String)| {
            let file = dir.join(rel);
            fs::symlink_metadata(&file).is_ok_and(|m| m.is_file()) && fs::File::open(&file).and_then(rack_project::sha256_of).is_ok_and(|found| found == *sha256)
        };
        let runs = |rel: &str| fs::metadata(dir.join(rel)).is_ok_and(|m| m.permissions().mode() & 0o100 != 0);
        let more = files_in(&dir).is_none_or(|there| there.iter().any(|rel| !record.files.contains_key(rel)));
        let leads = |command: &String| matches!(self.leads_to(name, command), Ok((At::Ours, Some(folder))) if folder == installed.folder);
        let commands = record.commands();
        commands.iter().all(|c| leads(c) && runs(c)) && record.executables.iter().all(|rel| runs(rel)) && record.files.iter().all(same) && !more
    }

    /// The files of an installed version, by their paths in its folder.
    pub fn files(&self, name: &str, folder: &str, record: &Record) -> BTreeMap<String, File> {
        let dir = self.folder(name).join(folder);
        record.files.keys().map(|rel| (rel.clone(), File { from: dir.join(rel), executable: record.starts(rel) })).collect()
    }

    /// None yet of the files of a version of the program `name`, beside its others, where [`Programs::put`] needs only to rename their folder. The
    /// program is held.
    pub fn stage(&self, name: &str) -> Result<Staged> {
        let dir = self.folder(name);
        for d in [&self.place.programs, &dir] {
            self.ensure(d)?;
        }
        rack_project::clean_temp(&dir)?;
        Staged::empty(dir.join(format!("{TEMP_PREFIX}new")), self.place.system)
    }

    /// [`Programs::stage`], with these files.
    pub fn stage_files(&self, name: &str, files: &BTreeMap<String, File>) -> Result<Staged> {
        self.stage(name)?.with(files)
    }

    /// Whether these files are staged beside the other versions of the program `name`.
    pub fn has_staged(&self, name: &str, staged: &Staged) -> bool {
        staged.dir.parent() == Some(&self.folder(name))
    }

    /// Installs a version: its files and its record in a folder of their own, and then, in one step, its command. `record`
    /// lists no files yet. The program is held.
    pub fn put(&self, record: Record, staged: Staged) -> Result<Program> {
        self.put_after(record, staged, || Ok(()))
    }

    /// [`Programs::put`], with something done once the files are there and before the command leads to them. Where that fails, the command is as it was.
    pub fn put_after(&self, mut record: Record, staged: Staged, before: impl FnOnce() -> Result<()>) -> Result<Program> {
        let name = record.name.clone();
        let (dir, bin) = (self.folder(&name), self.place.bin.clone());
        // Another disk may be between here and where they lie.
        let staged = if self.has_staged(&name, &staged) { staged } else { self.stage_files(&name, &staged.files().into_iter().map(|(rel, (file, _))| (rel, file)).collect())? };
        // The system's own is its to look after: on Debian a group may write there.
        if self.place.system { fs::create_dir_all(&bin).map_err(io_err("cannot make", &bin))? } else { self.ensure(&bin)? }
        // A version that is there stays as it is, since a program may run from it.
        let taken = |f: &String| dir.join(f).exists();
        let folder = std::iter::once(record.version.clone()).chain((2..).map(|n| format!("{}.{n}", record.version))).find(|f| !taken(f)).expect("the numbers do not end");
        record.files = staged.files.iter().map(|(rel, file)| (rel.clone(), file.sha256.clone())).collect();
        if staged.files.len() > 1 {
            record.executables = staged.files.iter().filter(|(_, file)| file.executable).map(|(rel, _)| rel.clone()).collect();
        }
        rack_project::sync_dir(&staged.dir)?;
        let data = serde_json::to_vec_pretty(&record).map_err(|e| Error::wrap(Code::Internal, e, "cannot write a program's record"))?;
        rack_project::write_file_atomic(&dir.join(format!("{folder}.json")), &data, 0o644)?;
        let at = dir.join(&folder);
        fs::rename(&staged.dir, &at).map_err(io_err("cannot put in place", &at))?;
        rack_project::sync_dir(&dir)?;
        let commands = record.commands();
        commands.iter().try_for_each(|command| self.refuse_other(&name, command))?;
        before()?;
        for command in &commands {
            let (at, link) = (self.command(command), bin.join(format!("{TEMP_PREFIX}{command}")));
            rack_project::remove_tree(&link).map_err(io_err("cannot replace", &link))?;
            std::os::unix::fs::symlink(self.target(&name, &folder, command), &link).and_then(|()| fs::rename(&link, &at)).map_err(io_err("cannot link", &at))?;
        }
        // Those that only an earlier version had.
        self.unlink(self.look(&name)?.links.keys().filter(|command| !commands.contains(command)))?;
        rack_project::sync_dir(&bin)?;
        self.look(&name)
    }

    fn unlink<'a>(&self, commands: impl Iterator<Item = &'a String>) -> Result<()> {
        for at in commands.map(|command| self.command(command)) {
            fs::remove_file(&at).map_err(io_err("cannot remove", &at))?;
        }
        Ok(())
    }

    /// Uninstalls a program: its commands, and then its files. The program is held.
    pub fn remove(&self, name: &str) -> Result<Removed> {
        let p = self.look(name)?;
        let command = self.command(name);
        if p.at == At::Ours {
            self.unlink(p.links.keys())?;
            rack_project::sync_dir(&self.place.bin)?;
        }
        for folder in &p.folders {
            self.remove_record(name, folder)?;
        }
        let untold = self.clear(name)?.len();
        Ok(Removed {
            version: p.installed.and_then(|i| i.record).map(|r| r.version),
            runs: self.look(name)?.folders.len() > untold,
            untold: untold > 0,
            other: (p.at == At::Other).then_some(command),
        })
    }

    /// Removes the folders of a program that no command leads to and nothing runs from. The program is held. It returns those that stay since
    /// it cannot be told whether one runs from them.
    pub fn clear(&self, name: &str) -> Result<Vec<String>> {
        let (p, dir) = (self.look(name)?, self.folder(name));
        if !dir.exists() {
            return Ok(vec![]);
        }
        rack_project::clean_temp(&dir)?;
        let real = dir.canonicalize().map_err(io_err("cannot find", &dir))?;
        let untold = |e| Error::wrap(Code::Io, e, "cannot tell which programs run");
        let all = (self.processes)().map_err(untold)?;
        let mut kept = vec![];
        let current = |folder: &str| p.links.values().any(|f| f == folder);
        for folder in &p.folders {
            // A version that a command leads to stays whatever runs, and is not looked at: somebody may be starting it.
            if current(folder) {
                continue;
            }
            let used = used(all.signs(&real.join(folder), name).map_err(untold)?);
            if used == Used::Untold {
                kept.push(folder.clone());
            }
            if goes(Folder { current: false, used }) {
                let at = dir.join(folder);
                rack_project::remove_tree(&at).map_err(io_err("cannot remove", &at))?;
            }
        }
        let left = self.look(name)?.folders;
        for record in names(&dir)?.iter().filter_map(|n| n.strip_suffix(".json")).filter(|n| !left.iter().any(|f| f == n) && !current(n)) {
            self.remove_record(name, record)?;
        }
        match fs::remove_dir(&dir) {
            Err(e) if e.kind() != io::ErrorKind::DirectoryNotEmpty => Err(io_err("cannot remove", &dir)(e)),
            _ => Ok(kept),
        }
    }

    /// Clears what earlier installs and uninstalls of other programs than `but` had to leave, where nobody holds them.
    pub fn sweep(&self, but: &str) -> Result<()> {
        self.locks()?;
        for name in names(&self.place.programs)?.iter().filter(|n| *n != but && rack_schema::names::is_name(n)) {
            match rack_project::acquire(&self.lock_of(name), Some(Duration::ZERO)) {
                Ok(_held) => drop(self.clear(name)?),
                Err(e) if e.code == Code::Locked => {}
                Err(e) => return Err(e),
            }
        }
        Ok(())
    }
}

/// The refusal of a command that would replace a file which rack did not put there.
pub fn in_the_way(command: &Path) -> Error {
    Error::new(Code::InvalidArgument, format!("{} is there, and rack did not put it there: nothing is installed over it", command.display())).hint("move it away, then install again")
}
