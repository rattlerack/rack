//! In which builds rack takes a workspace's members (`rack_project::builds`) against the Lean model it follows
//! (`formal/RackFormal/Builds.lean`), run through the Rust package lungo generates from it.

use lungo::{List, Nat};
use rack_model::builds as formal;
use rack_project::{Build, PlannedMember};

mod go_rand;
use go_rand::Pcg;

fn model(m: &PlannedMember) -> formal::Member {
    formal::Member { name: m.name.clone(), large: m.large, asked: m.asked, proved: m.proved, uses: List(m.uses.clone()) }
}

fn build(b: formal::Build) -> Build {
    Build { alone: b.alone, members: b.members.0 }
}

/// Random lists of up to seven members, each of which uses some of those before it and all that those use.
#[test]
fn builds_model_agrees() {
    let mut r = Pcg::new(11, 5);
    let mut met = [0usize; 5];
    for run in 0..6000 {
        let mut ms: Vec<PlannedMember> = Vec::new();
        let some_large = r.int_n(4) != 0;
        for i in 0..r.int_n(8) {
            let mut uses: Vec<String> = Vec::new();
            for m in &ms {
                if r.int_n(3) == 0 {
                    uses.extend(m.uses.iter().chain([&m.name]).cloned());
                }
            }
            uses.sort();
            uses.dedup();
            ms.push(PlannedMember { name: format!("m{i}"), large: some_large && r.int_n(3) == 0, asked: r.int_n(3) != 0, proved: r.int_n(3) == 0, uses });
        }
        let want: Vec<Build> = formal::builds(List(ms.iter().map(model).collect())).0.into_iter().map(build).collect();
        let got = rack_project::builds(&ms);
        assert_eq!(got, want, "run {run}: {ms:?}");
        met[got.len().min(4)] += 1;
        for passed in 0..=got.len() {
            let bs = List(got.iter().map(|b| formal::Build { alone: b.alone, members: List(b.members.clone()) }).collect());
            assert_eq!(rack_project::built(&got, passed), formal::built(bs, Nat::from(passed as u64)).0, "run {run}: {passed} of {got:?}");
        }
    }
    assert!(met.iter().all(|n| *n >= 100), "too few of some number of builds: {met:?}");
}
