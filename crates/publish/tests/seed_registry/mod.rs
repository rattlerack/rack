//! A registry that rack takes from nothing to the seed cans published, at fixed commits
//! and times: the registry testdata/publish records the snapshots and signatures
//! of. `publish` makes it in a folder; `yank` then yanks hexbite 1.0.0.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::process::Command;

use rack_publish::*;
use rack_registrytest::Origin;
use rack_schema::names::SdkNames;
use rack_schema::{Change, LockedCan, ProofReportStep, RegistryConfig, Review, ReviewPolicy, SdkBazel, SdkManifest, SdkRecord, SdkTools, Status, Time};
use rack_transport::{Cancel, Cas};

/// The repository's catalog state's id, origin and source repository.
pub const REGISTRY_ID: &str = "3f1c2a64-7b1e-4c0d-9a55-2f6b8e9d1c42";
pub const ORIGIN: &str = "https://registry.rattlerack.test";
pub const SOURCE_REPO: &str = "https://github.com/rattlerack-test/registry";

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

/// The SDK the registry offers, as its record says.
pub fn sdk_record() -> SdkRecord {
    SdkRecord::parse(&std::fs::read(testdata().join("release/sdk-0.1.0-record.json")).unwrap()).unwrap()
}

/// The sdk.json of that SDK, as review reads it: the record's identity, and its Bazel module.
pub fn sdk_manifest() -> SdkManifest {
    let r = sdk_record();
    SdkManifest {
        id: r.id,
        sdk_module_version: r.sdk_module_version,
        target: r.target,
        source_repo: r.source_repo,
        source_commit: r.source_commit,
        patch_set_sha256: r.patch_set_sha256,
        deps_lock_sha256: r.deps_lock_sha256,
        bazel_version: r.bazel_version,
        compiler_sha256: r.compiler_sha256,
        proof_report_sha256: r.proof_report_sha256,
        tools: SdkTools { bazel: String::new(), rattle: String::new(), antt: String::new() },
        bazel: SdkBazel { module: "rattle".into(), registry: String::new(), distdir: String::new(), build_flags: vec![] },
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

/// What a checked build of the release found, standing for the sandboxed Bazel run: its build
/// and tests passing, the graph its minimum versions reach, and its build events.
fn check(req: &CheckRequest) -> rack_failure::Result<CheckResult> {
    let m = rack_project::read_manifest(&req.dir)?;
    let events = req.dir.join("events.json");
    std::fs::write(&events, format!("{{\"built\":\"{}\"}}\n", m.name)).unwrap();
    let graph = req
        .releases
        .iter()
        .map(|r| LockedCan { name: r.record.name.clone(), version: r.record.version.clone(), archive_sha256: r.record.archive.sha256.clone(), dependencies: r.record.dependencies.clone() })
        .collect();
    let test = format!("//:{}_test", m.name);
    Ok(CheckResult {
        build: ProofReportStep { targets: vec![format!("//:{}", m.name)], exit_code: 0, events_sha256: rack_project::sha256(format!("build {}", m.name).as_bytes()) },
        test: ProofReportStep { targets: vec![test.clone()], exit_code: 0, events_sha256: rack_project::sha256(format!("test {}", m.name).as_bytes()) },
        tests: [(test, "PASSED".to_string())].into(),
        graph,
        evidence: [("build/events.json".to_string(), events)].into(),
    })
}

/// Makes the registry repository `dir`/repo and publishes the seeds' submissions in it: the
/// SDK's record added, then each seed submitted with its review, reviewed, built, uploaded to
/// the origin and published. It returns each published release's release.json.
pub fn publish_seeds(dir: &Path) -> BTreeMap<String, Vec<u8>> {
    let repo = dir.join("repo");
    std::fs::create_dir_all(&repo).unwrap();
    git(&repo, 0, &["init", "-q", "-b", "main"]);
    let key = ed25519_dalek::SigningKey::from_bytes(&SEED);
    init_state(&repo, &RegistryConfig { registry_id: REGISTRY_ID.into(), origin: ORIGIN.into(), public_key: key.verifying_key().to_bytes(), release_registry: rack_registrytest::RELEASES.into(), review: ReviewPolicy::Required, source_repo: SOURCE_REPO.into() }).unwrap();
    let mut s = State::open(&repo).unwrap();
    s.append(Change::AddSdk(sdk_record()), at(1)).unwrap();
    git(&repo, 1, &["add", "-A"]);
    git(&repo, 1, &["commit", "-q", "-m", "Start the registry, with SDK 0.1.0"]);

    let origin = Origin::new();
    let cancel = Cancel::new();
    let policy = origin.policies().1;
    let manifest = sdk_manifest();
    let sdks = |id: &str| if id == manifest.id { Ok((manifest.clone(), SdkNames::default())) } else { Err(rack_failure::Error::new(rack_failure::Code::SdkMissing, id.to_string())) };
    let cas = Cas::new(dir.join("cas"));
    let mut releases = BTreeMap::new();
    let mut step = 2;
    for (name, submitter) in SEEDS {
        let rel = format!("registry/submissions/{name}/1.0.0");
        let from = testdata().join("..").join(&rel);
        let to = repo.join(&rel);
        copy_tree(&from.join(SOURCE_DIR), &to.join(SOURCE_DIR));
        std::fs::copy(from.join(SUBMISSION_FILE), to.join(SUBMISSION_FILE)).unwrap();
        let review = Review {
            name: name.into(),
            version: "1.0.0".into(),
            submitter: submitter.into(),
            pull_request: format!("https://github.com/rattlerack-test/registry/pull/{step}"),
            maintainer: "maintainer".into(),
            reviewer: Some("reviewer".into()),
            approval: None,
        };
        std::fs::write(to.join(REVIEW_FILE), rack_schema::canonical(&review.value()).unwrap()).unwrap();
        git(&repo, step, &["add", "-A"]);
        git(&repo, step, &["commit", "-q", "-m", &format!("Merge the submission of {name} 1.0.0, with its review")]);

        // Reviewed for the build at the clock of its publication, so that its release.json is the
        // record the ledger catalogues.
        let c = review_submission(&s, &rel, &sdks, step + 2);
        let out = dir.join(format!("build-{name}"));
        let rec = build(&s, &c, &check, &cas, &cancel, &policy, &out, at(step + 1)).unwrap();
        let built = read_built(&out).unwrap();
        origin.put(&rec.archive.url, built.archive.clone());
        origin.put(&rec.proof_report_url_by_sdk[&rec.supported_sdks[0]], built.report.clone());
        let uploads = Uploads { policy: policy.clone(), scratch: dir.to_path_buf(), cancel: &cancel };
        publish(&mut s, &out, &sdks, &uploads, at(step + 2)).unwrap();
        git(&repo, step + 2, &["add", "-A"]);
        git(&repo, step + 2, &["commit", "-q", "-m", &format!("Publish {name} 1.0.0")]);
        releases.insert(name.to_string(), std::fs::read(out.join(RELEASE_FILE)).unwrap());
        step += 3;
    }
    releases
}

fn review_submission(s: &State, rel: &str, sdks: &dyn Fn(&str) -> rack_failure::Result<(SdkManifest, SdkNames)>, step: i64) -> Candidate {
    review(s, rel, "", sdks, at(step)).unwrap()
}

/// Yanks hexbite 1.0.0 in the registry `dir`/repo, after its first snapshot.
pub fn yank(dir: &Path) {
    let repo = dir.join("repo");
    let mut s = State::open(&repo).unwrap();
    set_release(&mut s, "hexbite", "1.0.0", Status::Yanked, "a bug in decode", at(20)).unwrap();
    git(&repo, 20, &["add", "-A"]);
    git(&repo, 20, &["commit", "-q", "-m", "Yank hexbite 1.0.0"]);
}
