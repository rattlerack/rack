//! The registry's publication, from review through a signed snapshot, and its refusals.

use std::path::{Path, PathBuf};

use rack_failure::{Code, code_of};
use rack_registrytest::Origin;
use rack_schema::{Envelope, Manifest, CanRecord, ProofReport, ProofReportSdk, ProofReportStep, Review, ReviewPolicy, Status, Submission, Time};
use rack_transport::Cancel;
use rack_trust::{Store, Use};

use crate::fixture_test::*;
use crate::*;

/// A proof report of a candidate's checked build. The maintainer's real reports come from rack
/// registry build; these tests are of what publication does with one.
pub(crate) fn report_for(c: &Candidate, sdk: &FixtureSdk, edit: Option<&dyn Fn(&mut ProofReport)>) -> Vec<u8> {
    let mut r = ProofReport {
        name: c.record.name.clone(),
        version: c.record.version.clone(),
        archive_sha256: c.record.archive.sha256.clone(),
        source_commit: c.record.source_commit.clone(),
        source_path: c.record.source_path.clone(),
        sdk: ProofReportSdk {
            id: sdk.manifest.id.clone(),
            archive_sha256: sdk.record.archive.sha256.clone(),
            compiler_sha256: sdk.manifest.compiler_sha256.clone(),
            proof_report_sha256: sdk.manifest.proof_report_sha256.clone(),
        },
        graph: vec![],
        build: ProofReportStep { targets: vec![format!("//:{}", c.record.name)], exit_code: 0, events_sha256: rack_project::sha256(b"build events") },
        test: ProofReportStep { targets: vec![format!("//:{}_test", c.record.name)], exit_code: 0, events_sha256: rack_project::sha256(b"test events") },
        tests: [(format!("//:{}_test", c.record.name), "PASSED".to_string())].into(),
        assumptions: rack_schema::PROOF_TRUST_STATEMENT.into(),
        checked_at: T0,
    };
    if let Some(edit) = edit {
        edit(&mut r);
    }
    rack_schema::canonical(&r.value()).unwrap()
}

/// A registry with a server for its release assets.
pub(crate) struct Fixture {
    pub reg: TestRegistry,
    pub server: Origin,
    pub cancel: Cancel,
    pub now: Time,
}

impl std::ops::Deref for Fixture {
    type Target = TestRegistry;
    fn deref(&self) -> &TestRegistry {
        &self.reg
    }
}

impl std::ops::DerefMut for Fixture {
    fn deref_mut(&mut self) -> &mut TestRegistry {
        &mut self.reg
    }
}

impl Fixture {
    pub fn new() -> Fixture {
        Fixture::at("", ReviewPolicy::Required)
    }

    /// A registry in a folder of its repository, with a review policy.
    pub fn at(folder: &str, review: ReviewPolicy) -> Fixture {
        Fixture { reg: new_registry(new_sdk("0.1.0"), folder, review), server: Origin::new(), cancel: Cancel::new(), now: T0.add(3600) }
    }

    pub fn tick(&mut self) -> Time {
        self.now = self.now.add(60);
        self.now
    }


    pub fn review(&mut self, rel: &str, target: &str) -> rack_failure::Result<Candidate> {
        let now = self.tick();
        let sdks = self.reg.sdks();
        review(&self.reg.state, rel, target, &sdks, now)
    }

    /// Reviews a submission and writes a checked build's output for it with a report, which
    /// `edit` may change, returning the output folder.
    pub fn build(&mut self, rel: &str, edit: Option<&dyn Fn(&mut ProofReport)>) -> (PathBuf, CanRecord, Vec<u8>) {
        let id = self.sdk.manifest.id.clone();
        let c = self.review(rel, &id).unwrap();
        let report = report_for(&c, &self.sdk, edit);
        let out = self.temp("build");
        std::fs::create_dir_all(&out).unwrap();
        let rec = write_built(&self.state, &c, &report, &out).unwrap();
        (out, rec, report)
    }

    /// Serves a build's archive and report at their release URLs, as the maintainer's upload to
    /// the release registry would.
    pub fn upload(&self, rec: &CanRecord, archive: &[u8], report: &[u8]) {
        self.server.put(&rec.archive.url, archive.to_vec());
        self.server.put(&rec.proof_report_url_by_sdk[&rec.supported_sdks[0]], report.to_vec());
    }

    pub fn archive_of(&self, out: &Path, rec: &CanRecord) -> Vec<u8> {
        std::fs::read(out.join(archive_name(&rec.name, &rec.version, &rec.archive.sha256))).unwrap()
    }

    pub fn publish_build(&mut self, out: &Path) -> rack_failure::Result<rack_schema::LedgerEvent> {
        let now = self.tick();
        let uploads = Uploads { policy: self.server.policies().1, scratch: self.reg.home.path().to_path_buf(), cancel: &self.cancel };
        let reg = &mut self.reg;
        let (sdk, names) = (reg.sdk.manifest.clone(), reg.sdk.names.clone());
        let sdks = move |id: &str| if id == sdk.id { Ok((sdk.clone(), names.clone())) } else { Err(rack_failure::Error::new(Code::SdkMissing, format!("SDK {id} is not installed"))) };
        publish(&mut reg.state, out, &sdks, &uploads, now)
    }

    /// Takes a submission from review through a checked build and upload to the ledger.
    pub fn publish(&mut self, rel: &str) -> CanRecord {
        let (out, rec, report) = self.build(rel, None);
        self.upload(&rec, &self.archive_of(&out, &rec), &report);
        self.publish_build(&out).unwrap();
        rec
    }

    /// Makes, signs and records the next snapshot, and returns its envelope.
    pub fn snapshot(&mut self) -> Vec<u8> {
        let seq = self.state.snapshots.len() as i64 + 1;
        let now = self.tick();
        let out = self.temp("snapshot");
        let payload = make_snapshot(&self.state, seq, now, &out).unwrap();
        let previous = self.state.latest().map(|l| l.envelope.clone());
        let envelope = sign(&payload, &self.key, previous.as_deref(), self.state.config.review, now).unwrap();
        write_new(&self.repo.join(STATE_DIR).join(SNAPSHOTS_DIR).join(snapshot_file(seq)), &envelope).unwrap();
        self.reopen();
        envelope
    }

    /// A client that accepts envelopes as a consumer's rack does.
    pub fn client(&self) -> Store {
        let dir = self.temp("client");
        rack_project::ensure_private_dir(&dir).unwrap();
        Store::new(self.state.root(), dir)
    }

    pub fn submit_tree(&self, name: &str, version: &str, deps: &[(&str, &str)], submitter: &str) -> String {
        self.submit(&lib_tree(&self.sdk.manifest, name, version, deps), submitter, None)
    }
}

// A correct can moves from candidate to active through review, checked build, upload,
// publication and a signed snapshot, and is downloadable from the URL the client's verified
// catalog names (T07).
#[test]
fn test_candidate_to_active() {
    let mut f = Fixture::new();
    let rel = f.submit_tree("hexbite", "1.0.0", &[], "alice");
    let rec = f.publish(&rel);
    f.reopen();
    let got = f.state.ledger.release("hexbite", "1.0.0").cloned().unwrap();
    assert!(got.state == Status::Active && got.owner == "alice", "{got:?}");
    assert_eq!(f.state.ledger.owner("hexbite"), Some("alice"));
    assert_eq!(got.source_commit, git(&f.repo, &["log", "-1", "--format=%H", "--", &rel]));
    assert_eq!(got.source_path, format!("{rel}/source"));
    let envelope = f.snapshot();
    let cat = f.client().accept(&envelope, f.now).unwrap();
    cat.use_can("hexbite", "1.0.0", Use::Fresh).expect("the catalog lets hexbite@1.0.0 be used");
    let listed = cat.parsed.cans.iter().find(|p| p.name == "hexbite").unwrap();
    assert_eq!(listed.archive, rec.archive);
    let downloaded = rack_transport::fetch_bytes(&f.cancel, &f.server.policies().1, &listed.archive.url, listed.archive.size_bytes as u64).unwrap();
    assert_eq!(rack_project::sha256(&downloaded), listed.archive.sha256, "the downloaded archive is not the catalogued one");
}

// A registry kept in a folder of a repository, as staging's and production's are, publishes as one
// at a root does: what the release records of its source is named from the repository's root,
// where the commit has it, though the root has another file at the same path below it.
#[test]
fn test_a_registry_in_a_folder_of_a_repository_publishes() {
    let mut f = Fixture::at("registries/staging", ReviewPolicy::Required);
    let decoy = f.top.join("registry/submissions/hexbite/1.0.0");
    write_file(&decoy.join(SUBMISSION_FILE), b"another registry's");
    let rel = f.submit_tree("hexbite", "1.0.0", &[], "alice");
    assert_eq!(rel, "registries/staging/registry/submissions/hexbite/1.0.0");
    let submission = f.repo.join("registry/submissions/hexbite/1.0.0");
    assert_eq!(submission_rel(&f.repo, &submission).unwrap(), rel);
    f.publish(&rel);
    let envelope = f.snapshot();
    let cat = f.client().accept(&envelope, f.now).unwrap();
    let listed = cat.parsed.cans.iter().find(|p| p.name == "hexbite").unwrap();
    assert_eq!(listed.source_path, format!("{rel}/source"));
    // Whoever follows the commit and path finds the reviewed source.
    git(&f.top, &["cat-file", "-e", &format!("{}:{}/rack.toml", listed.source_commit, listed.source_path)]);
}

// What a registry's repository must be, whether the registry is its root or a folder of it.
#[test]
fn test_a_registry_is_kept_in_the_repository_that_has_it_committed() {
    for folder in ["", "registries/staging"] {
        // In no repository.
        let mut f = Fixture::at(folder, ReviewPolicy::Required);
        let rel = f.submit_tree("hexbite", "1.0.0", &[], "alice");
        let submission = f.top.join(&rel);
        let other = f.top.join("elsewhere");
        std::fs::create_dir_all(&other).unwrap();
        if !folder.is_empty() {
            let err = submission_rel(&f.repo, &other).unwrap_err();
            assert_eq!(code_of(&err), Code::InvalidArgument, "a submission outside the registry's folder: {err}");
        }
        let err = submission_rel(&f.repo, &f.repo).unwrap_err();
        assert_eq!(code_of(&err), Code::InvalidArgument, "the registry itself as a submission: {err}");
        submission_rel(&f.repo, &submission).expect("the registry as it is committed");

        // Its configuration is not what the repository has committed.
        let config = f.repo.join(STATE_DIR).join(CONFIG_FILE);
        let committed = std::fs::read(&config).unwrap();
        std::fs::write(&config, replace(committed.clone(), "\"required\"", "\"optional\"")).unwrap();
        want_rule(submission_rel(&f.repo, &submission), RULE_UNCOMMITTED);
        let id = f.sdk.manifest.id.clone();
        want_rule(f.review(&rel, &id).map(|_| ()), RULE_UNCOMMITTED);
        std::fs::write(&config, committed).unwrap();

        // It is in a repository that does not have it: one that only happens to be above it.
        git(&f.top, &["rm", "-r", "-q", "--cached", "--", config.to_str().unwrap()]);
        git(&f.top, &["commit", "-q", "-m", "forget the registry"]);
        want_rule(submission_rel(&f.repo, &submission), RULE_UNCOMMITTED);

        std::fs::rename(f.top.join(".git"), f.home.path().join("git-of-none")).unwrap();
        submission_rel(&f.repo, &submission).expect_err("a registry in no repository");
    }
}

// Two registries in one repository: a build made for one is not published in the other.
#[test]
fn test_a_build_of_another_registry_is_refused() {
    let mut f = Fixture::at("registries/prod", ReviewPolicy::Required);
    let staging = f.top.join("registries/staging");
    for (path, data) in read_tree(&f.repo.join(STATE_DIR)) {
        write_file(&staging.join(STATE_DIR).join(path), &data);
    }
    let rel = f.submit_tree("hexbite", "1.0.0", &[], "alice");
    let (out, rec, report) = f.build(&rel, None);
    f.upload(&rec, &f.archive_of(&out, &rec), &report);
    let prod = std::mem::replace(&mut f.reg.repo, staging);
    f.reopen();
    want_rule(f.publish_build(&out), RULE_REVIEW);
    f.reopen();
    assert_eq!(f.state.events.len(), 1, "a refused build changed the ledger");
    f.reg.repo = prod;
    f.reopen();
    f.publish_build(&out).expect("the registry it was made for");
}

/// Makes a submission's review one that nobody else gave, as staging's are.
fn unreviewed(dir: &Path) {
    let p = dir.join(REVIEW_FILE);
    let mut r = Review::parse(&std::fs::read(&p).unwrap()).unwrap();
    r.reviewer = None;
    r.approval = Some("publish these cans".into());
    std::fs::write(&p, rack_schema::canonical(&r.value()).unwrap()).unwrap();
}

// A can that no second person reviewed is published where the registry's review is optional, and
// the catalog, its client and the site say that it is not reviewed.
#[test]
fn test_an_unreviewed_can_is_published_where_review_is_optional() {
    let mut f = Fixture::at("registries/staging", ReviewPolicy::Optional);
    let rel = f.submit(&lib_tree(&f.sdk.manifest, "hexbite", "1.0.0", &[]), "alice", Some(&unreviewed));
    f.publish(&rel);
    let rel = f.submit_tree("buzztail", "1.0.0", &[], "alice");
    f.publish(&rel);
    let out = f.temp("site");
    let now = f.tick();
    make_snapshot(&f.state, 1, now, &out).unwrap();
    let page = |name: &str| std::fs::read_to_string(out.join(SITE_DIR).join(name)).unwrap();
    assert!(page("cans/hexbite/index.html").contains("not reviewed") && !page("cans/buzztail/index.html").contains("not reviewed"));
    assert!(page("index.html").contains("active, not reviewed"));

    let envelope = f.snapshot();
    let cat = f.client().accept(&envelope, f.now).unwrap();
    let reviewed: Vec<(&str, bool)> = cat.parsed.cans.iter().map(|r| (r.name.as_str(), r.reviewed)).collect();
    assert_eq!(reviewed, [("buzztail", true), ("hexbite", false)]);
    assert!(!rack_registry::info(&cat.parsed, "hexbite", None).unwrap().reviewed);

    // A rack whose trust root asks for the review refuses the same catalog, whoever signed it.
    let mut root = f.state.root();
    root.review = ReviewPolicy::Required;
    let dir = f.temp("production-client");
    rack_project::ensure_private_dir(&dir).unwrap();
    let err = Store::new(root, dir).accept(&envelope, f.now).unwrap_err();
    assert!(code_of(&err) == Code::Integrity && err.to_string().contains("nobody but its author"), "{err}");
    // And it is not signed for one.
    let payload = Envelope::parse(&envelope).unwrap().payload;
    let err = sign(&payload, &f.key, None, ReviewPolicy::Required, f.now).unwrap_err();
    assert_eq!(code_of(&err), Code::Integrity, "{err}");
}

// Where review is required, as production's is, the same can is refused at review; and a ledger
// that took one while its registry's review was optional does not open once it is required.
#[test]
fn test_an_unreviewed_can_is_refused_where_review_is_required() {
    let mut f = Fixture::at("registries/prod", ReviewPolicy::Required);
    let rel = f.submit(&lib_tree(&f.sdk.manifest, "hexbite", "1.0.0", &[]), "alice", Some(&unreviewed));
    let id = f.sdk.manifest.id.clone();
    want_rule(f.review(&rel, &id).map(|_| ()), RULE_REVIEW);

    let mut f = Fixture::at("registries/staging", ReviewPolicy::Optional);
    let rel = f.submit(&lib_tree(&f.sdk.manifest, "hexbite", "1.0.0", &[]), "alice", Some(&unreviewed));
    f.publish(&rel);
    let config = f.repo.join(STATE_DIR).join(CONFIG_FILE);
    let data = std::fs::read(&config).unwrap();
    std::fs::write(&config, replace(data, "\"optional\"", "\"required\"")).unwrap();
    assert_eq!(code_of(&State::open(&f.repo).unwrap_err()), Code::Integrity);
}

// An optional review is only for the registry a rack is built for, and only when that rack's
// trust root says so: registry.json cannot make production's review optional.
#[test]
fn test_optional_review_needs_the_racks_own_trust_root() {
    let f = Fixture::at("registries/staging", ReviewPolicy::Optional);
    let own = f.state.root();
    check_review_policy(&f.state.config, || Ok(own.clone())).expect("the registry's own rack");
    let roots = [
        ("a production rack", rack_trust::Root { review: ReviewPolicy::Required, ..own.clone() }),
        ("a rack of another registry", rack_trust::Root { registry_id: "3f1c2a64-7b1e-4c0d-9a55-2f6b8e9d1c42".into(), ..own.clone() }),
        ("a rack of another key", rack_trust::Root { public_key: [1; 32], ..own }),
    ];
    for (name, root) in roots {
        let res = check_review_policy(&f.state.config, || Ok(root));
        assert_eq!(res.as_ref().err().map(rule_of), Some(RULE_REVIEW.to_string()), "{name}");
    }
    // A registry that asks for the review needs no trust root.
    let f = Fixture::new();
    check_review_policy(&f.state.config, || panic!("the trust root was read")).unwrap();
}

fn edited(file: &'static str, change: fn(Vec<u8>) -> Vec<u8>) -> impl Fn(&Path) {
    move |dir: &Path| {
        let p = dir.join(file);
        let data = std::fs::read(&p).unwrap();
        std::fs::write(&p, change(data)).unwrap();
    }
}

fn replace(data: Vec<u8>, old: &str, new: &str) -> Vec<u8> {
    String::from_utf8(data).unwrap().replacen(old, new, 1).into_bytes()
}

// Each case of T07 is refused at review, with nothing added to the ledger.
#[test]
fn test_publication_refusals_at_review() {
    type Make = fn(&mut Fixture) -> String;
    let cases: Vec<(&str, Make, &str)> = vec![
        (
            "a name another login owns",
            |f| {
                let rel = f.submit_tree("hexbite", "1.0.0", &[], "alice");
                f.publish(&rel);
                f.reopen();
                f.submit_tree("hexbite", "1.1.0", &[], "mallory")
            },
            RULE_NAME,
        ),
        (
            "a reserved name",
            |f| f.submit(&lib_tree(&f.sdk.manifest, "hexbite", "1.0.0", &[]), "alice", Some(&edited("source/rack.toml", |b| replace(b, "\"hexbite\"", "\"core\"")))),
            RULE_NAME,
        ),
        ("a module's name the SDK bundles", |f| f.submit_tree("zlib", "1.0.0", &[], "alice"), RULE_NAME),
        (
            "license mismatch",
            |f| f.submit(&lib_tree(&f.sdk.manifest, "hexbite", "1.0.0", &[]), "alice", Some(&edited("source/LICENSE", |b| replace(b, "Apache License", "Other License")))),
            RULE_LICENSE,
        ),
        (
            "arbitrary BUILD",
            |f| {
                f.submit(
                    &lib_tree(&f.sdk.manifest, "hexbite", "1.0.0", &[]),
                    "alice",
                    Some(&edited("source/BUILD.bazel", |mut b| {
                        b.extend_from_slice(b"genrule(name = \"hook\", cmd = \"curl\")\n");
                        b
                    })),
                )
            },
            RULE_GENERATED,
        ),
        (
            "hook file",
            |f| f.submit(&lib_tree(&f.sdk.manifest, "hexbite", "1.0.0", &[]), "alice", Some(&|dir: &Path| write_file(&dir.join(SOURCE_DIR).join("hooks.bzl"), b"def hook(): pass\n"))),
            RULE_FILES,
        ),
        (
            "FFI",
            |f| {
                f.submit(
                    &lib_tree(&f.sdk.manifest, "hexbite", "1.0.0", &[]),
                    "alice",
                    Some(&edited("source/src/lib.rt", |mut b| {
                        b.extend_from_slice(b"extern \"C\" { fn write(); }\n");
                        b
                    })),
                )
            },
            RULE_FOREIGN,
        ),
        (
            "unproved rule",
            |f| f.submit(&lib_tree(&f.sdk.manifest, "hexbite", "1.0.0", &[]), "alice", Some(&edited("source/BUILD.bazel", |b| replace(b, "    ],\n)", "    ],\n    proved = False,\n)")))),
            RULE_GENERATED,
        ),
        (
            "source mutated after prepare",
            |f| {
                f.submit(
                    &lib_tree(&f.sdk.manifest, "hexbite", "1.0.0", &[]),
                    "alice",
                    Some(&edited("source/src/lib.rt", |mut b| {
                        b.extend_from_slice(b"pub fn more() {}\n");
                        b
                    })),
                )
            },
            RULE_MUTATION,
        ),
        (
            "archive digest that is not the source's",
            |f| {
                f.submit(
                    &lib_tree(&f.sdk.manifest, "hexbite", "1.0.0", &[]),
                    "alice",
                    Some(&edited(SUBMISSION_FILE, |b| {
                        let mut s = Submission::parse(&b).unwrap();
                        s.archive_sha256 = rack_project::sha256(b"another archive");
                        rack_schema::canonical(&s.value()).unwrap()
                    })),
                )
            },
            RULE_MUTATION,
        ),
        (
            "duplicate version",
            |f| {
                let rel = f.submit_tree("hexbite", "1.0.0", &[], "alice");
                f.publish(&rel);
                f.reopen();
                // The same version again, with other source, in another folder.
                let tree = lib_tree(&f.sdk.manifest, "hexbite", "1.0.0", &[]).set("src/lib.rt", b"pub fn other() {}\n");
                f.submit(&tree, "alice", Some(&|_: &Path| {}))
            },
            RULE_DUPLICATE,
        ),
    ];
    for (name, make, rule) in cases {
        let mut f = Fixture::new();
        let rel = make(&mut f);
        let before = f.state.events.len();
        let id = f.sdk.manifest.id.clone();
        let res = f.review(&rel, &id);
        assert_eq!(res.as_ref().err().map(rule_of), Some(rule.to_string()), "{name}: {:?}", res.as_ref().err().map(|e| e.to_string()));
        want_rule(res.map(|_| ()), rule);
        f.reopen();
        assert_eq!(f.state.events.len(), before, "{name}: a refused submission changed the ledger");
    }
}

#[test]
fn test_publication_refuses_a_mismatched_proof_report() {
    let mut f = Fixture::new();
    let rel = f.submit_tree("hexbite", "1.0.0", &[], "alice");
    let id = f.sdk.manifest.id.clone();
    let c = f.review(&rel, &id).unwrap();
    // rack itself never writes such a report.
    let out = f.temp("forged");
    std::fs::create_dir_all(&out).unwrap();
    let bad = report_for(&c, &f.sdk, Some(&|r: &mut ProofReport| r.archive_sha256 = rack_project::sha256(b"x")));
    want_rule(write_built(&f.state, &c, &bad, &out), RULE_REPORT);
    // One swapped into a build's output after the build is refused at publication.
    let (out, mut rec, _) = f.build(&rel, None);
    let forged = report_for(&c, &f.sdk, Some(&|r: &mut ProofReport| r.source_commit = "0".repeat(40)));
    let name = report_name(&rec.name, &rec.version, &id, &rack_project::sha256(&forged));
    write_file(&out.join(&name), &forged);
    rec.proof_report_sha256_by_sdk.insert(id.clone(), rack_project::sha256(&forged));
    rec.proof_report_url_by_sdk.insert(id.clone(), asset_url(rack_registrytest::RELEASES, &rec.name, &rec.version, &name));
    std::fs::write(out.join(RELEASE_FILE), rack_schema::canonical(&rec.value()).unwrap()).unwrap();
    f.upload(&rec, &f.archive_of(&out, &rec), &forged);
    want_rule(f.publish_build(&out), RULE_REPORT);
}

#[test]
fn test_publication_refuses_an_upload_mismatch() {
    for which in ["archive", "report", "missing"] {
        let mut f = Fixture::new();
        let rel = f.submit_tree("hexbite", "1.0.0", &[], "alice");
        let (out, rec, report) = f.build(&rel, None);
        let archive = f.archive_of(&out, &rec);
        match which {
            "archive" => f.upload(&rec, &[archive.as_slice(), &[0]].concat(), &report),
            "report" => f.upload(&rec, &archive, &replace(report.clone(), "PASSED", "FAILED")),
            _ => f.server.put(&rec.archive.url, archive),
        }
        want_rule(f.publish_build(&out), RULE_UPLOAD);
        f.reopen();
        assert!(f.state.ledger.release("hexbite", "1.0.0").is_none(), "{which}: a mismatched upload was catalogued");
    }
}

#[test]
fn test_publication_refuses_an_edited_release_record() {
    let mut f = Fixture::new();
    let rel = f.submit_tree("hexbite", "1.0.0", &[], "alice");
    let (out, mut rec, report) = f.build(&rel, None);
    rec.description = "Something else".into();
    std::fs::write(out.join(RELEASE_FILE), rack_schema::canonical(&rec.value()).unwrap()).unwrap();
    f.upload(&rec, &f.archive_of(&out, &rec), &report);
    want_rule(f.publish_build(&out), RULE_MUTATION);
}

#[test]
fn test_publication_refuses_an_uncommitted_submission() {
    let mut f = Fixture::new();
    let rel = f.submit_tree("hexbite", "1.0.0", &[], "alice");
    write_file(&f.repo.join(&rel).join(SOURCE_DIR).join("src/extra.rt"), b"x\n");
    let id = f.sdk.manifest.id.clone();
    want_rule(f.review(&rel, &id), RULE_UNCOMMITTED);
}

#[test]
fn test_publication_refuses_a_dependency_that_is_not_published() {
    let mut f = Fixture::new();
    let rel = f.submit_tree("tincan", "1.0.0", &[("hexbite", "1.0.0")], "alice");
    let id = f.sdk.manifest.id.clone();
    want_rule(f.review(&rel, &id), RULE_DEPENDENCY);
}

#[test]
fn test_publication_refuses_a_yanked_sdk() {
    let mut f = Fixture::new();
    let now = f.tick();
    set_sdk(&mut f.reg.state, "0.1.0", Status::Yanked, "superseded", now).unwrap();
    git(&f.repo, &["add", "-A"]);
    git(&f.repo, &["commit", "-q", "-m", "yank"]);
    let rel = f.submit_tree("hexbite", "1.0.0", &[], "alice");
    let id = f.sdk.manifest.id.clone();
    want_rule(f.review(&rel, &id), RULE_SDK);
}

// A dependent can publishes once its dependency is active against the same SDK, and an
// owner publishes further versions.
#[test]
fn test_dependent_and_later_versions() {
    let mut f = Fixture::new();
    for (name, version, deps, who) in [("hexbite", "1.0.0", &[][..], "alice"), ("hexbite", "1.1.0", &[][..], "alice"), ("tincan", "1.0.0", &[("hexbite", "1.0.0")][..], "bob")] {
        let rel = f.submit_tree(name, version, deps, who);
        f.publish(&rel);
        f.reopen();
    }
    assert_eq!(f.state.ledger.releases.len(), 3);
    assert_eq!(f.state.ledger.owner("tincan"), Some("bob"));
}

// Yank stops new resolution but a lock made while the release was active still builds, with a
// warning; revoke blocks every use and is final; and every status, with the previous payload's
// chain, stays in each snapshot (F15, section 7.4).
#[test]
fn test_status_changes_in_snapshots() {
    let mut f = Fixture::new();
    let rel = f.submit_tree("hexbite", "1.0.0", &[], "alice");
    f.publish(&rel);
    f.reopen();
    let first = f.snapshot();
    let client = f.client();
    client.accept(&first, f.now).unwrap();

    let now = f.tick();
    set_release(&mut f.reg.state, "hexbite", "1.0.0", Status::Yanked, "a bug in decode", now).unwrap();
    let second = f.snapshot();
    let cat = client.accept(&second, f.now).unwrap();
    let first_env = Envelope::parse(&first).unwrap();
    assert_eq!(cat.parsed.previous_payload_sha256, Some(rack_trust::payload_hash(&first_env.payload)), "snapshot 2 does not chain to snapshot 1");
    assert_eq!(cat.use_can("hexbite", "1.0.0", Use::Fresh).map_err(|e| e.code).err(), Some(Code::Yanked), "a yanked release is resolved anew");
    let warning = cat.use_can("hexbite", "1.0.0", Use::Locked(rack_trust::Status::Active)).unwrap();
    assert!(warning.as_deref().is_some_and(|w| w.contains("a bug in decode")), "a lock made while it was active: {warning:?}");

    let now = f.tick();
    set_release(&mut f.reg.state, "hexbite", "1.0.0", Status::Revoked, "malicious", now).unwrap();
    let third = f.snapshot();
    let cat = client.accept(&third, f.now).unwrap();
    for use_ in [Use::Fresh, Use::Locked(rack_trust::Status::Active), Use::Locked(rack_trust::Status::Yanked)] {
        assert_eq!(cat.use_can("hexbite", "1.0.0", use_).map_err(|e| e.code).err(), Some(Code::Revoked), "a revoked release is used ({use_:?})");
    }
    assert!(
        cat.parsed.cans.len() == 1 && cat.parsed.cans[0].state == Status::Revoked && cat.parsed.cans[0].reason.as_deref() == Some("malicious"),
        "the revoked release is not kept: {:?}",
        cat.parsed.cans
    );
    for status in [Status::Active, Status::Yanked] {
        let now = f.tick();
        let err = set_release(&mut f.reg.state, "hexbite", "1.0.0", status, "try", now).unwrap_err();
        assert_eq!(refusal_of(&err), Some(Refusal::RevokedIsFinal), "a revoked release became {status}: {err}");
    }

    // SDKs: yank stops installs, revoke blocks use.
    let now = f.tick();
    set_sdk(&mut f.reg.state, "0.1.0", Status::Yanked, "superseded by 0.2.0", now).unwrap();
    let env = f.snapshot();
    let cat = client.accept(&env, f.now).unwrap();
    assert_eq!(cat.use_sdk("0.1.0", Use::Fresh).map_err(|e| e.code).err(), Some(Code::Yanked), "a yanked SDK is installed anew");
    let now = f.tick();
    set_sdk(&mut f.reg.state, "0.1.0", Status::Revoked, "compromised", now).unwrap();
    let env = f.snapshot();
    let cat = client.accept(&env, f.now).unwrap();
    assert_eq!(cat.use_sdk("0.1.0", Use::Locked(rack_trust::Status::Active)).map_err(|e| e.code).err(), Some(Code::Revoked), "a revoked SDK is used");
    assert_eq!(f.state.snapshots.len(), 5);
}

// The ledger and the signed snapshots are append-only on disk: a changed, removed or reordered
// file is found when the state is read.
#[test]
fn test_state_detects_tampering() {
    let mut f = Fixture::new();
    let rel = f.submit_tree("hexbite", "1.0.0", &[], "alice");
    f.publish(&rel);
    f.reopen();
    f.snapshot();
    let now = f.tick();
    set_release(&mut f.reg.state, "hexbite", "1.0.0", Status::Yanked, "bug", now).unwrap();
    f.snapshot();
    git(&f.repo, &["add", "-A"]);
    git(&f.repo, &["commit", "-q", "-m", "state"]);
    let ledger = f.repo.join(STATE_DIR).join(LEDGER_DIR);
    let snapshots = f.repo.join(STATE_DIR).join(SNAPSHOTS_DIR);
    let rewrite = |p: PathBuf, old: &str, new: &str, all: bool| {
        let s = std::fs::read_to_string(&p).unwrap();
        std::fs::write(&p, if all { s.replace(old, new) } else { s.replacen(old, new, 1) }).unwrap();
    };
    let cases: Vec<(&str, Box<dyn Fn()>)> = vec![
        ("an event changed", Box::new(|| rewrite(ledger.join("000002.json"), "alice", "mallo", true))),
        ("an event removed", Box::new(|| std::fs::remove_file(ledger.join("000002.json")).unwrap())),
        ("the last event changed", Box::new(|| rewrite(ledger.join("000003.json"), "\"yanked\"", "\"revoked\"", false))),
        ("a snapshot removed", Box::new(|| std::fs::remove_file(snapshots.join("1.json")).unwrap())),
        ("a snapshot changed", Box::new(|| rewrite(snapshots.join("2.json"), "\"signature\":\"", "\"signature\":\"A", false))),
        ("a snapshot replaced by the one before", Box::new(|| std::fs::copy(snapshots.join("1.json"), snapshots.join("2.json")).map(|_| ()).unwrap())),
    ];
    for (name, tamper) in cases {
        git(&f.repo, &["checkout", "-q", "--", "."]);
        git(&f.repo, &["clean", "-qfd"]);
        tamper();
        let err = State::open(&f.repo).err().unwrap_or_else(|| panic!("{name}: read a tampered state"));
        assert_eq!(code_of(&err), Code::Integrity, "{name}: {err}");
    }
}

// Signing refuses a payload that a client trusting the previous snapshot would refuse, a skipped
// or missing previous snapshot, and a key file that others can read or that is a link.
#[test]
fn test_sign_refuses() {
    let mut f = Fixture::new();
    let rel = f.submit_tree("hexbite", "1.0.0", &[], "alice");
    f.publish(&rel);
    f.reopen();
    let first = f.snapshot();
    let first_env = Envelope::parse(&first).unwrap();
    let prev = rack_trust::payload_hash(&first_env.payload);
    let issued = f.tick();
    let payload_of = |edit: &dyn Fn(&mut rack_schema::Payload)| {
        let mut p = f.state.ledger.payload(&f.state.config.registry_id, 2, issued, Some(prev.clone()));
        edit(&mut p);
        rack_schema::canonical(&p.value()).unwrap()
    };
    let good = payload_of(&|_| {});
    sign(&good, &f.key, Some(&first), ReviewPolicy::Required, issued).expect("a good payload");
    let other = rack_registrytest::Catalog { sequence: 1, issued: T0, previous: None, sdks: vec![], cans: vec![] }.envelope();
    let cases: Vec<(&str, Vec<u8>, Option<&[u8]>, Code)> = vec![
        (
            "a dropped release",
            payload_of(&|p| {
                p.cans.clear();
                p.owners.clear();
            }),
            Some(&first),
            Code::Integrity,
        ),
        ("a changed archive", payload_of(&|p| p.cans[0].archive.sha256 = rack_project::sha256(b"other")), Some(&first), Code::Integrity),
        ("a broken chain", payload_of(&|p| p.previous_payload_sha256 = Some(rack_project::sha256(b"x"))), Some(&first), Code::Integrity),
        ("a skipped sequence", payload_of(&|p| p.sequence = 3), Some(&first), Code::InvalidArgument),
        ("no previous snapshot", good.clone(), None, Code::InvalidArgument),
        ("a previous snapshot of another key", good.clone(), Some(&other), Code::Signature),
    ];
    for (name, payload, previous, code) in cases {
        let err = sign(&payload, &f.key, previous, ReviewPolicy::Required, issued).err().unwrap_or_else(|| panic!("{name}: signed"));
        assert_eq!(code_of(&err), code, "{name}: {err}");
    }
    // A payload issued further ahead of the signer's clock than clients accept (S03) would be
    // refused by every client until then.
    let err = sign(&good, &f.key, Some(&first), ReviewPolicy::Required, issued.add(-(rack_trust::FUTURE_SKEW + 1))).unwrap_err();
    assert_eq!(code_of(&err), Code::InvalidArgument, "{err}");
    sign(&good, &f.key, Some(&first), ReviewPolicy::Required, issued.add(-rack_trust::FUTURE_SKEW)).expect("a payload issued within the allowed skew");
    // A payload made long ago is signed all the same: it says when it was issued.
    sign(&good, &f.key, Some(&first), ReviewPolicy::Required, issued.add(365 * 24 * 60 * 60)).expect("a payload made a year ago");

    let dir = f.temp("keys");
    std::fs::create_dir_all(&dir).unwrap();
    let seed = f.key.to_bytes();
    let key_file = dir.join("key");
    write_mode(&key_file, &seed, 0o600);
    assert_eq!(read_signing_key(&key_file).unwrap().to_bytes(), seed, "a good key file");
    std::os::unix::fs::symlink(&key_file, dir.join("link")).unwrap();
    write_mode(&dir.join("readable"), &seed, 0o644);
    write_mode(&dir.join("short"), &seed[..31], 0o600);
    for name in ["link", "readable", "short"] {
        let err = read_signing_key(&dir.join(name)).err().unwrap_or_else(|| panic!("{name}: read"));
        assert_eq!(code_of(&err), Code::InvalidArgument, "{name}: {err}");
    }
}

fn write_mode(p: &Path, data: &[u8], mode: u32) {
    use std::os::unix::fs::PermissionsExt;
    std::fs::write(p, data).unwrap();
    std::fs::set_permissions(p, std::fs::Permissions::from_mode(mode)).unwrap();
}

// Publication that would pass the catalog's 500 releases is refused.
#[test]
fn test_release_capacity() {
    let sdk = new_sdk("0.1.0");
    let mut l = Ledger::default().apply(&rack_schema::Change::AddSdk(sdk.record.clone())).unwrap();
    let publish = |l: &Ledger, i: usize| {
        let r = CanRecord {
            name: "bulk".into(),
            version: format!("1.0.{i}"),
            owner: "alice".into(),
            description: "bulk".into(),
            homepage: "https://example.test".into(),
            license: "MIT".into(),
            dependencies: Default::default(),
            archive: rack_schema::Archive { url: "https://registry.rattlerack.test/releases/a/release/1.0.0/a.tar.gz".into(), sha256: rack_project::sha256(i.to_string().as_bytes()), size_bytes: 1 },
            source_commit: "a".repeat(40),
            source_path: "registry/submissions/bulk/source".into(),
            reviewed: true,
            supported_sdks: vec!["0.1.0".into()],
            proof_report_sha256_by_sdk: [("0.1.0".to_string(), rack_project::sha256(b"r"))].into(),
            proof_report_url_by_sdk: [("0.1.0".to_string(), "https://registry.rattlerack.test/releases/a/release/1.0.0/r.json".to_string())].into(),
            state: Status::Active,
            reason: None,
            published_at: T0,
        };
        let review = rack_schema::Review {
            name: r.name.clone(),
            version: r.version.clone(),
            submitter: "alice".into(),
            pull_request: "https://github.com/o/r/pull/1".into(),
            maintainer: "m".into(),
            reviewer: Some("r".into()),
            approval: None,
        };
        l.apply(&rack_schema::Change::Publish { release: r, review })
    };
    for i in 0..MAX_RELEASES {
        l = publish(&l, i).unwrap_or_else(|e| panic!("release {i}: {e}"));
    }
    let err = publish(&l, MAX_RELEASES).unwrap_err();
    assert_eq!(refusal_of(&err), Some(Refusal::Capacity), "release 501: {err}");
    want_rule(Err::<(), _>(err), RULE_CAPACITY);
}

// A site that, with every snapshot kept, would pass 900 MiB is refused rather than dropping
// history.
#[test]
fn test_site_capacity() {
    let mut f = Fixture::new();
    let rel = f.submit_tree("hexbite", "1.0.0", &[], "alice");
    f.publish(&rel);
    f.reopen();
    f.snapshot();
    let latest = f.state.latest().unwrap().clone();
    // Snapshots of 8 MiB each, as a registry near its cap would hold.
    let big = vec![0u8; 8 << 20];
    let mut kept = Vec::new();
    let mut i = 1;
    while (kept.len() as i64) * (big.len() as i64) <= MAX_SITE_BYTES {
        let mut parsed = latest.parsed.clone();
        parsed.sequence = i;
        kept.push(Snapshot { envelope: big.clone(), payload: latest.payload.clone(), parsed });
        i += 1;
    }
    f.reg.state.snapshots = kept.clone();
    want_rule(build_site(&f.state, &latest.parsed, &latest.payload), RULE_CAPACITY);
    kept.truncate(kept.len() - 2);
    f.reg.state.snapshots = kept;
    build_site(&f.state, &latest.parsed, &latest.payload).expect("a site under the cap");
}

// The site is generated deterministically from the catalog, with every can, version and
// status, escaped, and a search index.
#[test]
fn test_site_is_deterministic() {
    let mut f = Fixture::new();
    let tree = lib_tree(&f.sdk.manifest, "hexbite", "1.0.0", &[]);
    let mut m = Manifest::parse(tree.get(rack_project::MANIFEST_FILE).unwrap()).unwrap();
    m.description = Some("Hex <script>alert(1)</script>".into());
    let rel = f.submit(&tree.set(rack_project::MANIFEST_FILE, m.text().as_bytes()), "alice", None);
    f.publish(&rel);
    f.reopen();
    f.snapshot();
    let now = f.tick();
    set_release(&mut f.reg.state, "hexbite", "1.0.0", Status::Yanked, "a bug", now).unwrap();
    let issued = f.tick();
    let outs = [f.temp("a"), f.temp("a-again")];
    for out in &outs {
        make_snapshot(&f.state, 2, issued, out).unwrap();
    }
    let a = read_tree(&outs[0]);
    let b = read_tree(&outs[1]);
    assert_eq!(a, b, "the site differs between two runs");
    let page = String::from_utf8(a["site/cans/hexbite/index.html"].clone()).unwrap();
    assert!(!page.contains("<script>") && page.contains("&lt;script&gt;"), "the description is not escaped");
    for want in ["1.0.0", "yanked", "a bug", "Apache-2.0", "0.1.0", "proof report"] {
        assert!(page.contains(want), "the can page lacks {want:?}");
    }
    assert_eq!(a.get("site/catalog/snapshots/1.json"), Some(&f.state.snapshots[0].envelope), "the site's snapshot 1 is not the signed one");
    assert!(a.contains_key("payload.json"), "no payload.json");
    let index = String::from_utf8(a["site/index.html"].clone()).unwrap();
    assert!(index.contains("not affiliated"), "the index lacks the independence notice");
}

fn read_tree(root: &Path) -> std::collections::BTreeMap<String, Vec<u8>> {
    let mut out = std::collections::BTreeMap::new();
    fn walk(root: &Path, dir: &Path, out: &mut std::collections::BTreeMap<String, Vec<u8>>) {
        for e in std::fs::read_dir(dir).unwrap() {
            let p = e.unwrap().path();
            if p.is_dir() {
                walk(root, &p, out);
            } else {
                out.insert(p.strip_prefix(root).unwrap().to_string_lossy().into_owned(), std::fs::read(&p).unwrap());
            }
        }
    }
    walk(root, root, &mut out);
    out
}

// A temporary folder is private to the user whatever the umask: rack refuses to keep state in one
// that others can write, which a umask of 0002 would make it.
#[test]
fn temporary_folders_are_private() {
    use std::os::unix::fs::PermissionsExt;
    let home = rack_registrytest::Home::new("publish-private");
    let dir = crate::publication::make_temp_dir(home.path(), "private-").unwrap();
    assert_eq!(std::fs::metadata(&dir).unwrap().permissions().mode() & 0o777, 0o700);
}

// A later SDK that bundles a module called what a can is changes nothing for the can; one whose
// Rattle library has a crate of that name is not added, since the can could not be built with it.
#[test]
fn test_a_published_can_keeps_its_name() {
    let mut f = Fixture::new();
    let rel = f.submit_tree("hexbite", "1.0.0", &[], "alice");
    f.publish(&rel);
    f.reopen();
    f.reg.sdk.names.modules.insert("hexbite".into());
    let rel = f.submit_tree("hexbite", "1.1.0", &[], "alice");
    f.publish(&rel);
    f.reopen();

    let mut add = |id: &str, crate_name: &str| {
        let mut sdk = rack_registrytest::SyntheticSdk::new(id);
        sdk.entries.insert(format!("rattle/library/{crate_name}/src/lib.rt"), rack_registrytest::Entry::file(""));
        let archive = sdk.archive();
        let now = f.tick();
        let record = rack_registrytest::record(&sdk.manifest, &archive, Status::Active, now);
        f.server.put(&record.archive.url, archive);
        let uploads = Uploads { policy: f.server.policies().1, scratch: f.reg.home.path().to_path_buf(), cancel: &f.cancel };
        add_sdk(&mut f.reg.state, record, &uploads, now)
    };
    let err = add("0.2.0", "hexbite").unwrap_err();
    assert!(rule_of(&err) == RULE_NAME && err.to_string().contains("a crate hexbite, which is a published can"), "{err}");
    add("0.2.0", "json").expect("an SDK whose crates no can is named like");
}

// A path that is a bare file name is a file of the current folder, as in `--out 1.json`.
#[test]
fn test_create_file_takes_a_bare_name() {
    let name = format!("bare-{}.tmp", std::process::id());
    let result = crate::state::create_file(Path::new(&name), b"x", 0o644);
    let data = std::fs::read(&name);
    let _ = std::fs::remove_file(&name);
    result.unwrap();
    assert_eq!(data.unwrap(), b"x");
}
