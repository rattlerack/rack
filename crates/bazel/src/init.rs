//! The sandbox's init: rack's executable, run inside the sandbox with [`INIT_COMMAND`](crate::INIT_COMMAND) and its
//! configuration. It stages the input into the workspace, runs the command, exports the
//! declared files, and exits with the command's status.

use std::collections::BTreeMap;
use std::ffi::CString;
use std::fs::{self, File, OpenOptions};
use std::io::{self, Write};
use std::os::fd::FromRawFd;
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt, PermissionsExt, symlink};
use std::os::unix::process::ExitStatusExt;
use std::path::Path;
use std::process::Command;

use serde::{Deserialize, Serialize};

use crate::sandbox::{InitConfig, MAX_EXPORTED, SANDBOX_HOSTNAME, STARTED_BYTE};
use crate::spec::{GATHERED, Gather, HOME_PATH, INPUT_PATH, SCRATCH_PATH, TOOLCHAIN_PATH, WORKSPACE_PATH, valid_link};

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
    // No other process in the sandbox may read this one's descriptors.
    // SAFETY: prctl with PR_SET_DUMPABLE takes plain integers.
    unsafe { libc::prctl(libc::PR_SET_DUMPABLE, 0, 0, 0, 0) };
    close_on_exec();
    let cfg: InitConfig = match serde_json::from_str(&args[0]) {
        Ok(c) => c,
        Err(e) => {
            let _ = writeln!(stderr, "rack sandbox: bad configuration: {e}");
            return FAILED;
        }
    };
    if cfg.probe {
        return probe();
    }
    if let Err(e) = limit_files(cfg.file_bytes) {
        let _ = writeln!(stderr, "rack sandbox: {e}");
        return FAILED;
    }
    for dir in [HOME_PATH, WORKSPACE_PATH] {
        if let Err(e) = fs::DirBuilder::new().recursive(true).mode(0o755).create(dir) {
            let _ = writeln!(stderr, "rack sandbox: {e}");
            return FAILED;
        }
    }
    if fs::metadata(INPUT_PATH).is_ok()
        && let Err(e) = stage(Path::new(INPUT_PATH), Path::new(WORKSPACE_PATH)) {
            let _ = writeln!(stderr, "rack sandbox: cannot stage the input: {e}");
            return FAILED;
        }
    for (to, from) in &cfg.copies {
        if let Err(e) = stage(Path::new(from), &Path::new(SCRATCH_PATH).join(to)) {
            let _ = writeln!(stderr, "rack sandbox: cannot copy {from}: {e}");
            return FAILED;
        }
    }
    for (link, target) in &cfg.links {
        if let Err(e) = make_link(link, target) {
            let _ = writeln!(stderr, "rack sandbox: cannot link {link}: {e}");
            return FAILED;
        }
    }
    let Some((program, rest)) = cfg.command.split_first() else {
        let _ = writeln!(stderr, "rack sandbox: bad configuration: no command");
        return FAILED;
    };
    // An interrupt is the command's to take: the init waits for it to end, and says how.
    // SAFETY: ignoring a signal touches no memory of this process.
    unsafe { libc::signal(libc::SIGINT, libc::SIG_IGN) };
    let mut command = Command::new(program);
    command.args(rest).current_dir(WORKSPACE_PATH).env_clear().envs(&cfg.env);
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
        if let Err(e) = export(results, &cfg.logs, &trees, cfg.gather.as_ref()) {
            let _ = writeln!(stderr, "rack sandbox: cannot export: {e}");
            return FAILED;
        }
    }
    status
}

/// Keeps every inherited descriptor but the standard three from the command the init runs.
fn close_on_exec() {
    let Ok(entries) = fs::read_dir("/proc/self/fd") else { return };
    for e in entries.flatten() {
        if let Ok(fd) = e.file_name().to_string_lossy().parse::<i32>()
            && fd > 2 {
                // SAFETY: setting FD_CLOEXEC on a descriptor number has no memory effects; one
                // that is not open fails harmlessly.
                unsafe { libc::fcntl(fd, libc::F_SETFD, libc::FD_CLOEXEC) };
            }
    }
}

fn limit_files(file_bytes: i64) -> Result<(), String> {
    let fsize = libc::rlimit { rlim_cur: file_bytes as libc::rlim_t, rlim_max: file_bytes as libc::rlim_t };
    // SAFETY: the rlimit structures are valid for the calls.
    if unsafe { libc::setrlimit(libc::RLIMIT_FSIZE, &fsize) } != 0 {
        return Err(format!("cannot limit file size: {}", io::Error::last_os_error()));
    }
    let none = libc::rlimit { rlim_cur: 0, rlim_max: 0 };
    // SAFETY: as above.
    if unsafe { libc::setrlimit(libc::RLIMIT_CORE, &none) } != 0 {
        return Err(format!("cannot disable core files: {}", io::Error::last_os_error()));
    }
    Ok(())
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
fn export(results: &[String], logs: &[String], trees: &[&str], gather: Option<&Gather>) -> io::Result<()> {
    // SAFETY: the sandbox gives the init descriptor 3, which nothing else here owns.
    let out = unsafe { File::from_raw_fd(EXPORT_FD) };
    // The stream never leaves this host. A folder may hold a gigabyte, which would take longer to
    // compress than to make.
    let level = if trees.is_empty() && gather.is_none() { flate2::Compression::default() } else { flate2::Compression::none() };
    let gz = flate2::write::GzEncoder::new(out, level);
    let mut tw = tar::Builder::new(gz);
    if let Err(e) = write_exports(&mut tw, results, logs, trees, gather) {
        // Dropped, the writers would end the stream as if it were whole. Left as it is, it is cut
        // short, and the host takes nothing from it.
        std::mem::forget(tw);
        return Err(e);
    }
    tw.into_inner()?.finish()?.flush()
}

fn write_exports<W: Write>(tw: &mut tar::Builder<W>, results: &[String], logs: &[String], trees: &[&str], gather: Option<&Gather>) -> io::Result<()> {
    for (prefix, paths, required) in [("results", results, true), ("logs", logs, false)] {
        for p in paths {
            match export_file(tw, prefix, p) {
                Err(e) if e.kind() == io::ErrorKind::NotFound && !required => continue,
                other => other?,
            }
        }
    }
    let mut count = 0;
    for tree in trees {
        let mut links = BTreeMap::new();
        export_folder(tw, &format!("trees/{tree}"), &Path::new(SCRATCH_PATH).join(tree), "", &mut links, &mut count)?;
        let data = serde_json::to_vec(&links)?;
        let mut h = tar::Header::new_gnu();
        h.set_entry_type(tar::EntryType::Regular);
        h.set_size(data.len() as u64);
        h.set_mode(0o644);
        h.set_mtime(0);
        tw.append_data(&mut h, format!("links/{tree}.json"), data.as_slice())?;
    }
    if let Some(g) = gather {
        match fs::canonicalize(Path::new(SCRATCH_PATH).join(&g.under)) {
            Err(e) if e.kind() == io::ErrorKind::NotFound => {}
            under => gather_folders(tw, &under?, "", &g.suffix, &mut count)?,
        }
    }
    Ok(())
}

/// Exports the files of each folder below `dir`, at `rel` in it, whose name ends with `suffix`.
fn gather_folders<W: Write>(tw: &mut tar::Builder<W>, dir: &Path, rel: &str, suffix: &str, count: &mut usize) -> io::Result<()> {
    let mut entries: Vec<_> = fs::read_dir(dir)?.collect::<io::Result<_>>()?;
    entries.sort_by_key(|e| e.file_name());
    for e in entries {
        // Of the entry itself: a link to a folder is none.
        if !e.file_type()?.is_dir() {
            continue;
        }
        let name = e.file_name().into_string().map_err(|n| io::Error::other(format!("{} is not a name rack exports", n.to_string_lossy())))?;
        let at = if rel.is_empty() { name } else { format!("{rel}/{name}") };
        if !at.ends_with(suffix) {
            gather_folders(tw, &e.path(), &at, suffix, count)?;
            continue;
        }
        for file in fs::read_dir(e.path())? {
            let file = file?;
            *count += 1;
            if *count > MAX_EXPORTED {
                return Err(io::Error::other(format!("there are more than {MAX_EXPORTED} files to gather")));
            }
            let name = file.file_name().into_string().map_err(|n| io::Error::other(format!("{} is not a name rack exports", n.to_string_lossy())))?;
            if !file.file_type()?.is_file() {
                return Err(io::Error::other(format!("{at}/{name} is not a regular file")));
            }
            append_file(tw, &format!("{GATHERED}/{at}/{name}"), &file.path())?;
        }
    }
    Ok(())
}

/// Exports the folder `dir` of an exported folder, at `rel` in it, to `to`: its files and those it
/// links to in the scratch as files, and its links into the toolchain and the workspace in `links`. A
/// loop of links ends at the bound on the export's entries.
fn export_folder<W: Write>(tw: &mut tar::Builder<W>, to: &str, dir: &Path, rel: &str, links: &mut BTreeMap<String, String>, count: &mut usize) -> io::Result<()> {
    let mut entries: Vec<_> = fs::read_dir(dir)?.collect::<io::Result<_>>()?;
    entries.sort_by_key(|e| e.file_name());
    for e in entries {
        *count += 1;
        if *count > MAX_EXPORTED {
            return Err(io::Error::other(format!("{to} holds more than {MAX_EXPORTED} files")));
        }
        let name = e.file_name().into_string().map_err(|n| io::Error::other(format!("{} is not a name rack exports", n.to_string_lossy())))?;
        let at = if rel.is_empty() { name } else { format!("{rel}/{name}") };
        let resolved = fs::canonicalize(e.path())?;
        if [TOOLCHAIN_PATH, WORKSPACE_PATH].iter().any(|root| resolved.starts_with(root)) {
            links.insert(at, resolved.to_string_lossy().into_owned());
            continue;
        }
        if resolved.is_dir() {
            if !resolved.starts_with(SCRATCH_PATH) {
                return Err(io::Error::other(format!("{at} leads to {}, outside {SCRATCH_PATH}", resolved.display())));
            }
            export_folder(tw, to, &resolved, &at, links, count)?;
        } else {
            append_file(tw, &format!("{to}/{at}"), &resolved)?;
        }
    }
    Ok(())
}

fn export_file<W: Write>(tw: &mut tar::Builder<W>, prefix: &str, p: &str) -> io::Result<()> {
    append_file(tw, &format!("{prefix}/{p}"), &fs::canonicalize(Path::new(SCRATCH_PATH).join(p))?)
}

/// Appends the regular file `resolved`, a path with no link in it, which must lie in the scratch.
fn append_file<W: Write>(tw: &mut tar::Builder<W>, p: &str, resolved: &Path) -> io::Result<()> {
    if !resolved.starts_with(format!("{SCRATCH_PATH}/")) {
        return Err(io::Error::other(format!("{p} resolves to {}, outside {SCRATCH_PATH}", resolved.display())));
    }
    let f = File::open(resolved)?;
    let info = f.metadata()?;
    if !info.is_file() {
        return Err(io::Error::other(format!("{p} is not a regular file")));
    }
    let mut h = tar::Header::new_gnu();
    h.set_entry_type(tar::EntryType::Regular);
    h.set_size(info.len());
    h.set_mode(if info.permissions().mode() & 0o111 != 0 { 0o755 } else { 0o644 });
    h.set_mtime(0);
    tw.append_data(&mut h, p, io::Read::take(f, info.len()))
}

/// What the sandbox's probe reports from inside.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "PascalCase")]
pub struct Facts {
    #[serde(rename = "UID")]
    pub uid: u32,
    #[serde(rename = "GID")]
    pub gid: u32,
    #[serde(rename = "PID")]
    pub pid: u32,
    pub processes: usize,
    pub interfaces: Vec<String>,
    pub routes: usize,
    pub scratch_bytes: i64,
    pub cgroup: String,
    pub host_paths_seen: Vec<String>,
    pub cap_effective: String,
    pub scratch_writable: bool,
}

impl std::fmt::Display for Facts {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "interfaces [{}], {} routes, {} processes, cgroup {:?}, {}-byte scratch", self.interfaces.join(" "), self.routes, self.processes, self.cgroup, self.scratch_bytes)
    }
}

/// Host paths that must not exist in the sandbox.
const PROBED_HOST_PATHS: [&str; 8] = ["/home", "/root", "/run", "/var", "/mnt", "/media", "/srv", "/opt"];

fn probe() -> i32 {
    // SAFETY: these calls have no preconditions and cannot fail.
    let (uid, gid) = unsafe { (libc::getuid(), libc::getgid()) };
    let mut f = Facts { uid, gid, pid: std::process::id(), ..Facts::default() };
    if let Ok(entries) = fs::read_dir("/proc") {
        f.processes = entries.flatten().filter(|e| e.file_name().to_string_lossy().parse::<u64>().is_ok()).count();
    }
    if let Ok(data) = fs::read_to_string("/proc/net/dev") {
        for line in data.split('\n').skip(2) {
            if let Some((name, _)) = line.trim().split_once(':') {
                f.interfaces.push(name.to_string());
            }
        }
    }
    for table in ["/proc/net/route", "/proc/net/ipv6_route"] {
        if let Ok(data) = fs::read_to_string(table) {
            for (i, line) in data.trim().split('\n').enumerate() {
                if line.is_empty() || (table == "/proc/net/route" && i == 0) {
                    continue;
                }
                // The loopback's own IPv6 routes are not a way out.
                if line.split_whitespace().last() == Some("lo") {
                    continue;
                }
                f.routes += 1;
            }
        }
    }
    if let Ok(c) = CString::new(SCRATCH_PATH) {
        // SAFETY: an all-zero statfs is a valid value for the call to fill.
        let mut st: libc::statfs = unsafe { std::mem::zeroed() };
        // SAFETY: c is a NUL-terminated path and st a valid statfs, both alive for the call.
        if unsafe { libc::statfs(c.as_ptr(), &mut st) } == 0 {
            // f_bsize is signed in glibc and unsigned in musl.
            #[allow(clippy::unnecessary_cast)]
            let block = st.f_bsize as i64;
            f.scratch_bytes = st.f_blocks as i64 * block;
        }
    }
    if let Ok(data) = fs::read_to_string("/proc/self/cgroup") {
        f.cgroup = data.trim().to_string();
    }
    f.host_paths_seen = PROBED_HOST_PATHS.iter().filter(|p| fs::symlink_metadata(p).is_ok()).map(|p| p.to_string()).collect();
    if let Ok(data) = fs::read_to_string("/proc/self/status")
        && let Some(v) = data.lines().find_map(|l| l.strip_prefix("CapEff:")) {
            f.cap_effective = v.trim().to_string();
        }
    f.scratch_writable = OpenOptions::new().write(true).create(true).truncate(true).mode(0o600).open(Path::new(SCRATCH_PATH).join("probe")).and_then(|mut p| p.write_all(b"probe")).is_ok();
    match serde_json::to_string(&f) {
        Ok(s) => {
            println!("{s}");
            0
        }
        Err(_) => FAILED,
    }
}

/// Makes a link in the workspace, at a clean relative path, to an absolute path inside the
/// sandbox.
fn make_link(rel: &str, target: &str) -> io::Result<()> {
    if !valid_link(rel, target) {
        return Err(io::Error::other(format!("{rel:?} to {target:?} is not a workspace link")));
    }
    let at = Path::new(WORKSPACE_PATH).join(rel);
    fs::DirBuilder::new().recursive(true).mode(0o755).create(at.parent().expect("a workspace link lies in a folder"))?;
    symlink(target, at)
}

/// Whether this process is in rack's sandbox: its host name is the sandbox's, and process 1 of
/// its PID namespace is bubblewrap, as only a namespace of the sandbox's own has it.
fn in_sandbox() -> bool {
    let mut name = [0u8; 256];
    // SAFETY: name is a buffer of the length given.
    if unsafe { libc::gethostname(name.as_mut_ptr().cast(), name.len()) } != 0 {
        return false;
    }
    let end = name.iter().position(|b| *b == 0).unwrap_or(name.len());
    if &name[..end] != SANDBOX_HOSTNAME.as_bytes() {
        return false;
    }
    let Ok(first) = fs::read("/proc/1/cmdline") else { return false };
    let program = first.split(|b| *b == 0).next().unwrap_or_default();
    Path::new(std::ffi::OsStr::new(std::str::from_utf8(program).unwrap_or_default())).file_name().is_some_and(|n| n == "bwrap")
}
