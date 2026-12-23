//! The maintainer's review of a submission (sections 8.4 and 8.5), read from the reviewed commit
//! of the registry repository.

use std::path::Path;

use rack_failure::{Code, Error, Result};
use rack_project::MANIFEST_FILE;
use rack_schema::names::SdkNames;
use rack_schema::{Archive, Change, CanRecord, Review, SdkManifest, Status, Submission, Time};

use crate::archive::{archive_name, file_hashes, pack};
use crate::policy::{Can, check_can, policy_error, RULE_MANIFEST, RULE_MUTATION, RULE_NAME, RULE_REVIEW, RULE_SDK, RULE_UNCOMMITTED};
use crate::state::{CONFIG_FILE, STATE_DIR, State};
use crate::tree::{Git, clean_path};

/// A submission's folder in the registry repository, conventionally
/// registry/submissions/NAME/VERSION: the author's submission.json and source/, and the
/// maintainer's review.json.
pub const SUBMISSION_FILE: &str = "submission.json";
pub const REVIEW_FILE: &str = "review.json";
pub const SOURCE_DIR: &str = "source";

/// The product the release registry publishes SDKs as. A can is published as a product of its
/// own name.
pub const SDK_PRODUCT: &str = "rattlerack-sdk";
/// The channel SDKs and cans are published on.
pub const CHANNEL: &str = "release";

/// The published file name of a proof report.
pub fn report_name(name: &str, version: &str, sdk: &str, digest: &str) -> String {
    format!("proof-{name}-{version}-sdk-{sdk}-{digest}.json")
}

/// The URL a release registry publishes a file of a product's version at.
pub fn asset_url(registry: &str, product: &str, version: &str, file: &str) -> String {
    format!("{registry}/{product}/{CHANNEL}/{version}/{file}")
}

/// Gives the sdk.json of an installed SDK.
pub type SdkSource<'a> = &'a dyn Fn(&str) -> Result<(SdkManifest, SdkNames)>;

/// A submission that passed review: its reviewed source, the documents that describe it, and the
/// release record it would be published as, all but its proof report.
#[derive(Debug, Clone)]
pub struct Candidate {
    /// The submission's folder, relative to the repository's root.
    pub rel: String,
    /// The reviewed commit that last changed it.
    pub commit: String,
    pub can: Can,
    /// The can's canonical archive, rebuilt from the reviewed source.
    pub archive: Vec<u8>,
    pub submission: Submission,
    pub review: Review,
    /// Whether publication adds a new version, or adds an SDK to a published one.
    pub attest: bool,
    /// The sdk.json of the SDK the release is checked against.
    pub sdk: SdkManifest,
    /// The release record, with no proof report: its state active, its one SDK the target, and
    /// publishedAt the published record's for an attestation or the review's time otherwise.
    pub record: CanRecord,
}

impl Candidate {
    /// The change publication would make, as the ledger names it.
    pub fn kind(&self) -> &'static str {
        if self.attest { rack_schema::CHANGE_ATTEST } else { rack_schema::CHANGE_PUBLISH }
    }

    /// The candidate's change with a proof report.
    pub fn change(&self, report_sha256: &str, report_url: &str) -> Change {
        let mut r = self.record.clone();
        let sdk = r.supported_sdks[0].clone();
        r.proof_report_sha256_by_sdk = [(sdk.clone(), report_sha256.to_string())].into();
        r.proof_report_url_by_sdk = [(sdk, report_url.to_string())].into();
        let review = self.review.clone();
        if self.attest { Change::Attest { release: r, review } } else { Change::Publish { release: r, review } }
    }
}

/// Reads a document of the reviewed commit.
fn read_document<T>(g: &Git, commit: &str, rel: &str, name: &str, parse: fn(&[u8]) -> std::result::Result<T, rack_schema::Error>) -> Result<T> {
    let data = g
        .read_file(commit, &format!("{rel}/{name}"))
        .map_err(|e| Error::wrap(Code::Policy, e, format!("the submission has no {name}")).with("rule", RULE_REVIEW).with("file", name))?;
    parse(&data).map_err(|e| Error::wrap(Code::Policy, e, format!("{name} is invalid")).with("rule", RULE_REVIEW).with("file", name))
}

/// Resolves a path as Go's filepath.Abs, then filepath.EvalSymlinks when it can.
fn resolved(p: &Path) -> Result<std::path::PathBuf> {
    let abs = std::path::absolute(p).map_err(|e| Error::wrap(Code::InvalidArgument, e, format!("cannot resolve {}", p.display())))?;
    let abs = std::path::PathBuf::from(clean_path(&abs.to_string_lossy()));
    Ok(std::fs::canonicalize(&abs).unwrap_or(abs))
}

/// Where a registry is kept: a git repository, and the registry's folder in it. git names a
/// commit's files from the repository's root, so every path rack takes from a commit, and every
/// one a release records, is from there too.
pub struct Place {
    /// The repository, read from its root.
    git: Git,
    /// The registry's folder from the repository's root with a slash at its end, or "" when it is
    /// the root itself.
    folder: String,
}

impl Place {
    /// Finds the repository that holds the registry `repo`. Its registry.json must be what the
    /// repository's HEAD has there: any folder below a repository is in one, and only this says
    /// that the registry is kept in it.
    pub fn of(repo: &Path) -> Result<Place> {
        let top = resolved(Path::new(&Git::new(repo).toplevel()?))?;
        let inside = resolved(repo)?;
        let outside = || Error::new(Code::InvalidArgument, format!("{} is not in the git repository {}", repo.display(), top.display()));
        let mut folder = inside.strip_prefix(&top).map_err(|_| outside())?.to_str().ok_or_else(outside)?.to_string();
        if !folder.is_empty() {
            folder.push('/');
        }
        let git = Git::new(&top);
        let config = format!("{folder}{STATE_DIR}/{CONFIG_FILE}");
        let uncommitted = |what: &str| policy_error(RULE_UNCOMMITTED, &config, format!("{config} {what} the git repository {}: a registry is kept in the repository that has it committed", top.display()));
        let committed = git.read_file("HEAD", &config).map_err(|_| uncommitted("is not committed in"))?;
        let here = std::fs::read(repo.join(STATE_DIR).join(CONFIG_FILE)).map_err(|e| Error::wrap(Code::Io, e, format!("cannot read {config}")))?;
        if here != committed {
            return Err(uncommitted("is not what is committed in"));
        }
        Ok(Place { git, folder })
    }
}

/// Names a submission folder relative to the root of the repository the registry is kept in. It
/// must be inside the registry's own folder.
pub fn submission_rel(repo: &Path, submission: &Path) -> Result<String> {
    let place = Place::of(repo)?;
    let abs_repo = resolved(repo)?;
    let abs = resolved(submission)?;
    let outside = || Error::new(Code::InvalidArgument, format!("{} is not a folder inside the registry {}", submission.display(), repo.display()));
    let rel = abs.strip_prefix(&abs_repo).map_err(|_| outside())?.to_string_lossy().into_owned();
    if rel.is_empty() || rel.starts_with("..") {
        return Err(outside());
    }
    let rel = format!("{}{rel}", place.folder);
    rack_schema::check_relative_path_string(&format!("{rel}/{SOURCE_DIR}")).map_err(|e| Error::wrap(Code::InvalidArgument, e, format!("{rel} cannot be a submission's folder")))?;
    Ok(rel)
}

impl State {
    /// An installed SDK's sdk.json, after checking that it is the ledger's SDK of that id.
    fn ledger_sdk(&self, sdks: SdkSource, id: &str) -> Result<(SdkManifest, SdkNames)> {
        let Some(record) = self.ledger.sdk(id) else {
            return Err(policy_error(RULE_SDK, "", format!("the ledger has no SDK {id}")));
        };
        let (m, names) = sdks(id)?;
        m.match_record(record).map_err(|e| Error::wrap(Code::Integrity, e, format!("the installed SDK {id} is not the ledger's")))?;
        Ok((m, names))
    }

    /// Refuses a can whose name the SDK it is checked with has for something of its own.
    fn check_name(&self, name: &str, sdk: &SdkManifest, names: &SdkNames) -> Result<()> {
        match names.clash(name, self.ledger.owner(name).is_none()) {
            Some(why) => Err(policy_error(RULE_NAME, MANIFEST_FILE, format!("{name} {why} {}: a can needs a name of its own", sdk.id))),
            None => Ok(()),
        }
    }

    /// Asks the ledger whether it would take the candidate's change with the given proof report.
    pub(crate) fn admit(&self, c: &Candidate, report_sha256: &str, report_url: &str) -> Result<()> {
        self.ledger.apply(&c.change(report_sha256, report_url)).map(|_| ())
    }
}

/// Reviews a submission against the publication policy and the ledger (sections 8.4 and 8.5):
/// the review record, the can's files, licence and generated Bazel files, that the author's
/// submission.json describes exactly the reviewed source and the archive rebuilt from it, and
/// that the ledger lets the submitter publish this version checked against the target SDK. It
/// reads only the reviewed commit, never the working tree. `rel` is the submission's folder from
/// the root of the repository the registry is kept in, inside the registry's own. The target is the SDK of the
/// can's rack.toml for a new version (an empty `target`); another one adds that SDK to a
/// published version. Each SDK must be installed and be the ledger's.
pub fn review(s: &State, rel: &str, target: &str, sdks: SdkSource, now: Time) -> Result<Candidate> {
    let Place { git: g, folder } = Place::of(&s.repo)?;
    if !rel.starts_with(&folder) {
        return Err(policy_error(RULE_REVIEW, "", format!("{rel} is not in this registry's folder, {folder}: another registry's submission is published there")));
    }
    let commit = g.last_commit(rel)?;
    let sub = read_document(&g, &commit, rel, SUBMISSION_FILE, Submission::parse)?;
    let review = read_document(&g, &commit, rel, REVIEW_FILE, Review::parse)?;
    let target = if target.is_empty() { sub.sdk_id.clone() } else { target.to_string() };
    if review.name != sub.name || review.version != sub.version {
        return Err(policy_error(
            RULE_REVIEW,
            REVIEW_FILE,
            format!("review.json reviews {}@{}, but the submission is {}@{}", review.name, review.version, sub.name, sub.version),
        ));
    }
    let (own, own_names) = s.ledger_sdk(sdks, &sub.sdk_id)?;
    let (target_sdk, target_names) = if target != sub.sdk_id { s.ledger_sdk(sdks, &target)? } else { (own.clone(), own_names.clone()) };
    let tree = g.read_tree(&commit, &format!("{rel}/{SOURCE_DIR}"))?;
    let can = check_can(&tree, &own)?;
    let m = &can.manifest;
    if m.name != sub.name || m.version != sub.version {
        return Err(policy_error(RULE_MANIFEST, MANIFEST_FILE, format!("rack.toml is {}@{}, but the submission is {}@{}", m.name, m.version, sub.name, sub.version)));
    }
    s.check_name(&m.name, &own, &own_names)?;
    s.check_name(&m.name, &target_sdk, &target_names)?;
    check_submission(&can, &sub)?;
    let archive = pack(&m.name, &m.version, &tree)?;
    let digest = rack_project::sha256(&archive);
    if digest != sub.archive_sha256 || archive.len() as i64 != sub.size_bytes {
        return Err(policy_error(
            RULE_MUTATION,
            SUBMISSION_FILE,
            format!(
                "the archive rebuilt from the reviewed source (sha256 {digest}, {} bytes) is not the one the author prepared (sha256 {}, {} bytes)",
                archive.len(),
                sub.archive_sha256,
                sub.size_bytes
            ),
        ));
    }
    let mut record = CanRecord {
        name: m.name.clone(),
        version: m.version.clone(),
        owner: review.submitter.clone(),
        description: can.metadata.description.clone(),
        homepage: can.metadata.homepage.clone(),
        license: can.metadata.license.clone(),
        dependencies: m.dependencies.clone(),
        archive: Archive {
            url: asset_url(&s.config.release_registry, &m.name, &m.version, &archive_name(&m.name, &m.version, &digest)),
            sha256: digest.clone(),
            size_bytes: archive.len() as i64,
        },
        source_commit: commit.clone(),
        source_path: format!("{rel}/{SOURCE_DIR}"),
        reviewed: review.reviewer.is_some(),
        supported_sdks: vec![target.clone()],
        proof_report_sha256_by_sdk: Default::default(),
        proof_report_url_by_sdk: Default::default(),
        state: Status::Active,
        reason: None,
        published_at: now,
    };
    let mut attest = false;
    if let Some(published) = s.ledger.release(&m.name, &m.version) {
        attest = true;
        record.published_at = published.published_at;
    }
    let c = Candidate { rel: rel.to_string(), commit, can, archive, submission: sub, review, attest, sdk: target_sdk, record };
    // Whether the ledger would take the change does not depend on the proof report, which the
    // checked build has yet to write.
    s.admit(&c, "", "")?;
    Ok(c)
}

/// Checks that the author's submission.json describes the reviewed can exactly.
fn check_submission(can: &Can, sub: &Submission) -> Result<()> {
    let hashes = file_hashes(&can.tree);
    if hashes != sub.source_file_hashes {
        for (p, h) in &hashes {
            if sub.source_file_hashes.get(p) != Some(h) {
                return Err(policy_error(RULE_MUTATION, p, format!("{p} is not the file the author prepared")));
            }
        }
        for p in sub.source_file_hashes.keys() {
            if !hashes.contains_key(p) {
                return Err(policy_error(RULE_MUTATION, p, format!("the author prepared {p}, which the reviewed source lacks")));
            }
        }
    }
    if rack_project::manifest_sha256(&can.manifest)? != sub.manifest_sha256 {
        return Err(policy_error(RULE_MUTATION, MANIFEST_FILE, "rack.toml is not the manifest the author prepared"));
    }
    if sub.author_metadata != can.metadata {
        return Err(policy_error(RULE_MUTATION, SUBMISSION_FILE, "submission.json's authorMetadata is not rack.toml's"));
    }
    Ok(())
}
