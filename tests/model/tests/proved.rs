//! What is said to be proved of a can (`rack_source::is_total`, `rack_source::never_panics` and `rack_publish::decide_statement`) against the Lean
//! model they follow (`formal/RackFormal/Proved.lean`), run through the Rust package lungo generates from it.

use lungo::List;
use rack_model::proved as formal;
use rack_publish::{Contracted, ProvedFacts, ProvedRefusal, decide_statement};

fn refusal_of(r: &formal::Refusal) -> ProvedRefusal {
    match r {
        formal::Refusal::OtherArchive => ProvedRefusal::OtherArchive,
        formal::Refusal::Unsettled { what } => ProvedRefusal::Unsettled(what.0.clone()),
        formal::Refusal::Unknown { name } => ProvedRefusal::Unknown(name.clone()),
        formal::Refusal::NoContract { name } => ProvedRefusal::NoContract(name.clone()),
        formal::Refusal::Unnamed { names } => ProvedRefusal::Unnamed(names.0.clone()),
    }
}

/// Every list of up to three of these.
fn lists<T: Clone>(of: &[T]) -> Vec<Vec<T>> {
    let mut out: Vec<Vec<T>> = vec![vec![]];
    for n in 0..3 {
        let longer: Vec<_> = out.iter().filter(|l| l.len() == n).flat_map(|l| of.iter().map(|x| l.iter().cloned().chain([x.clone()]).collect())).collect();
        out.extend(longer);
    }
    out
}

/// Every combination of a function's marks.
#[test]
fn total_agrees() {
    for n in 0..16 {
        let [partial, own, all, replaced] = [1, 2, 4, 8].map(|bit| n & bit != 0);
        assert_eq!(rack_source::is_total(partial, own, all, replaced), formal::total(partial, own, all, replaced), "{partial} {own} {all} {replaced}");
    }
}

#[test]
fn never_panics_agrees() {
    for n in 0..64 {
        let [partial, own, own_never, all, all_never, replaced] = [1, 2, 4, 8, 16, 32].map(|bit| n & bit != 0);
        let marks = (partial, own, own_never, all, all_never, replaced);
        assert_eq!(rack_source::never_panics(partial, own, own_never, all, all_never, replaced), formal::never_panics(partial, own, own_never, all, all_never, replaced), "{marks:?}");
    }
}

/// Every statement of up to three names, about every release of up to three functions, two of one name among them.
#[test]
fn what_may_be_shown_agrees() {
    let functions: Vec<Contracted> = ["a", "b", "c"].iter().flat_map(|n| [false, true].map(|has_contract| Contracted { name: n.to_string(), has_contract })).collect();
    let names = ["a", "b", "d"].map(str::to_string);
    let mut shown = 0;
    for all in lists(&functions) {
        for named in lists(&names) {
            for (archive, unsettled) in [("one", vec![]), ("one", vec!["a macro".to_string()]), ("other", vec![])] {
                let facts = ProvedFacts { archive: "one".into(), functions: all.clone(), unsettled };
                let model = formal::Facts {
                    archive: facts.archive.clone(),
                    functions: List(all.iter().map(|f| formal::Function { name: f.name.clone(), has_contract: f.has_contract }).collect()),
                    unsettled: List(facts.unsettled.clone()),
                };
                let said = formal::Statement { archive: archive.into(), named: List(named.clone()) };
                let ours = decide_statement(&facts, archive, &named);
                assert_eq!(ours, formal::decide(model, said).as_ref().map(refusal_of), "{facts:?} {archive} {named:?}");
                shown += usize::from(ours.is_none());
            }
        }
    }
    assert!(shown > 0);
}
