//! A cached package archive, checked against its signed record before Bazel reads it (sections
//! 8.3 and 8.4).

use std::io::Read;
use std::os::unix::fs::DirBuilderExt;
use std::path::Path;

use rack_failure::{Code, Error, Result};
use rack_project::{BUILD_FILE, MANIFEST_FILE, MODULE_FILE};
use rack_schema::{Manifest, PackageRecord, SdkBazel, SdkManifest, SdkTools};

/// The files a package may hold at its root (section 8.4).
const PACKAGE_TOP_FILES: [&str; 7] = [MANIFEST_FILE, "package.json", MODULE_FILE, BUILD_FILE, "LICENSE", "NOTICE", "README.md"];

/// Whether a package may hold a file at `p`: one of its root files, Rattle or Rust source under
/// src/, or AnTT under specs/, proofs/ or lemmas/. A BUILD or .bzl file anywhere else, a build
/// script or any other file is refused: a package brings no rules of its own.
fn allowed_package_path(p: &str) -> bool {
    let Some((top, _)) = p.split_once('/') else {
        return PACKAGE_TOP_FILES.contains(&p);
    };
    let ext = extension(p);
    match top {
        "src" => ext == ".rt" || ext == ".rs",
        "specs" | "proofs" | "lemmas" => ext == ".antt",
        _ => false,
    }
}

/// Go's path.Ext: the suffix from the last '.' of the last element.
fn extension(p: &str) -> &str {
    let base = p.rsplit('/').next().unwrap_or(p);
    base.rfind('.').map_or("", |i| &base[i..])
}

/// What generation reads of an SDK: its id, which is also its module's version, and its module,
/// which the schema fixes as rattle.
pub fn generation_sdk(id: &str) -> SdkManifest {
    SdkManifest {
        id: id.into(),
        sdk_module_version: id.into(),
        target: String::new(),
        source_repo: String::new(),
        source_commit: String::new(),
        patch_set_sha256: String::new(),
        deps_lock_sha256: String::new(),
        bazel_version: String::new(),
        compiler_sha256: String::new(),
        proof_report_sha256: String::new(),
        tools: SdkTools { bazel: String::new(), rattle: String::new(), antt: String::new() },
        bazel: SdkBazel { module: "rattle".into(), registry: String::new(), distdir: String::new(), build_flags: vec![] },
        proof_report: String::new(),
        sbom: String::new(),
    }
}

/// Go's %v of a map[string]string: map[k:v k:v], keys sorted.
pub(crate) fn go_map(m: &std::collections::BTreeMap<String, String>) -> String {
    format!("map[{}]", m.iter().map(|(k, v)| format!("{k}:{v}")).collect::<Vec<_>>().join(" "))
}

/// Checks a cached package archive against its signed record before Bazel reads it (sections
/// 8.3 and 8.4): it unpacks safely under the root folder NAME-VERSION; it holds only what a
/// package may; its rack.json names the record's package, version and dependencies, as a
/// library for an SDK the record supports; and its MODULE.bazel and BUILD.bazel are exactly what
/// rack generates from that rack.json. It fails with INTEGRITY. `archive` is the open file
/// [`rack_transport::Cas::open`] checked against the record's digest, so the bytes checked here
/// are the bytes it checked.
pub fn check_package_archive(archive: impl Read, r: &PackageRecord, scratch: &Path) -> Result<()> {
    let key = rack_registry::key(&r.name, &r.version);
    let bad = |message: String| Error::new(Code::Integrity, format!("package {key} {message}")).with("package", key.clone());
    let dest = temp_path(scratch, "package-")?;
    let result = (|| {
        let files = rack_transport::extract(archive, &dest, rack_transport::PACKAGE_LIMITS, &format!("{}-{}", r.name, r.version))
            .map_err(|e| Error::wrap(e.code, e, format!("package {key} does not unpack safely")).with("package", key.clone()))?;
        for file in &files {
            if !allowed_package_path(&file.path) {
                return Err(bad(format!("holds {}, which a package may not", file.path)));
            }
        }
        let read = |name: &str| std::fs::read(dest.join(name)).map_err(|_| bad(format!("has no {name}")));
        let m = Manifest::parse(&read(MANIFEST_FILE)?).map_err(|e| Error::wrap(Code::Integrity, e, format!("package {key} has an invalid rack.json")).with("package", key.clone()))?;
        if m.name != r.name || m.version != r.version {
            return Err(bad(format!("calls itself {}@{}", m.name, m.version)));
        }
        if m.kind != "lib" {
            return Err(bad("is not a library".into()));
        }
        if m.dependencies != r.dependencies {
            return Err(bad(format!("declares dependencies {}, but its signed record says {}", go_map(&m.dependencies), go_map(&r.dependencies))));
        }
        if !r.supported_sdks.contains(&m.sdk) {
            return Err(bad(format!("was prepared for SDK {}, which its record does not list", m.sdk)));
        }
        let want_module = rack_project::generate_module(&m, &generation_sdk(&m.sdk))?;
        let want_build = rack_project::generate_build(&m)?;
        for (name, want) in [(BUILD_FILE, want_build), (MODULE_FILE, want_module)] {
            if read(name)? != want {
                return Err(bad(format!("has a {name} that is not what rack generates from its rack.json")));
            }
        }
        Ok(())
    })();
    let _ = rack_project::remove_tree(&dest);
    result
}

/// A path for a new temporary folder in `parent`, which does not exist yet.
pub(crate) fn temp_path(parent: &Path, stem: &str) -> Result<std::path::PathBuf> {
    let dir = temp_dir(parent, stem)?;
    std::fs::remove_dir(&dir).map_err(|e| Error::wrap(Code::Io, e, format!("cannot use {}", dir.display())))?;
    Ok(dir)
}

/// A new folder in `parent`, private to this user whatever the umask, named with rack's temporary
/// prefix and `stem`.
pub(crate) fn temp_dir(parent: &Path, stem: &str) -> Result<std::path::PathBuf> {
    for attempt in 0u32..10_000 {
        let nonce = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.subsec_nanos()).unwrap_or(0) ^ (std::process::id() << 8) ^ attempt;
        let dir = parent.join(format!("{}{stem}{nonce:08x}", rack_project::TEMP_PREFIX));
        match std::fs::DirBuilder::new().mode(0o700).create(&dir) {
            Ok(()) => return Ok(dir),
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(Error::wrap(Code::Io, e, format!("cannot make a folder in {}", parent.display()))),
        }
    }
    Err(Error::new(Code::Io, format!("cannot make a folder in {}: no free name", parent.display())))
}
