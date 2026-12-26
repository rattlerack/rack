//! A toolchain's own documents: its toolchain.json and its install record.

use crate::platforms::MACOS_ARM64;
use crate::documents::{ToolchainRecord, TOOLCHAIN_TARGET, MAX_TOOLCHAIN_ARCHIVE_BYTES, parse_document};
use crate::encode::{m, strings};
use crate::fields::*;
use crate::json::{MAX_SAFE_INTEGER, Value};
use crate::time::{Time, format_time};
use crate::Error;

/// Limits on a toolchain's own documents.
pub const MAX_TOOLCHAIN_MANIFEST_BYTES: usize = 64 << 10;
pub const MAX_INSTALL_BYTES: usize = 64 << 10;
pub const MAX_TOOLCHAIN_BUILD_FLAGS: usize = 32;
pub const TOOLCHAIN_ARCHIVE_TOP_PREFIX: &str = "rattle-toolchain-";
pub const TOOLCHAIN_MANIFEST_NAME: &str = "toolchain.json";
pub const TOOLCHAIN_INVENTORY_NAME: &str = "files.sha256";
const INSTALL_STATUS_INSTALLED: &str = "installed";

/// The paths, relative to the toolchain's root, of the executables rack runs.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ToolchainTools {
    pub bazel: String,
    pub rattle: String,
    pub antt: String,
}

/// The toolchain's Bazel adapter: the module that projects depend on, the index registry and archive
/// folder it serves offline, and the flags every build with it takes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ToolchainBazel {
    pub module: String,
    pub registry: String,
    pub distdir: String,
    pub build_flags: Vec<String>,
}

/// An installed toolchain's toolchain.json (section 7.2): the identity fields of its catalog record, all
/// but those that cannot be inside the archive (the archive's own descriptor) and those the
/// catalog may change (status, createdAt and notes), with the toolchain's tools and Bazel adapter.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ToolchainManifest {
    pub id: String,
    pub toolchain_module_version: String,
    pub target: String,
    pub source_repo: String,
    pub source_commit: String,
    pub patch_set_sha256: String,
    pub deps_lock_sha256: String,
    pub bazel_version: String,
    pub compiler_sha256: String,
    pub proof_report_sha256: String,
    pub tools: ToolchainTools,
    pub bazel: ToolchainBazel,
    pub proof_report: String,
    pub sbom: String,
}

/// `^--[A-Za-z0-9_@/:=.+,-]{1,254}$`: a plain long option, with no spaces, quotes or shell
/// characters, since rack passes it to Bazel as one argument.
fn check_build_flag(s: &str, path: &str) -> Result<(), Error> {
    let ok = s.strip_prefix("--").is_some_and(|t| {
        !t.is_empty() && t.len() <= 254 && t.bytes().all(|c| c.is_ascii_alphanumeric() || b"_@/:=.+,-".contains(&c))
    });
    if ok { Ok(()) } else { Err(field_error(path, format!("{s:?} is not a Bazel option of the form --NAME[=VALUE]"))) }
}

impl ToolchainManifest {
    /// Reads and validates toolchain.json.
    pub fn parse(data: &[u8]) -> Result<ToolchainManifest, Error> {
        let v = parse_document(data, MAX_TOOLCHAIN_MANIFEST_BYTES)?;
        let mut o = as_object(&v, "")?;
        o.schema_version()?;
        let id = o.string("id", &check_version)?;
        let toolchain_module_version = o.string("toolchainModuleVersion", &check_version)?;
        if toolchain_module_version != id {
            return Err(field_error("toolchainModuleVersion", format!("is {toolchain_module_version:?}, not the id {id:?}")));
        }
        let target = o.string("target", &one_of(&[TOOLCHAIN_TARGET, MACOS_ARM64]))?;
        let source_repo = o.string("sourceRepo", &check_https_url)?;
        let source_commit = o.string("sourceCommit", &check_commit)?;
        let patch_set_sha256 = o.string("patchSetSha256", &check_digest)?;
        let deps_lock_sha256 = o.string("depsLockSha256", &check_digest)?;
        let bazel_version = o.string("bazelVersion", &check_bazel)?;
        let compiler_sha256 = o.string("compilerSha256", &check_digest)?;
        let proof_report_sha256 = o.string("proofReportSha256", &check_digest)?;
        let mut to = o.object("tools")?;
        let tools = ToolchainTools {
            bazel: to.string("bazel", &check_relative_path)?,
            rattle: to.string("rattle", &check_relative_path)?,
            antt: to.string("antt", &check_relative_path)?,
        };
        to.done()?;
        let mut bo = o.object("bazel")?;
        let module = bo.string("module", &one_of(&["rattle"]))?;
        let registry = bo.string("registry", &check_relative_path)?;
        let distdir = bo.string("distdir", &check_relative_path)?;
        let (flags, flags_path) = bo.array("buildFlags", MAX_TOOLCHAIN_BUILD_FLAGS)?;
        let mut build_flags = Vec::new();
        for (i, v) in flags.iter().enumerate() {
            build_flags.push(as_string(v, &index(&flags_path, i), &check_build_flag)?);
        }
        bo.done()?;
        let proof_report = o.string("proofReport", &check_relative_path)?;
        let sbom = o.string("sbom", &check_relative_path)?;
        o.done()?;
        Ok(ToolchainManifest {
            id,
            toolchain_module_version,
            target,
            source_repo,
            source_commit,
            patch_set_sha256,
            deps_lock_sha256,
            bazel_version,
            compiler_sha256,
            proof_report_sha256,
            tools,
            bazel: ToolchainBazel { module, registry, distdir, build_flags },
            proof_report,
            sbom,
        })
    }

    /// Checks that the manifest names the same toolchain as a catalog record, field by field, and
    /// names the first field that differs.
    pub fn match_record(&self, r: &ToolchainRecord) -> Result<(), Error> {
        for (name, manifest, record) in [
            ("id", &self.id, &r.id),
            ("toolchainModuleVersion", &self.toolchain_module_version, &r.toolchain_module_version),
            ("target", &self.target, &r.target),
            ("sourceRepo", &self.source_repo, &r.source_repo),
            ("sourceCommit", &self.source_commit, &r.source_commit),
            ("patchSetSha256", &self.patch_set_sha256, &r.patch_set_sha256),
            ("depsLockSha256", &self.deps_lock_sha256, &r.deps_lock_sha256),
            ("bazelVersion", &self.bazel_version, &r.bazel_version),
            ("compilerSha256", &self.compiler_sha256, &r.compiler_sha256),
            ("proofReportSha256", &self.proof_report_sha256, &r.proof_report_sha256),
        ] {
            if manifest != record {
                return Err(field_error(name, format!("is {manifest:?}, but the catalog's record of toolchain {} says {record:?}", r.id)));
            }
        }
        Ok(())
    }

    /// The manifest as a JSON value.
    pub fn value(&self) -> Value {
        Value::obj(vec![
            m("schema", Value::int(1)),
            m("id", Value::str(&self.id)),
            m("toolchainModuleVersion", Value::str(&self.toolchain_module_version)),
            m("target", Value::str(&self.target)),
            m("sourceRepo", Value::str(&self.source_repo)),
            m("sourceCommit", Value::str(&self.source_commit)),
            m("patchSetSha256", Value::str(&self.patch_set_sha256)),
            m("depsLockSha256", Value::str(&self.deps_lock_sha256)),
            m("bazelVersion", Value::str(&self.bazel_version)),
            m("compilerSha256", Value::str(&self.compiler_sha256)),
            m("proofReportSha256", Value::str(&self.proof_report_sha256)),
            m(
                "tools",
                Value::obj(vec![
                    m("bazel", Value::str(&self.tools.bazel)),
                    m("rattle", Value::str(&self.tools.rattle)),
                    m("antt", Value::str(&self.tools.antt)),
                ]),
            ),
            m(
                "bazel",
                Value::obj(vec![
                    m("module", Value::str(&self.bazel.module)),
                    m("registry", Value::str(&self.bazel.registry)),
                    m("distdir", Value::str(&self.bazel.distdir)),
                    m("buildFlags", strings(&self.bazel.build_flags)),
                ]),
            ),
            m("proofReport", Value::str(&self.proof_report)),
            m("sbom", Value::str(&self.sbom)),
        ])
    }
}

/// How an installed toolchain came to be (section 7.6): the signed catalog that named it and the
/// archive it was unpacked from. Only a complete, verified installation has a record.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Install {
    pub id: String,
    pub target: String,
    pub archive_sha256: String,
    pub archive_size_bytes: i64,
    pub catalog_sequence: i64,
    pub catalog_payload_sha256: String,
    pub installed_at: Time,
}

impl Install {
    /// Reads and validates an install record.
    pub fn parse(data: &[u8]) -> Result<Install, Error> {
        let v = parse_document(data, MAX_INSTALL_BYTES)?;
        let mut o = as_object(&v, "")?;
        o.schema_version()?;
        let id = o.string("id", &check_version)?;
        let target = o.string("target", &one_of(&[TOOLCHAIN_TARGET, MACOS_ARM64]))?;
        let archive_sha256 = o.string("archiveSha256", &check_digest)?;
        let archive_size_bytes = o.integer("archiveSizeBytes", 1, MAX_TOOLCHAIN_ARCHIVE_BYTES)?;
        let catalog_sequence = o.integer("catalogSequence", 1, MAX_SAFE_INTEGER)?;
        let catalog_payload_sha256 = o.string("catalogPayloadSha256", &check_digest)?;
        let installed_at = o.time("installedAt")?;
        o.string("status", &one_of(&[INSTALL_STATUS_INSTALLED]))?;
        o.done()?;
        Ok(Install { id, target, archive_sha256, archive_size_bytes, catalog_sequence, catalog_payload_sha256, installed_at })
    }

    /// The record as a JSON value.
    pub fn value(&self) -> Value {
        Value::obj(vec![
            m("schema", Value::int(1)),
            m("id", Value::str(&self.id)),
            m("target", Value::str(&self.target)),
            m("archiveSha256", Value::str(&self.archive_sha256)),
            m("archiveSizeBytes", Value::int(self.archive_size_bytes)),
            m("catalogSequence", Value::int(self.catalog_sequence)),
            m("catalogPayloadSha256", Value::str(&self.catalog_payload_sha256)),
            m("installedAt", Value::str(format_time(self.installed_at))),
            m("status", Value::str(INSTALL_STATUS_INSTALLED)),
        ])
    }
}

/// The lines of a toolchain's files.sha256 that list its bundled Bazel inputs, its registry and its archive folder, in byte
/// order: their SHA-256 is the upstreamInputsSha256 of a lock (section 7.5) and of a platform's file (section 7.4).
pub fn upstream_input_lines(inventory: &str, bazel: &ToolchainBazel) -> String {
    let folders = [&bazel.registry, &bazel.distdir].map(|folder| format!("{folder}/"));
    let listed = |line: &&str| line.get(66..).is_some_and(|path| folders.iter().any(|f| path.starts_with(f)));
    let mut lines: Vec<&str> = inventory.lines().filter(listed).collect();
    lines.sort_unstable();
    lines.into_iter().map(|line| format!("{line}\n")).collect()
}
