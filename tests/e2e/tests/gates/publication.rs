//! The T07 path on the real toolchain, through the CLI (F13, F14), and the maintainer's registry it and
//! the seeds' gate publish to.

use std::fs;
use std::path::{Path, PathBuf};

use rack_e2e::*;
use rack_publish::{Built, CANS_DIR, EVIDENCE_DIR, PAYLOAD_FILE, CANS_FILE, CAN_LISTS_DIR, PLATFORMS_DIR, PLATFORMS_FILE, SNAPSHOTS_DIR, STATE_DIR, read_built};
use rack_registrytest::{Catalog, ORIGIN, Origin, Outcome, REGISTRY_ID, RELEASES, key, serve_envelopes};
use rack_schema::{ProofReportStep, Review, ToolchainRecord, Status};

/// The login of the fixture cans' owner, and its id.
const OWNER: &str = "test-author";
const OWNER_ID: &str = "11";

/// Commits a project in a repository of its own, which its owner has on GitHub.
pub fn commit_project(project: &Path) {
    let name = project.file_name().unwrap().to_str().unwrap();
    git(project, &["init", "-q", "-b", "main"]);
    git(project, &["remote", "add", "origin", &format!("https://github.com/{OWNER}/{name}")]);
    git(project, &["add", "-A"]);
    git(project, &["commit", "-q", "-m", name]);
}

/// A version the index lists, and the clone of its repository.
pub struct Listed {
    pub name: String,
    pub version: String,
    pub clone: PathBuf,
    /// The second person who reviewed it: nobody, unless a gate says so.
    pub reviewer: Option<&'static str>,
}

/// A maintainer's registry, started with one toolchain, and the index it follows.
pub struct Registry {
    pub repo: PathBuf,
    index: PathBuf,
    rack: PathBuf,
    root: PathBuf,
    listed: u32,
}

impl Registry {
    /// Starts the registry with `toolchain`, by the maintainer's commands at `place`.
    pub fn start(rack: &Path, site: &Site, place: &Place, toolchain: &ToolchainRecord) -> Registry {
        let root = site.path().to_path_buf();
        let repo = root.join("registry");
        let index = root.join("index");
        fs::create_dir_all(index.join(CANS_DIR)).unwrap();
        let r = Registry { repo, index, rack: rack.into(), root, listed: 0 };
        let public = rack_schema::base64::encode(&key().verifying_key().to_bytes());
        r.run(place, "init", &["--registry-id", REGISTRY_ID, "--origin", ORIGIN, "--release-registry", RELEASES, "--public-key", &public, "--review", "optional"]);
        r.add_toolchain(place, toolchain);
        r
    }

    /// Adds a toolchain, by the maintainer's command.
    pub fn add_toolchain(&self, place: &Place, toolchain: &ToolchainRecord) {
        let record = self.root.join(format!("toolchain-{}.json", toolchain.id));
        fs::write(&record, rack_schema::canonical(&toolchain.value()).unwrap()).unwrap();
        self.run(place, "add-toolchain", &["--record", record.to_str().unwrap()]);
        // Linux's file of it, which a catalog needs. Its address is GitHub's, which a gate cannot answer for: the event
        // is written as `rack registry add-platform` writes it once that address served the file.
        let file = rack_registrytest::linux_file(toolchain);
        rack_publish::State::open(&self.repo).unwrap().append(rack_schema::Change::AddFile(file), rack_schema::Time::now()).unwrap();
    }

    /// Runs rack registry COMMAND on the repository, which must succeed.
    pub fn run(&self, place: &Place, command: &str, args: &[&str]) -> serde_json::Value {
        place.rack(&self.rack, 0, &[&["registry", command, "--repo", self.repo.to_str().unwrap()], args].concat())
    }

    /// Lists a new can in the index, by the version's table that rack can prepare wrote for the
    /// project `clone`, as a pull request of its owner would; and validates it.
    pub fn list(&mut self, place: &Place, clone: &Path, version: &str, table: &str) -> Listed {
        self.listed += 1;
        let name = clone.file_name().unwrap().to_str().unwrap();
        fs::write(self.index.join(CANS_DIR).join(format!("{name}.toml")), format!("schema = 1\nowner = \"{OWNER}\"\nowner-id = {OWNER_ID}\n\n{table}")).unwrap();
        let listed = Listed { name: name.into(), version: version.into(), clone: clone.into(), reviewer: None };
        let index = self.index.to_str().unwrap();
        self.run(place, "validate", &["--index", index, "--name", name, "--version", version, "--source", clone.to_str().unwrap()]);
        listed
    }

    /// The versions that following the index would publish.
    pub fn to_publish(&self, place: &Place) -> Vec<String> {
        let plan = self.run(place, "plan", &["--index", self.index.to_str().unwrap()]);
        plan["steps"].as_array().unwrap().iter().map(|s| format!("{} {}@{}", text(&s["step"]), text(&s["name"]), text(&s["version"]))).collect()
    }

    /// The arguments of the checked build of a version into `out`.
    pub fn build_args<'a>(&'a self, v: &'a Listed, toolchain: &'a str, out: &'a Path) -> [&'a str; 16] {
        let (repo, index, clone, out) = (self.repo.to_str().unwrap(), self.index.to_str().unwrap(), v.clone.to_str().unwrap(), out.to_str().unwrap());
        ["registry", "build", "--repo", repo, "--index", index, "--name", &v.name, "--version", &v.version, "--source", clone, "--toolchain", toolchain, "--out", out]
    }

    /// Builds a version in the sandbox with every proof checked, then runs its tests; its archive
    /// must be the one its author prepared.
    pub fn build(&self, place: &Place, v: &Listed, toolchain: &str, out: &Path, archive_sha256: &str) -> Built {
        self.build_as("publish", place, v, toolchain, out, archive_sha256)
    }

    /// Builds a version for a `change` of the registry's: `publish`, or `attest` for one that is published and has not
    /// been checked with the toolchain.
    pub fn build_as(&self, change: &str, place: &Place, v: &Listed, toolchain: &str, out: &Path, archive_sha256: &str) -> Built {
        let built = place.cli(&self.rack, &self.root, 0, &self.build_args(v, toolchain, out));
        assert!(built["archiveSha256"] == archive_sha256 && built["change"] == change, "registry build: {built}, want to {change} the prepared archive {archive_sha256}");
        // The build ran none of the can's code: the tests add their run to its report, and touch nothing else that it gave.
        let proved = read_built(out).unwrap();
        assert!(proved.parsed.test.is_none(), "the proof report of a build: {:?}", proved.parsed);
        let (repo, index, clone) = (self.repo.to_str().unwrap(), self.index.to_str().unwrap(), v.clone.to_str().unwrap());
        // It runs the can's tests in the sandbox, for which rack takes a scope of its own, as for the build.
        place.cli(&self.rack, &self.root, 0, &["registry", "test", "--repo", repo, "--index", index, "--source", clone, "--build", out.to_str().unwrap()]);
        let b = read_built(out).unwrap();
        assert!(b.results == proved.results && b.parsed.graph == proved.parsed.graph && b.parsed.build == proved.parsed.build, "the tests changed what was proved: {:?}, not {:?}", b.parsed, proved.parsed);
        let r = &b.parsed;
        assert!(r.build.exit_code == 0 && r.test.as_ref().is_some_and(|t| t.exit_code == 0) && !r.tests.is_empty() && r.toolchain.id == toolchain, "the proof report: {r:?}");
        assert!(r.tests.values().all(|status| status == "PASSED"), "the report's tests: {:?}", r.tests);
        b
    }

    /// Uploads a checked build's assets to the origin and catalogues them, with what is said of the version's review.
    pub fn publish(&self, place: &Place, origin: &Origin, v: &Listed, toolchain: &str, out: &Path, b: &Built) {
        assert_eq!(self.to_publish(place), [format!("publish {}@{}", v.name, v.version)]);
        self.record(place, origin, v, toolchain, out, b);
        assert!(self.to_publish(place).is_empty(), "a published version is still to publish");
    }

    /// The same for any build: of a new version, or of a published one with another toolchain.
    pub fn record(&self, place: &Place, origin: &Origin, v: &Listed, toolchain: &str, out: &Path, b: &Built) {
        origin.put(&b.record.archive.url, b.archive.clone());
        origin.put(&b.record.proof_report_url_by_toolchain[toolchain], b.report.clone());
        if let (Some(a), Some(data)) = (&b.parsed.results, &b.results) {
            origin.put(&a.url, data.clone());
        }
        let review = Review {
            name: v.name.clone(),
            version: v.version.clone(),
            submitter: OWNER.into(),
            index_commit: format!("{:040x}", self.listed),
            reviewer: v.reviewer.map(String::from),
            recipe: None,
        };
        let file = self.root.join(format!("review-{}.json", self.listed));
        fs::write(&file, rack_schema::canonical(&review.value()).unwrap()).unwrap();
        self.run(place, "publish", &["--index", self.index.to_str().unwrap(), "--source", v.clone.to_str().unwrap(), "--build", out.to_str().unwrap(), "--review", file.to_str().unwrap()]);
    }

    /// Writes snapshot `sequence` and returns its folder.
    pub fn snapshot(&self, place: &Place, sequence: i64) -> PathBuf {
        let out = self.root.join(format!("snapshot-{sequence}"));
        self.run(place, "snapshot", &["--sequence", &sequence.to_string(), "--out", out.to_str().unwrap()]);
        out
    }

    /// Writes snapshot `sequence`, signs it after the one before it and serves it.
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
        let list = payload.with_file_name(PLATFORMS_FILE);
        let listed = |n: i64| self.repo.join(STATE_DIR).join(PLATFORMS_DIR).join(format!("{n}.json"));
        let (signed_list, before) = (listed(sequence), listed(sequence - 1));
        fs::create_dir_all(signed_list.parent().unwrap()).unwrap();
        let mut args = vec!["registry", "sign", "--payload", list.to_str().unwrap(), "--catalog", envelope.to_str().unwrap(), "--key", key_file.to_str().unwrap(), "--out", signed_list.to_str().unwrap()];
        if sequence > 1 {
            args.extend(["--previous", before.to_str().unwrap()]);
        }
        place.rack(&self.rack, 0, &args);
        let cans = payload.with_file_name(CANS_FILE);
        let kept = |n: i64| self.repo.join(STATE_DIR).join(CAN_LISTS_DIR).join(format!("{n}.json"));
        let (signed_cans, before) = (kept(sequence), kept(sequence - 1));
        fs::create_dir_all(signed_cans.parent().unwrap()).unwrap();
        let mut args = vec![
            "registry", "sign", "--payload", cans.to_str().unwrap(), "--catalog", envelope.to_str().unwrap(), "--platforms", signed_list.to_str().unwrap(), "--key", key_file.to_str().unwrap(), "--out", signed_cans.to_str().unwrap(),
        ];
        if sequence > 1 {
            args.extend(["--previous", before.to_str().unwrap()]);
        }
        place.rack(&self.rack, 0, &args);
        serve_envelopes(origin, sequence, fs::read(&envelope).unwrap(), fs::read(&signed_list).unwrap(), fs::read(&signed_cans).unwrap());
    }
}

/// An author's library, locked, is prepared twice into the same archive bytes after its checked
/// build and tests; the maintainer's registry, started with the toolchain, reviews the version the index
/// lists, rebuilds its archive from its repository at that commit, runs the checked build and tests in
/// the sandbox, and catalogues the uploaded result, which the next snapshot lists as active.
pub fn t07_publication() -> Outcome {
    let (rack, archive) = real_toolchain()?;
    let origin = public_origin()?;
    let manifest = manifest_of(&archive);
    let issued = a_minute_ago();
    let toolchain = publish_toolchain(&origin, &manifest, &archive, issued);
    deploy(&origin, &Catalog { sequence: 1, issued, previous: None, toolchains: vec![toolchain.clone()], cans: vec![], files: vec![], before: None, before_cans: None });
    let site = Site::new("e2e-publication", &origin);
    let a = site.place("a");
    a.rack(&rack, 0, &["toolchain", "install", &manifest.id]);
    a.rack(&rack, 0, &["toolchain", "default", &manifest.id]);
    let work = a.work();

    // The author: the same locked library prepared twice gives the same bytes.
    a.cli(&rack, &work, 0, &["init", "demo_can", "--kind", "lib"]);
    let lib = work.join("demo_can");
    rack_registrytest::fill_in(&lib);
    a.cli(&rack, &lib, 0, &["lock"]);
    commit_project(&lib);
    let prepare = |out: &str| a.cli(&rack, &lib, 0, &["can", "prepare", "--out", work.join(out).to_str().unwrap()]);
    let (first, second) = (prepare("prepared"), prepare("again"));
    let prepared = text(&first["sha256"]);
    for p in [&first, &second] {
        assert!(p["sha256"] == prepared && file_sha256(text(&p["archivePath"])) == prepared, "two prepares of the same library differ: {first} and {second}");
    }
    assert_eq!(file_sha256(text(&first["versionPath"])), file_sha256(text(&second["versionPath"])), "two prepares wrote different tables for the index");
    for report in ["build-events.json", "test-events.json"] {
        assert!(a.kept(&lib, "reports").join(report).is_file(), "prepare kept no {report}");
    }
    let inside = a.cli(&rack, &lib, 2, &["can", "prepare", "--out", lib.join("out").to_str().unwrap()]);
    assert_eq!(inside["code"], "INVALID_ARGUMENT", "an output inside the project: {inside}");

    // The maintainer: the version listed in the index, then its checked build.
    let mut registry = Registry::start(&rack, &site, &a, &toolchain);
    let listed = registry.list(&a, &lib, "0.1.0", &fs::read_to_string(text(&first["versionPath"])).unwrap());
    let out = site.path().join("build");
    let b = registry.build(&a, &listed, &manifest.id, &out, prepared);
    let r = &b.parsed;
    let test = r.test.as_ref().expect("a run of the tests");
    assert!(r.graph.is_empty() && r.build.targets[0] == "//:demo_can" && test.targets[0] == "//:demo_can_test", "the proof report: {r:?}");
    let evidence = |name: &str, step: &ProofReportStep| {
        let events = out.join(EVIDENCE_DIR).join(name).join("events.json");
        assert_eq!(file_sha256(events), step.events_sha256, "the {name} evidence is not the report's");
    };
    evidence("build", &r.build);
    evidence("test", test);

    // Uploaded and catalogued; the next snapshot lists it as active.
    registry.publish(&a, &origin, &listed, &manifest.id, &out, &b);
    registry.deploy(&a, &origin, 1);
    let payload = rack_schema::Payload::parse(&fs::read(registry.root.join("snapshot-1").join(PAYLOAD_FILE)).unwrap()).unwrap();
    let cans: Vec<_> = payload.cans.iter().map(|p| (p.name.as_str(), p.state, p.archive.sha256.as_str())).collect();
    assert_eq!(cans, [("demo_can", Status::Active, b.record.archive.sha256.as_str())], "snapshot 1's cans");

    // With a toolchain whose rules record proof results, the release has them, and a user who never built
    // the can takes them and proves none of it; rack verify proves it all.
    let able = manifest.bazel.build_flags.iter().any(|f| f == "--define=reuse=off");
    assert_eq!(b.results.is_some(), able, "the release's proof results");
    if !able {
        return Ok(());
    }
    let user = site.place("user");
    user.rack(&rack, 0, &["toolchain", "install", &manifest.id]);
    user.rack(&rack, 0, &["toolchain", "default", &manifest.id]);
    user.cli(&rack, &user.work(), 0, &["init", "takes_it", "--kind", "lib"]);
    let project = user.work().join("takes_it");
    user.cli(&rack, &project, 0, &["add", "demo_can@0.1.0"]);
    user.cli(&rack, &project, 0, &["lock"]);
    let built = user.cli(&rack, &project, 0, &["build"]);
    let report: serde_json::Value = serde_json::from_slice(&fs::read(user.kept(&project, "reports/proof-results.json")).unwrap()).unwrap();
    let of_can: Vec<_> = report["steps"].as_array().unwrap().iter().filter(|s| text(&s["step"]).starts_with("@demo_can//")).collect();
    assert!(of_can.len() >= 3 && of_can.iter().all(|s| s["taken"] == "published"), "{report}");
    assert_eq!(built["proofResults"]["published"], of_can.len(), "{built}");
    assert_eq!(user.cli(&rack, &project, 0, &["verify"])["proofsChecked"], true);
    Ok(())
}
