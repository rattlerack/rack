//! The documents of specification section 7.

use std::collections::{BTreeMap, BTreeSet};

use crate::base64;
use crate::canonical::canonical;
use crate::encode::{m, nullable, string_map, strings};
use crate::entry::check_source_folder;
use crate::fields::*;
use crate::json::{MAX_SAFE_INTEGER, Mode, Value, parse};
use crate::publish::check_repo;
use crate::time::{Time, format_time};
use crate::Error;
use crate::workspace::{MAX_MEMBERS, check_folder};

/// Limits that specification sections 7 and 11 (N10) set on documents.
pub const MAX_MANIFEST_BYTES: usize = 64 << 10;
pub const MAX_LOCK_BYTES: usize = 4 << 20;
pub const MAX_PAYLOAD_BYTES: usize = 8 << 20;
pub const MAX_ENVELOPE_BYTES: usize = 16 << 20;
pub const MAX_CONFIG_BYTES: usize = 64 << 10;
pub const MAX_TRUST_STATE_BYTES: usize = MAX_ENVELOPE_BYTES + (64 << 10);
pub const MAX_LOCKED_CANS: usize = 256;
pub const MAX_CAN_RELEASES: usize = 500;
/// 1.5 GiB.
pub const MAX_SDK_ARCHIVE_BYTES: i64 = 3 << 29;
pub const MAX_CAN_ARCHIVE: i64 = 16 << 20;
pub const MAX_SDK_NOTES_BYTES: usize = 2 << 10;
pub const MAX_REASON_CHARACTERS: usize = 512;

/// Licences a can may use (specification section 5).
pub const LICENSES: &[&str] = &["Apache-2.0", "MIT", "BSD-2-Clause", "BSD-3-Clause", "ISC", "Zlib"];

/// The one target an SDK record may name.
pub const SDK_TARGET: &str = "linux-x86_64-avx2";

/// A record's state in the catalog.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Status {
    Active,
    Yanked,
    Revoked,
}

impl Status {
    pub fn as_str(self) -> &'static str {
        match self {
            Status::Active => "active",
            Status::Yanked => "yanked",
            Status::Revoked => "revoked",
        }
    }

    pub(crate) fn of(s: &str) -> Status {
        match s {
            "yanked" => Status::Yanked,
            "revoked" => Status::Revoked,
            "active" => Status::Active,
            other => unreachable!("status {other:?} passed check_status"),
        }
    }
}

impl std::fmt::Display for Status {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.as_str())
    }
}

pub(crate) const STATUSES: &[&str] = &["active", "yanked", "revoked"];

pub(crate) fn check_status(s: &str, path: &str) -> Result<(), Error> {
    one_of(STATUSES)(s, path)
}

/// Parses `data` strictly and returns its value, which the caller reads as an object.
pub(crate) fn parse_document(data: &[u8], limit: usize) -> Result<Value, Error> {
    parse(data, Mode::Strict, limit)
}

// --- 7.2 SDK record ---------------------------------------------------------------------

/// A downloadable archive: its URL, digest and size.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Archive {
    pub url: String,
    pub sha256: String,
    pub size_bytes: i64,
}

impl Archive {
    pub(crate) fn read(v: &Value, path: &str, max_size: i64) -> Result<Archive, Error> {
        let mut o = as_object(v, path)?;
        let url = o.string("url", &check_release_url)?;
        let sha256 = o.string("sha256", &check_digest)?;
        let size_bytes = o.integer("sizeBytes", 1, max_size)?;
        o.done()?;
        Ok(Archive { url, sha256, size_bytes })
    }

    pub(crate) fn value(&self) -> Value {
        Value::obj(vec![m("url", Value::str(&self.url)), m("sha256", Value::str(&self.sha256)), m("sizeBytes", Value::int(self.size_bytes))])
    }
}

/// One SDK in the catalog.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SdkRecord {
    pub id: String,
    pub sdk_module_version: String,
    pub target: String,
    pub source_repo: String,
    pub source_commit: String,
    pub patch_set_sha256: String,
    pub deps_lock_sha256: String,
    pub bazel_version: String,
    pub compiler_sha256: String,
    pub archive: Archive,
    pub status: Status,
    pub created_at: Time,
    pub proof_report_sha256: String,
    pub notes: String,
}

impl SdkRecord {
    pub(crate) fn read(v: &Value, path: &str) -> Result<SdkRecord, Error> {
        let mut o = as_object(v, path)?;
        let id = o.string("id", &check_version)?;
        let sdk_module_version = o.string("sdkModuleVersion", &check_version)?;
        if sdk_module_version != id {
            return Err(field_error(&join(path, "sdkModuleVersion"), format!("is {sdk_module_version:?}, not the id {id:?}")));
        }
        let target = o.string("target", &one_of(&[SDK_TARGET]))?;
        let source_repo = o.string("sourceRepo", &check_https_url)?;
        let source_commit = o.string("sourceCommit", &check_commit)?;
        let patch_set_sha256 = o.string("patchSetSha256", &check_digest)?;
        let deps_lock_sha256 = o.string("depsLockSha256", &check_digest)?;
        let bazel_version = o.string("bazelVersion", &check_bazel)?;
        let compiler_sha256 = o.string("compilerSha256", &check_digest)?;
        let (archive, archive_path) = o.field("archive")?;
        let archive = Archive::read(archive, &archive_path, MAX_SDK_ARCHIVE_BYTES)?;
        let status = Status::of(&o.string("status", &check_status)?);
        let created_at = o.time("createdAt")?;
        let proof_report_sha256 = o.string("proofReportSha256", &check_digest)?;
        let notes = o.string("notes", &bounded_bytes(MAX_SDK_NOTES_BYTES))?;
        o.done()?;
        Ok(SdkRecord {
            id,
            sdk_module_version,
            target,
            source_repo,
            source_commit,
            patch_set_sha256,
            deps_lock_sha256,
            bazel_version,
            compiler_sha256,
            archive,
            status,
            created_at,
            proof_report_sha256,
            notes,
        })
    }

    /// The record as a JSON value.
    pub fn value(&self) -> Value {
        Value::obj(vec![
            m("id", Value::str(&self.id)),
            m("sdkModuleVersion", Value::str(&self.sdk_module_version)),
            m("target", Value::str(&self.target)),
            m("sourceRepo", Value::str(&self.source_repo)),
            m("sourceCommit", Value::str(&self.source_commit)),
            m("patchSetSha256", Value::str(&self.patch_set_sha256)),
            m("depsLockSha256", Value::str(&self.deps_lock_sha256)),
            m("bazelVersion", Value::str(&self.bazel_version)),
            m("compilerSha256", Value::str(&self.compiler_sha256)),
            m("archive", self.archive.value()),
            m("status", Value::str(self.status.as_str())),
            m("createdAt", Value::str(format_time(self.created_at))),
            m("proofReportSha256", Value::str(&self.proof_report_sha256)),
            m("notes", Value::str(&self.notes)),
        ])
    }
}

// --- 7.3 Can release record ---------------------------------------------------------

/// One release of a can in the catalog.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CanRecord {
    pub name: String,
    pub version: String,
    pub owner: String,
    pub description: String,
    pub homepage: String,
    pub license: String,
    pub dependencies: BTreeMap<String, String>,
    pub archive: Archive,
    /// The can's own repository, `https://github.com/OWNER/REPO`.
    pub source_repo: String,
    /// The reviewed commit of it.
    pub source_commit: String,
    /// The can's folder at that commit, or `.` for the repository's root.
    pub source_path: String,
    /// Whether someone other than its author and the maintainer reviewed it. The record says so
    /// only when nobody did, as `"reviewed": false`.
    pub reviewed: bool,
    pub supported_sdks: Vec<String>,
    pub proof_report_sha256_by_sdk: BTreeMap<String, String>,
    pub proof_report_url_by_sdk: BTreeMap<String, String>,
    pub state: Status,
    pub reason: Option<String>,
    pub published_at: Time,
}

impl CanRecord {
    pub(crate) fn read(v: &Value, path: &str) -> Result<CanRecord, Error> {
        let mut o = as_object(v, path)?;
        let name = o.string("name", &check_can_name)?;
        let version = o.string("version", &check_version)?;
        let owner = o.string("owner", &check_login)?;
        let description = o.string("description", &bounded_text(1, 256))?;
        let homepage = o.string("homepage", &check_https_url)?;
        let license = o.string("license", &one_of(LICENSES))?;
        let dependencies = o.string_map("dependencies", None, &check_can_name, &check_version)?;
        if dependencies.contains_key(&name) {
            return Err(field_error(&join(path, "dependencies"), "names the can itself"));
        }
        let (archive, archive_path) = o.field("archive")?;
        let archive = Archive::read(archive, &archive_path, MAX_CAN_ARCHIVE)?;
        let source_repo = o.string("sourceRepo", &check_repo)?;
        let source_commit = o.string("sourceCommit", &check_commit)?;
        let source_path = o.string("sourcePath", &check_source_folder)?;
        let reviewed = if o.has("reviewed") {
            let (v, path) = o.field("reviewed")?;
            if *v != Value::Bool(false) {
                return Err(field_error(&path, "must be false: a release that a second person reviewed has no such field"));
            }
            false
        } else {
            true
        };
        let (sdks, sdks_path) = o.array("supportedSdks", 64)?;
        if sdks.is_empty() {
            return Err(field_error(&sdks_path, "must name at least one SDK"));
        }
        let mut supported = BTreeSet::new();
        let mut supported_sdks = Vec::new();
        for (i, s) in sdks.iter().enumerate() {
            let id = as_string(s, &index(&sdks_path, i), &check_version)?;
            if !supported.insert(id.clone()) {
                return Err(field_error(&index(&sdks_path, i), format!("repeats SDK {id:?}")));
            }
            supported_sdks.push(id);
        }
        let proof_report_sha256_by_sdk = o.string_map("proofReportSha256BySdk", Some(64), &check_version, &check_digest)?;
        let proof_report_url_by_sdk = o.string_map("proofReportUrlBySdk", Some(64), &check_version, &check_release_url)?;
        for (field, map) in [("proofReportSha256BySdk", &proof_report_sha256_by_sdk), ("proofReportUrlBySdk", &proof_report_url_by_sdk)] {
            if map.len() != supported.len() {
                return Err(field_error(&join(path, field), "must have exactly the SDKs of supportedSdks"));
            }
            for id in map.keys() {
                if !supported.contains(id) {
                    return Err(field_error(&join(&join(path, field), id), "is not in supportedSdks"));
                }
            }
        }
        let state = Status::of(&o.string("state", &check_status)?);
        let reason = o.nullable_string("reason", &bounded_text(1, MAX_REASON_CHARACTERS))?;
        match (state, &reason) {
            (Status::Active, Some(_)) => return Err(field_error(&join(path, "reason"), "must be null for an active release")),
            (Status::Yanked | Status::Revoked, None) => {
                return Err(field_error(&join(path, "reason"), format!("is required for a {state} release")));
            }
            _ => {}
        }
        let published_at = o.time("publishedAt")?;
        o.done()?;
        Ok(CanRecord {
            name,
            version,
            owner,
            description,
            homepage,
            license,
            dependencies,
            archive,
            source_repo,
            source_commit,
            source_path,
            reviewed,
            supported_sdks,
            proof_report_sha256_by_sdk,
            proof_report_url_by_sdk,
            state,
            reason,
            published_at,
        })
    }

    /// The record as a JSON value.
    pub fn value(&self) -> Value {
        let mut members = vec![
            m("name", Value::str(&self.name)),
            m("version", Value::str(&self.version)),
            m("owner", Value::str(&self.owner)),
            m("description", Value::str(&self.description)),
            m("homepage", Value::str(&self.homepage)),
            m("license", Value::str(&self.license)),
            m("dependencies", string_map(&self.dependencies)),
            m("archive", self.archive.value()),
            m("sourceRepo", Value::str(&self.source_repo)),
            m("sourceCommit", Value::str(&self.source_commit)),
            m("sourcePath", Value::str(&self.source_path)),
            m("supportedSdks", strings(&self.supported_sdks)),
            m("proofReportSha256BySdk", string_map(&self.proof_report_sha256_by_sdk)),
            m("proofReportUrlBySdk", string_map(&self.proof_report_url_by_sdk)),
            m("state", Value::str(self.state.as_str())),
            m("reason", nullable(&self.reason)),
            m("publishedAt", Value::str(format_time(self.published_at))),
        ];
        if !self.reviewed {
            members.push(m("reviewed", Value::Bool(false)));
        }
        Value::obj(members)
    }
}

// --- 7.4 Catalog envelope and payload ---------------------------------------------------

/// A signed catalog as the registry serves it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Envelope {
    pub key_id: String,
    pub payload: Vec<u8>,
    pub signature: Vec<u8>,
}

impl Envelope {
    /// Reads an envelope, decoding its payload and signature. It checks the form of every
    /// field, not the signature.
    pub fn parse(data: &[u8]) -> Result<Envelope, Error> {
        let v = parse_document(data, MAX_ENVELOPE_BYTES)?;
        Envelope::read(&mut as_object(&v, "")?)
    }

    pub(crate) fn read(o: &mut Object) -> Result<Envelope, Error> {
        o.schema_version()?;
        let key_id = o.string("keyId", &check_digest)?;
        let payload = o.string("payload", &any)?;
        let payload = decode_base64(&payload, &join(&o.path, "payload"), MAX_PAYLOAD_BYTES)?;
        let signature = o.string("signature", &any)?;
        let signature = decode_base64(&signature, &join(&o.path, "signature"), 64)?;
        if signature.len() != 64 {
            return Err(field_error(
                &join(&o.path, "signature"),
                format!("decodes to {} bytes, not the 64 of an Ed25519 signature", signature.len()),
            ));
        }
        o.done()?;
        Ok(Envelope { key_id, payload, signature })
    }

    /// The envelope as a JSON value.
    pub fn value(&self) -> Value {
        Value::obj(vec![
            m("schema", Value::int(1)),
            m("keyId", Value::str(&self.key_id)),
            m("payload", Value::str(base64::encode(&self.payload))),
            m("signature", Value::str(base64::encode(&self.signature))),
        ])
    }
}

/// Decodes standard, padded base64 and refuses any other spelling of the same bytes.
pub(crate) fn decode_base64(s: &str, path: &str, max_bytes: usize) -> Result<Vec<u8>, Error> {
    if base64::decoded_len(s.len()) > max_bytes + 3 {
        return Err(field_error(path, format!("is longer than {max_bytes} decoded bytes")));
    }
    let Some(b) = base64::decode_canonical(s) else {
        return Err(field_error(path, "is not standard padded base64"));
    };
    if b.len() > max_bytes {
        return Err(field_error(path, format!("decodes to {} bytes, more than {max_bytes}", b.len())));
    }
    Ok(b)
}

/// A catalog snapshot, the bytes an envelope signs.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Payload {
    pub registry_id: String,
    pub sequence: i64,
    pub issued_at: Time,
    pub sdks: Vec<SdkRecord>,
    pub cans: Vec<CanRecord>,
    pub owners: BTreeMap<String, String>,
    pub previous_payload_sha256: Option<String>,
}

impl Payload {
    /// Reads a payload, which must be in RFC 8785 canonical form.
    pub fn parse(data: &[u8]) -> Result<Payload, Error> {
        let v = parse(data, Mode::Strict, MAX_PAYLOAD_BYTES)?;
        if canonical(&v)? != data {
            return Err(field_error("", "the payload is not in RFC 8785 canonical form"));
        }
        Payload::read(&mut as_object(&v, "")?)
    }

    fn read(o: &mut Object) -> Result<Payload, Error> {
        o.schema_version()?;
        let registry_id = o.string("registryId", &check_uuid)?;
        let sequence = o.integer("sequence", 1, MAX_SAFE_INTEGER)?;
        let issued_at = o.time("issuedAt")?;
        let (sdk_values, sdks_path) = o.array("sdks", 1024)?;
        let mut seen_sdk = BTreeSet::new();
        let mut sdks = Vec::new();
        for (i, s) in sdk_values.iter().enumerate() {
            let r = SdkRecord::read(s, &index(&sdks_path, i))?;
            if !seen_sdk.insert(r.id.clone()) {
                return Err(field_error(&index(&sdks_path, i), format!("repeats SDK {:?}", r.id)));
            }
            sdks.push(r);
        }
        let (can_values, cans_path) = o.array("cans", MAX_CAN_RELEASES)?;
        let mut seen_release = BTreeSet::new();
        let mut names = BTreeSet::new();
        let mut cans = Vec::new();
        for (i, s) in can_values.iter().enumerate() {
            let r = CanRecord::read(s, &index(&cans_path, i))?;
            let key = format!("{}@{}", r.name, r.version);
            if !seen_release.insert(key.clone()) {
                return Err(field_error(&index(&cans_path, i), format!("repeats release {key}")));
            }
            names.insert(r.name.clone());
            for id in &r.supported_sdks {
                if !seen_sdk.contains(id) {
                    return Err(field_error(&index(&cans_path, i), format!("supports SDK {id:?}, which the catalog does not list")));
                }
            }
            cans.push(r);
        }
        let owners = o.string_map("owners", Some(MAX_CAN_RELEASES), &check_can_name, &check_login)?;
        for name in &names {
            if !owners.contains_key(name) {
                return Err(field_error(&join("owners", name), format!("is required: the catalog lists releases of {name}")));
            }
        }
        for name in owners.keys() {
            if !names.contains(name) {
                return Err(field_error(&join("owners", name), "names a can with no release"));
            }
        }
        let previous_payload_sha256 = o.nullable_string("previousPayloadSha256", &check_digest)?;
        match (sequence, &previous_payload_sha256) {
            (1, Some(_)) => return Err(field_error("previousPayloadSha256", "must be null at sequence 1")),
            (2.., None) => return Err(field_error("previousPayloadSha256", "is required after sequence 1")),
            _ => {}
        }
        o.done()?;
        Ok(Payload { registry_id, sequence, issued_at, sdks, cans, owners, previous_payload_sha256 })
    }

    /// The payload as a JSON value.
    pub fn value(&self) -> Value {
        Value::obj(vec![
            m("schema", Value::int(1)),
            m("registryId", Value::str(&self.registry_id)),
            m("sequence", Value::int(self.sequence)),
            m("issuedAt", Value::str(format_time(self.issued_at))),
            m("sdks", Value::arr(self.sdks.iter().map(SdkRecord::value).collect())),
            m("cans", Value::arr(self.cans.iter().map(CanRecord::value).collect())),
            m("owners", string_map(&self.owners)),
            m("previousPayloadSha256", nullable(&self.previous_payload_sha256)),
        ])
    }
}

// --- 7.5 Portable lockfile --------------------------------------------------------------

/// One selected release in rack.lock, or in a proof report's graph.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LockedCan {
    pub name: String,
    pub version: String,
    pub archive_sha256: String,
    pub dependencies: BTreeMap<String, String>,
}

impl LockedCan {
    /// Reads the cans of a lock or graph, which must be in strictly ascending name order.
    pub(crate) fn read_list(values: &[Value], list_path: &str) -> Result<Vec<LockedCan>, Error> {
        let mut out: Vec<LockedCan> = Vec::new();
        for (i, v) in values.iter().enumerate() {
            let path = index(list_path, i);
            let mut po = as_object(v, &path)?;
            let name = po.string("name", &check_can_name)?;
            let version = po.string("version", &check_version)?;
            let archive_sha256 = po.string("archiveSha256", &check_digest)?;
            let dependencies = po.string_map("dependencies", None, &check_can_name, &check_version)?;
            po.done()?;
            if let Some(prev) = out.last()
                && prev.name >= name
            {
                return Err(field_error(&path, format!("must follow {:?} in strictly ascending name order", prev.name)));
            }
            out.push(LockedCan { name, version, archive_sha256, dependencies });
        }
        Ok(out)
    }

    pub(crate) fn value(&self) -> Value {
        Value::obj(vec![
            m("name", Value::str(&self.name)),
            m("version", Value::str(&self.version)),
            m("archiveSha256", Value::str(&self.archive_sha256)),
            m("dependencies", string_map(&self.dependencies)),
        ])
    }
}

/// One member of a lock: its folder and name, and the digests of what the lock was made from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LockedMember {
    /// Its folder, relative to the lock's: `.` for a project in no workspace.
    pub folder: String,
    pub name: String,
    pub manifest_sha256: String,
    pub generated_module_sha256: String,
    pub generated_build_sha256: String,
}

impl LockedMember {
    /// Reads a lock's members: at least one, in strictly ascending order of their folders.
    fn read_list(values: &[Value], list_path: &str) -> Result<Vec<LockedMember>, Error> {
        if values.is_empty() {
            return Err(field_error(list_path, "must not be empty"));
        }
        let mut out: Vec<LockedMember> = Vec::new();
        for (i, v) in values.iter().enumerate() {
            let path = index(list_path, i);
            let mut o = as_object(v, &path)?;
            let folder = o.string("folder", &check_folder)?;
            let name = o.string("name", &check_can_name)?;
            let manifest_sha256 = o.string("manifestSha256", &check_digest)?;
            let generated_module_sha256 = o.string("generatedModuleSha256", &check_digest)?;
            let generated_build_sha256 = o.string("generatedBuildSha256", &check_digest)?;
            o.done()?;
            if let Some(prev) = out.last()
                && prev.folder >= folder
            {
                return Err(field_error(&path, format!("must follow {:?} in strictly ascending order of folders", prev.folder)));
            }
            out.push(LockedMember { folder, name, manifest_sha256, generated_module_sha256, generated_build_sha256 });
        }
        Ok(out)
    }

    fn value(&self) -> Value {
        Value::obj(vec![
            m("folder", Value::str(&self.folder)),
            m("name", Value::str(&self.name)),
            m("manifestSha256", Value::str(&self.manifest_sha256)),
            m("generatedModuleSha256", Value::str(&self.generated_module_sha256)),
            m("generatedBuildSha256", Value::str(&self.generated_build_sha256)),
        ])
    }
}

/// A rack.lock: a workspace's, or a project's, which is then its one member.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Lock {
    pub members: Vec<LockedMember>,
    pub registry_id: String,
    pub catalog_sequence: i64,
    pub catalog_payload_sha256: String,
    pub sdk_id: String,
    pub sdk_archive_sha256: String,
    pub bazel_version: String,
    pub cans: Vec<LockedCan>,
    pub upstream_inputs_sha256: String,
}

impl Lock {
    /// Reads and validates rack.lock.
    pub fn parse(data: &[u8]) -> Result<Lock, Error> {
        let v = parse_document(data, MAX_LOCK_BYTES)?;
        let mut o = as_object(&v, "")?;
        o.schema_version()?;
        let (values, members_path) = o.array("members", MAX_MEMBERS)?;
        let members = LockedMember::read_list(values, &members_path)?;
        let registry_id = o.string("registryId", &check_uuid)?;
        let catalog_sequence = o.integer("catalogSequence", 1, MAX_SAFE_INTEGER)?;
        let catalog_payload_sha256 = o.string("catalogPayloadSha256", &check_digest)?;
        let sdk_id = o.string("sdkId", &check_version)?;
        let sdk_archive_sha256 = o.string("sdkArchiveSha256", &check_digest)?;
        let bazel_version = o.string("bazelVersion", &check_bazel)?;
        let (values, cans_path) = o.array("cans", MAX_LOCKED_CANS)?;
        let cans = LockedCan::read_list(values, &cans_path)?;
        let upstream_inputs_sha256 = o.string("upstreamInputsSha256", &check_digest)?;
        o.done()?;
        Ok(Lock { members, registry_id, catalog_sequence, catalog_payload_sha256, sdk_id, sdk_archive_sha256, bazel_version, cans, upstream_inputs_sha256 })
    }

    /// The lock as a JSON value.
    pub fn value(&self) -> Value {
        Value::obj(vec![
            m("schema", Value::int(1)),
            m("members", Value::arr(self.members.iter().map(LockedMember::value).collect())),
            m("registryId", Value::str(&self.registry_id)),
            m("catalogSequence", Value::int(self.catalog_sequence)),
            m("catalogPayloadSha256", Value::str(&self.catalog_payload_sha256)),
            m("sdkId", Value::str(&self.sdk_id)),
            m("sdkArchiveSha256", Value::str(&self.sdk_archive_sha256)),
            m("bazelVersion", Value::str(&self.bazel_version)),
            m("cans", Value::arr(self.cans.iter().map(LockedCan::value).collect())),
            m("upstreamInputsSha256", Value::str(&self.upstream_inputs_sha256)),
        ])
    }
}

// --- 7.6 Local state --------------------------------------------------------------------

/// `$XDG_CONFIG_HOME/rattlerack/config.json`.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Config {
    pub default_sdk: Option<String>,
}

impl Config {
    /// Reads and validates config.json.
    pub fn parse(data: &[u8]) -> Result<Config, Error> {
        let v = parse_document(data, MAX_CONFIG_BYTES)?;
        let mut o = as_object(&v, "")?;
        o.schema_version()?;
        let default_sdk = o.nullable_string("defaultSdk", &check_version)?;
        o.done()?;
        Ok(Config { default_sdk })
    }

    /// The configuration as a JSON value.
    pub fn value(&self) -> Value {
        Value::obj(vec![m("schema", Value::int(1)), m("defaultSdk", nullable(&self.default_sdk))])
    }
}

/// `$XDG_CACHE_HOME/rattlerack/trust-state.json`: the highest catalog rack has accepted, with
/// the envelope that carried it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TrustState {
    pub registry_id: String,
    pub sequence: i64,
    pub payload_sha256: String,
    pub envelope: Envelope,
}

impl TrustState {
    /// Reads and validates trust-state.json.
    pub fn parse(data: &[u8]) -> Result<TrustState, Error> {
        let v = parse_document(data, MAX_TRUST_STATE_BYTES)?;
        let mut o = as_object(&v, "")?;
        o.schema_version()?;
        let registry_id = o.string("registryId", &check_uuid)?;
        let sequence = o.integer("sequence", 1, MAX_SAFE_INTEGER)?;
        let payload_sha256 = o.string("payloadSha256", &check_digest)?;
        let envelope = Envelope::read(&mut o.object("envelope")?)?;
        o.done()?;
        Ok(TrustState { registry_id, sequence, payload_sha256, envelope })
    }

    /// The trust state as a JSON value.
    pub fn value(&self) -> Value {
        Value::obj(vec![
            m("schema", Value::int(1)),
            m("registryId", Value::str(&self.registry_id)),
            m("sequence", Value::int(self.sequence)),
            m("payloadSha256", Value::str(&self.payload_sha256)),
            m("envelope", self.envelope.value()),
        ])
    }
}
