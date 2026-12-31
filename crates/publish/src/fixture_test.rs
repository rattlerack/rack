//! The fixtures: a synthetic toolchain (its toolchain.json and catalog record), real library trees generated
//! with rack's own generators, and registry repositories in git with their catalog state.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::process::Command;

use ed25519_dalek::SigningKey;
use rack_failure::{Code, Error, Result};
use rack_registrytest::{Home, Library};
use rack_schema::names::ToolchainNames;
use rack_schema::{Change, Entry, EntryVersion, Manifest, RegistryConfig, ReviewPolicy, ToolchainManifest, ToolchainRecord, Status, Time};

use crate::*;
use rack_schema::ROOT_FOLDER;

/// 2026-12-19T12:00:00Z.
pub(crate) const T0: Time = Time::from_unix(1_797_681_600);

pub(crate) struct FixtureToolchain {
    pub manifest: ToolchainManifest,
    pub record: ToolchainRecord,
    pub names: ToolchainNames,
}

pub(crate) fn new_toolchain(id: &str) -> FixtureToolchain {
    let s = rack_registrytest::SyntheticToolchain::new(id);
    let archive = s.archive();
    let record = rack_registrytest::record(&s.manifest, &archive, Status::Active, T0);
    let names = s.names();
    FixtureToolchain { manifest: s.manifest, record, names }
}

/// A valid library can for the toolchain, the fixture registry's library with its name, version
/// and dependencies.
pub(crate) fn lib_tree(toolchain: &ToolchainManifest, name: &str, version: &str, deps: &[(&str, &str)]) -> Tree {
    let lib = Library { build_deps: Default::default(), more: Default::default(), given: vec![], large: false,
        name: name.into(),
        version: version.into(),
        deps: deps.iter().map(|(n, v)| (n.to_string(), v.to_string())).collect(),
        test_deps: Default::default(),
        const_eval: false,
        links: None,
        source: format!("//! {name}\n\n#[total]\npub fn id(value: u8) -> u8 {{ value }}\n\n#[test]\nfn is_itself() {{\n    assert!(id(7) == 7);\n}}\n"),
        toolchains: vec![toolchain.id.clone()],
        state: Status::Active,
        reason: String::new(),
        program: false,
    };
    tree_of(&lib)
}

pub(crate) fn tree_of(can: &Library) -> Tree {
    let files = can.files().expect("the fixture can's files");
    Tree::new(files.into_iter().map(|(path, e)| File { path, data: e.body }).collect())
}

/// A valid can tree of a program, as rack can prepare reads one.
pub(crate) fn program_tree(toolchain: &ToolchainManifest, name: &str) -> Tree {
    let source = "//! Says yes.\n\nfn main() {}\n\n#[test]\nfn holds() {}\n".to_string();
    tree_of(&Library::new(name, "1.0.0", &[("buzztail", "1.0.0")], source, &[&toolchain.id]).as_program())
}

/// Runs git in `dir` with a fixed identity, and fails the test on error.
pub(crate) fn git(dir: &Path, args: &[&str]) -> String {
    let out = Command::new("git")
        .arg("-C")
        .arg(dir)
        .args(["-c", "user.name=rack test", "-c", "user.email=test@rattlerack.test", "-c", "commit.gpgsign=false"])
        .args(args)
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .output()
        .expect("git runs");
    assert!(out.status.success(), "git {args:?}: {}{}", String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr));
    String::from_utf8_lossy(&out.stdout).trim().to_string()
}

pub(crate) fn write_file(path: &Path, data: &[u8]) {
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, data).unwrap();
}

/// A registry repository under test.
pub(crate) struct TestRegistry {
    pub home: Home,
    /// The registry's folder.
    pub repo: PathBuf,
    pub key: SigningKey,
    pub state: State,
    /// The toolchain that cans are made for and checked with.
    pub toolchain: FixtureToolchain,
    /// The toolchains before it, installed too.
    pub earlier: Vec<FixtureToolchain>,
}

/// A version of a can that the index lists, and the clone of the can's repository.
#[derive(Debug, Clone)]
pub(crate) struct Submitted {
    pub name: String,
    pub version: String,
    pub clone: PathBuf,
}

/// Makes a registry's catalog state, with the toolchain in its ledger, in a folder of its own, and an
/// index with no can.
pub(crate) fn new_registry(toolchain: FixtureToolchain, review: ReviewPolicy) -> TestRegistry {
    let home = Home::new("publish");
    let repo = home.path().join("registry");
    std::fs::create_dir_all(home.path().join("index").join(CANS_DIR)).unwrap();
    let key = SigningKey::from_bytes(&[7; 32]);
    let cfg = RegistryConfig {
        registry_id: rack_registrytest::REGISTRY_ID.into(),
        origin: rack_registrytest::ORIGIN.into(),
        public_key: key.verifying_key().to_bytes(),
        release_registry: rack_registrytest::RELEASES.into(),
        review,
    };
    init_state(&repo, &cfg).unwrap();
    let mut state = State::open(&repo).unwrap();
    state.append(Change::AddToolchain(toolchain.record.clone()), T0).unwrap();
    TestRegistry { home, repo, key, state, toolchain, earlier: vec![] }
}

impl TestRegistry {
    /// The installed toolchains: the fixture's and those before it.
    pub fn toolchains(&self) -> impl Fn(&str) -> Result<(ToolchainManifest, ToolchainNames)> + use<> {
        let installed: Vec<_> = self.earlier.iter().chain([&self.toolchain]).map(|t| (t.manifest.clone(), t.names.clone())).collect();
        move |id: &str| installed.iter().find(|(m, _)| m.id == id).cloned().ok_or_else(|| Error::new(Code::ToolchainMissing, format!("toolchain {id} is not installed")))
    }

    /// Reads the registry's state from disk again.
    pub fn reopen(&mut self) {
        self.state = State::open(&self.repo).unwrap();
    }

    /// A new temporary folder under the test's home.
    pub fn temp(&self, stem: &str) -> PathBuf {
        for n in 0.. {
            let p = self.home.path().join(format!("{stem}-{n}"));
            if !p.exists() {
                return p;
            }
        }
        unreachable!()
    }

    /// The index's root.
    pub fn index_dir(&self) -> PathBuf {
        self.home.path().join("index")
    }

    pub fn index(&self) -> Index {
        Index::read(&self.index_dir()).unwrap()
    }

    /// Where a can's entry is.
    pub fn entry_file(&self, name: &str) -> PathBuf {
        self.index_dir().join(CANS_DIR).join(format!("{name}.toml"))
    }

    /// Changes the text of a can's entry.
    pub fn edit_entry(&self, name: &str, old: &str, new: &str) {
        let text = std::fs::read_to_string(self.entry_file(name)).unwrap();
        assert!(text.contains(old), "{name}'s entry has no {old:?}: {text}");
        std::fs::write(self.entry_file(name), text.replacen(old, new, 1)).unwrap();
    }

    /// Commits a can's tree at the root of a repository of its own, beside files that are not the
    /// can's, clones it, and lists the version in the index as the owner's. `edit` changes the
    /// repository's files before the commit; the index names the digest of the tree given.
    pub fn submit(&self, tree: &Tree, owner: &str, edit: Option<&dyn Fn(&Path)>) -> Submitted {
        self.submit_in(tree, owner, ROOT_FOLDER, edit)
    }

    /// The same, with the can in a folder of its repository.
    pub fn submit_in(&self, tree: &Tree, owner: &str, folder: &str, edit: Option<&dyn Fn(&Path)>) -> Submitted {
        let m = Manifest::parse(tree.get(rack_project::MANIFEST_FILE).unwrap()).unwrap();
        let origin = self.temp("origin");
        let project = if folder == ROOT_FOLDER { origin.clone() } else { origin.join(folder) };
        for f in &tree.files {
            write_file(&project.join(&f.path), &f.data);
        }
        write_file(&project.join("conformance/run.sh"), b"#!/bin/sh\n");
        std::os::unix::fs::symlink("run.sh", project.join("conformance/link")).unwrap();
        if let Some(edit) = edit {
            edit(&project);
        }
        git(&origin, &["init", "-q", "-b", "main"]);
        git(&origin, &["add", "-A"]);
        git(&origin, &["commit", "-q", "-m", &format!("{} {}", m.name, m.version)]);
        let clone = self.temp("clone");
        git(&origin, &["clone", "-q", ".", clone.to_str().unwrap()]);
        let repository = format!("https://github.com/{owner}/{}", m.name);
        git(&clone, &["remote", "set-url", "origin", &format!("{repository}.git")]);
        let archive = pack(&m.name, &m.version, tree).unwrap();
        let v = EntryVersion {
            version: m.version.clone(),
            repository,
            folder: folder.into(),
            commit: git(&clone, &["rev-parse", "HEAD"]),
            sha256: rack_project::sha256(&archive),
            recipe: None,
            foreign: vec![], libraries: Default::default(),
            packages: vec![],
            left_out: vec![],
            state: Status::Active,
            reason: None,
        };
        let mut versions = std::fs::read(self.entry_file(&m.name)).map(|data| Entry::parse(&m.name, &data).unwrap().versions).unwrap_or_default();
        versions.retain(|have| have.version != v.version);
        versions.push(v);
        let mut text = format!("schema = 1\nowner = \"{owner}\"\nowner-id = {}\n", owner.len());
        versions.iter().for_each(|v| text.push_str(&format!("\n{}", v.text())));
        std::fs::write(self.entry_file(&m.name), text).unwrap();
        Submitted { name: m.name, version: m.version, clone }
    }
}

/// The rule a policy failure names, or "" when it is not a policy failure.
pub(crate) fn rule_of(err: &Error) -> String {
    if err.code == Code::Policy { err.text("rule").unwrap_or_default().to_string() } else { String::new() }
}

/// Fails unless `res` is a policy failure, exit status 8, naming `rule`.
#[track_caller]
pub(crate) fn want_rule<T: std::fmt::Debug>(res: Result<T>, rule: &str) {
    match res {
        Ok(v) => panic!("accepted ({v:?}); want a {rule} policy failure"),
        Err(e) => {
            assert_eq!(rule_of(&e), rule, "failed with {e}, want rule {rule}");
            assert_eq!(rack_failure::code_of(&e).exit_status(), 8, "exit status of {e}");
        }
    }
}

/// The deps of a manifest, as a map.
pub(crate) fn deps(pairs: &[(&str, &str)]) -> BTreeMap<String, String> {
    pairs.iter().map(|(n, v)| (n.to_string(), v.to_string())).collect()
}
