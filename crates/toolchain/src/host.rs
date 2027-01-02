//! What rack knows of the machine it runs on (specification section 1.3), and its state folders
//! (section 7.6).

use std::ffi::OsString;
use std::fs;
use std::io::{self, Read};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use rack_bazel::{Limits, PROBE_LIMITS, PROGRAMS_PATH, Sandbox};
use rack_failure::{Code, Error, Result};
use rack_transport::Cancel;

/// The distributions rack is tested on (section 1.3): ID and VERSION_ID of /etc/os-release, and the
/// name people know. rack runs on any other that has what a build needs.
pub const TESTED_HOSTS: [(&str, &str, &str); 3] = [("debian", "12", "Debian 12"), ("debian", "13", "Debian 13"), ("ubuntu", "24.04", "Ubuntu 24.04")];
/// What a build needs of the host's C libraries, each by the file GCC finds it as, with what has it:
/// the toolchain's Bazel runs on glibc, libstdc++ and libgcc, and GCC links with glibc's start files.
pub const HOST_LIBRARIES: [(&str, &str); 5] = [
    ("ld-linux-x86-64.so.2", "glibc (libc6)"),
    ("libc.so.6", "glibc (libc6)"),
    ("crt1.o", "glibc's development files (libc6-dev)"),
    ("libstdc++.so.6", "GCC's C++ library (libstdc++6)"),
    ("libgcc_s.so.1", "GCC's runtime library (libgcc-s1)"),
];
/// The first bubblewrap that can bound a tmpfs (--size), its major and minor version.
pub const MIN_BUBBLEWRAP: (u64, u64) = (0, 7);
/// The oldest macOS that rack supports.
pub const HOST_MACOS: u32 = 27;
/// The memory section 1.3 asks of a host: what a checked build of the example program needs. At
/// 12 jobs, the most confined operations run with, its largest operation peaked at 7.7 GiB, page
/// cache included; 12 GiB leaves the system and rack itself more than 4 GiB beside it.
pub const HOST_MEMORY_GIB: u64 = 12;
/// The memory rack asks of a host: a machine with 12 GiB reports somewhat less as MemTotal,
/// since firmware and kernel keep some, so 11 GiB passes.
pub const MIN_MEMORY_BYTES: u64 = 11 << 30;
/// The disk section 1.3 asks for, counting what rack already holds: free space and its installed
/// toolchains and cache together. A toolchain takes 4.4 GiB installed with its archive in the cache, what quick checks prepare of
/// it 1.1 GiB, and a build from nothing of the smallest crate writes 0.9 GiB while it runs (toolchain 0.33.440; 4.3 GiB with 0.27.376, which keeps
/// each proof's cache to the end). The rest is for larger ones, and
/// what they leave. Replacing a toolchain holds two at once, for which it has room too.
pub const HOST_FREE_GIB: u64 = 15;
/// [`HOST_FREE_GIB`] in bytes: free and held by rack together.
pub const MIN_FREE_BYTES: u64 = HOST_FREE_GIB << 30;
/// What the proof results and the quick checks that rack keeps leave, counted in the same way, before the oldest of them go.
pub const LEFT_BY_KEPT_BYTES: u64 = 10 << 30;

/// The least memory that Bazel plans its steps for. A step that reserves more than Bazel plans for runs by itself, so any figure lets every step run.
const LEAST_PLANNED: u64 = 1 << 30;
/// What a build on Linux takes besides its steps where its scratch is memory: the scratch, in which a large crate's build with toolchain 0.27.376
/// left 5.4 GiB, and Bazel itself, 0.6 GiB.
const BESIDE_WITH_SCRATCH: u64 = 6 << 30;
/// The same with the scratch on the disk: Bazel, and what the build leaves to the system.
const BESIDE_ON_LINUX: u64 = 2 << 30;
/// The same on a Mac, which swaps memory.
const BESIDE_ON_MAC: u64 = 1 << 30;

/// Finds a program.
pub type LookPath = Box<dyn Fn(&str) -> Option<PathBuf> + Send + Sync>;

/// Makes a sandbox, with the folder on the disk for its files ([`Dirs::scratches`]).
pub type MakeSandbox = Box<dyn Fn(&Path) -> Result<Sandbox> + Send + Sync>;

/// Measures the free space for this user on the file system that holds a folder.
pub type FreeBytes = Box<dyn Fn(&Path) -> io::Result<u64> + Send + Sync>;

/// What rack knows of the machine it runs on. Its files are read under `root`, which is "/"
/// except in tests.
pub struct Host {
    pub root: PathBuf,
    /// The operating system and architecture, as Go names them: linux, amd64.
    pub os: String,
    pub arch: String,
    /// Finds a program on this user's PATH, as rack finds bubblewrap.
    pub look_path: LookPath,
    /// Finds a program where a build does, in the sandbox.
    pub look_sandboxed: LookPath,
    /// The memory of a Mac, in bytes. Linux says it in a file.
    pub mac_memory: Box<dyn Fn() -> io::Result<u64> + Send + Sync>,
    /// The limit that rack's cgroups set on its memory, in bytes, if they do.
    pub memory_cap: Box<dyn Fn() -> Result<Option<u64>> + Send + Sync>,
    /// Prepares rack's delegated cgroups, and names the cgroup that holds them.
    pub cgroups: Box<dyn Fn() -> Result<PathBuf> + Send + Sync>,
    /// Makes the sandbox the doctor probes.
    pub sandbox: MakeSandbox,
    /// The limits the doctor's probe establishes, as far as this machine can give them.
    pub probe_limits: Limits,
    /// The free space for this user on the file system that holds a folder.
    pub free_bytes: FreeBytes,
}

#[cfg(target_os = "linux")]
fn cgroups() -> Result<PathBuf> {
    rack_bazel::delegated().map(|c| c.base.clone())
}

#[cfg(target_os = "macos")]
fn cgroups() -> Result<PathBuf> {
    Err(Error::new(Code::UnsupportedHost, "macOS has no cgroups").with("check", "cgroups"))
}

#[cfg(target_os = "linux")]
fn memory_cap() -> Result<Option<u64>> {
    rack_bazel::memory_cap()
}

#[cfg(target_os = "macos")]
fn memory_cap() -> Result<Option<u64>> {
    Ok(None)
}

#[cfg(target_os = "macos")]
fn mac_memory() -> io::Result<u64> {
    let (mut bytes, mut len) = (0u64, size_of::<u64>());
    // SAFETY: the name is a NUL-terminated string, and bytes has the length given.
    if unsafe { libc::sysctlbyname(c"hw.memsize".as_ptr(), (&raw mut bytes).cast(), &mut len, std::ptr::null_mut(), 0) } != 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(bytes)
}

#[cfg(target_os = "linux")]
fn mac_memory() -> io::Result<u64> {
    Err(io::Error::other("this host is no Mac"))
}

/// Go's name of an architecture.
fn go_arch(arch: &str) -> &str {
    match arch {
        "x86_64" => "amd64",
        "aarch64" => "arm64",
        "x86" => "386",
        other => other,
    }
}

impl Host {
    /// The machine rack runs on.
    pub fn system() -> Host {
        Host {
            root: PathBuf::from("/"),
            os: std::env::consts::OS.into(),
            arch: go_arch(std::env::consts::ARCH).into(),
            look_path: Box::new(|name| rack_bazel::look_path(name, &std::env::var_os("PATH").unwrap_or_default())),
            look_sandboxed: Box::new(|name| rack_bazel::look_path(name, PROGRAMS_PATH.as_ref())),
            mac_memory: Box::new(mac_memory),
            memory_cap: Box::new(memory_cap),
            cgroups: Box::new(cgroups),
            sandbox: Box::new(Sandbox::new),
            probe_limits: PROBE_LIMITS,
            free_bytes: Box::new(free_bytes),
        }
    }

    /// The platform this host is, as the platform list names it: `linux-x86_64`, `macos-arm64`.
    pub fn platform(&self) -> String {
        let cpu = match self.arch.as_str() {
            "amd64" => "x86_64",
            other => other,
        };
        format!("{}-{cpu}", self.os)
    }

    /// Whether a Mac has Apple's Command Line Tools, where the sandbox gives them to a build.
    pub(crate) fn has_developer_tools(&self) -> bool {
        self.file("Library/Developer/CommandLineTools/usr/bin/cc").exists()
    }

    fn file(&self, p: &str) -> PathBuf {
        self.root.join(p)
    }

    /// ID and VERSION_ID from /etc/os-release.
    pub(crate) fn os_release(&self) -> io::Result<(String, String)> {
        let data = fs::read_to_string(self.file("etc/os-release"))?;
        let (mut id, mut version) = (String::new(), String::new());
        for line in data.lines() {
            let Some((k, v)) = line.split_once('=') else { continue };
            let v = v.trim_matches(['"', '\'']).to_string();
            match k {
                "ID" => id = v,
                "VERSION_ID" => version = v,
                _ => {}
            }
        }
        Ok((id, version))
    }

    /// Whether this host is a Mac.
    pub fn is_mac(&self) -> bool {
        self.os == "macos"
    }

    /// The version of macOS, from the file in which the system names it.
    pub(crate) fn macos_version(&self) -> io::Result<String> {
        let data = fs::read_to_string(self.file("System/Library/CoreServices/SystemVersion.plist"))?;
        let version = data.split_once("<key>ProductVersion</key>").and_then(|(_, rest)| rest.split_once("<string>")).and_then(|(_, rest)| rest.split_once("</string>"));
        version.map(|(v, _)| v.trim().to_string()).ok_or_else(|| io::Error::other("SystemVersion.plist names no version"))
    }

    /// Checks that toolchains can run here: on Linux on x86-64 with AVX2, or on a Mac with Apple silicon.
    /// Whether one is out for this platform is the platform list's to say.
    pub fn check_cpu(&self) -> Result<()> {
        match self.platform().as_str() {
            rack_schema::MACOS_ARM64 => return Ok(()),
            rack_schema::LINUX_X86_64 => {}
            _ => return Err(Error::new(Code::UnsupportedHost, format!("this host is {}/{}; toolchains run on Linux on x86-64 with AVX2 and on a Mac with Apple silicon", self.os, self.arch)).with("check", "cpu")),
        }
        let data = fs::read_to_string(self.file("proc/cpuinfo")).map_err(|e| Error::wrap(Code::UnsupportedHost, e, "cannot read /proc/cpuinfo").with("check", "cpu"))?;
        let flags = data.lines().filter_map(|line| line.split_once(':')).find(|(k, _)| k.trim() == "flags");
        if flags.is_some_and(|(_, v)| v.split_whitespace().any(|f| f == "avx2")) {
            return Ok(());
        }
        Err(Error::new(Code::UnsupportedHost, "this CPU lacks AVX2, which the toolchain for Linux needs").with("check", "cpu"))
    }

    /// How much memory, in MiB, Bazel is to plan its steps for: what this machine has, or what rack's cgroup lets it have
    /// if that is less, without what a build within `limits` takes besides its steps, and no more than `most` bytes. What is free at the moment
    /// has no part in it, so it is the same from one build to the next.
    pub fn memory_to_plan(&self, limits: &Limits, most: Option<u64>) -> Result<i64> {
        let total = self.memory()?;
        let has = (self.memory_cap)()?.map_or(total, |cap| cap.min(total));
        let beside = match limits.scratch_bytes {
            _ if self.is_mac() => BESIDE_ON_MAC,
            Some(_) => BESIDE_WITH_SCRATCH,
            None => BESIDE_ON_LINUX,
        };
        let steps = has.saturating_sub(beside);
        Ok((most.map_or(steps, |most| steps.min(most)).max(LEAST_PLANNED) >> 20) as i64)
    }

    /// These limits as this machine can give them. On Linux that is no more memory than it has, or than rack's cgroups let it
    /// have. A Mac compresses and swaps memory, so a build there may hold more than there is.
    pub fn bounds(&self, limits: Limits) -> Result<Limits> {
        if self.is_mac() {
            return Ok(limits.within_mac(self.memory()?));
        }
        Ok(limits.within(self.memory()?, (self.memory_cap)()?))
    }

    fn memory(&self) -> Result<u64> {
        self.mem_total().map_err(|e| Error::wrap(Code::Io, e, "cannot read how much memory this computer has"))
    }

    pub(crate) fn mem_total(&self) -> io::Result<u64> {
        if self.is_mac() {
            return (self.mac_memory)();
        }
        let data = fs::read_to_string(self.file("proc/meminfo"))?;
        for line in data.split('\n') {
            if let Some(v) = line.strip_prefix("MemTotal:") {
                let fields: Vec<&str> = v.split_whitespace().collect();
                if fields.len() == 2 && fields[1] == "kB" {
                    let kb: u64 = fields[0].parse().map_err(io::Error::other)?;
                    return Ok(kb << 10);
                }
            }
        }
        Err(io::Error::other("/proc/meminfo has no MemTotal"))
    }

    /// Runs the program at `path` with `args`, returning its first line.
    pub(crate) fn tool(&self, cancel: &Cancel, path: &Path, args: &[&str]) -> std::result::Result<String, String> {
        let mut cmd = Command::new(path);
        cmd.args(args).env_clear().envs([("PATH", PROGRAMS_PATH), ("LANG", "C.UTF-8"), ("DBUS_SESSION_BUS_ADDRESS", "disabled:")]).stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::null());
        let shown = format!("{} {}", path.display(), args.join(" "));
        let (status, out) = run_bounded(&mut cmd, cancel, Duration::MAX).map_err(|e| format!("{shown} failed: {e}"))?;
        if !status.success() {
            return Err(format!("{shown} failed: {status}"));
        }
        Ok(String::from_utf8_lossy(&out).split('\n').next().unwrap_or("").trim().to_string())
    }
}

/// The free space for this user on the file system that holds `dir`, or its nearest existing
/// parent.
pub fn free_bytes(dir: &Path) -> io::Result<u64> {
    let mut dir = dir.to_path_buf();
    loop {
        match rack_transport::free_bytes(&dir) {
            Ok(n) => return Ok(n),
            Err(e) => match dir.parent() {
                Some(p) if p != dir => dir = p.to_path_buf(),
                _ => return Err(e),
            },
        }
    }
}

/// Runs `cmd` with its output piped and read, until it ends, `limit` passes, or `cancel` is
/// cancelled; then it is killed. It returns the status and what the command wrote to its stdout.
pub(crate) fn run_bounded(cmd: &mut Command, cancel: &Cancel, limit: Duration) -> io::Result<(std::process::ExitStatus, Vec<u8>)> {
    let mut child = cmd.spawn()?;
    let mut stdout = child.stdout.take();
    let reader = std::thread::spawn(move || {
        let mut out = Vec::new();
        if let Some(s) = stdout.as_mut() {
            let _ = s.read_to_end(&mut out);
        }
        out
    });
    let start = Instant::now();
    let status = loop {
        if let Some(status) = child.try_wait()? {
            break status;
        }
        if cancel.is_cancelled() || start.elapsed() >= limit {
            let _ = child.kill();
            let status = child.wait()?;
            let _ = reader.join();
            let why = if cancel.is_cancelled() { "it was cancelled" } else { "it ran past its time limit" };
            return Err(io::Error::other(format!("{why} ({status})")));
        }
        std::thread::sleep(Duration::from_millis(5));
    };
    let out = reader.join().unwrap_or_default();
    Ok((status, out))
}

/// rack's state folders (section 7.6), each the rattlerack folder under its XDG base.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Dirs {
    /// Holds the installed rack, the installed toolchains and their records.
    pub data: PathBuf,
    /// Holds the archive cache, the accepted catalogs, the trust state and what the checks for a
    /// newer rack found.
    pub cache: PathBuf,
    /// Holds config.json.
    pub config: PathBuf,
}

/// Go's filepath.Clean of an absolute path: no empty or "." segment, ".." resolved, no trailing
/// slash.
fn clean(p: &Path) -> PathBuf {
    let mut out = PathBuf::from("/");
    for c in p.components() {
        match c {
            std::path::Component::ParentDir => {
                out.pop();
            }
            std::path::Component::Normal(s) => out.push(s),
            _ => {}
        }
    }
    out
}

impl Dirs {
    /// Finds the state folders from XDG_DATA_HOME, XDG_CACHE_HOME and XDG_CONFIG_HOME, each
    /// defaulting under HOME as the XDG base directory specification says. A base that is set
    /// must be absolute.
    pub fn from_env(getenv: impl Fn(&str) -> Option<OsString>) -> Result<Dirs> {
        let base = |variable: &str, fallback: &str| -> Result<PathBuf> {
            let v = match getenv(variable).filter(|v| !v.is_empty()) {
                Some(v) => PathBuf::from(v),
                None => {
                    let home = getenv("HOME").filter(|h| !h.is_empty()).map(PathBuf::from).filter(|h| h.is_absolute());
                    let Some(home) = home else {
                        return Err(Error::new(Code::InvalidArgument, format!("neither {variable} nor an absolute HOME is set")));
                    };
                    home.join(fallback)
                }
            };
            if !v.is_absolute() {
                return Err(Error::new(Code::InvalidArgument, format!("{variable} is {:?}, not an absolute path", v.display().to_string())));
            }
            Ok(clean(&v).join("rattlerack"))
        };
        Ok(Dirs { data: base("XDG_DATA_HOME", ".local/share")?, cache: base("XDG_CACHE_HOME", ".cache")?, config: base("XDG_CONFIG_HOME", ".config")? })
    }

    /// What builds write while they run, each in a folder of its own.
    pub fn scratches(&self) -> PathBuf {
        self.cache.join("scratch")
    }

    pub fn toolchains(&self) -> PathBuf {
        self.data.join("toolchains")
    }

    pub fn toolchain(&self, id: &str) -> PathBuf {
        self.toolchains().join(id)
    }

    pub fn installs(&self) -> PathBuf {
        self.data.join("installs")
    }

    pub fn record(&self, id: &str) -> PathBuf {
        self.installs().join(format!("{id}.json"))
    }

    pub fn locks(&self) -> PathBuf {
        self.data.join("locks")
    }

    pub fn store_lock(&self) -> PathBuf {
        self.locks().join("store.lock")
    }

    pub fn use_lock(&self, id: &str) -> PathBuf {
        self.locks().join(format!("toolchain-{id}.lock"))
    }

    /// The programs that `rack install` built: a folder of each, with a folder of each of its versions.
    pub fn programs(&self) -> PathBuf {
        self.data.join("programs")
    }

    /// Held by whoever installs, uninstalls or clears the program `name`.
    pub fn program_lock(&self, name: &str) -> PathBuf {
        self.locks().join(format!("program-{name}.lock"))
    }

    /// Where `rack install` builds each program, and leaves the logs of a build that failed.
    pub fn installing(&self) -> PathBuf {
        self.cache.join("installing")
    }

    /// The folder of the installed rack and of the commands of installed programs, which `rack setup` puts on PATH.
    pub fn bin(&self) -> PathBuf {
        self.data.join("bin")
    }

    /// What `rack setup` did.
    pub fn setup_record(&self) -> PathBuf {
        self.data.join("setup.json")
    }

    pub fn setup_lock(&self) -> PathBuf {
        self.locks().join("setup.lock")
    }

    /// What the checks for a newer rack found.
    pub fn update_state(&self) -> PathBuf {
        self.cache.join("self-update.json")
    }

    /// What rack last told or asked of promoted toolchains.
    pub fn promoted_state(&self) -> PathBuf {
        self.cache.join("promoted-toolchain.json")
    }

    /// What the last background check printed.
    pub fn update_log(&self) -> PathBuf {
        self.cache.join("self-update.log")
    }

    /// When rack last said that an installed program was revoked.
    pub fn revoked_told(&self) -> PathBuf {
        self.cache.join("revoked-told")
    }

    /// What quick checks read of each toolchain, made from it (section 7.6).
    pub fn prepared(&self) -> PathBuf {
        self.cache.join("prepared")
    }

    /// The proof results kept for reuse (section 7.6).
    pub fn proofs(&self) -> PathBuf {
        self.cache.join("proofs")
    }

    /// Where each project's home is, and the copies of its files that nothing clears (section 8.3).
    pub fn homes(&self) -> rack_project::Homes {
        rack_project::Homes { projects: self.cache.join("projects"), replaced: self.data.join("replaced") }
    }

    pub fn cas(&self) -> PathBuf {
        self.cache.join("cas")
    }

    pub fn config_file(&self) -> PathBuf {
        self.config.join("config.json")
    }

    /// What rack holds on disk: the bytes of every file of its installed toolchains, of its cache, of
    /// what quick checks prepared and of what it keeps for each project. The proof results kept for reuse are left out: they are the first
    /// to go when room is short, and [`Dirs::proof_bytes`] counts them.
    /// A folder that does not exist holds none.
    pub fn held_bytes(&self) -> io::Result<u64> {
        [self.toolchains(), self.cas(), self.prepared(), self.homes().projects].iter().map(|root| rack_project::bytes_under(root)).sum()
    }

    /// The bytes of the proof results kept for reuse.
    pub fn proof_bytes(&self) -> io::Result<u64> {
        rack_project::bytes_under(&self.proofs())
    }
}
