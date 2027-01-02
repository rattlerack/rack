//! rack's tests of the toolchain store.

use std::collections::BTreeMap;
use std::ffi::OsString;
use std::fs;
use std::os::unix::fs::{DirBuilderExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::time::Duration;

use rack_failure::{Code, Error};
use rack_registrytest::{Catalog, Entry, Home, ORIGIN, Origin, SyntheticToolchain, asset_url, digest, download_url, inventory, linux_file, pack, platform_record, record, root};
use rack_schema::{LINUX_X86_64, MACOS_ARM64, ToolchainManifest, ToolchainRecord, Status, Time};
use rack_transport::Cancel;
use rack_trust::Use;

use super::*;

/// An hour ago, to the second.
fn issued() -> Time {
    Time::now().add(-3600)
}

/// A Linux x86-64 host with AVX2, by its files under `root`. It has no cgroups or sandbox: tests
/// never touch the real ones.
pub(crate) fn fake_host(root: &Path, flags: &str) -> Host {
    let write = |p: &str, content: &str| {
        let path = root.join(p);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, content).unwrap();
    };
    write("proc/cpuinfo", &format!("processor\t: 0\nflags\t\t: fpu sse2 {flags}\n"));
    write("proc/meminfo", "MemTotal:       32809472 kB\n");
    write("etc/os-release", "NAME=\"Ubuntu\"\nVERSION_ID=\"24.04\"\nID=ubuntu\n");
    let mut h = Host::system();
    h.root = root.into();
    h.os = "linux".into();
    h.arch = "amd64".into();
    h.cgroups = Box::new(|| Err(Error::new(Code::UnsupportedHost, "this fake host's cgroup is not delegated to this user")));
    h.sandbox = Box::new(|_| Err(Error::new(Code::Internal, "this fake host has no sandbox")));
    h
}

/// A registry origin serving a catalog of toolchain archives, and a manager whose state lies in a
/// fresh home.
pub(crate) struct Fixture {
    pub origin: Origin,
    pub catalog: Catalog,
    pub m: Manager,
    pub home: Home,
}

impl Fixture {
    pub fn new(name: &str) -> Fixture {
        let origin = Origin::new();
        let home = Home::new(name);
        let h: PathBuf = home.path().into();
        let dirs = Dirs::from_env(|k| (k == "HOME").then(|| OsString::from(h.join("home")))).unwrap();
        let (catalog_policy, archive_policy, toolchain_policy, recorded_policy) = origin.policies();
        let host_root = home.path().join("host");
        let m = Manager {
            dirs,
            root: root(),
            catalog_policy,
            archive_policy,
            toolchain_policy,
            recorded_policy,
            host: fake_host(&host_root, "avx avx2"),
            now: None,
            lock_wait: Duration::from_secs(5),
            told_old: Default::default(),
            progress: Default::default(),
        };
        Fixture { origin, catalog: Catalog { sequence: 1, issued: issued(), previous: None, toolchains: vec![], cans: vec![], files: vec![], before: None, before_cans: None }, m, home }
    }

    /// Adds a toolchain archive to the catalog and serves both; it returns the archive.
    pub fn publish(&mut self, s: &SyntheticToolchain, status: Status) -> Vec<u8> {
        let archive = s.archive();
        self.publish_archive(&s.manifest, archive.clone(), status);
        archive
    }

    pub fn publish_archive(&mut self, m: &ToolchainManifest, archive: Vec<u8>, status: Status) -> ToolchainRecord {
        let r = record(m, &archive, status, issued());
        self.origin.put_toolchain(&r, archive);
        self.publish_record(r.clone());
        r
    }

    /// Serves a new catalog, the next in the chain, with `r` added or replacing the record of
    /// its id.
    pub fn publish_record(&mut self, r: ToolchainRecord) {
        let mut next = if self.catalog.toolchains.is_empty() { self.catalog.clone() } else { self.catalog.next() };
        let mut toolchains: Vec<ToolchainRecord> = self.catalog.toolchains.iter().filter(|s| s.id != r.id).cloned().collect();
        toolchains.push(r);
        toolchains.sort_by(|a, b| rack_schema::compare_versions(&a.id, &b.id));
        next.toolchains = toolchains;
        next.serve(&self.origin);
        self.catalog = next;
    }

    /// The toolchain folders, records and leftovers of the store.
    pub fn state(&self) -> Vec<String> {
        let mut out = Vec::new();
        for dir in [self.m.dirs.toolchains(), self.m.dirs.installs()] {
            let base = dir.file_name().unwrap().to_string_lossy().into_owned();
            if let Ok(entries) = fs::read_dir(&dir) {
                let mut names: Vec<String> = entries.map(|e| e.unwrap().file_name().to_string_lossy().into_owned()).collect();
                names.sort();
                out.extend(names.into_iter().map(|n| format!("{base}/{n}")));
            }
        }
        out
    }
}

pub(crate) fn want_code<T: std::fmt::Debug>(what: &str, r: Result<T, Error>, code: Code) -> Error {
    match r {
        Ok(v) => panic!("{what}: succeeded with {v:?}, want {code}"),
        Err(e) => {
            assert_eq!(e.code, code, "{what}: {e}");
            e
        }
    }
}

fn no_cancel() -> Cancel {
    Cancel::new()
}

#[test]
fn install_verifies_and_installs_read_only() {
    let mut f = Fixture::new("toolchain-install");
    let archive = f.publish(&SyntheticToolchain::new("0.1.0"), Status::Active);
    let res = f.m.install(&no_cancel(), "0.1.0").unwrap();
    assert_eq!(res, InstallResult { id: "0.1.0".into(), sha256: digest(&archive), installed: true });
    assert_eq!(f.state().join(" "), "toolchains/0.1.0 installs/0.1.0.json");
    // Installed toolchains cannot be written.
    fn walk(p: &Path) {
        let mode = fs::symlink_metadata(p).unwrap().permissions().mode();
        assert_eq!(mode & 0o222, 0, "{} is writable ({mode:o})", p.display());
        if p.is_dir() {
            for e in fs::read_dir(p).unwrap() {
                walk(&e.unwrap().path());
            }
        }
    }
    walk(&f.m.dirs.toolchain("0.1.0"));
    let inst = f.m.use_toolchain(&no_cancel(), "0.1.0").unwrap();
    assert!(inst.manifest.id == "0.1.0" && inst.record.archive_sha256 == res.sha256 && inst.record.catalog_sequence == 1, "use: {inst:?}");
    inst.release().unwrap();

    // The same archive again is checked again and changes nothing; it is not fetched again.
    let url = download_url(&res.sha256);
    let hits = f.origin.hits(&url);
    let again = f.m.install(&no_cancel(), "0.1.0").expect("reinstall");
    assert!(again.installed);
    assert_eq!(f.origin.hits(&url), hits, "reinstalling fetched the archive again");
}

// T01: a failed checksum installs nothing.
#[test]
fn install_refuses_failed_checksum() {
    let mut f = Fixture::new("toolchain-checksum");
    let s = SyntheticToolchain::new("0.1.0");
    let archive = s.archive();
    let r = f.publish_archive(&s.manifest, archive.clone(), Status::Active);
    // The origin serves other bytes of the same size at the asset's URL.
    let mut tampered = archive;
    let mid = tampered.len() / 2;
    tampered[mid] ^= 0xff;
    f.origin.put(&download_url(&r.archive.sha256), tampered);
    want_code("tampered archive", f.m.install(&no_cancel(), "0.1.0"), Code::Integrity);
    assert!(f.state().is_empty(), "a failed install left {:?}", f.state());
    assert!(!f.m.cache().path(&r.archive.sha256).exists(), "the cache holds the tampered archive");
}

// T01: an archive for another target, or a host that is not the target, is refused.
#[test]
fn install_refuses_wrong_target() {
    let mut f = Fixture::new("toolchain-target");
    let mut s = SyntheticToolchain::new("0.1.0");
    s.manifest.target = "linux-aarch64".into();
    let archive = s.archive();
    s.manifest.target = rack_schema::platform(rack_schema::LINUX_X86_64).unwrap().target.clone(); // the catalog's record names the right target
    f.publish_archive(&s.manifest, archive, Status::Active);
    let err = want_code("archive for another target", f.m.install(&no_cancel(), "0.1.0"), Code::Integrity);
    assert!(err.to_string().contains("target"), "the failure does not name the target: {err}");
    assert!(f.state().is_empty(), "a failed install left {:?}", f.state());

    let mut f = Fixture::new("toolchain-target-host");
    f.publish(&SyntheticToolchain::new("0.1.0"), Status::Active);
    f.m.host = fake_host(&f.home.path().join("host2"), "avx");
    want_code("host without AVX2", f.m.install(&no_cancel(), "0.1.0"), Code::UnsupportedHost);
    f.m.host = fake_host(&f.home.path().join("host3"), "avx avx2");
    f.m.host.arch = "arm64".into();
    want_code("arm64 host", f.m.install(&no_cancel(), "0.1.0"), Code::UnsupportedHost);
}

fn toolchain_files(s: &SyntheticToolchain) -> BTreeMap<String, Entry> {
    let mut entries = s.entries.clone();
    entries.insert(rack_schema::TOOLCHAIN_MANIFEST_NAME.into(), Entry::file(rack_schema::canonical(&s.manifest.value()).unwrap()));
    let inv = inventory(&entries);
    entries.insert(rack_schema::TOOLCHAIN_INVENTORY_NAME.into(), Entry::file(inv));
    entries
}

// An archive whose toolchain.json, inventory or files do not match is refused.
#[test]
fn install_refuses_inconsistent_archives() {
    type Make = fn(&mut SyntheticToolchain) -> Vec<u8>;
    let cases: [(&str, Make); 6] = [
        ("toolchain.json names another compiler", |s| {
            s.manifest.compiler_sha256 = digest(b"another compiler");
            let a = s.archive();
            s.manifest.compiler_sha256 = digest(&s.entries["bin/rattle"].body);
            a
        }),
        ("toolchain.json names another source commit", |s| {
            let commit = std::mem::replace(&mut s.manifest.source_commit, "0123456789abcdef0123456789abcdef01234567".into());
            let a = s.archive();
            s.manifest.source_commit = commit;
            a
        }),
        ("a file the inventory does not list", |s| {
            let mut entries = toolchain_files(s);
            entries.insert("bin/planted".into(), Entry::exe("#!/bin/sh\n"));
            pack("rattle-toolchain-0.1.0", &entries)
        }),
        ("a file that does not match the inventory", |s| {
            let mut entries = toolchain_files(s);
            entries.insert("LICENSE".into(), Entry::file("changed\n"));
            pack("rattle-toolchain-0.1.0", &entries)
        }),
        ("a link", |s| {
            s.entries.insert("bin/link".into(), Entry { body: b"rattle".to_vec(), executable: false, link: true });
            s.archive()
        }),
        ("a tool that fails its smoke check", |s| {
            s.entries.insert("bin/bazel".into(), Entry::exe("#!/bin/sh\necho 'bazel 8.0.0'\n"));
            s.archive()
        }),
    ];
    for (name, make) in cases {
        let mut f = Fixture::new("toolchain-inconsistent");
        let mut s = SyntheticToolchain::new("0.1.0");
        let archive = make(&mut s);
        f.publish_archive(&s.manifest, archive, Status::Active);
        want_code(name, f.m.install(&no_cancel(), "0.1.0"), Code::Integrity);
        assert!(f.state().is_empty(), "{name}: a failed install left {:?}", f.state());
    }
}

// T01: an interrupted download installs nothing, the toolchain installed before still works, and a
// retry succeeds.
#[test]
fn interrupted_download_keeps_prior_toolchain() {
    let mut f = Fixture::new("toolchain-interrupted");
    f.publish(&SyntheticToolchain::new("0.1.0"), Status::Active);
    f.m.install(&no_cancel(), "0.1.0").unwrap();
    f.m.set_default(&no_cancel(), "0.1.0").unwrap();
    let archive = f.publish(&SyntheticToolchain::new("0.2.0"), Status::Active);
    let url = download_url(&digest(&archive));
    f.origin.cut(&url, archive.len() / 3);
    let err = f.m.install(&no_cancel(), "0.2.0").unwrap_err();
    assert!(err.code == Code::Network || err.code == Code::Integrity, "interrupted download: {err} ({})", err.code);
    assert_eq!(f.state().join(" "), "toolchains/0.1.0 installs/0.1.0.json", "after the interrupted install");
    let prior = digest(&SyntheticToolchain::new("0.1.0").archive());
    for e in fs::read_dir(f.m.dirs.cas().join("sha256")).unwrap() {
        let name = e.unwrap().file_name().to_string_lossy().into_owned();
        assert_eq!(name, prior, "the cache holds {name} after an interrupted download");
    }
    f.m.use_toolchain(&no_cancel(), "0.1.0").expect("the prior toolchain no longer works").release().unwrap();
    assert_eq!(f.m.default_toolchain().unwrap().as_deref(), Some("0.1.0"), "the default changed");

    f.origin.put(&url, archive);
    f.m.install(&no_cancel(), "0.2.0").expect("retry");
    assert_eq!(f.state().join(" "), "toolchains/0.1.0 toolchains/0.2.0 installs/0.1.0.json installs/0.2.0.json", "after the retry");
}

// What an interrupted install left in the store is never installed state.
#[test]
fn interrupted_install_leftovers_are_cleaned() {
    let mut f = Fixture::new("toolchain-leftovers");
    f.publish(&SyntheticToolchain::new("0.1.0"), Status::Active);
    for dir in [f.m.dirs.toolchains().join(".rack-tmp-0.1.0"), f.m.dirs.toolchains().join(".rack-tmp-0.1.0-123"), f.m.dirs.toolchain("0.1.0")] {
        // As rack makes its folders: private whatever the umask.
        fs::DirBuilder::new().recursive(true).mode(0o700).create(dir.join("bin")).unwrap();
        fs::write(dir.join("bin/bazel"), "partial").unwrap();
        fs::set_permissions(dir.join("bin/bazel"), fs::Permissions::from_mode(0o400)).unwrap();
        fs::set_permissions(dir.join("bin"), fs::Permissions::from_mode(0o500)).unwrap();
    }
    f.m.install(&no_cancel(), "0.1.0").unwrap();
    assert_eq!(f.state().join(" "), "toolchains/0.1.0 installs/0.1.0.json");
    f.m.use_toolchain(&no_cancel(), "0.1.0").unwrap().release().unwrap();
}

#[test]
fn install_refuses_yanked_revoked_and_unknown_toolchains() {
    let mut f = Fixture::new("toolchain-refused");
    f.publish(&SyntheticToolchain::new("0.1.0"), Status::Yanked);
    f.publish(&SyntheticToolchain::new("0.2.0"), Status::Revoked);
    want_code("yanked", f.m.install(&no_cancel(), "0.1.0"), Code::Yanked);
    want_code("revoked", f.m.install(&no_cancel(), "0.2.0"), Code::Revoked);
    want_code("unknown", f.m.install(&no_cancel(), "0.3.0"), Code::ToolchainMissing);
    want_code("not a version", f.m.install(&no_cancel(), "latest"), Code::InvalidArgument);
    assert!(f.state().is_empty(), "refused installs left {:?}", f.state());
}

// An id installed from one archive is never replaced by another.
#[test]
fn install_refuses_another_archive_for_an_installed_id() {
    let mut f = Fixture::new("toolchain-another");
    f.publish(&SyntheticToolchain::new("0.1.0"), Status::Active);
    f.m.install(&no_cancel(), "0.1.0").unwrap();
    // A record the installed archive does not match: install records the archive of a catalog,
    // so tamper with it as a broken registry would.
    let path = f.m.dirs.record("0.1.0");
    let mut rec = rack_schema::Install::parse(&fs::read(&path).unwrap()).unwrap();
    rec.archive_sha256 = digest(b"another archive");
    fs::write(&path, rack_schema::canonical(&rec.value()).unwrap()).unwrap();
    want_code("another archive", f.m.install(&no_cancel(), "0.1.0"), Code::Integrity);
}

// T01: default selection and removal.
#[test]
fn default_and_remove() {
    let mut f = Fixture::new("toolchain-default");
    let c = no_cancel();
    f.publish(&SyntheticToolchain::new("0.1.0"), Status::Active);
    f.publish(&SyntheticToolchain::new("0.2.0"), Status::Active);
    want_code("default before install", f.m.set_default(&c, "0.1.0"), Code::ToolchainMissing);
    for id in ["0.1.0", "0.2.0"] {
        f.m.install(&c, id).unwrap();
    }
    assert_eq!(f.m.set_default(&c, "0.1.0").unwrap(), DefaultResult { id: "0.1.0".into() });
    assert_eq!(fs::metadata(f.m.dirs.config_file()).unwrap().permissions().mode() & 0o777, 0o600, "config.json");
    let list = f.m.list(&c, false).unwrap();
    assert!(
        list.installed.len() == 2 && list.installed[0].default && !list.installed[1].default && list.installed[0].status == "active" && list.available.as_ref().is_some_and(|a| a.len() == 2),
        "list: {list:?}"
    );

    want_code("remove the default", f.m.remove(&no_cancel(), "0.1.0"), Code::InvalidArgument);
    let inst = f.m.use_toolchain(&no_cancel(), "0.2.0").unwrap();
    want_code("remove a toolchain in use", f.m.remove(&no_cancel(), "0.2.0"), Code::Locked);
    inst.release().unwrap();
    assert_eq!(f.m.remove(&no_cancel(), "0.2.0").unwrap(), RemoveResult { id: "0.2.0".into(), removed: true });
    assert_eq!(f.m.remove(&no_cancel(), "0.2.0").unwrap(), RemoveResult { id: "0.2.0".into(), removed: false });
    assert_eq!(f.state().join(" "), "toolchains/0.1.0 installs/0.1.0.json");
    want_code("use a removed toolchain", f.m.use_toolchain(&no_cancel(), "0.2.0"), Code::ToolchainMissing);

    // A yanked toolchain cannot become the default.
    let mut yanked = f.catalog.toolchains[1].clone();
    yanked.status = Status::Yanked;
    f.publish_record(yanked);
    want_code("install a yanked toolchain", f.m.install(&c, "0.2.0"), Code::Yanked);
    f.publish(&SyntheticToolchain::new("0.3.0"), Status::Active);
    f.m.install(&c, "0.3.0").unwrap();
    let mut r3 = f.catalog.toolchains[2].clone();
    r3.status = Status::Yanked;
    f.publish_record(r3);
    want_code("default to a yanked toolchain", f.m.set_default(&c, "0.3.0"), Code::Yanked);
    assert_eq!(f.m.default_toolchain().unwrap().as_deref(), Some("0.1.0"));
}

// An installed toolchain that changed is refused at its next use.
#[test]
fn use_refuses_damaged_toolchain() {
    let mut f = Fixture::new("toolchain-damaged");
    f.publish(&SyntheticToolchain::new("0.1.0"), Status::Active);
    f.m.install(&no_cancel(), "0.1.0").unwrap();
    let license = f.m.dirs.toolchain("0.1.0").join("LICENSE");
    fs::set_permissions(&license, fs::Permissions::from_mode(0o644)).unwrap();
    fs::write(&license, "changed\n").unwrap();
    let err = want_code("changed file", f.m.use_toolchain(&no_cancel(), "0.1.0"), Code::Integrity);
    assert!(err.to_string().contains("LICENSE"), "the failure does not name the file: {err}");
}

/// Writes `text` over a file of rack's, read-only or not.
fn overwrite(path: &Path, text: &str) {
    fs::set_permissions(path, fs::Permissions::from_mode(0o644)).unwrap();
    fs::write(path, text).unwrap();
}

/// The ways in which an installed toolchain is damaged: its files gone, one of them changed, and its record.
const DAMAGES: [(&str, fn(&Manager)); 4] = [
    ("its folder deleted", |m| rack_project::remove_tree(&m.dirs.toolchain("0.1.0")).unwrap()),
    ("a file changed", |m| overwrite(&m.dirs.toolchain("0.1.0").join("LICENSE"), "changed\n")),
    ("its record cut off", |m| overwrite(&m.dirs.record("0.1.0"), "{")),
    ("the record of another", |m| {
        let text = fs::read_to_string(m.dirs.record("0.1.0")).unwrap();
        overwrite(&m.dirs.record("0.1.0"), &text.replace("\"0.1.0\"", "\"0.2.0\""));
    }),
];

// Whatever finds a toolchain damaged names the command that installs it anew, and that does, also for the default,
// which it stays; so does what rack setup calls.
#[test]
fn a_damaged_toolchain_is_installed_anew() {
    type Mend = fn(&Manager) -> Result<(), Error>;
    let mends: [(&str, Mend); 2] = [("install", |m| m.install(&no_cancel(), "0.1.0").map(drop)), ("ensure_whole", |m| m.ensure_whole(&no_cancel(), "0.1.0"))];
    let mut f = Fixture::new("toolchain-anew");
    f.publish(&SyntheticToolchain::new("0.1.0"), Status::Active);
    f.m.install(&no_cancel(), "0.1.0").unwrap();
    f.m.set_default(&no_cancel(), "0.1.0").unwrap();
    for (what, damage) in DAMAGES {
        for (how, mend) in mends {
            damage(&f.m);
            let e = want_code(what, f.m.use_toolchain(&no_cancel(), "0.1.0"), Code::Integrity).to_string();
            assert!(e.contains("toolchain 0.1.0 is damaged: run `rack toolchain install 0.1.0`") && !e.contains("remove"), "{what}: {e}");
            mend(&f.m).unwrap_or_else(|e| panic!("{what}, {how}: {e}"));
            f.m.use_toolchain(&no_cancel(), "0.1.0").unwrap_or_else(|e| panic!("{what}, {how}: {e}")).release().unwrap();
            assert_eq!(f.m.default_toolchain().unwrap().as_deref(), Some("0.1.0"), "{what}, {how}");
            assert_eq!(f.state().join(" "), "toolchains/0.1.0 installs/0.1.0.json", "{what}, {how}");
        }
    }
}

// One damaged record keeps no other toolchain from being installed, and the toolchain can be removed.
#[test]
fn a_damaged_record_stops_no_other_toolchain() {
    let mut f = Fixture::new("toolchain-bad-record");
    for id in ["0.1.0", "0.2.0"] {
        f.publish(&SyntheticToolchain::new(id), Status::Active);
    }
    f.m.install(&no_cancel(), "0.1.0").unwrap();
    overwrite(&f.m.dirs.record("0.1.0"), "{");
    f.m.install(&no_cancel(), "0.2.0").unwrap();
    assert!(f.m.remove(&no_cancel(), "0.1.0").unwrap().removed);
    assert_eq!(f.state().join(" "), "toolchains/0.2.0 installs/0.2.0.json");
}

// A whole toolchain is only checked: nothing is fetched, its folder stays the same one, and as the default it is not removed.
#[test]
fn a_whole_toolchain_is_neither_installed_again_nor_removed_as_the_default() {
    use std::os::unix::fs::MetadataExt;
    let mut f = Fixture::new("toolchain-whole");
    f.publish(&SyntheticToolchain::new("0.1.0"), Status::Active);
    f.m.install(&no_cancel(), "0.1.0").unwrap();
    f.m.set_default(&no_cancel(), "0.1.0").unwrap();
    let folder = || fs::metadata(f.m.dirs.toolchain("0.1.0")).unwrap().ino();
    let (was, hits) = (folder(), f.origin.server.hits());
    f.m.ensure_whole(&no_cancel(), "0.1.0").unwrap();
    assert_eq!(f.origin.server.hits(), hits, "a check of a whole toolchain asked the registry");
    f.m.install(&no_cancel(), "0.1.0").unwrap();
    want_code("remove the default", f.m.remove(&no_cancel(), "0.1.0"), Code::InvalidArgument);
    assert_eq!(folder(), was, "a whole toolchain was installed again");
}

// A damaged toolchain that an operation holds, or that is known to be from another archive, is left as it is.
#[test]
fn a_damaged_toolchain_is_not_replaced_in_use_or_by_another_archive() {
    let mut f = Fixture::new("toolchain-damaged-held");
    f.publish(&SyntheticToolchain::new("0.1.0"), Status::Active);
    f.m.install(&no_cancel(), "0.1.0").unwrap();
    let license = f.m.dirs.toolchain("0.1.0").join("LICENSE");
    let held = f.m.use_toolchain(&no_cancel(), "0.1.0").unwrap();
    overwrite(&license, "changed\n");
    want_code("in use", f.m.install(&no_cancel(), "0.1.0"), Code::Locked);
    assert_eq!(fs::read_to_string(&license).unwrap(), "changed\n");
    held.release().unwrap();

    let record = f.m.dirs.record("0.1.0");
    let mut rec = rack_schema::Install::parse(&fs::read(&record).unwrap()).unwrap();
    rec.archive_sha256 = digest(b"another archive");
    fs::write(&record, rack_schema::canonical(&rec.value()).unwrap()).unwrap();
    let e = want_code("another archive", f.m.install(&no_cancel(), "0.1.0"), Code::Integrity);
    assert!(e.to_string().contains("is installed from archive"), "{e}");
    assert_eq!(fs::read_to_string(&license).unwrap(), "changed\n");
}

// An install of a damaged toolchain that fails leaves it damaged and the default, and the next one puts it right.
#[test]
fn a_failed_repair_can_be_tried_again() {
    let mut f = Fixture::new("toolchain-repair-fails");
    let archive = f.publish(&SyntheticToolchain::new("0.1.0"), Status::Active);
    f.m.install(&no_cancel(), "0.1.0").unwrap();
    f.m.set_default(&no_cancel(), "0.1.0").unwrap();
    let url = download_url(&digest(&archive));
    fs::remove_dir_all(f.m.dirs.cas()).unwrap();
    f.origin.cut(&url, archive.len() / 3);
    overwrite(&f.m.dirs.toolchain("0.1.0").join("LICENSE"), "changed\n");
    f.m.install(&no_cancel(), "0.1.0").unwrap_err();
    let e = want_code("after the failure", f.m.use_toolchain(&no_cancel(), "0.1.0"), Code::Integrity);
    assert!(e.to_string().contains("run `rack toolchain install 0.1.0`"), "{e}");
    assert_eq!(f.m.default_toolchain().unwrap().as_deref(), Some("0.1.0"));
    f.origin.put(&url, archive);
    f.m.install(&no_cancel(), "0.1.0").unwrap();
    f.m.use_toolchain(&no_cancel(), "0.1.0").unwrap().release().unwrap();
}

// Reading every file of a toolchain takes long on a cold disk: a cancel ends it, and calls no toolchain damaged.
#[test]
fn a_check_of_the_toolchains_files_is_cancelled() {
    let mut f = Fixture::new("toolchain-cancelled");
    f.publish(&SyntheticToolchain::new("0.1.0"), Status::Active);
    f.m.install(&no_cancel(), "0.1.0").unwrap();
    let inst = f.m.use_toolchain(&no_cancel(), "0.1.0").unwrap();
    let cancel = no_cancel();
    cancel.cancel();
    want_code("a use", f.m.use_toolchain(&cancel, "0.1.0"), Code::Cancelled);
    want_code("a check of one in use", inst.verify(&cancel), Code::Cancelled);
    inst.verify(&no_cancel()).unwrap();
    inst.release().unwrap();
}

// However many threads read the files, each is checked, and of several that are wrong the first by path is named.
#[test]
fn several_threads_check_every_file_and_name_the_first_that_is_wrong() {
    let home = Home::new("tree-by-threads");
    let root = home.path().join("toolchain");
    let names: Vec<String> = (0..300).map(|n| format!("{}/{n:03}", ["a", "b", "c"][n / 100])).collect();
    let mut inv = crate::Inventory::new();
    for (n, name) in names.iter().enumerate() {
        // The early ones are long, so that a later one is found wrong before they are read.
        let data = vec![n as u8; if n < 100 { 20_000 } else { 10 }];
        fs::create_dir_all(root.join(name).parent().unwrap()).unwrap();
        fs::write(root.join(name), &data).unwrap();
        inv.insert(name.clone(), digest(&data));
    }
    let check = |readers| crate::inventory::verify_tree_by(readers, &no_cancel(), &inv, &root, &Default::default());
    for readers in [1, 2, 4, 9] {
        check(readers).unwrap();
        for name in names.iter().step_by(37).chain(names.last()) {
            let was = fs::read(root.join(name)).unwrap();
            fs::write(root.join(name), "changed").unwrap();
            let e = want_code(name, check(readers), Code::Integrity).to_string();
            assert!(e.contains(&format!("the toolchain's {name} no longer matches")), "{readers} threads, {name}: {e}");
            fs::write(root.join(name), was).unwrap();
        }
        let was: Vec<_> = ["a/097", "a/099", "b/100", "c/299"].map(|name| (name, fs::read(root.join(name)).unwrap())).into();
        was.iter().for_each(|(name, _)| fs::write(root.join(name), "changed").unwrap());
        for _ in 0..10 {
            let e = want_code("several", check(readers), Code::Integrity).to_string();
            assert!(e.contains("the toolchain's a/097 no longer matches"), "{readers} threads: {e}");
        }
        was.iter().for_each(|(name, data)| fs::write(root.join(name), data).unwrap());
    }
    fs::remove_file(root.join("b/150")).unwrap();
    assert!(want_code("one that lacks", check(4), Code::Integrity).to_string().contains("lacks b/150"));
}

#[test]
fn inventory_parsing() {
    let d = digest(b"x");
    let cases = [
        ("empty", String::new()),
        ("no newline", format!("{d}  a")),
        ("one space", format!("{d} a\n")),
        ("out of order", format!("{d}  b\n{d}  a\n")),
        ("repeated", format!("{d}  a\n{d}  a\n")),
        ("absolute", format!("{d}  /etc/passwd\n")),
        ("traversal", format!("{d}  ../x\n")),
        ("unclean", format!("{d}  a/./b\n")),
        ("itself", format!("{d}  files.sha256\n")),
        ("uppercase digest", format!("{}  a\n", d.to_uppercase())),
    ];
    for (name, text) in cases {
        want_code(name, parse_inventory(text.as_bytes()), Code::Integrity);
    }
    let inv = parse_inventory(format!("{d}  a\n{d}  b/c\n").as_bytes()).expect("a valid inventory");
    assert!(inv.len() == 2 && inv["b/c"] == d, "valid inventory: {inv:?}");
}

#[test]
fn dirs_from_env() {
    let mut env: BTreeMap<&str, &str> = BTreeMap::from([("HOME", "/home/u"), ("XDG_CACHE_HOME", "/var/cache/u")]);
    let d = Dirs::from_env(|k| env.get(k).map(OsString::from)).unwrap();
    assert_eq!(
        d,
        Dirs { data: "/home/u/.local/share/rattlerack".into(), cache: "/var/cache/u/rattlerack".into(), config: "/home/u/.config/rattlerack".into() }
    );
    env.insert("XDG_DATA_HOME", "relative");
    let err = Dirs::from_env(|k| env.get(k).map(OsString::from)).unwrap_err();
    assert!(err.to_string().contains("XDG_DATA_HOME"), "relative XDG_DATA_HOME: {err}");
}

// An operation that needs a toolchain installs it, once: with it there, neither the archive nor the catalog is
// fetched again. Offline it is missing, and nothing is asked of the registry.
#[test]
fn a_needed_toolchain_is_installed_once_and_never_offline() {
    let mut f = Fixture::new("toolchain-needed");
    let archive = f.publish(&SyntheticToolchain::new("0.1.0"), Status::Active);
    let (url, latest) = (download_url(&digest(&archive)), format!("{ORIGIN}/catalog/latest.json"));
    let err = want_code("offline", f.m.ensure_installed(&no_cancel(), "0.1.0", true), Code::ToolchainMissing);
    assert!(err.to_string().contains("--offline") && err.to_string().contains("rack fetch"), "{err}");
    assert!(f.state().is_empty() && f.origin.hits(&url) == 0 && f.origin.hits(&latest) == 0, "offline: {:?}", f.state());

    f.m.ensure_installed(&no_cancel(), "0.1.0", false).unwrap();
    f.m.use_toolchain(&no_cancel(), "0.1.0").unwrap().release().unwrap();
    let asked = f.origin.hits(&latest);
    f.m.ensure_installed(&no_cancel(), "0.1.0", false).unwrap();
    f.m.ensure_installed(&no_cancel(), "0.1.0", true).expect("installed, and offline");
    assert_eq!((f.origin.hits(&url), f.origin.hits(&latest)), (1, asked));
}

// A toolchain that the catalog withdrew or does not list is refused before anything of it is fetched.
#[test]
fn a_needed_toolchain_is_refused_before_it_is_fetched() {
    let mut f = Fixture::new("toolchain-needed-refused");
    let mut urls = vec![];
    for (id, status) in [("0.1.0", Status::Yanked), ("0.2.0", Status::Revoked), ("0.3.0", Status::Active)] {
        let archive = f.publish(&SyntheticToolchain::new(id), status);
        urls.push(download_url(&digest(&archive)));
    }
    let needs = |id: &str| f.m.ensure_installed(&no_cancel(), id, false);
    want_code("yanked", needs("0.1.0"), Code::Yanked);
    want_code("revoked", needs("0.2.0"), Code::Revoked);
    want_code("not listed", needs("9.9.9"), Code::ToolchainMissing);
    want_code("not a version", needs("../0.3.0"), Code::InvalidArgument);
    assert!(f.state().is_empty() && urls.iter().all(|u| f.origin.hits(u) == 0), "{:?}", f.state());
}

// One that another operation installs meanwhile is waited for, and not fetched again.
#[test]
fn a_toolchain_that_another_installs_is_waited_for() {
    let mut f = Fixture::new("toolchain-needed-twice");
    let archive = f.publish(&SyntheticToolchain::new("0.1.0"), Status::Active);
    let url = download_url(&digest(&archive));
    f.origin.pace(&url, Duration::from_millis(100));
    std::thread::scope(|s| {
        let all: Vec<_> = (0..3).map(|_| s.spawn(|| f.m.ensure_installed(&no_cancel(), "0.1.0", false))).collect();
        for one in all {
            one.join().unwrap().unwrap();
        }
    });
    assert_eq!(f.origin.hits(&url), 1);
}

// A toolchain is downloaded from its address on GitHub and the one that GitHub sends a client on to, and from no
// third host: neither the address that the catalog gives, nor another that GitHub might name.
#[test]
fn a_toolchain_comes_from_githubs_two_hosts() {
    let mut f = Fixture::new("toolchain-github");
    let archive = f.publish(&SyntheticToolchain::new("0.1.0"), Status::Active);
    let sha256 = digest(&archive);
    let github = linux_file(&f.catalog.toolchains[0]).archive.url;
    assert!(github.starts_with("https://github.com/"), "{github}");
    // Sent on to a third host, rack asks it nothing.
    let third = asset_url("0.1.0", &sha256);
    f.origin.redirect(&github, &third);
    let e = want_code("a third host", f.m.install(&no_cancel(), "0.1.0"), Code::Network);
    assert!(f.origin.hits(&third) == 0 && f.state().is_empty(), "{e}: {:?}", f.state());

    f.origin.redirect(&github, &download_url(&sha256));
    f.m.install(&no_cancel(), "0.1.0").unwrap();
    assert_eq!((f.origin.hits(&github), f.origin.hits(&download_url(&sha256)), f.origin.hits(&third)), (2, 1, 0));
}

// A catalog that is served without its platform list, or with another, is not taken: nothing is trusted or
// installed by it, and the one trusted before stands.
#[test]
fn a_catalog_without_its_own_platform_list_is_refused() {
    let mut f = Fixture::new("toolchain-lists");
    f.publish(&SyntheticToolchain::new("0.1.0"), Status::Active);
    f.m.catalog(&no_cancel(), false).unwrap();
    let first = f.catalog.clone();
    f.publish(&SyntheticToolchain::new("0.2.0"), Status::Active);
    let list = format!("{ORIGIN}/catalog/platforms/2.json");
    f.origin.remove(&list);
    let e = want_code("no list", f.m.install(&no_cancel(), "0.2.0"), Code::Integrity);
    assert!(e.to_string().contains("without the platform list") && e.to_string().contains("platforms/2.json"), "{e}");
    let mut other = first.next();
    other.issued = other.issued.add(1);
    for (what, served) in [("the list before", first.platforms_envelope()), ("another catalog's list", other.platforms_envelope())] {
        f.origin.put(&list, served);
        let e = want_code(what, f.m.install(&no_cancel(), "0.2.0"), Code::Integrity);
        assert!(e.to_string().contains("platform list refused"), "{what}: {e}");
    }
    assert!(f.state().is_empty() && f.m.catalog(&no_cancel(), true).unwrap().parsed.sequence == 1);

    // Served as it was made, it is taken, and asked for once.
    f.origin.put(&list, f.catalog.platforms_envelope());
    let asked = f.origin.hits(&list);
    f.m.install(&no_cancel(), "0.2.0").unwrap();
    f.m.catalog(&no_cancel(), false).unwrap();
    assert_eq!(f.origin.hits(&list), asked + 1);
}

/// The record of a can under a licence.
fn can(name: &str, license: &str, deps: &[(&str, &str)]) -> rack_schema::CanRecord {
    let lib = rack_registrytest::Library { deps: deps.iter().map(|(n, v)| (n.to_string(), v.to_string())).collect(), ..rack_registrytest::fixtures("0.1.0", "0.1.0")[0].clone() };
    let mut r = lib.record(b"archive", Time::from_unix(1_700_000_000));
    (r.name, r.license) = (name.into(), license.into());
    r
}

// The list of cans is taken with the catalog or not at all, and the two are read as one. A lock's earlier catalog has its
// list read only where the lock or the project names a can that the catalog lacks.
#[test]
fn a_catalog_is_read_with_its_list_of_cans() {
    let mut f = Fixture::new("toolchain-cans");
    f.publish(&SyntheticToolchain::new("0.1.0"), Status::Active);
    f.catalog.cans = vec![can("plain", "MIT", &[]), can("gnu", "GPL-3.0-only", &[]), can("on_gnu", "MIT", &[("gnu", "1.0.0")])];
    f.catalog.cans.iter_mut().for_each(|r| r.version = "1.0.0".into());
    f.catalog.serve(&f.origin);
    let list = format!("{ORIGIN}/catalog/cans/1.json");
    f.origin.remove(&list);
    let e = want_code("no list of cans", f.m.catalog(&no_cancel(), false), Code::Integrity);
    assert!(e.to_string().contains("without the list of cans") && e.to_string().contains("cans/1.json"), "{e}");
    f.origin.put(&list, f.catalog.cans_envelope());
    let cat = f.m.catalog(&no_cancel(), false).unwrap();
    assert!(["plain", "gnu", "on_gnu"].iter().all(|n| cat.lists(n, "1.0.0")));
    let alone = rack_schema::Payload::parse(&cat.payload).unwrap();
    assert_eq!(alone.cans.iter().map(|r| r.name.as_str()).collect::<Vec<_>>(), ["plain"], "what an older rack reads");
    assert!(f.m.catalog(&no_cancel(), true).unwrap().lists("gnu", "1.0.0"), "offline");

    // Another computer's lock names catalog 1, whose list is not here.
    let digest = digest(&cat.payload);
    std::fs::remove_file(f.m.trust_store().cans_path(1)).unwrap();
    let needs = |name: &str| [(name.to_string(), "1.0.0".to_string())];
    let asked = f.origin.hits(&list);
    assert!(!f.m.snapshot(&no_cancel(), 1, &digest, &needs("plain"), false).unwrap().lists("gnu", "1.0.0"));
    assert_eq!(f.origin.hits(&list), asked, "a list that is not needed was asked for");
    want_code("offline", f.m.snapshot(&no_cancel(), 1, &digest, &needs("gnu"), true), Code::CacheMiss);
    assert!(f.m.snapshot(&no_cancel(), 1, &digest, &needs("gnu"), false).unwrap().lists("on_gnu", "1.0.0"));
    assert!(f.m.snapshot(&no_cancel(), 1, &digest, &needs("gnu"), true).unwrap().lists("gnu", "1.0.0"), "kept");
    // Another catalog's list is refused, and a catalog from before the first list is read alone.
    std::fs::remove_file(f.m.trust_store().cans_path(1)).unwrap();
    f.origin.put(&list, f.catalog.next().cans_envelope());
    want_code("another's", f.m.snapshot(&no_cancel(), 1, &digest, &needs("gnu"), false), Code::Integrity);
    f.origin.remove(&list);
    assert!(!f.m.snapshot(&no_cancel(), 1, &digest, &needs("gnu"), false).unwrap().lists("gnu", "1.0.0"));
}

// A later kind of can, whose record has fields that nobody knows yet, is told of by the rack that it needs, and every other can is there as before:
// online, from the cache, in the next catalog and in the one that a lock names.
#[test]
fn a_can_that_needs_a_later_rack_stops_no_other() {
    let mut f = Fixture::new("toolchain-later-cans");
    f.publish(&SyntheticToolchain::new("0.1.0"), Status::Active);
    f.catalog.cans = vec![can("plain", "MIT", &[]), can("gnu", "GPL-3.0-only", &[])];
    f.catalog.cans.iter_mut().for_each(|r| r.version = "1.0.0".into());
    f.catalog.serve(&f.origin);
    let later = |c: &Catalog| c.cans_envelope_with(&[(rack_registrytest::LATER_RECORD, "somebody of a later kind")], &[rack_registrytest::LATER_PROOF]);
    f.origin.put(&format!("{ORIGIN}/catalog/cans/1.json"), later(&f.catalog));
    let told = "tools 3.0.0 needs rack 999.0.0 or newer: update rack";
    let good = |cat: &rack_trust::Catalog, what: &str| {
        for name in ["plain", "gnu"] {
            cat.use_can(name, "1.0.0", Use::Fresh).unwrap_or_else(|e| panic!("{what}: {name}: {e}"));
        }
        let e = cat.use_can("tools", "3.0.0", Use::Fresh).unwrap_err();
        assert!(e.code == Code::Resolution && e.to_string() == told, "{what}: {e}");
        assert!(cat.needs_later_rack("tools", None).is_some() && cat.needs_later_rack("tools", Some("3.0.1")).is_none() && cat.needs_later_rack("gnu", None).is_none());
        assert!(cat.use_can("tools", "3.0.1", Use::Fresh).unwrap_err().to_string().contains("the catalog lists no release tools@3.0.1"));
    };
    let first = f.m.catalog(&no_cancel(), false).unwrap();
    good(&first, "online");
    good(&f.m.catalog(&no_cancel(), true).unwrap(), "from the cache");
    let digest = digest(&first.payload);

    // The next list has it still, or is refused.
    let next = Catalog { before_cans: Some(self::digest(&rack_schema::Envelope::parse(&later(&f.catalog)).unwrap().payload)), ..f.catalog.next() };
    next.serve(&f.origin);
    let e = want_code("dropped", f.m.catalog(&no_cancel(), false), Code::Integrity);
    assert!(e.to_string().contains("it lacks a release that the trusted one has"), "{e}");
    f.origin.put(&format!("{ORIGIN}/catalog/cans/2.json"), later(&next));
    good(&f.m.catalog(&no_cancel(), false).unwrap(), "the next");
    std::fs::remove_file(f.m.trust_store().cans_path(1)).unwrap();
    good(&f.m.snapshot(&no_cancel(), 1, &digest, &[("gnu".into(), "1.0.0".into())], false).unwrap(), "a lock's");
}

/// A Mac with Apple silicon.
fn mac(f: &Fixture) -> Host {
    let mut h = fake_host(&f.home.path().join("mac"), "");
    (h.os, h.arch) = ("macos".into(), "arm64".into());
    h
}

// Each platform installs its own file of a toolchain. One that has none is told where the toolchain is out, and a
// platform that this rack does not know stops nothing.
#[test]
fn a_platform_installs_its_own_file() {
    let mut f = Fixture::new("toolchain-platforms");
    let linux = SyntheticToolchain::new("0.1.0");
    // The Mac's is another archive, with another compiler.
    let mut own = SyntheticToolchain::new("0.1.0");
    own.entries.insert("bin/rattle".into(), Entry::exe("#!/bin/sh\necho 'usage: rattle STEP (a Mac)'\n"));
    own.manifest.compiler_sha256 = digest(&own.entries["bin/rattle"].body);
    own.manifest.target = MACOS_ARM64.into();
    let archive = own.archive();
    let file = platform_record(&own.manifest, &archive, MACOS_ARM64, issued());
    let unknown = platform_record(&own.manifest, &archive, "plan9-riscv64", issued());

    f.catalog.files = vec![unknown.clone()];
    let of_linux = f.publish(&linux, Status::Active);
    let here = std::mem::replace(&mut f.m.host, Host::system());
    f.m.host = mac(&f);
    let e = want_code("not out for a Mac", f.m.install(&no_cancel(), "0.1.0"), Code::ToolchainMissing);
    assert!(e.to_string().contains("not out for this Mac. It is out for linux-x86_64 and plan9-riscv64"), "{e}");
    assert!(f.m.list(&no_cancel(), false).unwrap().available.unwrap().is_empty(), "a toolchain that is not out here is listed as available");

    let mut next = f.catalog.next();
    next.files = vec![file.clone(), unknown];
    next.serve(&f.origin);
    f.origin.put_file(&file, archive.clone());
    assert_eq!(f.m.install(&no_cancel(), "0.1.0").unwrap().sha256, digest(&archive));
    assert_eq!((f.origin.hits(&download_url(&digest(&archive))), f.origin.hits(&download_url(&digest(&of_linux)))), (1, 0));
    f.m.remove(&no_cancel(), "0.1.0").unwrap();

    f.m.host = here;
    assert_eq!(f.m.install(&no_cancel(), "0.1.0").unwrap().sha256, digest(&of_linux));

    // The Mac's file alone is withdrawn: there it is refused before it is fetched, and here nothing changes.
    let mut last = next.next();
    last.files[0].status = Status::Revoked;
    last.serve(&f.origin);
    f.m.remove(&no_cancel(), "0.1.0").unwrap();
    f.m.install(&no_cancel(), "0.1.0").unwrap();
    f.m.remove(&no_cancel(), "0.1.0").unwrap();
    f.m.host = mac(&f);
    let e = want_code("revoked on a Mac", f.m.install(&no_cancel(), "0.1.0"), Code::Revoked);
    assert!(e.to_string().contains("macos-arm64"), "{e}");
    assert_eq!(last.files[0].platform, MACOS_ARM64);
    assert!(last.platforms().file("0.1.0", LINUX_X86_64).is_some());
}

// What a toolchain needs a rack to understand is in its own archive, and is read before anything of it runs. One from before that says nothing, and
// needs nothing.
#[test]
fn a_toolchain_that_needs_a_newer_rack_is_refused_before_it_runs() {
    let facts = |text: &str| {
        let mut f = Fixture::new("toolchain-facts");
        let mut syn = SyntheticToolchain::new("0.1.0");
        let ran = f.m.dirs.cache.join("ran");
        fs::create_dir_all(&f.m.dirs.cache).unwrap();
        syn.entries.insert("facts.json".into(), Entry::file(text));
        syn.entries.insert("bin/bazel".into(), Entry::exe(format!("#!/bin/sh\ntouch {}\n[ \"$1\" = --version ] && echo 'bazel 9.3.1'\n", ran.display())));
        f.publish(&syn, Status::Active);
        let installed = f.m.install(&no_cancel(), "0.1.0");
        (f, installed, ran.exists())
    };
    let (f, installed, ran) = facts(r#"{"schema":1,"kind":"toolchain","needs":[],"toolchain":"0.1.0","wings":2}"#);
    assert!(installed.is_ok() && ran, "{installed:?}");
    f.m.use_toolchain(&no_cancel(), "0.1.0").unwrap().release().unwrap();
    for (text, code, says) in [
        (r#"{"schema":1,"kind":"toolchain","needs":["feathers"],"toolchain":"0.1.0"}"#, Code::ToolchainMissing, "toolchain 0.1.0 cannot be used by this rack: it needs what this rack does not understand (feathers): run `rack self update`"),
        (r#"{"schema":2,"kind":"toolchain"}"#, Code::ToolchainMissing, "(form 2 of it)"),
        (r#"{"schema":1,"kind":"toolchain","needs":[],"toolchain":"0.2.0"}"#, Code::Integrity, "its facts.json is of toolchain 0.2.0"),
        (r#"{"schema":1,"kind":"toolchain","toolchain":"0.1.0"}"#, Code::Integrity, "needs: is required"),
    ] {
        let (f, installed, ran) = facts(text);
        let e = want_code(text, installed, code);
        assert!(e.to_string().contains(says) && !ran && f.m.store().unwrap().installed.is_empty(), "{text}: {e}");
    }
    // An installed one that an older rack finds there is refused the same way, and none has facts that its list does not have.
    let (f, _, _) = facts(r#"{"schema":1,"kind":"toolchain","needs":[],"toolchain":"0.1.0"}"#);
    let at = f.m.dirs.toolchain("0.1.0").join("facts.json");
    fs::set_permissions(&at, fs::Permissions::from_mode(0o644)).unwrap();
    fs::write(&at, r#"{"schema":1,"kind":"toolchain","needs":["feathers"],"toolchain":"0.1.0"}"#).unwrap();
    want_code("changed since", f.m.hold_toolchain("0.1.0"), Code::Integrity);
}

// The skills that a toolchain brings are read by its list, and no more than there may be.
#[test]
fn a_toolchains_skills_are_read_as_its_list_has_them() {
    let mut f = Fixture::new("toolchain-skills");
    let mut syn = SyntheticToolchain::new("0.1.0");
    for path in ["skills/antt/SKILL.md", "skills/rattle/SKILL.md", "skills/rattle/references/new.md", "skills/other/SKILL.md"] {
        syn.entries.insert(path.into(), Entry::file(path));
    }
    f.publish(&syn, Status::Active);
    f.publish(&SyntheticToolchain::new("0.2.0"), Status::Active);
    for id in ["0.1.0", "0.2.0"] {
        f.m.install(&no_cancel(), id).unwrap();
    }
    let with = f.m.hold_toolchain("0.1.0").unwrap();
    assert_eq!(with.skills().unwrap().into_keys().collect::<Vec<_>>(), ["antt/SKILL.md", "rattle/SKILL.md", "rattle/references/new.md"]);
    let without = f.m.hold_toolchain("0.2.0").unwrap();
    assert!(with.brings_skills() && !without.brings_skills() && without.skills().unwrap().is_empty());
    let at = f.m.dirs.toolchain("0.1.0").join("skills/antt/SKILL.md");
    fs::set_permissions(&at, fs::Permissions::from_mode(0o644)).unwrap();
    fs::write(&at, "somebody's").unwrap();
    let e = want_code("changed", with.skills(), Code::Integrity);
    assert!(e.to_string().contains("run `rack toolchain install 0.1.0`"), "{e}");
}
