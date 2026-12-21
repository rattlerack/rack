//! A package's canonical archive (section 8.4): a gzip-compressed tar written exactly as Go's
//! `archive/tar` (PAX format) and `compress/gzip` (BestCompression) write it, call for call, so
//! that the same tree always packs to the same bytes. Derived from the Go standard library
//! (BSD-3-Clause, Copyright The Go Authors; see NOTICE).

use std::collections::BTreeSet;

use crate::flate::Deflater;
use crate::policy::{policy_error, RULE_LIMITS, MAX_ARCHIVE_BYTES};
use crate::tree::Tree;
use rack_failure::Result;

/// The one folder a package archive holds: NAME-VERSION, the strip_prefix of its source.json
/// (section 8.3).
pub fn archive_root(name: &str, version: &str) -> String {
    format!("{name}-{version}")
}

/// The release asset name of a package archive (section 13.3).
pub fn archive_name(name: &str, version: &str, digest: &str) -> String {
    format!("pkg-{name}-{version}-{digest}.tar.gz")
}

// --- gzip (compress/gzip) ------------------------------------------------------------------

fn crc32_table() -> [u32; 256] {
    let mut table = [0u32; 256];
    for (i, entry) in table.iter_mut().enumerate() {
        let mut c = i as u32;
        for _ in 0..8 {
            c = if c & 1 != 0 { 0xedb88320 ^ (c >> 1) } else { c >> 1 };
        }
        *entry = c;
    }
    table
}

/// A gzip stream at BestCompression with no name, comment, extra field or time, OS unknown.
struct Gzip {
    out: Vec<u8>,
    deflater: Deflater,
    wrote_header: bool,
    crc: u32,
    size: u32,
    table: [u32; 256],
}

impl Gzip {
    fn new() -> Gzip {
        Gzip { out: Vec::new(), deflater: Deflater::new(), wrote_header: false, crc: 0, size: 0, table: crc32_table() }
    }

    fn write(&mut self, p: &[u8]) {
        if !self.wrote_header {
            self.wrote_header = true;
            // ID1, ID2, deflate, no flags, no time, XFL 2 (best compression), OS 255 (unknown).
            self.out.extend_from_slice(&[0x1f, 0x8b, 8, 0, 0, 0, 0, 0, 2, 255]);
        }
        self.size = self.size.wrapping_add(p.len() as u32);
        let mut c = !self.crc;
        for &b in p {
            c = self.table[((c ^ b as u32) & 0xff) as usize] ^ (c >> 8);
        }
        self.crc = !c;
        self.deflater.write(p);
    }

    fn finish(mut self) -> Vec<u8> {
        if !self.wrote_header {
            self.write(&[]);
        }
        let mut out = self.out;
        out.extend_from_slice(&self.deflater.finish());
        out.extend_from_slice(&self.crc.to_le_bytes());
        out.extend_from_slice(&self.size.to_le_bytes());
        out
    }
}

// --- tar (archive/tar), PAX format --------------------------------------------------------

const BLOCK: usize = 512;
const NAME_SIZE: usize = 100;
const TYPE_REG: u8 = b'0';
const TYPE_DIR: u8 = b'5';
const TYPE_XHEADER: u8 = b'x';

/// Go's formatter.formatString: the string, NUL-terminated when it is shorter than the field,
/// and a truncated name's trailing slash dropped.
fn format_string(b: &mut [u8], s: &[u8]) {
    let n = s.len().min(b.len());
    b[..n].copy_from_slice(&s[..n]);
    if s.len() < b.len() {
        b[s.len()] = 0;
    }
    if s.len() > b.len() && b[b.len() - 1] == b'/' {
        let mut k = b.len() - 1;
        while k > 0 && s[k - 1] == b'/' {
            k -= 1;
        }
        b[k] = 0;
    }
}

/// Go's formatter.formatOctal: zero-padded octal leaving room for a NUL.
fn format_octal(b: &mut [u8], x: i64) {
    let mut s = format!("{x:o}");
    let pad = b.len() as i64 - s.len() as i64 - 1;
    if pad > 0 {
        s = "0".repeat(pad as usize) + &s;
    }
    format_string(b, s.as_bytes());
}

/// Go's toASCII: the string without its non-ASCII characters and NULs.
fn to_ascii(s: &str) -> Vec<u8> {
    if s.is_ascii() {
        return s.as_bytes().to_vec();
    }
    s.chars().filter(|&c| (c as u32) < 0x80 && c != '\0').map(|c| c as u8).collect()
}

/// A header block, as Go's block.setFormat(FormatPAX) finishes it: USTAR magic and version, then
/// the checksum, six octal digits, a NUL and a space.
fn finish_block(blk: &mut [u8; BLOCK]) {
    blk[257..263].copy_from_slice(b"ustar\0");
    blk[263..265].copy_from_slice(b"00");
    let sum: i64 = blk.iter().enumerate().map(|(i, &c)| if (148..156).contains(&i) { b' ' as i64 } else { c as i64 }).sum();
    format_octal(&mut blk[148..155], sum);
    blk[155] = b' ';
}

/// Go's formatPAXRecord.
fn pax_record(k: &str, v: &str) -> String {
    let mut size = k.len() + v.len() + 3;
    size += size.to_string().len();
    let mut record = format!("{size} {k}={v}\n");
    if record.len() != size {
        size = record.len();
        record = format!("{size} {k}={v}\n");
    }
    record
}

/// Go's path.Split and path.Join for the PAX header's name.
fn pax_header_name(real: &str) -> String {
    let split = real.rfind('/').map_or(0, |i| i + 1);
    let (dir, file) = real.split_at(split);
    let joined = [dir, "PaxHeaders.0", file].iter().filter(|p| !p.is_empty()).copied().collect::<Vec<_>>().join("/");
    clean(&joined)
}

/// Go's path.Clean, for the slash-separated relative names an archive holds.
fn clean(p: &str) -> String {
    let mut out: Vec<&str> = Vec::new();
    for part in p.split('/') {
        match part {
            "" | "." => {}
            ".." => {
                if out.last().is_some_and(|l| *l != "..") {
                    out.pop();
                } else {
                    out.push("..");
                }
            }
            _ => out.push(part),
        }
    }
    if out.is_empty() { ".".to_string() } else { out.join("/") }
}

/// A tar stream into gzip, writing what Go's tar.Writer writes, in the same calls.
struct TarWriter {
    gz: Gzip,
    pad: usize,
}

impl TarWriter {
    fn flush(&mut self) {
        let zeros = vec![0u8; self.pad];
        self.gz.write(&zeros);
        self.pad = 0;
    }

    fn write_raw_header(&mut self, blk: &[u8; BLOCK], size: i64, flag: u8) {
        self.flush();
        self.gz.write(blk);
        let size = if flag == TYPE_DIR { 0 } else { size };
        self.pad = (BLOCK - (size as usize % BLOCK)) % BLOCK;
    }

    /// Writes a header of the given type, mode and size, uid and gid 0, no owner names, time 0.
    fn write_header(&mut self, name: &str, flag: u8, mode: i64, size: i64) {
        if name.len() > NAME_SIZE || !name.is_ascii() {
            // A name the header cannot hold goes in a PAX record.
            let data = pax_record("path", name);
            let mut raw = to_ascii(&pax_header_name(name));
            raw.truncate(NAME_SIZE);
            while raw.last() == Some(&b'/') {
                raw.pop();
            }
            let mut blk = [0u8; BLOCK];
            blk[156] = TYPE_XHEADER;
            format_string(&mut blk[0..100], &raw);
            format_octal(&mut blk[100..108], 0);
            format_octal(&mut blk[108..116], 0);
            format_octal(&mut blk[116..124], 0);
            format_octal(&mut blk[124..136], data.len() as i64);
            format_octal(&mut blk[136..148], 0);
            finish_block(&mut blk);
            self.write_raw_header(&blk, data.len() as i64, TYPE_XHEADER);
            self.gz.write(data.as_bytes());
        }
        let mut blk = [0u8; BLOCK];
        blk[156] = flag;
        format_string(&mut blk[0..100], &to_ascii(name));
        format_string(&mut blk[157..257], b"");
        format_octal(&mut blk[100..108], mode);
        format_octal(&mut blk[108..116], 0);
        format_octal(&mut blk[116..124], 0);
        format_octal(&mut blk[124..136], size);
        format_octal(&mut blk[136..148], 0);
        format_string(&mut blk[265..297], b"");
        format_string(&mut blk[297..329], b"");
        format_octal(&mut blk[329..337], 0);
        format_octal(&mut blk[337..345], 0);
        finish_block(&mut blk);
        self.write_raw_header(&blk, size, flag);
    }

    fn write(&mut self, data: &[u8]) {
        if !data.is_empty() {
            self.gz.write(data);
        }
    }

    fn finish(mut self) -> Vec<u8> {
        self.flush();
        for _ in 0..2 {
            self.gz.write(&[0u8; BLOCK]);
        }
        self.gz.finish()
    }
}

/// Packs a package tree into its canonical archive (section 8.4): a gzip-compressed tar of
/// NAME-VERSION/ and every file and folder below it, in lexical order of their paths, folders
/// 0755 and files 0644, owned by uid and gid 0 with no names, every time 0, and a gzip header
/// with no time or name. The same tree always packs to the same bytes.
pub fn pack(name: &str, version: &str, t: &Tree) -> Result<Vec<u8>> {
    let root = archive_root(name, version);
    // Every entry by its full name, a folder's ending in '/'.
    let mut dirs = BTreeSet::new();
    let mut entries: Vec<(String, Option<&[u8]>)> = Vec::new();
    for f in &t.files {
        let parts: Vec<&str> = f.path.split('/').collect();
        for j in 1..parts.len() {
            let d = parts[..j].join("/");
            if dirs.insert(d.clone()) {
                entries.push((format!("{root}/{d}/"), None));
            }
        }
        entries.push((format!("{root}/{}", f.path), Some(&f.data)));
    }
    entries.sort_by(|a, b| a.0.cmp(&b.0));

    let mut tw = TarWriter { gz: Gzip::new(), pad: 0 };
    tw.write_header(&format!("{root}/"), TYPE_DIR, 0o755, 0);
    for (full, data) in &entries {
        match data {
            None => tw.write_header(full, TYPE_DIR, 0o755, 0),
            Some(data) => {
                tw.write_header(full, TYPE_REG, 0o644, data.len() as i64);
                tw.write(data);
            }
        }
    }
    let out = tw.finish();
    if out.len() as i64 > MAX_ARCHIVE_BYTES {
        return Err(policy_error(RULE_LIMITS, "", format!("the package's archive has {} bytes, more than {}", out.len(), MAX_ARCHIVE_BYTES)));
    }
    Ok(out)
}

/// The SHA-256 of each file of a tree, by path: a submission's sourceFileHashes.
pub fn file_hashes(t: &Tree) -> std::collections::BTreeMap<String, String> {
    t.files.iter().map(|f| (f.path.clone(), rack_project::sha256(&f.data))).collect()
}
