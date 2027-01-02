//! The versions of cans: those of Semantic Versioning 2.0.0, read as Cargo reads them. The order, what a version
//! [gives](Version::gives), [`newest`] and [`update`] follow the Lean model in formal/RackFormal/Project.lean, and [`bare`] and
//! [`slot`] formal/RackFormal/Catalog.lean, definition by definition; a defect is fixed there first. tests/model checks the two against
//! each other.
//!
//! Toolchains and rack itself have versions of three numbers alone, which [`check_version_string`](crate::check_version_string) checks.

use std::cmp::Ordering;
use std::fmt;

/// The most bytes of a version. The longest name of a file that is published for one is that of its proof results,
/// `results-NAME-VERSION-toolchain-ID-SHA256.tar.gz`, and no file system takes a name of more than 255 bytes.
pub const MAX_VERSION_BYTES: usize = 255 - ("results--".len() + crate::names::MAX_NAME + "-toolchain-".len() + MAX_TOOLCHAIN_ID + "-".len() + 64 + ".tar.gz".len());

/// Three numbers of nine digits, and the dots.
const MAX_TOOLCHAIN_ID: usize = 29;

/// One part of what makes a version a pre-release. Numbers come before words.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub enum Part {
    Number(u64),
    /// ASCII letters, digits and hyphens, not digits alone.
    Word(String),
}

/// A version. Two that differ in build metadata alone are equal: it has no part in the order, nor in what a request takes.
#[derive(Debug, Clone)]
pub struct Version {
    pub major: u64,
    pub minor: u64,
    pub patch: u64,
    /// What makes it a pre-release, or nothing of a release.
    pub pre: Vec<Part>,
    /// What follows the plus sign, or nothing.
    pub build: String,
}

impl PartialEq for Version {
    fn eq(&self, o: &Version) -> bool {
        self.cmp(o) == Ordering::Equal
    }
}

impl Eq for Version {}

impl PartialOrd for Version {
    fn partial_cmp(&self, o: &Version) -> Option<Ordering> {
        Some(self.cmp(o))
    }
}

impl Ord for Version {
    /// The first part of a pre-release that differs decides, fewer parts come before more, and a pre-release comes before its release.
    fn cmp(&self, o: &Version) -> Ordering {
        let numbers = |v: &Version| (v.major, v.minor, v.patch);
        numbers(self).cmp(&numbers(o)).then_with(|| match (self.is_release(), o.is_release()) {
            (false, false) => self.pre.cmp(&o.pre),
            (a, b) => a.cmp(&b),
        })
    }
}

impl fmt::Display for Version {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}.{}.{}", self.major, self.minor, self.patch)?;
        for (i, part) in self.pre.iter().enumerate() {
            f.write_str(if i == 0 { "-" } else { "." })?;
            match part {
                Part::Number(n) => write!(f, "{n}")?,
                Part::Word(w) => f.write_str(w)?,
            }
        }
        if !self.build.is_empty() { write!(f, "+{}", self.build) } else { Ok(()) }
    }
}

/// What is wrong with a number of a version, `what` says which.
fn number(s: &str, what: &str) -> Result<u64, String> {
    if s.is_empty() {
        return Err(format!("its {what} is missing"));
    }
    if let Some(c) = s.chars().find(|c| !c.is_ascii_digit()) {
        return Err(format!("its {what} has {c:?}, which is no digit"));
    }
    if s.len() > 1 && s.starts_with('0') {
        return Err(format!("its {what}, {s}, begins with a zero"));
    }
    s.parse().map_err(|_| format!("its {what}, {s}, is more than {}", u64::MAX))
}

/// The parts between the dots of a pre-release or of build metadata, `what` says which.
fn parts<'a>(s: &'a str, what: &str) -> Result<Vec<&'a str>, String> {
    let parts: Vec<&str> = s.split('.').collect();
    for p in &parts {
        if p.is_empty() {
            return Err(format!("its {what} has an empty part"));
        }
        if let Some(c) = p.chars().find(|c| !c.is_ascii_alphanumeric() && *c != '-') {
            return Err(format!("its {what} has {c:?}, and takes letters, digits, hyphens and dots"));
        }
    }
    Ok(parts)
}

impl Version {
    /// Reads MAJOR.MINOR.PATCH, with -PRE-RELEASE and +BUILD if it has them. An error says what is wrong, as the end of a sentence.
    pub fn parse(s: &str) -> Result<Version, String> {
        let (rest, build) = s.split_once('+').map_or((s, None), |(rest, build)| (rest, Some(build)));
        let (numbers, pre) = rest.split_once('-').map_or((rest, None), |(numbers, pre)| (numbers, Some(pre)));
        let mut each = numbers.split('.');
        let mut next = |what| number(each.next().unwrap_or_default(), what);
        let (major, minor, patch) = (next("major version")?, next("minor version")?, next("patch version")?);
        if each.next().is_some() {
            return Err("it has more than three numbers".into());
        }
        let part = |p: &str| {
            if !p.bytes().all(|b| b.is_ascii_digit()) {
                return Ok(Part::Word(p.into()));
            }
            // Cargo takes a longer number there, and Bazel, which resolves every build's versions, takes none.
            let why = |e: String| if e.contains("is more than") { format!("{e}, the most that Bazel reads") } else { e };
            number(p, "pre-release number").map(Part::Number).map_err(why)
        };
        let pre = pre.map_or(Ok(vec![]), |pre| parts(pre, "pre-release")?.into_iter().map(part).collect::<Result<_, String>>())?;
        if let Some(build) = build {
            parts(build, "build metadata")?;
        }
        Ok(Version { major, minor, patch, pre, build: build.unwrap_or_default().into() })
    }

    /// A version that a document has, which was checked where it was read.
    pub fn of(s: &str) -> Version {
        Version::parse(s).unwrap_or_else(|why| panic!("{s:?} is not a checked version: {why}"))
    }

    pub fn is_release(&self) -> bool {
        self.pre.is_empty()
    }

    /// The model's sameNumbers.
    fn same_numbers(&self, o: &Version) -> bool {
        (self.major, self.minor, self.patch) == (o.major, o.minor, o.patch)
    }

    /// Whether this version gives what a request asks: the same major version, and no earlier; and a pre-release only where the
    /// request names one of the same three numbers.
    pub fn gives(&self, asked: &Version) -> bool {
        self.major == asked.major && asked <= self && (self.is_release() || self.same_numbers(asked))
    }
}

/// Orders two checked versions.
pub fn compare_versions(a: &str, b: &str) -> Ordering {
    Version::of(a).cmp(&Version::of(b))
}

/// The newest of some versions: the greatest release, or where there is none the greatest pre-release.
pub fn newest<'a>(all: impl Iterator<Item = &'a str> + Clone) -> Option<&'a str> {
    let largest = |release: bool| all.clone().map(|s| (Version::of(s), s)).filter(|(v, _)| v.is_release() == release).max_by(|a, b| a.0.cmp(&b.0)).map(|(_, s)| s);
    largest(true).or_else(|| largest(false))
}

/// What an update takes for a dependency that is at `current`: the newest that gives it.
pub fn update<'a>(current: &str, all: impl Iterator<Item = &'a str> + Clone) -> Option<&'a str> {
    let current = Version::of(current);
    newest(all.filter(|v| Version::of(v).gives(&current)))
}

/// A version without its build metadata, as a request names it and as Bazel does.
pub fn bare(version: &str) -> &str {
    version.split('+').next().unwrap_or_default()
}

/// The place that a version takes among a can's: no two of one can may differ in build metadata alone, or in the case of letters alone.
pub fn slot(version: &str) -> String {
    bare(version).to_ascii_lowercase()
}

/// Whether a request for the version `asked` names the release `version`: they are one but for build metadata.
pub fn names_release(asked: &str, version: &str) -> bool {
    bare(asked) == bare(version)
}

#[cfg(test)]
mod tests {
    use super::*;

    // Semantic Versioning 2.0.0, section 11, and the card's own.
    #[test]
    fn versions_are_ordered_as_the_specification_orders_them() {
        for ascending in [
            &["1.0.0", "2.0.0", "2.1.0", "2.1.1"][..],
            &["1.0.0-alpha", "1.0.0-alpha.1", "1.0.0-alpha.beta", "1.0.0-beta", "1.0.0-beta.2", "1.0.0-beta.11", "1.0.0-rc.1", "1.0.0"],
            &["0.1.0-preview.9", "0.1.0-preview.23", "0.1.0", "0.1.1-a"],
            &["0.0.20231215120000", "0.0.18446744073709551614", "0.0.18446744073709551615"],
        ] {
            for (i, a) in ascending.iter().enumerate() {
                for (j, b) in ascending.iter().enumerate() {
                    assert_eq!(compare_versions(a, b), i.cmp(&j), "{a} and {b}");
                }
                assert_eq!(Version::of(a).to_string(), *a);
            }
        }
        // Section 10: build metadata has no part in it.
        for (a, b) in [("1.0.0+20130313144700", "1.0.0"), ("1.0.0-beta+exp.sha.5114f85", "1.0.0-beta+21AF26D3---117B344092BD")] {
            assert_eq!(compare_versions(a, b), Ordering::Equal);
            assert_eq!(Version::of(a).to_string(), a);
        }
    }

    // Those that Cargo's own reader takes and refuses, but for the bound of a pre-release number.
    #[test]
    fn what_is_no_version_is_refused_by_name() {
        for good in ["1.0.0-0A.is.legal", "1.0.0-alpha-a.b-c", "1.0.0--", "1.0.0+0.build.1-rc.10000aaa-kk-0.1", "1.0.0+001", "2.0.9+zstd.1.5.5", "1.0.0-0", "1.0.0-01a"] {
            assert_eq!(Version::parse(good).unwrap().to_string(), good);
        }
        for (bad, why) in [
            ("", "its major version is missing"),
            ("1", "its minor version is missing"),
            ("1.2", "its patch version is missing"),
            ("1.2.3.4", "more than three numbers"),
            ("v1.2.3", "its major version has 'v', which is no digit"),
            ("1.02.3", "its minor version, 02, begins with a zero"),
            ("1.2.18446744073709551616", "its patch version, 18446744073709551616, is more than 18446744073709551615"),
            ("1.2.3-", "its pre-release has an empty part"),
            ("1.2.3-rc..1", "its pre-release has an empty part"),
            ("1.2.3-rc.01", "its pre-release number, 01, begins with a zero"),
            ("1.2.3-rc_1", "its pre-release has '_'"),
            ("1.2.3-18446744073709551616", "the most that Bazel reads"),
            ("1.2.3+", "its build metadata has an empty part"),
            ("1.2.3+a+b", "its build metadata has '+'"),
            ("1.2.3 ", "its patch version has ' ', which is no digit"),
        ] {
            let e = Version::parse(bad).unwrap_err();
            assert!(e.contains(why), "{bad:?}: {e}");
        }
    }

    // Each answer is that of cargo 1.100.1 to a dependency that asks for the second version, with the first alone in the registry.
    #[test]
    fn a_version_gives_what_cargo_takes_it_for() {
        for (own, asked, cargo) in [
            ("1.1.0", "1.0.0", true),
            ("1.0.0", "1.1.0", false),
            ("2.0.0", "1.0.0", false),
            ("0.1.0-preview.23", "0.1.0-preview.9", true),
            ("0.1.0-preview.9", "0.1.0-preview.23", false),
            ("0.1.0", "0.1.0-preview.23", true),
            ("0.1.0-preview.23", "0.1.0", false),
            ("1.1.0-rc.1", "1.0.0", false),
            ("1.2.1-rc.1", "1.2.0-rc.1", false),
            ("1.3.0-rc.1", "1.2.0-rc.1", false),
            ("2.0.9+zstd.1.5.5", "2.0.9", true),
            ("2.0.9", "2.0.9+zstd.1.5.5", true),
        ] {
            assert_eq!(Version::of(own).gives(&Version::of(asked)), cargo, "{own} for {asked}");
        }
    }

    // `cargo add NAME` and `cargo update` of cargo 1.100.1, with these versions in the registry.
    #[test]
    fn the_newest_and_the_update_are_those_that_cargo_takes() {
        for (all, cargo_add) in [
            (&["0.1.0-preview.9", "0.1.0-preview.23"][..], "0.1.0-preview.23"),
            (&["1.0.0", "1.1.0-rc.1"], "1.0.0"),
            (&["0.1.0-preview.23", "0.1.0", "0.2.0-rc.1"], "0.1.0"),
            (&["1.2.0-rc.1", "1.2.0-rc.2", "1.2.1-rc.1", "1.3.0-rc.1"], "1.3.0-rc.1"),
        ] {
            assert_eq!(newest(all.iter().copied()), Some(cargo_add), "{all:?}");
        }
        assert_eq!(newest(std::iter::empty()), None);
        for (current, all, cargo_update) in [
            ("0.1.0-preview.9", &["0.1.0-preview.9", "0.1.0-preview.23"][..], "0.1.0-preview.23"),
            ("0.1.0-preview.23", &["0.1.0-preview.23", "0.1.0", "0.2.0-rc.1"], "0.1.0"),
            ("1.2.0-rc.1", &["1.2.0-rc.1", "1.2.0-rc.2", "1.2.1-rc.1", "1.3.0-rc.1"], "1.2.0-rc.2"),
            ("1.1.0-rc.1", &["1.0.0", "1.1.0-rc.1"], "1.1.0-rc.1"),
            ("1.0.0", &["1.0.0", "1.1.0-rc.1"], "1.0.0"),
        ] {
            assert_eq!(update(current, all.iter().copied()), Some(cargo_update), "from {current} among {all:?}");
        }
    }
}
