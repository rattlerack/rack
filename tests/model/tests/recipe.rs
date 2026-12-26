//! What rack makes a can of by a recipe (`rack_publish::take`) against the Lean model it follows
//! (`formal/RackFormal/Recipe.lean`), run through the Rust package lungo generates from it: on every
//! combination of the files that a library's folder and the root of its repository may have.

use rack_model::recipe as formal;
use rack_publish::{CanFile, Origin, RecipeRefusal, take};

fn model_name(n: &CanFile) -> formal::Name {
    match n {
        CanFile::Manifest => formal::Name::Manifest,
        CanFile::Module => formal::Name::Module,
        CanFile::Build => formal::Name::Build,
        CanFile::License => formal::Name::License,
        CanFile::Notice => formal::Name::Notice,
        CanFile::Readme => formal::Name::Readme,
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

#[test]
fn recipe_take_agrees_with_model() {
    let names = [CanFile::Manifest, CanFile::Module, CanFile::Build, CanFile::License, CanFile::Notice, CanFile::Readme, CanFile::Source("src/lib.rt".into()), CanFile::Source("specs/Lib.antt".into())];
    let some = |set: usize| names.iter().enumerate().filter(|(i, _)| set & (1 << i) != 0).map(|(_, n)| n.clone()).collect::<Vec<_>>();
    let model = |l: &[CanFile]| l.iter().map(model_name).collect::<lungo::List<_>>();
    for folder in (0..1 << names.len()).map(some) {
        for top in (0..1 << names.len()).map(some) {
            let want = match take(&folder, &top) {
                Ok(files) => formal::Verdict::Taken { files: files.iter().map(|(n, o)| (model_name(n), model_origin(*o))).collect() },
                Err(RecipeRefusal::PackagedByAuthor) => formal::Verdict::Refused { why: formal::Refusal::PackagedByAuthor },
                Err(RecipeRefusal::NoLicense) => formal::Verdict::Refused { why: formal::Refusal::NoLicense },
            };
            assert_eq!(formal::take(model(&folder), model(&top)), want, "folder {folder:?}, root {top:?}");
        }
    }
}
