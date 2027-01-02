//! The registry, the user's home and the projects of a journey.

use std::ffi::OsString;
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::time::Duration;

use rack_failure::{Code, Error, Result};
use rack_progress::Progress;
use rack_registrytest::{Catalog, Entry, Home, Library, Origin, SyntheticToolchain, download_url, fixtures, record, root};
use rack_schema::{Status, Time};
use rack_toolchain::{Dirs, Host, Manager};
use rack_transport::Cancel;
use rack_workflow::{Env, LockOptions};

use crate::scripted::Scripted;
use crate::terminal::Cmd;

/// The registry, served by the process that holds it: the same bytes for the same time of issue.
pub struct Registry {
    pub origin: Origin,
    /// The first promotion list, by which the installed toolchain is the promoted one.
    promotions: rack_schema::Promotions,
    catalog: Catalog,
}

/// What a journey has somebody change on the way from the registry.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Forged {
    /// The archive of the program framed.
    Program,
    /// The archive of a can that it is built from.
    Can,
    /// What the catalog says of a release, with no signature for it.
    Catalog,
}

impl Registry {
    /// `pace` is how long each piece of the second toolchain takes to come.
    pub fn new(issued: Time, pace: Option<Duration>) -> Registry {
        let origin = Origin::new();
        let mut cat = Catalog { sequence: 1, issued, previous: None, toolchains: vec![], cans: vec![], files: vec![], before: None, before_cans: None };
        for id in ["0.1.0", "0.2.0"] {
            let mut syn = SyntheticToolchain::new(id);
            if id == "0.2.0" {
                syn.entries.insert("rattle/library/pad".into(), Entry::file(noise(1 << 20)));
            }
            let archive = syn.archive();
            let r = record(&syn.manifest, &archive, Status::Active, issued);
            origin.put_toolchain(&r, archive);
            if let (Some(pace), "0.2.0") = (pace, id) {
                origin.pace(&download_url(&r.archive.sha256), pace);
            }
            cat.toolchains.push(r);
        }
        cat.cans = rack_registrytest::publish(Some(&origin), &fixtures("0.1.0", "0.2.0"), issued).unwrap();
        cat.serve(&origin);
        let promotions = cat.promotions(&[(rack_schema::LINUX_X86_64, "0.1.0", "0.1.0")]);
        rack_registrytest::serve_promotions(&origin, &promotions);
        Registry { origin, promotions, catalog: cat }
    }

    /// Promotes this toolchain after the one that is installed.
    pub fn promote(&self, toolchain: &str) {
        let mut list = rack_registrytest::promotions_after(&self.promotions);
        list.promotions.extend(self.catalog.promotions(&[(rack_schema::LINUX_X86_64, toolchain, "0.1.0")]).promotions);
        rack_registrytest::serve_promotions(&self.origin, &list);
    }

    /// Has the registry's host lose the archives of a can that the catalog lists.
    pub fn lose(&self, name: &str) {
        self.catalog.cans.iter().filter(|r| r.name == name).for_each(|r| self.origin.remove(&r.archive.url));
    }

    /// Goes on to this catalog of the registry's, each after the one before:
    ///
    /// 2. the programs framed 0.1.0, which is built from the cans left and base, unseen, which nobody
    ///    installs, and lone, which needs no can and was checked with both toolchains;
    /// 3. framed 0.2.0;
    /// 4. framed 0.2.0 and the can left are yanked;
    /// 5. framed 0.1.0 is revoked.
    pub fn advance(&mut self, to: i64, forged: Option<Forged>) {
        let program = |name: &str, version: &str| Library::new(name, version, &[("left", "1.0.0")], "//! A fixture program.\n\nfn main() {}\n".into(), &["0.1.0"]).as_program();
        while self.catalog.sequence < to {
            let mut next = self.catalog.next();
            let new = match next.sequence {
                2 => vec![program("framed", "0.1.0"), program("unseen", "1.0.0"), Library { deps: Default::default(), toolchains: vec!["0.1.0".into(), "0.2.0".into()], ..program("lone", "1.0.0") }],
                3 => vec![program("framed", "0.2.0")],
                _ => vec![],
            };
            next.cans.extend(rack_registrytest::publish(Some(&self.origin), &new, next.issued).unwrap());
            let withdrawn: &[(&str, &str, Status)] = match next.sequence {
                4 => &[("framed", "0.2.0", Status::Yanked), ("left", "1.0.0", Status::Yanked)],
                5 => &[("framed", "0.1.0", Status::Revoked)],
                _ => &[],
            };
            for (name, version, state) in withdrawn {
                let r = next.cans.iter_mut().find(|r| r.name == *name && r.version == *version).unwrap();
                (r.state, r.reason) = (*state, Some(format!("{name} {version} has a defect")));
            }
            next.cans.sort_by(|a, b| (&a.name, &a.version).cmp(&(&b.name, &b.version)));
            next.serve(&self.origin);
            self.catalog = next;
        }
        let change = |name: &str| {
            for r in self.catalog.cans.iter().filter(|r| r.name == name) {
                self.origin.put(&r.archive.url, vec![0; r.archive.size_bytes as usize]);
            }
        };
        match forged {
            None => {}
            Some(Forged::Program) => change("framed"),
            Some(Forged::Can) => change("base"),
            Some(Forged::Catalog) => {
                let envelope = |c: &Catalog| rack_schema::Envelope::parse(&c.envelope()).unwrap();
                let mut other = self.catalog.clone();
                other.cans.iter_mut().filter(|r| r.name == "framed").for_each(|r| r.archive.sha256 = "0".repeat(64));
                let forged = rack_schema::Envelope { payload: envelope(&other).payload, ..envelope(&self.catalog) };
                rack_registrytest::serve_envelopes(&self.origin, self.catalog.sequence, rack_schema::canonical(&forged.value()).unwrap(), self.catalog.platforms_envelope(), self.catalog.cans_envelope());
            }
        }
    }
}

/// Bytes that no compression makes fewer.
fn noise(n: usize) -> Vec<u8> {
    let mut x = 0x9e37_79b9_7f4a_7c15_u64;
    std::iter::repeat_with(|| {
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        x.to_le_bytes()
    })
    .flatten()
    .take(n)
    .collect()
}

/// A supported host, but for its sandbox.
pub fn host(at: &Path) -> Host {
    let write = |p: &str, content: &str| {
        let path = at.join(p);
        // Several commands may start in one world at once, and none may find a file of its host half written.
        if fs::read_to_string(&path).is_ok_and(|there| there == content) {
            return;
        }
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        let whole = path.with_extension(format!("{}", std::process::id()));
        fs::write(&whole, content).unwrap();
        fs::rename(whole, path).unwrap();
    };
    write("proc/cpuinfo", "processor\t: 0\nflags\t\t: fpu sse2 avx avx2\n");
    write("proc/meminfo", "MemTotal:       32809472 kB\n");
    write("etc/os-release", "NAME=\"Ubuntu\"\nVERSION_ID=\"24.04\"\nID=ubuntu\n");
    let mut h = Host::system();
    h.root = at.into();
    h.os = "linux".into();
    h.arch = "amd64".into();
    h.cgroups = Box::new(|| Err(Error::new(Code::UnsupportedHost, "no delegated cgroup here")));
    h.sandbox = Box::new(|_| Err(Error::new(Code::Internal, "no sandbox here")));
    h
}

/// The toolchain manager of the user whose world is at `at`.
pub fn manager(at: &Path, registry: &Registry, progress: &Progress) -> Result<Manager> {
    let home = at.join("home");
    let (catalog_policy, archive_policy, toolchain_policy, recorded_policy) = registry.origin.policies();
    Ok(Manager {
        dirs: Dirs::from_env(|k| (k == "HOME").then(|| OsString::from(&home)))?,
        root: root(),
        catalog_policy,
        archive_policy,
        toolchain_policy,
        recorded_policy,
        host: host(&at.join("host")),
        now: None,
        lock_wait: Duration::from_secs(20),
        told_old: Default::default(),
        progress: progress.clone(),
    })
}

/// A world of a journey's own, removed when dropped: toolchain 0.1.0 is installed and the default; `app`
/// is a locked program, `frames` a library that was never locked, and `site` a workspace of the
/// library `wire` and the programs `policy` and `probe`.
pub struct World {
    /// The executable of rack on a world.
    pub(crate) rack: &'static str,
    home: Home,
    pub issued: Time,
}

impl World {
    /// The world of the journey `name`, played by the executable `rack`.
    pub fn new(rack: &'static str, name: &str) -> World {
        let (home, issued) = (Home::new(&format!("journey-{name}")), Time::now().add(-60));
        let at = home.path();
        fs::create_dir_all(at.join("home")).unwrap();
        let registry = Registry::new(issued, None);
        let m = manager(at, &registry, &Progress::default()).unwrap();
        let cancel = Cancel::new();
        m.install(&cancel, "0.1.0").unwrap();
        m.set_default(&cancel, "0.1.0").unwrap();
        let toolchain = m.use_toolchain(&rack_transport::Cancel::new(), "0.1.0").unwrap();
        let make = |parent: &Path, name: &str, kind: &str| rack_project::init(parent, name, kind, &toolchain.manifest).unwrap().path;
        make(at, "app", "bin");
        rack_registrytest::fill_in(&make(at, "frames", "lib"));
        let site = at.join("site");
        fs::create_dir(&site).unwrap();
        fs::write(site.join("rack-workspace.toml"), "schema = 1\nmembers = [\n    \"wire\",\n    \"policy\",\n    \"probe\",\n]\n").unwrap();
        for (name, kind) in [("wire", "lib"), ("policy", "bin"), ("probe", "bin")] {
            rack_registrytest::fill_in(&make(&site, name, kind));
        }
        toolchain.release().unwrap();
        let w = World { rack, home, issued };
        for project in ["app", "site"] {
            w.lock(&m, &cancel, project);
        }
        w
    }

    fn lock(&self, m: &Manager, cancel: &Cancel, project: &str) {
        let sandbox = || Ok(Box::new(Scripted::default()) as Box<dyn rack_bazel::Confine>);
        let e = Env {
            manager: m,
            sandbox: &sandbox,
            jobs: 1,
            memory_mb: 1024,
            limits: rack_bazel::NO_LIMITS,
            progress: Progress::default(),
            lock_wait: Duration::from_secs(5),
            downloads: None,
            with: None,
            cancel,
        };
        rack_workflow::lock(&e, &self.at(project), &LockOptions { regenerate: false, update: vec![], offline: false }).unwrap_or_else(|e| panic!("lock {project}: {e}"));
    }

    /// Changes a file of the world as an author does who saves another text: an empty line comes at its end.
    pub fn edit(&self, rel: &str) {
        let file = self.at(rel);
        let was = std::fs::read_to_string(&file).unwrap();
        std::fs::write(&file, was + "\n").unwrap();
    }

    /// Makes a file of the installed toolchain that every check reads take minutes to read, as a whole toolchain does on
    /// a slow disk: a terabyte of it is a hole. What this returns puts the file back.
    pub fn slow_toolchain(&self) -> impl FnOnce() + use<> {
        let file = self.at("home/.local/share/rattlerack/toolchains/0.1.0/bin/antt");
        let (was, mode) = (fs::read(&file).unwrap(), fs::metadata(&file).unwrap().permissions());
        fs::set_permissions(&file, fs::Permissions::from_mode(0o755)).unwrap();
        fs::OpenOptions::new().write(true).open(&file).unwrap().set_len(1 << 40).unwrap();
        move || {
            fs::write(&file, was).unwrap();
            fs::set_permissions(&file, mode).unwrap();
        }
    }

    /// The processes of rack that ran in this world so far: the id of each, and its arguments.
    pub fn ran(&self) -> Vec<(libc::pid_t, String)> {
        let ran = fs::read_to_string(self.at("ran")).unwrap_or_default();
        ran.lines().map(|l| l.split_once(' ').unwrap()).map(|(pid, args)| (pid.parse().unwrap(), args.to_string())).collect()
    }

    /// A path in the world.
    pub fn at(&self, rel: &str) -> PathBuf {
        self.home.path().join(rel)
    }

    /// `rack ARGS` run in the world's folder `dir`.
    pub fn rack(&self, dir: &str, args: &[&str]) -> Cmd {
        Cmd::new(self, dir, args)
    }

    /// A path in what rack keeps of the project in the world's folder `dir`.
    pub fn kept(&self, dir: &str, rel: &str) -> PathBuf {
        let homes = Dirs::from_env(|k| (k == "HOME").then(|| OsString::from(self.at("home")))).unwrap().homes();
        homes.of(&self.at(dir)).unwrap().at(rel)
    }

    /// Every file of a folder, with its bytes.
    pub fn files(&self, dir: &str) -> Vec<(PathBuf, Vec<u8>)> {
        fn walk(dir: &Path, out: &mut Vec<(PathBuf, Vec<u8>)>) {
            let mut entries: Vec<_> = fs::read_dir(dir).unwrap().map(|e| e.unwrap().path()).collect();
            entries.sort();
            for p in entries {
                if p.is_dir() {
                    walk(&p, out);
                } else {
                    out.push((p.clone(), fs::read(&p).unwrap()));
                }
            }
        }
        let mut out = vec![];
        walk(&self.at(dir), &mut out);
        out
    }
}
