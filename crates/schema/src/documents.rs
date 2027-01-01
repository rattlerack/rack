//! The documents of specification section 7.

use std::collections::{BTreeMap, BTreeSet};

use crate::base64;
use crate::canonical::canonical;
use crate::encode::{m, nullable, string_map, strings};
use crate::entry::check_source_folder;
use crate::fields::*;
use crate::licence::FIRST_LICENCES;
use crate::json::{MAX_SAFE_INTEGER, Member, Mode, Value, parse};
use crate::publish::check_repo;
use crate::time::{Time, format_time};
use crate::version::slot;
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
pub const MAX_TOOLCHAIN_ARCHIVE_BYTES: i64 = 3 << 29;
pub const MAX_CAN_ARCHIVE: i64 = 16 << 20;
pub const MAX_TOOLCHAIN_NOTES_BYTES: usize = 2 << 10;
pub const MAX_REASON_CHARACTERS: usize = 512;

/// The one target a toolchain record may name.
pub const TOOLCHAIN_TARGET: &str = "linux-x86_64-avx2";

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

// --- 7.2 toolchain record ---------------------------------------------------------------------

/// A downloadable archive: its URL, digest and size.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Archive {
    pub url: String,
    pub sha256: String,
    pub size_bytes: i64,
}

impl Archive {
    pub(crate) fn read(v: &Value, path: &str, max_size: i64) -> Result<Archive, Error> {
        Archive::read_at(v, path, max_size, &check_release_url)
    }

    /// Reads an archive whose URL `check_url` takes.
    pub(crate) fn read_at(v: &Value, path: &str, max_size: i64, check_url: Check) -> Result<Archive, Error> {
        let mut o = as_object(v, path)?;
        let url = o.string("url", check_url)?;
        let sha256 = o.string("sha256", &check_digest)?;
        let size_bytes = o.integer("sizeBytes", 1, max_size)?;
        o.done()?;
        Ok(Archive { url, sha256, size_bytes })
    }

    pub(crate) fn value(&self) -> Value {
        Value::obj(vec![m("url", Value::str(&self.url)), m("sha256", Value::str(&self.sha256)), m("sizeBytes", Value::int(self.size_bytes))])
    }
}

/// One toolchain in the catalog.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ToolchainRecord {
    pub id: String,
    pub toolchain_module_version: String,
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

impl ToolchainRecord {
    pub(crate) fn read(v: &Value, path: &str) -> Result<ToolchainRecord, Error> {
        let mut o = as_object(v, path)?;
        let id = o.string("id", &check_version)?;
        let toolchain_module_version = o.string("toolchainModuleVersion", &check_version)?;
        if toolchain_module_version != id {
            return Err(field_error(&join(path, "toolchainModuleVersion"), format!("is {toolchain_module_version:?}, not the id {id:?}")));
        }
        let target = o.string("target", &one_of(&[TOOLCHAIN_TARGET]))?;
        let source_repo = o.string("sourceRepo", &check_https_url)?;
        let source_commit = o.string("sourceCommit", &check_commit)?;
        let patch_set_sha256 = o.string("patchSetSha256", &check_digest)?;
        let deps_lock_sha256 = o.string("depsLockSha256", &check_digest)?;
        let bazel_version = o.string("bazelVersion", &check_bazel)?;
        let compiler_sha256 = o.string("compilerSha256", &check_digest)?;
        let (archive, archive_path) = o.field("archive")?;
        let archive = Archive::read(archive, &archive_path, MAX_TOOLCHAIN_ARCHIVE_BYTES)?;
        let status = Status::of(&o.string("status", &check_status)?);
        let created_at = o.time("createdAt")?;
        let proof_report_sha256 = o.string("proofReportSha256", &check_digest)?;
        let notes = o.string("notes", &bounded_bytes(MAX_TOOLCHAIN_NOTES_BYTES))?;
        o.done()?;
        Ok(ToolchainRecord {
            id,
            toolchain_module_version,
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
            m("toolchainModuleVersion", Value::str(&self.toolchain_module_version)),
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
    /// What it has that racks learned to take after the list of cans came; the record names none where there is none.
    pub kinds: BTreeSet<CanKind>,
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
    pub supported_toolchains: Vec<String>,
    pub proof_report_sha256_by_toolchain: BTreeMap<String, String>,
    pub proof_report_url_by_toolchain: BTreeMap<String, String>,
    pub state: Status,
    pub reason: Option<String>,
    pub published_at: Time,
}

/// What a can may have that a rack from before it cannot take.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum CanKind {
    /// Its build script leaves files that are installed beside its programs.
    InstalledFiles,
    /// It, a program of it, its tests or its build script is given a library of the toolchain that not every one has.
    Libraries,
    /// It has programs in `src/bin/`.
    Programs,
    /// Its rack.toml has a line of how it is compiled, or of its licence files, that a rack from before this kind does not know: [`crate::Manifest::has_settings`].
    Settings,
    /// It has files of terms, such as licences and notices, by other names than a rack from before this kind may take.
    Terms,
}

/// The field of a record that names them.
const KINDS: &str = "kinds";

impl CanKind {
    pub const ALL: [CanKind; 5] = [CanKind::InstalledFiles, CanKind::Libraries, CanKind::Programs, CanKind::Settings, CanKind::Terms];

    /// Its name in a record.
    pub fn word(self) -> &'static str {
        match self {
            CanKind::InstalledFiles => "installed-files",
            CanKind::Libraries => "libraries",
            CanKind::Programs => "programs",
            CanKind::Settings => "settings",
            CanKind::Terms => "terms",
        }
    }
}

impl CanRecord {
    /// Reads a record, whose licence `check_license` takes.
    pub(crate) fn read(v: &Value, path: &str, check_license: Check) -> Result<CanRecord, Error> {
        CanRecord::read_with(v, path, check_license, &[])
    }

    /// Reads a record that has these fields too, which the caller has read.
    pub(crate) fn read_with(v: &Value, path: &str, check_license: Check, more: &[&str]) -> Result<CanRecord, Error> {
        let mut o = as_object(v, path)?;
        for name in more {
            o.field(name)?;
        }
        let name = o.string("name", &check_can_name)?;
        let version = o.string("version", &check_can_version)?;
        let owner = o.string("owner", &check_login)?;
        let description = o.string("description", &bounded_text(1, 256))?;
        let homepage = o.string("homepage", &check_https_url)?;
        let license = o.string("license", check_license)?;
        let dependencies = o.string_map("dependencies", None, &check_can_name, &check_can_version)?;
        if dependencies.contains_key(&name) {
            return Err(field_error(&join(path, "dependencies"), "names the can itself"));
        }
        let mut kinds = BTreeSet::new();
        if o.has(KINDS) {
            let (words, words_path) = o.array(KINDS, CanKind::ALL.len())?;
            for (i, word) in words.iter().enumerate() {
                let word = as_string(word, &index(&words_path, i), &one_of(&CanKind::ALL.map(CanKind::word)))?;
                kinds.insert(*CanKind::ALL.iter().find(|k| k.word() == word).expect("one of them"));
            }
            if kinds.is_empty() || kinds.len() != words.len() {
                return Err(field_error(&words_path, "must name each kind once, and is left out where there is none"));
            }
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
        let (toolchains, toolchains_path) = o.array("supportedToolchains", 64)?;
        if toolchains.is_empty() {
            return Err(field_error(&toolchains_path, "must name at least one toolchain"));
        }
        let mut supported = BTreeSet::new();
        let mut supported_toolchains = Vec::new();
        for (i, s) in toolchains.iter().enumerate() {
            let id = as_string(s, &index(&toolchains_path, i), &check_version)?;
            if !supported.insert(id.clone()) {
                return Err(field_error(&index(&toolchains_path, i), format!("repeats toolchain {id:?}")));
            }
            supported_toolchains.push(id);
        }
        let proof_report_sha256_by_toolchain = o.string_map("proofReportSha256ByToolchain", Some(64), &check_version, &check_digest)?;
        let proof_report_url_by_toolchain = o.string_map("proofReportUrlByToolchain", Some(64), &check_version, &check_release_url)?;
        for (field, map) in [("proofReportSha256ByToolchain", &proof_report_sha256_by_toolchain), ("proofReportUrlByToolchain", &proof_report_url_by_toolchain)] {
            if map.len() != supported.len() {
                return Err(field_error(&join(path, field), "must have exactly the toolchains of supportedToolchains"));
            }
            for id in map.keys() {
                if !supported.contains(id) {
                    return Err(field_error(&join(&join(path, field), id), "is not in supportedToolchains"));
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
            kinds,
            archive,
            source_repo,
            source_commit,
            source_path,
            reviewed,
            supported_toolchains,
            proof_report_sha256_by_toolchain,
            proof_report_url_by_toolchain,
            state,
            reason,
            published_at,
        })
    }

    /// The record as a JSON value.
    pub fn value(&self) -> Value {
        self.value_with(vec![])
    }

    /// The same with these members too.
    pub(crate) fn value_with(&self, more: Vec<Member>) -> Value {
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
            m("supportedToolchains", strings(&self.supported_toolchains)),
            m("proofReportSha256ByToolchain", string_map(&self.proof_report_sha256_by_toolchain)),
            m("proofReportUrlByToolchain", string_map(&self.proof_report_url_by_toolchain)),
            m("state", Value::str(self.state.as_str())),
            m("reason", nullable(&self.reason)),
            m("publishedAt", Value::str(format_time(self.published_at))),
        ];
        if !self.reviewed {
            members.push(m("reviewed", Value::Bool(false)));
        }
        if !self.kinds.is_empty() {
            members.push(m(KINDS, strings(&self.kinds.iter().map(|k| k.word().to_string()).collect::<Vec<_>>())));
        }
        members.extend(more);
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

/// Checks that a list gives an owner of every can that it has a release of, and of no other.
pub(crate) fn check_owners<'a>(cans: impl Iterator<Item = &'a String>, owners: &BTreeMap<String, String>) -> Result<(), Error> {
    let names: BTreeSet<&String> = cans.collect();
    if let Some(name) = names.iter().find(|name| !owners.contains_key(**name)) {
        return Err(field_error(&join("owners", name), format!("is required: the catalog lists releases of {name}")));
    }
    match owners.keys().find(|name| !names.contains(name)) {
        Some(name) => Err(field_error(&join("owners", name), "names a can with no release")),
        None => Ok(()),
    }
}

/// A catalog snapshot, the bytes an envelope signs.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Payload {
    pub registry_id: String,
    pub sequence: i64,
    pub issued_at: Time,
    pub toolchains: Vec<ToolchainRecord>,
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
        let (toolchain_values, toolchains_path) = o.array("toolchains", 1024)?;
        let mut seen_toolchain = BTreeSet::new();
        let mut toolchains = Vec::new();
        for (i, s) in toolchain_values.iter().enumerate() {
            let r = ToolchainRecord::read(s, &index(&toolchains_path, i))?;
            if !seen_toolchain.insert(r.id.clone()) {
                return Err(field_error(&index(&toolchains_path, i), format!("repeats toolchain {:?}", r.id)));
            }
            toolchains.push(r);
        }
        let (can_values, cans_path) = o.array("cans", MAX_CAN_RELEASES)?;
        let mut seen_release = BTreeSet::new();
        let mut cans = Vec::new();
        for (i, s) in can_values.iter().enumerate() {
            let r = CanRecord::read(s, &index(&cans_path, i), &one_of(FIRST_LICENCES))?;
            // Whoever reads the catalog alone knows of none, and would refuse all of it.
            if !r.kinds.is_empty() {
                return Err(field_error(&join(&index(&cans_path, i), KINDS), "is a field of the list of cans alone"));
            }
            if !seen_release.insert((r.name.clone(), slot(&r.version))) {
                return Err(field_error(&index(&cans_path, i), format!("repeats release {}@{}, or one that differs from it only after a + or in the case of letters", r.name, r.version)));
            }
            for id in &r.supported_toolchains {
                if !seen_toolchain.contains(id) {
                    return Err(field_error(&index(&cans_path, i), format!("supports toolchain {id:?}, which the catalog does not list")));
                }
            }
            cans.push(r);
        }
        let owners = o.string_map("owners", Some(MAX_CAN_RELEASES), &check_can_name, &check_login)?;
        check_owners(cans.iter().map(|r| &r.name), &owners)?;
        let previous_payload_sha256 = o.nullable_string("previousPayloadSha256", &check_digest)?;
        match (sequence, &previous_payload_sha256) {
            (1, Some(_)) => return Err(field_error("previousPayloadSha256", "must be null at sequence 1")),
            (2.., None) => return Err(field_error("previousPayloadSha256", "is required after sequence 1")),
            _ => {}
        }
        o.done()?;
        Ok(Payload { registry_id, sequence, issued_at, toolchains, cans, owners, previous_payload_sha256 })
    }

    /// The payload as a JSON value.
    pub fn value(&self) -> Value {
        Value::obj(vec![
            m("schema", Value::int(1)),
            m("registryId", Value::str(&self.registry_id)),
            m("sequence", Value::int(self.sequence)),
            m("issuedAt", Value::str(format_time(self.issued_at))),
            m("toolchains", Value::arr(self.toolchains.iter().map(ToolchainRecord::value).collect())),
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
            let version = po.string("version", &check_can_version)?;
            let archive_sha256 = po.string("archiveSha256", &check_digest)?;
            let dependencies = po.string_map("dependencies", None, &check_can_name, &check_can_version)?;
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
    pub toolchain_id: String,
    pub toolchain_archive_sha256: String,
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
        let toolchain_id = o.string("toolchainId", &check_version)?;
        let toolchain_archive_sha256 = o.string("toolchainArchiveSha256", &check_digest)?;
        let bazel_version = o.string("bazelVersion", &check_bazel)?;
        let (values, cans_path) = o.array("cans", MAX_LOCKED_CANS)?;
        let cans = LockedCan::read_list(values, &cans_path)?;
        let upstream_inputs_sha256 = o.string("upstreamInputsSha256", &check_digest)?;
        o.done()?;
        Ok(Lock { members, registry_id, catalog_sequence, catalog_payload_sha256, toolchain_id, toolchain_archive_sha256, bazel_version, cans, upstream_inputs_sha256 })
    }

    /// The lock as a JSON value.
    pub fn value(&self) -> Value {
        Value::obj(vec![
            m("schema", Value::int(1)),
            m("members", Value::arr(self.members.iter().map(LockedMember::value).collect())),
            m("registryId", Value::str(&self.registry_id)),
            m("catalogSequence", Value::int(self.catalog_sequence)),
            m("catalogPayloadSha256", Value::str(&self.catalog_payload_sha256)),
            m("toolchainId", Value::str(&self.toolchain_id)),
            m("toolchainArchiveSha256", Value::str(&self.toolchain_archive_sha256)),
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
    pub default_toolchain: Option<String>,
}

impl Config {
    /// Reads and validates config.json.
    pub fn parse(data: &[u8]) -> Result<Config, Error> {
        let v = parse_document(data, MAX_CONFIG_BYTES)?;
        let mut o = as_object(&v, "")?;
        o.schema_version()?;
        let default_toolchain = o.nullable_string("defaultToolchain", &check_version)?;
        o.done()?;
        Ok(Config { default_toolchain })
    }

    /// The configuration as a JSON value.
    pub fn value(&self) -> Value {
        Value::obj(vec![m("schema", Value::int(1)), m("defaultToolchain", nullable(&self.default_toolchain))])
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
