//! Which programs a package has (`rack_project::decide_bins`, `chosen` and `started`), against the Lean model that they follow
//! (`formal/RackFormal/Bins.lean`), run through the Rust package lungo generates from it.

use lungo::List;
use rack_model::bins as formal;
use rack_project::{Bin, BinsRefusal, chosen, decide_bins, started};

mod go_rand;
use go_rand::Pcg;

const NAMES: [&str; 5] = ["app", "helper", "worker", "floor", "crc"];

fn refusal(r: formal::Refusal) -> BinsRefusal {
    match r {
        formal::Refusal::None => BinsRefusal::None,
        formal::Refusal::Nobodys => BinsRefusal::Nobodys,
        formal::Refusal::NoRoot { name } => BinsRefusal::NoRoot(name),
        formal::Refusal::TwoRoots { name } => BinsRefusal::TwoRoots(name),
        formal::Refusal::Packages { name } => BinsRefusal::Packages(name),
        formal::Refusal::Taken { name } => BinsRefusal::Taken(name),
    }
}

#[test]
fn bins_model_agrees() {
    let mut r = Pcg::new(41, 3);
    let mut met = std::collections::BTreeMap::new();
    for run in 0..20_000 {
        let (main, proves) = (r.int_n(2) == 0, r.int_n(3) == 0);
        let mut bins: Vec<Bin> = vec![];
        for name in NAMES {
            if r.int_n(4) == 0 {
                bins.push(Bin { name: name.into(), roots: vec![format!("src/bin/{name}.rt"); [1, 1, 1, 1, 1, 1, 0, 2][r.int_n(8) as usize]], rootless: if r.int_n(12) == 0 { vec![format!("src/bin/{name}/")] } else { vec![] } });
            }
        }
        let others: Vec<&str> = NAMES[3..].iter().copied().filter(|_| r.int_n(3) == 0).collect();
        let package = formal::Package { name: "app".into(), main, proves, bins: bins.iter().map(|b| formal::Entry { name: b.name.clone(), roots: (b.roots.len() as u64).into(), rootless: !b.rootless.is_empty() }).collect() };
        let want = formal::programs(package, others.iter().map(|o| o.to_string()).collect()).map(|names| names.0.into_iter().collect::<Vec<_>>()).map_err(refusal);
        let got = decide_bins("app", main, proves, &bins, &others);
        assert_eq!(got, want, "run {run}: {main} {proves} {bins:?} {others:?}");
        let kind = match &got {
            Ok(names) => format!("{} programs", names.len().min(3)),
            Err(why) => format!("{why:?}").split('(').next().unwrap().to_string(),
        };
        *met.entry(kind).or_insert(0) += 1;

        let Ok(programs) = got else { continue };
        let asked = (r.int_n(3) != 0).then(|| r.pick(&NAMES));
        let list = || programs.iter().cloned().collect::<List<_>>();
        assert_eq!(chosen(&programs, asked), formal::chosen(list(), asked.map(String::from)).map(|names| names.0.into_iter().collect::<Vec<_>>()), "run {run}: {asked:?} of {programs:?}");
        assert_eq!(started(&programs, asked), formal::started(list(), asked.map(String::from)), "run {run}: {asked:?} of {programs:?}");
    }
    assert!(met.len() == 9 && met.values().all(|n| *n > 100), "the cases do not exercise it: {met:?}");
}
