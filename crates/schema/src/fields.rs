//! Reading the fields of a document, each exactly once, and the checks their values must pass.

use std::collections::BTreeMap;
use std::fmt;

use crate::gourl;
use crate::json::{Member, Value};
use crate::names::{NAME_RULE, is_name, reserved};
use crate::time::{Time, parse_time};
use crate::version::{MAX_VERSION_BYTES, Version};
use crate::Error;

/// What is wrong with a field that its document does not have.
pub(crate) const UNKNOWN: &str = "is not a known field";

/// A document field that is missing, unknown or invalid, named by its path (for example
/// `cans[3].archive.sha256`), and in a manifest by its line.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FieldError {
    pub path: String,
    pub msg: String,
    pub line: Option<usize>,
}

impl fmt::Display for FieldError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if let Some(line) = self.line {
            write!(f, "line {line}: ")?;
        }
        if self.path.is_empty() { f.write_str(&self.msg) } else { write!(f, "{}: {}", self.path, self.msg) }
    }
}

impl std::error::Error for FieldError {}

pub(crate) fn field_error(path: &str, msg: impl Into<String>) -> Error {
    Error::Field(FieldError { path: path.to_string(), msg: msg.into(), line: None })
}

pub(crate) fn join(path: &str, name: &str) -> String {
    if path.is_empty() { name.to_string() } else { format!("{path}.{name}") }
}

pub(crate) fn index(path: &str, i: usize) -> String {
    format!("{path}[{i}]")
}

/// A check of a string value at a path.
pub(crate) type Check<'a> = &'a dyn Fn(&str, &str) -> Result<(), Error>;

pub(crate) fn any(_: &str, _: &str) -> Result<(), Error> {
    Ok(())
}

/// The members of a JSON object, read each exactly once; [`Object::done`] reports any member
/// its reader did not ask for.
pub(crate) struct Object<'a> {
    pub path: String,
    members: &'a [Member],
    read: Vec<bool>,
}

pub(crate) fn as_object<'a>(v: &'a Value, path: &str) -> Result<Object<'a>, Error> {
    match v {
        Value::Object(members) => Ok(Object { path: path.to_string(), members, read: vec![false; members.len()] }),
        other => Err(field_error(path, format!("must be an object, not {}", other.kind()))),
    }
}

pub(crate) fn as_integer(v: &Value, path: &str, min: i64, max: i64) -> Result<i64, Error> {
    let Value::Number(f) = v else {
        return Err(field_error(path, format!("must be an integer, not {}", v.kind())));
    };
    // Every integer rack reads is within ±2^53, where a double is exact.
    if f.trunc() != *f || f.abs() > 9.2e18 {
        return Err(field_error(path, "must be an integer"));
    }
    let n = *f as i64;
    if n < min || n > max {
        return Err(field_error(path, format!("must be from {min} to {max}, not {n}")));
    }
    Ok(n)
}

pub(crate) fn as_string(v: &Value, path: &str, check: Check) -> Result<String, Error> {
    let Value::String(s) = v else {
        return Err(field_error(path, format!("must be a string, not {}", v.kind())));
    };
    check(s, path)?;
    Ok(s.clone())
}

pub(crate) fn as_string_map(v: &Value, path: &str, max: Option<usize>, check_name: Check, check_value: Check) -> Result<BTreeMap<String, String>, Error> {
    let Value::Object(members) = v else {
        return Err(field_error(path, format!("must be an object, not {}", v.kind())));
    };
    if let Some(max) = max
        && members.len() > max
    {
        return Err(field_error(path, format!("has {} entries, more than {max}", members.len())));
    }
    let mut out = BTreeMap::new();
    for m in members {
        let at = join(path, &m.name);
        check_name(&m.name, &at)?;
        out.insert(m.name.clone(), as_string(&m.value, &at, check_value)?);
    }
    Ok(out)
}

impl<'a> Object<'a> {
    pub fn field(&mut self, name: &str) -> Result<(&'a Value, String), Error> {
        let path = join(&self.path, name);
        // Member names are unique: the parser refuses duplicates.
        match self.members.iter().position(|m| m.name == name) {
            Some(i) => {
                self.read[i] = true;
                Ok((&self.members[i].value, path))
            }
            None => Err(field_error(&path, "is required")),
        }
    }

    /// The members that no reader asked for.
    pub fn unread(&self) -> impl Iterator<Item = &'a Member> {
        self.members.iter().zip(&self.read).filter(|(_, read)| !**read).map(|(m, _)| m)
    }

    /// Fails if the object has a member that no reader asked for.
    pub fn done(&self) -> Result<(), Error> {
        match self.unread().next() {
            Some(m) => Err(field_error(&join(&self.path, &m.name), UNKNOWN)),
            None => Ok(()),
        }
    }

    pub fn integer(&mut self, name: &str, min: i64, max: i64) -> Result<i64, Error> {
        let (v, path) = self.field(name)?;
        as_integer(v, &path, min, max)
    }

    /// Reads the field `schema`, which must be 1.
    pub fn schema_version(&mut self) -> Result<(), Error> {
        self.integer("schema", 1, 1).map(|_| ())
    }

    pub fn string(&mut self, name: &str, check: Check) -> Result<String, Error> {
        let (v, path) = self.field(name)?;
        as_string(v, &path, check)
    }

    /// Reads a field that is null or a string.
    pub fn nullable_string(&mut self, name: &str, check: Check) -> Result<Option<String>, Error> {
        let (v, path) = self.field(name)?;
        match v {
            Value::Null => Ok(None),
            v => as_string(v, &path, check).map(Some),
        }
    }

    /// Whether the object has the field: a member that a document has only when it says something.
    pub fn has(&self, name: &str) -> bool {
        self.members.iter().any(|m| m.name == name)
    }

    pub fn array(&mut self, name: &str, max: usize) -> Result<(&'a [Value], String), Error> {
        let (v, path) = self.field(name)?;
        let Value::Array(elements) = v else {
            return Err(field_error(&path, format!("must be an array, not {}", v.kind())));
        };
        if elements.len() > max {
            return Err(field_error(&path, format!("has {} entries, more than {max}", elements.len())));
        }
        Ok((elements, path))
    }

    /// Reads an object whose names and values are all strings, each checked, of at most `max`
    /// entries when it is given.
    pub fn string_map(&mut self, name: &str, max: Option<usize>, check_name: Check, check_value: Check) -> Result<BTreeMap<String, String>, Error> {
        let (v, path) = self.field(name)?;
        as_string_map(v, &path, max, check_name, check_value)
    }

    pub fn time(&mut self, name: &str) -> Result<Time, Error> {
        let s = self.string(name, &check_time)?;
        Ok(parse_time(&s).expect("checked"))
    }

    pub fn object(&mut self, name: &str) -> Result<Object<'a>, Error> {
        let (v, path) = self.field(name)?;
        as_object(v, &path)
    }
}

// --- Value checks -----------------------------------------------------------------------

fn is_lower_hex(c: u8) -> bool {
    c.is_ascii_digit() || (b'a'..=b'f').contains(&c)
}

/// `0|[1-9][0-9]{0,8}`
fn version_part(p: &str) -> bool {
    let b = p.as_bytes();
    p == "0" || (!b.is_empty() && b.len() <= 9 && (b'1'..=b'9').contains(&b[0]) && b.iter().all(u8::is_ascii_digit))
}

/// `^(0|[1-9][0-9]{0,8})\.(0|[1-9][0-9]{0,8})\.(0|[1-9][0-9]{0,8})$`
pub(crate) fn is_version(s: &str) -> bool {
    let parts: Vec<&str> = s.split('.').collect();
    parts.len() == 3 && parts.iter().all(|p| version_part(p))
}

fn lower_hex_of(s: &str, n: usize) -> bool {
    s.len() == n && s.bytes().all(is_lower_hex)
}

/// `^[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}$`
pub fn is_uuid(s: &str) -> bool {
    let parts: Vec<&str> = s.split('-').collect();
    parts.len() == 5 && parts.iter().zip([8, 4, 4, 4, 12]).all(|(p, n)| lower_hex_of(p, n))
}

/// `^[A-Za-z0-9](?:[A-Za-z0-9]|-[A-Za-z0-9]){0,38}$`: letters and digits, single hyphens
/// between them, and at most 39 letters and digits.
pub(crate) fn is_login(s: &str) -> bool {
    let b = s.as_bytes();
    if b.is_empty() || !b[0].is_ascii_alphanumeric() || !b[b.len() - 1].is_ascii_alphanumeric() {
        return false;
    }
    let mut alnum = 0;
    for (i, &c) in b.iter().enumerate() {
        if c.is_ascii_alphanumeric() {
            alnum += 1;
        } else if c != b'-' || b[i - 1] == b'-' {
            return false;
        }
    }
    alnum <= 39
}

/// `^[0-9A-Za-z][0-9A-Za-z.+-]{0,63}$`
fn is_bazel_version(s: &str) -> bool {
    let b = s.as_bytes();
    !b.is_empty() && b.len() <= 64 && b[0].is_ascii_alphanumeric() && b[1..].iter().all(|&c| c.is_ascii_alphanumeric() || matches!(c, b'.' | b'+' | b'-'))
}

/// `^[A-Za-z0-9_][A-Za-z0-9._-]{0,127}$`
fn is_path_segment(s: &str) -> bool {
    let b = s.as_bytes();
    !b.is_empty()
        && b.len() <= 128
        && (b[0].is_ascii_alphanumeric() || b[0] == b'_')
        && b[1..].iter().all(|&c| c.is_ascii_alphanumeric() || matches!(c, b'.' | b'_' | b'-'))
}

/// `[A-Za-z0-9._-]{1,100}`, a GitHub repository name.
pub(crate) fn is_repo_name(s: &str) -> bool {
    !s.is_empty() && s.len() <= 100 && s.bytes().all(|c| c.is_ascii_alphanumeric() || matches!(c, b'.' | b'_' | b'-'))
}

fn matching(ok: bool, s: &str, path: &str, what: &str) -> Result<(), Error> {
    if ok { Ok(()) } else { Err(field_error(path, format!("{s:?} is not {what}"))) }
}

pub(crate) fn check_version(s: &str, path: &str) -> Result<(), Error> {
    matching(is_version(s), s, path, "a canonical MAJOR.MINOR.PATCH version")
}

/// Checks the version of a can, or the one that is asked for of it.
pub(crate) fn check_can_version(s: &str, path: &str) -> Result<(), Error> {
    if s.len() > MAX_VERSION_BYTES {
        return Err(field_error(path, format!("has {} bytes, more than {MAX_VERSION_BYTES}: files that are published for a version have it in their names, and no file system takes a name of more than 255 bytes", s.len())));
    }
    Version::parse(s).map(|_| ()).map_err(|why| field_error(path, format!("{s:?} is not a version: {why}")))
}

pub(crate) fn check_digest(s: &str, path: &str) -> Result<(), Error> {
    matching(lower_hex_of(s, 64), s, path, "a SHA-256 digest of 64 lowercase hex characters")
}

pub(crate) fn check_commit(s: &str, path: &str) -> Result<(), Error> {
    matching(lower_hex_of(s, 40), s, path, "a full commit of 40 lowercase hex characters")
}

/// Checks what a can is called, where a document names one. Whether the name may be given is
/// [`check_project_name`]'s, so that no document already published depends on what is reserved now.
pub(crate) fn check_can_name(s: &str, path: &str) -> Result<(), Error> {
    matching(is_name(s), s, path, &format!("a can's name ({NAME_RULE})"))
}

pub(crate) fn check_login(s: &str, path: &str) -> Result<(), Error> {
    matching(is_login(s), s, path, "a GitHub login")
}

pub(crate) fn check_uuid(s: &str, path: &str) -> Result<(), Error> {
    matching(is_uuid(s), s, path, "a lowercase UUID")
}

pub(crate) fn check_bazel(s: &str, path: &str) -> Result<(), Error> {
    matching(is_bazel_version(s), s, path, "a Bazel version")
}

pub(crate) fn check_project_name(s: &str, path: &str) -> Result<(), Error> {
    matching(is_name(s), s, path, &format!("a project's name ({NAME_RULE})"))?;
    match reserved(s) {
        Some(why) => Err(field_error(path, format!("{s:?} is reserved: it {why}"))),
        None => Ok(()),
    }
}

/// A string of `min` to `max` Unicode characters with no control characters.
pub(crate) fn bounded_text(min: usize, max: usize) -> impl Fn(&str, &str) -> Result<(), Error> {
    move |s, path| {
        let n = s.chars().count();
        if n < min || n > max {
            return Err(field_error(path, format!("has {n} characters, not {min} to {max}")));
        }
        if s.chars().any(|r| (r as u32) < 0x20 || r == '\u{7f}') {
            return Err(field_error(path, "has a control character"));
        }
        Ok(())
    }
}

/// A string of at most `max` bytes.
pub(crate) fn bounded_bytes(max: usize) -> impl Fn(&str, &str) -> Result<(), Error> {
    move |s, path| {
        if s.len() > max {
            return Err(field_error(path, format!("has {} bytes, more than {max}", s.len())));
        }
        Ok(())
    }
}

pub(crate) fn one_of(values: &[&'static str]) -> impl Fn(&str, &str) -> Result<(), Error> {
    move |s, path| {
        if values.contains(&s) {
            return Ok(());
        }
        Err(field_error(path, format!("{s:?} is not one of {}", values.join(", "))))
    }
}

pub(crate) fn check_time(s: &str, path: &str) -> Result<(), Error> {
    parse_time(s).map(|_| ()).map_err(|e| field_error(path, e))
}

/// A reviewed relative path: segments of letters, digits, '.', '_' and '-', none of them "."
/// or "..", joined by single slashes.
pub(crate) fn check_relative_path(s: &str, path: &str) -> Result<(), Error> {
    if s.is_empty() || s.len() > 256 {
        return Err(field_error(path, "must be a relative path of 1 to 256 bytes"));
    }
    for segment in s.split('/') {
        if segment == "." || segment == ".." || !is_path_segment(segment) {
            return Err(field_error(path, format!("{s:?} is not a plain relative path")));
        }
    }
    Ok(())
}

/// The bound on every URL rack reads.
pub const MAX_URL_LENGTH: usize = 2048;

/// Validates a URL that rack may fetch or show: absolute, https, with a host, and without user
/// information, a fragment, whitespace or control characters. It returns the parsed URL.
pub fn parse_https_url(s: &str) -> Result<gourl::Url, String> {
    if s.is_empty() || s.len() > MAX_URL_LENGTH {
        return Err(format!("URL has {} bytes, not 1 to {MAX_URL_LENGTH}", s.len()));
    }
    if s.chars().any(|r| r <= ' ' || r == '\u{7f}' || r > '\u{7e}') {
        return Err(format!("URL {s:?} has a space, a control or a non-ASCII character"));
    }
    let u = gourl::parse(s).map_err(|e| format!("URL {s:?} does not parse: {e}"))?;
    if u.scheme != "https" {
        return Err(format!("URL {s:?} is not https"));
    }
    if !u.opaque.is_empty() || u.host.is_empty() || u.hostname().is_empty() {
        return Err(format!("URL {s:?} has no host"));
    }
    if u.has_user {
        return Err(format!("URL {s:?} carries user information"));
    }
    if !u.fragment.is_empty() || s.contains('#') {
        return Err(format!("URL {s:?} has a fragment"));
    }
    if u.host.contains('\\') {
        return Err(format!("URL {s:?} has a backslash in its host"));
    }
    Ok(u)
}

pub(crate) fn check_https_url(s: &str, path: &str) -> Result<(), Error> {
    parse_https_url(s).map(|_| ()).map_err(|e| field_error(path, e))
}

/// The channels a release registry publishes on.
const CHANNELS: [&str; 2] = ["release", "nightly"];

/// Validates the URL of a file a release registry publishes: the registry's anchor, then
/// `/PRODUCT/CHANNEL/VERSION/FILE`, with no port and no query.
pub fn parse_release_url(s: &str) -> Result<gourl::Url, String> {
    let u = parse_https_url(s)?;
    if u.host != u.hostname() || !u.raw_query.is_empty() || u.force_query {
        return Err(format!("URL {s:?} is not a release registry's file: it has a port or a query"));
    }
    let escaped = u.escaped_path();
    let parts: Vec<&str> = escaped.strip_prefix('/').unwrap_or(&escaped).split('/').collect();
    let plain = |p: &&str| *p != "." && *p != ".." && is_repo_name(p);
    let [.., product, channel, version, file] = parts[..] else {
        return Err(format!("URL {s:?} is not of the form https://REGISTRY/PRODUCT/CHANNEL/VERSION/FILE"));
    };
    let (version, file) = (in_address(version), in_address(file));
    let at = parts.len() - 2;
    if !parts[..at].iter().all(plain) || !is_path_segment(&version.replace('+', "")) || !is_file_name(&file) {
        return Err(format!("URL {s:?} has a path segment that is empty, a dot segment, or not plain letters, digits, '.', '_' and '-', nor %2B for a plus sign"));
    }
    if !is_product(product) || !CHANNELS.contains(&channel) || Version::parse(&version).is_err() {
        return Err(format!("URL {s:?} is not of the form https://REGISTRY/PRODUCT/CHANNEL/VERSION/FILE"));
    }
    Ok(u)
}

/// `[a-z][a-z0-9_-]{0,63}`, a product's name in a release registry.
fn is_product(s: &str) -> bool {
    let b = s.as_bytes();
    (1..=64).contains(&b.len()) && b[0].is_ascii_lowercase() && b.iter().all(|&c| c.is_ascii_lowercase() || c.is_ascii_digit() || matches!(c, b'_' | b'-'))
}

/// What a part of a published file's address says. A plus sign, which a version may have, is written %2B there, since some servers take
/// one that stands for itself for a space. So `+` is no plain part.
fn in_address(part: &str) -> String {
    if part.contains('+') { String::new() } else { part.replace("%2B", "+") }
}

/// A version or a file's name as a part of the address of what is published.
pub fn address_part(s: &str) -> String {
    s.replace('+', "%2B")
}

/// `[A-Za-z0-9][A-Za-z0-9._+-]{0,254}`, the name of a published file, which holds a digest.
fn is_file_name(s: &str) -> bool {
    let b = s.as_bytes();
    (1..=255).contains(&b.len()) && b[0].is_ascii_alphanumeric() && b.iter().all(|&c| c.is_ascii_alphanumeric() || matches!(c, b'.' | b'_' | b'-' | b'+'))
}

pub(crate) fn check_release_url(s: &str, path: &str) -> Result<(), Error> {
    parse_release_url(s).map(|_| ()).map_err(|e| field_error(path, e))
}
