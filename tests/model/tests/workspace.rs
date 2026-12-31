//! rack's decisions about a workspace (`rack_project`) against the Lean model they follow
//! (`formal/RackFormal/Workspace.lean`), run through the Rust package lungo generates from it.

use std::collections::{BTreeMap, BTreeSet};

use lungo::List;
use rack_model::{project, workspace as formal};
use rack_project::{MemberInfo, Refusal, Turn};

mod go_rand;
mod versions;
use go_rand::Pcg;
use versions::model_of;

fn request(name: &str, v: &str) -> project::Request {
    project::Request { name: name.into(), version: model_of(v) }
}

fn model(m: &MemberInfo) -> formal::Member {
    formal::Member {
        folder: m.folder.clone(),
        name: m.name.clone(),
        is_program: m.is_program,
        version: model_of(&m.version),
        toolchain: m.toolchain.clone(),
        inside: m.inside.clone(),
        dependencies: List(m.dependencies.iter().map(|(n, v)| request(n, v)).collect()),
    }
}

fn verdict(v: formal::Verdict) -> Result<Vec<String>, Refusal> {
    match v {
        formal::Verdict::Accepted { order } => Ok(order.0),
        formal::Verdict::Refused { why } => Err(match why {
            formal::Refusal::Empty => Refusal::Empty,
            formal::Refusal::FolderTwice { folder } => Refusal::FolderTwice { folder },
            formal::Refusal::NameTwice { name, first, second } => Refusal::NameTwice { name, first, second },
            formal::Refusal::InsideSources { folder, outer } => Refusal::InsideSources { folder, outer },
            formal::Refusal::ToolchainDiffers { first, second } => Refusal::ToolchainDiffers { first, second },
            formal::Refusal::OnProgram { member, dependency } => Refusal::OnProgram { member, dependency },
            formal::Refusal::NotGiven { member, dependency } => Refusal::NotGiven { member, dependency },
            formal::Refusal::Cycle { path } => Refusal::Cycle(path.0),
        }),
    }
}

/// Random lists of up to six members, most of them free of what is refused before a cycle, so
/// that every verdict is met.
#[test]
fn workspace_model_agrees() {
    let mut r = Pcg::new(7, 29);
    let names = ["a", "b", "c", "d", "e", "f", "can"];
    let mut met: BTreeMap<&str, usize> = BTreeMap::new();
    let mut turns = [0usize; 3];
    for run in 0..6000 {
        let odd = |r: &mut Pcg| r.int_n(40) == 0;
        let n = r.int_n(7);
        let mut ms = Vec::new();
        for i in 0..n {
            let mut dependencies = BTreeMap::new();
            for name in names {
                if name != names[i] && r.int_n(5) == 0 {
                    dependencies.insert(name.to_string(), if odd(&mut r) { r.pick(&["1.10.0", "1.2.0-rc.10"]) } else { r.pick(&["1.0.0", "1.2.0", "1.2.0-rc.1"]) }.to_string());
                }
            }
            ms.push(MemberInfo {
                folder: if odd(&mut r) { "crates/a".into() } else { format!("crates/{}", names[i]) },
                name: if odd(&mut r) { "a".into() } else { names[i].into() },
                is_program: odd(&mut r),
                version: if odd(&mut r) { r.pick(&["2.0.0", "1.2.0-rc.2"]) } else { r.pick(&["1.2.0", "1.9.0", "1.2.0+a"]) }.into(),
                toolchain: if odd(&mut r) { "0.2.0" } else { "0.1.0" }.into(),
                inside: odd(&mut r).then(|| "crates/b".to_string()),
                dependencies,
            });
        }
        let want = verdict(formal::decide(List(ms.iter().map(model).collect())));
        let got = rack_project::decide_workspace(&ms);
        assert_eq!(got, want, "run {run}: {ms:?}");
        *met.entry(match &got {
            Ok(_) => "accepted",
            Err(Refusal::Empty) => "empty",
            Err(Refusal::FolderTwice { .. }) => "folder",
            Err(Refusal::NameTwice { .. }) => "name",
            Err(Refusal::InsideSources { .. }) => "inside",
            Err(Refusal::ToolchainDiffers { .. }) => "toolchain",
            Err(Refusal::OnProgram { .. }) => "program",
            Err(Refusal::NotGiven { .. }) => "version",
            Err(Refusal::Cycle(_)) => "cycle",
        }).or_default() += 1;

        let all = names.iter().flat_map(|n| ["1.0.0", "1.2.0"].map(|v| (n.to_string(), v.to_string())));
        let published: BTreeSet<(String, String)> = all.filter(|_| r.int_n(2) == 0).collect();
        for m in &ms {
            let got = rack_project::unpublished(&ms, &|n, v| published.contains(&(n.to_string(), v.to_string())), m);
            let want = formal::unpublished(List(ms.iter().map(model).collect()), List(published.iter().map(|(n, v)| request(n, v)).collect()), model(m));
            assert_eq!(got.iter().map(|(n, v)| request(n, v)).collect::<Vec<_>>(), want.0, "run {run}: {m:?}");
        }

        // The same releases, with others that the command prepared.
        let prepared: BTreeSet<(String, String)> = names.iter().filter_map(|n| r.pick(&[None, None, Some("1.0.0"), Some("1.2.0")]).map(|v| (n.to_string(), v.to_string()))).collect();
        // As the catalog is asked: build metadata makes no other release.
        let has = |all: &BTreeSet<(String, String)>, n: &str, v: &str| all.iter().any(|(name, version)| name == n && rack_schema::version::names_release(v, version));
        let requests = |all: &BTreeSet<(String, String)>| List(all.iter().map(|(n, v)| request(n, v)).collect());
        for m in &ms {
            let got = rack_project::turn(&ms, &|n, v| has(&published, n, v), &|n, v| has(&prepared, n, v), m);
            let want = formal::turn(List(ms.iter().map(model).collect()), requests(&published), requests(&prepared), model(m));
            let (nth, same) = match (&got, want) {
                (Turn::Published, formal::Turn::Published) => (0, true),
                (Turn::Waits(got), formal::Turn::Waits { requests }) => (1, got.iter().map(|(n, v)| request(n, v)).collect::<Vec<_>>() == requests.0),
                (Turn::Check, formal::Turn::Check) => (2, true),
                (_, want) => panic!("run {run}: {got:?}, and the model {want:?}, for {m:?}"),
            };
            assert!(same, "run {run}: {got:?} for {m:?}");
            turns[nth] += 1;
        }
    }
    assert!(turns.iter().all(|n| *n >= 100), "too few of some turn: {turns:?}");
    assert!(met.len() == 9 && met.values().all(|n| *n >= 30), "too few of some verdict: {met:?}");
}
