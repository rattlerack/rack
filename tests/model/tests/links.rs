//! Which crate brings which C library, and what a build script is told of those below its crate (`rack_project::clash` and `rack_project::told`),
//! against the Lean model that they follow (`formal/RackFormal/Links.lean`), run through the Rust package lungo generates from it.

use lungo::List;
use rack_model::links as formal;
use rack_project::{Owner, Speaker, clash, told};

mod go_rand;
use go_rand::Pcg;

const LIBRARIES: [&str; 4] = ["Z", "SSL", "GIT_2", "CRC"];

#[test]
fn links_model_agrees() {
    let mut r = Pcg::new(31, 7);
    let (mut clashes, mut heard) = (0, 0);
    for run in 0..5_000 {
        // Some crates bring several libraries, and some one of them twice.
        let owners: Vec<Owner> = (0..r.int_n(5)).map(|_| Owner { name: format!("c{}", r.int_n(4)), library: r.pick(&LIBRARIES).to_string() }).collect();
        let model = |o: &Owner| formal::Owner { crate_: o.name.clone(), library: o.library.clone() };
        let want = formal::clash(owners.iter().map(model).collect::<List<_>>()).map(|(a, b)| (a.crate_, b.crate_, a.library));
        let got = clash(&owners).map(|(a, b)| (a.name.clone(), b.name.clone(), a.library.clone()));
        assert_eq!(got, want, "run {run}: {owners:?}");
        clashes += usize::from(got.is_some());

        let speakers: Vec<Speaker> = (0..r.int_n(5)).map(|i| Speaker { name: format!("c{i}"), links: (r.int_n(3) != 0).then(|| r.pick(&LIBRARIES).to_string()), words: (0..r.int_n(3)).map(|n| (format!("k{n}"), r.int_n(9).to_string())).collect() }).collect();
        let uses: Vec<String> = (0..6).filter(|_| r.int_n(2) == 0).map(|i| format!("c{i}")).collect();
        let crates = speakers.iter().map(|s| formal::Crate { name: s.name.clone(), links: s.links.clone(), words: s.words.iter().map(|(key, value)| formal::Word { key: key.clone(), value: value.clone() }).collect() });
        let want: Vec<_> = formal::told(crates.collect::<List<_>>(), uses.iter().cloned().collect()).0.into_iter().map(|t| (t.library, t.word.key, t.word.value)).collect();
        let names: Vec<&str> = uses.iter().map(String::as_str).collect();
        let got: Vec<_> = told(&speakers, &names).into_iter().map(|(l, k, v)| (l.to_string(), k.to_string(), v.to_string())).collect();
        assert_eq!(got, want, "run {run}: {speakers:?} for {uses:?}");
        heard += got.len();
    }
    assert!(clashes > 500 && clashes < 4_500 && heard > 2_000, "{clashes} clashes and {heard} words: the cases do not exercise it");
}
