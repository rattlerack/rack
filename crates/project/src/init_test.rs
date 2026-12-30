//! rack's tests of rack init.

use std::collections::BTreeMap;
use std::fs;
use std::os::unix::fs::{PermissionsExt, symlink};
use std::path::Path;

use rack_failure::Code;

use super::*;
use crate::generate_test::{manifest, test_toolchain};
use crate::race_test::temp_dir;

/// Every entry under `root`, by slash path (folders with a trailing slash), with its mode and,
/// for a file, its bytes.
pub(crate) fn tree(root: &Path) -> BTreeMap<String, String> {
    fn walk(root: &Path, dir: &Path, out: &mut BTreeMap<String, String>) {
        for e in fs::read_dir(dir).unwrap() {
            let e = e.unwrap();
            let path = e.path();
            let rel = path.strip_prefix(root).unwrap().to_string_lossy().into_owned();
            let info = fs::symlink_metadata(&path).unwrap();
            let mode = format!("{:o}", info.permissions().mode() & 0o777);
            if info.is_dir() {
                out.insert(format!("{rel}/"), mode);
                walk(root, &path, out);
            } else if info.is_file() {
                out.insert(rel, format!("{mode} {}", String::from_utf8_lossy(&fs::read(&path).unwrap())));
            } else {
                out.insert(rel, "not a regular file".into());
            }
        }
    }
    let mut out = BTreeMap::new();
    walk(root, root, &mut out);
    out
}

#[test]
fn init_makes_bin_and_lib_projects() {
    let cases: [(&str, &str, &[&str]); 2] = [
        ("demo", "bin", &[".gitignore", "BUILD.bazel", "MODULE.bazel", "README.md", "proofs/Lib.antt", "rack.toml", "specs/Lib.antt", "src/main.rt"]),
        ("example", "lib", &[".gitignore", "BUILD.bazel", "LICENSE", "MODULE.bazel", "README.md", "proofs/Lib.antt", "rack.toml", "specs/Allows.antt", "specs/Lib.antt", "src/lib.rt"]),
    ];
    for (name, kind, want_files) in cases {
        let parent = temp_dir("init");
        let res = init(&parent, name, kind, &test_toolchain()).unwrap();
        assert_eq!(res, InitResult { path: parent.join(name), name: name.into(), toolchain: "0.1.0".into(), skills: vec![] }, "{kind}");
        let files: Vec<String> = tree(&res.path).into_keys().filter(|p| !p.ends_with('/')).collect();
        assert_eq!(files, want_files, "{kind}: files");
        let mut want = manifest(name, kind, "0.1.0", "0.1.0", &[]);
        want.const_eval = true;
        if kind == "lib" {
            want.description = Some("Describe example here, in 1 to 256 characters".into());
            want.homepage = Some("https://example.test/example".into());
            want.license = Some("Apache-2.0".into());
        }
        assert_eq!(read_manifest(&res.path).unwrap(), want, "{kind}: rack.toml");
        for (file, data) in [(MODULE_FILE, generate_module(&want, &test_toolchain()).unwrap()), (BUILD_FILE, generate_build(&want, crate::Shown { tests: true, ..crate::Shown::default() }).unwrap())] {
            let on_disk = fs::read(res.path.join(file)).unwrap();
            assert_eq!(classify_generated(Some(&on_disk), &data), GeneratedState::Current, "{kind}: {file} is not the generated file");
        }
        for f in want_files {
            assert!(!String::from_utf8_lossy(&fs::read(res.path.join(f)).unwrap()).contains("{{"), "{kind}: {f} keeps a placeholder");
        }
        assert!(!res.path.join(LOCK_FILE).exists(), "{kind}: init made a lock");
        let left: Vec<_> = fs::read_dir(&parent).unwrap().filter(|e| e.as_ref().unwrap().file_name().to_string_lossy().starts_with(TEMP_PREFIX)).collect();
        assert!(left.is_empty(), "{kind}: left {left:?}");
        remove_tree(&parent).unwrap();
    }
}

// The same name, kind and toolchain give the same project, byte for byte and mode for mode, wherever
// it is made.
#[test]
fn init_is_deterministic() {
    let (pa, pb) = (temp_dir("det-a"), temp_dir("det-b"));
    let a = init(&pa, "demo", "bin", &test_toolchain()).unwrap();
    let b = init(&pb, "demo", "bin", &test_toolchain()).unwrap();
    assert_eq!(tree(&a.path), tree(&b.path));
    remove_tree(&pa).unwrap();
    remove_tree(&pb).unwrap();
}

#[test]
fn init_overwrites_nothing() {
    type Prepare = (&'static str, fn(&Path));
    let prepares: [Prepare; 3] = [
        ("a file", |p| fs::write(p, "mine").unwrap()),
        ("an empty folder", |p| fs::create_dir(p).unwrap()),
        ("a link", |p| symlink("/nonexistent", p).unwrap()),
    ];
    for (name, prepare) in prepares {
        let parent = temp_dir("overwrite");
        prepare(&parent.join("demo"));
        let before = tree(&parent);
        let err = init(&parent, "demo", "bin", &test_toolchain()).expect_err(name);
        assert!(err.code == Code::InvalidArgument && err.to_string().contains("already exists"), "{name}: {err}");
        assert_eq!(tree(&parent), before, "{name}: the parent changed");
        remove_tree(&parent).unwrap();
    }
}

// The race that the check before the rename cannot close: the folder appears while the project
// is assembled. renameat2 refuses it.
#[test]
fn rename_no_replace_refuses_an_empty_folder() {
    let parent = temp_dir("rename");
    let (from, to) = (parent.join("from"), parent.join("to"));
    fs::create_dir(&from).unwrap();
    fs::create_dir(&to).unwrap();
    assert!(rename_no_replace(&from, &to).is_err(), "renamed over an existing folder");
    assert!(from.exists());
    remove_tree(&parent).unwrap();
}

#[test]
fn init_rejects_invalid_input() {
    let long = "a".repeat(49);
    let cases = [
        ("Demo", "bin"),
        ("1demo", "bin"),
        ("de-mo", "bin"),
        ("", "bin"),
        ("rattle", "lib"),
        ("../demo", "bin"),
        ("demo/x", "bin"),
        (long.as_str(), "bin"),
        (".demo", "bin"),
        ("demo", "tool"),
        ("demo", ""),
        ("demo", "Bin"),
    ];
    for (name, kind) in cases {
        let parent = temp_dir("invalid");
        let err = init(&parent, name, kind, &test_toolchain()).expect_err(name);
        assert_eq!(err.code, Code::InvalidArgument, "{name:?} --kind {kind:?}: {err}");
        assert_eq!(fs::read_dir(&parent).unwrap().count(), 0, "{name:?} --kind {kind:?} left entries");
        remove_tree(&parent).unwrap();
    }
    let parent = temp_dir("long");
    init(&parent, &"a".repeat(48), "bin", &test_toolchain()).expect("a 48-character name");
    remove_tree(&parent).unwrap();
}

/// TEMPLATES holds exactly the files of templates/, with their bytes.
#[test]
fn templates_are_the_repository_templates() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../templates");
    let on_disk: BTreeMap<String, Vec<u8>> = {
        fn walk(root: &Path, dir: &Path, out: &mut BTreeMap<String, Vec<u8>>) {
            for e in fs::read_dir(dir).unwrap() {
                let path = e.unwrap().path();
                if path.is_dir() {
                    walk(root, &path, out);
                } else {
                    out.insert(path.strip_prefix(root).unwrap().to_string_lossy().into_owned(), fs::read(&path).unwrap());
                }
            }
        }
        let mut out = BTreeMap::new();
        walk(&root, &root, &mut out);
        out
    };
    let embedded: BTreeMap<String, Vec<u8>> = TEMPLATES.iter().map(|(p, d)| (p.to_string(), d.to_vec())).collect();
    assert_eq!(embedded, on_disk);
}
