//! rack's registry client (specification sections 8.3 and D05): a verified signed catalog
//! turned into what Bazel resolves from, a standard Bzlmod index registry of the can
//! releases a resolution may read, served from local files; the policy checks around Bazel's
//! own resolution; and search. Bazel's minimal version selection chooses the versions; rack only
//! decides which signed releases Bazel may see, and validates what Bazel chose.

use std::collections::BTreeMap;
use std::fs;
use std::io;
use std::os::unix::fs::{DirBuilderExt, PermissionsExt};
use std::path::Path;

use rack_failure::{Code, Error, Result};
use rack_schema::names::module_name;
use rack_schema::{CanRecord, ToolchainManifest, Value, m};

mod discover;
mod graph;
mod search;
mod words;

pub use discover::{Catalogs, Discovery, MAX_DISCOVERED, Mode, ROOT_REQUESTER, Request, RootMember, Roots, discover, walk, wanted_of};
pub use graph::{Graph, ROOT_KEY, Upstream, bundled_upstream, check_graph, parse_graph};
pub use search::{Hit, InfoArchive, InfoResult, InfoVersion, MAX_QUERY_BYTES, MAX_SEARCH_RESULTS, NOT_REVIEWED, ProofReport, SearchResult, check_query, info, search};

/// A can release the registry exposes, with the state Bazel is told it has: a yanked
/// release is listed among metadata.json's yanked_versions.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Release {
    pub record: CanRecord,
    pub yanked: bool,
}

/// A release's name@version.
pub fn key(name: &str, version: &str) -> String {
    format!("{name}@{version}")
}

fn parts(version: &str) -> [u64; 3] {
    let mut out = [0; 3];
    for (o, p) in out.iter_mut().zip(version.split('.')) {
        *o = p.parse().unwrap_or_else(|_| panic!("{version:?} is not a canonical version"));
    }
    out
}

/// A canonical version's major number, which is its module's compatibility_level: Bazel
/// refuses a graph that asks for two of them.
pub fn major(version: &str) -> u64 {
    parts(version)[0]
}

/// Orders canonical versions numerically.
pub fn compare_versions(a: &str, b: &str) -> std::cmp::Ordering {
    parts(a).cmp(&parts(b))
}

/// Go's %q of a name or version the schema has bounded to printable ASCII; anything else is a
/// defect.
fn go_quote(s: &str) -> String {
    let mut out = String::from("\"");
    for c in s.chars() {
        assert!((' '..='~').contains(&c), "a generated module file cannot hold {s:?}");
        if c == '"' || c == '\\' {
            out.push('\\');
        }
        out.push(c);
    }
    out.push('"');
    out
}

/// A release's MODULE.bazel in the registry, generated from its signed record and never taken
/// from the can (section 8.3): its name, version and compatibility level (its major
/// version), the toolchain's rattle module, and its declared minimum versions, sorted.
pub fn module_file(r: &CanRecord, toolchain: &ToolchainManifest) -> Vec<u8> {
    let mut b = format!(
        "module(\n    name = {},\n    version = {},\n    compatibility_level = {},\n)\n\n",
        go_quote(&module_name(&r.name)),
        go_quote(&r.version),
        major(&r.version)
    );
    b.push_str(&format!("bazel_dep(name = {}, version = {})\n", go_quote(&toolchain.bazel.module), go_quote(&toolchain.toolchain_module_version)));
    for (name, version) in &r.dependencies {
        b.push_str(&format!("bazel_dep(name = {}, version = {}, repo_name = {})\n", go_quote(&module_name(name)), go_quote(version), go_quote(name)));
    }
    b.into_bytes()
}

/// Bazel's integrity string for a hex SHA-256: sha256- and the base64 of the raw digest.
pub fn sri(hex_digest: &str) -> std::result::Result<String, String> {
    let bad = || format!("{hex_digest:?} is not a SHA-256 digest");
    if hex_digest.len() != 64 {
        return Err(bad());
    }
    let raw = (0..32).map(|i| u8::from_str_radix(&hex_digest[2 * i..2 * i + 2], 16)).collect::<std::result::Result<Vec<u8>, _>>().map_err(|_| bad())?;
    Ok(format!("sha256-{}", rack_schema::base64::encode(&raw)))
}

/// Where Bazel reads a release's archive: the file in the content-addressed cache that
/// `cas_dir` names (a folder inside the sandbox).
pub fn archive_url(cas_dir: &str, digest: &str) -> String {
    format!("file://{cas_dir}/sha256/{digest}")
}

/// A release's source.json: an archive whose integrity is its signed digest, read from the
/// cache, with the root folder NAME-VERSION stripped. No overlay, patch or repository rule.
pub fn source_file(r: &CanRecord, cas_dir: &str) -> Result<Vec<u8>> {
    let integrity = sri(&r.archive.sha256).map_err(|e| Error::wrap(Code::Internal, io::Error::other(e), format!("release {} has no valid digest", key(&r.name, &r.version))))?;
    let v = Value::obj(vec![
        m("type", Value::str("archive")),
        // A cache entry's name has no suffix to tell Bazel its type.
        m("archive_type", Value::str("tar.gz")),
        m("url", Value::str(archive_url(cas_dir, &r.archive.sha256))),
        m("integrity", Value::str(integrity)),
        m("strip_prefix", Value::str(format!("{}-{}", r.name, r.version))),
    ]);
    rack_schema::canonical(&v).map_err(|e| Error::wrap(Code::Internal, e, "cannot encode source.json"))
}

/// A release's source.json where rack has unpacked its archive for this build, as it does for a can with a build script, beside whose files it lays
/// what that left: the folder, by the path that Bazel finds it at.
fn unpacked_file(path: &str) -> Result<Vec<u8>> {
    let v = Value::obj(vec![m("type", Value::str("local_path")), m("path", Value::str(path))]);
    rack_schema::canonical(&v).map_err(|e| Error::wrap(Code::Internal, e, "cannot encode source.json"))
}

/// A module's metadata.json: its exposed versions in ascending order, and those yanked with
/// their reasons.
fn metadata_file(homepage: &str, releases: &mut [&Release]) -> Result<Vec<u8>> {
    releases.sort_by(|a, b| compare_versions(&a.record.version, &b.record.version));
    let versions = releases.iter().map(|r| Value::str(&r.record.version)).collect();
    let yanked: BTreeMap<String, String> =
        releases.iter().filter(|r| r.yanked).map(|r| (r.record.version.clone(), r.record.reason.clone().unwrap_or_else(|| "yanked".into()))).collect();
    let v = Value::obj(vec![
        m("homepage", Value::str(homepage)),
        m("maintainers", Value::arr(vec![])),
        m("versions", Value::arr(versions)),
        m("yanked_versions", rack_schema::string_map(&yanked)),
    ]);
    rack_schema::canonical(&v).map_err(|e| Error::wrap(Code::Internal, e, "cannot encode metadata.json"))
}

fn module_path(name: &str, version: &str, file: &str) -> String {
    format!("modules/{}/{version}/{file}", module_name(name))
}

/// Where Bazel reads the releases of a registry: each from its archive in the content-addressed cache, or, of those that are unpacked, by
/// their names and versions ([`key`]), from its folder.
#[derive(Debug, Clone, Default)]
pub struct Sources<'a> {
    /// The cache's folder, inside the sandbox.
    pub cas_dir: &'a str,
    pub unpacked: BTreeMap<String, String>,
}

/// A registry's files, by slash path relative to its root.
pub fn files(releases: &[Release], toolchain: &ToolchainManifest, sources: &Sources) -> Result<BTreeMap<String, Vec<u8>>> {
    let mut files = BTreeMap::from([("bazel_registry.json".to_string(), b"{}".to_vec())]);
    let mut by_name: BTreeMap<&str, Vec<&Release>> = BTreeMap::new();
    for r in releases {
        let path = module_path(&r.record.name, &r.record.version, "MODULE.bazel");
        if files.contains_key(&path) {
            return Err(Error::new(Code::Internal, format!("release {} is given twice", key(&r.record.name, &r.record.version))));
        }
        files.insert(path, module_file(&r.record, toolchain));
        files.insert(module_path(&r.record.name, &r.record.version, "source.json"), match sources.unpacked.get(&key(&r.record.name, &r.record.version)) {
            Some(path) => unpacked_file(path)?,
            None => source_file(&r.record, sources.cas_dir)?,
        });
        by_name.entry(&r.record.name).or_default().push(r);
    }
    for (name, mut rs) in by_name {
        // Every release of a can names the same homepage only if its author kept it; the
        // newest one's stands for the module.
        let newest = rs.iter().map(|r| &r.record).max_by(|a, b| compare_versions(&a.version, &b.version)).expect("a can listed has a release");
        let homepage = newest.homepage.clone();
        let meta = metadata_file(&homepage, &mut rs).map_err(|e| Error::wrap(Code::Internal, e, format!("cannot write {name}'s metadata")))?;
        files.insert(format!("modules/{}/metadata.json", module_name(name)), meta);
    }
    Ok(files)
}

/// Writes the registry of releases to `dir`, which must not exist: assembled in a temporary
/// folder beside it and renamed into place whole.
pub fn materialize(dir: &Path, releases: &[Release], toolchain: &ToolchainManifest, sources: &Sources) -> Result<()> {
    let files = files(releases, toolchain, sources)?;
    match fs::symlink_metadata(dir) {
        Ok(_) => return Err(Error::new(Code::Io, format!("{} already exists", dir.display()))),
        Err(e) if e.kind() == io::ErrorKind::NotFound => {}
        Err(e) => return Err(Error::wrap(Code::Io, e, format!("cannot inspect {}", dir.display()))),
    }
    let parent = dir.parent().filter(|p| !p.as_os_str().is_empty()).unwrap_or(Path::new("."));
    let base = dir.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    let temp = temp_dir(parent, &format!("{}{base}-", rack_project::TEMP_PREFIX)).map_err(|e| Error::wrap(Code::Io, e, format!("cannot write the registry beside {}", dir.display())))?;
    let written = (|| -> io::Result<()> {
        for (rel, data) in &files {
            let file = temp.join(rel);
            fs::DirBuilder::new().recursive(true).mode(0o755).create(file.parent().expect("a registry file lies in a folder"))?;
            use std::io::Write;
            use std::os::unix::fs::OpenOptionsExt;
            fs::OpenOptions::new().write(true).create_new(true).mode(0o644).open(&file)?.write_all(data)?;
        }
        fs::set_permissions(&temp, fs::Permissions::from_mode(0o755))
    })();
    if let Err(e) = written {
        let _ = rack_project::remove_tree(&temp);
        return Err(Error::wrap(Code::Io, e, "cannot write the registry"));
    }
    if let Err(e) = fs::rename(&temp, dir) {
        let _ = rack_project::remove_tree(&temp);
        return Err(Error::wrap(Code::Io, e, format!("cannot move the registry to {}", dir.display())));
    }
    Ok(())
}

/// Makes a new folder `dir/<prefix><random>`, as Go's os.MkdirTemp does.
fn temp_dir(dir: &Path, prefix: &str) -> io::Result<std::path::PathBuf> {
    use std::hash::{BuildHasher, Hasher};
    loop {
        let n = std::collections::hash_map::RandomState::new().build_hasher().finish();
        let path = dir.join(format!("{prefix}{n}"));
        match fs::DirBuilder::new().mode(0o700).create(&path) {
            Ok(()) => return Ok(path),
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(e),
        }
    }
}

#[cfg(test)]
mod graph_test;
#[cfg(test)]
mod registry_test;
#[cfg(test)]
mod search_test;
