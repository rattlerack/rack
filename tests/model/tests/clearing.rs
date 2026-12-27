//! rack's decisions about what it clears of what it keeps for projects (`rack_project`) against the Lean model they follow
//! (`formal/RackFormal/Clearing.lean`), run through the Rust package lungo generates from it.

use lungo::{List, Nat};
use rack_model::clearing as formal;
use rack_project::{Asker, Change, Checks, Clear, ClearAction, GRACE, HomeFacts, StaysWhy, checks_kept, decide_clear};

mod go_rand;
use go_rand::Pcg;

/// Everybody who asks, with every combination of the facts, at the times about the end of the grace.
#[test]
fn clearing_model_agrees() {
    let askers = [(Asker::Tidy, formal::Asker::Tidy), (Asker::Prune, formal::Asker::Prune), (Asker::Named, formal::Asker::Named)];
    let changes = [(Change::None, formal::Change::None), (Change::CanFinish, formal::Change::CanFinish), (Change::CannotFinish, formal::Change::CannotFinish)];
    let used = 1_000_000;
    for (asker, formal_asker) in &askers {
        for (change, formal_change) in &changes {
            for bits in 0..1u32 << 5 {
                for now in [0, used, used + GRACE - 1, used + GRACE, used + GRACE + 1] {
                    let on = |n: u32| bits & (1 << n) != 0;
                    let f = HomeFacts { known: on(0), there: on(1), used, held: on(2), change: *change, editor: on(3), more: on(4) };
                    let folder = formal::Folder { known: f.known, there: f.there, used: Nat::from(used), held: f.held, change: formal_change.clone(), editor: f.editor, more: f.more };
                    let want = match formal::decide(formal_asker.clone(), Nat::from(now), folder) {
                        formal::Action::Clear { how } => ClearAction::Clear(Clear { finish: how.finish, leave_change: how.leave_change, leave_editor: how.leave_editor }),
                        formal::Action::Leave { why } => ClearAction::Leave(match why {
                            formal::Why::Unknown => StaysWhy::Unknown,
                            formal::Why::There => StaysWhy::There,
                            formal::Why::Recent => StaysWhy::Recent,
                            formal::Why::InUse => StaysWhy::InUse,
                            formal::Why::NothingMore => StaysWhy::NothingMore,
                        }),
                    };
                    assert_eq!(decide_clear(*asker, now, &f), want, "{asker:?} {now} {f:?}");
                }
            }
        }
    }
}

#[test]
fn checks_kept_model_agrees() {
    let mut r = Pcg::new(1, 7);
    for _ in 0..4000 {
        let all: Vec<Checks> = (0..r.int_n(6)).map(|_| Checks { size: r.int_n(12) as u64, held: r.int_n(3) == 0 }).collect();
        let budget = r.int_n(40) as u64;
        let list: List<formal::Checks> = all.iter().map(|c| formal::Checks { size: Nat::from(c.size), held: c.held }).collect();
        assert_eq!(Nat::from(checks_kept(budget, &all) as u64), formal::checks_kept(Nat::from(budget), list), "{budget} {all:?}");
    }
}
