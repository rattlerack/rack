//! rack doctor (specification section 8.2, F19): each host prerequisite of section 1.3, the
//! trust state and the selected toolchain.

use rack_failure::Code;
use rack_transport::Cancel;

use crate::host::{HOST_FREE_GIB, HOST_MEMORY_GIB, HOST_OS, HOST_OS_VERSION, MIN_FREE_BYTES, MIN_MEMORY_BYTES};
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

fn gib(n: u64) -> String {
    format!("{:.1} GiB", n as f64 / (1u64 << 30) as f64)
}

impl Manager {
    /// Checks each host prerequisite of section 1.3, the trust state and the selected toolchain
    /// (section 8.2). It installs nothing and changes nothing but a sandbox's own cgroup, which
    /// it removes. Before any toolchain is installed, the toolchain check is not applicable, which is not a
    /// failure.
    pub fn doctor(&self, cancel: &Cancel) -> Report {
        let h = &self.host;
        let mut r = Report { host: HostInfo { os: h.os.clone(), arch: h.arch.clone() }, toolchain: None, checks: Vec::new() };
        let add = |r: &mut Report, name: &str, status: &str, message: String| r.checks.push(Check { name: name.into(), status: status.into(), message });

        // The operating system.
        match h.os_release() {
            Err(e) => add(&mut r, "os", FAIL, format!("cannot read /etc/os-release: {e}")),
            Ok((id, version)) if h.os != "linux" || id != HOST_OS || version != HOST_OS_VERSION => {
                add(&mut r, "os", FAIL, format!("this host runs {id} {version} ({}); rack supports Ubuntu {HOST_OS_VERSION}", h.os))
            }
            Ok((id, version)) => {
                r.host.os = format!("{id} {version}");
                add(&mut r, "os", PASS, format!("Ubuntu {version}"));
            }
        }
        // The CPU.
        match h.check_cpu() {
            Err(e) => add(&mut r, "cpu", FAIL, e.to_string()),
            Ok(()) => add(&mut r, "cpu", PASS, "x86-64 with AVX2".into()),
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
        // The host tools a build uses.
        for (name, program) in [("bash", "bash"), ("gcc", "gcc")] {
            match h.tool(cancel, program, &["--version"]) {
                Err(e) => add(&mut r, name, FAIL, e),
                Ok(line) => add(&mut r, name, PASS, line),
            }
        }
        let missing: Vec<&str> = ["cat", "cp", "env", "ln", "mkdir", "mv", "rm", "sha256sum"].into_iter().filter(|p| (h.look_path)(p).is_none()).collect();
        if missing.is_empty() {
            add(&mut r, "coreutils", PASS, "the coreutils a build uses are on PATH".into());
        } else {
            add(&mut r, "coreutils", FAIL, format!("{} not on PATH: install coreutils", missing.join(", ")));
        }
        let bwrap = h.tool(cancel, "bwrap", &["--version"]);
        match &bwrap {
            Err(_) => add(&mut r, "bubblewrap", FAIL, "bubblewrap (bwrap) is not installed: install the bubblewrap package".into()),
            Ok(line) => add(&mut r, "bubblewrap", PASS, line.clone()),
        }
        // The sandbox: delegated cgroups, then a probe of its confinement.
        let cgroups = (h.cgroups)();
        match &cgroups {
            Ok(c) => add(&mut r, "cgroups", PASS, format!("delegated cgroup v2 {} with memory, pids and cpu", c.base.display())),
            Err(e) => add(&mut r, "cgroups", FAIL, e.to_string()),
        }
        if bwrap.is_err() || cgroups.is_err() {
            add(&mut r, "sandbox", FAIL, "cannot confine a build without bubblewrap and delegated cgroups".into());
        } else {
            match (h.sandbox)().and_then(|s| s.probe(cancel, h.probe_limits)) {
                Err(e) => add(&mut r, "sandbox", FAIL, e.to_string()),
                Ok(facts) => add(&mut r, "sandbox", PASS, format!("user, mount, PID, IPC, UTS, cgroup and network namespaces; {facts}")),
            }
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
                match self.use_toolchain(&def) {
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
}
