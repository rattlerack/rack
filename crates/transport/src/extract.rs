//! Safe extraction of tar.gz archives (S04): only regular files and folders, inside their
//! destination, within limits, all or nothing.

use std::collections::HashMap;
use std::fs::{self, OpenOptions};
use std::io::{self, BufRead, BufReader, Read, Write};
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt};
use std::path::Path;

use flate2::bufread::GzDecoder;
use rack_failure::{Code, Error, Result};
use rack_project::TEMP_PREFIX;
use sha2::{Digest, Sha256};

use crate::cas::{hex, make_temp_dir};

/// Limits bound what an archive may extract to (S04).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Limits {
    /// Bounds the number of entries, folders included.
    pub files: usize,
    /// Bounds the total size of the files.
    pub bytes: u64,
    /// Bounds one file's size.
    pub file_bytes: u64,
}

/// The limits of a toolchain archive: section 11 (N02) allows 8 GiB installed.
pub const TOOLCHAIN_LIMITS: Limits = Limits { files: 200_000, bytes: 8 << 30, file_bytes: 2 << 30 };

/// The limits of a source can archive.
pub const CAN_LIMITS: Limits = Limits { files: 10_000, bytes: 256 << 20, file_bytes: 64 << 20 };

/// One extracted file: its path, slash-separated and relative to the destination, its size and
/// its SHA-256.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct File {
    pub path: String,
    pub size: u64,
    pub sha256: String,
}

const MAX_NAME_BYTES: usize = 4096;

/// The bound on how many folders deep an entry's path may be.
pub(crate) const MAX_DEPTH: usize = 64;

/// The bound on the zero padding after the tar stream: a record of up to 1 MiB (tar's blocking
/// factor of 2048).
const MAX_PADDING: u64 = 1 << 20;

const BLOCK: usize = 512;

pub(crate) fn refuse(msg: impl Into<String>) -> Error {
    Error::new(Code::Integrity, format!("unsafe archive: {}", msg.into()))
}

/// Go's path.Clean, for a relative slash path with no empty, "." or ".." segment: such a path is
/// clean exactly when it neither starts nor ends with a slash.
fn is_clean(name: &str) -> bool {
    !name.starts_with('/') && !name.ends_with('/') && !name.contains("//")
}

/// Validates a member's name and returns it without a trailing slash: relative, clean, valid
/// UTF-8, and free of '\', NUL, "." and "..".
pub(crate) fn entry_name(raw: &[u8], is_dir: bool) -> Result<String> {
    let raw = if is_dir { raw.strip_suffix(b"/").unwrap_or(raw) } else { raw };
    let shown = String::from_utf8_lossy(raw);
    if raw.is_empty() {
        return Err(refuse("an entry has an empty name"));
    }
    if raw.len() > MAX_NAME_BYTES {
        return Err(refuse(format!("an entry's name is longer than {MAX_NAME_BYTES} bytes")));
    }
    let Ok(name) = std::str::from_utf8(raw) else {
        return Err(refuse(format!("entry {shown:?} has a name that is not UTF-8")));
    };
    if name.contains(['\\', '\0']) {
        return Err(refuse(format!("entry {name:?} has a backslash or NUL in its name")));
    }
    if name.starts_with('/') {
        return Err(refuse(format!("entry {name:?} has an absolute path")));
    }
    for segment in name.split('/') {
        if segment.is_empty() || segment == "." || segment == ".." {
            return Err(refuse(format!("entry {name:?} has an empty, '.' or '..' path segment")));
        }
        if segment.len() > 255 {
            return Err(refuse(format!("entry {name:?} has a path segment longer than 255 bytes")));
        }
    }
    if !is_clean(name) {
        return Err(refuse(format!("entry {name:?} is not a clean path")));
    }
    Ok(name.to_string())
}

pub(crate) fn type_name(t: u8) -> String {
    match t {
        b'2' => "symbolic link".into(),
        b'1' => "hard link".into(),
        b'3' => "character device".into(),
        b'4' => "block device".into(),
        b'6' => "FIFO".into(),
        b'S' => "sparse file".into(),
        _ => format!("member of type {}", char::from(t)),
    }
}

/// Unpacks a tar.gz into `dest`, which must not exist. Only regular files and folders are
/// allowed: links, devices, FIFOs and every other kind are refused, as are traversal, absolute
/// and unclean names, duplicate paths (case insensitively), a file where a folder must be, and
/// archives past the limits. When `strip` is set, every entry must lie under that one top
/// folder, which is removed from the paths. The archive is unpacked into a temporary folder
/// beside `dest` that is renamed to `dest` only when every entry passed; on failure nothing
/// remains. It returns every file it wrote.
pub fn extract(archive: impl Read, dest: &Path, limits: Limits, strip: &str) -> Result<Vec<File>> {
    extract_to(archive, dest, limits, strip, true)
}

/// [`extract`], for files that need not outlive a crash of the host: it waits for no disk.
pub fn extract_unsynced(archive: impl Read, dest: &Path, limits: Limits, strip: &str) -> Result<Vec<File>> {
    extract_to(archive, dest, limits, strip, false)
}

fn extract_to(archive: impl Read, dest: &Path, limits: Limits, strip: &str, synced: bool) -> Result<Vec<File>> {
    let sync = |dir: &Path| if synced { rack_project::sync_dir(dir) } else { Ok(()) };
    match fs::symlink_metadata(dest) {
        Ok(_) => return Err(Error::new(Code::Io, format!("{} already exists", dest.display()))),
        Err(e) if e.kind() == io::ErrorKind::NotFound => {}
        Err(e) => return Err(Error::wrap(Code::Io, e, format!("cannot inspect {}", dest.display()))),
    }
    let parent = dest.parent().filter(|p| !p.as_os_str().is_empty()).unwrap_or(Path::new("."));
    let base = dest.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    let temp = make_temp_dir(parent, &format!("{TEMP_PREFIX}{base}-")).map_err(|e| Error::wrap(Code::Io, e, format!("cannot extract into {}", parent.display())))?;
    let done = extract_into(archive, &temp, limits, strip).and_then(|files| sync(&temp).map(|()| files)).and_then(|files| {
        fs::rename(&temp, dest).map_err(|e| Error::wrap(Code::Io, e, format!("cannot move the extracted archive to {}", dest.display())))?;
        Ok(files)
    });
    match done {
        Ok(files) => {
            sync(parent)?;
            Ok(files)
        }
        Err(e) => {
            let _ = rack_project::remove_tree(&temp);
            Err(e)
        }
    }
}

/// Reads the regular file `path` of a tar.gz, of at most `limit` bytes, unpacking nothing; `None`
/// when the archive has none.
pub fn read_member(archive: impl Read, path: &str, limit: u64) -> Result<Option<Vec<u8>>> {
    let malformed = |e: io::Error| refuse(format!("malformed tar data: {e}"));
    let mut tar = tar::Archive::new(GzDecoder::new(BufReader::new(archive)));
    for entry in tar.entries().map_err(malformed)? {
        let entry = entry.map_err(malformed)?;
        if entry.path_bytes().as_ref() != path.as_bytes() || !entry.header().entry_type().is_file() {
            continue;
        }
        if entry.size() > limit {
            return Err(refuse(format!("{path} has {} bytes, more than {limit}", entry.size())));
        }
        let mut data = Vec::new();
        entry.take(limit).read_to_end(&mut data).map_err(malformed)?;
        return Ok(Some(data));
    }
    Ok(None)
}

/// Reads through a plain tar and returns what its regular file `path` holds, of at most `limit`
/// bytes; `None` when it has none. It refuses what [`extract`] refuses of a member: any kind but
/// regular files and folders, a name that could leave its folder, and a file that comes twice.
pub fn read_plain_tar(tar: impl Read, path: &str, limit: u64) -> Result<(Option<Vec<u8>>, Vec<String>)> {
    let malformed = |e: io::Error| refuse(format!("malformed tar data: {e}"));
    let (mut held, mut names) = (None, std::collections::BTreeSet::new());
    for entry in tar::Archive::new(tar).entries().map_err(malformed)? {
        let mut entry = entry.map_err(malformed)?;
        let raw = entry.path_bytes().into_owned();
        let flag = entry.header().entry_type().as_byte();
        if flag != b'5' && flag != b'0' && flag != 0 {
            return Err(refuse(format!("entry {:?} is a {}, and only regular files and directories are allowed", String::from_utf8_lossy(&raw), type_name(flag))));
        }
        let name = entry_name(&raw, flag == b'5')?;
        if flag == b'5' {
            continue;
        }
        if name == path {
            if entry.size() > limit {
                return Err(refuse(format!("{path} has {} bytes, more than {limit}", entry.size())));
            }
            let mut data = Vec::new();
            entry.read_to_end(&mut data).map_err(malformed)?;
            held = Some(data);
        }
        if let Some(name) = names.replace(name) {
            return Err(refuse(format!("entry {name:?} comes twice")));
        }
    }
    Ok((held, names.into_iter().collect()))
}

fn extract_into(archive: impl Read, root: &Path, limits: Limits, strip: &str) -> Result<Vec<File>> {
    // One gzip member is read, no further than its end, so that what follows it can be seen:
    // a second member, which Bazel and GNU tar would read on into, is refused like any other
    // trailing data.
    let mut br = BufReader::new(archive);
    match br.fill_buf() {
        Ok(b) if b.len() >= 2 && b[0] == 0x1f && b[1] == 0x8b => {}
        Ok(_) => return Err(refuse("not gzip data: gzip: invalid header")),
        Err(e) => return Err(refuse(format!("not gzip data: {e}"))),
    }
    let gz = GzDecoder::new(br);
    let mut tar = tar::Archive::new(gz);
    let mut files = Vec::new();
    // Every path, lower-cased, with how the archive spells it and whether it is a folder.
    let mut spelled: HashMap<String, (String, bool)> = HashMap::new();
    let mut total: u64 = 0;
    let mut count = 0usize;
    let entries = tar.entries().map_err(|e| refuse(format!("malformed tar data: {e}")))?;
    for entry in entries {
        let mut entry = entry.map_err(|e| refuse(format!("malformed tar data: {e}")))?;
        count += 1;
        if count > limits.files {
            return Err(refuse(format!("more than {} entries", limits.files)));
        }
        let raw_name = entry.path_bytes().into_owned();
        let shown = String::from_utf8_lossy(&raw_name).into_owned();
        let flag = entry.header().entry_type().as_byte();
        // Go reads the old regular type (NUL) as a folder when its name ends with a slash.
        let is_dir = flag == b'5' || (flag == 0 && raw_name.ends_with(b"/"));
        if !is_dir && flag != b'0' && flag != 0 {
            return Err(refuse(format!("entry {shown:?} is a {}, and only regular files and directories are allowed", type_name(flag))));
        }
        let mut name = entry_name(&raw_name, is_dir)?;
        if !strip.is_empty() {
            if name == strip && is_dir {
                continue;
            }
            match name.strip_prefix(&format!("{strip}/")) {
                Some(rest) => name = rest.to_string(),
                None => return Err(refuse(format!("entry {shown:?} lies outside the archive's top folder {strip:?}"))),
            }
        }
        let depth = name.matches('/').count() + 1;
        if depth > MAX_DEPTH {
            return Err(refuse(format!("entry {shown:?} is {depth} folders deep, more than {MAX_DEPTH}")));
        }
        let key = name.to_lowercase();
        if spelled.contains_key(&key) {
            return Err(refuse(format!("entry {shown:?} repeats a path (paths are compared without case)")));
        }
        spelled.insert(key, (name.clone(), is_dir));
        // Every parent must be a folder, never a file, spelled the same wherever it appears;
        // each one a path implies counts as an entry.
        let mut dir = name.as_str();
        while let Some(i) = dir.rfind('/') {
            dir = &dir[..i];
            let lower = dir.to_lowercase();
            if let Some((seen, folder)) = spelled.get(&lower) {
                if !folder {
                    return Err(refuse(format!("entry {shown:?} lies under {dir:?}, which is a file")));
                }
                if seen != dir {
                    return Err(refuse(format!("entry {shown:?} spells the folder {seen:?} as {dir:?} (paths are compared without case)")));
                }
                continue;
            }
            spelled.insert(lower, (dir.to_string(), true));
            count += 1;
            if count > limits.files {
                return Err(refuse(format!("more than {} entries, with the folders their paths imply", limits.files)));
            }
        }
        let target = root.join(&name);
        if is_dir {
            fs::DirBuilder::new().recursive(true).mode(0o755).create(&target).map_err(|e| Error::wrap(Code::Io, e, format!("cannot make {}", target.display())))?;
            continue;
        }
        let size = entry.size();
        if size > limits.file_bytes {
            return Err(refuse(format!("entry {shown:?} is {size} bytes, more than {}", limits.file_bytes)));
        }
        total += size;
        if total > limits.bytes {
            return Err(refuse(format!("the archive extracts to more than {} bytes", limits.bytes)));
        }
        let folder = target.parent().expect("an entry's target lies inside the root");
        fs::DirBuilder::new().recursive(true).mode(0o755).create(folder).map_err(|e| Error::wrap(Code::Io, e, format!("cannot make {}", folder.display())))?;
        let mode = entry.header().mode().map_err(|e| refuse(format!("malformed tar data: {e}")))?;
        let mode = if mode & 0o111 != 0 { 0o755 } else { 0o644 };
        let sum = write_entry(&target, &mut entry, size, mode)?;
        files.push(File { path: name, size, sha256: sum });
    }
    // Nothing may follow the tar stream's end but its padding: zero bytes, as tar writes to
    // fill its last record. The first end block is read; a second must follow, or nothing.
    let mut gz = tar.into_inner();
    let mut second = [0u8; BLOCK];
    let got = read_full(&mut gz, &mut second).map_err(|e| refuse(format!("malformed tar data: {e}")))?;
    if got != 0 {
        if got < BLOCK {
            return Err(refuse("malformed tar data: unexpected EOF"));
        }
        if second.iter().any(|b| *b != 0) {
            return Err(refuse("malformed tar data: archive/tar: invalid tar header"));
        }
        let mut rest = (&mut gz).take(MAX_PADDING + 1);
        let mut buf = [0u8; 8192];
        let mut padding: u64 = 0;
        loop {
            let n = match rest.read(&mut buf) {
                Ok(0) => break,
                Ok(n) => n,
                Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
                Err(e) => return Err(refuse(format!("data follows the tar stream: {e}"))),
            };
            if buf[..n].iter().any(|b| *b != 0) {
                return Err(refuse("data follows the tar stream: a nonzero byte follows the tar stream"));
            }
            padding += n as u64;
        }
        if padding > MAX_PADDING {
            return Err(refuse(format!("more than {MAX_PADDING} bytes of padding follow the tar stream")));
        }
    }
    // The gzip member ended whole, its trailer checked: nothing may follow it.
    let mut br = gz.into_inner();
    match br.fill_buf() {
        Ok([]) => Ok(files),
        Ok(_) => Err(refuse("data follows the gzip stream")),
        Err(e) => Err(refuse(format!("cannot read past the gzip stream: {e}"))),
    }
}

/// Reads until `buf` is full or the stream ends, returning how much it read.
fn read_full(r: &mut impl Read, buf: &mut [u8]) -> io::Result<usize> {
    let mut n = 0;
    while n < buf.len() {
        match r.read(&mut buf[n..]) {
            Ok(0) => break,
            Ok(k) => n += k,
            Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
            Err(e) => return Err(e),
        }
    }
    Ok(n)
}

pub(crate) fn write_entry(target: &Path, r: &mut impl Read, size: u64, mode: u32) -> Result<String> {
    let shown = target.display();
    let mut f = OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(mode)
        .custom_flags(libc::O_NOFOLLOW)
        .open(target)
        .map_err(|e| Error::wrap(Code::Io, e, format!("cannot write {shown}")))?;
    let mut h = Sha256::new();
    let mut limited = r.take(size);
    let mut buf = vec![0u8; 64 << 10];
    let mut n: u64 = 0;
    loop {
        let got = match limited.read(&mut buf) {
            Ok(0) => break,
            Ok(got) => got,
            Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
            Err(e) => return Err(refuse(format!("cannot read entry {shown}: {e}"))),
        };
        f.write_all(&buf[..got]).map_err(|e| Error::wrap(Code::Io, e, format!("cannot write {shown}")))?;
        h.update(&buf[..got]);
        n += got as u64;
    }
    if n != size {
        return Err(refuse(format!("entry {shown} is truncated: {n} of {size} bytes")));
    }
    Ok(hex(&h.finalize()))
}
