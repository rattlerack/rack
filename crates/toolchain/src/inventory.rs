//! A toolchain's files.sha256 (specification section 7.2), and the checks of a toolchain's files against
//! it.

use std::collections::BTreeMap;
use std::fs::{self, File};
use std::io;
use std::path::Path;
use std::sync::Mutex;
use std::sync::atomic::{AtomicUsize, Ordering};

use rack_progress::{Progress, Unit};
use rack_failure::{Code, Error, Result};
use rack_schema::{TOOLCHAIN_INVENTORY_NAME, ToolchainManifest};
use rack_transport::{Cancel, sha256_unless};

/// A toolchain's files.sha256: the SHA-256 of every regular file of the toolchain but itself, by
/// slash-separated path.
pub type Inventory = BTreeMap<String, String>;

/// The bound on files.sha256: 200,000 files of long paths.
const MAX_INVENTORY_BYTES: usize = 64 << 20;

/// What ends a check of a toolchain's files that is cancelled: it says nothing of the toolchain.
pub fn cancelled() -> Error {
    Error::new(Code::Cancelled, "the check of the toolchain's files was cancelled")
}

pub(crate) fn integrity(msg: impl Into<String>) -> Error {
    Error::new(Code::Integrity, msg)
}

/// Whether `p` is what Go's path.Clean leaves unchanged and is relative and plain: no empty, "."
/// or ".." segment, no leading or trailing slash.
fn plain_relative(p: &str) -> bool {
    !p.is_empty() && !p.starts_with('/') && p.split('/').all(|s| !s.is_empty() && s != "." && s != "..")
}

/// Reads files.sha256 strictly: one "DIGEST  PATH" line per file, as sha256sum writes them, in
/// ascending byte order of path, each path clean, relative and listed once, and never
/// files.sha256 itself.
pub fn parse_inventory(data: &[u8]) -> Result<Inventory> {
    if data.len() > MAX_INVENTORY_BYTES {
        return Err(integrity(format!("files.sha256 is larger than {MAX_INVENTORY_BYTES} bytes")));
    }
    let Some(body) = data.strip_suffix(b"\n") else {
        return Err(integrity("files.sha256 is empty or does not end with a newline"));
    };
    let text = std::str::from_utf8(body).map_err(|_| integrity("files.sha256 is not UTF-8"))?;
    let mut inv = Inventory::new();
    let mut previous = String::new();
    for (i, line) in text.split('\n').enumerate() {
        let n = i + 1;
        let (digest, p) = match line.split_at_checked(64) {
            Some((d, rest)) if d.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b)) && rest.len() > 2 && rest.starts_with("  ") => (d, &rest[2..]),
            _ => return Err(integrity(format!("files.sha256 line {n} is not a digest, two spaces and a path"))),
        };
        if p == TOOLCHAIN_INVENTORY_NAME || !plain_relative(p) || p.contains(['\\', '\0']) {
            return Err(integrity(format!("files.sha256 line {n} names {p:?}, which is not a plain relative path of the toolchain")));
        }
        if p <= previous.as_str() {
            return Err(integrity(format!("files.sha256 line {n} ({p}) is out of order or repeated")));
        }
        previous = p.to_string();
        inv.insert(p.to_string(), digest.to_string());
    }
    Ok(inv)
}

/// Checks the files an archive extracted to against the inventory: exactly the same files, each
/// with its digest. Extraction already refused anything but regular files and folders.
pub fn check_extracted(inv: &Inventory, files: &[rack_transport::File]) -> Result<()> {
    let mut seen = 0;
    for f in files {
        if f.path == TOOLCHAIN_INVENTORY_NAME {
            continue;
        }
        let Some(want) = inv.get(&f.path) else {
            return Err(integrity(format!("the toolchain holds {}, which files.sha256 does not list", f.path)).with("file", &f.path));
        };
        if f.sha256 != *want {
            return Err(integrity(format!("{} does not match its digest in files.sha256", f.path)).with("file", &f.path));
        }
        seen += 1;
    }
    if seen != inv.len()
        && let Some(p) = inv.keys().find(|p| !files.iter().any(|f| f.path == **p)) {
            return Err(integrity(format!("files.sha256 lists {p}, which the toolchain lacks")).with("file", p));
        }
    Ok(())
}

/// How many threads read an installed toolchain's files to check them. More gain nothing that can be measured.
const READERS: usize = 4;

/// Checks an installed toolchain folder against its inventory, reading every file again: only regular
/// files and folders, exactly the files listed, each with its digest (S04: before each cold
/// use). It ends with CANCELLED, which says nothing of the toolchain, as soon as `cancel` is cancelled.
pub fn verify_tree(cancel: &Cancel, inv: &Inventory, root: &Path, progress: &Progress) -> Result<()> {
    let readers = std::thread::available_parallelism().map_or(1, |n| n.get()).min(READERS);
    verify_tree_by(readers, cancel, inv, root, progress)
}

/// The same, by this many threads. Of several files that do not match it names the first by path, however many there are.
pub(crate) fn verify_tree_by(readers: usize, cancel: &Cancel, inv: &Inventory, root: &Path, progress: &Progress) -> Result<()> {
    let files = listed_files(inv, root)?;
    let (next, first_bad) = (AtomicUsize::new(0), Mutex::new(None::<(usize, Error)>));
    let checked = Mutex::new(0u64);
    let read = || {
        // Files are taken in order, so each before one that fails is read to its end by whoever took it.
        while first_bad.lock().expect("no reader panics").is_none() {
            let at = next.fetch_add(1, Ordering::Relaxed);
            let Some((rel, want)) = files.get(at) else { return };
            match check_file(cancel, root, rel, want) {
                Ok(()) => {
                    let mut checked = checked.lock().expect("no reader panics");
                    *checked += 1;
                    progress.count(*checked, inv.len() as u64, Unit::Files, "checking the toolchain's files");
                }
                Err(e) => {
                    let mut first = first_bad.lock().expect("no reader panics");
                    if first.as_ref().is_none_or(|(there, _)| at < *there) {
                        *first = Some((at, e));
                    }
                }
            }
        }
    };
    std::thread::scope(|s| {
        for _ in 1..readers {
            s.spawn(read);
        }
        read();
    });
    if let Some((_, e)) = first_bad.into_inner().expect("no reader panics") {
        return Err(e);
    }
    if files.len() != inv.len()
        && let Some(p) = inv.keys().find(|p| fs::symlink_metadata(root.join(p)).is_err()) {
            return Err(integrity(format!("the toolchain lacks {p}, which files.sha256 lists")).with("file", p));
        }
    Ok(())
}

/// The files that the folder holds, by path, each with the digest that the inventory gives it; files.sha256 itself is not among them.
fn listed_files<'a>(inv: &'a Inventory, root: &Path) -> Result<Vec<(String, &'a str)>> {
    fn walk<'a>(inv: &'a Inventory, root: &Path, dir: &Path, files: &mut Vec<(String, &'a str)>) -> Result<()> {
        let read_err = |e: io::Error| Error::wrap(Code::Io, e, format!("cannot read the toolchain at {}", root.display()));
        let mut entries: Vec<_> = fs::read_dir(dir).map_err(read_err)?.collect::<io::Result<_>>().map_err(read_err)?;
        entries.sort_by_key(|e| e.file_name());
        for e in entries {
            let path = e.path();
            let rel = path.strip_prefix(root).expect("a walked path lies under the root").to_string_lossy().into_owned();
            let t = e.file_type().map_err(read_err)?;
            if t.is_dir() {
                walk(inv, root, &path, files)?;
                continue;
            }
            if !t.is_file() {
                return Err(integrity(format!("the toolchain's {rel} is not a regular file or folder")).with("file", &rel));
            }
            if rel == TOOLCHAIN_INVENTORY_NAME {
                continue;
            }
            let Some(want) = inv.get(&rel) else {
                return Err(integrity(format!("the toolchain holds {rel}, which files.sha256 does not list")).with("file", &rel));
            };
            files.push((rel, want));
        }
        Ok(())
    }
    let mut files = Vec::with_capacity(inv.len());
    walk(inv, root, root, &mut files)?;
    Ok(files)
}

/// Checks these files of an installed toolchain against its inventory, which has to list each.
pub(crate) fn verify_files(cancel: &Cancel, inv: &Inventory, root: &Path, files: &[String]) -> Result<()> {
    files.iter().try_for_each(|rel| {
        let want = inv.get(rel).ok_or_else(|| integrity(format!("the toolchain's files.sha256 does not list {rel}")).with("file", rel))?;
        check_file(cancel, root, rel, want)
    })
}

/// Checks that a file of the toolchain has this digest.
fn check_file(cancel: &Cancel, root: &Path, rel: &str, want: &str) -> Result<()> {
    let path = root.join(rel);
    let got = File::open(&path).and_then(|f| sha256_unless(cancel, f)).map_err(|e| Error::wrap(Code::Io, e, format!("cannot read {}", path.display())))?;
    match got {
        None => Err(cancelled()),
        Some(got) if got != *want => Err(integrity(format!("the toolchain's {rel} no longer matches files.sha256")).with("file", rel)),
        Some(_) => Ok(()),
    }
}

/// Checks that the files toolchain.json names are in the inventory and that its digests are theirs.
pub(crate) fn check_manifest(m: &ToolchainManifest, inv: &Inventory) -> Result<()> {
    for p in [&m.tools.bazel, &m.tools.rattle, &m.tools.antt, &m.proof_report, &m.sbom] {
        if !inv.contains_key(p) {
            return Err(integrity(format!("toolchain.json names {p}, which files.sha256 does not list")).with("file", p));
        }
    }
    if inv[&m.tools.rattle] != m.compiler_sha256 {
        return Err(integrity(format!("toolchain.json's compilerSha256 is not the digest of {}", m.tools.rattle)));
    }
    if inv[&m.proof_report] != m.proof_report_sha256 {
        return Err(integrity(format!("toolchain.json's proofReportSha256 is not the digest of {}", m.proof_report)));
    }
    for folder in [&m.bazel.module, &m.bazel.registry, &m.bazel.distdir] {
        if !inv.keys().any(|p| p.starts_with(&format!("{folder}/"))) {
            return Err(integrity(format!("toolchain.json names the folder {folder}, which holds no file of files.sha256")));
        }
    }
    Ok(())
}
