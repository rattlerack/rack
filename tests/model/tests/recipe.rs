//! What rack makes a can of by a recipe (`rack_publish::take`) against the Lean model it follows
//! (`formal/RackFormal/Recipe.lean`), run through the Rust package lungo generates from it: on every
//! combination of the files that a library's folder and the root of its repository may have, their licence files among them. And which
//! new version of its can is to be brought (`rack_publish::next`), on 50,000 random cans.

use std::collections::BTreeMap;

use lungo::Nat;
use rack_model::project::Version as ModelVersion;
use rack_model::recipe as formal;
use rack_publish::{CanFile, KnownCan, ListedVersion, Next, Origin, RecipeRefusal, Tag, next, packed, take};
use rack_licenses::File;
use rack_schema::Expr;

mod go_rand;
use go_rand::Pcg;
mod licence;
use licence::{model_expr, model_file, model_table, table};

fn model_name(n: &CanFile) -> formal::Name {
    match n {
        CanFile::Manifest => formal::Name::Manifest,
        CanFile::Module => formal::Name::Module,
        CanFile::Build => formal::Name::Build,
        CanFile::Notice => formal::Name::Notice,
        CanFile::Readme => formal::Name::Readme,
        CanFile::Script => formal::Name::Script,
        CanFile::Source(path) => formal::Name::Source { path: path.clone() },
    }
}

fn model_origin(o: Origin) -> formal::Origin {
    match o {
        Origin::Recipe => formal::Origin::Recipe,
        Origin::Generated => formal::Origin::Generated,
        Origin::Folder => formal::Origin::Folder,
        Origin::Top => formal::Origin::Top,
    }
}

fn model_refusal(r: &RecipeRefusal) -> formal::Refusal {
    match r {
        RecipeRefusal::PackagedByAuthor => formal::Refusal::PackagedByAuthor,
        RecipeRefusal::ScriptByAuthor => formal::Refusal::ScriptByAuthor,
        RecipeRefusal::NoLicense => formal::Refusal::NoLicense,
        RecipeRefusal::UnknownTerms(o, name) => formal::Refusal::UnknownTerms { origin: model_origin(*o), name: name.clone() },
        RecipeRefusal::NothingToLeave(o, name) => formal::Refusal::NothingToLeave { origin: model_origin(*o), name: name.clone() },
        RecipeRefusal::Lacking(texts) => formal::Refusal::Lacking { texts: texts.iter().cloned().collect() },
    }
}

fn answer(r: &Result<rack_publish::Taken, RecipeRefusal>) -> formal::Verdict {
    match r {
        Ok((files, terms)) => formal::Verdict::Taken {
            files: files.iter().map(|(n, o)| (model_name(n), model_origin(*o))).collect(),
            terms: terms.iter().map(|x| formal::Terms { name: x.name.clone(), file: model_file(&x.file), origin: model_origin(x.origin) }).collect(),
        },
        Err(why) => formal::Verdict::Refused { why: model_refusal(why) },
    }
}

#[test]
fn recipe_take_agrees_with_model() {
    let names = [CanFile::Manifest, CanFile::Module, CanFile::Build, CanFile::Notice, CanFile::Readme, CanFile::Script, CanFile::Source("src/lib.rt".into()), CanFile::Source("specs/Lib.antt".into())];
    let some = |set: usize| names.iter().enumerate().filter(|(i, _)| set & (1 << i) != 0).map(|(_, n)| n.clone()).collect::<Vec<_>>();
    let model = |l: &[CanFile]| l.iter().map(model_name).collect::<lungo::List<_>>();
    let (t, e) = (table(), Expr::parse("MIT").unwrap());
    let licence = [File { name: "LICENSE".into(), holds: vec!["mit".into()] }];
    for script in [false, true] {
        for folder in (0..1 << names.len()).map(some) {
            for top in (0..1 << names.len()).map(some) {
                let got = take(script, &t, &e, &[], &folder, &top, &licence, &[]);
                let want = formal::take(script, model_table(&t), model_expr(&e), lungo::List::new(), model(&folder), model(&top), licence.iter().map(model_file).collect(), lungo::List::new());
                assert_eq!(answer(&got), want, "script {script}, folder {folder:?}, root {top:?}");
            }
        }
    }
}

// Which licence files a can has, on every pair of a folder's and a root's of up to two files, and every way to leave one out.
#[test]
fn recipe_licence_files_agree_with_model() {
    let t = table();
    let holds: [&[&str]; 5] = [&[], &["mit"], &["apache"], &["mit", "apache"], &["gpl"]];
    let files: Vec<File> = ["LICENSE", "COPYING"].iter().flat_map(|n| holds.iter().map(|h| File { name: n.to_string(), holds: h.iter().map(|s| s.to_string()).collect() })).collect();
    let mut sets: Vec<Vec<File>> = vec![vec![]];
    sets.extend(files.iter().map(|f| vec![f.clone()]));
    sets.extend(files[..5].iter().flat_map(|a| files[5..].iter().flat_map(|b| [vec![a.clone(), b.clone()], vec![b.clone(), a.clone()]])));
    let leaves: Vec<Vec<(Origin, String)>> = vec![vec![], vec![(Origin::Folder, "LICENSE".into())], vec![(Origin::Top, "LICENSE".into())], vec![(Origin::Top, "COPYING".into()), (Origin::Folder, "COPYING".into())]];
    let mut seen = std::collections::BTreeSet::new();
    let list = |l: &[File]| l.iter().map(model_file).collect::<lungo::List<_>>();
    for e in ["MIT", "MIT OR Apache-2.0", "GPL-3.0-only AND MIT"].map(|e| Expr::parse(e).unwrap()) {
        for leave in &leaves {
            let left = || leave.iter().map(|(o, n)| (model_origin(*o), n.clone())).collect::<lungo::List<_>>();
            for folder in &sets {
                let got = packed(&t, &e, leave, folder);
                let want = formal::packed(model_table(&t), model_expr(&e), left(), list(folder));
                assert_eq!(got.as_ref().map(|f| list(f)).map_err(model_refusal), want, "{e}, {folder:?}, leaving {leave:?}");
                for top in &sets {
                    let got = take(false, &t, &e, leave, &[], &[], folder, top);
                    let want = formal::take(false, model_table(&t), model_expr(&e), left(), lungo::List::new(), lungo::List::new(), list(folder), list(top));
                    assert_eq!(answer(&got), want, "{e}, folder {folder:?}, root {top:?}, leaving {leave:?}");
                    seen.insert(match got {
                        Ok(_) => "taken",
                        Err(RecipeRefusal::NoLicense) => "no licence",
                        Err(RecipeRefusal::UnknownTerms(..)) => "unknown",
                        Err(RecipeRefusal::NothingToLeave(..)) => "nothing to leave",
                        Err(RecipeRefusal::Lacking(_)) => "lacking",
                        Err(RecipeRefusal::PackagedByAuthor | RecipeRefusal::ScriptByAuthor) => unreachable!("no file of the author's packaging is there"),
                    });
                }
            }
        }
    }
    assert_eq!(seen.len(), 5, "not every answer was met: {seen:?}");
}

fn model_version(v: &str) -> ModelVersion {
    let mut parts = v.split('.').map(|p| Nat::from(p.parse::<u64>().unwrap()));
    let mut part = || parts.next().unwrap();
    ModelVersion { major: part(), minor: part(), patch: part() }
}

fn model_can(c: &KnownCan) -> formal::Can {
    formal::Can {
        listed: c.listed.iter().map(|l| formal::Listed { version: model_version(&l.version), commit: l.commit.clone(), recipe: l.recipe }).collect(),
        tags: c.tags.iter().map(|t| formal::Tag { version: model_version(&t.version), commit: t.commit.clone(), pre: t.pre }).collect(),
        pulls: c.pulls.iter().map(|v| model_version(v)).collect(),
        stopped: c.stopped,
    }
}

/// The model's answer, and what it is called here.
fn model_next(n: &Next) -> (formal::Next, &'static str) {
    match n {
        Next::Bring { version, commit } => (formal::Next::Bring { version: model_version(version), commit: commit.clone() }, "bring"),
        Next::Current => (formal::Next::Current, "current"),
        Next::Asked { version } => (formal::Next::Asked { version: model_version(version) }, "asked"),
        Next::Unclear { version } => (formal::Next::Unclear { version: model_version(version) }, "unclear"),
        Next::Stopped => (formal::Next::Stopped, "stopped"),
        Next::Unlisted => (formal::Next::Unlisted, "unlisted"),
        Next::ByAuthor => (formal::Next::ByAuthor, "by author"),
        Next::Untagged { version } => (formal::Next::Untagged { version: model_version(version) }, "untagged"),
        Next::Moved { version } => (formal::Next::Moved { version: model_version(version) }, "moved"),
    }
}

#[test]
fn recipe_next_agrees_with_model() {
    // Numbers whose order as text is another, and few commits, so that tags meet and part.
    const VERSIONS: [&str; 6] = ["0.9.0", "0.10.0", "1.0.0", "1.0.2", "1.0.10", "2.0.0"];
    const COMMITS: [&str; 3] = ["a", "b", "c"];
    let mut r = Pcg::new(17, 3);
    let mut seen: BTreeMap<&str, u32> = BTreeMap::new();
    for _ in 0..50_000 {
        let listed: Vec<ListedVersion> = (0..r.int_n(4)).map(|_| ListedVersion { version: r.pick(&VERSIONS[..5]).into(), commit: r.pick(&COMMITS).into(), recipe: r.int_n(5) != 0 }).collect();
        let mut tags: Vec<Tag> = (0..r.int_n(5)).map(|_| Tag { version: r.pick(&VERSIONS).into(), commit: r.pick(&COMMITS).into(), pre: r.int_n(4) == 0 }).collect();
        // The author tags the versions that are listed, most often.
        if r.int_n(3) != 0 {
            tags.extend(listed.iter().map(|l| Tag { version: l.version.clone(), commit: l.commit.clone(), pre: false }));
        }
        let pulls = (0..r.int_n(3)).map(|_| r.pick(&VERSIONS).to_string()).collect();
        let can = KnownCan { listed, tags, pulls, stopped: r.int_n(8) == 0 };
        let (want, kind) = model_next(&next(&can));
        assert_eq!(formal::next(model_can(&can)), want, "{can:?}");
        *seen.entry(kind).or_default() += 1;
    }
    for kind in ["bring", "current", "asked", "unclear", "stopped", "unlisted", "by author", "untagged", "moved"] {
        assert!(seen.get(kind).copied().unwrap_or(0) > 500, "{kind} came up {:?} times: the cases do not exercise it", seen.get(kind));
    }
}
