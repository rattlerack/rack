//! Unpacking an archive that a project names with its digest: a compiler, or a library's sources. Unlike [`crate::extract`], which takes
//! only what rack's own archives have, it takes links too, and names that differ only in case, as such archives have both. Nothing
//! that it makes lies, or leads, outside its folder.

use std::collections::HashMap;
use std::fs;
use std::io::{self, BufReader, Read};
use std::os::unix::fs::{DirBuilderExt, PermissionsExt, symlink};
use std::path::Path;

use flate2::bufread::MultiGzDecoder;
use lzma_rust2::XzReader;
use rack_failure::{Code, Error, Result};

use crate::extract::{Limits, MAX_DEPTH, entry_name, refuse, type_name, write_entry};

/// The limits of one download, unpacked: a compiler with its libraries takes half a gigabyte.
pub const DOWNLOAD_LIMITS: Limits = Limits { files: 400_000, bytes: 16 << 30, file_bytes: 4 << 30 };

/// What lies at a path that an entry gave.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Made {
    Folder,
    File,
    Link,
}

/// Where a link may lead: from its own folder up, no further than the top, and then down by plain names. What it passes on the way
/// down may be a link again, which this holds for too.
fn check_target(shown: &str, depth: usize, target: &[u8]) -> Result<()> {
    let text = std::str::from_utf8(target).map_err(|_| refuse(format!("entry {shown:?} leads to a name that is not UTF-8")))?;
    let out = || refuse(format!("entry {shown:?} is a link to {text:?}, which leads out of the archive, or may"));
    let parts: Vec<&str> = text.split('/').filter(|p| !p.is_empty() && *p != ".").collect();
    let up = parts.iter().take_while(|p| **p == "..").count();
    if text.starts_with('/') || text.is_empty() || text.contains('\0') || up > depth || parts[up..].contains(&"..") {
        return Err(out());
    }
    Ok(())
}

/// Unpacks the archive into `root`, a new and empty folder. `name` is the file's, whose ending says how it is compressed. Its files can
/// then be read and started, and not written.
pub(crate) fn unpack(archive: impl Read, name: &str, root: &Path, limits: Limits) -> Result<()> {
    let plain = BufReader::new(archive);
    if name.ends_with(".xz") { unpack_tar(XzReader::new(plain, true), root, limits) } else { unpack_tar(MultiGzDecoder::new(plain), root, limits) }
}

fn unpack_tar(plain: impl Read, root: &Path, limits: Limits) -> Result<()> {
    let malformed = |e: io::Error| refuse(format!("malformed data: {e}"));
    let failed = |what: &str, at: &Path| {
        let what = format!("cannot {what} {}", at.display());
        move |e: io::Error| Error::wrap(Code::Io, e, what)
    };
    let make = |dir: &Path| fs::DirBuilder::new().recursive(true).mode(0o755).create(dir).map_err(failed("make", dir));
    let mut tar = tar::Archive::new(plain);
    let mut made: HashMap<String, Made> = HashMap::new();
    let mut total = 0u64;
    for entry in tar.entries().map_err(malformed)? {
        let mut entry = entry.map_err(malformed)?;
        let flag = entry.header().entry_type().as_byte();
        // What says something of the whole archive, such as the commit it is of, is no file of it.
        if flag == b'g' {
            continue;
        }
        let raw = entry.path_bytes().into_owned();
        let shown = String::from_utf8_lossy(&raw).into_owned();
        let is_dir = flag == b'5' || (flag == 0 && raw.ends_with(b"/"));
        // Many archives name all that they have from `./` on.
        let from_dot = |raw: &[u8]| raw.strip_prefix(b"./").unwrap_or(raw).to_vec();
        let raw = from_dot(&raw);
        if is_dir && (raw.is_empty() || raw == b".") {
            continue;
        }
        let name = entry_name(&raw, is_dir)?;
        let depth = name.matches('/').count();
        if depth >= MAX_DEPTH {
            return Err(refuse(format!("entry {shown:?} is more than {MAX_DEPTH} folders deep")));
        }
        // Every folder above is one, and never a link, so that nothing is written through one.
        for (i, _) in name.match_indices('/') {
            if *made.entry(name[..i].to_string()).or_insert(Made::Folder) != Made::Folder {
                return Err(refuse(format!("entry {shown:?} lies under {:?}, which is no folder", &name[..i])));
            }
        }
        let kind = match flag {
            _ if is_dir => Made::Folder,
            0 | b'0' | b'1' | b'7' => Made::File,
            b'2' => Made::Link,
            _ => return Err(refuse(format!("entry {shown:?} is a {}, and only files, folders and links are unpacked", type_name(flag)))),
        };
        if let Some(before) = made.insert(name.clone(), kind)
            && (before, kind) != (Made::Folder, Made::Folder)
        {
            return Err(refuse(format!("entry {shown:?} comes twice")));
        }
        if made.len() > limits.files {
            return Err(refuse(format!("more than {} files and folders", limits.files)));
        }
        let at = root.join(&name);
        if is_dir {
            make(&at)?;
            continue;
        }
        make(at.parent().expect("an entry lies in a folder"))?;
        let target = entry.link_name_bytes().map(|t| t.into_owned()).unwrap_or_default();
        match flag {
            b'2' => {
                check_target(&shown, depth, &target)?;
                symlink(std::str::from_utf8(&target).expect("a checked target"), &at).map_err(failed("make the link", &at))?;
            }
            b'1' => {
                let to = entry_name(&from_dot(&target), false)?;
                if made.get(&to) != Some(&Made::File) || to == name {
                    return Err(refuse(format!("entry {shown:?} is another name for {to:?}, which is no file before it")));
                }
                fs::hard_link(root.join(&to), &at).map_err(failed("make the link", &at))?;
            }
            _ => {
                let size = entry.size();
                total = total.saturating_add(size);
                if size > limits.file_bytes || total > limits.bytes {
                    return Err(refuse(format!("the archive unpacks to more than {} bytes, or {shown:?} to more than {}", limits.bytes, limits.file_bytes)));
                }
                let started = entry.header().mode().map_err(malformed)? & 0o111 != 0;
                write_entry(&at, &mut entry, size, if started { 0o555 } else { 0o444 })?;
            }
        }
    }
    if made.is_empty() {
        return Err(refuse("it has no file"));
    }
    Ok(())
}

/// Takes the right to write from every folder below `dir`, and from itself.
pub(crate) fn close_folders(dir: &Path) -> io::Result<()> {
    for e in fs::read_dir(dir)? {
        let e = e?;
        if e.file_type()?.is_dir() {
            close_folders(&e.path())?;
        }
    }
    fs::set_permissions(dir, fs::Permissions::from_mode(0o555))
}
