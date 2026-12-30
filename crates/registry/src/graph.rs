//! Bazel's module graph, as `bazel mod graph --output=json` writes it, and the check of the
//! selection it holds against rack's policy.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};

use rack_failure::{Code, Error, Result};
use rack_schema::LockedCan;
use rack_schema::names::{can_of_module, module_name};
use rack_schema::version::bare;
use serde_json::Value;

use crate::discover::{Discovery, ROOT_REQUESTER, Roots};
use crate::key;

/// The root module's key in Bazel's graph.
pub const ROOT_KEY: &str = "<root>";

/// The bound on the graph rack reads.
const MAX_GRAPH_BYTES: usize = 16 << 20;

/// The bound on how deep the graph's modules nest.
const MAX_GRAPH_DEPTH: usize = 1000;

/// The module graph that `bazel mod graph --output=json` writes: each module's key
/// (name@version) with the keys of the modules it depends on, cycle edges included, and each
/// module's name.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Graph {
    /// `None` for a module that appears only unexpanded, as a reference.
    pub edges: BTreeMap<String, Option<Vec<String>>>,
    pub names: BTreeMap<String, String>,
}

/// One node of Bazel's JSON graph. A module is expanded once; elsewhere it appears unexpanded,
/// as a reference. "cycles" holds the dependencies that close a cycle, which "dependencies"
/// leaves out.
struct Node {
    key: String,
    name: String,
    unexpanded: bool,
    children: Vec<Node>,
}

fn unparsable(msg: impl Into<String>) -> Error {
    Error::new(Code::Resolution, format!("Bazel's module graph does not parse: {}", msg.into()))
}

/// A member of a JSON object, matched as Go's encoding/json matches a field: exactly, or else
/// without regard to case.
fn field<'a>(o: &'a serde_json::Map<String, Value>, name: &str) -> Option<&'a Value> {
    o.get(name).or_else(|| o.iter().find(|(k, _)| k.eq_ignore_ascii_case(name)).map(|(_, v)| v))
}

fn node(v: &Value) -> Result<Node> {
    let Value::Object(o) = v else { return Err(unparsable(format!("a module is {v}, not an object"))) };
    let text = |name: &str| -> Result<String> {
        match field(o, name) {
            None | Some(Value::Null) => Ok(String::new()),
            Some(Value::String(s)) => Ok(s.clone()),
            Some(other) => Err(unparsable(format!("a module's {name} is {other}, not a string"))),
        }
    };
    let unexpanded = match field(o, "unexpanded") {
        None | Some(Value::Null) => false,
        Some(Value::Bool(b)) => *b,
        Some(other) => return Err(unparsable(format!("a module's unexpanded is {other}, not a Boolean"))),
    };
    let mut children = Vec::new();
    for list in ["dependencies", "indirectDependencies", "cycles"] {
        match field(o, list) {
            None | Some(Value::Null) => {}
            Some(Value::Array(items)) => {
                for item in items {
                    children.push(node(item)?);
                }
            }
            Some(other) => return Err(unparsable(format!("a module's {list} is {other}, not a list"))),
        }
    }
    Ok(Node { key: text("key")?, name: text("name")?, unexpanded, children })
}

/// How deeply `data`'s arrays and objects nest, counted outside strings.
fn nesting(data: &[u8]) -> usize {
    let (mut depth, mut deepest, mut in_string, mut escaped) = (0usize, 0usize, false, false);
    for &b in data {
        if in_string {
            match (escaped, b) {
                (true, _) => escaped = false,
                (false, b'\\') => escaped = true,
                (false, b'"') => in_string = false,
                _ => {}
            }
            continue;
        }
        match b {
            b'"' => in_string = true,
            b'[' | b'{' => {
                depth += 1;
                deepest = deepest.max(depth);
            }
            b']' | b'}' => depth = depth.saturating_sub(1),
            _ => {}
        }
    }
    deepest
}

/// Reads Bazel's JSON module graph.
pub fn parse_graph(data: &[u8]) -> Result<Graph> {
    if data.len() > MAX_GRAPH_BYTES {
        return Err(Error::new(Code::Resolution, format!("Bazel's module graph has more than {MAX_GRAPH_BYTES} bytes")));
    }
    // Each module nests an object in a list: past twice the depth rack walks, the graph is too
    // deep to read at all.
    if nesting(data) > 2 * MAX_GRAPH_DEPTH + 2 {
        return Err(Error::new(Code::Resolution, "Bazel's module graph is nested too deeply"));
    }
    let mut de = serde_json::Deserializer::from_slice(data);
    de.disable_recursion_limit();
    let v: Value = serde::Deserialize::deserialize(&mut de).map_err(|e| unparsable(e.to_string()))?;
    de.end().map_err(|e| unparsable(e.to_string()))?;
    let root = node(&v)?;
    if root.key != ROOT_KEY {
        return Err(Error::new(Code::Resolution, format!("Bazel's module graph starts at {:?}, not the root module", root.key)));
    }
    let mut g = Graph::default();
    walk(&mut g, &root, 0)?;
    Ok(g)
}

fn walk(g: &mut Graph, n: &Node, depth: usize) -> Result<()> {
    if depth > MAX_GRAPH_DEPTH {
        return Err(Error::new(Code::Resolution, "Bazel's module graph is nested too deeply"));
    }
    if n.key.is_empty() {
        return Err(Error::new(Code::Resolution, "Bazel's module graph has a module with no key"));
    }
    if n.key != ROOT_KEY {
        g.names.insert(n.key.clone(), n.name.clone());
    }
    if n.unexpanded {
        g.edges.entry(n.key.clone()).or_insert(None);
        return Ok(());
    }
    let mut children = Vec::new();
    for c in &n.children {
        children.push(c.key.clone());
        walk(g, c, depth + 1)?;
    }
    children.sort();
    if let Some(Some(prev)) = g.edges.get(&n.key)
        && *prev != children {
            return Err(Error::new(Code::Resolution, format!("Bazel's module graph expands {} twice, differently", n.key)));
        }
    g.edges.insert(n.key.clone(), Some(children));
    Ok(())
}

/// Whether a module is a can's (D04).
fn is_can(module: &str) -> bool {
    can_of_module(module).is_some()
}

/// Says whether a module other than a can's may be in the graph: one of the toolchain's
/// bundled upstream modules, at its bundled version.
pub type Upstream<'a> = &'a dyn Fn(&str, &str) -> bool;

fn bad(msg: String) -> Error {
    Error::new(Code::Resolution, format!("Bazel's graph violates rack's policy: {msg}"))
}

/// Go's %v of a list of strings: `[a b c]`.
fn go_list<S: AsRef<str>>(items: &[S]) -> String {
    format!("[{}]", items.iter().map(AsRef::as_ref).collect::<Vec<_>>().join(" "))
}

impl Graph {
    /// The cans a module depends on, each by its key, NAME@VERSION; `k` is the module's key in the
    /// graph.
    fn can_edges(&self, k: &str) -> BTreeSet<String> {
        let children = self.edges.get(k).and_then(|c| c.as_ref());
        children.into_iter().flatten().filter(|c| self.names.get(*c).is_some_and(|n| is_can(n))).filter_map(|c| can_of_module(c)).map(str::to_string).collect()
    }
}

/// The version Bazel gives, in a module's key, to one it reads from a folder.
const FROM_FOLDER: &str = "_";

/// A module's key as a message names it: a member by its name alone.
fn shown(k: &str) -> &str {
    k.strip_suffix("@_").unwrap_or(k)
}

/// Validates the graph Bazel selected against the discovery it read and the signed records
/// (section 8.3), and returns the locked cans, sorted by name. It detects a violation; it
/// chooses nothing. Every can has one version, the largest requested (MVS); its edges are
/// its signed record's dependencies; every member is read from its folder, with the edges of its
/// manifest; the cans are exactly those reachable from the roots, at most 256; nothing of these
/// forms a cycle; every other module is a bundled upstream module.
pub fn check_graph(g: &Graph, d: &Discovery, roots: &Roots, upstream: Upstream) -> Result<Vec<LockedCan>> {
    let mut selected: BTreeMap<String, String> = BTreeMap::new();
    for (k, name) in &g.names {
        let Some(version) = k.strip_prefix(&format!("{name}@")) else {
            return Err(bad(format!("module {name} has key {k:?}")));
        };
        let Some(name) = can_of_module(name) else {
            if !upstream(name, version) {
                return Err(bad(format!("{k} is neither a can nor a module the toolchain bundles")));
            }
            continue;
        };
        if roots.member(name).is_some() != (version == FROM_FOLDER) {
            return Err(bad(format!("it selects {name} at {version:?}, but only the workspace's members, and all of them, are read from folders")));
        }
        if let Some(other) = selected.get(name)
            && other != version {
                return Err(bad(format!("it selects {name} at both {other} and {version}")));
            }
        selected.insert(name.to_string(), version.to_string());
    }
    let edges_of = |who: &str, deps: &BTreeMap<String, String>| -> Result<BTreeSet<String>> {
        deps.keys()
            .map(|dep| match selected.get(dep) {
                Some(v) => Ok(key(dep, v)),
                None => Err(bad(format!("{who} depends on {dep}, which the graph lacks"))),
            })
            .collect()
    };
    let list = |set: &BTreeSet<String>| go_list(&set.iter().map(|k| shown(k)).collect::<Vec<_>>());
    let root_want: BTreeSet<String> = match roots {
        Roots::Project(direct) => direct.keys().map(|name| key(name, selected.get(name).map(String::as_str).unwrap_or(""))).collect(),
        Roots::Members(members) => members.keys().map(|name| key(name, FROM_FOLDER)).collect(),
    };
    let root_got = g.can_edges(ROOT_KEY);
    if root_got != root_want {
        let whose = if matches!(roots, Roots::Project(_)) { "rack.toml's dependencies" } else { "the workspace's members" };
        return Err(bad(format!("the root's cans are {}, not {whose} {}", list(&root_got), list(&root_want))));
    }
    if let Roots::Members(members) = roots {
        for (name, m) in members {
            let (want, got) = (edges_of(name, &m.dependencies)?, g.can_edges(&module_name(&key(name, FROM_FOLDER))));
            if got != want {
                return Err(bad(format!("{name} depends on {}, but {} says {}", list(&got), m.file, list(&want))));
            }
        }
    }
    let wanted = d.wanted();
    let mut locked = Vec::new();
    for (name, version) in selected.iter().filter(|(name, _)| roots.member(name).is_none()) {
        let k = key(name, version);
        let want_version = wanted.get(name).map(String::as_str).unwrap_or("");
        // Bazel says a version without its build metadata.
        if bare(want_version) != version {
            return Err(bad(format!("it selects {k}, but the largest version requested is {want_version}")));
        }
        let Some(r) = d.releases.get(&key(name, want_version)) else {
            return Err(bad(format!("it selects {k}, which no request reached")));
        };
        let want = edges_of(&k, &r.dependencies)?;
        let got = g.can_edges(&module_name(&k));
        if got != want {
            return Err(bad(format!("{k} depends on {}, but its signed record says {}", list(&got), list(&want))));
        }
        locked.push(LockedCan { name: name.clone(), version: r.version.clone(), archive_sha256: r.archive.sha256.clone(), dependencies: r.dependencies.clone() });
    }
    if locked.len() > rack_schema::MAX_LOCKED_CANS {
        return Err(Error::new(Code::Resolution, format!("the graph has {} cans, more than {}", locked.len(), rack_schema::MAX_LOCKED_CANS)));
    }
    // Exactly the cans reachable from the root, and no cycle among them and the members.
    #[derive(PartialEq)]
    enum Mark {
        Visiting,
        Finished,
    }
    fn visit(g: &Graph, k: &str, path: &mut Vec<String>, state: &mut BTreeMap<String, Mark>) -> Result<()> {
        match state.get(k) {
            Some(Mark::Visiting) => {
                let cycle = path.iter().map(String::as_str).chain([k]).map(shown).collect::<Vec<_>>().join(" → ");
                return Err(Error::new(Code::Resolution, format!("the cans depend on each other in a cycle: {cycle}")).with("can", shown(k)));
            }
            Some(Mark::Finished) => return Ok(()),
            None => {}
        }
        state.insert(k.to_string(), Mark::Visiting);
        path.push(k.to_string());
        for c in g.can_edges(&module_name(k)) {
            visit(g, &c, path, state)?;
        }
        path.pop();
        state.insert(k.to_string(), Mark::Finished);
        Ok(())
    }
    let mut state = BTreeMap::new();
    for k in &root_want {
        let from = if matches!(roots, Roots::Project(_)) { vec![ROOT_REQUESTER.to_string()] } else { vec![] };
        visit(g, k, &mut from.clone(), &mut state)?;
    }
    if state.len() != selected.len() {
        return Err(bad(format!("it holds {} cans and members, of which {} are reachable from the root", selected.len(), state.len())));
    }
    Ok(locked)
}

/// A module name or version that rack looks up on disk: `^[A-Za-z0-9_][A-Za-z0-9._+-]{0,127}$`.
fn module_word(s: &str) -> bool {
    let b = s.as_bytes();
    !b.is_empty() && b.len() <= 128 && (b[0].is_ascii_alphanumeric() || b[0] == b'_') && b[1..].iter().all(|c| c.is_ascii_alphanumeric() || b"._+-".contains(c))
}

/// Allows the toolchain's own module, from the generated local_path_override (Bazel's key
/// rattle@_), and every module at a version that the toolchain's bundled registry at `registry_dir`
/// holds; nothing else.
pub fn bundled_upstream(registry_dir: &Path, toolchain_module: &str) -> impl Fn(&str, &str) -> bool + use<> {
    let (registry_dir, toolchain_module): (PathBuf, String) = (registry_dir.to_path_buf(), toolchain_module.to_string());
    move |name: &str, version: &str| {
        if name == toolchain_module {
            return version == "_";
        }
        if is_can(name) || !module_word(name) || !module_word(version) || version.contains("..") {
            return false;
        }
        fs::symlink_metadata(registry_dir.join("modules").join(name).join(version).join("MODULE.bazel")).is_ok_and(|info| info.is_file())
    }
}
