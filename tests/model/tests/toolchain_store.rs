//! rack's toolchain store decisions (`rack_toolchain`) against the Lean model they follow
//! (`formal/RackFormal/ToolchainStore.lean`), run through the Rust package lungo generates from it:
//! random sequences of installs, removals and default changes from random stores, drawn from
//! a random source of fixed seed.

use lungo::List;
use rack_model::toolchain_store as formal;
use rack_toolchain::{DefaultVerdict, InstallVerdict, InstalledToolchain, RemoveVerdict, Store};

mod go_rand;
use go_rand::Pcg;

fn model_store(s: &Store) -> formal::Store {
    formal::Store {
        installed: List(s.installed.iter().map(|i| formal::Installed { id: i.id.clone(), digest: i.digest.clone() }).collect()),
        default: s.default.clone(),
        in_use: List(s.in_use.clone()),
        damaged: List(s.damaged.clone()),
    }
}

fn rack_store(m: &formal::Store) -> Store {
    Store {
        installed: m.installed.0.iter().map(|i| InstalledToolchain { id: i.id.clone(), digest: i.digest.clone() }).collect(),
        default: m.default.clone(),
        in_use: m.in_use.0.clone(),
        damaged: m.damaged.0.clone(),
    }
}

fn install_verdict_of(v: &formal::InstallVerdict) -> InstallVerdict {
    match v {
        formal::InstallVerdict::Proceed => InstallVerdict::Proceed,
        formal::InstallVerdict::Revalidate => InstallVerdict::Revalidate,
        formal::InstallVerdict::Mismatch => InstallVerdict::Mismatch,
        formal::InstallVerdict::Repair => InstallVerdict::Repair,
        formal::InstallVerdict::RefuseInUse => InstallVerdict::RefuseInUse,
    }
}

fn remove_verdict_of(v: &formal::RemoveVerdict) -> RemoveVerdict {
    match v {
        formal::RemoveVerdict::Absent => RemoveVerdict::Absent,
        formal::RemoveVerdict::RefuseDefault => RemoveVerdict::RefuseDefault,
        formal::RemoveVerdict::RefuseInUse => RemoveVerdict::RefuseInUse,
        formal::RemoveVerdict::Proceed => RemoveVerdict::Proceed,
    }
}

fn default_verdict_of(v: &formal::DefaultVerdict) -> DefaultVerdict {
    match v {
        formal::DefaultVerdict::NotInstalled => DefaultVerdict::NotInstalled,
        formal::DefaultVerdict::RefuseCatalog => DefaultVerdict::RefuseCatalog,
        formal::DefaultVerdict::Proceed => DefaultVerdict::Proceed,
    }
}

const STORE_IDS: [&str; 3] = ["0.1.0", "0.2.0", "1.0.0"];
const STORE_DIGESTS: [&str; 2] = ["aa", "bb"];

fn pick(r: &mut Pcg, from: &[&str]) -> String {
    r.pick(from).to_string()
}

/// A store reachable or not: the decisions must agree on any.
fn random_store(r: &mut Pcg) -> Store {
    let mut s = Store::default();
    for id in STORE_IDS {
        if r.int_n(2) == 0 {
            s.installed.push(InstalledToolchain { id: id.into(), digest: (r.int_n(4) != 0).then(|| pick(r, &STORE_DIGESTS)) });
        }
        if r.int_n(3) == 0 {
            s.in_use.push(id.into());
        }
        if r.int_n(3) == 0 {
            s.damaged.push(id.into());
        }
    }
    r.shuffle(&mut s.installed);
    if r.int_n(2) == 0 {
        s.default = Some(pick(r, &STORE_IDS));
    }
    s
}

/// Random sequences of installs, removals and default changes from random stores, through
/// rack's decisions and the model's: every verdict and every store agree.
#[test]
fn store_model_agrees() {
    let mut r = Pcg::new(2, 7);
    let mut steps = [0usize; 3];
    for run in 0..2000 {
        let mut s = random_store(&mut r);
        for step in 0..8 {
            let (id, digest) = (pick(&mut r, &STORE_IDS), pick(&mut r, &STORE_DIGESTS));
            let (usable, completed) = (r.int_n(4) != 0, r.int_n(4) != 0);
            let at = format!("run {run} step {step} on {s:?}");
            let m = model_store(&s);
            let kind = r.int_n(3);
            steps[kind] += 1;
            let next = match kind {
                0 => {
                    let v = formal::decide_install(m.clone(), id.clone(), digest.clone());
                    assert_eq!(rack_toolchain::decide_install(&s, &id, &digest), install_verdict_of(&v), "{at}: install {id} {digest}");
                    let next = rack_toolchain::install(&s, &id, &digest, usable, completed);
                    assert_eq!(model_store(&next), formal::install(m, id.clone(), digest.clone(), usable, completed), "{at}: install {id} {digest} {usable} {completed}");
                    next
                }
                1 => {
                    let v = formal::decide_remove(m.clone(), id.clone());
                    assert_eq!(rack_toolchain::decide_remove(&s, &id), remove_verdict_of(&v), "{at}: remove {id}");
                    let next = rack_toolchain::remove(&s, &id);
                    assert_eq!(model_store(&next), formal::remove(m, id.clone()), "{at}: remove {id}");
                    next
                }
                _ => {
                    let v = formal::decide_default(m.clone(), id.clone(), usable);
                    assert_eq!(rack_toolchain::decide_default(&s, &id, usable), default_verdict_of(&v), "{at}: default {id} {usable}");
                    let next = rack_toolchain::set_default(&s, &id, usable);
                    assert_eq!(model_store(&next), formal::set_default(m, id.clone(), usable), "{at}: default {id} {usable}");
                    next
                }
            };
            assert_eq!(rack_store(&model_store(&next)), next, "{at}: the model's view loses nothing of the store");
            s = next;
        }
    }
    assert!(steps.iter().all(|n| *n > 4000), "every kind of step is drawn: {steps:?}");
}
