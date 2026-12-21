//! rack's tests of the check of Bazel's graph.
//!
//! The graphs in testdata/graphs are what the SDK's Bazel 9.3.1
//! wrote for the fixture projects: diamond asks for rt_left and rt_right, cycle for rt_cycle_a,
//! and major for rt_left and rt_major.

use std::fs;
use std::path::Path;

use rack_failure::Code;
use rack_registrytest::Home;

use super::*;
use crate::registry_test::{SDK_ID, deps, latest};

fn read_graph(name: &str) -> String {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../testdata/graphs").join(name);
    fs::read_to_string(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display()))
}

/// Allows every module that is not a package: the graphs' upstream modules are the real SDK's.
fn any_upstream(_: &str, _: &str) -> bool {
    true
}

fn diamond() -> std::collections::BTreeMap<String, String> {
    deps(&[("rt_left", "1.0.0"), ("rt_right", "1.0.0")])
}

fn both(c: &rack_trust::Catalog) -> Catalogs<'_> {
    Catalogs { snapshot: &c.parsed, latest: c }
}

// T04's diamond: Bazel selects rt_base 1.1.0, the largest requested minimum, not the newest
// 1.2.0, and rack locks exactly the closure.
#[test]
fn check_graph_locks_the_diamond() {
    let c = latest();
    let d = discover(both(&c), SDK_ID, &diamond(), Mode::ForNewLock).unwrap();
    let g = parse_graph(read_graph("diamond-graph.json").as_bytes()).unwrap();
    let locked = check_graph(&g, &d, &diamond(), &any_upstream).unwrap();
    let mut got = Vec::new();
    for p in &locked {
        got.push(key(&p.name, &p.version));
        let r = &d.releases[&key(&p.name, &p.version)];
        assert!(p.archive_sha256 == r.archive.sha256 && p.dependencies == r.dependencies, "{} does not carry its record's digest and dependencies", p.name);
    }
    assert_eq!(got.join(" "), "rt_base@1.1.0 rt_left@1.0.0 rt_right@1.0.0");
}

// Bazel accepts a cycle; rack's policy does not.
#[test]
fn check_graph_rejects_a_cycle() {
    let direct = deps(&[("rt_cycle_a", "1.0.0")]);
    let c = latest();
    let d = discover(both(&c), SDK_ID, &direct, Mode::ForNewLock).unwrap();
    let g = parse_graph(read_graph("cycle-graph.json").as_bytes()).unwrap();
    let err = check_graph(&g, &d, &direct, &any_upstream).unwrap_err();
    assert!(
        err.code == Code::Resolution && err.to_string().contains("cycle: rack.json → rt_cycle_a@1.0.0 → rt_cycle_b@1.0.0 → rt_cycle_a@1.0.0"),
        "{err}"
    );
}

// Bazel 9.3.1 resolves two major versions of a package without complaint (the major graph
// selects rt_base 2.0.0 for rt_left, which asked for 1.0.0): rack's discovery refuses the
// request before Bazel runs.
#[test]
fn bazel_accepts_two_majors_so_discovery_refuses() {
    assert!(read_graph("major-graph.json").contains(r#""key": "rt_base@2.0.0""#), "the recorded graph is not Bazel's selection of 2.0.0");
    let c = latest();
    let err = discover(both(&c), SDK_ID, &deps(&[("rt_left", "1.0.0"), ("rt_major", "1.0.0")]), Mode::ForNewLock).unwrap_err();
    assert_eq!(err.code, Code::Resolution, "{err}");
}

// Whatever Bazel says, a selection that breaks the policy is caught.
#[test]
fn check_graph_detects_violations() {
    let c = latest();
    let d = discover(both(&c), SDK_ID, &diamond(), Mode::ForNewLock).unwrap();
    let original = read_graph("diamond-graph.json");
    let not_zlib_999 = |n: &str, v: &str| !(n == "zlib" && v == "9.9.9");
    let cases: [(&str, &str, &str, Upstream, &str); 3] = [
        ("newest instead of MVS", r#""rt_base@1.1.0""#, r#""rt_base@1.2.0""#, &any_upstream, "largest version requested is 1.1.0"),
        ("an unbundled module", r#""key": "zlib@1.3.1.bcr.5""#, r#""key": "zlib@9.9.9""#, &not_zlib_999, "zlib@9.9.9 is neither"),
        ("an unknown package", r#""key": "rt_right@1.0.0""#, r#""key": "rt_right@1.0.1""#, &any_upstream, "rt_right@1.0.1"),
    ];
    for (name, old, new, upstream, mention) in cases {
        assert!(original.contains(old), "{name}: the graph has no {old}");
        let g = parse_graph(original.replace(old, new).as_bytes()).unwrap_or_else(|e| panic!("{name}: {e}"));
        let err = check_graph(&g, &d, &diamond(), upstream).unwrap_err();
        assert!(err.code == Code::Resolution && err.to_string().contains(mention), "{name}: {err}");
    }
    // The manifest asks for something the graph does not hold.
    let g = parse_graph(original.as_bytes()).unwrap();
    assert_eq!(check_graph(&g, &d, &deps(&[("rt_left", "1.0.0")]), &any_upstream).unwrap_err().code, Code::Resolution, "a root edge rack.json lacks");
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
        ("rt_base", "1.0.0", false),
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
