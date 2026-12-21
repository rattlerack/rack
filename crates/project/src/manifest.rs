//! The project's own documents (specification section 7.6): rack.json and rack.lock, written in
//! RFC 8785 canonical form and read bounded.

use std::fs;
use std::io;
use std::path::Path;

use rack_failure::{Code, Error, Result};
use rack_schema::{Lock, Manifest};
use sha2::{Digest, Sha256};

/// The project's manifest.
pub const MANIFEST_FILE: &str = "rack.json";
/// The project's lock.
pub const LOCK_FILE: &str = "rack.lock";

/// The lowercase hex SHA-256 of `data`.
pub fn sha256(data: &[u8]) -> String {
    Sha256::digest(data).iter().map(|b| format!("{b:02x}")).collect()
}

/// rack.json's bytes: the manifest in RFC 8785 canonical form, which is how rack writes it and
/// what manifestSha256 hashes. The manifest is validated first: an invalid one fails with
/// INVALID_MANIFEST, its cause the schema's error naming the field.
pub fn encode_manifest(m: &Manifest) -> Result<Vec<u8>> {
    let data = rack_schema::canonical(&m.value()).map_err(|e| Error::wrap(Code::Internal, e, "cannot encode the manifest"))?;
    Manifest::parse(&data).map_err(|e| Error::wrap(Code::InvalidManifest, e, "rack.json would be invalid"))?;
    Ok(data)
}

/// The hex SHA-256 of the manifest's canonical form (section 7.5's manifestSha256), whatever
/// spacing the file on disk has.
pub fn manifest_sha256(m: &Manifest) -> Result<String> {
    Ok(sha256(&encode_manifest(m)?))
}

/// Reads and validates the rack.json of the project in `dir`. A folder without one fails with
/// INVALID_ARGUMENT, as no project is there; an invalid one with INVALID_MANIFEST, naming the
/// field.
pub fn read_manifest(dir: &Path) -> Result<Manifest> {
    let path = dir.join(MANIFEST_FILE);
    let Some(data) = read_bounded(&path, rack_schema::MAX_MANIFEST_BYTES as u64)? else {
        return Err(Error::new(
            Code::InvalidArgument,
            format!("{} has no {MANIFEST_FILE}: run rack in a project's folder, or create one with `rack init`", dir.display()),
        ));
    };
    Manifest::parse(&data).map_err(|e| Error::wrap(Code::InvalidManifest, e, format!("{} is invalid", path.display())).with("file", MANIFEST_FILE))
}

/// Reads a regular file of at most `limit` bytes; `None` when it does not exist. A link, or any
/// other kind of file, is refused: a project's documents are its own files. A file past the
/// limit fails with INVALID_MANIFEST.
pub fn read_bounded(path: &Path, limit: u64) -> Result<Option<Vec<u8>>> {
    let shown = path.display();
    let info = match fs::symlink_metadata(path) {
        Ok(info) => info,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(Error::wrap(Code::Io, e, format!("cannot read {shown}"))),
    };
    if !info.is_file() {
        return Err(Error::new(Code::Io, format!("{shown} is not a regular file")));
    }
    if info.len() > limit {
        return Err(Error::new(Code::InvalidManifest, format!("{shown} has {} bytes, more than {limit}", info.len())));
    }
    let data = match fs::read(path) {
        Ok(data) => data,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(Error::wrap(Code::Io, e, format!("cannot read {shown}"))),
    };
    if data.len() as u64 > limit {
        return Err(Error::new(Code::InvalidManifest, format!("{shown} has more than {limit} bytes")));
    }
    Ok(Some(data))
}

/// rack.lock's bytes: the lock in RFC 8785 canonical form, so that the same manifest and
/// catalog snapshot always give the same bytes (section 8.2). The lock is validated first.
pub fn encode_lock(l: &Lock) -> Result<Vec<u8>> {
    let data = rack_schema::canonical(&l.value()).map_err(|e| Error::wrap(Code::Internal, e, "cannot encode the lock"))?;
    Lock::parse(&data).map_err(|e| Error::wrap(Code::Internal, e, "the lock would be invalid"))?;
    Ok(data)
}

/// Reads the project's rack.lock, with its bytes: `None` when there is none. An invalid lock is
/// a stale lock: it fails with STALE_LOCK, naming the field, and rack lock replaces it.
pub fn read_lock(dir: &Path) -> Result<Option<(Lock, Vec<u8>)>> {
    let path = dir.join(LOCK_FILE);
    let data = match read_bounded(&path, rack_schema::MAX_LOCK_BYTES as u64) {
        Ok(Some(data)) => data,
        Ok(None) => return Ok(None),
        Err(e) if e.code == Code::InvalidManifest => {
            return Err(Error::wrap(Code::StaleLock, e, format!("{} is too large", path.display())).with("file", LOCK_FILE));
        }
        Err(e) => return Err(e),
    };
    let l = Lock::parse(&data).map_err(|e| Error::wrap(Code::StaleLock, e, format!("{} is invalid: run `rack lock`", path.display())).with("file", LOCK_FILE))?;
    Ok(Some((l, data)))
}
