//! rack doctor (specification section 8.2, F19): each host prerequisite of section 1.3, the
//! trust state and the selected toolchain.

use rack_failure::Code;
use rack_transport::Cancel;

use crate::host::{HOST_FREE_GIB, HOST_LIBRARIES, HOST_MACOS, HOST_MEMORY_GIB, Host, MIN_BUBBLEWRAP, MIN_FREE_BYTES, MIN_MEMORY_BYTES, TESTED_HOSTS};
use crate::smoke::smoke;
use crate::store::Manager;

/// A check passed.
pub const PASS: &str = "pass";
/// A check found something the user should know, which is no failure.
pub const WARNING: &str = "warning";
/// A check failed.
pub const FAIL: &str = "fail";
/// A check that does not apply yet, which is no failure.
pub const NOT_APPLICABLE: &str = "not-applicable";

/// One check of rack doctor.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Check {
    pub name: String,
    pub status: String,
    pub message: String,
}

/// The host the doctor checked.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HostInfo {
    pub os: String,
    pub arch: String,
}

/// rack doctor's result.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Report {
    pub host: HostInfo,
    pub toolchain: Option<String>,
    pub checks: Vec<Check>,
}

impl Report {
    /// The checks that failed.
    pub fn failed(&self) -> Vec<&Check> {
        self.checks.iter().filter(|c| c.status == FAIL).collect()
    }

    /// The check of this name.
    pub fn check(&self, name: &str) -> Option<&Check> {
        self.checks.iter().find(|c| c.name == name)
    }
}

/// The major and minor version that ends a program's version line, as `bubblewrap 0.9.0`. A line
/// that ends otherwise gives none, and the sandbox's probe decides.
fn version_of(line: &str) -> Option<(u64, u64)> {
    let mut parts = line.split_whitespace().last()?.split('.');
    Some((parts.next()?.parse().ok()?, parts.next()?.parse().ok()?))
}

fn gib(n: u64) -> String {
    format!("{:.1} GiB", n as f64 / (1u64 << 30) as f64)
}

fn add(r: &mut Report, name: &str, status: &str, message: String) {
    r.checks.push(Check { name: name.into(), status: status.into(), message });
}

fn add_macos(r: &mut Report, h: &Host) {
    match h.macos_version() {
        Err(e) => add(r, "os", FAIL, format!("cannot read this Mac's version: {e}")),
        Ok(version) => {
            let major: u32 = version.split('.').next().and_then(|n| n.parse().ok()).unwrap_or(0);
            r.host.os = format!("macos {version}");
            if major < HOST_MACOS {
                add(r, "os", FAIL, format!("this Mac runs macOS {version}; rack supports macOS {HOST_MACOS} and later"));
            } else {
                add(r, "os", PASS, format!("macOS {version}"));
            }
        }
    }
}

impl Manager {
    /// Checks each host prerequisite of section 1.3, the trust state and the selected toolchain
    /// (section 8.2). It installs nothing and changes nothing but a sandbox's own cgroup, which
    /// it removes. Before any toolchain is installed, the toolchain check is not applicable, which is not a
    /// failure.
    pub fn doctor(&self, cancel: &Cancel) -> Report {
        let h = &self.host;
        let mut r = Report { host: HostInfo { os: h.os.clone(), arch: h.arch.clone() }, toolchain: None, checks: Vec::new() };

        // The operating system. A distribution is no prerequisite: each thing a build needs has its
        // own check below.
        let tested = TESTED_HOSTS.map(|(_, _, name)| name).join(", ");
        match h.os_release() {
            _ if h.is_mac() => add_macos(&mut r, h),
            _ if h.os != "linux" => add(&mut r, "os", FAIL, format!("this host runs {}; rack runs on Linux and on a Mac", h.os)),
            Err(e) => add(&mut r, "os", WARNING, format!("a Linux that does not say which it is (/etc/os-release: {e}); rack is tested on {tested}")),
            Ok((id, version)) => {
                r.host.os = format!("{id} {version}").trim().to_string();
                match TESTED_HOSTS.iter().find(|(i, v, _)| *i == id && *v == version) {
                    Some((_, _, name)) => add(&mut r, "os", PASS, name.to_string()),
                    None => {
                        let message = format!("{}, on which rack is not tested; it is on {tested}. The other checks say whether this host has what a build needs", r.host.os);
                        add(&mut r, "os", WARNING, message)
                    }
                }
            }
        }
        // The CPU.
        match h.check_cpu() {
            Err(e) => add(&mut r, "cpu", FAIL, e.to_string()),
            Ok(()) => add(&mut r, "cpu", PASS, if h.platform() == rack_schema::MACOS_ARM64 { "Apple silicon" } else { "x86-64 with AVX2" }.into()),
        }
        // Memory.
        match h.mem_total() {
            Err(e) => add(&mut r, "memory", FAIL, format!("cannot read the memory size: {e}")),
            Ok(total) if total < MIN_MEMORY_BYTES => add(&mut r, "memory", FAIL, format!("this host has {} of memory; a checked build needs {HOST_MEMORY_GIB} GiB", gib(total))),
            Ok(total) => add(&mut r, "memory", PASS, gib(total)),
        }
        // Disk. What rack needs is counted with what it already holds: an installed toolchain and the
        // cache are part of the room asked for, not added to it.
        let data = &self.dirs.data;
        match ((h.free_bytes)(data), self.dirs.held_bytes()) {
            (Err(e), _) => add(&mut r, "disk", FAIL, format!("cannot measure the free space at {}: {e}", data.display())),
            (_, Err(e)) => add(&mut r, "disk", FAIL, format!("cannot measure what rack holds: {e}")),
            (Ok(free), Ok(held)) if free + held < MIN_FREE_BYTES => {
                // Kept proof results are not what rack needs, and may be what is in its way.
                let kept = match self.dirs.proof_bytes() {
                    Ok(0) => String::new(),
                    Ok(kept) => format!(". The proof results it keeps for reuse take {} more, and `rack proofs remove --all` frees that", gib(kept)),
                    Err(e) => format!(". The proof results it keeps for reuse cannot be measured: {e}"),
                };
                add(&mut r, "disk", FAIL, format!("{} is free at {} and rack holds {}; rack needs {HOST_FREE_GIB} GiB in all{kept}", gib(free), data.display(), gib(held)))
            }
            (Ok(free), Ok(held)) => add(&mut r, "disk", PASS, format!("{} free at {}, and rack holds {}", gib(free), data.display(), gib(held))),
        }
        if h.is_mac() {
            // Bazel sets up its C rules by them, and a build finds the system's compiler there.
            if h.has_developer_tools() {
                add(&mut r, "developer-tools", PASS, "Apple's Command Line Tools".into());
            } else {
                add(&mut r, "developer-tools", FAIL, "Apple's Command Line Tools are not installed: run `xcode-select --install`".into());
            }
            // What confines a build there is one thing, and the probe makes it whole.
            match (h.sandbox)(&self.dirs.scratches()).and_then(|s| s.probe(cancel, h.bounds(h.probe_limits)?)) {
                Err(e) => add(&mut r, "sandbox", FAIL, e.to_string()),
                Ok(facts) => add(&mut r, "sandbox", PASS, format!("the system's own: no file, network, service or process of yours in reach; {facts}")),
            }
        } else {
            self.check_linux_tools(cancel, &mut r);
        }
        // The trust state, under the trust root this build embeds, which the user compares with
        // the key fingerprint published with the release (S02), and whether its registry asks for a
        // second person's review of each can.
        let root = format!("registry {} at {}, key {}, can review {}", self.root.registry_id, self.root.origin, self.root.key_id(), self.root.review.as_str());
        match self.trust_store().current() {
            Err(e) if e.code == Code::CacheMiss => add(&mut r, "trust-state", NOT_APPLICABLE, format!("{root}; no catalog has been fetched yet")),
            Err(e) => add(&mut r, "trust-state", FAIL, format!("{root}; {e}")),
            Ok(cat) => match cat.age_warning(self.now()) {
                Some(warning) => add(&mut r, "trust-state", WARNING, format!("{root}; {warning}")),
                None => add(
                    &mut r,
                    "trust-state",
                    PASS,
                    format!(
                        "{root}; catalog {}, issued {}; rack learns of later revocations only when it fetches a newer catalog",
                        cat.parsed.sequence,
                        rack_schema::format_time(cat.parsed.issued_at)
                    ),
                ),
            },
        }
        // The selected toolchain, and its tools.
        match self.default_toolchain() {
            Err(e) => add(&mut r, "toolchain", FAIL, e.to_string()),
            Ok(None) => match self.has_records() {
                Ok(true) => add(&mut r, "toolchain", NOT_APPLICABLE, "no default toolchain is selected: run `rack toolchain default ID`".into()),
                Ok(false) => add(&mut r, "toolchain", NOT_APPLICABLE, "no toolchain is installed".into()),
                Err(e) => add(&mut r, "toolchain", FAIL, e.to_string()),
            },
            Ok(Some(def)) => {
                r.toolchain = Some(def.clone());
                match self.use_toolchain(cancel, &def) {
                    Err(e) => add(&mut r, "toolchain", FAIL, e.to_string()),
                    Ok(inst) => {
                        let checked = smoke(cancel, &inst.dir, &inst.manifest);
                        let bazel = inst.manifest.bazel_version.clone();
                        let _ = inst.release();
                        match checked {
                            Err(e) => add(&mut r, "toolchain", FAIL, e.to_string()),
                            Ok(()) => add(&mut r, "toolchain", PASS, format!("toolchain {def} verified; Bazel {bazel}, the compiler and AnTT run")),
                        }
                    }
                }
            }
        }
        r
    }

    /// The host tools a build uses on Linux, and what confines it there.
    fn check_linux_tools(&self, cancel: &Cancel, r: &mut Report) {
        let h = &self.host;
        // The host tools a build uses, where the sandbox has them.
        for name in ["bash", "gcc"] {
            match (h.look_sandboxed)(name).map(|path| h.tool(cancel, &path, &["--version"])) {
                None => add(r, name, FAIL, format!("{name} is not in /usr/bin or /bin, where a build finds it: install the {name} package")),
                Some(Err(e)) => add(r, name, FAIL, format!("{e}: install the {name} package again")),
                Some(Ok(line)) => add(r, name, PASS, line),
            }
        }
        // The C libraries, where GCC finds them: it answers with a path, or with the bare name of a
        // file it does not find.
        match (h.look_sandboxed)("gcc") {
            None => add(r, "libraries", FAIL, "cannot look for the C libraries a build needs without gcc".into()),
            Some(gcc) => {
                let mut missing: Vec<String> = Vec::new();
                let mut failed = None;
                for (file, from) in HOST_LIBRARIES {
                    match h.tool(cancel, &gcc, &[&format!("-print-file-name={file}")]) {
                        Ok(path) if path.starts_with('/') => {}
                        Ok(_) => missing.push(format!("{file} of {from}")),
                        Err(e) => failed = Some(e),
                    }
                }
                match failed {
                    Some(e) => add(r, "libraries", FAIL, e),
                    None if missing.is_empty() => add(r, "libraries", PASS, "glibc with its development files, libstdc++ and libgcc".into()),
                    None => add(r, "libraries", FAIL, format!("GCC does not find {}: install the packages named, as Debian and Ubuntu call them", missing.join(", "))),
                }
            }
        }
        let missing: Vec<&str> = ["cat", "cp", "env", "ln", "mkdir", "mv", "rm", "sha256sum"].into_iter().filter(|p| (h.look_sandboxed)(p).is_none()).collect();
        if missing.is_empty() {
            add(r, "coreutils", PASS, "the coreutils a build uses are in /usr/bin or /bin".into());
        } else {
            add(r, "coreutils", FAIL, format!("{} not in /usr/bin or /bin, where a build finds them: install the coreutils package", missing.join(", ")));
        }
        let bwrap = match (h.look_path)("bwrap") {
            None => Err("bubblewrap (bwrap) is not on PATH: install the bubblewrap package".to_string()),
            Some(path) => h.tool(cancel, &path, &["--version"]),
        };
        match &bwrap {
            Err(e) => add(r, "bubblewrap", FAIL, e.clone()),
            Ok(line) if version_of(line).is_some_and(|v| v < MIN_BUBBLEWRAP) => {
                let (major, minor) = MIN_BUBBLEWRAP;
                add(r, "bubblewrap", FAIL, format!("this is {line}, which cannot bound a sandbox's scratch: install bubblewrap {major}.{minor} or later"))
            }
            Ok(line) => add(r, "bubblewrap", PASS, line.clone()),
        }
        // The sandbox: delegated cgroups, then a probe of its confinement.
        let cgroups = (h.cgroups)();
        match &cgroups {
            Ok(c) => add(r, "cgroups", PASS, format!("delegated cgroup v2 {} with memory, pids and cpu", c.display())),
            Err(e) => add(r, "cgroups", FAIL, e.to_string()),
        }
        if bwrap.is_err() || cgroups.is_err() {
            add(r, "sandbox", FAIL, "cannot confine a build without bubblewrap and delegated cgroups".into());
        } else {
            match (h.sandbox)(&self.dirs.scratches()).and_then(|s| s.probe(cancel, h.bounds(h.probe_limits)?)) {
                Err(e) => add(r, "sandbox", FAIL, e.to_string()),
                Ok(facts) => add(r, "sandbox", PASS, format!("user, mount, PID, IPC, UTS, cgroup and network namespaces; {facts}")),
            }
        }
    }
}
