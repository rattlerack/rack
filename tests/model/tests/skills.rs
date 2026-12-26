//! rack's decisions about an agent's skills (`rack_project`) against the Lean model they follow
//! (`formal/RackFormal/Skills.lean`), run through the Rust package lungo generates from it.

use lungo::List;
use rack_model::skills as formal;
use rack_project::{Action, At, Found, SkillsPlan};

const FOUND: [Found; 4] = [Found::Missing, Found::Wanted, Found::Recorded, Found::Other];

fn model_found(f: Found) -> formal::Found {
    match f {
        Found::Missing => formal::Found::Missing,
        Found::Wanted => formal::Found::Wanted,
        Found::Recorded => formal::Found::Recorded,
        Found::Other => formal::Found::Other,
    }
}

fn action_of(a: &formal::Action) -> Action {
    match a {
        formal::Action::Leave => Action::Leave,
        formal::Action::Write => Action::Write,
        formal::Action::Remove => Action::Remove,
        formal::Action::Refuse => Action::Refuse,
    }
}

fn plan_of(p: &formal::Plan) -> SkillsPlan {
    match p {
        formal::Plan::Go { steps } => SkillsPlan::Go(steps.0.iter().map(|(path, a)| (path.clone(), action_of(a))).collect()),
        formal::Plan::Held { paths } => SkillsPlan::Held(paths.0.clone()),
    }
}

/// `file` over every case, and `plan` over every list of up to three paths.
#[test]
fn skills_model_agrees() {
    let facts: Vec<(bool, Found)> = [false, true].into_iter().flat_map(|has| FOUND.map(|f| (has, f))).collect();
    for &(has, f) in &facts {
        assert_eq!(rack_project::decide_file(has, f), action_of(&formal::file(has, model_found(f))), "{has} {f:?}");
    }
    let mut lists: Vec<Vec<(bool, Found)>> = vec![vec![]];
    for n in 0..3 {
        let longer: Vec<_> = lists.iter().filter(|l| l.len() == n).flat_map(|l| facts.iter().map(|f| l.iter().copied().chain([*f]).collect())).collect();
        lists.extend(longer);
    }
    assert_eq!(lists.len(), 1 + 8 + 64 + 512);
    for list in lists {
        let all: Vec<At> = list.iter().enumerate().map(|(i, &(has, found))| At { path: format!("p{i}"), has, found }).collect();
        let model = all.iter().map(|a| formal::At { path: a.path.clone(), has: a.has, found: model_found(a.found) }).collect();
        assert_eq!(rack_project::decide_skills(&all), plan_of(&formal::plan(List(model))), "{all:?}");
    }
}
