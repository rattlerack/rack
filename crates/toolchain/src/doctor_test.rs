//! rack's tests of rack doctor.

use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};

use rack_bazel::{Limits, MemoryBy};
use rack_failure::{Code, Error};
use rack_registrytest::SyntheticToolchain;
use rack_schema::Status;
use rack_transport::Cancel;

use super::*;
use crate::store_test::{Fixture, fake_host};

/// The file, in a fake host's folder, that lists what its GCC does not find.
const NOT_FOUND: &str = "gcc-does-not-find";

/// A fake host whose programs are the scripts in a folder of its own, and whose sandbox fails
/// with `no_sandbox`.
fn doctor_host(root: &Path, programs: &[&str], no_sandbox: &'static str) -> Host {
    let mut h = fake_host(&root.join("host"), "avx avx2");
    let bin = root.join("bin");
    let _ = fs::remove_dir_all(&bin);
    fs::create_dir_all(&bin).unwrap();
    for p in programs {
        let path = bin.join(p);
        // GCC answers where it finds a file; this one finds each it is asked for but NOT_FOUND's.
        let script = format!("#!/bin/sh\ncase $1 in\n-print-file-name=*) f=${{1#*=}}; grep -qxF \"$f\" '{}' 2>/dev/null || f=/lib/$f; echo \"$f\" ;;\n*) echo '{p} 1.0' ;;\nesac\n", root.join(NOT_FOUND).display());
        fs::write(&path, script).unwrap();
        fs::set_permissions(&path, fs::Permissions::from_mode(0o755)).unwrap();
    }
    let look = move |name: &str| -> Option<PathBuf> {
        let p = bin.join(name);
        p.exists().then_some(p)
    };
    h.look_path = Box::new(look.clone());
    h.look_sandboxed = Box::new(look);
    h.sandbox = Box::new(move |_| Err(Error::new(Code::UnsupportedHost, no_sandbox)));
    h
}

const ALL_PROGRAMS: [&str; 11] = ["bash", "gcc", "bwrap", "cat", "cp", "env", "ln", "mkdir", "mv", "rm", "sha256sum"];

fn without(drop: &str) -> Vec<&'static str> {
    ALL_PROGRAMS.iter().copied().filter(|p| *p != drop).collect()
}

fn check_of(r: &Report, name: &str) -> Check {
    r.check(name).cloned().unwrap_or_default()
}

// Each prerequisite of section 1.3 that is missing fails its check, named, and only that one
// among the host's own checks.
#[test]
fn doctor_names_each_missing_prerequisite() {
    const NO_SANDBOX: &str = "rack's cgroup /x is not delegated to this user";
    type Setup = fn(&mut Fixture);
    let cases: [(&str, Setup); 7] = [
        ("os", |f| f.m.host.os = "darwin".into()),
        ("cpu", |f| fs::write(f.m.host.root.join("proc/cpuinfo"), "flags\t: fpu sse2 avx\n").unwrap()),
        ("memory", |f| fs::write(f.m.host.root.join("proc/meminfo"), "MemTotal:        8388608 kB\n").unwrap()),
        ("bash", |f| f.m.host = doctor_host(&f.home.path().join("doctor"), &without("bash"), NO_SANDBOX)),
        ("gcc", |f| f.m.host = doctor_host(&f.home.path().join("doctor"), &without("gcc"), NO_SANDBOX)),
        ("coreutils", |f| f.m.host = doctor_host(&f.home.path().join("doctor"), &without("cp"), NO_SANDBOX)),
        ("bubblewrap", |f| f.m.host = doctor_host(&f.home.path().join("doctor"), &without("bwrap"), NO_SANDBOX)),
    ];
    for (check, setup) in cases {
        let mut f = Fixture::new("doctor-missing");
        f.m.host = doctor_host(&f.home.path().join("doctor"), &ALL_PROGRAMS, NO_SANDBOX);
        setup(&mut f);
        let r = f.m.doctor(&Cancel::new());
        let got = check_of(&r, check);
        assert!(got.status == FAIL && !got.message.is_empty(), "{check}: {got:?}");
        for other in ["os", "cpu", "memory", "bash", "gcc", "libraries", "coreutils", "bubblewrap"] {
            // A CPU is checked for Linux alone, and only GCC says where the libraries are.
            if other != check && !matches!((check, other), ("os", "cpu") | ("gcc", "libraries")) {
                assert_eq!(check_of(&r, other).status, PASS, "{check}: {other} failed too: {:?}", check_of(&r, other));
            }
        }
        // The cgroups of this fake host are not delegated: that fails too, named, and the
        // sandbox cannot run.
        if check != "bubblewrap" {
            let c = check_of(&r, "cgroups");
            assert!(c.status == FAIL && c.message.contains("delegated"), "{check}: cgroups: {c:?}");
        }
        assert_eq!(check_of(&r, "sandbox").status, FAIL, "{check}: sandbox");
    }
}

// A distribution is no prerequisite: those rack is tested on pass, and any other Linux is a warning
// that names it and them, never a failure.
#[test]
fn doctor_refuses_no_linux_by_its_name() {
    let cases = [
        ("ID=ubuntu\nVERSION_ID=\"24.04\"\n", PASS, "Ubuntu 24.04"),
        ("ID=debian\nVERSION_ID=\"12\"\n", PASS, "Debian 12"),
        ("ID=debian\nVERSION_ID=\"13\"\n", PASS, "Debian 13"),
        ("ID=debian\nVERSION_ID=\"11\"\n", WARNING, "debian 11"),
        ("ID=fedora\nVERSION_ID=43\n", WARNING, "fedora 43"),
        ("ID=arch\n", WARNING, "arch,"),
    ];
    for (release, status, says) in cases {
        let mut f = Fixture::new("doctor-os");
        f.m.host = doctor_host(&f.home.path().join("doctor"), &ALL_PROGRAMS, "no sandbox here");
        fs::write(f.m.host.root.join("etc/os-release"), release).unwrap();
        let got = check_of(&f.m.doctor(&Cancel::new()), "os");
        assert!(got.status == status && got.message.contains(says), "{release:?}: {got:?}, want {status} naming {says}");
        if status == WARNING {
            assert!(["Debian 12", "Debian 13", "Ubuntu 24.04"].iter().all(|t| got.message.contains(t)), "{release:?} names no tested host: {got:?}");
        }
    }
}

// Each C library a build needs that GCC does not find fails the check, with the package that has
// it: gcc can be installed without libc6-dev.
#[test]
fn doctor_names_each_missing_library() {
    for (file, package) in [("ld-linux-x86-64.so.2", "libc6"), ("crt1.o", "libc6-dev"), ("libstdc++.so.6", "libstdc++6"), ("libgcc_s.so.1", "libgcc-s1")] {
        let mut f = Fixture::new("doctor-libraries");
        let root = f.home.path().join("doctor");
        f.m.host = doctor_host(&root, &ALL_PROGRAMS, "no sandbox here");
        fs::write(root.join(NOT_FOUND), format!("{file}\n")).unwrap();
        let r = f.m.doctor(&Cancel::new());
        let got = check_of(&r, "libraries");
        assert!(got.status == FAIL && got.message.contains(file) && got.message.contains(&format!("({package})")), "{file}: {got:?}");
        assert_eq!(check_of(&r, "gcc").status, PASS, "{file}: gcc");
    }
}

// A bubblewrap that cannot bound a tmpfs is named with the version to install.
#[test]
fn doctor_names_an_old_bubblewrap() {
    for (version, pass) in [("0.6.3", false), ("0.7.0", true), ("0.12.0", true), ("1.0", true)] {
        let mut f = Fixture::new("doctor-bubblewrap");
        let root = f.home.path().join("doctor");
        f.m.host = doctor_host(&root, &ALL_PROGRAMS, "no sandbox here");
        fs::write(root.join("bin/bwrap"), format!("#!/bin/sh\necho 'bubblewrap {version}'\n")).unwrap();
        let got = check_of(&f.m.doctor(&Cancel::new()), "bubblewrap");
        if pass {
            assert_eq!(got.status, PASS, "{version}: {got:?}");
        } else {
            assert!(got.status == FAIL && got.message.contains(version) && got.message.contains("0.7 or later"), "{version}: {got:?}");
        }
    }
}

// A kernel without cgroup.kill, which is older than Linux 5.14, is named: here the delegated cgroup
// is a plain folder, which takes the limits and has no such file.
#[cfg(target_os = "linux")]
#[test]
fn doctor_names_an_old_kernel() {
    let mut f = Fixture::new("doctor-kernel");
    f.m.host = doctor_host(&f.home.path().join("doctor"), &ALL_PROGRAMS, "");
    let base = f.home.path().join("cgroup");
    fs::create_dir(&base).unwrap();
    let cgroups = std::sync::Arc::new(rack_bazel::Cgroups::at(base.clone()));
    f.m.host.cgroups = Box::new(move || Ok(base.clone()));
    f.m.host.sandbox = Box::new(move |scratches| Ok(rack_bazel::Sandbox { bwrap: "/nonexistent".into(), self_exe: "/nonexistent".into(), cgroups: cgroups.clone(), scratches: scratches.into() }));
    let r = f.m.doctor(&Cancel::new());
    assert_eq!(check_of(&r, "cgroups").status, PASS);
    let got = check_of(&r, "sandbox");
    assert!(got.status == FAIL && got.message.contains("Linux 5.14 or later"), "{got:?}");
}

// Root's sandbox does not pass a folder that is closed, though root does: the doctor names that folder for rack's own
// program and for the toolchain, and does not say that the sandbox fails to hold. The test is root in a user namespace.
#[cfg(target_os = "linux")]
#[test]
fn doctor_names_a_folder_closed_to_roots_sandbox() {
    const INSIDE: &str = "RACK_TEST_AS_ROOT";
    if std::env::var_os(INSIDE).is_none() {
        let as_root = |program: &Path, args: &[&str]| std::process::Command::new("unshare").args(["--user", "--map-root-user"]).arg(program).args(args).env(INSIDE, "1").output();
        if !as_root(Path::new("true"), &[]).is_ok_and(|o| o.status.success()) {
            println!("skipped: this host gives a test no user namespace of its own");
            return;
        }
        let out = as_root(&std::env::current_exe().unwrap(), &["--exact", "doctor_test::doctor_names_a_folder_closed_to_roots_sandbox", "--nocapture"]).unwrap();
        let said = String::from_utf8_lossy(&out.stdout);
        assert!(out.status.success() && said.contains("1 passed"), "{said}{}", String::from_utf8_lossy(&out.stderr));
        return;
    }
    let mut f = Fixture::new("doctor-closed");
    let c = Cancel::new();
    f.publish(&SyntheticToolchain::new("0.1.0"), Status::Active);
    f.m.install(&c, "0.1.0").unwrap();
    f.m.set_default(&c, "0.1.0").unwrap();
    f.m.host = doctor_host(&f.home.path().join("doctor"), &ALL_PROGRAMS, "");
    let base = f.home.path().join("cgroup");
    fs::create_dir(&base).unwrap();
    let bin = f.home.path().join("bin");
    fs::create_dir(&bin).unwrap();
    let rack = bin.join("rack");
    fs::write(&rack, "").unwrap();
    fs::set_permissions(&rack, fs::Permissions::from_mode(0o755)).unwrap();
    let cgroups = std::sync::Arc::new(rack_bazel::Cgroups::at(base.clone()));
    f.m.host.cgroups = Box::new(move || Ok(base.clone()));
    let program = rack.clone();
    f.m.host.sandbox = Box::new(move |scratches| Ok(rack_bazel::Sandbox { bwrap: "/nonexistent".into(), self_exe: program.clone(), cgroups: cgroups.clone(), scratches: scratches.into() }));
    let toolchain = f.m.dirs.toolchain("0.1.0");
    let store = toolchain.parent().unwrap().to_path_buf();
    let mode = |dir: &Path, mode| fs::set_permissions(dir, fs::Permissions::from_mode(mode)).unwrap();

    let closed = |r: &Report, check: &str, what: &Path, dir: &Path| {
        let got = check_of(r, check);
        got.status == FAIL && got.message.starts_with(&format!("the sandbox cannot use {}, as {} is closed to it", what.display(), dir.display()))
    };
    let r = f.m.doctor(&c);
    assert!(!closed(&r, "sandbox", &rack, &bin) && check_of(&r, "toolchain").status == PASS, "open folders: {:?}", r.checks);
    mode(&bin, 0);
    mode(&store, 0);
    let r = f.m.doctor(&c);
    mode(&bin, 0o700);
    mode(&store, 0o700);
    assert!(closed(&r, "sandbox", &rack, &bin) && closed(&r, "toolchain", &toolchain, &store), "{:?}", r.checks);
}

// The build's tools count only where the sandbox has them: one elsewhere on the user's PATH is not
// there when a build runs.
#[test]
fn doctor_looks_for_tools_where_a_build_does() {
    let mut f = Fixture::new("doctor-sandboxed");
    f.m.host = doctor_host(&f.home.path().join("doctor"), &ALL_PROGRAMS, "no sandbox here");
    f.m.host.look_sandboxed = Box::new(|_| None);
    let r = f.m.doctor(&Cancel::new());
    for name in ["bash", "gcc", "coreutils"] {
        let got = check_of(&r, name);
        assert!(got.status == FAIL && got.message.contains("/usr/bin"), "{name}: {got:?}");
    }
    assert_eq!(check_of(&r, "bubblewrap").status, PASS, "bubblewrap is found on PATH");
}

// A Mac is checked for what a build needs there: Linux's tools and cgroups are not asked for.
#[test]
fn doctor_checks_a_mac_for_what_a_mac_needs() {
    let version = |v: &str| format!("<plist><dict><key>ProductName</key><string>macOS</string>\n<key>ProductVersion</key>\n<string>{v}</string></dict></plist>");
    for (v, memory, tools, wrong) in
        [("27.2.1", 16u64, true, vec!["sandbox"]), ("26.6", 16, true, vec!["os", "sandbox"]), ("28.0", 8, true, vec!["memory", "sandbox"]), ("27.0", 16, false, vec!["developer-tools", "sandbox"])]
    {
        let mut f = Fixture::new("doctor-mac");
        let mut h = doctor_host(&f.home.path().join("doctor"), &[], "this macOS has no sandbox-exec");
        (h.os, h.arch, h.mac_memory) = ("macos".into(), "arm64".into(), Box::new(move || Ok(memory << 30)));
        let file = h.root.join("System/Library/CoreServices/SystemVersion.plist");
        fs::create_dir_all(file.parent().unwrap()).unwrap();
        fs::write(file, version(v)).unwrap();
        if tools {
            let cc = h.root.join("Library/Developer/CommandLineTools/usr/bin/cc");
            fs::create_dir_all(cc.parent().unwrap()).unwrap();
            fs::write(cc, "").unwrap();
        }
        f.m.host = h;
        f.m.host.free_bytes = Box::new(|_| Ok(MIN_FREE_BYTES));
        let r = f.m.doctor(&Cancel::new());
        assert_eq!(r.failed().iter().map(|c| c.name.as_str()).collect::<Vec<_>>(), wrong, "{v}: {:?}", r.checks);
        assert!(check_of(&r, "sandbox").message.contains("sandbox-exec"), "{:?}", r.checks);
        assert_eq!(r.host.os, format!("macos {v}"));
        assert!(["bash", "gcc", "bubblewrap", "cgroups"].iter().all(|name| r.check(name).is_none()), "{:?}", r.checks);
    }
}

// The memory check asks for what a checked build of the example program needs (section 1.3:
// 12 GiB), not more: a 12 GiB container passes, as does a 12 GiB machine whose firmware keeps
// some of it; less fails, naming what it needs.
#[test]
fn doctor_memory_is_what_a_checked_build_needs() {
    for (kb, pass) in [(12u64 << 20, true), (11 << 20, true), ((11 << 20) - 1, false), (8 << 20, false), (32809472, true)] {
        let mut f = Fixture::new("doctor-memory");
        f.m.host = doctor_host(&f.home.path().join("doctor"), &ALL_PROGRAMS, "no sandbox here");
        fs::write(f.m.host.root.join("proc/meminfo"), format!("MemTotal:       {kb} kB\n")).unwrap();
        let got = check_of(&f.m.doctor(&Cancel::new()), "memory");
        if pass {
            assert_eq!(got.status, PASS, "{kb} kB: {got:?}, want a pass");
        } else {
            assert!(got.status == FAIL && got.message.contains("needs 12 GiB"), "{kb} kB: {got:?}, want a failure that names 12 GiB");
        }
    }
}

// Bazel plans for what the machine has or, if that is less, what rack's cgroup lets it have, without what a build takes
// besides its steps. A person's build has all of that, and the registry's 12 GiB at the most. None gets nothing.
#[test]
fn bazel_plans_for_the_memory_that_there_is() {
    let mut f = Fixture::new("memory-to-plan");
    f.m.host = doctor_host(&f.home.path().join("doctor"), &ALL_PROGRAMS, "no sandbox here");
    let (none, registry) = (|h: &Host| h.memory_to_plan(&rack_bazel::NO_LIMITS, None).unwrap(), |h: &Host| h.memory_to_plan(&rack_bazel::REGISTRY_LIMITS, Some(rack_bazel::REGISTRY_PLANNED_MEMORY)).unwrap());
    for (total, cap, own, want) in [
        (64, None, 63488, 12288), (23, None, 21504, 12288), (16, None, 14336, 10240), (12, None, 10240, 6144),
        (64, Some(10), 8192, 4096), (12, Some(64), 10240, 6144), (64, Some(7), 5120, 1024), (4, None, 2048, 1024), (2, None, 1024, 1024),
    ] {
        fs::write(f.m.host.root.join("proc/meminfo"), format!("MemTotal:       {} kB\nMemAvailable:       1024 kB\n", total << 20)).unwrap();
        f.m.host.memory_cap = Box::new(move || Ok(cap.map(|gib: u64| gib << 30)));
        assert_eq!((none(&f.m.host), registry(&f.m.host)), (own, want), "{total} GiB, limited to {cap:?}");
    }
    // A Mac keeps the scratch on its disk.
    let h = &mut f.m.host;
    (h.os, h.arch, h.memory_cap) = ("macos".into(), "arm64".into(), Box::new(|| Ok(None)));
    for (total, own, want) in [(8u64, 7168, 7168), (16, 15360, 12288)] {
        h.mac_memory = Box::new(move || Ok(total << 30));
        assert_eq!((none(h), registry(h)), (own, want), "a Mac of {total} GiB");
    }
}

// The registry's build gets what its limits give, or less on a small machine or in a small cgroup, and never a scratch that alone could fill
// its memory. In MiB: a machine of 12 GiB reports about 11.7, and a build may have all of that but 1 GiB.
#[test]
fn a_build_gets_no_more_than_the_machine_can_give() {
    let mut f = Fixture::new("bounds");
    f.m.host = doctor_host(&f.home.path().join("doctor"), &ALL_PROGRAMS, "no sandbox here");
    let most = rack_bazel::REGISTRY_LIMITS;
    let mib = |l: Limits| (l.memory_bytes.unwrap() >> 20, l.scratch_bytes.unwrap() >> 20);
    for (total, cap, memory, scratch) in [
        (11980u64, None, 10956, 8908),
        (15974, None, 14950, 12902),
        (23961, None, 22937, 16384),
        (48128, None, 32768, 16384),
        (48128, Some(10240u64), 9984, 7936),
        (11980, Some(48128), 10956, 8908),
    ] {
        fs::write(f.m.host.root.join("proc/meminfo"), format!("MemTotal:       {} kB\nMemAvailable:       1024 kB\n", total << 10)).unwrap();
        f.m.host.memory_cap = Box::new(move || Ok(cap.map(|mib| mib << 20)));
        let got = f.m.host.bounds(most).unwrap();
        assert_eq!(mib(got), (memory, scratch), "{total} MiB, limited to {cap:?}");
        assert_eq!(Limits { memory_bytes: most.memory_bytes, memory_by: most.memory_by, scratch_bytes: most.scratch_bytes, ..got }, most);
        // A run that needs a larger scratch gets it as far as there is room.
        let larger = f.m.host.bounds(most).unwrap().with_more_scratch(6 << 30);
        assert_eq!(mib(larger).1, if memory == 32768 { 22528 } else { memory - 2048 });
    }
    // A Mac's build may hold more than there is.
    let h = &mut f.m.host;
    (h.os, h.arch, h.mac_memory) = ("macos".into(), "arm64".into(), Box::new(|| Ok(12 << 30)));
    assert_eq!(h.bounds(most).unwrap(), most);
}

// Where rack sets no number, a build may have what there is: of memory all but what the system or rack needs, on a Mac twice as much as there is, and 1,024
// processes and threads for each GiB of that. Doctor's probe asks for the same. A number that is set stays.
#[test]
fn a_build_without_limits_has_what_the_machine_gives() {
    let mut f = Fixture::new("no-limits");
    f.m.host = doctor_host(&f.home.path().join("doctor"), &ALL_PROGRAMS, "no sandbox here");
    let none = rack_bazel::NO_LIMITS;
    for (total, cap, memory, pids) in [(8u64, None, 7u64, 7168), (16, None, 15, 15360), (32, None, 31, 31744), (128, None, 127, 130048), (128, Some(64u64), 63, 65280)] {
        fs::write(f.m.host.root.join("proc/meminfo"), format!("MemTotal:       {} kB\nMemAvailable:       1024 kB\n", total << 20)).unwrap();
        f.m.host.memory_cap = Box::new(move || Ok(cap.map(|gib| gib << 30)));
        let got = f.m.host.bounds(none).unwrap();
        assert_eq!((got.memory_bytes.unwrap() >> 30, got.pids), (memory as i64, Some(pids)), "{total} GiB, limited to {cap:?}");
        assert_eq!(Limits { memory_bytes: None, memory_by: none.memory_by, pids: None, ..got }, none);
        assert_eq!(f.m.host.bounds(rack_bazel::PROBE_LIMITS).unwrap(), Limits { timeout: rack_bazel::PROBE_LIMITS.timeout, ..got });
        assert_eq!(f.m.host.bounds(Limits { pids: Some(9), ..none }).unwrap().pids, Some(9));
    }
    // A Mac swaps: only what would fill its disk with that is stopped, and nothing that went on when the bound was 32 GiB.
    let h = &mut f.m.host;
    (h.os, h.arch) = ("macos".into(), "arm64".into());
    for (total, memory) in [(8u64, 32i64), (16, 32), (24, 48), (64, 128)] {
        h.mac_memory = Box::new(move || Ok(total << 30));
        let got = h.bounds(none).unwrap();
        assert_eq!((got.memory_bytes, got.memory_by, got.pids), (Some(memory << 30), MemoryBy::Machine, Some(memory << 10)), "a Mac of {total} GiB");
    }
}

// The disk check asks for what a toolchain and a checked build need (section 1.3: 15 GiB free), not
// more: an install takes 4.4 GiB with its cached archive, replacing a toolchain holds two at
// once, and a build of the smallest crate writes 0.9 GiB while it runs, or 4.3 with an older toolchain.
#[test]
fn doctor_disk_is_what_an_install_needs() {
    for (free, pass) in [(15u64 << 30, true), ((15 << 30) - 1, false), (4 << 30, false), (200 << 30, true)] {
        let mut f = Fixture::new("doctor-disk");
        f.m.host = doctor_host(&f.home.path().join("doctor"), &ALL_PROGRAMS, "no sandbox here");
        f.m.host.free_bytes = Box::new(move |_| Ok(free));
        let got = check_of(&f.m.doctor(&Cancel::new()), "disk");
        if pass {
            assert_eq!(got.status, PASS, "{free} bytes free: {got:?}, want a pass");
        } else {
            assert!(got.status == FAIL && got.message.contains("needs 15 GiB"), "{free} bytes free: {got:?}, want a failure that names 15 GiB");
        }
    }
}

// The 15 GiB counts what rack already holds: once a toolchain is installed, with its archive in the
// cache, doctor asks only for the rest, so a host that passed before an install passes after
// it.
#[test]
fn doctor_disk_counts_what_rack_holds() {
    let mut f = Fixture::new("doctor-held");
    f.m.host = doctor_host(&f.home.path().join("doctor"), &ALL_PROGRAMS, "no sandbox here");
    let write = |path: PathBuf, size: usize| {
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, vec![0u8; size]).unwrap();
    };
    write(f.m.dirs.toolchain("0.1.0").join("bin/rattle"), 3000);
    write(f.m.dirs.toolchain("0.1.0").join("rattle/lib.rt"), 1000);
    write(f.m.dirs.cas().join("sha256/ab/archive"), 500);
    let held = 4500u64;
    for (free, pass) in [(MIN_FREE_BYTES - held, true), (MIN_FREE_BYTES - held - 1, false), (MIN_FREE_BYTES, true)] {
        f.m.host.free_bytes = Box::new(move |_| Ok(free));
        let got = check_of(&f.m.doctor(&Cancel::new()), "disk");
        if pass {
            assert_eq!(got.status, PASS, "{free} bytes free beside {held} held: {got:?}, want a pass");
        } else {
            assert!(got.status == FAIL && got.message.contains("needs 15 GiB"), "{free} bytes free beside {held} held: {got:?}, want a failure that names 15 GiB");
        }
    }
}

// Kept proof results are no part of what rack needs. Where the disk is short, doctor says what they
// take and how to free it.
#[test]
fn doctor_disk_says_what_kept_results_take() {
    let mut f = Fixture::new("doctor-kept");
    f.m.host = doctor_host(&f.home.path().join("doctor"), &ALL_PROGRAMS, "no sandbox here");
    let disk = |f: &mut Fixture, free: u64| {
        f.m.host.free_bytes = Box::new(move |_| Ok(free));
        check_of(&f.m.doctor(&Cancel::new()), "disk")
    };
    let none = disk(&mut f, MIN_FREE_BYTES - 1);
    assert!(none.status == FAIL && !none.message.contains("proof results"), "{none:?}");
    let kept = f.m.dirs.proofs().join("toolchain/own/key.tar");
    fs::create_dir_all(kept.parent().unwrap()).unwrap();
    fs::File::create(&kept).unwrap().set_len(3 << 30).unwrap();
    let short = disk(&mut f, MIN_FREE_BYTES - 1);
    assert!(short.status == FAIL && short.message.contains("3.0 GiB more") && short.message.contains("rack proofs remove --all"), "{short:?}");
    assert_eq!(disk(&mut f, MIN_FREE_BYTES).status, PASS);
}

/// Whether a trust-state message names the trust root the build embeds: its registry id, its
/// origin and its key's fingerprint, which a user compares with the fingerprint published with
/// the release (S02), and whether its registry asks for a second person's review.
fn names_root(message: &str, root: &rack_trust::Root) -> bool {
    message.contains(&format!("registry {} at {}, key {}, can review {};", root.registry_id, root.origin, rack_registrytest::digest(&root.public_key), root.review.as_str()))
}

// Before any toolchain is installed or any catalog fetched, those checks are not applicable, which is
// no failure; an installed default toolchain is verified and smoke-checked, and a damaged one fails.
#[test]
fn doctor_toolchain_and_trust_state() {
    let mut f = Fixture::new("doctor-toolchain");
    let c = Cancel::new();
    let doctor_root = f.home.path().join("doctor");
    f.m.host = doctor_host(&doctor_root, &ALL_PROGRAMS, "no sandbox here");
    let r = f.m.doctor(&c);
    let toolchain = check_of(&r, "toolchain");
    assert!(toolchain.status == NOT_APPLICABLE && toolchain.message.contains("no toolchain is installed"), "toolchain before install: {toolchain:?}");
    let trust = check_of(&r, "trust-state");
    assert!(trust.status == NOT_APPLICABLE && names_root(&trust.message, &f.m.root), "trust-state before any catalog: {trust:?}");
    f.m.root.review = rack_schema::ReviewPolicy::Optional;
    let r = f.m.doctor(&c);
    let trust = check_of(&r, "trust-state");
    assert!(names_root(&trust.message, &f.m.root) && trust.message.contains("can review optional"), "a registry whose review is optional: {trust:?}");
    f.m.root.review = rack_schema::ReviewPolicy::Required;
    assert_eq!(r.toolchain, None);

    f.m.host = fake_host(&f.home.path().join("host-a"), "avx avx2");
    f.publish(&SyntheticToolchain::new("0.1.0"), Status::Active);
    f.m.install(&c, "0.1.0").unwrap();
    f.m.host = doctor_host(&doctor_root, &ALL_PROGRAMS, "no sandbox here");
    let r = f.m.doctor(&c);
    let toolchain = check_of(&r, "toolchain");
    assert!(toolchain.status == NOT_APPLICABLE && toolchain.message.contains("no default"), "toolchain with no default: {toolchain:?}");
    let trust = check_of(&r, "trust-state");
    assert!(trust.status == PASS && names_root(&trust.message, &f.m.root), "trust-state: {trust:?}");
    // An old catalog is a warning, with its age, and no failure.
    let year = 365 * 24 * 60 * 60;
    f.m.now = Some(Box::new(move || rack_schema::Time::now().add(year)));
    let r = f.m.doctor(&c);
    let trust = check_of(&r, "trust-state");
    assert!(trust.status == WARNING && names_root(&trust.message, &f.m.root) && trust.message.contains("catalog 1 is 365 days old"), "an old catalog: {trust:?}");
    assert!(r.failed().iter().all(|c| c.name != "trust-state"), "an old catalog failed doctor: {:?}", r.failed());
    f.m.now = None;
    f.m.host = fake_host(&f.home.path().join("host-b"), "avx avx2");
    f.m.set_default(&c, "0.1.0").unwrap();
    f.m.host = doctor_host(&doctor_root, &ALL_PROGRAMS, "no sandbox here");
    let r = f.m.doctor(&c);
    assert!(check_of(&r, "toolchain").status == PASS && r.toolchain.as_deref() == Some("0.1.0"), "toolchain: {:?} {:?}", check_of(&r, "toolchain"), r.toolchain);
    let rattle = f.m.dirs.toolchain("0.1.0").join("bin/rattle");
    fs::set_permissions(&rattle, fs::Permissions::from_mode(0o755)).unwrap();
    fs::write(&rattle, "#!/bin/sh\nexit 1\n").unwrap();
    let r = f.m.doctor(&c);
    let toolchain = check_of(&r, "toolchain");
    assert!(toolchain.status == FAIL && toolchain.message.contains("bin/rattle"), "damaged toolchain: {toolchain:?}");
}
