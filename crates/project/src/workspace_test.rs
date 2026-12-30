use std::collections::BTreeMap;
use std::fs;
use std::path::PathBuf;
use std::time::Duration;

use rack_failure::Code;
use rack_schema::Manifest;

use super::*;
use crate::{crash, BUILD_FILE, LOCK_FILE, MODULE_FILE, generate_root_module, race_test::{homes, open, temp_dir as make_test_dir, wait}, remove_tree};

/// rack init of a library below the workspace at `top`, in `parent`.
fn init_below(top: &Path, parent: &str, name: &str) -> Result<()> {
    // What rack makes for the workspace goes to another folder than the test's.
    let kept = make_test_dir("homes");
    let made = init_member(top, &top.join(parent), name, "lib", &crate::generate_test::test_toolchain(), None, &homes(&kept), wait(Duration::from_secs(1)));
    remove_tree(&kept).unwrap();
    made.map(drop)
}

/// Every file and folder below `dir`, with each file's content.
fn tree(dir: &Path) -> BTreeMap<PathBuf, Option<Vec<u8>>> {
    let mut out = BTreeMap::new();
    for e in fs::read_dir(dir).unwrap().flatten() {
        if e.path().is_dir() {
            out.extend(tree(&e.path()));
            out.insert(e.path(), None);
        } else {
            out.insert(e.path(), Some(fs::read(e.path()).unwrap()));
        }
    }
    out
}

#[test]
fn a_new_member_is_listed_last() {
    let top = workspace("add", &[("crates/a", "a", "lib", "1.0.0", &[])]);
    assert_eq!(workspace_above(&top.join("crates")).unwrap(), Some(top.clone()));
    init_below(&top, "crates", "b").unwrap();
    assert_eq!(read(&top).unwrap().order, ["a", "b"]);
    assert_eq!(fs::read_to_string(top.join(WORKSPACE_FILE)).unwrap(), "schema = 1\nmembers = [\n    \"crates/a\",\n    \"crates/b\",\n]\n");
    remove_tree(&top).unwrap();

    // The first member of a workspace that lists none yet, at its top.
    let top = workspace("first", &[]);
    init_below(&top, ".", "b").unwrap();
    assert_eq!(read(&top).unwrap().members[0].folder, "b");
    remove_tree(&top).unwrap();
}

// The new member is decided on with the others before anything is made: one in another's sources
// would have every command refuse the whole workspace.
#[test]
fn a_new_member_that_makes_no_workspace_is_refused_with_nothing_made() {
    let top = workspace("init-inside", &[("a", "a", "lib", "1.0.0", &[]), ("b", "b", "lib", "1.0.0", &[])]);
    for folder in ["src/deep", "specs", "proofs", "lemmas"] {
        fs::create_dir_all(top.join("a").join(folder)).unwrap();
    }
    fs::create_dir_all(top.join("other")).unwrap();
    let before = tree(&top);
    for (parent, name, mention) in [
        ("a/src", "c", "a/src/c lies in the sources of a,"),
        ("a/src/deep", "c", "a/src/deep/c lies in the sources of a,"),
        ("a/specs", "c", "a/specs/c lies in the sources of a,"),
        ("a/proofs", "c", "a/proofs/c lies in the sources of a,"),
        ("a/lemmas", "c", "a/lemmas/c lies in the sources of a,"),
        ("other", "b", "b and other/b are both named b"),
    ] {
        let e = init_below(&top, parent, name).expect_err(parent);
        assert!(e.code == Code::InvalidManifest && e.to_string().contains(mention), "{parent}: {e}");
        assert!(tree(&top) == before, "{parent}: a refused init changed the workspace");
    }
    // A name that is none is refused as one, before it is taken for a folder's.
    for name in ["../c", "/c", "a/src/c", "C"] {
        let e = init_below(&top, "other", name).unwrap_err();
        assert!(e.code == Code::InvalidArgument && e.to_string().contains("not a valid project name"), "{name}: {e}");
        assert!(tree(&top) == before, "{name}: a refused init changed the workspace");
    }
    assert_eq!(read(&top).unwrap().order, ["a", "b"]);
    remove_tree(&top).unwrap();
}

// So is a folder that the list cannot take.
#[test]
fn a_new_member_the_list_cannot_take_is_refused_with_nothing_made() {
    let top = workspace("init-list", &[("a", "a", "lib", "1.0.0", &[])]);
    fs::create_dir_all(top.join("odd[1]")).unwrap();
    let before = tree(&top);
    for _ in 0..2 {
        let e = init_below(&top, "odd[1]", "c").unwrap_err();
        assert!(e.code == Code::InvalidManifest && e.to_string().contains("with no pattern"), "{e}");
        assert!(tree(&top) == before, "a refused init changed the workspace");
    }
    remove_tree(&top).unwrap();

    let names: Vec<String> = (0..rack_schema::MAX_MEMBERS).map(|i| format!("m{i}")).collect();
    let full: Vec<_> = names.iter().map(|n| (n.as_str(), n.as_str(), "lib", "1.0.0", &[][..])).collect();
    let top = workspace("init-full", &full);
    let before = tree(&top);
    let e = init_below(&top, ".", "one_more").unwrap_err();
    assert!(e.code == Code::InvalidManifest && e.to_string().contains("257 members, more than 256"), "{e}");
    assert!(tree(&top) == before, "a refused init changed the workspace");
    remove_tree(&top).unwrap();
}

/// A folder with a workspace of these members, each a folder, a name, a kind, a version and the
/// names of its dependencies at 1.0.0.
fn workspace(name: &str, members: &[(&str, &str, &str, &str, &[&str])]) -> PathBuf {
    let top = make_test_dir(name);
    let mut list = String::from("schema = 1\nmembers = [\n");
    for (folder, name, kind, version, deps) in members {
        let mut m = Manifest::new(name, kind, version, "0.1.0");
        m.dependencies = deps.iter().map(|d| (d.to_string(), "1.0.0".to_string())).collect();
        fs::create_dir_all(top.join(folder)).unwrap();
        fs::write(top.join(folder).join(MANIFEST_FILE), m.text()).unwrap();
        list.push_str(&format!("    {folder:?},\n"));
    }
    fs::write(top.join(WORKSPACE_FILE), list + "]\n").unwrap();
    top
}

fn read(top: &Path) -> Result<Workspace> {
    locate(top)?.read()
}

#[test]
fn members_are_found_from_the_top_and_from_their_folders() {
    let top = workspace(
        "found",
        &[
            ("crates/js", "flint_js", "lib", "1.0.0", &["flint_js_lexer", "hexbite"]),
            ("crates/js/lexer", "flint_js_lexer", "lib", "1.2.0", &[]),
            ("crates/worker", "flint_worker", "bin", "1.0.0", &["flint_js"]),
        ],
    );
    assert_eq!(locate(&top).unwrap(), Place { top: top.clone(), listed: true, here: None });
    let lexer = locate(&top.join("crates/js/lexer")).unwrap();
    assert_eq!(lexer, Place { top: top.clone(), listed: true, here: Some("crates/js/lexer".into()) });
    let w = lexer.read().unwrap();
    assert_eq!(w.order, ["flint_js_lexer", "flint_js", "flint_worker"]);
    let closure = |name: &str| w.closure(&[name.to_string()]).iter().map(|m| m.folder.clone()).collect::<Vec<_>>();
    assert_eq!(closure("flint_js"), ["crates/js/lexer", "crates/js"]);
    assert_eq!(closure("flint_js_lexer"), ["crates/js/lexer"]);

    // A folder that is no project, and a project the workspace does not list.
    assert_eq!(locate(&top.join("crates")).unwrap_err().code, Code::InvalidArgument);
    fs::create_dir_all(top.join("crates/new")).unwrap();
    fs::write(top.join("crates/new").join(MANIFEST_FILE), Manifest::new("new", "lib", "0.1.0", "0.1.0").text()).unwrap();
    let e = locate(&top.join("crates/new")).unwrap_err();
    assert!(e.code == Code::InvalidManifest && e.to_string().contains("add \"crates/new\" to its members"), "{e}");

    // In no workspace, a project is the one member of its own.
    let alone = make_test_dir("alone");
    fs::write(alone.join(MANIFEST_FILE), Manifest::new("one", "lib", "0.1.0", "0.1.0").text()).unwrap();
    let place = locate(&alone).unwrap();
    assert_eq!(place, Place { top: alone.clone(), listed: false, here: Some(".".into()) });
    assert_eq!(place.read().unwrap().order, ["one"]);
    for dir in [top, alone] {
        remove_tree(&dir).unwrap();
    }
}

#[test]
fn what_is_no_workspace_is_refused_by_name() {
    type Members<'a> = &'a [(&'a str, &'a str, &'a str, &'a str, &'a [&'a str])];
    let cases: [(&str, Members, &str); 8] = [
        ("empty", &[], "lists no member"),
        ("twice", &[("a", "a", "lib", "1.0.0", &[]), ("a", "a", "lib", "1.0.0", &[])], "lists a twice"),
        ("name", &[("a", "wire", "lib", "1.0.0", &[]), ("old/a", "wire", "lib", "1.0.0", &[])], "a and old/a are both named wire"),
        ("inside", &[("a", "a", "lib", "1.0.0", &[]), ("a/src/b", "b", "lib", "1.0.0", &[])], "a/src/b lies in the sources of a,"),
        ("root", &[(".", "a", "lib", "1.0.0", &[]), ("proofs", "b", "lib", "1.0.0", &[])], "proofs lies in the sources of ."),
        ("program", &[("a", "a", "bin", "1.0.0", &[]), ("b", "b", "lib", "1.0.0", &["a"])], "b depends on a, which is a program"),
        ("version", &[("a", "a", "lib", "0.9.0", &[]), ("b", "b", "lib", "1.0.0", &["a"])], "b asks for a 1.0.0, and a is 0.9.0"),
        (
            "cycle",
            &[("top", "top", "lib", "1.0.0", &["a"]), ("a", "a", "lib", "1.0.0", &["b", "hexbite"]), ("b", "b", "lib", "1.0.0", &["c"]), ("c", "c", "lib", "1.0.0", &["a"])],
            "in a cycle: a → b → c → a",
        ),
    ];
    for (name, members, mention) in cases {
        let top = workspace(name, members);
        let e = read(&top).unwrap_err();
        assert!(e.code == Code::InvalidManifest && e.to_string().contains(mention), "{name}: {e}");
        remove_tree(&top).unwrap();
    }

    let top = workspace("toolchain", &[("a", "a", "lib", "1.0.0", &[]), ("b", "b", "lib", "1.0.0", &[])]);
    fs::write(top.join("b").join(MANIFEST_FILE), Manifest::new("b", "lib", "1.0.0", "0.2.0").text()).unwrap();
    let e = read(&top).unwrap_err().to_string();
    assert!(e.contains("a (a) selects toolchain 0.1.0, and b (b) toolchain 0.2.0"), "{e}");
    fs::remove_file(top.join("b").join(MANIFEST_FILE)).unwrap();
    assert!(read(&top).unwrap_err().to_string().contains("lists b, which has no rack.toml"));
    remove_tree(&top.join("b")).unwrap();
    std::os::unix::fs::symlink("a", top.join("b")).unwrap();
    assert!(read(&top).unwrap_err().to_string().contains("is a link"));
    remove_tree(&top).unwrap();
}

#[test]
fn a_transaction_writes_the_files_of_every_member() {
    let top = workspace("txn", &[("crates/a", "a", "lib", "1.0.0", &[]), ("b", "b", "lib", "1.0.0", &[])]);
    let p = open(&top).unwrap();
    let names = [LOCK_FILE.to_string(), member_path("crates/a", MODULE_FILE), member_path("b", BUILD_FILE)];
    let files: BTreeMap<String, Vec<u8>> = names.iter().map(|n| (n.clone(), n.clone().into_bytes())).collect();
    p.commit(&files).unwrap();
    for n in &names {
        assert_eq!(fs::read(top.join(n)).unwrap(), n.as_bytes());
    }
    assert!(!top.join(".rack/txn").exists(), "the transaction is not cleared");
    for bad in ["crates/a/rack.lock", "../b/BUILD.bazel", "crates/a/src/lib.rt", "/etc/rack.toml", "b/rack-workspace.toml"] {
        assert_eq!(p.commit(&BTreeMap::from([(bad.to_string(), vec![])])).unwrap_err().code, Code::Internal, "{bad}");
    }
    p.close().unwrap();
    remove_tree(&top).unwrap();
}

#[test]
fn the_root_module_reads_each_member_from_its_folder() {
    let top = workspace("module", &[("crates/z", "a", "lib", "1.0.0", &[]), ("crates/a", "b", "lib", "1.0.0", &["a"])]);
    let w = read(&top).unwrap();
    let text = String::from_utf8(generate_root_module(&w, &crate::generate_test::test_toolchain(), &|m| format!("members/{}", m.manifest.name))).unwrap();
    let want = "\nbazel_dep(name = \"can.a\", version = \"1.0.0\", repo_name = \"a\")\nlocal_path_override(module_name = \"can.a\", path = \"members/a\")\n\nbazel_dep(name = \"can.b\", version = \"1.0.0\", repo_name = \"b\")\nlocal_path_override(module_name = \"can.b\", path = \"members/b\")\n";
    assert!(text.ends_with(want) && text.contains("path = \".rack/toolchain/rattle\""), "{text}");
    remove_tree(&top).unwrap();
}

/// Commits new files for three members and the top over old ones, telling `listener` each step.
fn commit_over(top: &Path, listener: impl FnMut(crash::Event) + 'static) -> Vec<String> {
    let names = [LOCK_FILE.to_string(), member_path("crates/a", MODULE_FILE), member_path("crates/deep/c", MODULE_FILE), member_path("b", BUILD_FILE)];
    for n in &names {
        fs::write(top.join(n), "old").unwrap();
    }
    let p = open(top).unwrap();
    crash::listen(Some(Box::new(listener)));
    let done = p.commit(&names.iter().map(|n| (n.clone(), b"new".to_vec())).collect());
    crash::listen(None);
    done.unwrap();
    p.close().unwrap();
    names.to_vec()
}

fn copy(from: &Path, to: &Path) {
    fs::create_dir_all(to).unwrap();
    fs::set_permissions(to, fs::metadata(from).unwrap().permissions()).unwrap();
    for e in fs::read_dir(from).unwrap().flatten() {
        let to = to.join(e.file_name());
        if e.path().is_dir() { copy(&e.path(), &to) } else { fs::copy(e.path(), to).map(drop).unwrap() }
    }
}

// Whenever a transaction is cut off, the next operation finds every file old or every file new,
// and leaves nothing of the transaction behind.
#[test]
fn a_crash_at_any_step_leaves_all_old_or_all_new() {
    let top = workspace("crash", &[("crates/a", "a", "lib", "1.0.0", &[]), ("b", "b", "lib", "1.0.0", &[]), ("crates/deep/c", "c", "lib", "1.0.0", &[])]);
    let copies = make_test_dir("crash-copies");
    let steps = std::rc::Rc::new(std::cell::Cell::new(0));
    let names = commit_over(&top, {
        let (top, copies, steps) = (top.clone(), copies.clone(), steps.clone());
        move |event| {
            if matches!(event, crash::Event::Changed) {
                copy(&top, &copies.join(steps.get().to_string()));
                steps.set(steps.get() + 1);
            }
        }
    });
    let mut seen = std::collections::BTreeSet::new();
    for step in 0..steps.get() {
        let cut = copies.join(step.to_string());
        open(&cut).unwrap_or_else(|e| panic!("cut off after step {step}: {e}")).close().unwrap();
        let found: std::collections::BTreeSet<String> = names.iter().map(|n| fs::read_to_string(cut.join(n)).unwrap()).collect();
        assert_eq!(found.len(), 1, "cut off after step {step}: some files are old and some new");
        seen.extend(found);
        let left: Vec<_> = fs::read_dir(cut.join(".rack")).unwrap().flatten().map(|e| e.file_name()).filter(|n| n != "project.lock").collect();
        assert!(left.is_empty(), "cut off after step {step}: {left:?} is left");
        for folder in ["", "crates/a", "crates/deep/c", "b"] {
            let beside: Vec<_> = fs::read_dir(cut.join(folder)).unwrap().flatten().map(|e| e.file_name()).filter(|n| n.to_string_lossy().starts_with(".rack-tmp-")).collect();
            assert!(beside.is_empty(), "cut off after step {step}: {beside:?} is left in {folder:?}");
        }
    }
    assert!(steps.get() >= 10 && seen.len() == 2, "{} steps, {seen:?}", steps.get());
    for dir in [top, copies] {
        remove_tree(&dir).unwrap();
    }
}

// The commit is the rename of the staged files' folder: a power cut after it must find in that
// folder all that it held, so each folder in it is on disk before.
#[test]
fn every_staged_folder_is_on_disk_before_the_commit() {
    let top = workspace("power", &[("crates/a", "a", "lib", "1.0.0", &[]), ("b", "b", "lib", "1.0.0", &[]), ("crates/deep/c", "c", "lib", "1.0.0", &[])]);
    let synced = std::rc::Rc::new(std::cell::RefCell::new(None::<Vec<PathBuf>>));
    commit_over(&top, {
        let (txn, synced, mut so_far) = (top.join(".rack/txn"), synced.clone(), Vec::new());
        move |event| match event {
            crash::Event::Synced(dir) => so_far.push(dir.to_path_buf()),
            crash::Event::Changed if txn.exists() && synced.borrow().is_none() => *synced.borrow_mut() = Some(so_far.clone()),
            crash::Event::Changed => {}
        }
    });
    let synced = synced.borrow().clone().expect("the commit was seen");
    let staging = synced.last().expect("the staging folder is synced last").clone();
    let at = |folder: &str| synced.iter().position(|d| *d == staging.join(folder)).unwrap_or_else(|| panic!("{folder} was not on disk: {synced:?}"));
    assert!(at("crates/deep/c") < at("crates/deep") && at("crates/deep") < at("crates") && at("crates/a") < at("crates"), "a folder came before those in it: {synced:?}");
    at("b");
    remove_tree(&top).unwrap();
}

// A program that belongs to another is a member of its workspace, at exactly the version that is asked for, and no more than its
// executable.
#[test]
fn the_programs_of_a_program_are_members_at_their_very_versions() {
    let top = workspace("programs", &[("app", "app", "bin", "1.0.0", &[]), ("helper", "helper", "bin", "0.2.0", &[]), ("words", "words", "lib", "0.2.0", &[])]);
    let app = top.join("app").join(MANIFEST_FILE);
    let plain = fs::read_to_string(&app).unwrap();
    let with = |name: &str, version: &str| format!("{plain}\n[programs]\n{name} = \"={version}\"\n\n[files]\napp = \"program:app\"\nhelper = \"program:{name}\"\n");
    fs::write(&app, with("helper", "0.2.0")).unwrap();
    assert_eq!(read(&top).unwrap().by_name("app").unwrap().manifest.several.programs["helper"], "0.2.0");
    for (name, version, says) in [("helper", "0.1.0", "helper is 0.2.0, and 0.1.0 is asked for, exactly"), ("words", "0.2.0", "words is a library"), ("other", "0.2.0", "the workspace has no member other")] {
        fs::write(&app, with(name, version)).unwrap();
        let e = read(&top).unwrap_err();
        assert!(e.code == Code::InvalidManifest && e.to_string().contains(says), "{e}");
    }
    fs::write(&app, with("helper", "0.2.0")).unwrap();
    let helper = top.join("helper").join(MANIFEST_FILE);
    let own = fs::read_to_string(&helper).unwrap();
    fs::write(&helper, format!("{own}\n[files]\nhelper = \"program:helper\"\n")).unwrap();
    assert!(read(&top).unwrap_err().to_string().contains("helper is made of several files itself"));
    remove_tree(&top).unwrap();
}
