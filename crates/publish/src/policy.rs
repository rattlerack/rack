//! The publication policy a can must pass (section 8.4): its paths, sizes and contents, its
//! manifest and metadata, its licence, its generated Bazel files and its source.

use std::collections::BTreeMap;

use rack_failure::{Code, Error, Result};
use rack_licenses::{table, terms};
use rack_project::{BUILD_FILE, MANIFEST_FILE, MODULE_FILE, SCRIPT_FILE, Workspace};
use rack_schema::{AuthorMetadata, Expr, Manifest, ToolchainManifest};

use crate::tree::{File, Tree};

/// The limits on a can (section 8.4).
pub const MAX_FILES: usize = rack_schema::MAX_CAN_FILES;
pub const MAX_FILE_BYTES: usize = 4 << 20;
pub const MAX_TREE_BYTES: usize = 64 << 20;
pub const MAX_ARCHIVE_BYTES: i64 = rack_schema::MAX_CAN_ARCHIVE;
pub const MAX_PATH_BYTES: usize = 240;

/// Names of a can's own files besides the generated ones.
pub const README_FILE: &str = "README.md";

/// The rules a can can break, as a policy failure's "rule" detail names them.
pub const RULE_NAME: &str = "name";
pub const RULE_OWNER: &str = "owner";
pub const RULE_LICENSE: &str = "license";
pub const RULE_FILES: &str = "files";
pub const RULE_GENERATED: &str = "generated-file";
pub const RULE_FOREIGN: &str = "foreign-code";
/// Source whose items rack cannot read, so that the can would have no reference.
pub const RULE_UNREADABLE: &str = "unreadable";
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
/// A recipe of the registry's for a library that its author packages.
pub const RULE_RECIPE: &str = "recipe";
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

/// The files a can may have at its root, beside its files of terms ([`rack_licenses::terms`]).
const ROOT_FILES: [&str; 4] = [MODULE_FILE, BUILD_FILE, MANIFEST_FILE, README_FILE];

/// The files every can has.
const REQUIRED_FILES: [&str; 3] = [MODULE_FILE, BUILD_FILE, MANIFEST_FILE];

/// The folders a can may have, which hold its sources, specifications, proofs and lemmas. With
/// the root files they are all that a can holds and all that a build of it reads.
pub use rack_project::SOURCE_FOLDERS;

/// Whether a path below a project's folder is one of its can's whatever else the project has: a root file, a file of terms, the build script, or
/// anything in the can's folders, where [`check_can`] refuses what a can may not hold.
pub fn in_can(rel: &str) -> bool {
    let top = rel.split('/').next().unwrap_or_default();
    ROOT_FILES.contains(&top) || SOURCE_FOLDERS.contains(&top) || rel == SCRIPT_FILE || terms(rel).is_some()
}

/// What of a project's or a commit's files is its can's. A build script may read any file, so a can with one has them all, as a crate of
/// Cargo's has: but for what is hidden, rack.lock, and the folders of other crates. Without a script nothing would read them, and they stay out.
#[derive(Debug, Clone, Default)]
pub struct Extent {
    script: bool,
    others: Vec<String>,
}

impl Extent {
    /// That of these files, by their paths.
    pub fn of<'a>(paths: impl IntoIterator<Item = &'a str>) -> Extent {
        let mut e = Extent::default();
        for p in paths {
            e.script |= p == SCRIPT_FILE;
            e.others.extend(p.strip_suffix(MANIFEST_FILE).filter(|folder| folder.ends_with('/')).map(String::from));
        }
        e
    }

    /// Whether there is a build script.
    pub(crate) fn has_script(&self) -> bool {
        self.script
    }

    fn covers(&self, p: &str) -> bool {
        in_can(p) || (self.script && p != rack_project::LOCK_FILE && !self.others.iter().any(|folder| p.starts_with(folder)))
    }

    pub fn has(&self, p: &str) -> bool {
        self.covers(p) && !p.split('/').any(|s| s.starts_with('.'))
    }

    /// Of a path that the can lacks only because it is hidden in one of its folders, the first part of it that is.
    pub(crate) fn hidden<'a>(&self, p: &'a str) -> Option<&'a str> {
        let at = p.find("/.").filter(|_| !p.starts_with('.') && self.covers(p))?;
        Some(p[at + 1..].find('/').map_or(p, |end| &p[..at + 1 + end]))
    }
}

/// The name of a can's that an entry of a project's folder has in another case, if it has one.
pub(crate) fn miscased(top: &str) -> Option<&'static str> {
    ROOT_FILES.into_iter().chain(SOURCE_FOLDERS).find(|n| *n != top && n.eq_ignore_ascii_case(top))
}

/// What [`plain_segment`] holds a path to, in words.
const PLAIN: &str = "each part of a path is 1 to 128 ASCII letters, digits, '.', '_' and '-', and begins with a letter, a digit or '_'";

/// One segment of a can path: ASCII letters, digits, '.', '_' and '-', starting with a letter, a digit or
/// '_', at most 128 bytes, so that no file is hidden and no name is spelled two ways.
fn plain_segment(s: &str) -> bool {
    let b = s.as_bytes();
    !b.is_empty()
        && b.len() <= 128
        && (b[0].is_ascii_alphanumeric() || b[0] == b'_')
        && b[1..].iter().all(|&c| c.is_ascii_alphanumeric() || matches!(c, b'.' | b'_' | b'-'))
}

/// Why a can with a build script goes without a file that it has for the script's sake alone, if it does: no can holds a file of this name. One that
/// the compiler or Bazel reads is not left out, and [`check_path`] refuses it.
pub(crate) fn unnameable(p: &str) -> Option<String> {
    let segments: Vec<&str> = p.split('/').collect();
    let is_read = in_can(p) && (segments.len() == 1 || terms(p).is_some() || check_source(p, &segments).is_ok());
    (!is_read && !segments.iter().all(|s| plain_segment(s)))
        .then(|| "has a name that no can holds, so a build script that reads it does not find it: ".to_string() + PLAIN)
}

/// Why a can cannot hold a file of terms of this size at a path, if it cannot: it is then left out and named, and refuses no can.
pub(crate) fn unfit(path: &str, size: u64) -> Option<String> {
    let parts: Vec<&str> = path.split('/').collect();
    if !parts.iter().all(|s| plain_segment(s)) {
        Some(format!("has a name that no can holds: {PLAIN}"))
    } else if begins_package(parts[parts.len() - 1]) {
        Some("is a file of Bazel's".into())
    } else if path.len() > MAX_PATH_BYTES {
        Some(format!("has a path of {} bytes, more than {MAX_PATH_BYTES}", path.len()))
    } else if size > MAX_FILE_BYTES as u64 {
        Some(format!("has {size} bytes, more than {MAX_FILE_BYTES}"))
    } else {
        None
    }
}

/// The folder in which a can has the files of terms that its rack.toml names.
const NAMED_FOLDER: &str = "LICENSES";

/// Where a can has the file of terms that its rack.toml names by this path from the repository's root, beside these files: in its folder of them,
/// under that path. Where the can has such a folder by a name in another case, that is the one, since a file system may take the two for one.
pub(crate) fn place_of_named<'a>(path: &str, beside: impl IntoIterator<Item = &'a str>) -> String {
    let folder = beside.into_iter().filter_map(|p| p.split_once('/')).map(|(top, _)| top).find(|top| top.eq_ignore_ascii_case(NAMED_FOLDER));
    format!("{}/{path}", folder.unwrap_or(NAMED_FOLDER))
}

/// Takes a file of terms that rack.toml names by `path`, which has this size, or is none but what the error says, to its place beside these files. It
/// was asked for, so one that the can cannot have refuses it.
pub(crate) fn place_named<'a>(path: &str, size: std::result::Result<u64, &str>, beside: impl IntoIterator<Item = &'a str> + Clone) -> Result<String> {
    let place = place_of_named(path, beside.clone());
    let why = match size {
        Err(what) => Some(what.to_string()),
        Ok(size) => unfit(&place, size),
    };
    let why = why.or_else(|| beside.into_iter().any(|p| p.eq_ignore_ascii_case(&place)).then(|| format!("would be {place} in the can, which has another file there")));
    match why {
        Some(why) => Err(policy_error(RULE_FILES, path, format!("{path}, which `{}` of rack.toml names, {why}", rack_schema::LICENSE_FILES))),
        None => Ok(place),
    }
}

/// The paths of the files of terms that the rack.toml of these files names. One that cannot be read names none: it is refused as what it is.
pub(crate) fn named_in(manifest: Option<&[u8]>) -> Vec<String> {
    manifest.and_then(|text| Manifest::parse(text).ok()).map(|m| m.license_files.into_iter().collect()).unwrap_or_default()
}

/// Whether a name is one by which Bazel takes a folder for a package of its own, whose files the crate would then lack.
fn begins_package(name: &str) -> bool {
    matches!(name, "BUILD" | BUILD_FILE)
}

/// Of a path in one of the can's folders, whether that holds no such file without a build script: src/ has .rt and .rs, and the others .antt.
pub(crate) fn is_stray(p: &str) -> bool {
    let segments: Vec<&str> = p.split('/').collect();
    segments.len() > 1 && SOURCE_FOLDERS.contains(&segments[0]) && check_source(p, &segments).is_err()
}

/// Checks the ending of a file in one of the can's folders.
fn check_source(p: &str, segments: &[&str]) -> Result<()> {
    // A program in a folder of src/bin has its own specifications there.
    let folder = match segments[..] {
        ["src", "bin", _, folder @ ("specs" | "proofs" | "lemmas"), _, ..] => folder,
        _ => segments[0],
    };
    match folder {
        "src" if p.ends_with(".rt") || p.ends_with(".rs") => Ok(()),
        "src" => Err(policy_error(RULE_FILES, p, format!("{p} is not Rattle source: src/ holds only .rt and .rs files"))),
        "specs" | "proofs" | "lemmas" if p.ends_with(".antt") => Ok(()),
        "specs" | "proofs" | "lemmas" => Err(policy_error(RULE_FILES, p, format!("{p} is not AnTT: {folder}/ holds only .antt files"))),
        _ => Err(policy_error(RULE_FILES, p, format!("{p} is outside src/, specs/, proofs/ and lemmas/, the folders a can may have"))),
    }
}

/// Whether a source file takes another file in, by `include!`, `include_str!` or `include_bytes!`.
fn takes_files_in(source: &[u8]) -> bool {
    let text = String::from_utf8_lossy(source);
    let words: Vec<&str> = rack_source::lex(&text).iter().map(|t| t.text).filter(|t| !t.trim().is_empty()).collect();
    words.windows(2).any(|w| matches!(w[0], "include" | "include_str" | "include_bytes") && w[1] == "!")
}

/// Leaves these files of the can's folders out, which are neither source nor included by it, and says why. Where the source takes files in, one of
/// them may be what it needs: the first is then refused as no file that a can without a build script has.
pub(crate) fn leave_strays<'a>(strays: &[String], sources: impl IntoIterator<Item = &'a [u8]>) -> Result<&'static str> {
    if let Some(first) = strays.first()
        && sources.into_iter().any(takes_files_in)
    {
        check_path(first, false)?;
    }
    Ok("is neither source nor included by it")
}

/// Checks that a path is one a can may hold (section 8.4): a root file, a file of terms, Rattle or
/// Rust-dialect source under src/, or AnTT specifications, proofs and lemmas under specs/,
/// proofs/ and lemmas/, those of a program too that has a folder in src/bin. Tests are the crates' own #[test] functions, in src/. With a build `script`, which may read it, any other file too.
pub fn check_path(p: &str, script: bool) -> Result<()> {
    if p.len() > MAX_PATH_BYTES {
        return Err(policy_error(RULE_LIMITS, p, format!("{p} has {} bytes, more than {MAX_PATH_BYTES}", p.len())));
    }
    let segments: Vec<&str> = p.split('/').collect();
    if !segments.iter().all(|s| plain_segment(s)) {
        return Err(policy_error(
            RULE_FILES,
            p,
            format!("{} is not a plain can path: {PLAIN}", go_quote(p)),
        ));
    }
    if script || terms(p).is_some() {
        let in_folder = segments.len() > 1 && (SOURCE_FOLDERS.contains(&segments[0]) || terms(p).is_some());
        if in_folder && begins_package(segments[segments.len() - 1]) {
            return Err(policy_error(RULE_FILES, p, format!("{p} would make Bazel take its folder for a package of its own, and the crate would lack the files there")));
        }
        return Ok(());
    }
    if segments.len() == 1 {
        if !ROOT_FILES.contains(&p) {
            return Err(policy_error(
                RULE_FILES,
                p,
                format!("{p} is not a file a can may have at its root (MODULE.bazel, BUILD.bazel, rack.toml, README.md, licences and notices, build.rt) unless it has a build.rt, which could read it"),
            ));
        }
        return Ok(());
    }
    check_source(p, &segments)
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

/// Whether the compiler, Bazel or the registry reads a file of a can, and not a build script alone: that file is text.
pub fn is_read_as_text(p: &str) -> bool {
    terms(p).is_none() && (ROOT_FILES.contains(&p) || p == SCRIPT_FILE || [".rt", ".rs", ".antt"].iter().any(|ending| p.ends_with(ending)))
}

/// Refuses a file that is not text where it is read as one.
fn check_text(f: &File) -> Result<()> {
    if f.data.contains(&0) || std::str::from_utf8(&f.data).is_err() {
        return Err(policy_error(RULE_FILES, &f.path, format!("{} is not UTF-8 text", f.path)));
    }
    Ok(())
}

/// A can tree that passed the policy, with its documents.
#[derive(Debug, Clone)]
pub struct Can {
    pub tree: Tree,
    pub manifest: Manifest,
    pub metadata: AuthorMetadata,
    /// Its BUILD.bazel gives a crate of it, its tests or its build script a library of the toolchain that not every one has.
    pub has_libraries: bool,
}

/// Checks the files of a can tree alone, before any is read as a document: their paths, number,
/// sizes and text, and that every file a can needs is there.
pub fn check_files(t: &Tree) -> Result<()> {
    if t.files.len() > MAX_FILES {
        return Err(policy_error(RULE_LIMITS, "", format!("the can has {} files, more than {MAX_FILES}", t.files.len())));
    }
    let mut total = 0usize;
    let script = t.get(SCRIPT_FILE).is_some();
    for f in &t.files {
        check_path(&f.path, script)?;
        if f.data.len() > MAX_FILE_BYTES {
            return Err(policy_error(RULE_LIMITS, &f.path, format!("{} has {} bytes, more than {MAX_FILE_BYTES}", f.path, f.data.len())));
        }
        total += f.data.len();
        if is_read_as_text(&f.path) {
            check_text(f)?;
        }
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
    Ok(())
}

/// The crates of a can tree, each with its files by the places that they have in it: the library, or each program.
fn crates_of(t: &Tree, m: &Manifest) -> Result<Vec<(rack_project::Member, BTreeMap<String, Vec<u8>>)>> {
    let files = t.held();
    let w = Workspace::alone(m.clone(), vec![])?.unrolled(&files)?;
    w.members.into_iter().filter(rack_project::Member::is_built).map(|c| c.files(&files).map(|held| (c, held))).collect()
}

/// Checks that a can tree has the one root of its library, or programs as a build has them: `src/main.*`, and those of `src/bin`.
pub fn check_root(t: &Tree, m: &Manifest) -> Result<()> {
    let (what, root) = if m.kind == "bin" { ("program", "src/main") } else { ("library crate", "src/lib") };
    let [rt, rs] = [".rt", ".rs"].map(|ending| format!("{root}{ending}"));
    let beside = m.kind == "bin" && t.files.iter().any(|e| e.path.starts_with(&format!("{}/", rack_project::BINS)));
    match (t.get(&rt).is_some(), t.get(&rs).is_some()) {
        (true, true) => return Err(policy_error(RULE_FILES, &rt, format!("a {what} has exactly one root, {rt} or {rs}"))),
        (false, false) if !beside => return Err(policy_error(RULE_FILES, &rt, format!("a {what} has exactly one root, {rt} or {rs}"))),
        _ => {}
    }
    crates_of(t, m).map(drop).map_err(|e| {
        let file = e.text("file").unwrap_or(rack_project::BINS).to_string();
        policy_error(RULE_FILES, &file, e.message.clone())
    })
}

/// Refuses a program whose command would hide one that every system has, or that scripts count on.
fn check_command(m: &Manifest) -> Result<()> {
    if m.kind == "bin" && rack_schema::names::standard_command(&m.name) {
        return Err(policy_error(RULE_NAME, MANIFEST_FILE, format!("{0} is the name of a standard command, which the program would hide: give it another name", m.name)));
    }
    Ok(())
}

/// A can tree's manifest, once its files are ones a can may hold.
pub(crate) fn read_manifest(t: &Tree) -> Result<Manifest> {
    check_files(t)?;
    let m = Manifest::parse(t.get(MANIFEST_FILE).unwrap_or_default()).map_err(|e| {
        let rule = if matches!(&e, rack_schema::Error::Field(f) if f.path == "name") { RULE_NAME } else { RULE_MANIFEST };
        Error::wrap(Code::Policy, e, "rack.toml is invalid").with("rule", rule).with("file", MANIFEST_FILE)
    })?;
    check_root(t, &m)?;
    Ok(m)
}

/// Checks a can tree against the publication policy of section 8.4, for the toolchain it is built
/// with: its paths, sizes and contents, its manifest and metadata, a program's name, its licence, its generated
/// Bazel files, which must be exactly what rack generates (so no arbitrary rule, hook, foreign
/// dependency, unproved module or axiom of its own), and its source, which may call C and no Rust, and whose items rack has to be able to
/// read: its page on the registry's site is made of them, and a site with a can that has none is not made at all.
pub fn check_can(t: &Tree, toolchain: &ToolchainManifest) -> Result<Can> {
    let m = read_manifest(t)?;
    check_command(&m)?;
    for path in &m.license_files {
        let place = place_of_named(path, t.files.iter().map(|f| f.path.as_str()));
        if t.get(&place).is_none() {
            return Err(policy_error(RULE_FILES, &place, format!("the can has no {place}, the file {path} that `{}` of rack.toml names", rack_schema::LICENSE_FILES)));
        }
    }
    if toolchain.id != m.toolchain {
        return Err(policy_error(RULE_TOOLCHAIN, MANIFEST_FILE, format!("rack.toml selects toolchain {}, but the can is checked with toolchain {}", m.toolchain, toolchain.id)));
    }

    let meta = m.author_metadata().map_err(|e| Error::wrap(Code::Policy, e, "rack.toml lacks what publishing needs").with("rule", RULE_MANIFEST).with("file", MANIFEST_FILE))?;
    check_filled_in(&m)?;
    licence_of(&meta.license)?;

    for f in t.files.iter().filter(|f| f.path.starts_with("src/")) {
        if let Some(line) = rack_source::foreign_code(&f.data).rust {
            return Err(policy_error(RULE_FOREIGN, &f.path, format!("{}:{line}: `extern \"Rust\"` calls a crate of Rust, which only rustc links, and rack has none: it links C, by `extern \"C\"`", f.path)).with("line", line as i64));
        }
    }

    let module = rack_project::generate_module(&m, toolchain)?;
    let shown = t.shows();
    if let Some(why) = rack_project::links_without_script(&m, shown.script) {
        return Err(policy_error(RULE_MANIFEST, MANIFEST_FILE, why));
    }
    // Which foreign code there is below it is told where its dependencies are at hand, by the build that the registry checks.
    let named = rack_project::Linked::named_in(t.get(BUILD_FILE).unwrap_or_default());
    let build = Workspace::build_of_package(&m, &t.held(), &Default::default(), |linked| linked.extend_beyond(&|name| name == m.name, &named))?;
    for (name, want) in [(MODULE_FILE, &module), (BUILD_FILE, &build)] {
        if t.get(name) != Some(want.as_slice()) {
            return Err(policy_error(
                RULE_GENERATED,
                name,
                format!("{name} is not the file rack generates from rack.toml and src/: a can has no hand-written Bazel rule, hook, foreign dependency, unproved module or axiom"),
            ));
        }
    }

    check_readable(t, &m)?;
    let has_libraries = Workspace::package_has_libraries(&m, &t.held())?;
    Ok(Can { tree: t.clone(), manifest: m, metadata: meta, has_libraries })
}

/// Reads the licence that a rack.toml declares, which has to be one that a can may be under.
pub(crate) fn licence_of(licence: &str) -> Result<Expr> {
    let refused = |why: String| policy_error(RULE_LICENSE, MANIFEST_FILE, format!("rack.toml's license {licence:?} is refused: {why}")).with("license", licence);
    let e = Expr::parse(licence).map_err(|why| refused(format!("it {why}")))?;
    match table().refuse(&e) {
        Some(why) => Err(refused(why.to_string())),
        None => Ok(e),
    }
}

/// What rack says of a can without a licence file. It is no reason to refuse it: the licence is what rack.toml declares, and its files are
/// the author's to answer for.
pub fn no_licence_remark(t: &Tree) -> Option<String> {
    (!t.files.iter().any(|f| rack_licenses::is_licence(&f.path))).then(|| "the can has no licence file: whoever takes it has the licence as rack.toml declares it alone".to_string())
}

/// Refuses a can whose rack.toml still says what `rack init` wrote for its author to replace.
fn check_filled_in(m: &Manifest) -> Result<()> {
    let left = rack_project::left_as_made(m);
    if left.is_empty() {
        return Ok(());
    }
    let what = |field: &&str| match *field {
        "description" => "in `description`, what the can does, in 1 to 256 characters",
        _ => "in `homepage`, the can's own https address, such as its repository's",
    };
    let write: Vec<&str> = left.iter().map(what).collect();
    Err(policy_error(RULE_MANIFEST, MANIFEST_FILE, format!("rack.toml still has the {} that `rack init` wrote. Write {}. Then run `rack lock`", left.join(" and the "), write.join("; and "))))
}

/// Reads the items of the can's crates as its page will.
fn check_readable(t: &Tree, m: &Manifest) -> Result<()> {
    for (c, held) in crates_of(t, m)? {
        let name = &c.manifest.name;
        let text = |path: &str, data: &[u8]| String::from_utf8(data.to_vec()).map_err(|_| policy_error(RULE_FILES, &c.authors_path(path), format!("{} is not UTF-8 text", c.authors_path(path))));
        let files: BTreeMap<String, String> = held.iter().filter(|(path, data)| path.starts_with("src/") && (is_read_as_text(path) || std::str::from_utf8(data).is_ok())).map(|(path, data)| Ok((path.clone(), text(path, data)?))).collect::<Result<_>>()?;
        if let Err(u) = rack_source::read_crate(rack_source::Source { name, files: &files, program: m.kind == "bin", tests: false }) {
            let (file, line) = (c.authors_path(&u.place.file), u.place.line);
            return Err(policy_error(RULE_UNREADABLE, &file, format!("rack cannot read the items of {name} for its reference: {file}:{line}: {}", u.why)).with("line", line as i64));
        }
    }
    Ok(())
}
