//! The T07 path on the real SDK, through the CLI (F13, F14), and the maintainer's registry it and
//! the seeds' gate publish to.

use std::fs;
use std::path::{Path, PathBuf};

use rack_e2e::*;
use rack_publish::{Built, EVIDENCE_DIR, PAYLOAD_FILE, REVIEW_FILE, SNAPSHOTS_DIR, SOURCE_DIR, STATE_DIR, SUBMISSION_FILE, read_built};
use rack_registrytest::{Catalog, ORIGIN, Origin, Outcome, REGISTRY_ID, RELEASES, key};
use rack_schema::{ProofReportStep, Review, SdkRecord, Status};

/// A maintainer's registry repository, started with one SDK.
pub struct Registry {
    pub repo: PathBuf,
    rack: PathBuf,
    root: PathBuf,
    pulls: u32,
}

impl Registry {
    /// Starts the registry with `sdk`, by the maintainer's commands at `place`.
    pub fn start(rack: &Path, site: &Site, place: &Place, sdk: &SdkRecord) -> Registry {
        let root = site.path().to_path_buf();
        let repo = root.join("registry");
        fs::create_dir_all(&repo).unwrap();
        git(&repo, &["init", "-q", "-b", "main"]);
        let r = Registry { repo, rack: rack.into(), root, pulls: 0 };
        let public = rack_schema::base64::encode(&key().verifying_key().to_bytes());
        let source_repo = "https://github.com/rattlerack-test/registry";
        r.run(place, "init", &["--registry-id", REGISTRY_ID, "--origin", ORIGIN, "--release-registry", RELEASES, "--source-repo", source_repo, "--public-key", &public, "--review", "required"]);
        let record = r.root.join("sdk.json");
        fs::write(&record, rack_schema::canonical(&sdk.value()).unwrap()).unwrap();
        r.run(place, "add-sdk", &["--record", record.to_str().unwrap()]);
        r
    }

    /// Runs rack registry COMMAND on the repository, which must succeed.
    pub fn run(&self, place: &Place, command: &str, args: &[&str]) -> serde_json::Value {
        place.rack(&self.rack, 0, &[&["registry", command, "--repo", self.repo.to_str().unwrap()], args].concat())
    }

    /// Commits the submission folder `from` with a review by test identities, as the merged pull
    /// request holds it, and validates it. Returns its path in the registry.
    pub fn submit(&mut self, place: &Place, name: &str, version: &str, from: &Path) -> PathBuf {
        self.pulls += 1;
        let submission = self.repo.join("registry/submissions").join(name).join(version);
        copy_into(&[from.join(SOURCE_DIR), from.join(SUBMISSION_FILE)], &submission);
        let review = Review {
            name: name.into(),
            version: version.into(),
            submitter: "test-author".into(),
            pull_request: format!("https://github.com/rattlerack-test/registry/pull/{}", self.pulls),
            maintainer: "test-maintainer".into(),
            reviewer: Some("test-reviewer".into()),
            approval: None,
        };
        fs::write(submission.join(REVIEW_FILE), rack_schema::canonical(&review.value()).unwrap()).unwrap();
        git(&self.repo, &["add", "-A"]);
        git(&self.repo, &["commit", "-q", "-m", &format!("submit {name} {version}")]);
        self.run(place, "validate", &["--submission", submission.to_str().unwrap()]);
        submission
    }

    /// The arguments of the checked build of a submission into `out`.
    pub fn build_args<'a>(&'a self, submission: &'a Path, sdk: &'a str, out: &'a Path) -> [&'a str; 10] {
        ["registry", "build", "--repo", self.repo.to_str().unwrap(), "--submission", submission.to_str().unwrap(), "--sdk", sdk, "--out", out.to_str().unwrap()]
    }

    /// Builds a submission in the sandbox with every proof checked and its tests run; its archive
    /// must be the one its author prepared.
    pub fn build(&self, place: &Place, submission: &Path, sdk: &str, out: &Path, archive_sha256: &str) -> Built {
        let built = place.cli(&self.rack, &self.root, 0, &self.build_args(submission, sdk, out));
        assert!(built["archiveSha256"] == archive_sha256 && built["change"] == "publish", "registry build: {built}, want the prepared archive {archive_sha256}");
        let b = read_built(out).unwrap();
        let r = &b.parsed;
        assert!(r.build.exit_code == 0 && r.test.exit_code == 0 && !r.tests.is_empty() && r.sdk.id == sdk, "the proof report: {r:?}");
        assert!(r.tests.values().all(|status| status == "PASSED"), "the report's tests: {:?}", r.tests);
        b
    }

    /// Uploads a checked build's assets to the origin and catalogues them.
    pub fn publish(&self, place: &Place, origin: &Origin, sdk: &str, out: &Path, b: &Built) {
        origin.put(&b.record.archive.url, b.archive.clone());
        origin.put(&b.record.proof_report_url_by_sdk[sdk], b.report.clone());
        self.run(place, "publish", &["--build", out.to_str().unwrap()]);
    }

    /// Writes snapshot `sequence` and returns its folder.
    pub fn snapshot(&self, place: &Place, sequence: i64) -> PathBuf {
        let out = self.root.join(format!("snapshot-{sequence}"));
        self.run(place, "snapshot", &["--sequence", &sequence.to_string(), "--out", out.to_str().unwrap()]);
        out
    }

    /// Writes snapshot `sequence`, signs it after the one before it, commits it and serves it.
    pub fn deploy(&self, place: &Place, origin: &Origin, sequence: i64) {
        let key_file = self.root.join("signing.key");
        if !key_file.exists() {
            rack_publish::write_new(&key_file, &key().to_bytes()).unwrap();
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(&key_file, fs::Permissions::from_mode(0o600)).unwrap();
        }
        let payload = self.snapshot(place, sequence).join(PAYLOAD_FILE);
        let signed = |n: i64| self.repo.join(STATE_DIR).join(SNAPSHOTS_DIR).join(format!("{n}.json"));
        let (envelope, previous) = (signed(sequence), signed(sequence - 1));
        let mut args = vec!["registry", "sign", "--payload", payload.to_str().unwrap(), "--key", key_file.to_str().unwrap(), "--out", envelope.to_str().unwrap()];
        if sequence > 1 {
            args.extend(["--previous", previous.to_str().unwrap()]);
        }
        place.rack(&self.rack, 0, &args);
        deploy_envelope(origin, sequence, fs::read(&envelope).unwrap());
        git(&self.repo, &["add", "-A"]);
        git(&self.repo, &["commit", "-q", "-m", &format!("snapshot {sequence}")]);
    }
}

/// An author's library, locked, is prepared twice into the same archive bytes after its checked
/// build and tests; the maintainer's registry, started with the SDK, reviews the committed
/// submission, rebuilds its archive from the reviewed commit, runs the checked build and tests in
/// the sandbox, and catalogues the uploaded result, which the next snapshot lists as active.
pub fn t07_publication() -> Outcome {
    let (rack, archive) = real_sdk()?;
    let origin = public_origin()?;
    let manifest = manifest_of(&archive);
    let issued = a_minute_ago();
    let sdk = publish_sdk(&origin, &manifest, &archive, issued);
    deploy(&origin, &Catalog { sequence: 1, issued, previous: None, sdks: vec![sdk.clone()], cans: vec![] });
    let site = Site::new("e2e-publication", &origin);
    let a = site.place("a");
    a.rack(&rack, 0, &["sdk", "install", &manifest.id]);
    a.rack(&rack, 0, &["sdk", "default", &manifest.id]);
    let work = a.work();

    // The author: the same locked library prepared twice gives the same bytes.
    a.cli(&rack, &work, 0, &["init", "demo_can", "--kind", "lib"]);
    let lib = work.join("demo_can");
    a.cli(&rack, &lib, 0, &["lock"]);
    let prepare = |out: &str| a.cli(&rack, &lib, 0, &["can", "prepare", "--out", work.join(out).to_str().unwrap()]);
    let (first, second) = (prepare("submission"), prepare("again"));
    let prepared = text(&first["sha256"]);
    for p in [&first, &second] {
        assert!(p["sha256"] == prepared && file_sha256(text(&p["archivePath"])) == prepared, "two prepares of the same library differ: {first} and {second}");
    }
    assert_eq!(file_sha256(text(&first["manifestPath"])), file_sha256(text(&second["manifestPath"])), "two prepares wrote different submissions");
    for report in ["build-events.json", "test-events.json"] {
        assert!(lib.join(".rack/reports").join(report).is_file(), "prepare kept no {report}");
    }
    let inside = a.cli(&rack, &lib, 2, &["can", "prepare", "--out", lib.join("out").to_str().unwrap()]);
    assert_eq!(inside["code"], "INVALID_ARGUMENT", "a submission inside the project: {inside}");

    // The maintainer: the submission reviewed and committed, then its checked build.
    let mut registry = Registry::start(&rack, &site, &a, &sdk);
    let submission = registry.submit(&a, "demo_can", "0.1.0", Path::new(text(&first["manifestPath"])).parent().unwrap());
    let out = site.path().join("build");
    let b = registry.build(&a, &submission, &manifest.id, &out, prepared);
    let r = &b.parsed;
    assert!(r.graph.is_empty() && r.build.targets[0] == "//:demo_can" && r.test.targets[0] == "//:demo_can_test", "the proof report: {r:?}");
    let evidence = |name: &str, step: &ProofReportStep| {
        let events = out.join(EVIDENCE_DIR).join(name).join("events.json");
        assert_eq!(file_sha256(events), step.events_sha256, "the {name} evidence is not the report's");
    };
    evidence("build", &r.build);
    evidence("test", &r.test);

    // Uploaded and catalogued; the next snapshot lists it as active.
    registry.publish(&a, &origin, &manifest.id, &out, &b);
    let payload = rack_schema::Payload::parse(&fs::read(registry.snapshot(&a, 1).join(PAYLOAD_FILE)).unwrap()).unwrap();
    let listed: Vec<_> = payload.cans.iter().map(|p| (p.name.as_str(), p.state, p.archive.sha256.as_str())).collect();
    assert_eq!(listed, [("demo_can", Status::Active, b.record.archive.sha256.as_str())], "snapshot 1's cans");
    Ok(())
}
