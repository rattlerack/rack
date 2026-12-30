//! What a program of several programs and files is (`rack_schema::decide_layout` and `stands`) against the Lean model it follows
//! (`formal/RackFormal/Layout.lean`), run through the Rust package lungo generates from it.

use std::collections::BTreeMap;

use lungo::{List, Nat};
use rack_model::{layout as formal, project};
use rack_schema::{Beside, LaidFrom, Layout, NotLaid, Stands, decide_layout, stands};

mod go_rand;
use go_rand::Pcg;

fn source(from: &LaidFrom) -> formal::Source {
    match from {
        LaidFrom::Program(name) => formal::Source::Program { name: name.clone() },
        LaidFrom::Script => formal::Source::Script,
        LaidFrom::Download(name) => formal::Source::Download { name: name.clone() },
        LaidFrom::Own => formal::Source::Own,
    }
}

fn model(p: &Layout) -> formal::Project {
    formal::Project {
        name: p.name.clone(),
        programs: List(p.programs.clone()),
        downloads: List(p.downloads.clone()),
        files: List(p.files.iter().map(|(path, from)| formal::Entry { path: List(path.clone()), source: source(from) }).collect()),
    }
}

fn verdict(v: formal::Verdict) -> Result<(), NotLaid> {
    match v {
        formal::Verdict::Laid => Ok(()),
        formal::Verdict::Refused { why } => Err(match why {
            formal::Why::NoCommand => NotLaid::NoCommand,
            formal::Why::Inside { outer, inner } => NotLaid::Inside { outer: outer.0, inner: inner.0 },
            formal::Why::UnknownProgram { name } => NotLaid::UnknownProgram(name),
            formal::Why::UnknownDownload { name } => NotLaid::UnknownDownload(name),
            formal::Why::Unplaced { name } => NotLaid::Unplaced(name),
        }),
    }
}

/// Random folders of up to five files, most of them with the command and with each program, so that every verdict is met.
#[test]
fn layout_model_agrees() {
    let mut r = Pcg::new(30, 12);
    let mut met: BTreeMap<&str, usize> = BTreeMap::new();
    for run in 0..20_000 {
        let programs: Vec<String> = ["b", "c"][..r.int_n(3)].iter().map(|s| s.to_string()).collect();
        let downloads: Vec<String> = ["d", "e"][..r.int_n(3)].iter().map(|s| s.to_string()).collect();
        let part = |r: &mut Pcg| r.pick(&["app", "x", "y", "z"]).to_string();
        let mut files = vec![];
        if r.int_n(10) != 0 {
            files.push((vec!["app".to_string()], r.pick(&[LaidFrom::Script, LaidFrom::Program("app".into())])));
        }
        for name in std::iter::once("app").chain(programs.iter().map(String::as_str)) {
            if r.int_n(10) != 0 {
                files.push((vec!["bin".to_string(), name.to_string()], LaidFrom::Program(name.into())));
            }
        }
        for _ in 0..r.int_n(3) {
            let path = (0..1 + r.int_n(3)).map(|_| part(&mut r)).collect();
            let from = r.pick(&[LaidFrom::Script, LaidFrom::Own, LaidFrom::Program("b".into()), LaidFrom::Download("d".into()), LaidFrom::Download("e".into())]);
            files.insert(r.int_n(files.len() + 1), (path, from));
        }
        let p = Layout { name: "app".into(), programs, downloads, files };
        let got = decide_layout(&p);
        let kind = match &got {
            Ok(()) => "laid",
            Err(NotLaid::NoCommand) => "no command",
            Err(NotLaid::Inside { outer, inner }) if outer == inner => "twice",
            Err(NotLaid::Inside { .. }) => "inside",
            Err(NotLaid::UnknownProgram(_)) => "program",
            Err(NotLaid::UnknownDownload(_)) => "download",
            Err(NotLaid::Unplaced(_)) => "unplaced",
        };
        *met.entry(kind).or_default() += 1;
        assert_eq!(verdict(formal::decide(model(&p))), got, "run {run}: {p:?}");
    }
    assert!(met.len() == 7 && met.values().all(|n| *n > 100), "{met:?}");
}

#[test]
fn stands_model_agrees() {
    let version = |s: &str| {
        let p: Vec<u64> = s.split('.').map(|x| x.parse().unwrap()).collect();
        project::Version { major: Nat::from(p[0]), minor: Nat::from(p[1]), patch: Nat::from(p[2]) }
    };
    let here = [false, true].into_iter().flat_map(|is_program| [false, true].map(|several| (is_program, several)));
    let found = here.flat_map(|(is_program, several)| ["0.1.0", "0.1.1"].map(|v| Some(Beside { is_program, several, version: v.into() }))).chain([None]);
    for b in found {
        let model = b.as_ref().map(|b| formal::Beside { is_program: b.is_program, version: version(&b.version), several: b.several });
        let want = match formal::stands(version("0.1.0"), model) {
            formal::Stands::Fits => Stands::Fits,
            formal::Stands::NotThere => Stands::NotThere,
            formal::Stands::ALibrary => Stands::ALibrary,
            formal::Stands::OtherVersion => Stands::OtherVersion,
            formal::Stands::OfSeveral => Stands::OfSeveral,
        };
        assert_eq!(stands("0.1.0", b.as_ref()), want, "{b:?}");
    }
}
