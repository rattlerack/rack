//! Cans that the registry packages by a recipe, from a repository that has nothing of rack's.

use std::os::unix::fs::symlink;
use std::path::Path;

use rack_project::{BUILD_FILE, MANIFEST_FILE, MODULE_FILE, SCRIPT_FILE};
use rack_schema::{CanRecord, Entry, EntryVersion, Status};

use crate::fixture_test::*;
use crate::registry_test::Fixture;
use crate::*;

const AUTHORS_BUILD: &[u8] = b"load(\"@rattle//bazel:rules.bzl\", \"rattle_library\")\n\nrattle_library(name = \"hexbite\")\n";

/// The library as [`lib_tree`] packages it, which is what its recipe has to make of it.
fn whole(f: &Fixture) -> Tree {
    lib_tree(&f.toolchain.manifest, "hexbite", "1.0.0", &[]).set("NOTICE", b"Tables from elsewhere\n")
}

/// A recipe without a build script.
fn alone(manifest: &[u8]) -> Recipe {
    Recipe { manifest: manifest.to_vec(), script: None }
}

fn recipe_path(f: &Fixture, version: &str) -> std::path::PathBuf {
    f.index_dir().join(RECIPES_DIR).join("hexbite").join(format!("{version}.toml"))
}

fn script_path(f: &Fixture, version: &str) -> std::path::PathBuf {
    f.index_dir().join(RECIPES_DIR).join("hexbite").join(format!("{version}.build.rt"))
}

/// Commits the library as its author has it, in the folder `checker` of a repository whose root has the
/// LICENSE and the NOTICE, with Bazel files of his own and no rack.toml. `edit` changes the repository
/// before the commit. The index lists it by its recipe, with the digest of the can `want`.
fn submit(f: &Fixture, want: &Tree, edit: Option<&dyn Fn(&Path)>) -> Submitted {
    let origin = f.temp("author");
    for file in &want.files {
        let to = match file.path.as_str() {
            MANIFEST_FILE | MODULE_FILE | BUILD_FILE | SCRIPT_FILE => continue,
            "LICENSE" | "NOTICE" => origin.join(&file.path),
            path => origin.join("checker").join(path),
        };
        write_file(&to, &file.data);
    }
    for folder in ["", "checker"] {
        write_file(&origin.join(folder).join(BUILD_FILE), AUTHORS_BUILD);
        write_file(&origin.join(folder).join(MODULE_FILE), b"module(name = \"hexbite\")\n");
    }
    write_file(&origin.join("checker/check/Lib.antt"), b"-- not the can's\n");
    git(&origin, &["init", "-q", "-b", "main"]);
    if let Some(edit) = edit {
        edit(&origin);
    }
    git(&origin, &["add", "-A"]);
    git(&origin, &["commit", "-q", "-m", "hexbite 1.0.0"]);
    let clone = f.temp("clone");
    git(&origin, &["clone", "-q", ".", clone.to_str().unwrap()]);
    git(&clone, &["remote", "set-url", "origin", "https://github.com/alice/hexbite.git"]);
    let recipe = Recipe { manifest: want.get(MANIFEST_FILE).unwrap().to_vec(), script: want.get(SCRIPT_FILE).map(<[u8]>::to_vec) };
    write_file(&recipe_path(f, "1.0.0"), &recipe.manifest);
    if let Some(script) = &recipe.script {
        write_file(&script_path(f, "1.0.0"), script);
    }
    let v = EntryVersion {
        version: "1.0.0".into(),
        repository: "https://github.com/alice/hexbite".into(),
        folder: "checker".into(),
        commit: git(&clone, &["rev-parse", "HEAD"]),
        sha256: rack_project::sha256(&pack("hexbite", "1.0.0", want).unwrap()),
        recipe: Some(recipe.digest()),
        foreign: vec![], libraries: Default::default(),
        packages: vec![],
        state: Status::Active,
        reason: None,
    };
    let text = format!("schema = 1\nowner = \"alice\"\nowner-id = 5\n\n{}", v.text());
    assert_eq!(Entry::parse("hexbite", text.as_bytes()).unwrap().versions, [v]);
    std::fs::write(f.entry_file("hexbite"), text).unwrap();
    Submitted { name: "hexbite".into(), version: "1.0.0".into(), clone }
}

// A library that its author packages and the same one that a recipe does are one can: the same
// archive, and a signed record that differs in where the source is and in nothing else. So whatever reads the
// one reads the other, a rack that knows no recipe among them.
#[test]
fn test_a_recipe_makes_the_can_that_its_author_would() {
    let mut own = Fixture::new();
    let tree = whole(&own);
    let s = own.submit(&tree, "alice", None);
    let by_author = own.publish(&s);
    let mut f = Fixture::new();
    let s = submit(&f, &tree, None);
    let c = f.review(&s, "").unwrap();
    assert_eq!(c.can.tree, tree);
    let by_recipe = f.publish(&s);
    assert_eq!((by_recipe.source_repo.as_str(), by_recipe.source_path.as_str()), ("https://github.com/alice/hexbite", "checker"));
    let placed = |r: &CanRecord| CanRecord { source_commit: String::new(), source_path: String::new(), published_at: T0, proof_report_sha256_by_toolchain: Default::default(), proof_report_url_by_toolchain: Default::default(), ..r.clone() };
    assert_eq!(placed(&by_recipe), placed(&by_author));

    // The ledger keeps the recipe, the catalog that a client takes says nothing of it, and nothing is left to do.
    f.reopen();
    let digest = rack_project::sha256(tree.get(MANIFEST_FILE).unwrap());
    assert_eq!(f.state.ledger.recipe("hexbite", "1.0.0"), Some(&digest));
    assert!(f.state.ledger.plan(&f.index()).unwrap().is_empty());
    let envelope = f.snapshot();
    let client = f.client();
    let taken = f.taken(&client, &envelope).unwrap();
    assert!(!String::from_utf8(taken.payload).unwrap().contains(&digest), "the catalog names the recipe");
}

// A recipe packages a program as it does a library.
#[test]
fn test_a_recipe_packages_a_program() {
    let f = Fixture::new();
    let tree = program_tree(&f.toolchain.manifest, "hexbite");
    let s = submit(&f, &tree, None);
    let (p, ..) = package_head(&s.clone.join("checker"), &alone(tree.get(MANIFEST_FILE).unwrap()), "recipe").unwrap();
    assert_eq!(p.manifest.kind, "bin");
    assert_eq!(p.tree(&f.toolchain.manifest, &[], &Default::default()).unwrap(), tree);
}

// A recipe names the cans that only the tests need as a rack.toml does, and the can is the one that its author would make: whoever takes
// it reads the same archive, and a record that names none of them.
#[test]
fn test_a_recipe_with_cans_of_the_tests() {
    let mut f = Fixture::new();
    for name in ["buzztail", "tincan"] {
        let used = f.submit_tree(name, "1.0.0", &[], "bob");
        f.publish(&used);
        f.reopen();
    }
    let program = program_tree(&f.toolchain.manifest, "hexbite");
    let mut m = rack_schema::Manifest::parse(program.get(MANIFEST_FILE).unwrap()).unwrap();
    m.test_dependencies.insert("tincan".into(), "1.0.0".into());
    let tree = program.clone()
        .set(MANIFEST_FILE, m.text().as_bytes())
        .set(MODULE_FILE, &rack_project::generate_module(&m, &f.toolchain.manifest).unwrap())
        .set(BUILD_FILE, &rack_project::generate_build(&m, program.shows()).unwrap());
    let s = submit(&f, &tree, None);
    assert_eq!(f.review(&s, "").unwrap().can.tree, tree);
    assert_eq!(f.publish(&s).dependencies.into_keys().collect::<Vec<_>>(), ["buzztail"]);
}

// Each file of terms is the folder's own where it has one, and the root's where it has none.
#[test]
fn test_the_root_gives_only_what_the_folder_lacks() {
    let mut f = Fixture::new();
    let tree = whole(&f);
    let s = submit(&f, &tree.set("NOTICE", b"the library's\n"), Some(&|origin| {
        write_file(&origin.join("checker/NOTICE"), b"the library's\n");
        write_file(&origin.join("NOTICE"), b"the root's\n");
    }));
    let c = f.review(&s, "").unwrap();
    assert_eq!(c.can.tree.get("NOTICE"), Some(&b"the library's\n"[..]));
    let recipe = tree.get(MANIFEST_FILE).unwrap();
    let (p, _, source) = package_head(&s.clone.join("checker"), &alone(recipe), "recipe").unwrap();
    assert_eq!(p.from_root, ["LICENSE"]);
    assert_eq!(p.left_out, ["BUILD.bazel", "MODULE.bazel", "check/"]);
    let source = source.unwrap();
    assert_eq!((source.folder.as_str(), source.pushed, source.recipe), ("checker", true, Some(rack_project::sha256(recipe))));
}

// What the author's repository may not have, each named for what it is.
#[test]
fn test_what_refuses_a_recipe() {
    let mut f = Fixture::new();
    let tree = whole(&f);
    let mut refused = |edit: &dyn Fn(&Path), rule: &str, mention: &str| {
        let s = submit(&f, &tree, Some(edit));
        let err = f.review(&s, "").unwrap_err();
        assert!(rule_of(&err) == rule && err.to_string().contains(mention), "{err} (rule {}): want {rule}, {mention:?}", rule_of(&err));
    };
    refused(&|o| write_file(&o.join("checker/rack.toml"), b"schema = 1\n"), RULE_RECIPE, "its author packages it");
    refused(&|o| std::fs::rename(o.join("checker/src"), o.join("checker/Src")).unwrap(), RULE_FILES, "Src differs only in case from src");
    refused(&|o| write_file(&o.join("checker/src/ffi.rt"), b"extern \"Rust\" {}\n"), RULE_FOREIGN, "only rustc links");
}

// The index holds each recipe for the version that names it, and what a version was published by stays.
#[test]
fn test_a_recipe_and_its_version_are_bound() {
    let mut f = Fixture::new();
    let tree = whole(&f);
    let s = submit(&f, &tree, None);
    let (recipe, entry) = (std::fs::read(recipe_path(&f, "1.0.0")).unwrap(), std::fs::read_to_string(f.entry_file("hexbite")).unwrap());
    let refused = |f: &Fixture, file: &str, mention: &str| {
        let err = f.state.ledger.plan(&f.index()).unwrap_err();
        assert!(rule_of(&err) == RULE_INDEX && err.to_string().contains(mention), "{err}: want {mention:?}");
        assert_eq!(err.text("file"), Some(file));
    };
    let line = entry.lines().find(|l| l.starts_with("recipe = ")).unwrap().to_string() + "\n";
    let reset = |f: &Fixture| {
        write_file(&recipe_path(f, "1.0.0"), &recipe);
        std::fs::write(f.entry_file("hexbite"), &entry).unwrap();
    };
    for published in [false, true] {
        if published {
            f.publish(&s);
        }
        write_file(&recipe_path(&f, "1.0.0"), &[&recipe[..], b"# changed\n"].concat());
        refused(&f, "cans/hexbite.toml", "is not that of recipes/hexbite/1.0.0.toml");
        want_rule(f.review(&s, ""), RULE_INDEX);
        std::fs::remove_file(recipe_path(&f, "1.0.0")).unwrap();
        refused(&f, "cans/hexbite.toml", "the index has no recipes/hexbite/1.0.0.toml");
        reset(&f);
        f.edit_entry("hexbite", &line, "");
        refused(&f, "recipes/hexbite/1.0.0.toml", "lists no hexbite@1.0.0 that names a recipe");
        reset(&f);
        write_file(&recipe_path(&f, "1.1.0"), &recipe);
        refused(&f, "recipes/hexbite/1.1.0.toml", "lists no hexbite@1.1.0");
        std::fs::remove_file(recipe_path(&f, "1.1.0")).unwrap();
    }
    // Another recipe, or none, that the index itself agrees on is still not what was published.
    let changed = [&recipe[..], b"# changed\n"].concat();
    write_file(&recipe_path(&f, "1.0.0"), &changed);
    f.edit_entry("hexbite", &rack_project::sha256(&recipe), &rack_project::sha256(&changed));
    refused(&f, "cans/hexbite.toml", "a published version's packaging never changes");
    reset(&f);
    std::fs::remove_file(recipe_path(&f, "1.0.0")).unwrap();
    f.edit_entry("hexbite", &line, "");
    refused(&f, "cans/hexbite.toml", "a published version's packaging never changes");
    reset(&f);
    assert!(f.state.ledger.plan(&f.index()).unwrap().is_empty());
    // The folder of recipes holds nothing else.
    for (path, what) in [("notes.txt", "is not a can's folder"), ("hexbite/notes.txt", "is not a recipe")] {
        let at = f.index_dir().join(RECIPES_DIR).join(path);
        write_file(&at, b"x");
        let err = Index::read(&f.index_dir()).unwrap_err();
        assert!(rule_of(&err) == RULE_INDEX && err.to_string().contains(what), "{err}");
        std::fs::remove_file(at).unwrap();
    }
}

const SCRIPT: &[u8] = b"fn main() {}\n";

/// The library with the build script of its recipe, and the author's files that only a script reads.
fn scripted(f: &Fixture) -> Tree {
    let tree = whole(f).set("shim.c", b"int shim;\n").set("c/shim.h", b"extern int shim;\n").set("check/Lib.antt", b"-- not the can's\n").set(SCRIPT_FILE, SCRIPT);
    let m = rack_schema::Manifest::parse(tree.get(MANIFEST_FILE).unwrap()).unwrap();
    tree.clone().set(BUILD_FILE, &rack_project::generate_build(&m, tree.shows()).unwrap())
}

// The author has C and no build.rt: the recipe brings the script, and the can then has the author's files for it to read, as any can with a
// script has. The same files without the script stay out.
#[test]
fn test_a_recipe_brings_the_build_script_and_the_can_its_files() {
    let mut f = Fixture::new();
    let tree = scripted(&f);
    let s = submit(&f, &tree, None);
    let c = f.review(&s, "").unwrap();
    assert_eq!(c.can.tree, tree);
    assert!(String::from_utf8_lossy(tree.get(BUILD_FILE).unwrap()).contains("rattle_build_script("));
    let recipe = Recipe::read(&recipe_path(&f, "1.0.0")).unwrap().unwrap();
    assert_eq!(recipe.script.as_deref(), Some(SCRIPT));
    let (p, _, source) = package_head(&s.clone.join("checker"), &recipe, "recipe").unwrap();
    assert_eq!((p.left_out, source.unwrap().recipe), (vec!["BUILD.bazel".to_string(), "MODULE.bazel".into()], Some(recipe.digest())));
    let (without, ..) = package_head(&s.clone.join("checker"), &alone(&recipe.manifest), "recipe").unwrap();
    assert_eq!(without.left_out, ["BUILD.bazel", "MODULE.bazel", "c/", "check/", "shim.c"]);

    f.publish(&s);
    f.reopen();
    assert_eq!(f.state.ledger.recipe("hexbite", "1.0.0"), Some(&recipe.digest()));
    assert!(f.state.ledger.plan(&f.index()).unwrap().is_empty());
}

#[test]
fn test_a_second_build_script_is_refused() {
    let mut f = Fixture::new();
    let tree = scripted(&f);
    let s = submit(&f, &tree, Some(&|o| write_file(&o.join("checker/build.rt"), b"fn main() { }\n")));
    let err = f.review(&s, "").unwrap_err();
    assert!(rule_of(&err) == RULE_RECIPE && err.text("file") == Some(SCRIPT_FILE) && err.to_string().contains("the recipe recipes/hexbite/1.0.0.toml brings another"), "{err}");
}

// The version names the script with the rack.toml: neither changes, comes or goes without the version saying so.
#[test]
fn test_a_version_is_bound_to_the_build_script_of_its_recipe() {
    let f = Fixture::new();
    submit(&f, &scripted(&f), None);
    assert!(f.state.ledger.plan(&f.index()).is_ok());
    let other = |f: &Fixture| {
        let err = f.state.ledger.plan(&f.index()).unwrap_err();
        assert!(rule_of(&err) == RULE_INDEX && err.to_string().contains("is not that of recipes/hexbite/1.0.0.toml, with the build script beside it"), "{err}");
    };
    let script = script_path(&f, "1.0.0");
    write_file(&script, b"fn main() { }\n");
    other(&f);
    std::fs::remove_file(&script).unwrap();
    other(&f);
    write_file(&script, SCRIPT);
    assert!(f.state.ledger.plan(&f.index()).is_ok());
    // One beside no recipe is no file of the index's.
    write_file(&script_path(&f, "1.1.0"), SCRIPT);
    let err = Index::read(&f.index_dir()).unwrap_err();
    assert!(rule_of(&err) == RULE_INDEX && err.to_string().contains("recipes/hexbite/1.1.0.build.rt is the build script of no recipe"), "{err}");
    write_file(&script_path(&f, "1.1.0"), &vec![b'/'; 300 << 10]);
    assert!(Index::read(&f.index_dir()).unwrap_err().to_string().contains("more than 262144"));
}

// The review sees no can below: it makes the BUILD.bazel with those that the version's table names, and the build then holds them against the cans.
#[test]
fn test_the_versions_table_names_the_cans_below_that_call_c() {
    let mut f = Fixture::new();
    let used = f.submit_tree("buzztail", "1.0.0", &[], "bob");
    f.publish(&used);
    f.reopen();
    let plain = program_tree(&f.toolchain.manifest, "hexbite");
    let m = rack_schema::Manifest::parse(plain.get(MANIFEST_FILE).unwrap()).unwrap();
    let mut linked = rack_project::Linked::alone(&m.name, plain.shows());
    linked.program.crates.insert("shim".into());
    linked.tests.crates.insert("shim".into());
    let tree = plain.clone().set(BUILD_FILE, &rack_project::generate_build_over(&m, plain.shows(), &linked).unwrap());
    let s = submit(&f, &tree, None);
    assert_ne!(tree, plain);
    want_rule(f.review(&s, ""), RULE_MUTATION);
    f.edit_entry("hexbite", "recipe = ", "foreign = [\"shim\"]\nrecipe = ");
    assert_eq!(f.review(&s, "").unwrap().can.tree, tree);
}

// An author names files of terms in many ways and a recipe cannot change them: the can has them as they are, and neither the recipe nor the entry says
// anything of them.
#[test]
fn test_a_recipe_takes_the_files_of_terms_as_they_are() {
    for (path, text) in [("THIRD_PARTY.md", "Tables from Unicode\n"), ("THIRD-PARTY-NOTICES.txt", "zlib\n"), ("licenses/zlib.txt", "zlib\n"), ("LICENSE", "See LICENSE-APACHE.\n"), ("LICENSE-MIT", "MIT, but not on Sundays\n")] {
        for place in ["", "checker"] {
            let mut f = Fixture::new();
            let tree = whole(&f).set(path, text.as_bytes());
            let s = submit(&f, &tree, Some(&|o| {
                let _ = std::fs::remove_file(o.join("checker").join(path));
                write_file(&o.join(place).join(path), text.as_bytes());
                write_file(&o.join("checker/src/.gitkeep"), b"");
            }));
            let c = f.review(&s, "").unwrap_or_else(|e| panic!("{path} in {place:?}: {e}"));
            assert_eq!(c.can.tree, tree, "{path} in {place:?}");
            assert_eq!(c.not_held.iter().map(NotHeld::told).collect::<Vec<_>>(), ["src/.gitkeep is hidden"]);
            f.publish(&s);
        }
    }
}

// A recipe names the licence files that lie in other folders of the author's repository, and the can, its record and its archive are as for any. One that
// the commit has not refuses it.
#[test]
fn test_a_recipe_names_files_of_terms_of_other_folders() {
    let mut f = Fixture::new();
    let mut tree = whole(&f);
    let mut m = rack_schema::Manifest::parse(tree.get(MANIFEST_FILE).unwrap()).unwrap();
    m.license_files = ["data/UNICODE.txt", "third_party/zlib-LICENSE.md"].map(String::from).into();
    tree = tree.set(MANIFEST_FILE, m.text().as_bytes());
    let can = m.license_files.iter().fold(tree.clone(), |t, path| t.set(&format!("LICENSES/{path}"), path.as_bytes()));
    let s = submit(&f, &can, Some(&|o| {
        std::fs::remove_dir_all(o.join("checker/LICENSES")).unwrap();
        for path in ["data/UNICODE.txt", "third_party/zlib-LICENSE.md"] {
            write_file(&o.join(path), path.as_bytes());
        }
    }));
    assert_eq!(f.review(&s, "").unwrap().can.tree, can);
    assert!(f.publish(&s).kinds.contains(&rack_schema::CanKind::Settings));
    for (path, why) in [("data/GONE.txt", "is not in the repository at this commit"), ("data", "is a folder")] {
        m.license_files = [path.to_string()].into();
        let e = package_head(&s.clone.join("checker"), &alone(m.text().as_bytes()), "recipe").unwrap_err();
        assert!(rule_of(&e) == RULE_FILES && e.to_string().contains(&format!("{path}, which `license-files` of rack.toml names, {why}")), "{e}");
    }
}

// A file of terms that is a link, or another repository's, is no file that a can holds: it is left out and named, and the can is made without it.
#[test]
fn test_a_recipe_goes_on_without_what_a_can_cannot_hold() {
    let mut f = Fixture::new();
    let tree = whole(&f).without("NOTICE").without("LICENSE");
    let s = submit(&f, &tree, Some(&|o| {
        write_file(&o.join("terms/all.txt"), b"all");
        symlink("terms/all.txt", o.join("NOTICE")).unwrap();
        // A submodule: a commit in the tree, with a repository of its own in its folder.
        let sub = o.join("LICENSE");
        write_file(&sub.join("a"), b"a");
        git(&sub, &["init", "-q", "-b", "main"]);
        git(&sub, &["add", "-A"]);
        git(&sub, &["commit", "-q", "-m", "a"]);
    }));
    let c = f.review(&s, "").unwrap();
    assert_eq!(c.can.tree, tree);
    assert_eq!(c.not_held.iter().map(NotHeld::told).collect::<Vec<_>>(), ["LICENSE at the repository's root is another repository", "NOTICE at the repository's root is a link"]);
}
