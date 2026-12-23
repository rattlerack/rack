//! The publication documents (specification sections 8.4 and 8.5), the registry's identity, and
//! the proof report.

use std::collections::BTreeMap;

use crate::base64;
use crate::documents::{LICENSES, LockedCan, MAX_LOCKED_CANS, MAX_CAN_ARCHIVE, decode_base64, parse_document};
use crate::encode::{m, nullable, string_map, strings};
use crate::fields::*;
use crate::json::Value;
use crate::time::{Time, format_time};
use crate::Error;

/// Limits on the publication documents (specification section 8.4).
pub const MAX_SUBMISSION_BYTES: usize = 1 << 20;
pub const MAX_REVIEW_BYTES: usize = 16 << 10;
pub const MAX_REGISTRY_CONFIG_BYTES: usize = 16 << 10;
pub const MAX_PROOF_REPORT_BYTES: usize = 1 << 20;
pub const MAX_CAN_FILES: usize = 2000;
pub const MAX_DESCRIPTION: usize = 256;
/// The most characters of the approval a review without a reviewer rests on.
pub const MAX_APPROVAL_CHARACTERS: usize = 1024;

/// The size of an Ed25519 public key.
pub const PUBLIC_KEY_SIZE: usize = 32;

// --- 8.4 submission.json ----------------------------------------------------------------

/// What publishing needs of a library's manifest, as its submission.json repeats it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AuthorMetadata {
    pub description: String,
    pub homepage: String,
    pub license: String,
}

impl AuthorMetadata {
    fn read(o: &mut Object) -> Result<AuthorMetadata, Error> {
        Ok(AuthorMetadata {
            description: o.string("description", &bounded_text(1, MAX_DESCRIPTION))?,
            homepage: o.string("homepage", &check_https_url)?,
            license: o.string("license", &one_of(LICENSES))?,
        })
    }

    /// The metadata as a JSON value.
    pub fn value(&self) -> Value {
        Value::obj(vec![
            m("schema", Value::int(1)),
            m("description", Value::str(&self.description)),
            m("homepage", Value::str(&self.homepage)),
            m("license", Value::str(&self.license)),
        ])
    }
}

/// A library's submission.json: what `rack can prepare` made and the author submits for
/// review with the library's source.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Submission {
    pub name: String,
    pub version: String,
    pub archive_sha256: String,
    pub size_bytes: i64,
    pub sdk_id: String,
    pub manifest_sha256: String,
    pub lock_sha256: String,
    pub author_metadata: AuthorMetadata,
    pub source_file_hashes: BTreeMap<String, String>,
}

impl Submission {
    /// Reads and validates submission.json.
    pub fn parse(data: &[u8]) -> Result<Submission, Error> {
        let v = parse_document(data, MAX_SUBMISSION_BYTES)?;
        let mut o = as_object(&v, "")?;
        o.schema_version()?;
        let name = o.string("name", &check_can_name)?;
        let version = o.string("version", &check_version)?;
        let archive_sha256 = o.string("archiveSha256", &check_digest)?;
        let size_bytes = o.integer("sizeBytes", 1, MAX_CAN_ARCHIVE)?;
        let sdk_id = o.string("sdkId", &check_version)?;
        let manifest_sha256 = o.string("manifestSha256", &check_digest)?;
        let lock_sha256 = o.string("lockSha256", &check_digest)?;
        let mut mo = o.object("authorMetadata")?;
        mo.schema_version()?;
        let author_metadata = AuthorMetadata::read(&mut mo)?;
        mo.done()?;
        let source_file_hashes = o.string_map("sourceFileHashes", Some(MAX_CAN_FILES), &check_relative_path, &check_digest)?;
        if source_file_hashes.is_empty() {
            return Err(field_error("sourceFileHashes", "must list the can's files"));
        }
        o.done()?;
        Ok(Submission { name, version, archive_sha256, size_bytes, sdk_id, manifest_sha256, lock_sha256, author_metadata, source_file_hashes })
    }

    /// The submission as a JSON value.
    pub fn value(&self) -> Value {
        Value::obj(vec![
            m("schema", Value::int(1)),
            m("name", Value::str(&self.name)),
            m("version", Value::str(&self.version)),
            m("archiveSha256", Value::str(&self.archive_sha256)),
            m("sizeBytes", Value::int(self.size_bytes)),
            m("sdkId", Value::str(&self.sdk_id)),
            m("manifestSha256", Value::str(&self.manifest_sha256)),
            m("lockSha256", Value::str(&self.lock_sha256)),
            m("authorMetadata", self.author_metadata.value()),
            m("sourceFileHashes", string_map(&self.source_file_hashes)),
        ])
    }
}

// --- 8.5 review.json --------------------------------------------------------------------

/// `^https://github\.com/LOGIN/REPO` and the rest, which `rest` checks.
fn github_url(s: &str, rest: impl Fn(&str) -> bool) -> bool {
    let Some(tail) = s.strip_prefix("https://github.com/") else {
        return false;
    };
    let Some((owner, tail)) = tail.split_once('/') else {
        return false;
    };
    if !is_login(owner) {
        return false;
    }
    let (repo, rest_part) = match tail.find('/') {
        Some(i) => (&tail[..i], &tail[i..]),
        None => (tail, ""),
    };
    is_repo_name(repo) && rest(rest_part)
}

/// `^https://github\.com/LOGIN/[A-Za-z0-9._-]{1,100}/pull/[1-9][0-9]{0,9}$`
fn check_pull_request(s: &str, path: &str) -> Result<(), Error> {
    let ok = github_url(s, |rest| {
        rest.strip_prefix("/pull/").is_some_and(|n| {
            let b = n.as_bytes();
            !b.is_empty() && b.len() <= 10 && (b'1'..=b'9').contains(&b[0]) && b.iter().all(u8::is_ascii_digit)
        })
    });
    if ok { Ok(()) } else { Err(field_error(path, format!("{s:?} is not a GitHub pull request URL (https://github.com/OWNER/REPO/pull/N)"))) }
}

/// `^https://github\.com/LOGIN/[A-Za-z0-9._-]{1,100}$`
fn check_repo(s: &str, path: &str) -> Result<(), Error> {
    if github_url(s, str::is_empty) {
        Ok(())
    } else {
        Err(field_error(path, format!("{s:?} is not a GitHub repository URL (https://github.com/OWNER/REPO)")))
    }
}

/// An HTTPS URL with no port, query or slash at its end: a release registry's anchor.
fn check_anchor(s: &str, path: &str) -> Result<(), Error> {
    let u = parse_https_url(s).map_err(|e| field_error(path, e))?;
    if u.host != u.hostname() || !u.raw_query.is_empty() || u.force_query || s.ends_with('/') {
        return Err(field_error(path, format!("{s:?} is not a release registry's anchor: an HTTPS URL with no port, query or slash at its end")));
    }
    Ok(())
}

/// The maintainer's record of a submission's review (sections 8.4, 8.5 and S06): who submitted
/// it in which pull request, the maintainer who approved its licence and ownership, and the
/// separate reviewer of its source. A registry whose review is optional also takes one that
/// nobody else reviewed, which gives instead the approval it is published on.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Review {
    pub name: String,
    pub version: String,
    pub submitter: String,
    pub pull_request: String,
    pub maintainer: String,
    /// Someone other than the maintainer and the submitter, or none when nobody else reviewed it.
    pub reviewer: Option<String>,
    /// The maintainer's own words that approve publishing it, with their date: given exactly when
    /// there is no reviewer.
    pub approval: Option<String>,
}

impl Review {
    /// Reads and validates review.json.
    pub fn parse(data: &[u8]) -> Result<Review, Error> {
        let v = parse_document(data, MAX_REVIEW_BYTES)?;
        let mut o = as_object(&v, "")?;
        o.schema_version()?;
        let r = Review::read(&mut o)?;
        o.done()?;
        Ok(r)
    }

    pub(crate) fn read(o: &mut Object) -> Result<Review, Error> {
        let name = o.string("name", &check_can_name)?;
        let version = o.string("version", &check_version)?;
        let submitter = o.string("submitter", &check_login)?;
        let pull_request = o.string("pullRequest", &check_pull_request)?;
        let maintainer = o.string("maintainer", &check_login)?;
        let reviewer = o.nullable_string("reviewer", &check_login)?;
        let Some(reviewer) = reviewer else {
            let approval = o.string("approval", &bounded_text(1, MAX_APPROVAL_CHARACTERS))?;
            return Ok(Review { name, version, submitter, pull_request, maintainer, reviewer: None, approval: Some(approval) });
        };
        // Logins are ASCII, so case folding them is ASCII's.
        if maintainer.eq_ignore_ascii_case(&reviewer) {
            return Err(field_error(&join(&o.path, "reviewer"), format!("must be someone other than the maintainer {maintainer:?}")));
        }
        // The separate review is never the author's own. A maintainer may submit a library of
        // their own: someone else then reviews it.
        if submitter.eq_ignore_ascii_case(&reviewer) {
            return Err(field_error(&join(&o.path, "reviewer"), format!("must be someone other than the submitter {submitter:?}")));
        }
        Ok(Review { name, version, submitter, pull_request, maintainer, reviewer: Some(reviewer), approval: None })
    }

    /// The review as a JSON value.
    pub fn value(&self) -> Value {
        let mut members = vec![
            m("schema", Value::int(1)),
            m("name", Value::str(&self.name)),
            m("version", Value::str(&self.version)),
            m("submitter", Value::str(&self.submitter)),
            m("pullRequest", Value::str(&self.pull_request)),
            m("maintainer", Value::str(&self.maintainer)),
            m("reviewer", nullable(&self.reviewer)),
        ];
        if let Some(approval) = &self.approval {
            members.push(m("approval", Value::str(approval)));
        }
        Value::obj(members)
    }
}

// --- release/catalog-state/registry.json ------------------------------------------------

/// Whether a registry asks for a review of each release by someone other than its author and the
/// maintainer. A rack's trust root says it of the registry that rack trusts.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReviewPolicy {
    /// Every release has one.
    Required,
    /// A release may lack one, and its record then says that it is not reviewed.
    Optional,
}

impl ReviewPolicy {
    /// The policy a name gives, `required` or `optional`.
    pub fn of(s: &str) -> Option<ReviewPolicy> {
        match s {
            "required" => Some(ReviewPolicy::Required),
            "optional" => Some(ReviewPolicy::Optional),
            _ => None,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            ReviewPolicy::Required => "required",
            ReviewPolicy::Optional => "optional",
        }
    }
}

/// The registry's identity in its catalog state: its id, the origin that serves its catalog,
/// the public key its catalogs are signed with, the release registry that publishes its SDKs and
/// cans, whether it asks for a second person's review, and the GitHub repository of its reviewed
/// sources.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RegistryConfig {
    pub registry_id: String,
    pub origin: String,
    pub public_key: [u8; PUBLIC_KEY_SIZE],
    /// The release registry's anchor, with no slash at its end.
    pub release_registry: String,
    pub review: ReviewPolicy,
    pub source_repo: String,
}

impl RegistryConfig {
    /// Reads and validates registry.json.
    pub fn parse(data: &[u8]) -> Result<RegistryConfig, Error> {
        let v = parse_document(data, MAX_REGISTRY_CONFIG_BYTES)?;
        let mut o = as_object(&v, "")?;
        o.schema_version()?;
        let registry_id = o.string("registryId", &check_uuid)?;
        let origin = o.string("origin", &check_https_url)?;
        let u = parse_https_url(&origin).expect("checked");
        if !u.raw_query.is_empty() || (!u.path.is_empty() && u.path != "/") {
            return Err(field_error("origin", format!("{origin:?} must be an origin, with no path or query")));
        }
        let key = o.string("publicKey", &any)?;
        let raw = decode_base64(&key, "publicKey", PUBLIC_KEY_SIZE)?;
        let public_key: [u8; PUBLIC_KEY_SIZE] = raw.as_slice().try_into().map_err(|_| {
            field_error("publicKey", format!("decodes to {} bytes, not the {PUBLIC_KEY_SIZE} of an Ed25519 public key", raw.len()))
        })?;
        let release_registry = o.string("releaseRegistry", &check_anchor)?;
        let review = ReviewPolicy::of(&o.string("review", &one_of(&["required", "optional"]))?).expect("checked");
        let source_repo = o.string("sourceRepo", &check_repo)?;
        o.done()?;
        Ok(RegistryConfig { registry_id, origin, public_key, release_registry, review, source_repo })
    }

    /// The configuration as a JSON value.
    pub fn value(&self) -> Value {
        Value::obj(vec![
            m("schema", Value::int(1)),
            m("registryId", Value::str(&self.registry_id)),
            m("origin", Value::str(&self.origin)),
            m("publicKey", Value::str(base64::encode(&self.public_key))),
            m("releaseRegistry", Value::str(&self.release_registry)),
            m("review", Value::str(self.review.as_str())),
            m("sourceRepo", Value::str(&self.source_repo)),
        ])
    }
}

// --- Proof report -----------------------------------------------------------------------

/// The evidence of one release's checked build against one SDK (sections 7.3 and S06): what
/// was built, from which reviewed source, with which SDK and dependency graph, and what the
/// build and its tests found. rack writes it; nothing an author submits is in it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProofReport {
    pub name: String,
    pub version: String,
    pub archive_sha256: String,
    pub source_commit: String,
    pub source_path: String,
    pub sdk: ProofReportSdk,
    pub graph: Vec<LockedCan>,
    pub build: ProofReportStep,
    pub test: ProofReportStep,
    pub tests: BTreeMap<String, String>,
    pub assumptions: String,
    pub checked_at: Time,
}

/// The SDK a release was checked with.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProofReportSdk {
    pub id: String,
    pub archive_sha256: String,
    pub compiler_sha256: String,
    pub proof_report_sha256: String,
}

/// One Bazel command of the check: its targets, how it ended, and the digest of its build event
/// log.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProofReportStep {
    pub targets: Vec<String>,
    pub exit_code: i64,
    pub events_sha256: String,
}

/// The trust statement every proof report carries.
pub const PROOF_TRUST_STATEMENT: &str = "Every proof of this release and its dependencies was checked by the Rattle research toolchain of the SDK named here, under the trust assumptions of that SDK's proof trust report. This is not a production-safety guarantee, and Rattle has not been externally audited.";

impl ProofReportStep {
    fn read(v: &Value, path: &str) -> Result<ProofReportStep, Error> {
        let mut o = as_object(v, path)?;
        let (targets, targets_path) = o.array("targets", 16)?;
        if targets.is_empty() {
            return Err(field_error(&targets_path, "must name at least one target"));
        }
        let mut labels = Vec::new();
        for (i, t) in targets.iter().enumerate() {
            labels.push(as_string(t, &index(&targets_path, i), &bounded_text(1, 256))?);
        }
        let exit_code = o.integer("exitCode", 0, 0)?;
        let events_sha256 = o.string("eventsSha256", &check_digest)?;
        o.done()?;
        Ok(ProofReportStep { targets: labels, exit_code, events_sha256 })
    }

    fn value(&self) -> Value {
        Value::obj(vec![
            m("targets", strings(&self.targets)),
            m("exitCode", Value::int(self.exit_code)),
            m("eventsSha256", Value::str(&self.events_sha256)),
        ])
    }
}

impl ProofReport {
    /// Reads and validates a proof report. A report records a check that passed: its commands'
    /// exit codes are 0 and every test passed.
    pub fn parse(data: &[u8]) -> Result<ProofReport, Error> {
        let v = parse_document(data, MAX_PROOF_REPORT_BYTES)?;
        let mut o = as_object(&v, "")?;
        o.schema_version()?;
        let name = o.string("name", &check_can_name)?;
        let version = o.string("version", &check_version)?;
        let archive_sha256 = o.string("archiveSha256", &check_digest)?;
        let source_commit = o.string("sourceCommit", &check_commit)?;
        let source_path = o.string("sourcePath", &check_relative_path)?;
        let mut so = o.object("sdk")?;
        let sdk = ProofReportSdk {
            id: so.string("id", &check_version)?,
            archive_sha256: so.string("archiveSha256", &check_digest)?,
            compiler_sha256: so.string("compilerSha256", &check_digest)?,
            proof_report_sha256: so.string("proofReportSha256", &check_digest)?,
        };
        so.done()?;
        let (graph, graph_path) = o.array("graph", MAX_LOCKED_CANS)?;
        let graph = LockedCan::read_list(graph, &graph_path)?;
        let (v, path) = o.field("build")?;
        let build = ProofReportStep::read(v, &path)?;
        let (v, path) = o.field("test")?;
        let test = ProofReportStep::read(v, &path)?;
        let tests = o.string_map("tests", Some(64), &bounded_text(1, 256), &one_of(&["PASSED"]))?;
        if tests.is_empty() {
            return Err(field_error("tests", "must record the release's tests"));
        }
        let assumptions = o.string("assumptions", &one_of(&[PROOF_TRUST_STATEMENT]))?;
        let checked_at = o.time("checkedAt")?;
        o.done()?;
        Ok(ProofReport { name, version, archive_sha256, source_commit, source_path, sdk, graph, build, test, tests, assumptions, checked_at })
    }

    /// The report as a JSON value.
    pub fn value(&self) -> Value {
        Value::obj(vec![
            m("schema", Value::int(1)),
            m("name", Value::str(&self.name)),
            m("version", Value::str(&self.version)),
            m("archiveSha256", Value::str(&self.archive_sha256)),
            m("sourceCommit", Value::str(&self.source_commit)),
            m("sourcePath", Value::str(&self.source_path)),
            m(
                "sdk",
                Value::obj(vec![
                    m("id", Value::str(&self.sdk.id)),
                    m("archiveSha256", Value::str(&self.sdk.archive_sha256)),
                    m("compilerSha256", Value::str(&self.sdk.compiler_sha256)),
                    m("proofReportSha256", Value::str(&self.sdk.proof_report_sha256)),
                ]),
            ),
            m("graph", Value::arr(self.graph.iter().map(LockedCan::value).collect())),
            m("build", self.build.value()),
            m("test", self.test.value()),
            m("tests", string_map(&self.tests)),
            m("assumptions", Value::str(&self.assumptions)),
            m("checkedAt", Value::str(format_time(self.checked_at))),
        ])
    }
}

// --- Checks for other cans ----------------------------------------------------------

/// Validates a canonical MAJOR.MINOR.PATCH version, such as an SDK id given on the command
/// line.
pub fn check_version_string(s: &str) -> Result<(), Error> {
    check_version(s, "")
}

/// Validates a can's name.
pub fn check_can_name_string(s: &str) -> Result<(), Error> {
    check_can_name(s, "")
}

/// Validates a GitHub login.
pub fn check_login_string(s: &str) -> Result<(), Error> {
    check_login(s, "")
}

/// Validates the reason for a yank or revocation: 1 to 512 characters, with no control
/// characters.
pub fn check_reason(s: &str) -> Result<(), Error> {
    bounded_text(1, crate::documents::MAX_REASON_CHARACTERS)(s, "reason")
}

/// Validates an SDK record's notes.
pub fn check_notes(s: &str) -> Result<(), Error> {
    bounded_bytes(crate::documents::MAX_SDK_NOTES_BYTES)(s, "notes")
}

/// Validates the URL of a file a release registry publishes.
pub fn check_release_url_string(s: &str) -> Result<(), Error> {
    check_release_url(s, "")
}

/// Validates a reviewed relative path, such as a release's sourcePath.
pub fn check_relative_path_string(s: &str) -> Result<(), Error> {
    check_relative_path(s, "")
}

/// Orders canonical versions numerically. Both must be canonical versions.
pub fn version_less(a: &str, b: &str) -> bool {
    let parts = |v: &str| -> [u64; 3] {
        let mut out = [0; 3];
        for (o, p) in out.iter_mut().zip(v.split('.')) {
            *o = p.parse().expect("a canonical version");
        }
        out
    };
    parts(a) < parts(b)
}
