//! rack's decisions about the index of cans (`rack_publish::plan`) against the Lean
//! model it follows (`formal/RackFormal/Index.lean`), run through the Rust package lungo
//! generates from it: on 20,000 random pairs of an index and a registry, half of them near
//! agreement.

use std::collections::BTreeMap;

use rack_model::{catalog, index as formal};
use rack_publish::{IndexRefusal, IndexRelease, Listing, Owner, Step, plan};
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
    formal::Release { name: r.name.clone(), version: r.version.clone(), source: r.source.clone(), state: model_status(r.state) }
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
    IndexRelease { name: name.into(), version: version.into(), source: r.pick(&["s", "t"]).to_string(), state: r.pick(&STATUSES) }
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
        let (i, at) = (r.int_n(6), r.int_n(l.releases.len().max(1)));
        match i {
            0 => {
                let (name, version) = (r.pick(&NAMES), r.pick(&VERSIONS));
                l.releases.push(random_release(r, name, version));
            }
            1 if !l.releases.is_empty() => drop(l.releases.remove(at)),
            2 => {
                let o = r.int_n(l.owners.len());
                l.owners[o].login = r.pick(&LOGINS).to_string();
            }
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
        let got = plan(&index, &registry);
        let want = match &got {
            Ok(steps) => formal::Plan::Steps { todo: steps.iter().map(model_step).collect() },
            Err(why) => formal::Plan::Refused { why: model_refusal(why) },
        };
        assert_eq!(formal::plan(model_listing(&index), model_listing(&registry)), want, "index {index:?}, registry {registry:?}");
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
                    IndexRefusal::Restored { .. } => "restored",
                };
                *seen.entry(kind).or_default() += 1;
            }
        }
    }
    for kind in ["nothing", "owner", "state", "publish", "repeated", "ownerless", "dropped", "changed", "restored"] {
        assert!(seen.get(kind).copied().unwrap_or(0) > 20, "{kind} came up {:?} times: the cases do not exercise it", seen.get(kind));
    }
}
