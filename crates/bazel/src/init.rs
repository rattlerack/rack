//! The sandbox's init: rack's executable, run inside the sandbox with [`INIT_COMMAND`](crate::INIT_COMMAND) and its
//! configuration. It stages the input into the workspace, runs the command, exports the
//! declared files, and exits with the command's status.

use std::collections::BTreeMap;
use std::ffi::{CStr, CString, OsString};
use std::fs::{self, File, OpenOptions};
use std::io::{self, Write};
use std::os::fd::FromRawFd;
use std::os::unix::ffi::OsStringExt;
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt, MetadataExt, PermissionsExt, symlink};
use std::os::unix::process::ExitStatusExt;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use crate::confine::{InitConfig, MAX_EXPORTED, ROOM_FD, STARTED_BYTE, TOLD_FD};
use crate::inside::{DESCRIPTORS, guard, in_sandbox, probe};
use crate::spec::{GATHERED, Gather, HOME_PATH, INPUT_PATH, SCRATCH_PATH, SIZES, TEMP_PATH, TOOLCHAIN_PATH, WORKSPACE_PATH, valid_link};

/// The init's own status when it, and not the command, fails.
pub(crate) const FAILED: i32 = 125;

/// The descriptor on which the init sends exported files.
const EXPORT_FD: i32 = 3;

/// Runs the init with its arguments (those after [`INIT_COMMAND`](crate::INIT_COMMAND)) and returns the status to exit
/// with. rack's executable calls it when its first argument is [`INIT_COMMAND`](crate::INIT_COMMAND).
pub fn init(args: &[String]) -> i32 {
    init_with(args, &mut io::stderr())
}

/// [`init`], saying what goes wrong to `stderr`.
pub fn init_with(args: &[String], stderr: &mut dyn Write) -> i32 {
    if args.len() != 1 {
        let _ = writeln!(stderr, "rack sandbox: the init takes one argument");
        return FAILED;
    }
    if !in_sandbox() {
        let _ = writeln!(stderr, "rack sandbox: the init runs only inside rack's sandbox");
        return FAILED;
    }
    guard();
    if let Err(e) = close_on_exec() {
        let _ = writeln!(stderr, "rack sandbox: cannot read its descriptors: {e}");
        return FAILED;
    }
    let cfg: InitConfig = match serde_json::from_str(&args[0]) {
        Ok(c) => c,
        Err(e) => {
            let _ = writeln!(stderr, "rack sandbox: bad configuration: {e}");
            return FAILED;
        }
    };
    if cfg.probe {
        return probe(&cfg);
    }
    let at = Inside(&cfg.root);
    if !cfg.watch_room {
        return carry_out(&cfg, &at, stderr);
    }
    let room = match Room::watch(at.path(SCRATCH_PATH)) {
        Ok(r) => r,
        Err(e) => {
            let _ = writeln!(stderr, "rack sandbox: cannot tell the room in {SCRATCH_PATH}: {e}");
            return FAILED;
        }
    };
    let status = carry_out(&cfg, &at, stderr);
    if let Err(e) = room.tell() {
        let _ = writeln!(stderr, "rack sandbox: cannot tell the room in {SCRATCH_PATH}: {e}");
        return FAILED;
    }
    status
}

/// Stages what the command reads, runs it and exports what it left, and gives its status.
fn carry_out(cfg: &InitConfig, at: &Inside, stderr: &mut dyn Write) -> i32 {
    if let Err(e) = limit_files(cfg.file_bytes) {
        let _ = writeln!(stderr, "rack sandbox: {e}");
        return FAILED;
    }
    for dir in [HOME_PATH, TEMP_PATH, WORKSPACE_PATH] {
        if let Err(e) = fs::DirBuilder::new().recursive(true).mode(0o755).create(at.path(dir)) {
            let _ = writeln!(stderr, "rack sandbox: {e}");
            return FAILED;
        }
    }
    if fs::metadata(at.path(INPUT_PATH)).is_ok()
        && let Err(e) = stage(&at.path(INPUT_PATH), &at.path(WORKSPACE_PATH)) {
            let _ = writeln!(stderr, "rack sandbox: cannot stage the input: {e}");
            return FAILED;
        }
    for (to, from) in &cfg.copies {
        if let Err(e) = stage(&at.path(from), &at.scratch(to)) {
            let _ = writeln!(stderr, "rack sandbox: cannot copy {from}: {e}");
            return FAILED;
        }
    }
    for (link, target) in &cfg.links {
        if let Err(e) = make_link(at, link, target) {
            let _ = writeln!(stderr, "rack sandbox: cannot link {link}: {e}");
            return FAILED;
        }
    }
    if let Some(told) = &cfg.told && let Err(e) = pass_on(at.scratch(told)) {
        let _ = writeln!(stderr, "rack sandbox: cannot make the pipe {told}: {e}");
        return FAILED;
    }
    let Some((program, rest)) = cfg.command.split_first() else {
        let _ = writeln!(stderr, "rack sandbox: bad configuration: no command");
        return FAILED;
    };
    // An interrupt is the command's to take: the init waits for it to end, and says how.
    // SAFETY: ignoring a signal touches no memory of this process.
    unsafe { libc::signal(libc::SIGINT, libc::SIG_IGN) };
    let mut command = Command::new(program);
    command.args(rest).current_dir(at.path(WORKSPACE_PATH)).env_clear().envs(&cfg.env);
    // SAFETY: signal(2) is async-signal-safe.
    unsafe {
        use std::os::unix::process::CommandExt;
        command.pre_exec(|| {
            libc::signal(libc::SIGINT, libc::SIG_DFL);
            Ok(())
        });
    }
    let mut child = match command.spawn() {
        Ok(c) => c,
        Err(e) => {
            let _ = writeln!(stderr, "rack sandbox: cannot run {program}: {e}");
            return 127;
        }
    };
    if cfg.announce {
        // The command started: from here its status is its own.
        // SAFETY: the sandbox gives the init descriptor 3, which nothing else here owns.
        let mut announce = unsafe { File::from_raw_fd(EXPORT_FD) };
        let _ = announce.write_all(&[STARTED_BYTE]);
    }
    let status = match child.wait() {
        Ok(s) => match s.signal() {
            Some(sig) => 128 + sig,
            None => s.code().unwrap_or(FAILED),
        },
        Err(e) => {
            let _ = writeln!(stderr, "rack sandbox: cannot wait for {program}: {e}");
            return FAILED;
        }
    };
    if cfg.export {
        let results: &[String] = if status == 0 { &cfg.results } else { &[] };
        let trees: Vec<&str> = cfg.trees.iter().filter(|t| status == 0 || t.always).map(|t| t.path.as_str()).collect();
        let sizes = cfg.sizes.as_deref().filter(|_| status != 0);
        if let Err(e) = export(at, results, &cfg.logs, &trees, cfg.gather.as_ref(), sizes) {
            let _ = writeln!(stderr, "rack sandbox: cannot export: {e}");
            return FAILED;
        }
    }
    status
}

/// Makes a pipe at a path in the scratch, and passes on to rack what is written there, by a thread that ends with this process.
fn pass_on(at: PathBuf) -> io::Result<()> {
    let path = CString::new(at.as_os_str().to_os_string().into_vec())?;
    // SAFETY: the path is NUL-terminated.
    if unsafe { libc::mkfifo(path.as_ptr(), 0o600) } != 0 {
        return Err(io::Error::last_os_error());
    }
    // Open for writing too: so it is there without a writer, and does not end with one.
    let mut from = OpenOptions::new().read(true).write(true).open(&at)?;
    // SAFETY: the sandbox gives the init this descriptor, which nothing else here owns.
    let mut to = unsafe { File::from_raw_fd(TOLD_FD) };
    std::thread::Builder::new().spawn(move || io::copy(&mut from, &mut to)).map(drop)
}

/// The longest that the init goes without a look at the room in the scratch.
const LOOK_EVERY: Duration = Duration::from_millis(5);

/// More bytes than all the processes of a computer write to its memory in a second.
const FASTEST: u64 = 100 << 30;

/// The shortest wait between two looks. They take 3 to 4 % of a processor then; without a pause, just above what counts as full, they took 64 %.
const LOOK_AT_MOST_EVERY: Duration = Duration::from_micros(100);

/// How long the init waits for its next look when `free` bytes were left at the last one: less than it takes to write them, so that a
/// scratch that is filled is seen on its way there, however soon there is room again. Bazel takes away at once what did not fit, and with a
/// look every 5 ms many a full scratch was not seen. Of a scratch below 11 GiB the last bytes before it counts as full can be written within the
/// shortest wait, at [`FASTEST`]: one that is full for less than that can still be missed.
fn next_look(free: u64) -> Duration {
    Duration::from_secs_f64(free as f64 / FASTEST as f64).clamp(LOOK_AT_MOST_EVERY, LOOK_EVERY)
}

/// A watch over the room at a path, by a thread that ends with it.
pub(crate) struct Room {
    path: CString,
    /// The fewest bytes that were free at any look.
    least: Arc<AtomicU64>,
}

impl Room {
    pub(crate) fn watch(path: PathBuf) -> io::Result<Room> {
        let path = CString::new(path.into_os_string().into_vec())?;
        let least = Arc::new(AtomicU64::new(free_bytes(&path)?));
        let (at, seen) = (path.clone(), Arc::downgrade(&least));
        std::thread::Builder::new().spawn(move || {
            wake_on_time();
            while let (Some(seen), Ok(free)) = (seen.upgrade(), free_bytes(&at)) {
                seen.fetch_min(free, Ordering::Relaxed);
                drop(seen);
                std::thread::sleep(next_look(free));
            }
        })?;
        Ok(Room { path, least })
    }

    /// Looks once more, and gives the least room there was.
    pub(crate) fn least(&self) -> io::Result<u64> {
        Ok(self.least.load(Ordering::Relaxed).min(free_bytes(&self.path)?))
    }

    /// Tells rack the least room there was.
    fn tell(self) -> io::Result<()> {
        let least = self.least()?;
        // SAFETY: the sandbox gives the init this descriptor, which nothing else here owns.
        unsafe { File::from_raw_fd(ROOM_FD) }.write_all(least.to_string().as_bytes())
    }
}

/// Has the kernel end this thread's sleeps when they are over. Linux adds up to 50 us to each otherwise.
fn wake_on_time() {
    #[cfg(target_os = "linux")]
    // SAFETY: it sets a number of the calling thread's, and has no other effect.
    unsafe {
        libc::prctl(libc::PR_SET_TIMERSLACK, 1 as libc::c_ulong);
    }
}

/// The bytes that a process may still write to the file system at a path.
fn free_bytes(path: &CStr) -> io::Result<u64> {
    let st = statfs(path)?;
    // The types of both differ between systems.
    #[allow(clippy::unnecessary_cast)]
    Ok(st.f_bavail as u64 * st.f_bsize as u64)
}

/// The size of the file system at a path.
#[cfg(target_os = "macos")]
pub(crate) fn disk_bytes(path: &Path) -> io::Result<u64> {
    let st = statfs(&CString::new(path.as_os_str().to_os_string().into_vec())?)?;
    Ok(st.f_blocks * u64::from(st.f_bsize))
}

fn statfs(path: &CStr) -> io::Result<libc::statfs> {
    // SAFETY: an all-zero statfs is a valid value for the call to fill.
    let mut st: libc::statfs = unsafe { std::mem::zeroed() };
    // SAFETY: path is NUL-terminated and st a valid statfs, both alive for the call.
    if unsafe { libc::statfs(path.as_ptr(), &mut st) } != 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(st)
}

/// Keeps every inherited descriptor but the standard three from the command the init runs.
fn close_on_exec() -> io::Result<()> {
    for e in fs::read_dir(DESCRIPTORS)?.flatten() {
        if let Ok(fd) = e.file_name().to_string_lossy().parse::<i32>()
            && fd > 2 {
                // SAFETY: setting FD_CLOEXEC on a descriptor number has no memory effects; one
                // that is not open fails harmlessly.
                unsafe { libc::fcntl(fd, libc::F_SETFD, libc::FD_CLOEXEC) };
            }
    }
    Ok(())
}

/// Holds each file to `file_bytes`, where that is set, and lets no process leave a core file.
fn limit_files(file_bytes: Option<i64>) -> Result<(), String> {
    if let Some(bytes) = file_bytes {
        let fsize = libc::rlimit { rlim_cur: bytes as libc::rlim_t, rlim_max: bytes as libc::rlim_t };
        // SAFETY: the rlimit structure is valid for the call.
        if unsafe { libc::setrlimit(libc::RLIMIT_FSIZE, &fsize) } != 0 {
            return Err(format!("cannot limit file size: {}", io::Error::last_os_error()));
        }
    }
    let none = libc::rlimit { rlim_cur: 0, rlim_max: 0 };
    // SAFETY: as above.
    if unsafe { libc::setrlimit(libc::RLIMIT_CORE, &none) } != 0 {
        return Err(format!("cannot disable core files: {}", io::Error::last_os_error()));
    }
    Ok(())
}

/// The sandbox's paths as this process finds them: under the sandbox's root.
struct Inside<'a>(&'a str);

impl Inside<'_> {
    fn path(&self, inside: &str) -> PathBuf {
        PathBuf::from(format!("{}{inside}", self.0))
    }

    /// The file at a path under /scratch.
    fn scratch(&self, rel: &str) -> PathBuf {
        self.path(SCRATCH_PATH).join(rel)
    }

    /// The toolchain's or the workspace's own file that a path without links names, by its path
    /// inside; `None` for any other. A Mac's toolchain is where it lies on the host.
    fn known(&self, resolved: &Path) -> Option<PathBuf> {
        [TOOLCHAIN_PATH, WORKSPACE_PATH].iter().find_map(|folder| {
            let real = fs::canonicalize(self.path(folder)).ok()?;
            let rel = resolved.strip_prefix(real).ok()?;
            Some(if rel.as_os_str().is_empty() { PathBuf::from(folder) } else { Path::new(folder).join(rel) })
        })
    }

    /// Whether a path without links lies in the scratch.
    fn in_scratch(&self, resolved: &Path) -> bool {
        resolved.starts_with(self.path(SCRATCH_PATH))
    }
}

/// Copies the input's regular files and folders into the workspace. A link or any other kind of
/// file is refused: the workspace is an exact copy of the project's own files.
fn stage(from: &Path, to: &Path) -> io::Result<()> {
    fn walk(root: &Path, dir: &Path, to: &Path) -> io::Result<()> {
        let rel = dir.strip_prefix(root).expect("a staged path lies under the input");
        fs::DirBuilder::new().recursive(true).mode(0o755).create(to.join(rel))?;
        let mut entries: Vec<_> = fs::read_dir(dir)?.collect::<io::Result<_>>()?;
        entries.sort_by_key(|e| e.file_name());
        for e in entries {
            let path = e.path();
            let info = fs::symlink_metadata(&path)?;
            let rel = path.strip_prefix(root).expect("a staged path lies under the input");
            if info.is_dir() {
                walk(root, &path, to)?;
            } else if info.is_file() {
                let mode = if info.permissions().mode() & 0o111 != 0 { 0o755 } else { 0o644 };
                let mut dst = OpenOptions::new().write(true).create_new(true).mode(mode).open(to.join(rel))?;
                io::copy(&mut File::open(&path)?, &mut dst)?;
            } else {
                return Err(io::Error::other(format!("{} is not a regular file or folder", rel.display())));
            }
        }
        Ok(())
    }
    walk(from, from, to)
}

/// Writes the results, the logs that exist and the folders as a tar.gz on the export descriptor:
/// results/PATH, logs/PATH, and trees/PATH with links/PATH.json. A result and a folder must exist;
/// a log is sent when the command wrote it.
fn export(at: &Inside, results: &[String], logs: &[String], trees: &[&str], gather: Option<&Gather>, sizes: Option<&str>) -> io::Result<()> {
    // SAFETY: the sandbox gives the init descriptor 3, which nothing else here owns.
    let out = unsafe { File::from_raw_fd(EXPORT_FD) };
    // The stream never leaves this host. A folder may hold a gigabyte, which would take longer to
    // compress than to make.
    let level = if trees.is_empty() && gather.is_none() { flate2::Compression::default() } else { flate2::Compression::none() };
    let gz = flate2::write::GzEncoder::new(out, level);
    let mut tw = tar::Builder::new(gz);
    if let Err(e) = write_exports(at, &mut tw, results, logs, trees, gather, sizes) {
        // Dropped, the writers would end the stream as if it were whole. Left as it is, it is cut
        // short, and the host takes nothing from it.
        std::mem::forget(tw);
        return Err(e);
    }
    tw.into_inner()?.finish()?.flush()
}

fn write_exports<W: Write>(at: &Inside, tw: &mut tar::Builder<W>, results: &[String], logs: &[String], trees: &[&str], gather: Option<&Gather>, sizes: Option<&str>) -> io::Result<()> {
    for (prefix, paths, required) in [("results", results, true), ("logs", logs, false)] {
        for p in paths {
            match export_file(at, tw, prefix, p) {
                Err(e) if e.kind() == io::ErrorKind::NotFound && !required => continue,
                other => other?,
            }
        }
    }
    if let Some(under) = sizes {
        let data = serde_json::to_vec(&folder_sizes(&at.scratch(under))?)?;
        append_data(tw, SIZES, &data)?;
    }
    let mut count = 0;
    for tree in trees {
        let mut links = BTreeMap::new();
        export_folder(at, tw, &format!("trees/{tree}"), &at.scratch(tree), "", &mut links, &mut count)?;
        let data = serde_json::to_vec(&links)?;
        append_data(tw, &format!("links/{tree}.json"), &data)?;
    }
    if let Some(g) = gather {
        match fs::canonicalize(at.scratch(&g.under)) {
            Err(e) if e.kind() == io::ErrorKind::NotFound => {}
            under => gather_folders(at, tw, &under.map_err(of_entry(&g.under, &at.scratch(&g.under), "resolved"))?, "", g, &mut count)?,
        }
    }
    Ok(())
}

fn append_data<W: Write>(tw: &mut tar::Builder<W>, name: &str, data: &[u8]) -> io::Result<()> {
    let mut h = tar::Header::new_gnu();
    h.set_entry_type(tar::EntryType::Regular);
    h.set_size(data.len() as u64);
    h.set_mode(0o644);
    h.set_mtime(0);
    tw.append_data(&mut h, name, data)
}

/// How many bytes each folder in `under` takes up, by its name, with all below it; none where `under` is not there. What the
/// command left running may still remove a file, which then takes up nothing.
fn folder_sizes(under: &Path) -> io::Result<BTreeMap<String, u64>> {
    fn there<T>(found: io::Result<T>) -> io::Result<Option<T>> {
        match found {
            Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
            found => found.map(Some),
        }
    }
    /// What is in a folder, which is closed again, as [`entries`] closes it.
    fn inside(dir: &Path) -> io::Result<Vec<PathBuf>> {
        there(fs::read_dir(dir))?.into_iter().flatten().map(|e| Ok(e?.path())).collect()
    }
    fn size(dir: &Path) -> io::Result<u64> {
        let mut bytes = 0;
        for path in inside(dir)? {
            bytes += match there(fs::symlink_metadata(&path))? {
                Some(m) if m.is_dir() => size(&path)?,
                Some(m) => m.blocks() * 512,
                None => 0,
            };
        }
        Ok(bytes)
    }
    let mut sizes = BTreeMap::new();
    for path in inside(under)? {
        if there(fs::symlink_metadata(&path))?.is_some_and(|m| m.is_dir()) {
            sizes.insert(path.file_name().expect("an entry has a name").to_string_lossy().into_owned(), size(&path)?);
        }
    }
    Ok(sizes)
}

/// An error of the system at an entry of the export, with the entry's name, what was being done and, of a link, where it
/// leads, which is what its author has to change.
fn of_entry(name: &str, path: &Path, done: &str) -> impl FnOnce(io::Error) -> io::Error {
    move |e| {
        let link = fs::read_link(path).map(|to| format!(", a link to {},", to.display())).unwrap_or_default();
        io::Error::new(e.kind(), format!("{name}{link} cannot be {done}: {e}"))
    }
}

/// An entry of a folder: its name, its path and what it is itself, a link not followed.
type Entry = (OsString, PathBuf, fs::FileType);

/// The entries of the folder `dir`, which the export calls `name`, a `/` at its end or not. The folder is closed again: a
/// [`fs::DirEntry`] would keep it open, and folders in each other, or a loop of links, more of them than a process may have.
fn entries(dir: &Path, name: &str) -> io::Result<Vec<Entry>> {
    let name = name.trim_end_matches('/');
    let found: Vec<_> = fs::read_dir(dir).and_then(Iterator::collect).map_err(of_entry(name, dir, "read"))?;
    found.into_iter().map(|e| {
        let (file, path) = (e.file_name(), e.path());
        let kind = e.file_type().map_err(of_entry(&format!("{name}/{}", file.to_string_lossy()), &path, "read"))?;
        Ok((file, path, kind))
    }).collect()
}

/// Exports each folder below `dir`, at `rel` in it, whose path ends with one of the suffixes.
fn gather_folders<W: Write>(at: &Inside, tw: &mut tar::Builder<W>, dir: &Path, rel: &str, g: &Gather, count: &mut usize) -> io::Result<()> {
    let mut entries = entries(dir, &format!("{GATHERED}/{rel}"))?;
    entries.sort_by(|a, b| a.0.cmp(&b.0));
    for (name, path, kind) in entries {
        // A link to a folder is none.
        if !kind.is_dir() {
            continue;
        }
        let name = name.into_string().map_err(|n| io::Error::other(format!("{} is not a name rack exports", n.to_string_lossy())))?;
        let rel = if rel.is_empty() { name } else { format!("{rel}/{name}") };
        if g.suffixes.iter().any(|suffix| rel.ends_with(suffix.as_str())) {
            gather_files(at, tw, &path, &rel, g.most, count)?;
        } else {
            gather_folders(at, tw, &path, &rel, g, count)?;
        }
    }
    Ok(())
}

/// Exports all that a gathered folder holds, `dir` at `rel`.
fn gather_files<W: Write>(at: &Inside, tw: &mut tar::Builder<W>, dir: &Path, rel: &str, most: usize, count: &mut usize) -> io::Result<()> {
    for (name, path, kind) in entries(dir, &format!("{GATHERED}/{rel}"))? {
        *count += 1;
        if *count > most {
            return Err(io::Error::other(format!("there are more than {most} files to gather")));
        }
        let name = name.into_string().map_err(|n| io::Error::other(format!("{} is not a name rack exports", n.to_string_lossy())))?;
        let rel = format!("{rel}/{name}");
        let to = format!("{GATHERED}/{rel}");
        if kind.is_dir() {
            gather_files(at, tw, &path, &rel, most, count)?;
        } else if kind.is_file() {
            append_file(at, tw, &to, &path, &path)?;
        } else {
            return Err(io::Error::other(format!("{to} is not a regular file")));
        }
    }
    Ok(())
}

/// Exports the folder `dir` of an exported folder, at `rel` in it, to `to`: its files and those it
/// links to in the scratch as files, and its links into the toolchain and the workspace in `links`. A
/// loop of links ends at the bound on the export's entries.
#[allow(clippy::too_many_arguments)]
fn export_folder<W: Write>(at: &Inside, tw: &mut tar::Builder<W>, to: &str, dir: &Path, rel: &str, links: &mut BTreeMap<String, String>, count: &mut usize) -> io::Result<()> {
    let mut entries = entries(dir, &format!("{to}/{rel}"))?;
    entries.sort_by(|a, b| a.0.cmp(&b.0));
    for (name, path, _) in entries {
        *count += 1;
        if *count > MAX_EXPORTED {
            return Err(io::Error::other(format!("{to} holds more than {MAX_EXPORTED} files")));
        }
        let name = name.into_string().map_err(|n| io::Error::other(format!("{} is not a name rack exports", n.to_string_lossy())))?;
        let rel = if rel.is_empty() { name } else { format!("{rel}/{name}") };
        let name = format!("{to}/{rel}");
        let resolved = fs::canonicalize(&path).map_err(of_entry(&name, &path, "resolved"))?;
        if let Some(known) = at.known(&resolved) {
            links.insert(rel, known.to_string_lossy().into_owned());
            continue;
        }
        if resolved.is_dir() {
            if !at.in_scratch(&resolved) {
                return Err(io::Error::other(format!("{name} leads to {}, outside {SCRATCH_PATH}", resolved.display())));
            }
            export_folder(at, tw, to, &resolved, &rel, links, count)?;
        } else {
            append_file(at, tw, &name, &path, &resolved)?;
        }
    }
    Ok(())
}

fn export_file<W: Write>(at: &Inside, tw: &mut tar::Builder<W>, prefix: &str, p: &str) -> io::Result<()> {
    let (path, name) = (at.scratch(p), format!("{prefix}/{p}"));
    let resolved = fs::canonicalize(&path).map_err(of_entry(&name, &path, "resolved"))?;
    append_file(at, tw, &name, &path, &resolved)
}

/// Appends the regular file that the entry at `path` is or leads to: `resolved`, a path with no link in it, which must lie in the scratch.
fn append_file<W: Write>(at: &Inside, tw: &mut tar::Builder<W>, p: &str, path: &Path, resolved: &Path) -> io::Result<()> {
    if !at.in_scratch(resolved) {
        return Err(io::Error::other(format!("{p} resolves to {}, outside {SCRATCH_PATH}", resolved.display())));
    }
    // Looked at before it is opened: to open a pipe waits for whoever writes to it.
    if !fs::metadata(resolved).map_err(of_entry(p, path, "read"))?.is_file() {
        return Err(io::Error::other(format!("{p} is not a regular file")));
    }
    let (f, info) = File::open(resolved).and_then(|f| f.metadata().map(|info| (f, info))).map_err(of_entry(p, path, "read"))?;
    let mut h = tar::Header::new_gnu();
    h.set_entry_type(tar::EntryType::Regular);
    h.set_size(info.len());
    h.set_mode(if info.permissions().mode() & 0o111 != 0 { 0o755 } else { 0o644 });
    h.set_mtime(0);
    tw.append_data(&mut h, p, io::Read::take(f, info.len())).map_err(of_entry(p, path, "copied"))
}

/// Makes a link in the workspace, at a clean relative path, to an absolute path inside the
/// sandbox.
fn make_link(at: &Inside, rel: &str, target: &str) -> io::Result<()> {
    if !valid_link(rel, target) {
        return Err(io::Error::other(format!("{rel:?} to {target:?} is not a workspace link")));
    }
    let link = at.path(WORKSPACE_PATH).join(rel);
    fs::DirBuilder::new().recursive(true).mode(0o755).create(link.parent().expect("a workspace link lies in a folder"))?;
    symlink(at.path(target), link)
}
