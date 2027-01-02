//! The registry's publication, from review through a signed snapshot, and its refusals.

use std::path::{Path, PathBuf};

use rack_failure::{Code, code_of};
use rack_registrytest::Origin;
use rack_schema::{Envelope, CanRecord, Manifest, Payload, ProofReport, ProofReportToolchain, ProofReportStep, Review, ReviewPolicy, Status, Time};
use rack_transport::Cancel;
use rack_trust::{Store, Use};

use crate::fixture_test::*;
use crate::*;

/// A proof report of a candidate's checked build. The maintainer's real reports come from rack
/// registry build; these tests are of what publication does with one.
pub(crate) fn report_for(c: &Candidate, toolchain: &FixtureToolchain, edit: Option<&dyn Fn(&mut ProofReport)>) -> Vec<u8> {
    let mut r = ProofReport {
        name: c.record.name.clone(),
        version: c.record.version.clone(),
        archive_sha256: c.record.archive.sha256.clone(),
        source_repo: c.record.source_repo.clone(),
        source_commit: c.record.source_commit.clone(),
        source_path: c.record.source_path.clone(),
        toolchain: ProofReportToolchain {
            id: toolchain.manifest.id.clone(),
            archive_sha256: toolchain.record.archive.sha256.clone(),
            compiler_sha256: toolchain.manifest.compiler_sha256.clone(),
            proof_report_sha256: toolchain.manifest.proof_report_sha256.clone(),
        },
        graph: vec![],
        build: ProofReportStep { targets: vec![format!("//:{}", c.record.name)], exit_code: 0, events_sha256: rack_project::sha256(b"build events") },
        test: Some(ProofReportStep { targets: vec![format!("//:{}_test", c.record.name)], exit_code: 0, events_sha256: rack_project::sha256(b"test events") }),
        tests: [(format!("//:{}_test", c.record.name), "PASSED".to_string())].into(),
        assumptions: rack_schema::PROOF_TRUST_STATEMENT.into(),
        checked_at: T0,
        results: None,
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
    /// Who beside the owner and the maintainer reviews what is published.
    pub reviewer: Option<String>,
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
        Fixture::with(ReviewPolicy::Required)
    }

    pub fn with(review: ReviewPolicy) -> Fixture {
        Fixture { reg: new_registry(new_toolchain("0.1.0"), review), server: Origin::new(), cancel: Cancel::new(), now: T0.add(3600), reviewer: Some("reviewer".into()) }
    }

    pub fn tick(&mut self) -> Time {
        self.now = self.now.add(60);
        self.now
    }


    pub fn review(&mut self, s: &Submitted, target: &str) -> rack_failure::Result<Candidate> {
        let now = self.tick();
        let toolchains = self.reg.toolchains();
        let index = self.reg.index();
        let uploads = Uploads { policy: self.server.policies().1, scratch: self.reg.home.path().to_path_buf(), cancel: &self.cancel };
        review(&self.reg.state, Listed { index: &index, name: &s.name, version: &s.version, clone: &s.clone }, target, &toolchains, &uploads, now)
    }

    /// Reviews a version and writes a checked build's output for it with a report, which
    /// `edit` may change, returning the output folder.
    pub fn build(&mut self, rel: &Submitted, edit: Option<&dyn Fn(&mut ProofReport)>) -> (PathBuf, CanRecord, Vec<u8>) {
        let id = self.toolchain.manifest.id.clone();
        let c = self.review(rel, &id).unwrap();
        let report = report_for(&c, &self.toolchain, edit);
        let out = self.temp("build");
        std::fs::create_dir_all(&out).unwrap();
        let rec = write_built(&self.state, &c, &report, &out).unwrap();
        (out, rec, report)
    }

    /// Serves a build's archive and report where the registry's clients fetch them, as the maintainer's upload would.
    pub fn upload(&self, rec: &CanRecord, archive: &[u8], report: &[u8]) {
        let root = self.state.root();
        self.server.put(&root.can_url(&rec.archive.url), archive.to_vec());
        self.server.put(&root.can_url(&rec.proof_report_url_by_toolchain[&rec.supported_toolchains[0]]), report.to_vec());
    }

    pub fn archive_of(&self, out: &Path, rec: &CanRecord) -> Vec<u8> {
        std::fs::read(out.join(archive_name(&rec.name, &rec.version, &rec.archive.sha256))).unwrap()
    }

    /// The record of the version's review.
    pub fn review_of(&self, s: &Submitted) -> Review {
        Review {
            name: s.name.clone(),
            version: s.version.clone(),
            submitter: self.index().entries[&s.name].entry.owner.clone(),
            index_commit: "1111111111111111111111111111111111111111".into(),
            reviewer: self.reviewer.clone(),
            recipe: self.index().version(&s.name, &s.version).ok().and_then(|(_, v)| v.recipe.clone()),
        }
    }

    pub fn publish_build(&mut self, s: &Submitted, out: &Path) -> rack_failure::Result<rack_schema::LedgerEvent> {
        let (index, reviewed) = (self.index(), self.review_of(s));
        let now = self.tick();
        let uploads = Uploads { policy: self.server.policies().1, scratch: self.reg.home.path().to_path_buf(), cancel: &self.cancel };
        let toolchains = self.reg.toolchains();
        publish(&mut self.reg.state, &index, &s.clone, out, &reviewed, &toolchains, &uploads, now)
    }

    /// Takes a version from review through a checked build and upload to the ledger.
    pub fn publish(&mut self, rel: &Submitted) -> CanRecord {
        let (out, rec, report) = self.build(rel, None);
        self.upload(&rec, &self.archive_of(&out, &rec), &report);
        self.publish_build(rel, &out).unwrap();
        rec
    }

    /// Makes, signs and records the next snapshot with the lists beside it, and returns its envelope.
    pub fn snapshot(&mut self) -> Vec<u8> {
        self.sign_with(2)
    }

    /// The same, or as a rack that knew no list did.
    pub fn sign_next(&mut self, with_lists: bool) -> Vec<u8> {
        self.sign_with(if with_lists { 2 } else { 0 })
    }

    /// The next snapshot with the platform list alone beside it (1), as a rack that knew no list of cans signed it, or with
    /// both lists (2), or neither (0).
    pub fn sign_with(&mut self, lists: u8) -> Vec<u8> {
        let seq = self.state.snapshots.len() as i64 + 1;
        let now = self.tick();
        // Every active toolchain has its file for Linux, or no catalog is made.
        if !self.state.ledger.files.iter().any(|f| f.platform == rack_schema::LINUX_X86_64) {
            self.state.append(rack_schema::Change::AddFile(platform_file(rack_schema::LINUX_X86_64)), now).unwrap();
        }
        let out = self.temp("snapshot");
        let Made { payload, platforms: list, cans } = make_snapshot(&self.state, seq, now, &out).unwrap();
        let previous = self.state.latest().map(|l| l.envelope.clone());
        let envelope = sign(&payload, &self.key, previous.as_deref(), self.state.config.review, now).unwrap();
        write_new(&self.repo.join(STATE_DIR).join(SNAPSHOTS_DIR).join(snapshot_file(seq)), &envelope).unwrap();
        let before = |path: PathBuf| (seq > 1 && path.exists()).then(|| std::fs::read(path).unwrap());
        if lists > 0 {
            let signed = sign_platforms(&list, &self.key, &envelope, before(self.list_path(seq - 1)).as_deref()).unwrap();
            write_new(&self.list_path(seq), &signed).unwrap();
            if lists > 1 {
                let cans = sign_cans(&cans, &self.key, (&envelope, &signed), before(self.cans_path(seq - 1)).as_deref(), self.state.config.review).unwrap();
                write_new(&self.cans_path(seq), &cans).unwrap();
            }
        }
        self.reopen();
        envelope
    }

    fn cans_path(&self, seq: i64) -> PathBuf {
        self.repo.join(STATE_DIR).join(CAN_LISTS_DIR).join(snapshot_file(seq))
    }

    fn list_path(&self, seq: i64) -> PathBuf {
        self.repo.join(STATE_DIR).join(PLATFORMS_DIR).join(snapshot_file(seq))
    }

    /// A client that accepts envelopes as a consumer's rack does.
    pub fn client(&self) -> Store {
        let dir = self.temp("client");
        rack_project::ensure_private_dir(&dir).unwrap();
        Store::new(self.state.root(), dir)
    }

    /// The signed catalog as a client takes it, with the lists beside it.
    pub fn taken(&self, client: &Store, envelope: &[u8]) -> rack_failure::Result<rack_trust::Catalog> {
        let seq = rack_schema::Payload::parse(&Envelope::parse(envelope).unwrap().payload).unwrap().sequence;
        let (platforms, cans) = (std::fs::read(self.list_path(seq)).unwrap(), std::fs::read(self.cans_path(seq)).unwrap());
        client.accept(envelope, Some(rack_trust::Lists { platforms: &platforms, cans: &cans }), self.now)
    }

    pub fn submit_tree(&self, name: &str, version: &str, deps: &[(&str, &str)], submitter: &str) -> Submitted {
        self.submit(&lib_tree(&self.toolchain.manifest, name, version, deps), submitter, None)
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
    assert_eq!((got.source_repo.as_str(), got.source_path.as_str()), ("https://github.com/alice/hexbite", "."));
    assert_eq!(got.source_commit, git(&rel.clone, &["rev-parse", "HEAD"]));
    let envelope = f.snapshot();
    let cat = f.taken(&f.client(), &envelope).unwrap();
    cat.use_can("hexbite", "1.0.0", Use::Fresh).expect("the catalog lets hexbite@1.0.0 be used");
    let listed = cat.parsed.cans.iter().find(|p| p.name == "hexbite").unwrap();
    assert_eq!(listed.archive, rec.archive);
    let downloaded = rack_transport::fetch_bytes(&f.cancel, &f.server.policies().1, &listed.archive.url, listed.archive.size_bytes as u64).unwrap();
    assert_eq!(rack_project::sha256(&downloaded), listed.archive.sha256, "the downloaded archive is not the catalogued one");
}

// The first can that waited for it. An older rack refuses a whole catalog in which a version is not three numbers, so the pre-release and what
// asks for it stand in the list beside it. Its files are served at an address that has no plus sign in it.
#[test]
fn test_a_pre_release_is_published_beside_the_catalog() {
    let mut f = Fixture::new();
    let s = f.submit_tree("hexbite", "0.1.0-preview.23", &[], "alice");
    f.publish(&s);
    let s = f.submit_tree("buzztail", "2.0.9+zstd.1.5.5", &[("hexbite", "0.1.0-preview.23")], "alice");
    let rec = f.publish(&s);
    f.publish(&f.submit_tree("plain", "1.0.0", &[], "alice"));
    f.publish(&f.submit_tree("uses", "1.0.0", &[("buzztail", "2.0.9")], "alice"));
    f.reopen();
    assert!(rec.archive.url.contains("/buzztail/release/2.0.9%2Bzstd.1.5.5/can-buzztail-2.0.9%2Bzstd.1.5.5-") && rec.proof_report_url_by_toolchain.values().all(|url| !url.contains('+')), "{rec:?}");

    let envelope = f.snapshot();
    let catalog = Payload::parse(&Envelope::parse(&envelope).unwrap().payload).unwrap();
    assert_eq!(catalog.cans.iter().map(|r| r.name.as_str()).collect::<Vec<_>>(), ["plain"]);
    // Each record of the list says which rack it needs.
    let list = f.state.ledger.cans("", 1, String::new(), None);
    assert_eq!(list.needs.iter().map(|n| (n.name.as_str(), n.version.as_str(), n.rack.as_str())).collect::<Vec<_>>(), [("buzztail", "2.0.9+zstd.1.5.5"), ("hexbite", "0.1.0-preview.23"), ("uses", "1.0.0")].map(|(n, v)| (n, v, rack_schema::FIRST_RACK)));
    let cat = f.taken(&f.client(), &envelope).unwrap();
    for (name, version) in [("hexbite", "0.1.0-preview.23"), ("buzztail", "2.0.9+zstd.1.5.5"), ("buzztail", "2.0.9"), ("uses", "1.0.0")] {
        cat.use_can(name, version, Use::Fresh).unwrap_or_else(|e| panic!("{name}@{version}: {e}"));
    }
    let listed = cat.parsed.cans.iter().find(|p| p.name == "buzztail").unwrap();
    let downloaded = rack_transport::fetch_bytes(&f.cancel, &f.server.policies().1, &listed.archive.url, listed.archive.size_bytes as u64).unwrap();
    assert_eq!(rack_project::sha256(&downloaded), listed.archive.sha256);
}

// A rack from before cans of several programs would install one of them and say nothing, so such a release stands beside the catalog, and its record says
// what it has: the programs by its source, and the files that its script leaves by its build. No build can say more of it.
#[test]
fn test_a_can_of_several_programs_is_published_beside_the_catalog() {
    use rack_schema::CanKind::{InstalledFiles, Programs};
    let mut f = Fixture::new();
    f.publish(&f.submit_tree("buzztail", "1.0.0", &[], "alice"));
    let program = |name: &str, more: &[(&str, &str)]| {
        let mut can = rack_registrytest::Library::new(name, "1.0.0", &[], "//! Says yes.\n\nfn main() {}\n\n#[test]\nfn holds() {}\n".into(), &["0.1.0"]).as_program();
        can.more.extend(more.iter().map(|(path, text)| (path.to_string(), text.to_string())));
        crate::fixture_test::tree_of(&can)
    };
    let of = |rec: &CanRecord| rec.kinds.iter().copied().collect::<Vec<_>>();
    let s = f.submit(&program("several", &[("src/bin/helper.rt", "fn main() {}\n"), ("build.rt", "fn main() {}\n")]), "alice", Some(&|project: &Path| std::fs::remove_dir_all(project.join("conformance")).unwrap()));
    let (out, rec, _) = f.build(&s, None);
    assert_eq!(of(&rec), [Programs]);
    // What the build found is in the release that it gives, and is published. A word that the source belies is not.
    let told = |kinds: &[rack_schema::CanKind]| {
        let rec = CanRecord { kinds: kinds.iter().copied().collect(), ..rec.clone() };
        write_file(&out.join("release.json"), &rack_schema::canonical(&rec.value()).unwrap());
        rec
    };
    f.upload(&rec, &f.archive_of(&out, &rec), &read_built(&out).unwrap().report);
    told(&[InstalledFiles]);
    let e = f.publish_build(&s, &out).unwrap_err();
    assert!(rule_of(&e) == RULE_REVIEW && e.to_string().contains("not of the kinds that its source is"), "{e}");
    told(&[InstalledFiles, Programs]);
    f.publish_build(&s, &out).unwrap();

    let s = f.submit(&program("one", &[]), "alice", None);
    let (out, plain, report) = f.build(&s, None);
    assert!(plain.kinds.is_empty());
    let false_word = CanRecord { kinds: [InstalledFiles].into(), ..plain.clone() };
    write_file(&out.join("release.json"), &rack_schema::canonical(&false_word.value()).unwrap());
    f.upload(&plain, &f.archive_of(&out, &plain), &report);
    assert_eq!(rule_of(&f.publish_build(&s, &out).unwrap_err()), RULE_REVIEW, "it has no build script");
    write_file(&out.join("release.json"), &rack_schema::canonical(&plain.value()).unwrap());
    f.publish_build(&s, &out).unwrap();

    f.reopen();
    let envelope = f.snapshot();
    let catalog = Payload::parse(&Envelope::parse(&envelope).unwrap().payload).unwrap();
    assert_eq!(catalog.cans.iter().map(|r| r.name.as_str()).collect::<Vec<_>>(), ["buzztail", "one"]);
    let list = f.state.ledger.cans("", 1, String::new(), None);
    assert_eq!(list.needs.iter().map(|n| (n.name.as_str(), n.rack.as_str())).collect::<Vec<_>>(), [("several", rack_schema::KINDS_RACK)]);
    let cat = f.taken(&f.client(), &envelope).unwrap();
    assert_eq!(of(cat.parsed.cans.iter().find(|r| r.name == "several").unwrap()), [InstalledFiles, Programs]);
}

// Whoever asks for a version could not say which of two is meant that differ after the plus sign alone, as crates.io has it too, and a file system
// may take two that differ in case for one.
#[test]
fn test_a_version_takes_the_place_of_those_like_it() {
    let mut f = Fixture::new();
    let s = f.submit_tree("hexbite", "1.0.0-rc.1+a", &[], "alice");
    f.publish(&s);
    for version in ["1.0.0-rc.1+b", "1.0.0-rc.1", "1.0.0-RC.1"] {
        let s = f.submit_tree("hexbite", version, &[], "alice");
        let e = f.state.ledger.plan(&f.index()).unwrap_err();
        assert!(rule_of(&e) == RULE_INDEX && e.to_string().contains("hexbite@"), "{version}: {e}");
        want_rule(f.review(&s, ""), RULE_DUPLICATE);
        f.edit_entry("hexbite", &format!("version = \"{version}\""), &format!("version = \"9.0.{}\"", version.len()));
    }
}

// A program is reviewed, built, published and signed as a library is, and the catalog that lists it has no field that a
// library's does not.
#[test]
fn test_a_program_is_published_as_a_library_is() {
    let mut f = Fixture::new();
    let s = f.submit_tree("buzztail", "1.0.0", &[], "alice");
    f.publish(&s);
    let tree = program_tree(&f.toolchain.manifest, "framed");
    let s = f.submit(&tree, "alice", None);
    let c = f.review(&s, "").unwrap();
    assert_eq!((c.can.manifest.kind.as_str(), &c.can.tree), ("bin", &tree));
    let rec = f.publish(&s);
    let envelope = f.snapshot();
    let cat = f.taken(&f.client(), &envelope).unwrap();
    cat.use_can("framed", "1.0.0", Use::Fresh).unwrap();
    let listed = cat.parsed.cans.iter().find(|r| r.name == "framed").unwrap();
    assert_eq!((&listed.archive, &listed.dependencies), (&rec.archive, &std::collections::BTreeMap::from([("buzztail".to_string(), "1.0.0".to_string())])));
    // A released rack refuses a catalog with a field that it does not know.
    assert!(!String::from_utf8(cat.payload).unwrap().contains("\"kind\""), "the catalog says what kind of crate a can is");
}

// A can that was published before more of its author's files were taken stays what it is: the review of it for another toolchain takes its archive, held to
// the digest that the ledger and the index name, and makes none from the commit again. An entry that names another source or archive is refused.
#[test]
fn test_a_published_version_is_its_archive() {
    let mut f = Fixture::new();
    let id = f.toolchain.manifest.id.clone();
    let s = f.submit_tree("hexbite", "1.0.0", &[], "alice");
    let c = f.review(&s, &id).unwrap();
    let old = git(&s.clone, &["rev-parse", "HEAD"]);
    write_file(&s.clone.join("THIRD-PARTY-NOTICES.md"), b"Tables from Unicode\n");
    write_file(&s.clone.join("licenses/unicode.txt"), b"Unicode\n");
    git(&s.clone, &["add", "-A"]);
    git(&s.clone, &["commit", "-qm", "as an older rack read it"]);
    let commit = git(&s.clone, &["rev-parse", "HEAD"]);
    f.edit_entry("hexbite", &old, &commit);
    // A new version of this commit has the two files, so this is not its archive.
    want_rule(f.review(&s, &id).map(|_| ()), RULE_MUTATION);

    // It was published all the same, by a rack that left them out, and there is a later toolchain.
    let report = report_for(&c, &f.toolchain, None);
    let digest = rack_project::sha256(&report);
    let url = asset_url(&f.state.config.release_registry, "hexbite", "1.0.0", &report_name("hexbite", "1.0.0", &id, &digest));
    let was = Candidate { record: CanRecord { source_commit: commit.clone(), ..c.record.clone() }, ..c.clone() };
    let (reviewed, now) = (f.review_of(&s), f.tick());
    f.reg.state.append(was.change(&reviewed, &digest, &url), now).unwrap();
    let (next, now) = (new_toolchain("0.2.0"), f.tick());
    f.state.append(rack_schema::Change::AddToolchain(next.record.clone()), now).unwrap();
    f.state.append(rack_schema::Change::AddFile(rack_schema::PlatformFile { toolchain: "0.2.0".into(), ..platform_file(rack_schema::LINUX_X86_64) }), now).unwrap();
    let earlier = std::mem::replace(&mut f.reg.toolchain, next);
    f.reg.earlier.push(earlier);
    f.server.put(&f.state.root().can_url(&c.record.archive.url), c.archive.clone());
    let again = f.review(&s, "0.2.0").unwrap();
    assert!(again.attest && again.archive == c.archive && again.can.tree == c.can.tree && again.record.source_commit == commit);

    for (from, to) in [(commit.clone(), old), (c.record.archive.sha256.clone(), "0".repeat(64))] {
        f.edit_entry("hexbite", &from, &to);
        let e = f.review(&s, "0.2.0").unwrap_err();
        assert!(rule_of(&e) == RULE_DUPLICATE && e.to_string().contains("is published with the"), "{e}");
        f.edit_entry("hexbite", &to, &from);
    }
    // An archive of other bytes is not it.
    f.server.put(&f.state.root().can_url(&c.record.archive.url), vec![b'x'; c.archive.len()]);
    assert_eq!(f.review(&s, "0.2.0").unwrap_err().code, rack_failure::Code::Integrity);
}

// A rack from before refuses a can with a file of terms that it does not know by its name. So such a can stands in the list beside the catalog, with the rack
// that it needs, and one whose files every rack takes stands where it did.
#[test]
fn test_a_can_says_that_its_files_of_terms_need_a_later_rack() {
    let mut f = Fixture::new();
    let with = |f: &Fixture, name: &str, licence: &str, files: &[&str]| {
        let tree = lib_tree(&f.toolchain.manifest, name, "1.0.0", &[]);
        let mut m = Manifest::parse(tree.get(rack_project::MANIFEST_FILE).unwrap()).unwrap();
        m.license = Some(licence.into());
        files.iter().fold(tree.set(rack_project::MANIFEST_FILE, m.text().as_bytes()), |t, path| t.set(path, b"terms\n"))
    };
    for (name, licence, files) in [
        ("buzztail", "MIT", &["NOTICE"][..]),
        ("crumbs", "MIT", &["LICENSE-MIT"]),
        ("gnu", "MIT OR Apache-2.0", &["LICENSE-MIT", "COPYING"]),
        ("hexbite", "MIT", &["THIRD_PARTY.md"]),
        ("tincan", "MIT", &["licenses/MIT"]),
    ] {
        let s = f.submit(&with(&f, name, licence, files), "alice", None);
        f.publish(&s);
        f.reopen();
    }
    let envelope = f.snapshot();
    let catalog = Payload::parse(&Envelope::parse(&envelope).unwrap().payload).unwrap();
    assert_eq!(catalog.cans.iter().map(|r| r.name.as_str()).collect::<Vec<_>>(), ["buzztail"]);
    let list = f.state.ledger.cans("", 1, String::new(), None);
    let needs: Vec<_> = list.needs.iter().map(|n| (n.name.as_str(), n.rack.as_str())).collect();
    assert_eq!(needs, [("crumbs", rack_schema::TERMS_RACK), ("gnu", rack_schema::FIRST_RACK), ("hexbite", rack_schema::TERMS_RACK), ("tincan", rack_schema::TERMS_RACK)]);
}

// A can whose rack.toml says with which features, edition or variables it is compiled is built with just those: its archive has them in both files, and
// one that says another value in either is refused. A rack from before is told which one it needs.
#[test]
fn test_a_can_says_what_it_is_compiled_with() {
    let mut f = Fixture::new();
    let of = |f: &Fixture, edition: &str| {
        let tree = lib_tree(&f.toolchain.manifest, "hexbite", "1.0.0", &[]);
        let mut m = Manifest::parse(tree.get(rack_project::MANIFEST_FILE).unwrap()).unwrap();
        m.crate_features = ["fast".to_string()].into();
        m.crate_edition = Some(edition.into());
        m.crate_env = [("WORD".to_string(), "a b".to_string())].into();
        let build = rack_project::generate_build(&m, tree.shows()).unwrap();
        tree.set(rack_project::MANIFEST_FILE, m.text().as_bytes()).set(rack_project::BUILD_FILE, &build)
    };
    let (good, other) = (of(&f, "2021"), of(&f, "2018"));
    for file in [rack_project::MANIFEST_FILE, rack_project::BUILD_FILE] {
        let mixed = good.set(file, other.get(file).unwrap());
        assert_eq!(check_can(&mixed, &f.toolchain.manifest).err().map(|e| rule_of(&e)), Some(RULE_GENERATED.to_string()), "{file} of another edition");
    }
    let s = f.submit(&good, "alice", None);
    let r = f.publish(&s);
    assert_eq!(r.kinds.into_iter().collect::<Vec<_>>(), [rack_schema::CanKind::Settings]);
    f.reopen();
    let needs: Vec<_> = f.state.ledger.cans("", 1, String::new(), None).needs.iter().map(|n| (n.name.clone(), n.rack.clone())).collect();
    assert_eq!(needs, [("hexbite".to_string(), rack_schema::SETTINGS_RACK.to_string())]);
}

// A can in a folder of its repository publishes as one at the root does, and what the release
// records of its source leads to it.
#[test]
fn test_a_can_in_a_folder_of_its_repository_publishes() {
    let mut f = Fixture::new();
    let tree = lib_tree(&f.toolchain.manifest, "hexbite", "1.0.0", &[]);
    let s = f.submit_in(&tree, "alice", "crates/hexbite", Some(&|project: &Path| {
        // The repository's root has files of a can's names too, which are not this can's.
        write_file(&project.join("../../LICENSE"), b"another licence\n");
        write_file(&project.join("../../src/lib.rt"), b"another crate\n");
    }));
    f.publish(&s);
    let envelope = f.snapshot();
    let cat = f.taken(&f.client(), &envelope).unwrap();
    let listed = &cat.parsed.cans[0];
    assert_eq!((listed.source_repo.as_str(), listed.source_path.as_str()), ("https://github.com/alice/hexbite", "crates/hexbite"));
    git(&s.clone, &["cat-file", "-e", &format!("{}:{}/rack.toml", listed.source_commit, listed.source_path)]);
}

// The source a version names is refused unless its own repository has it on a branch or tag, as
// a commit that holds the can.
#[test]
fn test_a_source_that_is_not_the_repositorys_is_refused() {
    let mut f = Fixture::new();
    let id = f.toolchain.manifest.id.clone();
    let tree = lib_tree(&f.toolchain.manifest, "hexbite", "1.0.0", &[]);
    let s = f.submit(&tree, "alice", None);
    let commit = git(&s.clone, &["rev-parse", "HEAD"]);

    // GitHub gives a clone the commits of pull requests nobody merged, when it is asked for them.
    git(&s.clone, &["checkout", "-q", "--detach"]);
    write_file(&s.clone.join("src/lib.rt"), b"// a stranger's\n#[test]\nfn t() {}\n");
    git(&s.clone, &["commit", "-qam", "a pull request"]);
    let stranger = git(&s.clone, &["rev-parse", "HEAD"]);
    git(&s.clone, &["update-ref", "refs/pull/7/head", &stranger]);
    git(&s.clone, &["checkout", "-q", "main"]);
    f.edit_entry("hexbite", &commit, &stranger);
    let err = f.review(&s, &id).unwrap_err();
    assert!(rule_of(&err) == RULE_SOURCE && err.to_string().contains("on no branch or tag"), "{err}");
    // The owner's tag takes it: only the digest is then another can's.
    git(&s.clone, &["tag", "v1", &stranger]);
    want_rule(f.review(&s, &id).map(|_| ()), RULE_MUTATION);

    let gone = "0123456789abcdef0123456789abcdef01234567";
    f.edit_entry("hexbite", &stranger, gone);
    let err = f.review(&s, &id).unwrap_err();
    assert!(rule_of(&err) == RULE_SOURCE && err.to_string().contains(gone), "{err}");
    f.edit_entry("hexbite", gone, &commit);
    f.edit_entry("hexbite", "folder = \".\"", "folder = \"conformance\"");
    want_rule(f.review(&s, &id).map(|_| ()), RULE_SOURCE);
    f.edit_entry("hexbite", "folder = \"conformance\"", "folder = \".\"");
    f.review(&s, &id).expect("the entry as it was");
    f.edit_entry("hexbite", "github.com/alice/hexbite", "github.com/alice/other");
    let err = f.review(&s, &id).unwrap_err();
    assert!(rule_of(&err) == RULE_SOURCE && err.to_string().contains("is a clone of https://github.com/alice/hexbite, not of https://github.com/alice/other"), "{err}");
}

// A build is published only for the entry it was made from, byte for byte: any change to the
// entry since, even one that names the same source, needs the build made again.
#[test]
fn test_a_build_of_another_entry_is_refused() {
    let mut f = Fixture::new();
    let s = f.submit_tree("hexbite", "1.0.0", &[], "alice");
    let (out, rec, report) = f.build(&s, None);
    f.upload(&rec, &f.archive_of(&out, &rec), &report);
    f.edit_entry("hexbite", "schema = 1\n", "schema = 1\n# mine\n");
    want_rule(f.publish_build(&s, &out), RULE_MUTATION);
    f.reopen();
    assert_eq!(f.state.events.len(), 1, "a refused build changed the ledger");
    f.edit_entry("hexbite", "# mine\n", "");
    f.publish_build(&s, &out).expect("the entry it was made from");
}

// A version withdrawn before it was published never is; nor is a review of another version taken.
#[test]
fn test_a_withdrawn_version_and_anothers_review_are_refused() {
    let mut f = Fixture::new();
    let id = f.toolchain.manifest.id.clone();
    let s = f.submit_tree("hexbite", "1.0.0", &[], "alice");
    let (out, rec, report) = f.build(&s, None);
    f.upload(&rec, &f.archive_of(&out, &rec), &report);
    let other = Submitted { version: "1.0.1".into(), ..s.clone() };
    want_rule(f.publish_build(&other, &out), RULE_REVIEW);
    let entry = std::fs::read_to_string(f.entry_file("hexbite")).unwrap();
    std::fs::write(f.entry_file("hexbite"), format!("{entry}yanked = \"a mistake\"\n")).unwrap();
    want_rule(f.review(&s, &id).map(|_| ()), RULE_STATUS);
}

// A can that no second person reviewed is published where the registry's review is optional, and
// the catalog and its client say that it is not reviewed.
#[test]
fn test_an_unreviewed_can_is_published_where_review_is_optional() {
    let mut f = Fixture::with(ReviewPolicy::Optional);
    f.reviewer = None;
    let s = f.submit_tree("hexbite", "1.0.0", &[], "alice");
    f.publish(&s);
    f.reviewer = Some("reviewer".into());
    let s = f.submit_tree("buzztail", "1.0.0", &[], "alice");
    f.publish(&s);
    let envelope = f.snapshot();
    let cat = f.taken(&f.client(), &envelope).unwrap();
    let reviewed: Vec<(&str, bool)> = cat.parsed.cans.iter().map(|r| (r.name.as_str(), r.reviewed)).collect();
    assert_eq!(reviewed, [("buzztail", true), ("hexbite", false)]);
    assert!(!rack_registry::info(&cat.parsed, "hexbite", None).unwrap().reviewed);

    // A rack whose trust root asks for the review refuses the same catalog, whoever signed it.
    let mut root = f.state.root();
    root.review = ReviewPolicy::Required;
    let dir = f.temp("client-that-asks");
    rack_project::ensure_private_dir(&dir).unwrap();
    let err = f.taken(&Store::new(root, dir), &envelope).unwrap_err();
    assert!(code_of(&err) == Code::Integrity && err.to_string().contains("nobody but its author"), "{err}");
    // And it is not signed for one.
    let payload = Envelope::parse(&envelope).unwrap().payload;
    let err = sign(&payload, &f.key, None, ReviewPolicy::Required, f.now).unwrap_err();
    assert_eq!(code_of(&err), Code::Integrity, "{err}");
}

// A published can gets the registry's next toolchain by a checked build with it, whether or not a second person
// reviewed the can: the release keeps what it said of that, and a client that trusts the catalog before takes the one after.
#[test]
fn test_a_later_toolchain_is_added_to_a_can_reviewed_or_not() {
    let mut f = Fixture::with(ReviewPolicy::Optional);
    let mut cans = vec![];
    for (name, reviewer) in [("buzztail", Some("reviewer")), ("hexbite", None)] {
        f.reviewer = reviewer.map(String::from);
        let s = f.submit_tree(name, "1.0.0", &[], "alice");
        f.publish(&s);
        cans.push((s, f.reviewer.clone()));
    }
    let client = f.client();
    let first = f.snapshot();
    let before = f.taken(&client, &first).unwrap().parsed.cans;

    let now = f.tick();
    let next = new_toolchain("0.2.0");
    f.state.append(rack_schema::Change::AddToolchain(next.record.clone()), now).unwrap();
    f.state.append(rack_schema::Change::AddFile(rack_schema::PlatformFile { toolchain: "0.2.0".into(), ..platform_file(rack_schema::LINUX_X86_64) }), now).unwrap();
    let earlier = std::mem::replace(&mut f.reg.toolchain, next);
    f.reg.earlier.push(earlier);
    for (s, reviewer) in &cans {
        f.reviewer = reviewer.clone();
        assert!(f.review(s, "0.2.0").unwrap().attest, "{} is published already", s.name);
        f.publish(s);
    }
    f.reopen();
    let second = f.snapshot();
    let after = f.taken(&client, &second).expect("the catalog with the later toolchain").parsed.cans;
    assert_eq!(after.iter().map(|r| (r.name.as_str(), r.reviewed)).collect::<Vec<_>>(), [("buzztail", true), ("hexbite", false)]);
    for (old, new) in before.iter().zip(&after) {
        assert_eq!((old.supported_toolchains.clone(), new.supported_toolchains.clone()), (vec!["0.1.0".to_string()], vec!["0.1.0".to_string(), "0.2.0".to_string()]));
        let mut same = new.clone();
        same.supported_toolchains.pop();
        same.proof_report_sha256_by_toolchain.remove("0.2.0").expect("its proof report");
        same.proof_report_url_by_toolchain.remove("0.2.0").expect("its proof report's address");
        assert_eq!(&same, old, "the later toolchain changed more of the release");
    }
}

// Where review is required, which production's registry does not ask, the same can is refused at publication, and
// passes every check before it, since it may yet be reviewed; and a ledger
// that took one while its registry's review was optional does not open once it is required.
#[test]
fn test_an_unreviewed_can_is_refused_where_review_is_required() {
    let mut f = Fixture::new();
    f.reviewer = None;
    let s = f.submit_tree("hexbite", "1.0.0", &[], "alice");
    let (out, rec, report) = f.build(&s, None);
    f.upload(&rec, &f.archive_of(&out, &rec), &report);
    want_rule(f.publish_build(&s, &out), RULE_REVIEW);
    f.reviewer = Some("reviewer".into());
    f.publish_build(&s, &out).expect("the same build, reviewed");

    let mut f = Fixture::with(ReviewPolicy::Optional);
    f.reviewer = None;
    let s = f.submit_tree("hexbite", "1.0.0", &[], "alice");
    f.publish(&s);
    let config = f.repo.join(STATE_DIR).join(CONFIG_FILE);
    let data = std::fs::read(&config).unwrap();
    std::fs::write(&config, replace(data, "\"optional\"", "\"required\"")).unwrap();
    assert_eq!(code_of(&State::open(&f.repo).unwrap_err()), Code::Integrity);
}

// An optional review is only for the registry a rack is built for, and only when that rack's
// trust root says so: registry.json alone cannot make a review optional.
#[test]
fn test_optional_review_needs_the_racks_own_trust_root() {
    let f = Fixture::with(ReviewPolicy::Optional);
    let own = f.state.root();
    check_review_policy(&f.state.config, || Ok(own.clone())).expect("the registry's own rack");
    let roots = [
        ("a rack that asks for the review", rack_trust::Root { review: ReviewPolicy::Required, ..own.clone() }),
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
    type Make = fn(&mut Fixture) -> Submitted;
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
            |f| f.submit(&lib_tree(&f.toolchain.manifest, "hexbite", "1.0.0", &[]), "alice", Some(&edited("rack.toml", |b| replace(b, "\"hexbite\"", "\"core\"")))),
            RULE_NAME,
        ),
        ("a module's name the toolchain bundles", |f| f.submit_tree("zlib", "1.0.0", &[], "alice"), RULE_NAME),
        (
            "a licence that is none",
            |f| f.submit(&lib_tree(&f.toolchain.manifest, "hexbite", "1.0.0", &[]), "alice", Some(&edited("rack.toml", |b| replace(b, "\"Apache-2.0\"", "\"Mine-1.0\"")))),
            RULE_LICENSE,
        ),
        (
            "arbitrary BUILD",
            |f| {
                f.submit(
                    &lib_tree(&f.toolchain.manifest, "hexbite", "1.0.0", &[]),
                    "alice",
                    Some(&edited("BUILD.bazel", |mut b| {
                        b.extend_from_slice(b"genrule(name = \"hook\", cmd = \"curl\")\n");
                        b
                    })),
                )
            },
            RULE_GENERATED,
        ),
        (
            "a crate of Rust",
            |f| {
                f.submit(
                    &lib_tree(&f.toolchain.manifest, "hexbite", "1.0.0", &[]),
                    "alice",
                    Some(&edited("src/lib.rt", |mut b| {
                        b.extend_from_slice(b"extern \"Rust\" { fn write(); }\n");
                        b
                    })),
                )
            },
            RULE_FOREIGN,
        ),
        (
            "unproved rule",
            |f| f.submit(&lib_tree(&f.toolchain.manifest, "hexbite", "1.0.0", &[]), "alice", Some(&edited("BUILD.bazel", |b| replace(b, "    ],\n)", "    ],\n    proved = False,\n)")))),
            RULE_GENERATED,
        ),
        (
            "source mutated after prepare",
            |f| {
                f.submit(
                    &lib_tree(&f.toolchain.manifest, "hexbite", "1.0.0", &[]),
                    "alice",
                    Some(&edited("src/lib.rt", |mut b| {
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
                let s = f.submit_tree("hexbite", "1.0.0", &[], "alice");
                let sha = f.index().entries["hexbite"].entry.versions[0].sha256.clone();
                f.edit_entry("hexbite", &sha, &rack_project::sha256(b"another archive"));
                s
            },
            RULE_MUTATION,
        ),
        (
            "another version than the index lists",
            |f| {
                let s = f.submit_tree("hexbite", "1.0.0", &[], "alice");
                f.edit_entry("hexbite", "version = \"1.0.0\"", "version = \"1.0.1\"");
                Submitted { version: "1.0.1".into(), ..s }
            },
            RULE_MANIFEST,
        ),
        (
            "duplicate version",
            |f| {
                let rel = f.submit_tree("hexbite", "1.0.0", &[], "alice");
                f.publish(&rel);
                f.reopen();
                // The same version again, with other source.
                let tree = lib_tree(&f.toolchain.manifest, "hexbite", "1.0.0", &[]).set("src/lib.rt", b"pub fn other() {}\n#[test]\nfn t() {}\n");
                f.submit(&tree, "alice", Some(&|_: &Path| {}))
            },
            RULE_DUPLICATE,
        ),
    ];
    for (name, make, rule) in cases {
        let mut f = Fixture::new();
        let rel = make(&mut f);
        let before = f.state.events.len();
        let id = f.toolchain.manifest.id.clone();
        let res = f.review(&rel, &id);
        assert_eq!(res.as_ref().err().map(rule_of), Some(rule.to_string()), "{name}: {:?}", res.as_ref().err().map(|e| e.to_string()));
        want_rule(res.map(|_| ()), rule);
        f.reopen();
        assert_eq!(f.state.events.len(), before, "{name}: a refused version changed the ledger");
    }
}

#[test]
fn test_publication_refuses_a_mismatched_proof_report() {
    let mut f = Fixture::new();
    let rel = f.submit_tree("hexbite", "1.0.0", &[], "alice");
    let id = f.toolchain.manifest.id.clone();
    let c = f.review(&rel, &id).unwrap();
    // rack itself never writes such a report.
    let out = f.temp("forged");
    std::fs::create_dir_all(&out).unwrap();
    let bad = report_for(&c, &f.toolchain, Some(&|r: &mut ProofReport| r.archive_sha256 = rack_project::sha256(b"x")));
    want_rule(write_built(&f.state, &c, &bad, &out), RULE_REPORT);
    // One swapped into a build's output after the build is refused at publication.
    let (out, mut rec, _) = f.build(&rel, None);
    let forged = report_for(&c, &f.toolchain, Some(&|r: &mut ProofReport| r.source_commit = "0".repeat(40)));
    let name = report_name(&rec.name, &rec.version, &id, &rack_project::sha256(&forged));
    write_file(&out.join(&name), &forged);
    rec.proof_report_sha256_by_toolchain.insert(id.clone(), rack_project::sha256(&forged));
    rec.proof_report_url_by_toolchain.insert(id.clone(), asset_url(rack_registrytest::RELEASES, &rec.name, &rec.version, &name));
    std::fs::write(out.join(RELEASE_FILE), rack_schema::canonical(&rec.value()).unwrap()).unwrap();
    f.upload(&rec, &f.archive_of(&out, &rec), &forged);
    want_rule(f.publish_build(&rel, &out), RULE_REPORT);
}

// A can without tests is published with a report that has no run of them, and no other report is taken for it. A can that has
// tests is not published before they have run: the test of the checked build has that.
#[test]
fn test_a_can_without_tests_is_published_as_such() {
    let mut f = Fixture::new();
    let id = f.toolchain.manifest.id.clone();
    let without = |r: &mut ProofReport| (r.test, r.tests) = (None, Default::default());
    let tree = lib_tree(&f.toolchain.manifest, "tincan", "1.0.0", &[]);
    let source = std::str::from_utf8(tree.get("src/lib.rt").unwrap()).unwrap().split("\n#[test]").next().unwrap().to_string();
    let tree = tree.set("src/lib.rt", source.as_bytes());
    // Its BUILD.bazel must be the one of a crate without tests.
    let err = check_can(&tree, &f.toolchain.manifest).unwrap_err();
    assert_eq!(rule_of(&err), RULE_GENERATED, "{err}");
    let build = rack_project::generate_build(&Manifest::parse(tree.get("rack.toml").unwrap()).unwrap(), rack_project::Shown::default()).unwrap();
    let untested = f.submit(&tree.set("BUILD.bazel", &build), "alice", None);
    let c = f.review(&untested, &id).unwrap();
    let out = f.temp("other");
    std::fs::create_dir_all(&out).unwrap();
    let err = write_built(&f.state, &c, &report_for(&c, &f.toolchain, None), &out).unwrap_err();
    assert!(rule_of(&err) == RULE_REPORT && err.to_string().contains("a run of tests, but the can has none"), "{err}");
    let (out, rec, report) = f.build(&untested, Some(&without));
    f.upload(&rec, &f.archive_of(&out, &rec), &report);
    f.publish_build(&untested, &out).expect("a can without tests");
    // One of the two alone is no report.
    for (from, to) in [(r#""tests":{}"#, r#""tests":{"//:x_test":"PASSED"}"#), (r#""tests":{}"#, r#""test":{"eventsSha256":"0000000000000000000000000000000000000000000000000000000000000000","exitCode":0,"targets":["//:x_test"]},"tests":{}"#)] {
        let text = std::str::from_utf8(&report).unwrap();
        assert!(text.contains(from), "{text}");
        let e = ProofReport::parse(text.replacen(from, to, 1).as_bytes()).unwrap_err();
        assert!(e.to_string().contains("tests"), "{e}");
    }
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
        want_rule(f.publish_build(&rel, &out), RULE_UPLOAD);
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
    want_rule(f.publish_build(&rel, &out), RULE_MUTATION);
}

#[test]
fn test_publication_refuses_a_dependency_that_is_not_published() {
    let mut f = Fixture::new();
    let rel = f.submit_tree("tincan", "1.0.0", &[("hexbite", "1.0.0")], "alice");
    let id = f.toolchain.manifest.id.clone();
    let e = f.review(&rel, &id).expect_err("nobody published hexbite");
    assert_eq!((rule_of(&e), e.text("toolchain"), e.text("unchecked")), (RULE_DEPENDENCY.into(), None, None), "{e}");
}

// A version whose dependencies are published and were checked with another toolchain than the one it names is refused, and the refusal names each that is to
// be checked with that one, also below the ones that it asks for.
#[test]
fn test_a_refusal_names_what_is_to_be_checked_with_the_toolchain_of_a_version() {
    let mut f = Fixture::new();
    for (name, deps) in [("hexbite", &[][..]), ("tincan", &[("hexbite", "1.0.0")][..])] {
        let rel = f.submit_tree(name, "1.0.0", deps, "alice");
        f.publish(&rel);
    }
    let (next, now) = (new_toolchain("0.2.0"), f.tick());
    f.state.append(rack_schema::Change::AddToolchain(next.record.clone()), now).unwrap();
    f.state.append(rack_schema::Change::AddFile(rack_schema::PlatformFile { toolchain: "0.2.0".into(), ..platform_file(rack_schema::LINUX_X86_64) }), now).unwrap();
    let earlier = std::mem::replace(&mut f.reg.toolchain, next);
    f.reg.earlier.push(earlier);
    let rel = f.submit_tree("buzztail", "1.0.0", &[("tincan", "1.0.0")], "alice");
    let e = f.review(&rel, "").expect_err("none was checked with the later toolchain");
    assert_eq!((rule_of(&e), e.text("toolchain"), e.text("unchecked")), (RULE_DEPENDENCY.into(), Some("0.2.0"), Some("hexbite@1.0.0 tincan@1.0.0")), "{e}");
}

#[test]
fn test_publication_refuses_a_yanked_toolchain() {
    let mut f = Fixture::new();
    let now = f.tick();
    set_toolchain(&mut f.reg.state, "0.1.0", Status::Yanked, "superseded", now).unwrap();
    let rel = f.submit_tree("hexbite", "1.0.0", &[], "alice");
    let id = f.toolchain.manifest.id.clone();
    want_rule(f.review(&rel, &id), RULE_TOOLCHAIN);
}

// A dependent can publishes once its dependency is active against the same toolchain, and an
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
    f.taken(&client, &first).unwrap();

    let now = f.tick();
    set_release(&mut f.reg.state, "hexbite", "1.0.0", Status::Yanked, "a bug in decode", now).unwrap();
    let second = f.snapshot();
    let cat = f.taken(&client, &second).unwrap();
    let first_env = Envelope::parse(&first).unwrap();
    assert_eq!(cat.parsed.previous_payload_sha256, Some(rack_trust::payload_hash(&first_env.payload)), "snapshot 2 does not chain to snapshot 1");
    assert_eq!(cat.use_can("hexbite", "1.0.0", Use::Fresh).map_err(|e| e.code).err(), Some(Code::Yanked), "a yanked release is resolved anew");
    let warning = cat.use_can("hexbite", "1.0.0", Use::Locked(rack_trust::Status::Active)).unwrap();
    assert!(warning.as_deref().is_some_and(|w| w.contains("a bug in decode")), "a lock made while it was active: {warning:?}");

    let now = f.tick();
    set_release(&mut f.reg.state, "hexbite", "1.0.0", Status::Revoked, "malicious", now).unwrap();
    let third = f.snapshot();
    let cat = f.taken(&client, &third).unwrap();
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

    // toolchains: yank stops installs, revoke blocks use.
    let now = f.tick();
    set_toolchain(&mut f.reg.state, "0.1.0", Status::Yanked, "superseded by 0.2.0", now).unwrap();
    let env = f.snapshot();
    let cat = f.taken(&client, &env).unwrap();
    assert_eq!(cat.use_toolchain("0.1.0", rack_schema::LINUX_X86_64, Use::Fresh).map_err(|e| e.code).err(), Some(Code::Yanked), "a yanked toolchain is installed anew");
    let now = f.tick();
    set_toolchain(&mut f.reg.state, "0.1.0", Status::Revoked, "compromised", now).unwrap();
    let env = f.snapshot();
    let cat = f.taken(&client, &env).unwrap();
    assert_eq!(cat.use_toolchain("0.1.0", rack_schema::LINUX_X86_64, Use::Locked(rack_trust::Status::Active)).map_err(|e| e.code).err(), Some(Code::Revoked), "a revoked toolchain is used");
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
    git(&f.repo, &["init", "-q", "-b", "main"]);
    git(&f.repo, &["add", "-A"]);
    git(&f.repo, &["commit", "-q", "-m", "state"]);
    let ledger = f.repo.join(STATE_DIR).join(LEDGER_DIR);
    let snapshots = f.repo.join(STATE_DIR).join(SNAPSHOTS_DIR);
    let rewrite = |p: PathBuf, old: &str, new: &str, all: bool| {
        let s = std::fs::read_to_string(&p).unwrap();
        assert!(s.contains(old), "{} has no {old}", p.display());
        std::fs::write(&p, if all { s.replace(old, new) } else { s.replacen(old, new, 1) }).unwrap();
    };
    let cases: Vec<(&str, Box<dyn Fn()>)> = vec![
        ("an event changed", Box::new(|| rewrite(ledger.join("000002.json"), "alice", "mallo", true))),
        ("an event removed", Box::new(|| std::fs::remove_file(ledger.join("000002.json")).unwrap())),
        ("the last event changed", Box::new(|| rewrite(ledger.join("000004.json"), "\"yanked\"", "\"revoked\"", false))),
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
    let other = rack_registrytest::Catalog { sequence: 1, issued: T0, previous: None, toolchains: vec![], cans: vec![], files: vec![], before: None, before_cans: None }.envelope();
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
    let toolchain = new_toolchain("0.1.0");
    let mut l = Ledger::default().apply(&rack_schema::Change::AddToolchain(toolchain.record.clone())).unwrap();
    let publish = |l: &Ledger, i: usize| {
        let r = CanRecord {
            name: "bulk".into(),
            version: format!("1.0.{i}"),
            owner: "alice".into(),
            description: "bulk".into(),
            homepage: "https://example.test".into(),
            license: "MIT".into(),
            dependencies: Default::default(),
            kinds: Default::default(),
            archive: rack_schema::Archive { url: "https://registry.rattlerack.test/releases/a/release/1.0.0/a.tar.gz".into(), sha256: rack_project::sha256(i.to_string().as_bytes()), size_bytes: 1 },
            source_repo: "https://github.com/alice/bulk".into(),
            source_commit: "a".repeat(40),
            source_path: ".".into(),
            reviewed: true,
            supported_toolchains: vec!["0.1.0".into()],
            proof_report_sha256_by_toolchain: [("0.1.0".to_string(), rack_project::sha256(b"r"))].into(),
            proof_report_url_by_toolchain: [("0.1.0".to_string(), "https://registry.rattlerack.test/releases/a/release/1.0.0/r.json".to_string())].into(),
            state: Status::Active,
            reason: None,
            published_at: T0,
        };
        let review = rack_schema::Review {
            name: r.name.clone(),
            version: r.version.clone(),
            submitter: "alice".into(),
            index_commit: "1111111111111111111111111111111111111111".into(),
            reviewer: Some("r".into()),
            recipe: None,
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

// A temporary folder is private to the user whatever the umask: rack refuses to keep state in one
// that others can write, which a umask of 0002 would make it.
#[test]
fn temporary_folders_are_private() {
    use std::os::unix::fs::PermissionsExt;
    let home = rack_registrytest::Home::new("publish-private");
    let dir = crate::publication::make_temp_dir(home.path(), "private-").unwrap();
    assert_eq!(std::fs::metadata(&dir).unwrap().permissions().mode() & 0o777, 0o700);
}

// A later toolchain that bundles a module called what a can is changes nothing for the can; one whose
// Rattle library has a crate of that name is not added, since the can could not be built with it.
#[test]
fn test_a_published_can_keeps_its_name() {
    let mut f = Fixture::new();
    let rel = f.submit_tree("hexbite", "1.0.0", &[], "alice");
    f.publish(&rel);
    f.reopen();
    f.reg.toolchain.names.modules.insert("hexbite".into());
    let rel = f.submit_tree("hexbite", "1.1.0", &[], "alice");
    f.publish(&rel);
    f.reopen();

    let mut add = |id: &str, crate_name: &str| {
        let mut toolchain = rack_registrytest::SyntheticToolchain::new(id);
        toolchain.entries.insert(format!("rattle/library/{crate_name}/src/lib.rt"), rack_registrytest::Entry::file(""));
        let archive = toolchain.archive();
        let now = f.tick();
        let record = rack_registrytest::record(&toolchain.manifest, &archive, Status::Active, now);
        f.server.put(&record.archive.url, archive);
        let uploads = Uploads { policy: f.server.policies().3, scratch: f.reg.home.path().to_path_buf(), cancel: &f.cancel };
        add_toolchain(&mut f.reg.state, record, &uploads, now)
    };
    let err = add("0.2.0", "hexbite").unwrap_err();
    assert!(rule_of(&err) == RULE_NAME && err.to_string().contains("a crate hexbite, which is a published can"), "{err}");
    add("0.2.0", "json").expect("a toolchain whose crates no can is named like");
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

pub(crate) fn platform_file(platform: &str) -> rack_schema::PlatformFile {
    rack_schema::PlatformFile {
        toolchain: "0.1.0".into(),
        platform: platform.into(),
        archive: rack_schema::Archive { url: format!("https://github.com/rattlerack/rattle/releases/download/toolchain-0.1.0/{platform}.tar.gz"), sha256: "a".repeat(64), size_bytes: 1000 },
        compiler_sha256: "b".repeat(64),
        upstream_inputs_sha256: "c".repeat(64),
        proof_report_sha256: "d".repeat(64),
        created_at: T0,
        status: Status::Active,
        notes: String::new(),
    }
}

// The platform list has records of its own: the catalog says the same with them and without, so that a client which
// knows no list goes on. The registry's first list may stand beside any snapshot, and every later snapshot has one.
#[test]
fn test_a_platform_list_stands_beside_each_catalog() {
    let mut f = Fixture::new();
    f.sign_next(false);
    let client = f.client();
    let records = |f: &Fixture| { let p = &f.state.latest().unwrap().parsed; (p.toolchains.clone(), p.cans.clone(), p.owners.clone()) };
    let before = records(&f);
    let now = f.tick();
    f.state.append(rack_schema::Change::AddFile(platform_file(rack_schema::MACOS_ARM64)), now).unwrap();
    let second = f.snapshot();
    assert_eq!(records(&f), before, "the platform list's records changed the catalog's");
    // As a rack that knows no platform list takes it, by its catalog alone; and as one that knows it does.
    let (alone, _) = rack_trust::examine(&f.state.root(), &second).unwrap();
    assert_eq!(rack_trust::decide(None, &alone, f.now.unix()), rack_trust::Verdict::Accept);
    let cat = f.taken(&client, &second).expect("the first catalog with a list");
    assert_eq!(cat.toolchain_file("0.1.0", rack_schema::MACOS_ARM64).unwrap(), &platform_file(rack_schema::MACOS_ARM64));
    let list = |f: &Fixture| f.state.latest().unwrap().platforms.clone().unwrap().0;
    assert_eq!((list(&f).sequence, list(&f).files.len(), list(&f).previous_payload_sha256), (2, 2, None));

    let now = f.tick();
    let revoke = rack_schema::Change::SetFile { toolchain: "0.1.0".into(), platform: rack_schema::MACOS_ARM64.into(), status: Status::Revoked, reason: "a defect".into() };
    f.state.append(revoke, now).unwrap();
    f.snapshot();
    assert_eq!((records(&f), list(&f).file("0.1.0", rack_schema::MACOS_ARM64).unwrap().status), (before, Status::Revoked));
    assert_eq!(list(&f).previous_payload_sha256, Some(f.state.snapshots[1].platforms.as_ref().unwrap().1.payload_hash.clone()));

    // What a stopped or a wrong signing leaves is refused when the registry is next opened.
    let (third, second) = (f.list_path(3), std::fs::read(f.list_path(2)).unwrap());
    let kept = std::fs::read(&third).unwrap();
    std::fs::remove_file(&third).unwrap();
    want(State::open(&f.repo), "has no platform list beside it");
    std::fs::write(&third, second).unwrap();
    want(State::open(&f.repo), "it was made with another catalog than the one served beside it");
    std::fs::write(&third, kept).unwrap();
    std::fs::copy(&third, f.list_path(4)).unwrap();
    want(State::open(&f.repo), "stands beside no signed snapshot");
}

#[track_caller]
fn want(r: rack_failure::Result<State>, why: &str) {
    let e = r.expect_err(why);
    assert!(e.code == Code::Integrity && e.to_string().contains(why), "{e}");
}

// A client takes any platform's name, so a mistyped one is refused here, before it is signed.
#[test]
fn test_the_registry_refuses_what_no_client_can() {
    let mut f = Fixture::new();
    let now = f.tick();
    let mut add = |change: rack_schema::Change| f.state.append(change, now);
    let file = |edit: fn(&mut rack_schema::PlatformFile)| { let mut p = platform_file(rack_schema::MACOS_ARM64); edit(&mut p); rack_schema::Change::AddFile(p) };
    add(file(|_| ())).unwrap();
    for (what, change, why) in [
        ("a mistyped platform", file(|p| p.platform = "macos-arm46".into()), PlatformRefusal::PlatformUnknown),
        ("a toolchain that the catalog lacks", file(|p| p.toolchain = "9.9.9".into()), PlatformRefusal::ToolchainUnknown),
        ("a second file", file(|_| ()), PlatformRefusal::FileExists),
        ("a new file that is yanked", file(|p| { p.platform = "linux-x86_64".into(); p.status = Status::Yanked }), PlatformRefusal::FileNotActive),
        ("the status of a file that is not there", rack_schema::Change::SetFile { toolchain: "0.1.0".into(), platform: "linux-x86_64".into(), status: Status::Yanked, reason: "why".into() }, PlatformRefusal::FileUnknown),
    ] {
        let e = add(change).expect_err(what);
        assert!(e.code == Code::Policy && e.to_string().contains(&why.to_string()), "{what}: {e}");
    }
}

// No catalog is made or signed while an active toolchain has no file for Linux: a client would find it out for nobody. The refusal
// names the toolchain and what adds the file. One that is withdrawn needs none.
#[test]
fn test_an_active_toolchain_has_its_file_for_linux() {
    let mut f = Fixture::new();
    let first = f.snapshot();
    let now = f.tick();
    let archive = f.toolchain.manifest.clone();
    let mut second = rack_registrytest::record(&archive, b"another archive", Status::Active, now);
    second.id = "0.2.0".into();
    second.toolchain_module_version = "0.2.0".into();
    f.state.append(rack_schema::Change::AddToolchain(second), now).unwrap();
    let out = f.temp("lacking");
    let err = make_snapshot(&f.state, 2, now, &out).unwrap_err();
    assert_eq!(rule_of(&err), RULE_TOOLCHAIN, "{err}");
    assert!(err.to_string().contains("toolchain 0.2.0") && err.to_string().contains("linux-x86_64") && err.to_string().contains("rack registry add-platform"), "{err}");
    assert!(!out.exists(), "a refused snapshot wrote its files");

    // Nor is such a list signed, whoever made it.
    let payload = rack_schema::canonical(&f.state.ledger.payload(&f.state.config.registry_id, 2, now, Some(rack_trust::payload_hash(&Envelope::parse(&first).unwrap().payload))).value()).unwrap();
    let catalog = sign(&payload, &f.key, Some(&first), ReviewPolicy::Required, now).unwrap();
    let before = std::fs::read(f.list_path(1)).unwrap();
    let list = f.state.ledger.platforms(&f.state.config.registry_id, 2, rack_trust::payload_hash(&payload), Some(rack_trust::payload_hash(&Envelope::parse(&before).unwrap().payload)));
    let err = sign_platforms(&rack_schema::canonical(&list.value()).unwrap(), &f.key, &catalog, Some(&before)).unwrap_err();
    assert_eq!(rule_of(&err), RULE_TOOLCHAIN, "{err}");

    set_toolchain(&mut f.reg.state, "0.2.0", Status::Revoked, "never out", now).unwrap();
    f.snapshot();
}

// A platform's file is added only when its public address serves the archive that its record describes in each particular, and
// Linux's only when it is the catalog's own.
#[test]
fn test_a_platforms_file_is_the_one_its_record_describes() {
    let mut f = Fixture::new();
    let toolchain = rack_registrytest::SyntheticToolchain::new("0.2.0");
    let (archive, now) = (toolchain.archive(), f.tick());
    let record = rack_registrytest::record(&toolchain.manifest, &archive, Status::Active, now);
    f.server.put(&record.archive.url, archive.clone());
    let policies = f.server.policies();
    let scratch = f.temp("scratch");
    std::fs::create_dir_all(&scratch).unwrap();
    let from = |policy| Uploads { policy, scratch: scratch.clone(), cancel: &f.cancel };
    add_toolchain(&mut f.reg.state, record, &from(policies.3.clone()), now).unwrap();

    let github = policies.2.clone();
    let linux = rack_registrytest::platform_record(&toolchain.manifest, &archive, rack_schema::LINUX_X86_64, now);
    let state = &mut f.reg.state;
    let mut refuse = |what: &str, file: rack_schema::PlatformFile, why: &str| {
        let e = add_platform_file(state, file, &from(github.clone()), now).expect_err(what);
        assert!(rule_of(&e) == RULE_UPLOAD && e.to_string().contains(why), "{what}: {e}");
    };
    refuse("a file that is not uploaded", linux.clone(), "is not the one its record describes");
    f.server.put(&linux.archive.url, archive.clone());
    let changed = |edit: fn(&mut rack_schema::PlatformFile)| { let mut file = linux.clone(); edit(&mut file); file };
    refuse("another size", changed(|r| r.archive.size_bytes += 1), "is not the one its record describes");
    refuse("another compiler", changed(|r| r.compiler_sha256 = "0".repeat(64)), "the compiler of toolchain 0.2.0 for linux-x86_64 is");
    let mac = rack_registrytest::platform_record(&toolchain.manifest, &archive, rack_schema::MACOS_ARM64, now);
    f.server.put(&mac.archive.url, archive.clone());
    refuse("Linux's toolchain for a Mac", mac, "the target of toolchain 0.2.0 for macos-arm64 is linux-x86_64-avx2");
    refuse("other bundled inputs", changed(|r| r.upstream_inputs_sha256 = "0".repeat(64)), "the set of bundled inputs of toolchain 0.2.0");
    refuse("another proof report", changed(|r| r.proof_report_sha256 = "0".repeat(64)), "the proof report of toolchain 0.2.0");
    refuse("for Linux, another archive than the catalog's", changed(|r| r.archive.sha256 = "0".repeat(64)), "the archive that the catalog lists of toolchain 0.2.0");
    assert!(std::fs::read_dir(&scratch).unwrap().next().is_none(), "a refused file was left behind");

    let e = add_platform_file(&mut f.reg.state, linux.clone(), &from(policies.3.clone()), now).expect_err("from a host that is not GitHub's");
    assert!(e.to_string().contains("is not the one its record describes") && f.server.hits(&linux.archive.url) > 0, "{e}");
    add_platform_file(&mut f.reg.state, linux.clone(), &from(github), now).unwrap();
    f.reopen();
    assert_eq!(f.state.ledger.files, [linux]);
}

// A can whose tests need cans of their own waits for them as for any other, is checked with them, and its record names none of them.
#[test]
fn test_a_can_with_cans_of_its_tests() {
    let mut f = Fixture::new();
    let id = f.toolchain.manifest.id.clone();
    let mut m = rack_schema::Manifest::parse(lib_tree(&f.toolchain.manifest, "tincan", "1.0.0", &[]).get(rack_project::MANIFEST_FILE).unwrap()).unwrap();
    m.test_dependencies = deps(&[("hexbite", "1.0.0")]);
    let tree = lib_tree(&f.toolchain.manifest, "tincan", "1.0.0", &[])
        .set(rack_project::MANIFEST_FILE, m.text().as_bytes())
        .set(rack_project::MODULE_FILE, &rack_project::generate_module(&m, &f.toolchain.manifest).unwrap())
        .set(rack_project::BUILD_FILE, &rack_project::generate_build(&m, rack_project::Shown { tests: true, ..rack_project::Shown::default() }).unwrap());
    let rel = f.submit(&tree, "bob", None);
    want_rule(f.review(&rel, &id), RULE_DEPENDENCY);
    let first = f.submit_tree("hexbite", "1.0.0", &[], "alice");
    f.publish(&first);
    f.reopen();
    // A toolchain that cannot leave the tests out would have every user of the can fetch and prove them.
    f.toolchain.names.can_leave_tests_out = false;
    want_rule(f.review(&rel, &id), RULE_TOOLCHAIN);
    f.toolchain.names.can_leave_tests_out = true;
    let c = f.review(&rel, &id).unwrap();
    let read = f.state.discover(&c.can.manifest, &id, f.now).unwrap();
    assert_eq!(read.iter().map(|r| r.record.name.as_str()).collect::<Vec<_>>(), ["hexbite"], "what its check reads");
    assert!(f.publish(&rel).dependencies.is_empty());
    let envelope = f.snapshot();
    let client = f.client();
    let taken = f.taken(&client, &envelope).unwrap();
    assert!(taken.parsed.cans.iter().find(|r| r.name == "tincan").unwrap().dependencies.is_empty());
}

/// The library under another licence than the first six.
fn under_gpl(f: &Fixture, name: &str, deps: &[(&str, &str)]) -> Tree {
    let tree = lib_tree(&f.toolchain.manifest, name, "1.0.0", deps);
    let mut m = Manifest::parse(tree.get(rack_project::MANIFEST_FILE).unwrap()).unwrap();
    m.license = Some("GPL-3.0-or-later".into());
    tree.set(rack_project::MANIFEST_FILE, m.text().as_bytes())
}

// A can that an older rack could not take is in the list beside the catalog, and so is one that needs it. The catalog that such
// a rack reads has neither, and holds all that its cans ask for; a newer rack reads both as one.
#[test]
fn test_a_can_under_another_licence_stands_beside_the_catalog() {
    let mut f = Fixture::new();
    for (tree, owner) in [
        (lib_tree(&f.toolchain.manifest, "buzztail", "1.0.0", &[]), "bob"),
        (under_gpl(&f, "gnu", &[("buzztail", "1.0.0")]), "alice"),
        (lib_tree(&f.toolchain.manifest, "hexbite", "1.0.0", &[("gnu", "1.0.0")]), "alice"),
        (lib_tree(&f.toolchain.manifest, "tincan", "1.0.0", &[("buzztail", "1.0.0")]), "bob"),
    ] {
        let s = f.submit(&tree, owner, None);
        f.publish(&s);
        f.reopen();
    }
    let client = f.client();
    let envelope = f.snapshot();
    // What older racks parse, whose reading of the licence is this one's of the catalog.
    let old = rack_schema::Payload::parse(&Envelope::parse(&envelope).unwrap().payload).unwrap();
    assert_eq!(old.cans.iter().map(|r| r.name.as_str()).collect::<Vec<_>>(), ["buzztail", "tincan"]);
    assert_eq!(old.owners.keys().collect::<Vec<_>>(), ["buzztail", "tincan"]);
    let taken = f.taken(&client, &envelope).unwrap();
    let mut names: Vec<_> = taken.parsed.cans.iter().map(|r| (r.name.as_str(), r.license.as_str())).collect();
    names.sort();
    assert_eq!(names, [("buzztail", "Apache-2.0"), ("gnu", "GPL-3.0-or-later"), ("hexbite", "Apache-2.0"), ("tincan", "Apache-2.0")]);
    assert_eq!(taken.parsed.owners["gnu"], "alice");

    // Its withdrawal reaches the client through the list, which cannot be left out or be another's.
    let now = f.now;
    set_release(&mut f.state, "gnu", "1.0.0", rack_schema::Status::Revoked, "stolen key", now).unwrap();
    let next = f.snapshot();
    let platforms = std::fs::read(f.list_path(2)).unwrap();
    for cans in [std::fs::read(f.cans_path(1)).unwrap(), platforms.clone(), vec![]] {
        let e = client.accept(&next, Some(rack_trust::Lists { platforms: &platforms, cans: &cans }), f.now).unwrap_err();
        assert_eq!(e.code, Code::Integrity, "{e}");
        assert_eq!(client.current().unwrap().parsed.sequence, 1);
    }
    let taken = f.taken(&client, &next).unwrap();
    assert_eq!(taken.use_can("gnu", "1.0.0", rack_trust::Use::Fresh).unwrap_err().code, Code::Revoked);
}

// A registry from before the list signs its first beside any snapshot, and one for each after it.
#[test]
fn test_the_first_list_of_cans_follows_a_catalog_without_one() {
    let mut f = Fixture::new();
    let s = f.submit_tree("buzztail", "1.0.0", &[], "bob");
    f.publish(&s);
    f.reopen();
    f.sign_with(1);
    f.sign_with(2);
    let latest = f.state.latest().unwrap();
    assert_eq!(latest.cans.as_ref().unwrap().0.previous_payload_sha256, None);
    f.sign_with(2);
    assert!(f.state.latest().unwrap().cans.as_ref().unwrap().0.previous_payload_sha256.is_some());
    std::fs::remove_file(f.cans_path(3)).unwrap();
    let e = State::open(&f.repo).unwrap_err();
    assert!(e.to_string().contains("3.json has no list of cans beside it"), "{e}");
}
