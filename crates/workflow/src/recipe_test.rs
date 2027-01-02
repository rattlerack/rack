//! rack can list and rack can prepare with a recipe, in a clone of a repository that has nothing of
//! rack's. Bazel is played, as in untested_test.rs.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use rack_failure::Code;
use rack_schema::Entry;

use crate::untested_test::{PLAIN, library, with};
use crate::workflow_test::{Fixture, want_code};
use crate::*;

const NOTICE: &str = "Tables from elsewhere\n";

pub(crate) fn git(dir: &Path, args: &[&str]) -> String {
    let out = std::process::Command::new("git")
        .arg("-C")
        .arg(dir)
        .args(["-c", "user.name=rack test", "-c", "user.email=test@rattlerack.test", "-c", "commit.gpgsign=false"])
        .args(args)
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .output()
        .expect("git runs");
    assert!(out.status.success(), "git {args:?}: {}", String::from_utf8_lossy(&out.stderr));
    String::from_utf8_lossy(&out.stdout).trim().to_string()
}

/// Every file below a folder, with its bytes.
fn files(dir: &Path) -> BTreeMap<PathBuf, Vec<u8>> {
    let mut out = BTreeMap::new();
    for e in std::fs::read_dir(dir).unwrap().map(|e| e.unwrap().path()) {
        if e.is_dir() { out.extend(files(&e)) } else { out.insert(e.clone(), std::fs::read(&e).unwrap()); }
    }
    out
}

/// The library `wire`, as its author has it in `lib/` of a clone of a repository on GitHub, at a release's tag;
/// and the recipe that packages it, outside the clone.
fn authors(f: &Fixture) -> (PathBuf, PathBuf) {
    let made = library(f, PLAIN);
    let (clone, recipe) = (f.temp("clone"), f.temp("recipe"));
    std::fs::create_dir_all(clone.join("lib")).unwrap();
    for name in ["src", "specs", "proofs", "README.md"] {
        std::fs::rename(made.join(name), clone.join("lib").join(name)).unwrap();
    }
    std::fs::rename(made.join("LICENSE"), clone.join("LICENSE")).unwrap();
    rack_registrytest::fill_in(&made);
    std::fs::rename(made.join("rack.toml"), &recipe).unwrap();
    // As those from before `rack init` wrote the line.
    let text = std::fs::read_to_string(&recipe).unwrap();
    std::fs::write(&recipe, text.replace("const-eval = true\n", "")).unwrap();
    std::fs::write(clone.join("NOTICE"), NOTICE).unwrap();
    std::fs::write(clone.join("lib/BUILD.bazel"), "# the author's\n").unwrap();
    std::fs::write(clone.join("MODULE.bazel"), "module(name = \"wire\")\n").unwrap();
    git(&clone, &["init", "-q", "-b", "main"]);
    git(&clone, &["add", "-A"]);
    git(&clone, &["commit", "-q", "-m", "wire"]);
    git(&clone, &["tag", "v0.1.0"]);
    git(&clone, &["remote", "add", "origin", "https://github.com/alice/wire.git"]);
    (clone, recipe)
}

// The library is prepared as any other, with the author's clone left as it was.
#[test]
fn a_library_is_prepared_by_a_recipe() {
    let f = Fixture::new();
    let (clone, recipe) = authors(&f);
    let (dir, before, out) = (clone.join("lib"), files(&clone), f.temp("prepared"));

    let list = can_list_by_recipe(&dir, &recipe, &[]).unwrap();
    assert_eq!((&list.from_root[..], &list.left_out[..]), (&["LICENSE".to_string(), "NOTICE".to_string()][..], &["BUILD.bazel".to_string()][..]));
    assert_eq!(list.tree.get("NOTICE"), Some(NOTICE.as_bytes()));

    let (made, ran) = with(&f, "", |e| can_prepare_by_recipe(e, &dir, &recipe, &[], &out).unwrap());
    assert_eq!(ran, ["build //:wire"]);
    let said = String::from_utf8(f.progress.lock().unwrap().clone()).unwrap();
    assert!(said.contains("NOTICE is the one at the root of the repository") && said.contains("not in the can: BUILD.bazel"), "{said}");
    assert_eq!(made.sha256, rack_project::sha256(&rack_publish::pack("wire", "0.1.0", &list.tree).unwrap()), "can list shows another can than can prepare makes");
    assert_eq!(files(&clone), before, "the author's clone changed");
    let (_, table) = made.version.unwrap();
    let v = Entry::parse("wire", format!("schema = 1\nowner = \"alice\"\nowner-id = 5\n\n{table}").as_bytes()).unwrap().versions.remove(0);
    assert_eq!((v.repository.as_str(), v.folder.as_str(), v.commit), ("https://github.com/alice/wire", "lib", git(&clone, &["rev-parse", "HEAD"])));
    assert_eq!((v.sha256, v.recipe), (made.sha256, Some(rack_project::sha256(&std::fs::read(&recipe).unwrap()))));
    let mut names: Vec<String> = std::fs::read_dir(&out).unwrap().map(|e| e.unwrap().file_name().into_string().unwrap()).collect();
    names.sort();
    assert_eq!(names, [&format!("can-wire-0.1.0-{}.tar.gz", rack_project::sha256(&std::fs::read(&made.archive_path).unwrap())), "rack.lock", "reports", "version.toml"]);
    assert!(out.join("reports/build.log").is_file());
}

// Whoever packages another's library cannot add a file to it: they are told what the lack of the allowances costs and who
// can declare them.
#[test]
fn a_recipe_for_a_library_whose_allowances_are_not_declared_says_so() {
    let f = Fixture::new();
    let (clone, recipe) = authors(&f);
    let dir = clone.join("lib");
    std::fs::write(dir.join("specs/Allows.antt"), "-- the author's\n").unwrap();
    git(&clone, &["add", "-A"]);
    git(&clone, &["commit", "-q", "-m", "allowances"]);
    with(&f, "", |e| can_prepare_by_recipe(e, &dir, &recipe, &[], &f.temp("declared")).unwrap());
    assert!(!f.said().contains("Allows.antt"), "{}", f.said());

    git(&clone, &["rm", "-q", "lib/specs/Allows.antt"]);
    git(&clone, &["commit", "-q", "-m", "no allowances"]);
    with(&f, "", |e| can_prepare_by_recipe(e, &dir, &recipe, &[], &f.temp("undeclared")).unwrap());
    let said = f.said();
    let warned: Vec<&str> = said.lines().filter(|l| l.contains("specs/Allows.antt")).collect();
    let [warned] = warned[..] else { panic!("{said}") };
    assert!(warned.contains("warning") && warned.contains("cannot call them") && warned.contains("its author can add it") && !warned.contains("unrestricted"), "{warned}");
}

// A build that fails leaves its log in --out, where the failure says, and no table to submit; what is
// refused before a build leaves nothing.
#[test]
fn a_recipe_that_fails_leaves_its_log_and_no_table() {
    let f = Fixture::new();
    let (clone, recipe) = authors(&f);
    let (dir, before, out) = (clone.join("lib"), files(&clone), f.temp("prepared"));
    let prepare = |out: &Path| with(&f, "the theorem of a test", |e| can_prepare_by_recipe(e, &dir, &recipe, &[], out)).0;
    want_code("--out in the clone, beside the library", prepare(&clone.join("prepared")), Code::InvalidArgument, "inside the author's repository");
    let link = f.temp("link");
    std::os::unix::fs::symlink(&clone, &link).unwrap();
    want_code("--out in the clone, by a link to it", prepare(&link.join("a/prepared")), Code::InvalidArgument, "inside the author's repository");
    let err = prepare(&out).unwrap_err();
    let log = std::fs::canonicalize(&out).unwrap().join("reports/build.log");
    assert_eq!((err.code, err.text("log").map(PathBuf::from)), (Code::TestFailed, Some(log.clone())), "{err}");
    assert!(log.is_file());
    assert_eq!(std::fs::read_dir(&out).unwrap().count(), 1, "more than the logs is left");

    let elsewhere = f.temp("other");
    std::fs::write(&recipe, "schema = 1\n").unwrap();
    want_code("a recipe that is no rack.toml", prepare(&elsewhere), Code::Policy, "is invalid");
    std::fs::remove_file(&recipe).unwrap();
    want_code("a recipe that is not there", prepare(&elsewhere), Code::InvalidArgument, "is not there");
    assert!(!elsewhere.exists());
    assert_eq!(files(&clone), before, "the author's clone changed");
}

// A script beside the recipe is the can's build.rt, for the author's C, which is in the can too; and it is named with the recipe.
#[test]
fn a_recipe_brings_its_build_script() {
    let f = Fixture::new();
    let (clone, plain) = authors(&f);
    std::fs::write(clone.join("lib/shim.c"), "int shim;\n").unwrap();
    git(&clone, &["add", "-A"]);
    git(&clone, &["commit", "-q", "-m", "a shim"]);
    let folder = f.temp("recipes");
    std::fs::create_dir(&folder).unwrap();
    let recipe = folder.join("0.1.0.toml");
    std::fs::rename(&plain, &recipe).unwrap();
    let dir = clone.join("lib");
    assert_eq!(can_list_by_recipe(&dir, &recipe, &[]).unwrap().left_out, ["BUILD.bazel", "shim.c"]);
    let script = "fn main() {}\n";
    std::fs::write(folder.join("0.1.0.build.rt"), script).unwrap();
    let list = can_list_by_recipe(&dir, &recipe, &[]).unwrap();
    assert_eq!((list.tree.get("build.rt"), list.tree.get("shim.c")), (Some(script.as_bytes()), Some(&b"int shim;\n"[..])));
    assert_eq!(list.left_out, ["BUILD.bazel"]);
}

/// Commits this as the author's own BUILD.bazel of the library.
fn says(clone: &Path, build: &str) {
    std::fs::write(clone.join("lib/BUILD.bazel"), format!("load(\"@rattle//bazel:rules.bzl\", \"rattle_library\")\n\nrattle_library(\n    name = \"wire\",\n{build})\n")).unwrap();
    git(clone, &["add", "-A"]);
    git(clone, &["commit", "-q", "-m", "a build file"]);
}

// What the author's own build file says and the can does not take over stops the recipe before anything is built, all of it at once; what is named as
// left out goes on, and is told, as what only concerns speed is.
#[test]
fn what_the_author_says_beside_the_recipe_has_to_be_settled() {
    let f = Fixture::new();
    let (clone, recipe) = authors(&f);
    let dir = clone.join("lib");
    says(&clone, "    const_eval = True,\n    processor = \"x86-64-v3\",\n    crate_features = [\"simd\"],\n    proved = False,\n    deps = [\"@rattle//library/std\"],\n");
    let out = f.temp("prepared");
    let names = |all: &[&str]| all.iter().map(|n| n.to_string()).collect::<Vec<_>>();
    let prepare = |left_out: &[&str]| with(&f, "", |e| can_prepare_by_recipe(e, &dir, &recipe, &names(left_out), &out));

    let (refused, ran) = prepare(&["processor"]);
    let e = refused.unwrap_err();
    assert_eq!((e.code, e.text("rule"), e.text("file"), e.text("attributes")), (Code::Policy, Some("recipe"), Some("BUILD.bazel"), Some("const_eval,crate_features")));
    assert_eq!(
        e.message,
        "the crate's author says in BUILD.bazel what the recipe does not take over, and each of these has to be settled first:\n  \
         BUILD.bazel:5: const_eval = True: the crate's constants need the code or the types of another crate: write `const-eval = true` in the recipe\n  \
         BUILD.bazel:7: crate_features = [\"simd\"]: without it a .rs file is built without what stands under one: write `crate-features` with these in the recipe. If the can is right as the recipe has it, say so by name: `--leave-out crate_features`"
    );
    assert_eq!(e.hinted(), Some("once you know that the can is right as the recipe has it: `--leave-out processor,crate_features`"));
    assert!(ran.is_empty() && !out.exists(), "{ran:?}");

    let text = std::fs::read_to_string(&recipe).unwrap();
    std::fs::write(&recipe, text.replacen("\n\n[dependencies]", "\nconst-eval = true\n\n[dependencies]", 1)).unwrap();
    for (left_out, unknown) in [(&["processor", "crate_features", "sliced"][..], "sliced"), (&["processor", "crate_features", "procesor"], "procesor")] {
        let e = prepare(left_out).0.unwrap_err();
        assert!(e.code == Code::Policy && e.text("attributes") == Some(unknown) && e.message.contains(&format!("{unknown} is named as left out, and the author's BUILD.bazel does not say it")) && e.hinted().is_none(), "{e}");
        assert!(can_list_by_recipe(&dir, &recipe, &names(left_out)).unwrap_err().message.contains(unknown));
    }
    let made = prepare(&["processor", "crate_features"]).0.unwrap();
    let told: Vec<_> = made.not_taken.iter().map(|n| (n.name.as_deref().unwrap_or(""), n.line)).collect();
    assert_eq!(told, [("processor", Some(6)), ("crate_features", Some(7)), ("proved", Some(8))]);
    let said = f.said();
    assert!(said.contains("BUILD.bazel:8: proved = False: rack proves the crate all the same") && said.contains("BUILD.bazel:6: processor = \"x86-64-v3\": it changes which code runs, and rack has no line for it. The can is as the recipe has it, as you say"), "{said}");
    // They are no licence files, which are all that the version's table names.
    let (_, table) = made.version.unwrap();
    assert!(!table.contains("processor") && !table.contains("left-out"), "{table}");
    assert_eq!(can_list_by_recipe(&dir, &recipe, &names(&["processor"])).unwrap().name, "wire");
}

// A recipe says with which features, edition and variables the crate is compiled, as its author does: then nothing is left to settle, and the can has both
// files. Once the author says another value, the recipe is out of date, and is told so.
#[test]
fn a_recipe_says_what_the_crate_is_compiled_with() {
    let f = Fixture::new();
    let (clone, recipe) = authors(&f);
    let text = std::fs::read_to_string(&recipe).unwrap();
    std::fs::write(&recipe, text.replacen("\n\n[dependencies]", "\nconst-eval = true\ncrate-features = [\"simd\"]\ncrate-edition = \"2021\"\n\n[crate-env]\nVERSION = \"1.2\"\n\n[dependencies]", 1)).unwrap();
    let author = |version: &str| says(&clone, &format!("    const_eval = True,\n    crate_features = [\"simd\"],\n    crate_edition = \"2021\",\n    crate_env = {{\"VERSION\": \"{version}\"}},\n    deps = [\"@rattle//library/std\"],\n"));
    author("1.2");
    let made = with(&f, "", |e| can_prepare_by_recipe(e, &clone.join("lib"), &recipe, &[], &f.temp("prepared"))).0.unwrap();
    assert!(made.not_taken.is_empty(), "{:?}", made.not_taken);
    let build = rack_transport::read_member(std::fs::File::open(&made.archive_path).unwrap(), "wire-0.1.0/BUILD.bazel", 1 << 20).unwrap().unwrap();
    let build = String::from_utf8(build).unwrap();
    assert!(build.contains("    crate_edition = \"2021\",\n    crate_env = {\n        \"VERSION\": \"1.2\",\n    },\n    crate_features = [\"simd\"],\n"), "{build}");
    author("1.3");
    let e = with(&f, "", |e| can_prepare_by_recipe(e, &clone.join("lib"), &recipe, &[], &f.temp("later"))).0.unwrap_err();
    assert!(e.text("attributes") == Some("crate_env") && e.message.contains("crate_env = {\"VERSION\": \"1.3\"}"), "{e}");
    // So it is once he says none of them any longer, and the recipe stands where the packager says that it is right.
    says(&clone, "    const_eval = True,\n    deps = [\"@rattle//library/std\"],\n");
    let prepare = |left_out: &[&str], out: &str| with(&f, "", |e| can_prepare_by_recipe(e, &clone.join("lib"), &recipe, &left_out.iter().map(|n| n.to_string()).collect::<Vec<_>>(), &f.temp(out))).0;
    let e = prepare(&[], "dropped").unwrap_err();
    assert!(e.text("rule") == Some("recipe") && e.text("attributes") == Some("crate_edition,crate_env,crate_features"), "{e}");
    assert!(e.message.contains("crate_features: the author gives none here, and the recipe has `crate-features = [\"simd\"]`: take that out. If the can is right as the recipe has it, say so by name"), "{e}");
    assert_eq!(prepare(&["crate_features", "crate_edition", "crate_env"], "kept").unwrap().not_taken.len(), 3);
}

// A build file is a stranger's, and in no can: whatever it is, it is only said that rack could not read it.
#[test]
fn a_build_file_that_cannot_be_read_stops_no_recipe() {
    let f = Fixture::new();
    let (clone, recipe) = authors(&f);
    let (dir, file) = (clone.join("lib"), clone.join("lib/BUILD.bazel"));
    let prepare = || with(&f, "", |e| can_prepare_by_recipe(e, &dir, &recipe, &[], &f.temp("prepared")).unwrap()).0.not_taken;
    says(&clone, "    deps = [)\n");
    let found = prepare();
    assert!(found.len() == 1 && found[0].name.is_none() && found[0].why.starts_with("rack could not read this file, since in line 5 `)` closes nothing"), "{found:?}");
    std::fs::write(&file, vec![b'#'; rack_publish::MAX_FILE_BYTES + 1]).unwrap();
    git(&clone, &["commit", "-qam", "large"]);
    assert!(prepare()[0].why.contains("since it has 4194305 bytes"));
    std::fs::remove_file(&file).unwrap();
    std::os::unix::fs::symlink("../NOTICE", &file).unwrap();
    git(&clone, &["commit", "-qam", "a link"]);
    assert!(prepare()[0].why.contains("since it is a link"));
    // Bazel takes BUILD where there is no BUILD.bazel.
    git(&clone, &["rm", "-q", "lib/BUILD.bazel"]);
    std::fs::write(clone.join("lib/BUILD"), "rattle_library(name = \"wire\", proved = False)\n").unwrap();
    git(&clone, &["add", "-A"]);
    git(&clone, &["commit", "-qm", "the other name"]);
    let found = prepare();
    assert!(found.len() == 1 && found[0].told().starts_with("BUILD:1: proved = False"), "{found:?}");
}

// A lock does not replace a file that somebody wrote, and says what would go with it; told to, it does, and says the same.
#[test]
fn a_lock_tells_what_goes_with_a_build_file_that_was_edited_by_hand() {
    let f = Fixture::new();
    let dir = library(&f, PLAIN);
    let build = dir.join("BUILD.bazel");
    let own = std::fs::read_to_string(&build).unwrap();
    std::fs::write(&build, own.replace("    const_eval = True,\n)", "    const_eval = True,\n    processor = \"x86-64-v3\",\n    sliced = True,\n)")).unwrap();
    let lock = |regenerate| with(&f, "", |e| lock(e, &dir, &LockOptions { regenerate, update: vec![], offline: false })).0;
    let e = lock(false).unwrap_err();
    assert_eq!((e.code, e.text("files"), e.text("attributes")), (Code::InvalidManifest, Some("BUILD.bazel"), Some("processor,sliced")));
    let (first, rest) = e.message.split_once('\n').unwrap();
    assert_eq!(first, "BUILD.bazel was edited by hand: review the change, then run `rack lock --regenerate`, which keeps a copy and says where. What it says and rack does not take over:");
    let lines: Vec<&str> = rest.lines().collect();
    assert!(lines.len() == 2 && lines[0].contains(": processor = \"x86-64-v3\": it changes which code runs") && lines[1].contains(": sliced = True: rack chooses this itself"), "{rest}");
    assert!(std::fs::read_to_string(&build).unwrap().contains("sliced"));
    let locked = lock(true).unwrap();
    assert_eq!(locked.not_taken.iter().filter_map(|n| n.name.as_deref()).collect::<Vec<_>>(), ["processor", "sliced"]);
    assert_eq!(std::fs::read_to_string(&build).unwrap(), own);
    let said = f.said();
    assert!(lines.iter().all(|line| said.contains(&format!("not taken over: {}", line.trim()))), "{said}");
    assert_eq!(lock(false).unwrap().not_taken, []);
}
