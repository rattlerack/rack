//! An author's candidate submission (rack can prepare; sections 8.2 and 8.4, F13).

use std::fs;
use std::path::{Path, PathBuf};

use rack_failure::{Code, Error, Result};
use rack_schema::{SdkManifest, Submission};

use crate::archive::{archive_name, file_hashes, pack};
use crate::policy::check_can;
use crate::review::{SOURCE_DIR, SUBMISSION_FILE};
use crate::snapshot::prepare_out;
use crate::state::create_file;
use crate::tree::{Tree, read_dir};

/// Reads a library project's can tree: every file but its lock, .rack/, .git/ and
/// .gitignore, which are the project's own and not its can's.
pub fn read_project(dir: &Path) -> Result<Tree> {
    read_dir(dir, &|rel: &str| matches!(rel, rack_project::LOCK_FILE | ".rack" | ".git" | ".gitignore"))
}

/// What rack can prepare made.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Prepared {
    pub archive_path: PathBuf,
    pub manifest_path: PathBuf,
    pub sha256: String,
}

/// Makes a library's candidate submission (sections 8.2 and 8.4, F13) from its can tree,
/// checked with the SDK it selects, whose lock has the digest `lock_sha256`: the canonical
/// archive, submission.json, and source/, the exact files packed, which the author submits with
/// submission.json. `out` must not exist or be empty.
pub fn prepare(t: &Tree, sdk: &SdkManifest, lock_sha256: &str, out: &Path) -> Result<Prepared> {
    let can = check_can(t, sdk)?;
    let m = &can.manifest;
    let archive = pack(&m.name, &m.version, t)?;
    let sub = Submission {
        name: m.name.clone(),
        version: m.version.clone(),
        archive_sha256: rack_project::sha256(&archive),
        size_bytes: archive.len() as i64,
        sdk_id: sdk.id.clone(),
        manifest_sha256: rack_project::manifest_sha256(m)?,
        lock_sha256: lock_sha256.to_string(),
        author_metadata: can.metadata.clone(),
        source_file_hashes: file_hashes(t),
    };
    let data = rack_schema::canonical(&sub.value()).map_err(|e| Error::wrap(Code::Internal, e, "cannot encode submission.json"))?;
    Submission::parse(&data).map_err(|e| Error::wrap(Code::Internal, e, "submission.json would be invalid"))?;
    prepare_out(out)?;
    let res = Prepared {
        archive_path: out.join(archive_name(&m.name, &m.version, &sub.archive_sha256)),
        manifest_path: out.join(SUBMISSION_FILE),
        sha256: sub.archive_sha256.clone(),
    };
    for f in &t.files {
        let target = out.join(SOURCE_DIR).join(&f.path);
        let parent = target.parent().unwrap_or(out);
        fs::create_dir_all(parent).map_err(|e| Error::wrap(Code::Io, e, format!("cannot create {}", parent.display())))?;
        create_file(&target, &f.data, 0o644)?;
    }
    create_file(&res.archive_path, &archive, 0o644)?;
    create_file(&res.manifest_path, &data, 0o644)?;
    Ok(res)
}
