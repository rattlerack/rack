//! rack's tests of safe extraction.

use std::fs;
use std::io::Write;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};

use flate2::Compression;
use flate2::write::GzEncoder;
use rack_failure::Code;

use super::*;

/// A folder for one test, removed when it ends.
pub(crate) struct Scratch(pub PathBuf);

impl Scratch {
    pub fn new(name: &str) -> Scratch {
        let dir = std::env::temp_dir().join(format!("rack-transport-{name}-{}-{}", std::process::id(), crate::cas::random_suffix()));
        fs::create_dir_all(&dir).unwrap();
        Scratch(dir)
    }

    pub fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = rack_project::remove_tree(&self.0);
    }
}

#[derive(Clone, Default)]
pub(crate) struct Entry {
    pub name: String,
    pub typeflag: u8,
    pub body: String,
    pub mode: u32,
    pub linkname: String,
}

pub(crate) fn reg(name: &str, body: &str) -> Entry {
    Entry { name: name.into(), typeflag: b'0', body: body.into(), ..Default::default() }
}

pub(crate) fn dir(name: &str) -> Entry {
    Entry { name: name.into(), typeflag: b'5', ..Default::default() }
}

fn kind(name: &str, typeflag: u8, linkname: &str) -> Entry {
    Entry { name: name.into(), typeflag, linkname: linkname.into(), ..Default::default() }
}

fn octal(field: &mut [u8], n: u64) {
    let s = format!("{:0width$o}", n, width = field.len() - 1);
    field[..s.len()].copy_from_slice(s.as_bytes());
    field[field.len() - 1] = 0;
}

/// One ustar header block, its checksum filled in.
fn header(name: &str, typeflag: u8, mode: u32, size: u64, linkname: &str) -> [u8; 512] {
    let mut h = [0u8; 512];
    let n = name.as_bytes();
    h[..n.len().min(100)].copy_from_slice(&n[..n.len().min(100)]);
    octal(&mut h[100..108], mode as u64);
    octal(&mut h[108..116], 0);
    octal(&mut h[116..124], 0);
    octal(&mut h[124..136], size);
    octal(&mut h[136..148], 0);
    h[156] = typeflag;
    let l = linkname.as_bytes();
    h[157..157 + l.len()].copy_from_slice(l);
    h[257..263].copy_from_slice(b"ustar\0");
    h[263..265].copy_from_slice(b"00");
    h[148..156].copy_from_slice(b"        ");
    let sum: u64 = h.iter().map(|b| *b as u64).sum();
    let s = format!("{sum:06o}\0 ");
    h[148..156].copy_from_slice(s.as_bytes());
    h
}

fn pad(out: &mut Vec<u8>) {
    while !out.len().is_multiple_of(512) {
        out.push(0);
    }
}

/// The tar stream of entries, as Go's tar writer in PAX format writes it: a name longer than
/// ustar holds goes in a PAX record. With `end`, the two zero blocks that end the archive.
pub(crate) fn tar_stream(entries: &[Entry], end: bool) -> Vec<u8> {
    let mut out = Vec::new();
    for e in entries {
        let typeflag = if e.typeflag == 0 { b'0' } else { e.typeflag };
        let mode = if e.mode == 0 { 0o644 } else { e.mode };
        let size = if typeflag == b'0' { e.body.len() as u64 } else { 0 };
        if e.name.len() > 100 {
            let record = |len: usize| format!("{len} path={}\n", e.name);
            let mut len = record(0).len();
            while record(len).len() != len {
                len = record(len).len();
            }
            let pax = record(len);
            out.extend_from_slice(&header("PaxHeaders.0/long", b'x', 0o644, pax.len() as u64, ""));
            out.extend_from_slice(pax.as_bytes());
            pad(&mut out);
        }
        out.extend_from_slice(&header(&e.name, typeflag, mode, size, &e.linkname));
        if typeflag == b'0' {
            out.extend_from_slice(e.body.as_bytes());
            pad(&mut out);
        }
    }
    if end {
        out.extend_from_slice(&[0u8; 1024]);
    }
    out
}

/// One gzip member of data.
pub(crate) fn gzipped(data: &[u8]) -> Vec<u8> {
    let mut gz = GzEncoder::new(Vec::new(), Compression::default());
    gz.write_all(data).unwrap();
    gz.finish().unwrap()
}

/// A tar.gz of entries, with `trailing` written into the gzip stream after the archive.
pub(crate) fn tar_gz(entries: &[Entry], trailing: &[u8]) -> Vec<u8> {
    let mut data = tar_stream(entries, true);
    data.extend_from_slice(trailing);
    gzipped(&data)
}

fn digest_of(b: &[u8]) -> String {
    crate::sha256_hex(b)
}

#[test]
fn extract_writes_files_and_modes() {
    let data = tar_gz(
        &[
            Entry { mode: 0o755, ..dir("toolchain-0.1.0/") },
            Entry { mode: 0o755, ..dir("toolchain-0.1.0/bin/") },
            Entry { mode: 0o755, ..reg("toolchain-0.1.0/bin/rattle", "#!binary") },
            Entry { mode: 0o600, ..reg("toolchain-0.1.0/README.md", "read me") },
            reg("toolchain-0.1.0/deep/nested/file.txt", "x"),
        ],
        &[],
    );
    let s = Scratch::new("modes");
    let dest = s.path().join("toolchain");
    let files = extract(&data[..], &dest, CAN_LIMITS, "toolchain-0.1.0").unwrap();
    assert_eq!(files.len(), 3, "{files:?}");
    for f in &files {
        let got = fs::read(dest.join(&f.path)).unwrap();
        assert_eq!(digest_of(&got), f.sha256, "{}", f.path);
        assert_eq!(got.len() as u64, f.size, "{}", f.path);
    }
    for (p, want) in [("bin/rattle", 0o755), ("README.md", 0o644), ("deep/nested/file.txt", 0o644)] {
        let mode = fs::metadata(dest.join(p)).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, want, "{p}: mode {mode:o}, want {want:o}");
    }
}

// GNU tar, which packs the toolchain, pads an archive with zero blocks to a whole record (10 KiB by
// default): that padding is part of the tar stream's end.
#[test]
fn extract_accepts_record_padding() {
    let entries = [dir("toolchain-0.1.0/"), reg("toolchain-0.1.0/a", "x")];
    let s = Scratch::new("padding");
    let data = tar_gz(&entries, &[0u8; 9 * 512]);
    extract(&data[..], &s.path().join("toolchain"), CAN_LIMITS, "toolchain-0.1.0").expect("zero record padding refused");
    let mut padding = vec![0u8; 9 * 512];
    *padding.last_mut().unwrap() = 1;
    let data = tar_gz(&entries, &padding);
    let err = extract(&data[..], &s.path().join("toolchain2"), CAN_LIMITS, "toolchain-0.1.0").expect_err("a nonzero byte after the tar stream");
    assert_eq!(err.code, Code::Integrity, "{err}");
}

#[test]
fn extract_refuses_unsafe_archives() {
    let big = "b".repeat(100);
    let cases: Vec<(&str, Vec<u8>)> = vec![
        ("traversal", tar_gz(&[reg("../evil", "x")], &[])),
        ("traversal inside", tar_gz(&[reg("a/../../evil", "x")], &[])),
        ("absolute", tar_gz(&[reg("/etc/passwd", "x")], &[])),
        ("dot segment", tar_gz(&[reg("a/./b", "x")], &[])),
        ("empty segment", tar_gz(&[reg("a//b", "x")], &[])),
        ("backslash", tar_gz(&[reg("a\\..\\b", "x")], &[])),
        ("symbolic link", tar_gz(&[kind("link", b'2', "/etc/passwd")], &[])),
        ("hard link", tar_gz(&[reg("a", "x"), kind("b", b'1', "a")], &[])),
        ("character device", tar_gz(&[kind("dev", b'3', "")], &[])),
        ("block device", tar_gz(&[kind("dev", b'4', "")], &[])),
        ("fifo", tar_gz(&[kind("pipe", b'6', "")], &[])),
        ("duplicate path", tar_gz(&[reg("a", "1"), reg("a", "2")], &[])),
        ("case duplicate", tar_gz(&[reg("Readme", "1"), reg("README", "2")], &[])),
        ("directory then file", tar_gz(&[dir("a/"), reg("a", "x")], &[])),
        ("file then under it", tar_gz(&[reg("a", "x"), reg("a/b", "y")], &[])),
        ("too many entries", tar_gz(&[reg("1", "x"), reg("2", "x"), reg("3", "x"), reg("4", "x")], &[])),
        ("file too large", tar_gz(&[reg("big", &(big.clone() + &big))], &[])),
        ("archive too large", tar_gz(&[reg("1", &big), reg("2", &big), reg("3", &big)], &[])),
        ("trailing data", tar_gz(&[reg("a", "x")], b"extra bytes after the archive")),
        ("outside top folder", tar_gz(&[reg("top/a", "x"), reg("other/b", "y")], &[])),
        ("not gzip", b"plain bytes, not an archive".to_vec()),
        // A gzip member after the first, which Go's reader would stop before and Bazel and GNU
        // tar read on into.
        ("second gzip member", [gzipped(&tar_stream(&[reg("a", "x")], false)), tar_gz(&[reg("evil.bzl", "y")], &[])].concat()),
        ("member after the archive", [tar_gz(&[reg("a", "x")], &[]), gzipped(b"more")].concat()),
        ("case-different folders", tar_gz(&[reg("A/x", "1"), reg("a/y", "2")], &[])),
        ("case-different parent", tar_gz(&[dir("Top/"), reg("top/b", "y")], &[])),
        // One entry whose path implies more folders than the entries allowed.
        ("implied folders", tar_gz(&[reg("d/e/f/g", "x")], &[])),
        ("too deep", tar_gz(&[reg(&("d/".repeat(64) + "f"), "x")], &[])),
    ];
    let limits = Limits { files: 3, bytes: 250, file_bytes: 150 };
    for (name, data) in cases {
        let s = Scratch::new("unsafe");
        let dest = s.path().join("out");
        let strip = if name == "outside top folder" { "top" } else { "" };
        match extract(&data[..], &dest, limits, strip) {
            Ok(files) => panic!("{name}: extracted {files:?}"),
            Err(e) => assert_eq!(e.code, Code::Integrity, "{name}: {e}"),
        }
        let leftovers: Vec<_> = fs::read_dir(s.path()).unwrap().collect();
        assert!(leftovers.is_empty(), "{name}: left {leftovers:?} in the parent folder");
    }
}

#[test]
fn extract_refuses_truncated_archive() {
    let data = tar_gz(&[reg("a", &"x".repeat(4096))], &[]);
    for cut in [data.len() / 2, data.len() - 8] {
        let s = Scratch::new("truncated");
        assert!(extract(&data[..cut], &s.path().join("out"), CAN_LIMITS, "").is_err(), "an archive cut at {cut} of {} bytes extracted", data.len());
        let leftovers: Vec<_> = fs::read_dir(s.path()).unwrap().collect();
        assert!(leftovers.is_empty(), "cut at {cut}: left {leftovers:?}");
    }
}

#[test]
fn extract_refuses_existing_destination() {
    let s = Scratch::new("existing");
    let dest = s.path().join("dest");
    fs::create_dir(&dest).unwrap();
    let data = tar_gz(&[reg("a", "x")], &[]);
    let err = extract(&data[..], &dest, CAN_LIMITS, "").expect_err("extracting over an existing folder");
    assert_eq!(err.code, Code::Io, "{err}");
    for e in fs::read_dir(s.path()).unwrap() {
        let name = e.unwrap().file_name().to_string_lossy().into_owned();
        assert!(!name.starts_with(rack_project::TEMP_PREFIX), "left {name}");
    }
}

// A path more than 64 folders deep is refused for its depth alone, whatever room the entry
// limit leaves.
#[test]
fn extract_refuses_too_deep_path() {
    let limits = Limits { files: 1000, bytes: 1 << 20, file_bytes: 1 << 20 };
    let s = Scratch::new("deep");
    let deep = tar_gz(&[reg(&("d/".repeat(65) + "f"), "x")], &[]);
    let err = extract(&deep[..], &s.path().join("out"), limits, "").expect_err("a path 66 folders deep");
    assert!(err.to_string().contains("folders deep"), "{err}, want a refusal for its depth");
    let ok = tar_gz(&[reg(&("d/".repeat(63) + "f"), "x")], &[]);
    extract(&ok[..], &s.path().join("out2"), limits, "").expect("a path 64 folders deep");
}

/// The tar fuzz target's seeds: whatever the archive, extraction either fails leaving nothing, or
/// writes only regular files and folders inside its destination.
#[test]
fn fuzz_extract_seeds() {
    let seeds = [
        tar_gz(&[dir("top/"), Entry { mode: 0o755, ..reg("top/a", "x") }], &[]),
        tar_gz(&[reg("../evil", "x")], &[]),
        tar_gz(&[kind("l", b'2', "/")], &[]),
        b"not an archive".to_vec(),
        [gzipped(&tar_stream(&[reg("a", "x")], false)), tar_gz(&[reg("b", "y")], &[])].concat(),
    ];
    for data in seeds {
        let s = Scratch::new("fuzz");
        let dest = s.path().join("out");
        match extract(&data[..], &dest, Limits { files: 64, bytes: 1 << 20, file_bytes: 1 << 19 }, "") {
            Err(_) => {
                let left: Vec<_> = fs::read_dir(s.path()).unwrap().collect();
                assert!(left.is_empty(), "a failed extraction left {left:?}");
            }
            Ok(_) => walk(&dest, &dest),
        }
    }
}

fn walk(root: &Path, dir: &Path) {
    for e in fs::read_dir(dir).unwrap() {
        let e = e.unwrap();
        let path = e.path();
        assert!(path.starts_with(root), "wrote {} outside the destination", path.display());
        let t = e.file_type().unwrap();
        assert!(t.is_file() || t.is_dir(), "wrote {}, which is {t:?}", path.display());
        if t.is_dir() {
            walk(root, &path);
        }
    }
}
