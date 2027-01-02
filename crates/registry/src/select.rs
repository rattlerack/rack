//! The selection: which cans a project or a workspace gets of what its resolution read, each in which version. It follows the Lean model
//! (formal/RackFormal/Selection.lean), whose `walk` is [`crate::discover`]'s. `rack lock` writes what it gives, and every build has Bazel
//! resolve the same graph, which [`crate::check_graph`] holds to this.

use std::collections::{BTreeMap, BTreeSet, VecDeque};

use rack_failure::{Code, Error, Result};
use rack_schema::{LockedCan, MAX_LOCKED_CANS};

use crate::discover::{Discovery, ROOT_REQUESTER, Roots};
use crate::key;

/// The cans to lock, sorted by name: of each can that is needed the largest version asked for, and nothing else. A can that only releases
/// ask for which are not selected themselves drops out. It fails with RESOLUTION where the crates need each other in a circle, or are more
/// than a lock holds.
pub fn select(d: &Discovery, roots: &Roots) -> Result<Vec<LockedCan>> {
    let wanted = d.wanted();
    let mut queue: VecDeque<String> = roots.requests().into_iter().map(|q| q.name).collect();
    let mut got: BTreeMap<String, LockedCan> = BTreeMap::new();
    while let Some(name) = queue.pop_front() {
        if roots.member(&name).is_some() || got.contains_key(&name) {
            continue;
        }
        let r = wanted.get(&name).and_then(|v| d.releases.get(&key(&name, v))).ok_or_else(|| Error::new(Code::Internal, format!("the resolution read no release of {name}")))?;
        queue.extend(r.dependencies.keys().cloned());
        got.insert(name.clone(), LockedCan { name, version: r.version.clone(), archive_sha256: r.archive.sha256.clone(), dependencies: r.dependencies.clone() });
    }
    if got.len() > MAX_LOCKED_CANS {
        return Err(Error::new(Code::Resolution, format!("the graph has {} cans, more than {MAX_LOCKED_CANS}", got.len())));
    }
    if let Some(circle) = circle(&got, roots) {
        let shown = |name: &String| got.get(name).map_or(name.clone(), |c| key(&c.name, &c.version));
        let (first, path) = (shown(&circle[circle.len() - 1]), circle.iter().map(shown).collect::<Vec<_>>());
        let from = if matches!(roots, Roots::Project { .. }) { vec![ROOT_REQUESTER.to_string()] } else { vec![] };
        return Err(Error::new(Code::Resolution, format!("the cans depend on each other in a cycle: {}", [from, path].concat().join(" → "))).with("can", first));
    }
    Ok(got.into_values().collect())
}

/// The way from a crate at hand into a circle, if there is one, once round it: its last name is there before.
fn circle(cans: &BTreeMap<String, LockedCan>, roots: &Roots) -> Option<Vec<String>> {
    fn follow<'a>(name: &'a str, needs: &dyn Fn(&str) -> Vec<&'a str>, path: &mut Vec<&'a str>, done: &mut BTreeSet<&'a str>) -> bool {
        if done.contains(name) {
            return false;
        }
        let met = path.contains(&name);
        path.push(name);
        if met || needs(name).into_iter().any(|below| follow(below, needs, path, done)) {
            return true;
        }
        path.pop();
        done.insert(name);
        false
    }
    let needs = |name: &str| -> Vec<&str> {
        let of = roots.member(name).map(|m| &m.dependencies).or_else(|| cans.get(name).map(|c| &c.dependencies));
        of.into_iter().flat_map(|all| all.keys()).map(String::as_str).collect()
    };
    let starts: Vec<&str> = match roots {
        Roots::Project { direct, .. } => direct.keys().map(String::as_str).collect(),
        Roots::Members(members) => members.keys().map(String::as_str).collect(),
    };
    let (mut path, mut done) = (vec![], BTreeSet::new());
    starts.into_iter().any(|name| follow(name, &needs, &mut path, &mut done)).then(|| path.into_iter().map(String::from).collect())
}
