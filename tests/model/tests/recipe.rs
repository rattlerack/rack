//! What rack makes a can of by a recipe (`rack_publish::take`) against the Lean model it follows
//! (`formal/RackFormal/Recipe.lean`), run through the Rust package lungo generates from it: on every
//! combination of the files that a library's folder and the root of its repository may have, files of terms among them. And which
//! new version of its can is to be brought (`rack_publish::next`), on 50,000 random cans.

use std::collections::BTreeMap;

use rack_model::recipe as formal;
use rack_publish::{CanFile, KnownCan, ListedVersion, Next, Origin, RecipeRefusal, Tag, given, next, take};

mod go_rand;
mod versions;
use go_rand::Pcg;
use versions::model_of;

fn model_name(n: &CanFile) -> formal::Name {
    match n {
        CanFile::Manifest => formal::Name::Manifest,
        CanFile::Module => formal::Name::Module,
        CanFile::Build => formal::Name::Build,
        CanFile::Terms(name) => formal::Name::Terms { name: name.clone() },
        CanFile::Named(path) => formal::Name::Named { path: path.clone() },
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
        Origin::Repository => formal::Origin::Repository,
    }
}

fn model_files(files: &[(CanFile, Origin)]) -> lungo::List<(formal::Name, formal::Origin)> {
    files.iter().map(|(n, o)| (model_name(n), model_origin(*o))).collect()
}

#[test]
fn recipe_take_agrees_with_model() {
    let names = [
        CanFile::Manifest, CanFile::Module, CanFile::Build, CanFile::Readme, CanFile::Script, CanFile::Source("src/lib.rt".into()),
        CanFile::Terms("license".into()), CanFile::Terms("third_party.md".into()), CanFile::Terms("licenses".into()),
    ];
    let some = |set: usize| names.iter().enumerate().filter(|(i, _)| set & (1 << i) != 0).map(|(_, n)| n.clone()).collect::<Vec<_>>();
    let model = |l: &[CanFile]| l.iter().map(model_name).collect::<lungo::List<_>>();
    let none_to_two = [vec![], vec!["third_party/zlib".to_string()], vec!["data/UNICODE.txt".to_string(), "license".to_string()]];
    for (i, folder) in (0..1 << names.len()).map(some).enumerate() {
        for (j, top) in (0..1 << names.len()).map(some).enumerate() {
            // Each pair with one of the lists, and each list with a third of the pairs.
            let named = &none_to_two[(i + j) % none_to_two.len()];
            let paths = || named.iter().cloned().collect::<lungo::List<_>>();
            assert_eq!(model_files(&given(&folder, &top, named)), formal::given(model(&folder), model(&top), paths()), "folder {folder:?}, root {top:?}, named {named:?}");
            for script in [false, true] {
                let got = match take(script, &folder, &top, named) {
                    Ok(files) => formal::Verdict::Taken { files: model_files(&files) },
                    Err(RecipeRefusal::PackagedByAuthor) => formal::Verdict::Refused { why: formal::Refusal::PackagedByAuthor },
                    Err(RecipeRefusal::ScriptByAuthor) => formal::Verdict::Refused { why: formal::Refusal::ScriptByAuthor },
                };
                assert_eq!(got, formal::take(script, model(&folder), model(&top), paths()), "script {script}, folder {folder:?}, root {top:?}, named {named:?}");
            }
        }
    }
}

fn model_can(c: &KnownCan) -> formal::Can {
    formal::Can {
        listed: c.listed.iter().map(|l| formal::Listed { version: model_of(&l.version), commit: l.commit.clone(), recipe: l.recipe }).collect(),
        tags: c.tags.iter().map(|t| formal::Tag { version: model_of(&t.version), commit: t.commit.clone(), pre: t.pre }).collect(),
        pulls: c.pulls.iter().map(|v| model_of(v)).collect(),
        stopped: c.stopped,
    }
}

/// The model's answer, and what it is called here.
fn model_next(n: &Next) -> (formal::Next, &'static str) {
    match n {
        Next::Bring { version, commit } => (formal::Next::Bring { version: model_of(version), commit: commit.clone() }, "bring"),
        Next::Current => (formal::Next::Current, "current"),
        Next::Asked { version } => (formal::Next::Asked { version: model_of(version) }, "asked"),
        Next::Unclear { version } => (formal::Next::Unclear { version: model_of(version) }, "unclear"),
        Next::Stopped => (formal::Next::Stopped, "stopped"),
        Next::Unlisted => (formal::Next::Unlisted, "unlisted"),
        Next::ByAuthor => (formal::Next::ByAuthor, "by author"),
        Next::Untagged { version } => (formal::Next::Untagged { version: model_of(version) }, "untagged"),
        Next::Moved { version } => (formal::Next::Moved { version: model_of(version) }, "moved"),
    }
}

#[test]
fn recipe_next_agrees_with_model() {
    // Versions whose order as text is another, and few commits, so that tags meet and part.
    const VERSIONS: [&str; 9] = ["0.9.0", "0.10.0", "1.0.0-rc.2", "1.0.0-rc.10", "1.0.0", "1.0.2", "1.0.10", "2.0.0-rc.1", "2.0.0"];
    const COMMITS: [&str; 3] = ["a", "b", "c"];
    let mut r = Pcg::new(17, 3);
    let mut seen: BTreeMap<&str, u32> = BTreeMap::new();
    for _ in 0..90_000 {
        let listed: Vec<ListedVersion> = (0..r.int_n(4)).map(|_| ListedVersion { version: r.pick(&VERSIONS[..8]).into(), commit: r.pick(&COMMITS).into(), recipe: r.int_n(5) != 0 }).collect();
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
