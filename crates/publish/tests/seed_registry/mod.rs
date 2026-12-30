//! A registry that rack takes from nothing to the seed cans published, at fixed commits
//! and times: the registry testdata/publish records the snapshots and signatures
//! of. `publish` makes it in a folder; `yank` then yanks hexbite 1.0.0.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::process::Command;

use rack_publish::*;
use rack_registrytest::Origin;
use rack_schema::names::ToolchainNames;
use rack_schema::{Change, EntryVersion, LockedCan, ProofReportStep, ROOT_FOLDER, RegistryConfig, Review, ReviewPolicy, ToolchainBazel, ToolchainManifest, ToolchainRecord, ToolchainTools, Status, Time};
use rack_transport::{Cancel, Cas};

/// The registry's id and origin.
pub const REGISTRY_ID: &str = "3f1c2a64-7b1e-4c0d-9a55-2f6b8e9d1c42";
pub const ORIGIN: &str = "https://registry.rattlerack.test";

/// The signing key's seed: every byte 0x01, a test key no registry trusts.
pub const SEED: [u8; 32] = [1; 32];

/// The seeds, in the order they are published: tincan needs the other two.
pub const SEEDS: [(&str, &str); 3] = [("buzztail", "alice"), ("hexbite", "alice"), ("tincan", "bob")];

/// 2026-12-21T08:00:00Z, and the clock of each step after it, a minute apart.
pub fn at(step: i64) -> Time {
    Time::from_unix(1_798_272_000 + 60 * step)
}

pub fn testdata() -> PathBuf {
    PathBuf::from(concat!(env!("CARGO_MANIFEST_DIR"), "/../../testdata"))
}

/// The toolchain the registry offers, as its record says.
pub fn toolchain_record() -> ToolchainRecord {
    ToolchainRecord::parse(&std::fs::read(testdata().join("release/toolchain-0.1.0-record.json")).unwrap()).unwrap()
}

/// The toolchain.json of that toolchain, as review reads it: the record's identity, and its Bazel module.
pub fn toolchain_manifest() -> ToolchainManifest {
    let r = toolchain_record();
    ToolchainManifest {
        id: r.id,
        toolchain_module_version: r.toolchain_module_version,
        target: r.target,
        source_repo: r.source_repo,
        source_commit: r.source_commit,
        patch_set_sha256: r.patch_set_sha256,
        deps_lock_sha256: r.deps_lock_sha256,
        bazel_version: r.bazel_version,
        compiler_sha256: r.compiler_sha256,
        proof_report_sha256: r.proof_report_sha256,
        tools: ToolchainTools { bazel: String::new(), rattle: String::new(), antt: String::new() },
        bazel: ToolchainBazel { module: "rattle".into(), registry: String::new(), distdir: String::new(), build_flags: vec![] },
        proof_report: "PROOF-REPORT.md".into(),
        sbom: String::new(),
    }
}

/// Runs git in the repository with a fixed identity and the commit's clock, so that every commit
/// has the same id each time.
pub fn git(repo: &Path, step: i64, args: &[&str]) -> String {
    let date = format!("@{} +0000", at(step).unix());
    let out = Command::new("git")
        .arg("-C")
        .arg(repo)
        .args(["-c", "commit.gpgsign=false"])
        .args(args)
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_AUTHOR_NAME", "RattleRack maintainer")
        .env("GIT_AUTHOR_EMAIL", "maintainer@rattlerack.test")
        .env("GIT_COMMITTER_NAME", "RattleRack maintainer")
        .env("GIT_COMMITTER_EMAIL", "maintainer@rattlerack.test")
        .env("GIT_AUTHOR_DATE", &date)
        .env("GIT_COMMITTER_DATE", &date)
        .output()
        .expect("git runs");
    assert!(out.status.success(), "git {args:?}: {}", String::from_utf8_lossy(&out.stderr));
    String::from_utf8_lossy(&out.stdout).trim().to_string()
}

fn copy_tree(from: &Path, to: &Path) {
    std::fs::create_dir_all(to).unwrap();
    let mut entries: Vec<_> = std::fs::read_dir(from).unwrap().map(|e| e.unwrap()).collect();
    entries.sort_by_key(|e| e.file_name());
    for e in entries {
        let (src, dst) = (e.path(), to.join(e.file_name()));
        if e.file_type().unwrap().is_dir() {
            copy_tree(&src, &dst);
        } else {
            std::fs::copy(&src, &dst).unwrap();
        }
    }
}

/// The graph that a release's minimum versions reach, and the events of a run of Bazel's, standing for the sandboxed one.
fn ran(req: &CheckRequest) -> (String, Vec<LockedCan>, PathBuf) {
    let name = rack_project::read_manifest(&req.dir).unwrap().name;
    let events = req.dir.join("events.json");
    std::fs::write(&events, format!("{{\"built\":\"{name}\"}}\n")).unwrap();
    let graph = req
        .releases
        .iter()
        .map(|r| LockedCan { name: r.record.name.clone(), version: r.record.version.clone(), archive_sha256: r.record.archive.sha256.clone(), dependencies: r.record.dependencies.clone() })
        .collect();
    (name, graph, events)
}

/// What a build of the release found: every proof checked.
fn proves(req: &CheckRequest) -> rack_failure::Result<Proved> {
    let (name, graph, events) = ran(req);
    Ok(Proved { build: ProofReportStep { targets: vec![format!("//:{name}")], exit_code: 0, events_sha256: rack_project::sha256(format!("build {name}").as_bytes()) }, graph, events, installs: false, results: None })
}

/// What the run of its tests found: every one passing.
fn tests(req: &CheckRequest) -> rack_failure::Result<Option<Tested>> {
    let (name, graph, events) = ran(req);
    let test = format!("//:{name}_test");
    let run = ProofReportStep { targets: vec![test.clone()], exit_code: 0, events_sha256: rack_project::sha256(format!("test {name}").as_bytes()) };
    Ok(Some(Tested { test: run, tests: [(test, "PASSED".to_string())].into(), graph, events }))
}

/// Makes the registry `dir`/repo and publishes the seeds in it: the toolchain's record added, then each
/// seed committed in a repository of its own, listed in the index `dir`/index, reviewed, built,
/// uploaded to the origin and published. It returns each published release's release.json.
pub fn publish_seeds(dir: &Path) -> BTreeMap<String, Vec<u8>> {
    let repo = dir.join("repo");
    std::fs::create_dir_all(&repo).unwrap();
    git(&repo, 0, &["init", "-q", "-b", "main"]);
    let key = ed25519_dalek::SigningKey::from_bytes(&SEED);
    init_state(&repo, &RegistryConfig { registry_id: REGISTRY_ID.into(), origin: ORIGIN.into(), public_key: key.verifying_key().to_bytes(), release_registry: rack_registrytest::RELEASES.into(), review: ReviewPolicy::Required }).unwrap();
    let mut s = State::open(&repo).unwrap();
    s.append(Change::AddToolchain(toolchain_record()), at(1)).unwrap();
    git(&repo, 1, &["add", "-A"]);
    git(&repo, 1, &["commit", "-q", "-m", "Start the registry, with toolchain 0.1.0"]);

    let origin = Origin::new();
    let cancel = Cancel::new();
    let policy = origin.policies().1;
    let manifest = toolchain_manifest();
    let toolchains = |id: &str| if id == manifest.id { Ok((manifest.clone(), ToolchainNames::default())) } else { Err(rack_failure::Error::new(rack_failure::Code::ToolchainMissing, id.to_string())) };
    let cas = Cas::new(dir.join("cas"));
    let mut releases = BTreeMap::new();
    let mut step = 2;
    for (name, owner) in SEEDS {
        let clone = dir.join("cans").join(name);
        copy_tree(&testdata().join("../registry/seeds").join(name), &clone);
        git(&clone, step, &["init", "-q", "-b", "main"]);
        git(&clone, step, &["add", "-A"]);
        git(&clone, step, &["commit", "-q", "-m", &format!("{name} 1.0.0")]);
        let repository = format!("https://github.com/{owner}/{name}");
        git(&clone, step, &["remote", "add", "origin", &repository]);
        let archive = pack(name, "1.0.0", &read_project(&clone, &[]).unwrap()).unwrap();
        let v = EntryVersion {
            version: "1.0.0".into(),
            repository,
            folder: ROOT_FOLDER.into(),
            commit: git(&clone, step, &["rev-parse", "HEAD"]),
            sha256: rack_project::sha256(&archive),
            recipe: None,
            foreign: vec![],
            libraries: Default::default(),
            packages: vec![],
            left_out: vec![],
            state: Status::Active,
            reason: None,
        };
        std::fs::create_dir_all(dir.join("index").join(CANS_DIR)).unwrap();
        std::fs::write(dir.join("index").join(CANS_DIR).join(format!("{name}.toml")), format!("schema = 1\nowner = \"{owner}\"\nowner-id = 1\n\n{}", v.text())).unwrap();
        let index = Index::read(&dir.join("index")).unwrap();
        let reviewed = Review {
            name: name.into(),
            version: "1.0.0".into(),
            submitter: owner.into(),
            index_commit: format!("{step:040x}"),
            reviewer: Some("reviewer".into()),
            recipe: None,
        };

        let c = review(&s, Listed { index: &index, name, version: "1.0.0", clone: &clone }, "", &toolchains, at(step + 1)).unwrap();
        let out = dir.join(format!("build-{name}"));
        build(&s, &c, &proves, &cas, &cancel, &policy, &out, at(step + 1)).unwrap();
        let rec = test(&s, &c, &out, &tests, &cas, &cancel, &policy, at(step + 1)).unwrap();
        let built = read_built(&out).unwrap();
        origin.put(&rec.archive.url, built.archive.clone());
        origin.put(&rec.proof_report_url_by_toolchain[&rec.supported_toolchains[0]], built.report.clone());
        let uploads = Uploads { policy: policy.clone(), scratch: dir.to_path_buf(), cancel: &cancel };
        publish(&mut s, &index, &clone, &out, &reviewed, &toolchains, &uploads, at(step + 2)).unwrap();
        git(&repo, step + 2, &["add", "-A"]);
        git(&repo, step + 2, &["commit", "-q", "-m", &format!("Publish {name} 1.0.0")]);
        releases.insert(name.to_string(), std::fs::read(out.join(RELEASE_FILE)).unwrap());
        step += 3;
    }
    releases
}

/// Yanks hexbite 1.0.0 in the registry `dir`/repo, after its first snapshot.
pub fn yank(dir: &Path) {
    let repo = dir.join("repo");
    let mut s = State::open(&repo).unwrap();
    set_release(&mut s, "hexbite", "1.0.0", Status::Yanked, "a bug in decode", at(20)).unwrap();
    git(&repo, 20, &["add", "-A"]);
    git(&repo, 20, &["commit", "-q", "-m", "Yank hexbite 1.0.0"]);
}
