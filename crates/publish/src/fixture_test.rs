//! The fixtures: a synthetic SDK (its sdk.json and catalog record), real library trees generated
//! with rack's own generators, and registry repositories in git with their catalog state.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::process::Command;

use ed25519_dalek::SigningKey;
use rack_failure::{Code, Error, Result};
use rack_registrytest::{Home, Library};
use rack_schema::names::SdkNames;
use rack_schema::{Change, Manifest, RegistryConfig, Review, ReviewPolicy, SdkManifest, SdkRecord, Status, Time};

use crate::*;

/// 2026-12-19T12:00:00Z.
pub(crate) const T0: Time = Time::from_unix(1_797_681_600);

pub(crate) const SOURCE_REPO: &str = "https://github.com/rattlerack-test/registry";

pub(crate) struct FixtureSdk {
    pub manifest: SdkManifest,
    pub record: SdkRecord,
    pub names: SdkNames,
}

pub(crate) fn new_sdk(id: &str) -> FixtureSdk {
    let s = rack_registrytest::SyntheticSdk::new(id);
    let archive = s.archive();
    let record = rack_registrytest::record(&s.manifest, &archive, Status::Active, T0);
    let names = s.names();
    FixtureSdk { manifest: s.manifest, record, names }
}

/// A valid library can for the SDK, the fixture registry's library with its name, version
/// and dependencies.
pub(crate) fn lib_tree(sdk: &SdkManifest, name: &str, version: &str, deps: &[(&str, &str)]) -> Tree {
    let lib = Library {
        name: name.into(),
        version: version.into(),
        deps: deps.iter().map(|(n, v)| (n.to_string(), v.to_string())).collect(),
        source: format!("//! {name}\n\n#[total]\npub fn id(value: u8) -> u8 {{ value }}\n"),
        sdks: vec![sdk.id.clone()],
        state: Status::Active,
        reason: String::new(),
    };
    let files = lib.files().expect("the fixture library's files");
    Tree::new(files.into_iter().map(|(path, e)| File { path, data: e.body }).collect())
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
    /// The git repository's root.
    pub top: PathBuf,
    /// The registry's folder, the root itself or one below it.
    pub repo: PathBuf,
    pub key: SigningKey,
    pub state: State,
    pub sdk: FixtureSdk,
}

/// Makes a git repository whose folder `folder` ("" for its root) has a registry's catalog state,
/// with the SDK in its ledger, and commits it.
pub(crate) fn new_registry(sdk: FixtureSdk, folder: &str, review: ReviewPolicy) -> TestRegistry {
    let home = Home::new("publish");
    let top = home.path().join("repo");
    let repo = if folder.is_empty() { top.clone() } else { top.join(folder) };
    std::fs::create_dir_all(&repo).unwrap();
    git(&top, &["init", "-q", "-b", "main"]);
    let key = SigningKey::from_bytes(&[7; 32]);
    let cfg = RegistryConfig {
        registry_id: rack_registrytest::REGISTRY_ID.into(),
        origin: rack_registrytest::ORIGIN.into(),
        public_key: key.verifying_key().to_bytes(),
        release_registry: rack_registrytest::RELEASES.into(),
        review,
        source_repo: SOURCE_REPO.into(),
    };
    init_state(&repo, &cfg).unwrap();
    let mut state = State::open(&repo).unwrap();
    state.append(Change::AddSdk(sdk.record.clone()), T0).unwrap();
    git(&repo, &["add", "-A"]);
    git(&repo, &["commit", "-q", "-m", "registry"]);
    TestRegistry { home, top, repo, key, state, sdk }
}

impl TestRegistry {
    /// The installed SDKs: the fixture's alone.
    pub fn sdks(&self) -> impl Fn(&str) -> Result<(SdkManifest, SdkNames)> + '_ {
        move |id: &str| {
            if id == self.sdk.manifest.id {
                Ok((self.sdk.manifest.clone(), self.sdk.names.clone()))
            } else {
                Err(Error::new(Code::SdkMissing, format!("SDK {id} is not installed")))
            }
        }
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

    /// Prepares a tree as its author would, adds it with a review to the repository as
    /// registry/submissions/NAME/VERSION in the registry's folder, commits it, and returns that
    /// folder's path relative to the repository's root.
    pub fn submit(&self, tree: &Tree, submitter: &str, edit: Option<&dyn Fn(&Path)>) -> String {
        let out = self.temp("submission");
        let m = Manifest::parse(tree.get(rack_project::MANIFEST_FILE).unwrap()).unwrap();
        prepare(tree, &self.sdk.manifest, &rack_project::sha256(b"lock"), &out).unwrap();
        let mut rel = format!("registry/submissions/{}/{}", m.name, m.version);
        let mut n = 2;
        while self.repo.join(&rel).exists() {
            rel = format!("registry/submissions/{}/{}-{n}", m.name, m.version);
            n += 1;
        }
        let dir = self.repo.join(&rel);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::rename(out.join(SOURCE_DIR), dir.join(SOURCE_DIR)).unwrap();
        std::fs::rename(out.join(SUBMISSION_FILE), dir.join(SUBMISSION_FILE)).unwrap();
        let review = Review {
            name: m.name.clone(),
            version: m.version.clone(),
            submitter: submitter.into(),
            pull_request: "https://github.com/rattlerack-test/registry/pull/1".into(),
            maintainer: "maintainer".into(),
            reviewer: Some("reviewer".into()),
            approval: None,
        };
        std::fs::write(dir.join(REVIEW_FILE), rack_schema::canonical(&review.value()).unwrap()).unwrap();
        if let Some(edit) = edit {
            edit(&dir);
        }
        git(&self.repo, &["add", "-A"]);
        git(&self.repo, &["commit", "-q", "-m", &format!("submit {} {}", m.name, m.version)]);
        let folder = self.repo.strip_prefix(&self.top).unwrap();
        folder.join(rel).to_str().unwrap().to_string()
    }
}

/// The rule a policy failure names, or "" when it is not a policy failure.
pub(crate) fn rule_of(err: &Error) -> String {
    if err.code == Code::Policy { err.details.get("rule").cloned().unwrap_or_default() } else { String::new() }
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
