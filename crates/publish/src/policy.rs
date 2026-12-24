//! The publication policy a can must pass (section 8.4): its paths, sizes and contents, its
//! manifest and metadata, its licence, its generated Bazel files and its source.

use std::collections::BTreeMap;

use rack_failure::{Code, Error, Result};
use rack_project::{BUILD_FILE, MANIFEST_FILE, MODULE_FILE};
use rack_schema::{AuthorMetadata, Manifest, ToolchainManifest};

use crate::tree::{File, Tree};

/// The limits on a can (section 8.4).
pub const MAX_FILES: usize = rack_schema::MAX_CAN_FILES;
pub const MAX_FILE_BYTES: usize = 4 << 20;
pub const MAX_TREE_BYTES: usize = 64 << 20;
pub const MAX_ARCHIVE_BYTES: i64 = rack_schema::MAX_CAN_ARCHIVE;
pub const MAX_PATH_BYTES: usize = 240;

/// Names of a can's own files besides the generated ones.
pub const LICENSE_FILE: &str = "LICENSE";
pub const NOTICE_FILE: &str = "NOTICE";
pub const README_FILE: &str = "README.md";

/// The rules a can can break, as a policy failure's "rule" detail names them.
pub const RULE_NAME: &str = "name";
pub const RULE_OWNER: &str = "owner";
pub const RULE_LICENSE: &str = "license";
pub const RULE_FILES: &str = "files";
pub const RULE_GENERATED: &str = "generated-file";
pub const RULE_FOREIGN: &str = "foreign-code";
pub const RULE_LIMITS: &str = "limits";
pub const RULE_MANIFEST: &str = "manifest";
pub const RULE_MUTATION: &str = "source-mutation";
pub const RULE_REPORT: &str = "proof-report";
pub const RULE_UPLOAD: &str = "upload";
pub const RULE_DUPLICATE: &str = "duplicate-version";
pub const RULE_TOOLCHAIN: &str = "toolchain";
pub const RULE_DEPENDENCY: &str = "dependency";
pub const RULE_CAPACITY: &str = "capacity";
pub const RULE_STATUS: &str = "status";
pub const RULE_REVIEW: &str = "review";
pub const RULE_UNCOMMITTED: &str = "uncommitted";
pub const RULE_UNPUBLISHED: &str = "unpublished";
/// An index that cannot be followed, or an entry that is not one.
pub const RULE_INDEX: &str = "index";
/// A version's commit that its repository does not have on a branch or tag.
pub const RULE_SOURCE: &str = "source";

/// A publication policy failure (exit status 8), naming the rule it breaks and, when there is
/// one, the file.
pub fn policy_error(rule: &str, file: &str, message: impl Into<String>) -> Error {
    let e = Error::new(Code::Policy, message).with("rule", rule);
    if file.is_empty() { e } else { e.with("file", file) }
}

/// A policy failure caused by `err`.
pub fn policy_wrap(rule: &str, file: &str, err: impl Into<Box<dyn std::error::Error + Send + Sync + 'static>>, message: impl Into<String>) -> Error {
    let e = Error::wrap(Code::Policy, err, message).with("rule", rule);
    if file.is_empty() { e } else { e.with("file", file) }
}

/// The files a can may have at its root.
const ROOT_FILES: [&str; 6] = [MODULE_FILE, BUILD_FILE, MANIFEST_FILE, LICENSE_FILE, NOTICE_FILE, README_FILE];

/// The files every can has.
const REQUIRED_FILES: [&str; 4] = [MODULE_FILE, BUILD_FILE, MANIFEST_FILE, LICENSE_FILE];

/// The folders a can may have, which hold its sources, specifications, proofs and lemmas. With
/// the root files they are all that a can holds and all that a build of it reads.
pub use rack_project::SOURCE_FOLDERS;

/// Whether a path below a project's folder is one of its can's: a root file, or anything in the
/// can's folders, where [`check_can`] refuses what a can may not hold. The rest of a project is
/// not packed.
pub fn in_can(rel: &str) -> bool {
    let top = rel.split('/').next().unwrap_or_default();
    ROOT_FILES.contains(&top) || SOURCE_FOLDERS.contains(&top)
}

/// The name of a can's that an entry of a project's folder has in another case, if it has one.
pub(crate) fn miscased(top: &str) -> Option<&'static str> {
    ROOT_FILES.into_iter().chain(SOURCE_FOLDERS).find(|n| *n != top && n.eq_ignore_ascii_case(top))
}

/// One segment of a can path: ASCII letters, digits, '.', '_' and '-', not starting with
/// '.', at most 128 bytes, so that no file is hidden and no name is spelled two ways.
fn plain_segment(s: &str) -> bool {
    let b = s.as_bytes();
    !b.is_empty()
        && b.len() <= 128
        && (b[0].is_ascii_alphanumeric() || b[0] == b'_')
        && b[1..].iter().all(|&c| c.is_ascii_alphanumeric() || matches!(c, b'.' | b'_' | b'-'))
}

/// Checks that a path is one a can may hold (section 8.4): a root file, Rattle or
/// Rust-dialect source under src/, or AnTT specifications, proofs and lemmas under specs/,
/// proofs/ and lemmas/. Tests are the crates' own #[test] functions, in src/.
fn check_path(p: &str) -> Result<()> {
    if p.len() > MAX_PATH_BYTES {
        return Err(policy_error(RULE_LIMITS, p, format!("{p} has {} bytes, more than {MAX_PATH_BYTES}", p.len())));
    }
    let segments: Vec<&str> = p.split('/').collect();
    if !segments.iter().all(|s| plain_segment(s)) {
        return Err(policy_error(
            RULE_FILES,
            p,
            format!("{} is not a plain can path: each part must be ASCII letters, digits, '.', '_' or '-', not starting with '.'", go_quote(p)),
        ));
    }
    if segments.len() == 1 {
        if !ROOT_FILES.contains(&p) {
            return Err(policy_error(
                RULE_FILES,
                p,
                format!("{p} is not a file a can may have at its root (MODULE.bazel, BUILD.bazel, rack.toml, LICENSE, NOTICE, README.md)"),
            ));
        }
        return Ok(());
    }
    match segments[0] {
        "src" if p.ends_with(".rt") || p.ends_with(".rs") => Ok(()),
        "src" => Err(policy_error(RULE_FILES, p, format!("{p} is not Rattle source: src/ holds only .rt and .rs files"))),
        "specs" | "proofs" | "lemmas" if p.ends_with(".antt") => Ok(()),
        "specs" | "proofs" | "lemmas" => Err(policy_error(RULE_FILES, p, format!("{p} is not AnTT: {}/ holds only .antt files", segments[0]))),
        _ => Err(policy_error(RULE_FILES, p, format!("{p} is outside src/, specs/, proofs/ and lemmas/, the folders a can may have"))),
    }
}

/// Go's %q of a string: double-quoted with Go's escapes.
pub fn go_quote(s: &str) -> String {
    let mut out = String::from("\"");
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\x07' => out.push_str("\\a"),
            '\x08' => out.push_str("\\b"),
            '\x0c' => out.push_str("\\f"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            '\x0b' => out.push_str("\\v"),
            c if (c as u32) < 0x20 || c as u32 == 0x7f => out.push_str(&format!("\\x{:02x}", c as u32)),
            c if is_go_printable(c) => out.push(c),
            c if (c as u32) < 0x10000 => out.push_str(&format!("\\u{:04x}", c as u32)),
            c => out.push_str(&format!("\\U{:08x}", c as u32)),
        }
    }
    out.push('"');
    out
}

/// Go's strconv.IsPrint, closely enough for paths and names: no control, format, separator
/// (other than the space) or unassigned characters.
fn is_go_printable(c: char) -> bool {
    let u = c as u32;
    !(u < 0x20 || (0x7f..0xa0).contains(&u) || u == 0xad || (0x2028..=0x2029).contains(&u) || (0x200b..=0x200f).contains(&u) || (0x202a..=0x202e).contains(&u)
        || (0x2060..=0x206f).contains(&u) || u == 0xfeff || (0xfff9..=0xfffb).contains(&u) || (0xe000..=0xf8ff).contains(&u) || u >= 0xf0000)
}

/// Refuses two paths that a case-insensitive filesystem would take for one, file or folder.
fn check_case(t: &Tree) -> Result<()> {
    let mut spelled: BTreeMap<String, String> = BTreeMap::new();
    let mut claim = |p: &str| -> Result<()> {
        let lower = p.to_lowercase();
        if let Some(other) = spelled.get(&lower)
            && other != p
        {
            return Err(policy_error(RULE_FILES, p, format!("{other} and {p} differ only in case")));
        }
        spelled.insert(lower, p.to_string());
        Ok(())
    };
    let files: std::collections::BTreeSet<String> = t.files.iter().map(|f| f.path.to_lowercase()).collect();
    for f in &t.files {
        let parts: Vec<&str> = f.path.split('/').collect();
        for i in 1..parts.len() {
            let dir = parts[..i].join("/");
            if files.contains(&dir.to_lowercase()) {
                return Err(policy_error(RULE_FILES, &f.path, format!("{} is in a folder that has a file's name", f.path)));
            }
            claim(&dir)?;
        }
        claim(&f.path)?;
    }
    Ok(())
}

/// Refuses a file that is not text: a binary object or an archive.
fn check_text(f: &File) -> Result<()> {
    if f.data.contains(&0) || std::str::from_utf8(&f.data).is_err() {
        return Err(policy_error(RULE_FILES, &f.path, format!("{} is not UTF-8 text: a can holds no binary object or archive", f.path)));
    }
    Ok(())
}

/// A can tree that passed the policy, with its documents.
#[derive(Debug, Clone)]
pub struct Can {
    pub tree: Tree,
    pub manifest: Manifest,
    pub metadata: AuthorMetadata,
}

/// Checks the files of a can tree alone, before any is read as a document: their paths, number,
/// sizes and text, and that every file a can needs is there.
pub fn check_files(t: &Tree) -> Result<()> {
    if t.files.len() > MAX_FILES {
        return Err(policy_error(RULE_LIMITS, "", format!("the can has {} files, more than {MAX_FILES}", t.files.len())));
    }
    let mut total = 0usize;
    for f in &t.files {
        check_path(&f.path)?;
        if f.data.len() > MAX_FILE_BYTES {
            return Err(policy_error(RULE_LIMITS, &f.path, format!("{} has {} bytes, more than {MAX_FILE_BYTES}", f.path, f.data.len())));
        }
        total += f.data.len();
        check_text(f)?;
    }
    if total > MAX_TREE_BYTES {
        return Err(policy_error(RULE_LIMITS, "", format!("the can has {total} bytes, more than {MAX_TREE_BYTES}")));
    }
    check_case(t)?;
    for name in REQUIRED_FILES {
        if t.get(name).is_none() {
            return Err(policy_error(RULE_FILES, name, format!("the can has no {name}")));
        }
    }
    if t.get("src/lib.rt").is_some() == t.get("src/lib.rs").is_some() {
        return Err(policy_error(RULE_FILES, "src/lib.rt", "a library crate has exactly one root, src/lib.rt or src/lib.rs"));
    }
    Ok(())
}

/// A can tree's manifest, once its files are ones a can may hold.
pub(crate) fn read_manifest(t: &Tree) -> Result<Manifest> {
    check_files(t)?;
    Manifest::parse(t.get(MANIFEST_FILE).unwrap_or_default()).map_err(|e| {
        let rule = if matches!(&e, rack_schema::Error::Field(f) if f.path == "name") { RULE_NAME } else { RULE_MANIFEST };
        Error::wrap(Code::Policy, e, "rack.toml is invalid").with("rule", rule).with("file", MANIFEST_FILE)
    })
}

/// Checks a can tree against the publication policy of section 8.4, for the toolchain it is built
/// with: its paths, sizes and contents, its manifest and metadata, its licence, its generated
/// Bazel files, which must be exactly what rack generates (so no arbitrary rule, hook, foreign
/// dependency, unproved module or axiom), and its source, which may declare no foreign code.
pub fn check_can(t: &Tree, toolchain: &ToolchainManifest) -> Result<Can> {
    let m = read_manifest(t)?;
    if m.kind != "lib" {
        return Err(policy_error(RULE_MANIFEST, MANIFEST_FILE, format!("{} is a {}: only a library crate is published", m.name, m.kind)));
    }
    if toolchain.id != m.toolchain {
        return Err(policy_error(RULE_TOOLCHAIN, MANIFEST_FILE, format!("rack.toml selects toolchain {}, but the can is checked with toolchain {}", m.toolchain, toolchain.id)));
    }

    let meta = m.author_metadata().map_err(|e| Error::wrap(Code::Policy, e, "rack.toml lacks what publishing needs").with("rule", RULE_MANIFEST).with("file", MANIFEST_FILE))?;
    let license = t.get(LICENSE_FILE).unwrap_or_default();
    let ok = rack_licenses::matches(&meta.license, license).map_err(|e| Error::wrap(Code::Internal, e, "cannot read rack's licence texts"))?;
    if !ok {
        return Err(policy_error(RULE_LICENSE, LICENSE_FILE, format!("LICENSE is not the text of {}, the licence rack.toml declares", meta.license)).with("license", meta.license.clone()));
    }

    let module = rack_project::generate_module(&m, toolchain)?;
    let build = rack_project::generate_build(&m)?;
    for (name, want) in [(MODULE_FILE, &module), (BUILD_FILE, &build)] {
        if t.get(name) != Some(want.as_slice()) {
            return Err(policy_error(
                RULE_GENERATED,
                name,
                format!("{name} is not the file rack generates from rack.toml: a can has no hand-written Bazel rule, hook, foreign dependency, unproved module or axiom"),
            ));
        }
    }

    for f in &t.files {
        if f.path.starts_with("src/")
            && let Some(line) = find_extern(&f.data)
        {
            return Err(policy_error(RULE_FOREIGN, &f.path, format!("{} declares foreign code (extern) at line {line}: a can holds no native FFI", f.path)).with("line", line.to_string()));
        }
    }
    Ok(Can { tree: t.clone(), manifest: m, metadata: meta })
}

/// Scans Rattle or Rust-dialect source for the keyword extern outside comments and literals, the
/// start of every foreign declaration (extern blocks, extern functions and extern crates), and
/// returns the line of the first.
pub fn find_extern(s: &[u8]) -> Option<usize> {
    let has = |i: usize, p: &[u8]| s.len() >= i && s[i..].starts_with(p);
    let mut line = 1;
    let mut i = 0;
    while i < s.len() {
        let c = s[i];
        if c == b'\n' {
            line += 1;
            i += 1;
        } else if has(i, b"//") {
            while i < s.len() && s[i] != b'\n' {
                i += 1;
            }
        } else if has(i, b"/*") {
            let mut depth = 0;
            while i < s.len() {
                if has(i, b"/*") {
                    depth += 1;
                    i += 2;
                } else if has(i, b"*/") {
                    depth -= 1;
                    i += 2;
                } else {
                    if s[i] == b'\n' {
                        line += 1;
                    }
                    i += 1;
                }
                if depth == 0 {
                    break;
                }
            }
        } else if c == b'"' || ((c == b'b' || c == b'c') && i + 1 < s.len() && s[i + 1] == b'"') {
            if c != b'"' {
                i += 1;
            }
            i += 1;
            while i < s.len() && s[i] != b'"' {
                if s[i] == b'\\' {
                    i += 1;
                }
                if i < s.len() && s[i] == b'\n' {
                    line += 1;
                }
                i += 1;
            }
            i += 1;
        } else if is_raw_string(&s[i..]) {
            let mut j = i;
            if s[j] != b'r' {
                j += 1;
            }
            j += 1;
            let mut hashes = 0;
            while j < s.len() && s[j] == b'#' {
                hashes += 1;
                j += 1;
            }
            j += 1;
            let mut end = vec![b'"'];
            end.extend(std::iter::repeat_n(b'#', hashes));
            let rest = if j <= s.len() { &s[j..] } else { &[][..] };
            let k = rest.windows(end.len()).position(|w| w == end.as_slice()).unwrap_or(rest.len());
            let stop = (j + k).min(s.len());
            line += s[i..stop].iter().filter(|&&b| b == b'\n').count();
            i = j + k + end.len();
        } else if c == b'\'' {
            // A character literal ('x', '\n', '\u{..}'), or a lifetime.
            if i + 2 < s.len() && s[i + 1] == b'\\'
                && let Some(k) = s[i + 2..].iter().position(|&b| b == b'\'')
            {
                i += 2 + k + 1;
                continue;
            }
            let size = utf8_rune_len(&s[i + 1..]);
            if i + 1 + size < s.len() && s[i + 1 + size] == b'\'' {
                i += 1 + size + 1;
                continue;
            }
            i += 1;
        } else if c == b'_' || c.is_ascii_alphabetic() {
            let mut j = i;
            while j < s.len() && (s[j] == b'_' || s[j].is_ascii_alphanumeric()) {
                j += 1;
            }
            if &s[i..j] == b"extern" {
                return Some(line);
            }
            i = j;
        } else {
            i += 1;
        }
    }
    None
}

/// The length of the first UTF-8 character of `s`, as Go's utf8.DecodeRuneInString counts it:
/// 0 at the end, 1 for an invalid byte.
fn utf8_rune_len(s: &[u8]) -> usize {
    if s.is_empty() {
        return 0;
    }
    let n = match s[0] {
        0x00..=0x7f => return 1,
        0xc2..=0xdf => 2,
        0xe0..=0xef => 3,
        0xf0..=0xf4 => 4,
        _ => return 1,
    };
    if s.len() >= n && std::str::from_utf8(&s[..n]).is_ok() { n } else { 1 }
}

/// Whether `s` starts a raw string literal: r"…", r#"…"#, br"…" or cr"…".
fn is_raw_string(s: &[u8]) -> bool {
    let s = if s.starts_with(b"br") || s.starts_with(b"cr") { &s[1..] } else { s };
    if !s.starts_with(b"r") {
        return false;
    }
    let rest = &s[1..];
    let n = rest.iter().take_while(|&&b| b == b'#').count();
    rest[n..].starts_with(b"\"")
}
