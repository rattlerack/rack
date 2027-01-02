//! rack's tests of the check of Bazel's graph.
//!
//! The graphs in testdata/graphs are what the toolchain's Bazel 9.3.1
//! wrote for the fixture projects: diamond asks for left and right, cycle for cycle_a,
//! and major for left and major.

use std::fs;
use std::path::Path;

use rack_failure::Code;
use rack_registrytest::Home;

use super::*;
use crate::registry_test::{TOOLCHAIN_ID, deps, latest};

fn read_graph(name: &str) -> String {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../testdata/graphs").join(name);
    fs::read_to_string(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display()))
}

/// Allows every module that is not a can: the graphs' upstream modules are the real toolchain's.
fn any_upstream(_: &str, _: &str) -> bool {
    true
}

fn diamond() -> std::collections::BTreeMap<String, String> {
    deps(&[("left", "1.0.0"), ("right", "1.0.0")])
}

fn both(c: &rack_trust::Catalog) -> Catalogs<'_> {
    Catalogs { snapshot: &c.parsed, latest: c }
}

// T04's diamond: Bazel selects base 1.1.0, the largest requested minimum, not the newest
// 1.2.0, and rack locks exactly the closure.
#[test]
fn check_graph_locks_the_diamond() {
    let c = latest();
    let d = discover(both(&c), &Running::for_registry(TOOLCHAIN_ID), &Roots::project("app", diamond()), Mode::ForNewLock).unwrap();
    let g = parse_graph(read_graph("diamond-graph.json").as_bytes()).unwrap();
    let locked = check_graph(&g, &d, &Roots::project("app", diamond()), &any_upstream).unwrap();
    let mut got = Vec::new();
    for p in &locked {
        got.push(key(&p.name, &p.version));
        let r = &d.releases[&key(&p.name, &p.version)];
        assert!(p.archive_sha256 == r.archive.sha256 && p.dependencies == r.dependencies, "{} does not carry its record's digest and dependencies", p.name);
    }
    assert_eq!(got.join(" "), "base@1.1.0 left@1.0.0 right@1.0.0");
}

// Bazel accepts a cycle; rack's policy does not.
#[test]
fn check_graph_rejects_a_cycle() {
    let direct = deps(&[("cycle_a", "1.0.0")]);
    let c = latest();
    let d = discover(both(&c), &Running::for_registry(TOOLCHAIN_ID), &Roots::project("app", direct.clone()), Mode::ForNewLock).unwrap();
    let g = parse_graph(read_graph("cycle-graph.json").as_bytes()).unwrap();
    let err = check_graph(&g, &d, &Roots::project("app", direct.clone()), &any_upstream).unwrap_err();
    assert!(
        err.code == Code::Resolution && err.to_string().contains("cycle: rack.toml → cycle_a@1.0.0 → cycle_b@1.0.0 → cycle_a@1.0.0"),
        "{err}"
    );
}

// Bazel 9.3.1 resolves two major versions of a can without complaint (the major graph
// selects base 2.0.0 for left, which asked for 1.0.0): rack's discovery refuses the
// request before Bazel runs.
#[test]
fn bazel_accepts_two_majors_so_discovery_refuses() {
    assert!(read_graph("major-graph.json").contains(r#""key": "can.base@2.0.0""#), "the recorded graph is not Bazel's selection of 2.0.0");
    let c = latest();
    let err = discover(both(&c), &Running::for_registry(TOOLCHAIN_ID), &Roots::project("app", deps(&[("left", "1.0.0"), ("major", "1.0.0")])), Mode::ForNewLock).unwrap_err();
    assert_eq!(err.code, Code::Resolution, "{err}");
}

// Whatever Bazel says, a selection that breaks the policy is caught.
#[test]
fn check_graph_detects_violations() {
    let c = latest();
    let d = discover(both(&c), &Running::for_registry(TOOLCHAIN_ID), &Roots::project("app", diamond()), Mode::ForNewLock).unwrap();
    let original = read_graph("diamond-graph.json");
    let not_zlib_999 = |n: &str, v: &str| !(n == "zlib" && v == "9.9.9");
    let cases: [(&str, &str, &str, Upstream, &str); 3] = [
        ("newest instead of MVS", r#""can.base@1.1.0""#, r#""can.base@1.2.0""#, &any_upstream, "largest version requested is 1.1.0"),
        ("an unbundled module", r#""key": "zlib@1.3.1.bcr.5""#, r#""key": "zlib@9.9.9""#, &not_zlib_999, "zlib@9.9.9 is neither"),
        ("an unknown can", r#""key": "can.right@1.0.0""#, r#""key": "can.right@1.0.1""#, &any_upstream, "right@1.0.1"),
    ];
    for (name, old, new, upstream, mention) in cases {
        assert!(original.contains(old), "{name}: the graph has no {old}");
        let g = parse_graph(original.replace(old, new).as_bytes()).unwrap_or_else(|e| panic!("{name}: {e}"));
        let err = check_graph(&g, &d, &Roots::project("app", diamond()), upstream).unwrap_err();
        assert!(err.code == Code::Resolution && err.to_string().contains(mention), "{name}: {err}");
        // It is nobody's who uses rack to put right, and `rack lock` would write the same lock again.
        assert!(err.to_string().starts_with("Bazel resolves another graph than rack selects") && err.hinted().is_some_and(|h| h.contains("Update rack") && !h.contains("rack lock`")), "{name}: {err}");
    }
    // The manifest asks for something the graph does not hold.
    let g = parse_graph(original.as_bytes()).unwrap();
    assert_eq!(check_graph(&g, &d, &Roots::project("app", deps(&[("left", "1.0.0")])), &any_upstream).unwrap_err().code, Code::Resolution, "a root edge rack.toml lacks");
    for bad in ["", "{}", r#"{"key":"x"}"#, "[1]"] {
        assert_eq!(parse_graph(bad.as_bytes()).unwrap_err().code, Code::Resolution, "{bad:?}");
    }
}

#[test]
fn bundled_upstream_modules() {
    let home = Home::new("bundled");
    let dir = home.path();
    fs::create_dir_all(dir.join("modules/zlib/1.3.1.bcr.5")).unwrap();
    fs::write(dir.join("modules/zlib/1.3.1.bcr.5/MODULE.bazel"), "").unwrap();
    let up = bundled_upstream(dir, "rattle");
    for (name, version, want) in [
        ("rattle", "_", true),
        ("rattle", "0.1.0", false),
        ("zlib", "1.3.1.bcr.5", true),
        ("zlib", "1.3.1", false),
        ("can.zlib", "1.3.1.bcr.5", false),
        ("can.base", "1.0.0", false),
        ("..", "x", false),
        ("zlib", "../zlib/1.3.1.bcr.5", false),
    ] {
        assert_eq!(up(name, version), want, "{name}@{version}");
    }
}

// A graph nested deeper than rack walks is refused, not read without bound.
#[test]
fn parse_graph_bounds_its_depth() {
    let mut deep = String::from(r#"{"key":"<root>","dependencies":["#);
    for i in 0..1100 {
        deep.push_str(&format!(r#"{{"key":"m{i}@1","name":"m{i}","dependencies":["#));
    }
    deep.push_str(&"]}".repeat(1101));
    let err = parse_graph(deep.as_bytes()).unwrap_err();
    assert!(err.code == Code::Resolution && err.to_string().contains("nested too deeply"), "{err}");
}

/// Members at a version, each with what it asks for.
fn members(list: &[(&str, &str, &[(&str, &str)])]) -> Roots {
    let member = |(name, version, asks): &(&str, &str, &[(&str, &str)])| (name.to_string(), RootMember { file: format!("crates/{name}/rack.toml"), version: version.to_string(), dependencies: deps(asks) });
    Roots::Members(list.iter().map(member).collect())
}

/// Bazel's graph, in the form it gives a root module that reads the members from their folders:
/// each module is (its key, its dependencies' keys), the root's first.
fn graph_of(modules: &[(&str, &[&str])]) -> Graph {
    let name = |k: &str| k.rsplit_once('@').map_or(k, |(n, _)| n).to_string();
    let mut g = Graph::default();
    for (k, children) in modules {
        let mut children: Vec<String> = children.iter().map(|c| c.to_string()).collect();
        children.sort();
        g.edges.insert(k.to_string(), Some(children));
        if *k != ROOT_KEY {
            g.names.insert(k.to_string(), name(k));
        }
    }
    g
}

// A workspace resolves all its members' requests together, and a member's name is the member's,
// for a can that asks for it too.
#[test]
fn check_graph_locks_the_cans_of_a_workspace() {
    let c = latest();
    let roots = members(&[("app", "1.0.0", &[("left", "1.0.0"), ("lib", "1.0.0")]), ("lib", "1.2.0", &[("right", "1.0.0")])]);
    let d = discover(both(&c), &Running::for_registry(TOOLCHAIN_ID), &roots, Mode::ForNewLock).unwrap();
    assert!(d.requests.iter().all(|r| r.name != "lib") && d.requests.iter().any(|r| r.name == "right" && r.by == "crates/lib/rack.toml"), "{:?}", d.requests);
    let good: [(&str, &[&str]); 6] = [
        (ROOT_KEY, &["can.app@_", "can.lib@_", "rattle@_"]),
        ("can.app@_", &["can.left@1.0.0", "can.lib@_", "rattle@_"]),
        ("can.lib@_", &["can.right@1.0.0", "rattle@_"]),
        ("can.left@1.0.0", &["can.base@1.1.0", "rattle@_"]),
        ("can.right@1.0.0", &["can.base@1.1.0", "rattle@_"]),
        ("can.base@1.1.0", &["rattle@_"]),
    ];
    let locked = check_graph(&graph_of(&good), &d, &roots, &any_upstream).unwrap();
    assert_eq!(locked.iter().map(|p| key(&p.name, &p.version)).collect::<Vec<_>>(), ["base@1.1.0", "left@1.0.0", "right@1.0.0"]);

    for (what, at, children, mention) in [
        ("a member the root leaves out", 0, &["can.app@_", "rattle@_"][..], "not the workspace's members [app lib]"),
        ("a member with another edge", 1, &["can.left@1.0.0", "rattle@_"], "app depends on [left@1.0.0], but crates/app/rack.toml says"),
        ("a member from the registry", 2, &["can.right@1.0.0"], "read from folders"),
    ] {
        let mut bad = good;
        bad[at].1 = children;
        if what.ends_with("registry") {
            bad[at].0 = "can.lib@1.2.0";
        }
        let e = check_graph(&graph_of(&bad), &d, &roots, &any_upstream).unwrap_err();
        assert!(e.code == Code::Resolution && e.to_string().contains(mention), "{what}: {e}");
    }

    // base is a member: left and right get it, as long as its version gives what they ask.
    let base = |version: &'static str, asks: &'static [(&'static str, &'static str)]| members(&[("app", "1.0.0", &[("right", "1.0.0")]), ("base", version, asks)]);
    let d = discover(both(&c), &Running::for_registry(TOOLCHAIN_ID), &base("1.4.0", &[]), Mode::ForNewLock).unwrap();
    assert_eq!(d.releases.keys().collect::<Vec<_>>(), ["right@1.0.0"]);
    let e = discover(both(&c), &Running::for_registry(TOOLCHAIN_ID), &base("1.0.0", &[]), Mode::ForNewLock).unwrap_err().to_string();
    assert!(e.contains("right@1.0.0 asks for base@1.1.0, and crates/base/rack.toml is 1.0.0"), "{e}");

    // A cycle through a can, which no member's manifest shows alone.
    let roots = base("1.4.0", &[("right", "1.0.0")]);
    let d = discover(both(&c), &Running::for_registry(TOOLCHAIN_ID), &roots, Mode::ForNewLock).unwrap();
    let g = graph_of(&[(ROOT_KEY, &["can.app@_", "can.base@_"]), ("can.app@_", &["can.right@1.0.0"]), ("can.right@1.0.0", &["can.base@_"]), ("can.base@_", &["can.right@1.0.0"])]);
    let e = check_graph(&g, &d, &roots, &any_upstream).unwrap_err().to_string();
    assert!(e.contains("in a cycle: app → right@1.0.0 → base → right@1.0.0"), "{e}");
}

// Bazel's graph names a version without its build metadata, and the lock has the release's own.
#[test]
fn check_graph_locks_a_version_with_build_metadata() {
    let lib = |name: &str, version: &str, needs: &[(&str, &str)]| rack_registrytest::Library::new(name, version, needs, String::new(), &[TOOLCHAIN_ID]);
    let c = crate::registry_test::fixture_catalog(&[lib("wire", "2.0.9+zstd.1.5.5", &[]), lib("uses", "0.1.0-preview.23", &[("wire", "2.0.9")])]);
    let direct = Roots::project("app", deps(&[("uses", "0.1.0-preview.23")]));
    let d = discover(both(&c), &Running::for_registry(TOOLCHAIN_ID), &direct, Mode::ForNewLock).unwrap();
    let g = |wire: &str| graph_of(&[(ROOT_KEY, &["can.uses@0.1.0-preview.23"]), ("can.uses@0.1.0-preview.23", &[&format!("can.wire@{wire}")]), (&format!("can.wire@{wire}"), &[])]);
    let locked = check_graph(&g("2.0.9"), &d, &direct, &any_upstream).unwrap();
    assert_eq!(locked.iter().map(|c| key(&c.name, &c.version)).collect::<Vec<_>>(), ["uses@0.1.0-preview.23", "wire@2.0.9+zstd.1.5.5"]);
    assert!(check_graph(&g("2.0.8"), &d, &direct, &any_upstream).unwrap_err().to_string().contains("the largest version requested is 2.0.9+zstd.1.5.5"));
}
