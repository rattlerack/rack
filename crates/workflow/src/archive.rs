//! A cached can archive, checked against its signed record before Bazel reads it (sections
//! 8.3 and 8.4).

use std::io::Read;
use std::os::unix::fs::DirBuilderExt;
use std::path::Path;

use rack_failure::{Code, Error, Result};
use rack_project::{BUILD_FILE, MANIFEST_FILE, MODULE_FILE, Workspace};
use rack_schema::{Manifest, CanRecord, ReadFrom, ToolchainBazel, ToolchainManifest, ToolchainTools};

/// What generation reads of a toolchain: its id, which is also its module's version, and its module,
/// which the schema fixes as rattle.
pub fn generation_toolchain(id: &str) -> ToolchainManifest {
    ToolchainManifest {
        id: id.into(),
        toolchain_module_version: id.into(),
        target: String::new(),
        source_repo: String::new(),
        source_commit: String::new(),
        patch_set_sha256: String::new(),
        deps_lock_sha256: String::new(),
        bazel_version: String::new(),
        compiler_sha256: String::new(),
        proof_report_sha256: String::new(),
        tools: ToolchainTools { bazel: String::new(), rattle: String::new(), antt: String::new() },
        bazel: ToolchainBazel { module: "rattle".into(), registry: String::new(), distdir: String::new(), build_flags: vec![] },
        proof_report: String::new(),
        sbom: String::new(),
    }
}

/// Go's %v of a map[string]string: map[k:v k:v], keys sorted.
pub(crate) fn go_map(m: &std::collections::BTreeMap<String, String>) -> String {
    format!("map[{}]", m.iter().map(|(k, v)| format!("{k}:{v}")).collect::<Vec<_>>().join(" "))
}

/// Checks a cached can archive against its signed record before Bazel reads it (sections
/// 8.3 and 8.4): it unpacks safely under the root folder NAME-VERSION; it holds only what a
/// can may; its rack.toml names the record's can, version and dependencies, as a
/// library for a toolchain the record supports, a program being refused with RESOLUTION; and its MODULE.bazel and BUILD.bazel are exactly what
/// rack generates from that rack.toml. It fails with INTEGRITY. `archive` is the open file
/// [`rack_transport::Cas::open`] checked against the record's digest, so the bytes checked here
/// are the bytes it checked.
pub fn check_can_archive(archive: impl Read, r: &CanRecord, scratch: &Path) -> Result<CanFacts> {
    let dest = temp_path(scratch, "can-")?;
    let result = unpack_can(archive, r, &dest).and_then(|facts| match facts.manifest.kind.as_str() {
        "lib" => Ok(facts),
        _ => Err(is_program(r)),
    });
    let _ = rack_project::remove_tree(&dest);
    result
}

/// What rack reads of a can whose archive it checks.
#[derive(Debug, Clone)]
pub struct CanFacts {
    pub manifest: Manifest,
    pub shown: rack_project::Shown,
    /// What its BUILD.bazel says of the foreign code below it.
    pub named: rack_project::Linked,
}

/// What is known of the cans of a graph, by name.
pub type Cans = std::collections::BTreeMap<String, CanFacts>;

/// The foreign code of each of these cans, with that of the cans that it is made of. What its build script uses is no part of it.
pub(crate) fn foreign_code_of(cans: &Cans) -> rack_project::CanCode {
    let of = |name: &String| {
        let (mut found, mut met, mut next) = (rack_project::Foreign::default(), std::collections::BTreeSet::new(), vec![name.clone()]);
        while let Some((name, can)) = next.pop().and_then(|n| cans.get_key_value(&n)) {
            if met.insert(name) {
                found.add(name, can.shown);
                next.extend(can.manifest.is_made_of(ReadFrom::Registry).cloned());
            }
        }
        (name.clone(), found)
    };
    cans.keys().map(of).collect()
}

/// The refusal of a program where a library is needed.
pub(crate) fn is_program(r: &CanRecord) -> Error {
    let key = rack_registry::key(&r.name, &r.version);
    Error::new(Code::Resolution, format!("{key} is a program, and a project is built from libraries alone")).with("can", key).hint(format!("`rack install {}` installs it", r.name))
}

/// The kind of a can, `lib` or `bin`, which its rack.toml in the archive says and the catalog does not.
pub(crate) fn kind_of(archive: impl Read, r: &CanRecord) -> Result<String> {
    let at = format!("{}-{}/{MANIFEST_FILE}", r.name, r.version);
    let (text, _) = rack_transport::read_plain_tar(flate2::read::GzDecoder::new(archive), &at, rack_schema::MAX_MANIFEST_BYTES as u64)?;
    let text = text.ok_or_else(|| bad(r, format!("has no {MANIFEST_FILE}")))?;
    manifest_of(&text, r).map(|m| m.kind)
}

/// Reads a can's rack.toml. A key that this rack does not know is no fault of the can's: a newer rack brought it.
fn manifest_of(text: &[u8], r: &CanRecord) -> Result<Manifest> {
    Manifest::parse(text).map_err(|e| {
        let unknown = e.is_unknown_field();
        let key = rack_registry::key(&r.name, &r.version);
        let refused = Error::wrap(Code::Integrity, e, format!("can {key} has an invalid {MANIFEST_FILE}")).with("can", key);
        if unknown { refused.hint(NEWER_RACK) } else { refused }
    })
}

/// How to get a rack that may know a key that this one does not.
const NEWER_RACK: &str = "a newer rack may know that key: update rack with apt or Homebrew if one of them installed it, and otherwise with `rack self update`";

fn bad(r: &CanRecord, message: impl std::fmt::Display) -> Error {
    let key = rack_registry::key(&r.name, &r.version);
    Error::new(Code::Integrity, format!("can {key} {message}")).with("can", key)
}

/// Unpacks a can archive into the new folder `dest`, checked as [`check_can_archive`] does, whatever its kind, and returns
/// what is read of it. What a failure leaves of the folder is not a can. Which foreign code its BUILD.bazel names of the cans below it is
/// taken as it says: whether it is so is told where those are at hand.
pub(crate) fn unpack_can(archive: impl Read, r: &CanRecord, dest: &Path) -> Result<CanFacts> {
    let key = rack_registry::key(&r.name, &r.version);
    let bad = |message: String| bad(r, message);
    let files = rack_transport::extract(archive, dest, rack_transport::CAN_LIMITS, &format!("{}-{}", r.name, r.version))
        .map_err(|e| Error::wrap(e.code, e, format!("can {key} does not unpack safely")).with("can", key.clone()))?;
    let script = files.iter().any(|file| file.path == rack_project::SCRIPT_FILE);
    for file in &files {
        if rack_publish::check_path(&file.path, script).is_err() {
            return Err(bad(format!("holds {}, which a can may not", file.path)));
        }
    }
    let read = |name: &str| std::fs::read(dest.join(name)).map_err(|_| bad(format!("has no {name}")));
    let m = manifest_of(&read(MANIFEST_FILE)?, r)?;
    if m.name != r.name || m.version != r.version {
        return Err(bad(format!("calls itself {}@{}", m.name, m.version)));
    }
    let asked = m.asks(ReadFrom::Registry);
    if asked != r.dependencies {
        return Err(bad(format!("declares dependencies {}, but its signed record says {}", go_map(&asked), go_map(&r.dependencies))));
    }
    if !r.supported_toolchains.contains(&m.toolchain) {
        return Err(bad(format!("was prepared for toolchain {}, which its record does not list", m.toolchain)));
    }
    if let Some(why) = rack_project::links_without_script(&m, script) {
        return Err(bad(format!("has an invalid rack.toml: {why}")));
    }
    let want_module = rack_project::generate_module(&m, &generation_toolchain(&m.toolchain))?;
    let shown = rack_project::project_shows(dest)?;
    let named = rack_project::Linked::named_in(&read(BUILD_FILE)?);
    let want_build = Workspace::build_of_package(&m, dest, &Default::default(), |linked| linked.extend_beyond(&|name| name == m.name, &named))
        .map_err(|e| Error::wrap(Code::Integrity, e, format!("can {key} is no package that rack builds")).with("can", key.clone()))?;
    for (name, want) in [(BUILD_FILE, want_build), (MODULE_FILE, want_module)] {
        if read(name)? != want {
            return Err(bad(format!("has a {name} that is not what rack generates from its rack.toml and sources")));
        }
    }
    Ok(CanFacts { manifest: m, shown, named })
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
