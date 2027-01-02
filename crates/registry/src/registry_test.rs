//! rack's tests of the registry's files and discovery.

use std::collections::BTreeMap;
use std::fs;
use std::path::Path;

use rack_failure::Code;
use rack_registrytest::{Catalog, Home, Library, SyntheticToolchain, fixtures, publish, record};
use rack_schema::{Payload, ToolchainBazel, ToolchainManifest, ToolchainTools, Status, Time};

use super::*;

pub(crate) const TOOLCHAIN_ID: &str = "0.1.0";
pub(crate) const OTHER: &str = "0.9.0";

pub(crate) fn test_toolchain() -> ToolchainManifest {
    let mut m = SyntheticToolchain::new(TOOLCHAIN_ID).manifest;
    m.tools = ToolchainTools { bazel: String::new(), rattle: String::new(), antt: String::new() };
    m.bazel = ToolchainBazel { module: "rattle".into(), registry: String::new(), distdir: String::new(), build_flags: vec![] };
    m
}

/// 2026-12-19T00:00:00Z.
pub(crate) fn published() -> Time {
    rack_schema::parse_time("2026-12-19T00:00:00Z").unwrap()
}

/// A parsed catalog of the fixture libraries, with both toolchains listed.
pub(crate) fn fixture_catalog(libs: &[Library]) -> rack_trust::Catalog {
    let records = publish(None, libs, published()).unwrap();
    let mut cat = Catalog { sequence: 1, issued: published(), previous: None, toolchains: vec![], cans: records, files: vec![], before: None, before_cans: None };
    for id in [TOOLCHAIN_ID, OTHER] {
        let syn = SyntheticToolchain::new(id);
        cat.toolchains.push(record(&syn.manifest, &syn.archive(), Status::Active, published()));
    }
    let payload = cat.payload();
    let mut parsed = Payload::parse(&payload).unwrap();
    parsed.join(&cat.beside());
    rack_trust::Catalog { envelope: cat.envelope(), payload, parsed, platforms: Some(cat.platforms()), later: vec![] }
}

pub(crate) fn latest() -> rack_trust::Catalog {
    fixture_catalog(&fixtures(TOOLCHAIN_ID, OTHER))
}

pub(crate) fn deps(pairs: &[(&str, &str)]) -> BTreeMap<String, String> {
    pairs.iter().map(|(n, v)| (n.to_string(), v.to_string())).collect()
}

fn both(c: &rack_trust::Catalog) -> Catalogs<'_> {
    Catalogs { snapshot: &c.parsed, latest: c }
}

#[test]
fn module_and_source_files() {
    let c = latest();
    let right = c.parsed.cans.iter().find(|r| r.name == "right").unwrap();
    let want = "module(\n    name = \"can.right\",\n    version = \"1.0.0\",\n    compatibility_level = 1,\n)\n\nbazel_dep(name = \"rattle\", version = \"0.1.0\")\nbazel_dep(name = \"can.base\", version = \"1.1.0\", repo_name = \"base\")\n";
    assert_eq!(String::from_utf8(module_file(right, &test_toolchain())).unwrap(), want);
    let source = source_file(right, "/cas").unwrap();
    let integrity = sri(&right.archive.sha256).unwrap();
    let want_source = format!(
        r#"{{"archive_type":"tar.gz","integrity":"{integrity}","strip_prefix":"right-1.0.0","type":"archive","url":"file:///cas/sha256/{}"}}"#,
        right.archive.sha256
    );
    assert_eq!(String::from_utf8(source).unwrap(), want_source);
    // RFC 4648 base64 of the raw digest of the empty string.
    assert_eq!(sri("e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855").unwrap(), "sha256-47DEQpj8HBSa+/TImW+5JCeuQeRkm5NMpJWZG3hSuFU=");
    assert!(sri("zz").is_err(), "SRI of a bad digest");
}

fn read_tree(root: &Path) -> BTreeMap<String, String> {
    fn walk(root: &Path, dir: &Path, out: &mut BTreeMap<String, String>) {
        for e in fs::read_dir(dir).unwrap() {
            let p = e.unwrap().path();
            if p.is_dir() {
                walk(root, &p, out);
            } else {
                out.insert(p.strip_prefix(root).unwrap().to_string_lossy().into_owned(), fs::read_to_string(&p).unwrap());
            }
        }
    }
    let mut out = BTreeMap::new();
    walk(root, root, &mut out);
    out
}

#[test]
fn materialize_is_deterministic_and_complete() {
    let c = latest();
    let d = discover(both(&c), &Running::for_registry(TOOLCHAIN_ID), &Roots::project("app", deps(&[("left", "1.0.0"), ("right", "1.0.0")])), Mode::ForNewLock).unwrap();
    let home = Home::new("materialize");
    let read = |n: &str| {
        let dir = home.path().join(n).join("registry");
        fs::create_dir_all(dir.parent().unwrap()).unwrap();
        materialize(&dir, &d.exposed(&c), &test_toolchain(), &Sources { cas_dir: "/cas", ..Sources::default() }).unwrap();
        read_tree(&dir)
    };
    let (a, b) = (read("a"), read("b"));
    assert_eq!(a, b, "two materializations differ");
    let want = [
        "bazel_registry.json",
        "modules/can.base/1.0.0/MODULE.bazel",
        "modules/can.base/1.0.0/source.json",
        "modules/can.base/1.1.0/MODULE.bazel",
        "modules/can.base/1.1.0/source.json",
        "modules/can.base/metadata.json",
        "modules/can.left/1.0.0/MODULE.bazel",
        "modules/can.left/1.0.0/source.json",
        "modules/can.left/metadata.json",
        "modules/can.right/1.0.0/MODULE.bazel",
        "modules/can.right/1.0.0/source.json",
        "modules/can.right/metadata.json",
    ];
    assert_eq!(a.keys().collect::<Vec<_>>(), want.iter().collect::<Vec<_>>());
    assert_eq!(a["modules/can.base/metadata.json"], r#"{"homepage":"https://cans.test/base","maintainers":[],"versions":["1.0.0","1.1.0"],"yanked_versions":{}}"#);
    assert_eq!(materialize(home.path(), &[], &test_toolchain(), &Sources::default()).unwrap_err().code, Code::Io, "over an existing folder");
}

// T04's resolution failures that the catalog alone decides.
#[test]
fn discover_failures() {
    let c = latest();
    type Case = (&'static str, &'static [(&'static str, &'static str)], Code, &'static str);
    let cases: [Case; 9] = [
        ("missing release", &[("base", "1.3.0")], Code::Resolution, "base@1.3.0, which the catalog does not list"),
        ("missing can", &[("nothing", "1.0.0")], Code::Resolution, "does not list"),
        ("missing transitively", &[("on_missing", "1.0.0")], Code::Resolution, "on_missing@1.0.0 asks for phantom@1.0.0"),
        ("yanked minimum", &[("yanked", "1.0.0")], Code::Yanked, "superseded by 1.1.0"),
        // A higher version elsewhere does not excuse a yanked minimum.
        ("yanked minimum transitively", &[("yanked", "1.1.0"), ("on_yanked", "1.0.0")], Code::Yanked, "yanked@1.0.0"),
        ("revoked", &[("revoked", "1.0.0")], Code::Revoked, "a defect"),
        ("wrong toolchain", &[("other_toolchain", "1.0.0")], Code::Resolution, "not checked with toolchain 0.1.0"),
        ("incompatible major", &[("left", "1.0.0"), ("major", "1.0.0")], Code::Resolution, "one major version"),
        ("incompatible major direct", &[("base", "2.0.0"), ("left", "1.0.0")], Code::Resolution, "one major version"),
    ];
    for (name, direct, code, mention) in cases {
        let err = discover(both(&c), &Running::for_registry(TOOLCHAIN_ID), &Roots::project("app", deps(direct)), Mode::ForNewLock).expect_err(name);
        assert!(err.code == code && err.to_string().contains(mention), "{name}: {err} ({}), want {code} mentioning {mention:?}", err.code);
    }
}

/// A catalog in which `raises` has `old` taken in version 1.1.0, so that 1.0.0, which alone asks for these, is read and not taken.
fn asked_for_by_one_that_is_not_taken(below: &[Library]) -> rack_trust::Catalog {
    let of = |name: &str, version: &str, needs: &[(&str, &str)]| Library::new(name, version, needs, String::new(), &[TOOLCHAIN_ID]);
    let needs: Vec<(&str, &str)> = below.iter().map(|l| (l.name.as_str(), l.version.as_str())).collect();
    fixture_catalog(&[&[of("old", "1.0.0", &needs), of("old", "1.1.0", &[]), of("raises", "1.0.0", &[("old", "1.1.0")])], below].concat())
}

// What only a release asks for that is not taken itself has to be a release that may be used, as any other.
#[test]
fn a_release_that_is_read_and_not_taken_asks_for_none_that_may_not_be_used() {
    let of = |name: &str, toolchain: &str, state: Status| Library { state, reason: "a mistake".into(), ..Library::new(name, "1.0.0", &[], String::new(), &[toolchain]) };
    for (below, code, mention) in [
        (of("gone", TOOLCHAIN_ID, Status::Yanked), Code::Yanked, "gone@1.0.0 is yanked"),
        (of("gone", TOOLCHAIN_ID, Status::Revoked), Code::Revoked, "gone@1.0.0 is revoked"),
        (of("other", OTHER, Status::Active), Code::Resolution, "old@1.0.0 asks for other@1.0.0, which was not checked with toolchain 0.1.0"),
    ] {
        let c = asked_for_by_one_that_is_not_taken(&[below]);
        let e = discover(both(&c), &Running::for_registry(TOOLCHAIN_ID), &Roots::project("app", deps(&[("old", "1.0.0"), ("raises", "1.0.0")])), Mode::ForNewLock).unwrap_err();
        assert!(e.code == code && e.to_string().contains(mention), "{e}");
    }
}

/// Releases of `wire`, and `asks_N`, each of which asks for one version of it.
fn wires(versions: &[&str], asked: &[&str]) -> rack_trust::Catalog {
    let of = |name: &str, version: &str, needs: &[(&str, &str)]| Library::new(name, version, needs, String::new(), &[TOOLCHAIN_ID]);
    let mut all: Vec<Library> = versions.iter().map(|v| of("wire", v, &[])).collect();
    all.extend(asked.iter().enumerate().map(|(i, v)| of(&format!("asks_{i}"), "1.0.0", &[("wire", v)])));
    fixture_catalog(&all)
}

// Cargo 1.100.1 answers each of these the same way, with crates of these versions that ask with `^`: it takes the version, or it finds none
// ("failed to select a version for `wire`") where one of two that use it names a pre-release and the other does not.
#[test]
fn a_pre_release_is_taken_only_by_who_names_one_of_the_same_numbers() {
    let all = ["1.0.0", "1.1.0-rc.1", "1.1.0-rc.2", "1.1.0", "1.2.0-rc.1"];
    for (asked, takes) in [
        (&["1.1.0-rc.1"][..], Ok("1.1.0-rc.1")),
        (&["1.1.0-rc.1", "1.1.0-rc.2"], Ok("1.1.0-rc.2")),
        (&["1.1.0-rc.1", "1.1.0"], Ok("1.1.0")),
        (&["1.0.0", "1.1.0-rc.1"], Err("asks_1@1.0.0 asks for wire@1.1.0-rc.1, a pre-release, and asks_0@1.0.0 asks for wire@1.0.0, which takes a release")),
        (&["1.1.0-rc.1", "1.0.0"], Err("asks_0@1.0.0 asks for wire@1.1.0-rc.1, a pre-release, and asks_1@1.0.0 asks for wire@1.0.0, which takes a release")),
        (&["1.1.0-rc.1", "1.2.0-rc.1"], Err("asks_1@1.0.0 asks for wire@1.2.0-rc.1, a pre-release, and asks_0@1.0.0 asks for wire@1.1.0-rc.1")),
    ] {
        let c = wires(&all, asked);
        let direct: Vec<(String, &str)> = (0..asked.len()).map(|i| (format!("asks_{i}"), "1.0.0")).collect();
        let direct = direct.iter().map(|(n, v)| (n.clone(), v.to_string())).collect();
        let got = discover(both(&c), &Running::for_registry(TOOLCHAIN_ID), &Roots::project("app", direct), Mode::ForNewLock).map(|d| d.wanted()["wire"].clone());
        match (got, takes) {
            (Ok(got), Ok(want)) => assert_eq!(got, want, "{asked:?}"),
            (Err(e), Err(why)) => assert!(e.code == Code::Resolution && e.to_string().contains(why), "{asked:?}: {e}"),
            (got, want) => panic!("{asked:?}: {got:?}, want {want:?}"),
        }
    }
    // A project that names no pre-release gets none, whatever is newer.
    let c = wires(&all, &["1.0.0"]);
    assert_eq!(discover(both(&c), &Running::for_registry(TOOLCHAIN_ID), &Roots::project("app", deps(&[("asks_0", "1.0.0")])), Mode::ForNewLock).unwrap().wanted()["wire"], "1.0.0");
}

// Bazel leaves what follows a plus sign out of a version, where it looks for a module and in what it answers. Who asks need not say it.
#[test]
fn build_metadata_is_kept_beside_what_bazel_knows() {
    let c = wires(&["2.0.9+zstd.1.5.5"], &["2.0.9", "2.0.9+another"]);
    let d = discover(both(&c), &Running::for_registry(TOOLCHAIN_ID), &Roots::project("app", deps(&[("asks_0", "1.0.0"), ("asks_1", "1.0.0")])), Mode::ForNewLock).unwrap();
    assert_eq!(d.releases.keys().map(String::as_str).collect::<Vec<_>>(), ["asks_0@1.0.0", "asks_1@1.0.0", "wire@2.0.9+zstd.1.5.5"]);
    assert_eq!(d.wanted()["wire"], "2.0.9+zstd.1.5.5");
    let files = files(&d.exposed(&c), &test_toolchain(), &Sources { cas_dir: "/cas", ..Default::default() }).unwrap();
    let text = |path: &str| String::from_utf8(files.get(path).unwrap_or_else(|| panic!("no {path} among {:?}", files.keys())).clone()).unwrap();
    assert!(text("modules/can.wire/2.0.9/source.json").contains("\"strip_prefix\":\"wire-2.0.9+zstd.1.5.5\""));
    assert!(text("modules/can.wire/metadata.json").contains("\"versions\":[\"2.0.9\"]"));
}

#[test]
fn discover_walks_every_request() {
    let c = latest();
    let d = discover(both(&c), &Running::for_registry(TOOLCHAIN_ID), &Roots::project("app", deps(&[("left", "1.0.0"), ("right", "1.0.0"), ("cycle_a", "1.0.0")])), Mode::ForNewLock).unwrap();
    assert_eq!(d.releases.keys().cloned().collect::<Vec<_>>().join(" "), "base@1.0.0 base@1.1.0 cycle_a@1.0.0 cycle_b@1.0.0 left@1.0.0 right@1.0.0");
    let w = d.wanted();
    assert!(w["base"] == "1.1.0" && w["left"] == "1.0.0" && w.len() == 5, "wanted {w:?}");
    let first = &d.requests[0];
    assert_eq!((first.name.as_str(), first.version.as_str(), first.by.as_str()), ("base", "1.0.0", "left@1.0.0"), "requests {:?}", d.requests);
}

// A frozen lock may use a release yanked since it was locked, never a revoked one.
#[test]
fn discover_frozen() {
    let locked = fixture_catalog(&fixtures(TOOLCHAIN_ID, OTHER));
    let mut libs = fixtures(TOOLCHAIN_ID, OTHER);
    for l in &mut libs {
        if l.name == "base" && l.version == "1.1.0" {
            l.state = Status::Yanked;
            l.reason = "a mistake".into();
        }
        if l.name == "base" && l.version == "1.0.0" {
            l.state = Status::Revoked;
            l.reason = "compromised".into();
        }
    }
    let now = fixture_catalog(&libs);
    let cats = Catalogs { snapshot: &locked.parsed, latest: &now };
    discover(cats, &Running::for_registry(TOOLCHAIN_ID), &Roots::project("app", deps(&[("right", "1.0.0")])), Mode::ForFrozenLock).expect("a release yanked since the lock");
    assert_eq!(discover(cats, &Running::for_registry(TOOLCHAIN_ID), &Roots::project("app", deps(&[("right", "1.0.0")])), Mode::ForNewLock).unwrap_err().code, Code::Yanked, "a yanked release for a new lock");
    assert_eq!(discover(cats, &Running::for_registry(TOOLCHAIN_ID), &Roots::project("app", deps(&[("left", "1.0.0")])), Mode::ForFrozenLock).unwrap_err().code, Code::Revoked, "a release revoked since the lock");
}
