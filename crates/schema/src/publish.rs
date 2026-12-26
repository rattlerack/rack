//! The publication documents (specification sections 8.4 and 8.5), the registry's identity, and
//! the proof report.

use std::collections::BTreeMap;

use crate::base64;
use crate::documents::{Archive, LockedCan, MAX_LOCKED_CANS, decode_base64, parse_document};
use crate::encode::{m, nullable, string_map, strings};
use crate::entry::check_source_folder;
use crate::fields::*;
use crate::json::Value;
use crate::time::{Time, format_time};
use crate::Error;

/// Limits on the publication documents (specification section 8.4).
pub const MAX_REVIEW_BYTES: usize = 16 << 10;
pub const MAX_REGISTRY_CONFIG_BYTES: usize = 16 << 10;
pub const MAX_PROOF_REPORT_BYTES: usize = 1 << 20;
/// The largest archive of a release's proof results.
pub const MAX_PROOF_RESULTS_BYTES: i64 = 256 << 20;
pub const MAX_CAN_FILES: usize = 2000;
pub const MAX_DESCRIPTION: usize = 256;

/// The size of an Ed25519 public key.
pub const PUBLIC_KEY_SIZE: usize = 32;

// --- 8.4 What publishing needs of a manifest ----------------------------------------------

/// What publishing needs of a library's manifest.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AuthorMetadata {
    pub description: String,
    pub homepage: String,
    pub license: String,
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

/// `^https://github\.com/LOGIN/[A-Za-z0-9._-]{1,100}$`
pub(crate) fn check_repo(s: &str, path: &str) -> Result<(), Error> {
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

/// The record of a version's review (sections 8.4, 8.5 and S06): the owner whose it is, and the
/// commit of the index's main branch that lists it, since what is on that branch is what its
/// maintainers took; and the separate reviewer of its source. A registry whose review is optional
/// also takes one that nobody else reviewed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Review {
    pub name: String,
    pub version: String,
    pub submitter: String,
    /// The commit of the index that lists the version.
    pub index_commit: String,
    /// Someone other than the submitter, or none when nobody else reviewed it.
    pub reviewer: Option<String>,
    /// The digest of the index's recipe that packages the version, or none when its author does.
    /// The record has it only when there is one.
    pub recipe: Option<String>,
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
        let index_commit = o.string("indexCommit", &check_commit)?;
        let reviewer = o.nullable_string("reviewer", &check_login)?;
        let recipe = if o.has("recipe") { Some(o.string("recipe", &check_digest)?) } else { None };
        let Some(reviewer) = reviewer else {
            return Ok(Review { name, version, submitter, index_commit, reviewer: None, recipe });
        };
        // The separate review is never the author's own. Logins are ASCII, so case folding them is
        // ASCII's.
        if submitter.eq_ignore_ascii_case(&reviewer) {
            return Err(field_error(&join(&o.path, "reviewer"), format!("must be someone other than the submitter {submitter:?}")));
        }
        Ok(Review { name, version, submitter, index_commit, reviewer: Some(reviewer), recipe })
    }

    /// The review as a JSON value.
    pub fn value(&self) -> Value {
        let mut members = vec![
            m("schema", Value::int(1)),
            m("name", Value::str(&self.name)),
            m("version", Value::str(&self.version)),
            m("submitter", Value::str(&self.submitter)),
            m("indexCommit", Value::str(&self.index_commit)),
            m("reviewer", nullable(&self.reviewer)),
        ];
        if let Some(recipe) = &self.recipe {
            members.push(m("recipe", Value::str(recipe)));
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
/// the public key its catalogs are signed with, the release registry that publishes its toolchains and
/// cans, and whether it asks for a second person's review.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RegistryConfig {
    pub registry_id: String,
    pub origin: String,
    pub public_key: [u8; PUBLIC_KEY_SIZE],
    /// The release registry's anchor, with no slash at its end.
    pub release_registry: String,
    pub review: ReviewPolicy,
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
        o.done()?;
        Ok(RegistryConfig { registry_id, origin, public_key, release_registry, review })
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
        ])
    }
}

// --- Proof report -----------------------------------------------------------------------

/// The evidence of one release's checked build against one toolchain (sections 7.3 and S06): what
/// was built, from which reviewed source, with which toolchain and dependency graph, and what the
/// build and its tests found. rack writes it; nothing an author submits is in it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProofReport {
    pub name: String,
    pub version: String,
    pub archive_sha256: String,
    pub source_repo: String,
    pub source_commit: String,
    pub source_path: String,
    pub toolchain: ProofReportToolchain,
    pub graph: Vec<LockedCan>,
    pub build: ProofReportStep,
    /// The run of the release's tests, and how each test target ended: none, and empty, for a library
    /// without tests, of which `build` had the compiler confirm that it has none.
    pub test: Option<ProofReportStep>,
    pub tests: BTreeMap<String, String>,
    pub assumptions: String,
    pub checked_at: Time,
    /// The published archive of what each proof step of the release gave, for a build to take; none when
    /// the toolchain's rules could not record them.
    pub results: Option<Archive>,
}

/// The toolchain a release was checked with.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProofReportToolchain {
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
pub const PROOF_TRUST_STATEMENT: &str = "Every proof of this release and its dependencies was checked by the Rattle toolchain named here, under the trust assumptions of that toolchain's proof trust report. This is not a production-safety guarantee, and Rattle has not been externally audited.";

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
        let source_repo = o.string("sourceRepo", &check_repo)?;
        let source_commit = o.string("sourceCommit", &check_commit)?;
        let source_path = o.string("sourcePath", &check_source_folder)?;
        let mut so = o.object("toolchain")?;
        let toolchain = ProofReportToolchain {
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
        let test = if o.has("test") {
            let (v, path) = o.field("test")?;
            Some(ProofReportStep::read(v, &path)?)
        } else {
            None
        };
        let tests = o.string_map("tests", Some(64), &bounded_text(1, 256), &one_of(&["PASSED"]))?;
        if tests.is_empty() != test.is_none() {
            return Err(field_error("tests", if test.is_some() { "must record the release's tests" } else { "records tests, but the report has no run of them" }));
        }
        let assumptions = o.string("assumptions", &one_of(&[PROOF_TRUST_STATEMENT]))?;
        let checked_at = o.time("checkedAt")?;
        let results = if o.has("results") {
            let (v, path) = o.field("results")?;
            Some(Archive::read(v, &path, MAX_PROOF_RESULTS_BYTES)?)
        } else {
            None
        };
        o.done()?;
        Ok(ProofReport { name, version, archive_sha256, source_repo, source_commit, source_path, toolchain, graph, build, test, tests, assumptions, checked_at, results })
    }

    /// The report as a JSON value.
    pub fn value(&self) -> Value {
        let mut members = vec![
            m("schema", Value::int(1)),
            m("name", Value::str(&self.name)),
            m("version", Value::str(&self.version)),
            m("archiveSha256", Value::str(&self.archive_sha256)),
            m("sourceRepo", Value::str(&self.source_repo)),
            m("sourceCommit", Value::str(&self.source_commit)),
            m("sourcePath", Value::str(&self.source_path)),
            m(
                "toolchain",
                Value::obj(vec![
                    m("id", Value::str(&self.toolchain.id)),
                    m("archiveSha256", Value::str(&self.toolchain.archive_sha256)),
                    m("compilerSha256", Value::str(&self.toolchain.compiler_sha256)),
                    m("proofReportSha256", Value::str(&self.toolchain.proof_report_sha256)),
                ]),
            ),
            m("graph", Value::arr(self.graph.iter().map(LockedCan::value).collect())),
            m("build", self.build.value()),
            m("tests", string_map(&self.tests)),
            m("assumptions", Value::str(&self.assumptions)),
            m("checkedAt", Value::str(format_time(self.checked_at))),
        ];
        if let Some(test) = &self.test {
            members.push(m("test", test.value()));
        }
        if let Some(results) = &self.results {
            members.push(m("results", results.value()));
        }
        Value::obj(members)
    }
}

// --- Checks for other cans ----------------------------------------------------------

/// Validates a canonical MAJOR.MINOR.PATCH version, such as a toolchain id given on the command
/// line.
pub fn check_version_string(s: &str) -> Result<(), Error> {
    check_version(s, "")
}

/// Validates the address of a GitHub repository, `https://github.com/OWNER/REPO`.
pub fn check_repository_string(s: &str) -> Result<(), Error> {
    check_repo(s, "")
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

/// Validates a toolchain record's notes.
pub fn check_notes(s: &str) -> Result<(), Error> {
    bounded_bytes(crate::documents::MAX_TOOLCHAIN_NOTES_BYTES)(s, "notes")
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
