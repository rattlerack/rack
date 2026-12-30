//! The platform list of specification section 7.4: the second signed document beside the catalog. It
//! gives each toolchain's file for each platform, and the releases whose proofs passed on a platform
//! that the catalog does not speak of. It is signed in an [`Envelope`](crate::Envelope), as the catalog is.

use std::collections::BTreeSet;

use crate::canonical::canonical;
use crate::documents::{Archive, MAX_CAN_RELEASES, MAX_PAYLOAD_BYTES, MAX_TOOLCHAIN_ARCHIVE_BYTES, MAX_TOOLCHAIN_NOTES_BYTES, Status, TOOLCHAIN_TARGET, check_status};
use crate::encode::{m, nullable};
use crate::fields::*;
use crate::json::{MAX_SAFE_INTEGER, Mode, Value, parse};
use crate::time::{Time, format_time};
use crate::Error;

/// What the document says it is, so that it is never taken for a catalog, nor a catalog for it: both
/// are signed with one key.
const KIND: &str = "platforms";

/// The platform whose toolchains and proofs the catalog itself lists.
pub const LINUX_X86_64: &str = "linux-x86_64";
pub const MACOS_ARM64: &str = "macos-arm64";

/// The platforms that this rack's registry commands publish for. A client takes any well-formed name.
pub const PLATFORMS: &[&str] = &[LINUX_X86_64, MACOS_ARM64];

/// What the toolchain.json of a platform's toolchain calls its target, or `None` for a platform that this rack
/// does not know. The catalog's own records have Linux's.
pub fn toolchain_target(platform: &str) -> Option<&'static str> {
    match platform {
        LINUX_X86_64 => Some(TOOLCHAIN_TARGET),
        MACOS_ARM64 => Some(MACOS_ARM64),
        _ => None,
    }
}

/// What Rattle calls a platform, as in a crate's `#![targets("…")]`, or `None` for one that this rack does not know.
pub fn rattle_target(platform: &str) -> Option<&'static str> {
    match platform {
        LINUX_X86_64 => Some("x86_64-linux"),
        MACOS_ARM64 => Some("aarch64-macos"),
        _ => None,
    }
}

/// The most files a list may have: 1,024 toolchains for 8 platforms.
const MAX_FILES: usize = 1024 * 8;
/// The most proofs a list may have.
pub(crate) const MAX_PROOFS: usize = MAX_CAN_RELEASES * 64;

/// The hosts that a platform's files are downloaded from: GitHub sends each release's file on to the second.
pub const DOWNLOAD_HOSTS: &[&str] = &["github.com", "release-assets.githubusercontent.com"];

/// A platform's name: an operating system and a processor, such as `macos-arm64`.
pub(crate) fn check_platform(s: &str, path: &str) -> Result<(), Error> {
    let word = |w: &str, more: &str| w.starts_with(|c: char| c.is_ascii_lowercase()) && w.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || more.contains(c));
    match s.split_once('-') {
        Some((os, cpu)) if s.len() <= 64 && word(os, "") && word(cpu, "_") => Ok(()),
        _ => Err(field_error(path, format!("{s:?} is not a platform, such as {LINUX_X86_64}"))),
    }
}

/// The address of a file of a GitHub release: `https://github.com/OWNER/REPOSITORY/releases/download/TAG/FILE`.
fn check_github_file(s: &str, path: &str) -> Result<(), Error> {
    let plain = |part: &str| part.starts_with(|c: char| c.is_ascii_alphanumeric()) && part.chars().all(|c| c.is_ascii_alphanumeric() || "._-".contains(c));
    let parts: Vec<&str> = s.strip_prefix("https://github.com/").unwrap_or_default().split('/').collect();
    match parts[..] {
        [owner, repository, "releases", "download", tag, file] if s.len() <= MAX_URL_LENGTH && [owner, repository, tag, file].into_iter().all(plain) => Ok(()),
        _ => Err(field_error(path, format!("{s:?} is not the address of a file of a GitHub release"))),
    }
}

/// One toolchain's file for one platform.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PlatformFile {
    pub toolchain: String,
    pub platform: String,
    pub archive: Archive,
    pub compiler_sha256: String,
    /// The digest of its bundled Bazel inputs, which a lock names of Linux's file.
    pub upstream_inputs_sha256: String,
    pub proof_report_sha256: String,
    pub created_at: Time,
    pub status: Status,
    pub notes: String,
}

impl PlatformFile {
    pub(crate) fn read(v: &Value, path: &str) -> Result<PlatformFile, Error> {
        let mut o = as_object(v, path)?;
        let toolchain = o.string("toolchain", &check_version)?;
        let platform = o.string("platform", &check_platform)?;
        let (archive, archive_path) = o.field("archive")?;
        let archive = Archive::read_at(archive, &archive_path, MAX_TOOLCHAIN_ARCHIVE_BYTES, &check_github_file)?;
        let compiler_sha256 = o.string("compilerSha256", &check_digest)?;
        let upstream_inputs_sha256 = o.string("upstreamInputsSha256", &check_digest)?;
        let proof_report_sha256 = o.string("proofReportSha256", &check_digest)?;
        let created_at = o.time("createdAt")?;
        let status = Status::of(&o.string("status", &check_status)?);
        let notes = o.string("notes", &bounded_bytes(MAX_TOOLCHAIN_NOTES_BYTES))?;
        o.done()?;
        Ok(PlatformFile { toolchain, platform, archive, compiler_sha256, upstream_inputs_sha256, proof_report_sha256, created_at, status, notes })
    }

    /// Reads and validates one record, as a release's build writes it for the ledger.
    pub fn parse(data: &[u8]) -> Result<PlatformFile, Error> {
        PlatformFile::read(&parse(data, Mode::Strict, crate::ledger::MAX_LEDGER_EVENT_BYTES)?, "")
    }

    /// The record as a JSON value.
    pub fn value(&self) -> Value {
        Value::obj(vec![
            m("toolchain", Value::str(&self.toolchain)),
            m("platform", Value::str(&self.platform)),
            m("archive", self.archive.value()),
            m("compilerSha256", Value::str(&self.compiler_sha256)),
            m("upstreamInputsSha256", Value::str(&self.upstream_inputs_sha256)),
            m("proofReportSha256", Value::str(&self.proof_report_sha256)),
            m("createdAt", Value::str(format_time(self.created_at))),
            m("status", Value::str(self.status.as_str())),
            m("notes", Value::str(&self.notes)),
        ])
    }
}

/// That a release's proofs passed with a toolchain on a platform, and the report that says so.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PlatformProof {
    pub name: String,
    pub version: String,
    pub toolchain: String,
    pub platform: String,
    pub report_sha256: String,
    pub report_url: String,
}

impl PlatformProof {
    pub(crate) fn read(v: &Value, path: &str) -> Result<PlatformProof, Error> {
        let mut o = as_object(v, path)?;
        let name = o.string("name", &check_can_name)?;
        let version = o.string("version", &check_can_version)?;
        let toolchain = o.string("toolchain", &check_version)?;
        let platform = o.string("platform", &check_platform)?;
        let report_sha256 = o.string("reportSha256", &check_digest)?;
        let report_url = o.string("reportUrl", &check_release_url)?;
        o.done()?;
        Ok(PlatformProof { name, version, toolchain, platform, report_sha256, report_url })
    }

    /// Reads and validates one record, as a checked build on the platform writes it for the ledger.
    pub fn parse(data: &[u8]) -> Result<PlatformProof, Error> {
        PlatformProof::read(&parse(data, Mode::Strict, crate::ledger::MAX_LEDGER_EVENT_BYTES)?, "")
    }

    /// The proof as a JSON value.
    pub fn value(&self) -> Value {
        Value::obj(vec![
            m("name", Value::str(&self.name)),
            m("version", Value::str(&self.version)),
            m("toolchain", Value::str(&self.toolchain)),
            m("platform", Value::str(&self.platform)),
            m("reportSha256", Value::str(&self.report_sha256)),
            m("reportUrl", Value::str(&self.report_url)),
        ])
    }

    /// What is proved, and where: a list says it once.
    fn key(&self) -> (&str, &str, &str, &str) {
        (&self.name, &self.version, &self.toolchain, &self.platform)
    }
}

/// Reads a list's proofs, each said once, but for those of the releases that `passed` names, of which nothing more is read.
pub(crate) fn read_proofs(values: &[Value], path: &str, passed: &dyn Fn(&str, &str) -> bool) -> Result<Vec<PlatformProof>, Error> {
    let mut proofs: Vec<PlatformProof> = Vec::new();
    let mut seen = BTreeSet::new();
    let text = bounded_text(1, 256);
    for (i, v) in values.iter().enumerate() {
        let mut of = as_object(v, &index(path, i))?;
        if passed(&of.string("name", &text)?, &of.string("version", &text)?) {
            continue;
        }
        let p = PlatformProof::read(v, &index(path, i))?;
        let (name, version, toolchain, platform) = p.key();
        if !seen.insert([name, version, toolchain, platform].map(str::to_string)) {
            return Err(field_error(&index(path, i), format!("repeats {name}@{version} with toolchain {toolchain} on {platform}")));
        }
        proofs.push(p);
    }
    Ok(proofs)
}

/// A platform list, the bytes an envelope signs. It has the number of the catalog it stands beside.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Platforms {
    pub registry_id: String,
    pub sequence: i64,
    pub catalog_payload_sha256: String,
    pub files: Vec<PlatformFile>,
    pub proofs: Vec<PlatformProof>,
    /// The digest of the platform list before it; none for the first, which may stand beside any catalog.
    pub previous_payload_sha256: Option<String>,
}

impl Platforms {
    /// Reads a list, which must be in RFC 8785 canonical form.
    pub fn parse(data: &[u8]) -> Result<Platforms, Error> {
        let v = parse(data, Mode::Strict, MAX_PAYLOAD_BYTES)?;
        if canonical(&v)? != data {
            return Err(field_error("", "the platform list is not in RFC 8785 canonical form"));
        }
        let mut o = as_object(&v, "")?;
        o.schema_version()?;
        o.string("kind", &one_of(&[KIND]))?;
        let registry_id = o.string("registryId", &check_uuid)?;
        let sequence = o.integer("sequence", 1, MAX_SAFE_INTEGER)?;
        let catalog_payload_sha256 = o.string("catalogPayloadSha256", &check_digest)?;
        let (values, path) = o.array("files", MAX_FILES)?;
        let (mut files, mut seen) = (Vec::new(), BTreeSet::new());
        for (i, v) in values.iter().enumerate() {
            let f = PlatformFile::read(v, &index(&path, i))?;
            if !seen.insert((f.toolchain.clone(), f.platform.clone())) {
                return Err(field_error(&index(&path, i), format!("repeats toolchain {} for {}", f.toolchain, f.platform)));
            }
            files.push(f);
        }
        let (values, path) = o.array("proofs", MAX_PROOFS)?;
        let proofs = read_proofs(values, &path, &|_, _| false)?;
        let previous_payload_sha256 = o.nullable_string("previousPayloadSha256", &check_digest)?;
        o.done()?;
        Ok(Platforms { registry_id, sequence, catalog_payload_sha256, files, proofs, previous_payload_sha256 })
    }

    /// The list as a JSON value.
    pub fn value(&self) -> Value {
        Value::obj(vec![
            m("schema", Value::int(1)),
            m("kind", Value::str(KIND)),
            m("registryId", Value::str(&self.registry_id)),
            m("sequence", Value::int(self.sequence)),
            m("catalogPayloadSha256", Value::str(&self.catalog_payload_sha256)),
            m("files", Value::arr(self.files.iter().map(PlatformFile::value).collect())),
            m("proofs", Value::arr(self.proofs.iter().map(PlatformProof::value).collect())),
            m("previousPayloadSha256", nullable(&self.previous_payload_sha256)),
        ])
    }

    /// A toolchain's file for a platform.
    pub fn file(&self, toolchain: &str, platform: &str) -> Option<&PlatformFile> {
        self.files.iter().find(|f| f.toolchain == toolchain && f.platform == platform)
    }
}
