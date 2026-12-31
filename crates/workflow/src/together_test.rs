//! Members prepared together, on a workspace of three layers that the registry has nothing of. Bazel is played, and reads from the stage what each
//! crate uses.

use std::fs;
use std::path::{Path, PathBuf};

use rack_bazel::Confine;
use rack_failure::{Code, Result};

use crate::registry_rounds_test::{Played, Ran};
use crate::workflow_test::{Fixture, want_code};
use crate::*;

/// Each member with what it uses, and what its tests do. The list has them in another order than they are taken in.
const MEMBERS: [(&str, &str, &[&str], &[&str]); 5] =
    [("app", "bin", &["mid"], &[]), ("mid", "lib", &["floor"], &["seeds"]), ("other", "lib", &["seeds"], &[]), ("floor", "lib", &[], &[]), ("seeds", "lib", &[], &[])];

fn workspace(f: &Fixture) -> PathBuf {
    let parent = f.temp("ws");
    let top = parent.join("ws");
    fs::create_dir_all(&top).unwrap();
    for (name, kind, uses, tests) in MEMBERS {
        let dir = top.join(name);
        fs::rename(rack_project::init(&parent, name, kind, &generation_toolchain("0.1.0")).unwrap().path, &dir).unwrap();
        let mut m = rack_project::read_manifest(&dir).unwrap();
        (m.description, m.homepage, m.license) = (Some(format!("The member {name}")), Some("https://cans.test/ws".into()), Some("Apache-2.0".into()));
        let of = |names: &[&str]| names.iter().map(|d| (d.to_string(), "0.1.0".to_string())).collect();
        (m.dependencies, m.test_dependencies) = (of(uses), of(tests));
        crate::members_test::write(&dir, &m);
        if !dir.join("LICENSE").exists() {
            fs::copy(Path::new(env!("CARGO_MANIFEST_DIR")).join("../../LICENSE"), dir.join("LICENSE")).unwrap();
        }
    }
    fs::write(top.join(rack_project::WORKSPACE_FILE), format!("schema = 1\nmembers = [{}]\n", MEMBERS.map(|(name, ..)| format!("{name:?}")).join(", "))).unwrap();
    top
}

fn on(f: &Fixture, played: &Played, top: &Path, which: Together, out: &str) -> (Result<Vec<Checked>>, Vec<Ran>, PathBuf) {
    let sandbox = || Ok(Box::new(played.clone()) as Box<dyn Confine>);
    let out = f.temp(out);
    let r = can_prepare_together(&Env { sandbox: &sandbox, ..f.env() }, top, &which, &[], &out);
    (r, std::mem::take(&mut *played.ran.lock().unwrap()), out)
}

/// Each member with what came of it, in a few words.
fn told(all: &[Checked]) -> Vec<String> {
    let names = |all: &[(String, String)]| all.iter().map(|(n, _)| n.as_str()).collect::<Vec<_>>().join("+");
    all.iter()
        .map(|m| match &m.outcome {
            Outcome::Prepared { first, .. } if first.is_empty() => format!("{} prepared", m.name),
            Outcome::Prepared { first, .. } => format!("{} prepared after {}", m.name, names(first)),
            Outcome::Published => format!("{} published", m.name),
            Outcome::Waits(awaited) => format!("{} waits for {}", m.name, names(awaited)),
            Outcome::Refused(e) => format!("{} refused {}", m.name, e.code.as_str()),
        })
        .collect()
}

// None of them is published. Each is checked after those that it uses, from what the registry will have of them, and each proof runs once.
#[test]
fn members_that_use_each_other_are_prepared_in_the_registrys_order() {
    let f = Fixture::that_takes_results();
    let top = workspace(&f);
    let (r, ran, out) = on(&f, &Played::default(), &top, Together::All, "prepared");
    let all = r.unwrap();
    assert_eq!(told(&all), ["floor prepared", "seeds prepared", "mid prepared after floor+seeds", "app prepared after mid", "other prepared after seeds"]);
    let mut proved: Vec<&str> = ran.iter().flat_map(Ran::proved).filter(|step| !step.contains(".tests.")).collect();
    let steps = proved.len();
    proved.sort();
    proved.dedup();
    assert_eq!((steps, proved), (5, vec!["app.theorem", "floor.theorem", "mid.theorem", "other.theorem", "seeds.theorem"]));
    assert!(ran.iter().flat_map(|r| r.steps.values().flatten()).all(|from| from == "now"), "a result of another command was taken: {ran:?}");
    // The digest of each is that of its packed source, whatever was published.
    for m in &all {
        let Outcome::Prepared { made, tests, pushed, .. } = &m.outcome else { panic!("{}", m.name) };
        let archive = rack_publish::pack(&m.name, "0.1.0", &rack_publish::read_project(&top.join(&m.folder), &[]).unwrap()).unwrap();
        assert_eq!((&made.sha256, &fs::read(&made.archive_path).unwrap()), (&rack_project::sha256(&archive), &archive));
        assert!(made.archive_path.starts_with(out.join(&m.name)) && out.join(&m.name).join("rack.lock").exists());
        assert_eq!((*tests, *pushed), (rack_project::project_shows_tests(&top.join(&m.folder)).unwrap(), None));
    }
}

// One that is not right stops those that use it, for their tests too, and nobody else.
#[test]
fn a_member_that_is_refused_stops_only_those_that_use_it() {
    let f = Fixture::that_takes_results();
    let top = workspace(&f);
    let (r, _, out) = on(&f, &Played { false_proofs: vec!["floor"], ..Played::default() }, &top, Together::All, "proof");
    let all = r.unwrap();
    assert_eq!(told(&all), ["floor refused PROOF_FAILED", "seeds prepared", "mid waits for floor", "app waits for mid", "other prepared after seeds"]);
    let Outcome::Refused(e) = &all[0].outcome else { panic!() };
    // The next member's log does not take the place of this one's.
    assert_eq!(e.text("log"), Some(out.join("floor/build.log").to_str().unwrap()));
    assert!(out.join("floor/build.log").exists() && !out.join("mid").exists());

    fs::remove_file(top.join("seeds/LICENSE")).unwrap();
    let (r, ran, _) = on(&f, &Played::default(), &top, Together::All, "policy");
    let all = r.unwrap();
    assert_eq!(told(&all), ["floor prepared", "seeds refused POLICY", "mid waits for seeds", "app waits for mid", "other waits for seeds"]);
    assert!(ran.iter().all(|r| !r.line.contains("mid")), "{ran:?}");
}

#[test]
fn the_members_named_bring_those_that_they_use_and_a_published_one_is_passed_over() {
    let f = Fixture::that_takes_results();
    let top = workspace(&f);
    let named = |names: &[&str]| Together::Named(names.iter().map(|n| n.to_string()).collect());
    let (r, ..) = on(&f, &Played::default(), &top, named(&["mid"]), "named");
    assert_eq!(told(&r.unwrap()), ["floor prepared", "seeds prepared", "mid prepared after floor+seeds"]);
    want_code("no member", on(&f, &Played::default(), &top, named(&["mid", "nobody"]), "nobody").0, Code::InvalidArgument, "--member nobody: the workspace has no member of that name");
    want_code("--out in the workspace", { let sandbox = || Ok(Box::new(Played::default()) as Box<dyn Confine>); can_prepare_together(&Env { sandbox: &sandbox, ..f.env() }, &top, &Together::All, &[], &top.join("out")) }, Code::InvalidArgument, "is inside the workspace");
    let alone = f.project("alone", "lib");
    want_code("no workspace", on(&f, &Played::default(), &alone, Together::All, "alone").0, Code::InvalidArgument, "there is none here");

    f.publish(&[rack_registrytest::Library::new("floor", "0.1.0", &[], "/// One.\npub fn one() -> u8 { 1 }\n".into(), &["0.1.0"])]);
    let (r, ..) = on(&f, &Played::default(), &top, named(&["mid"]), "published");
    assert_eq!(told(&r.unwrap()), ["floor published", "seeds prepared", "mid prepared after seeds"]);
}

// A failure that is this computer's would meet the next member too.
#[test]
fn a_failure_of_the_computer_ends_the_command() {
    let f = Fixture::that_takes_results();
    let top = workspace(&f);
    want_code("no sandbox", can_prepare_together(&f.env(), &top, &Together::All, &[], &f.temp("out")), Code::UnsupportedHost, "no sandbox");
}
