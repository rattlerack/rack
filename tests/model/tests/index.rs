//! rack's decisions about the index of cans (`rack_publish::plan`) against the Lean
//! model it follows (`formal/RackFormal/Index.lean`), run through the Rust package lungo
//! generates from it: on 20,000 random pairs of an index and a registry, half of them near
//! agreement.

use std::collections::BTreeMap;

use rack_model::{catalog, index as formal};
use rack_publish::{IndexRefusal, IndexRelease, IndexSource, Listing, Owner, RecipeFile, Step, plan};
use rack_schema::Status;

mod go_rand;
use go_rand::Pcg;

fn model_status(s: Status) -> catalog::Status {
    match s {
        Status::Active => catalog::Status::Active,
        Status::Yanked => catalog::Status::Yanked,
        Status::Revoked => catalog::Status::Revoked,
    }
}

fn model_release(r: &IndexRelease) -> formal::Release {
    formal::Release { name: r.name.clone(), version: r.version.clone(), source: formal::Source { place: r.source.place.clone(), recipe: r.source.recipe.clone() }, state: model_status(r.state) }
}

fn model_recipe(f: &RecipeFile) -> formal::RecipeFile {
    formal::RecipeFile { name: f.name.clone(), version: f.version.clone(), digest: f.digest.clone() }
}

fn model_listing(l: &Listing) -> formal::Listing {
    formal::Listing { releases: l.releases.iter().map(model_release).collect(), owners: l.owners.iter().map(|o| (o.name.clone(), o.login.clone())).collect() }
}

fn model_step(s: &Step) -> formal::Step {
    match s {
        Step::SetOwner { name, owner } => formal::Step::SetOwner { name: name.clone(), owner: owner.clone() },
        Step::SetState { name, version, state } => formal::Step::SetState { name: name.clone(), version: version.clone(), state: model_status(*state) },
        Step::Publish { release, owner } => formal::Step::Publish { release: model_release(release), owner: owner.clone() },
    }
}

fn model_refusal(r: &IndexRefusal) -> formal::Refusal {
    match r.clone() {
        IndexRefusal::Repeated { name, version } => formal::Refusal::Repeated { name, version },
        IndexRefusal::Ownerless { name } => formal::Refusal::Ownerless { name },
        IndexRefusal::Dropped { name, version } => formal::Refusal::Dropped { name, version },
        IndexRefusal::Changed { name, version } => formal::Refusal::Changed { name, version },
        IndexRefusal::Repackaged { name, version } => formal::Refusal::Repackaged { name, version },
        IndexRefusal::RecipeMissing { name, version } => formal::Refusal::RecipeMissing { name, version },
        IndexRefusal::RecipeOther { name, version } => formal::Refusal::RecipeOther { name, version },
        IndexRefusal::RecipeStray { name, version } => formal::Refusal::RecipeStray { name, version },
        IndexRefusal::Restored { name, version } => formal::Refusal::Restored { name, version },
    }
}

const NAMES: [&str; 3] = ["a", "b", "c"];
const VERSIONS: [&str; 2] = ["1.0.0", "1.1.0"];
const LOGINS: [&str; 2] = ["alice", "bob"];
const STATUSES: [Status; 3] = [Status::Active, Status::Yanked, Status::Revoked];

/// A random listing, whose every part is there `often` times in ten.
fn random_listing(r: &mut Pcg, often: usize) -> Listing {
    let mut l = Listing::default();
    for name in NAMES {
        if r.int_n(10) < often {
            l.owners.push(Owner { name: name.into(), login: r.pick(&LOGINS).to_string() });
        }
        for version in VERSIONS {
            if r.int_n(10) < often {
                l.releases.push(random_release(r, name, version));
            }
        }
    }
    l
}

fn random_release(r: &mut Pcg, name: &str, version: &str) -> IndexRelease {
    let source = IndexSource { place: r.pick(&["s", "s", "s", "t"]).to_string(), recipe: r.pick(&[None, None, Some("p"), Some("q")]).map(str::to_string) };
    IndexRelease { name: name.into(), version: version.into(), source, state: r.pick(&STATUSES) }
}

/// The recipes that the index's versions name, in most cases; in some, one is changed, taken away or added.
fn recipes(r: &mut Pcg, index: &Listing) -> Vec<RecipeFile> {
    let named = |w: &IndexRelease| w.source.recipe.as_ref().map(|digest| RecipeFile { name: w.name.clone(), version: w.version.clone(), digest: digest.clone() });
    let mut files: Vec<RecipeFile> = index.releases.iter().filter_map(named).collect();
    let at = r.int_n(files.len().max(1));
    match r.int_n(10) {
        0 if !files.is_empty() => drop(files.remove(at)),
        1 if !files.is_empty() => files[at].digest = r.pick(&["p", "q"]).to_string(),
        2 => files.push(RecipeFile { name: r.pick(&NAMES).into(), version: r.pick(&VERSIONS).into(), digest: r.pick(&["p", "q"]).to_string() }),
        _ => {}
    }
    files
}

/// The index as it was, with a few things changed.
fn changed(r: &mut Pcg, l: &Listing) -> Listing {
    let mut l = l.clone();
    for name in NAMES {
        if !l.owners.iter().any(|o| o.name == name) {
            l.owners.push(Owner { name: name.into(), login: r.pick(&LOGINS).to_string() });
        }
    }
    for _ in 0..r.int_n(4) {
        let (i, at) = (r.int_n(7), r.int_n(l.releases.len().max(1)));
        match i {
            0 => {
                let (name, version) = (r.pick(&NAMES), r.pick(&["1.0.0", "1.1.0", "1.1.0+a", "1.1.0-RC.1", "1.1.0-rc.1"]));
                l.releases.push(random_release(r, name, version));
            }
            1 if !l.releases.is_empty() => drop(l.releases.remove(at)),
            2 => {
                let o = r.int_n(l.owners.len());
                l.owners[o].login = r.pick(&LOGINS).to_string();
            }
            3 if !l.releases.is_empty() => l.releases[at].source = random_release(r, "a", "1.0.0").source,
            _ if !l.releases.is_empty() => l.releases[at].state = r.pick(&STATUSES),
            _ => {}
        }
    }
    l
}

#[test]
fn index_plan_agrees_with_model() {
    let mut r = Pcg::new(41, 7);
    let mut seen: BTreeMap<&str, u32> = BTreeMap::new();
    for i in 0..20_000 {
        let registry = random_listing(&mut r, 4);
        let index = if i % 2 == 0 { random_listing(&mut r, 8) } else { changed(&mut r, &registry) };
        let files = recipes(&mut r, &index);
        let got = plan(&files, &index, &registry);
        let want = match &got {
            Ok(steps) => formal::Plan::Steps { todo: steps.iter().map(model_step).collect() },
            Err(why) => formal::Plan::Refused { why: model_refusal(why) },
        };
        assert_eq!(formal::plan(files.iter().map(model_recipe).collect(), model_listing(&index), model_listing(&registry)), want, "recipes {files:?}, index {index:?}, registry {registry:?}");
        match &got {
            Ok(steps) if steps.is_empty() => *seen.entry("nothing").or_default() += 1,
            Ok(steps) => steps.iter().for_each(|s| {
                let kind = match s {
                    Step::SetOwner { .. } => "owner",
                    Step::SetState { .. } => "state",
                    Step::Publish { .. } => "publish",
                };
                *seen.entry(kind).or_default() += 1;
            }),
            Err(why) => {
                let kind = match why {
                    IndexRefusal::Repeated { .. } => "repeated",
                    IndexRefusal::Ownerless { .. } => "ownerless",
                    IndexRefusal::Dropped { .. } => "dropped",
                    IndexRefusal::Changed { .. } => "changed",
                    IndexRefusal::Repackaged { .. } => "repackaged",
                    IndexRefusal::RecipeMissing { .. } => "recipe missing",
                    IndexRefusal::RecipeOther { .. } => "recipe other",
                    IndexRefusal::RecipeStray { .. } => "recipe stray",
                    IndexRefusal::Restored { .. } => "restored",
                };
                *seen.entry(kind).or_default() += 1;
            }
        }
    }
    for kind in ["nothing", "owner", "state", "publish", "repeated", "ownerless", "dropped", "changed", "repackaged", "recipe missing", "recipe other", "recipe stray", "restored"] {
        assert!(seen.get(kind).copied().unwrap_or(0) > 20, "{kind} came up {:?} times: the cases do not exercise it", seen.get(kind));
    }
}
