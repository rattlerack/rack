//! Cans: their archive, their policy, and reading a project's can tree.

use std::io::Read;
use std::os::unix::fs::PermissionsExt;
use std::path::Path;

use rack_registrytest::Home;
use rack_schema::{Manifest, Time};

use crate::fixture_test::*;
use crate::*;

/// Writes a tree as a project folder, with what a project has besides its can, each file
/// with the given mode and time.
fn write_project(dir: &Path, tree: &Tree, mode: u32, mtime: Time) {
    for f in &tree.files {
        let p = dir.join(&f.path);
        write_file(&p, &f.data);
        std::fs::set_permissions(&p, std::fs::Permissions::from_mode(mode)).unwrap();
        let t = std::time::UNIX_EPOCH + std::time::Duration::from_secs(mtime.unix() as u64);
        std::fs::File::options().write(true).open(&p).unwrap().set_modified(t).unwrap();
    }
    write_file(&dir.join(rack_project::LOCK_FILE), br#"{"schema":1}"#);
    write_file(&dir.join(".gitignore"), b".rack/\n");
    write_file(&dir.join(".rack/out/build.log"), b"local state");
    write_file(&dir.join(".git/HEAD"), b"ref: refs/heads/main\n");
}

// The same reviewed source gives the same archive bytes and SHA-256 (F13, T07), wherever the
// project lies, whatever its files' modes and times, and whatever local state it has.
#[test]
fn test_prepare_is_deterministic() {
    let home = Home::new("prepare");
    let toolchain = new_toolchain("0.1.0");
    let tree = lib_tree(&toolchain.manifest, "hexbite", "1.0.0", &[]);
    let source = Source { repository: "https://github.com/alice/tools".into(), folder: "cans/hexbite".into(), commit: "a".repeat(40), pushed: true, recipe: None, foreign: vec![], libraries: Default::default(), left_out: vec![] };
    let mut results = Vec::new();
    let mut versions = Vec::new();
    for (i, (mode, mtime)) in [(0o644, T0), (0o600, T0.add(1000 * 3600))].into_iter().enumerate() {
        let dir = home.path().join("place").join(format!("{}", (b'a' + i as u8) as char)).join("hexbite");
        write_project(&dir, &tree, mode, mtime);
        let read = read_project(&dir, &[]).unwrap();
        let res = prepare(&read, &toolchain.manifest, Some(&source), &home.path().join(format!("out-{i}"))).unwrap();
        let (file, text) = res.version.clone().unwrap();
        assert_eq!(std::fs::read_to_string(file).unwrap(), text);
        versions.push(text);
        results.push(res);
    }
    let a = std::fs::read(&results[0].archive_path).unwrap();
    let b = std::fs::read(&results[1].archive_path).unwrap();
    assert!(a == b && results[0].sha256 == results[1].sha256 && rack_project::sha256(&a) == results[0].sha256, "two prepares of the same source differ");
    assert!(versions[0] == versions[1], "two prepares wrote different tables for the index");
    assert_eq!(results[0].archive_path.file_name().unwrap().to_string_lossy(), archive_name("hexbite", "1.0.0", &results[0].sha256));
    let entry = format!("schema = 1\nowner = \"alice\"\nowner-id = 1\n\n{}", versions[0]);
    let entry = rack_schema::Entry::parse("hexbite", entry.as_bytes()).unwrap();
    let v = entry.version("1.0.0").unwrap();
    assert_eq!((&v.sha256, &v.repository, &v.folder, &v.commit), (&results[0].sha256, &source.repository, &source.folder, &source.commit));
    // Outside a GitHub repository there is nothing for the index to name.
    let res = prepare(&tree, &toolchain.manifest, None, &home.path().join("out-none")).unwrap();
    assert!(res.version.is_none() && res.sha256 == results[0].sha256 && !home.path().join("out-none").join(VERSION_FILE).exists());
}

// The archive is the canonical one of section 8.4.
#[test]
fn test_pack_is_canonical() {
    let toolchain = new_toolchain("0.1.0");
    let tree = lib_tree(&toolchain.manifest, "hexbite", "1.0.0", &[]).set("src/codec/table.rt", b"// table\n");
    let archive = pack("hexbite", "1.0.0", &tree).unwrap();
    let gz = flate2::read::GzDecoder::new(archive.as_slice());
    let header = gz.header().expect("a gzip header").clone();
    assert!(header.mtime() == 0 && header.filename().is_none(), "gzip header has time {} and name {:?}", header.mtime(), header.filename());
    let mut tr = tar::Archive::new(gz);
    let mut names = Vec::new();
    for entry in tr.entries().unwrap() {
        let mut entry = entry.unwrap();
        let h = entry.header().clone();
        let name = String::from_utf8(entry.path_bytes().to_vec()).unwrap();
        let want_mode = match h.entry_type() {
            tar::EntryType::Directory => 0o755,
            tar::EntryType::Regular => 0o644,
            t => panic!("{name} has type {t:?}"),
        };
        assert!(
            h.mode().unwrap() == want_mode
                && h.uid().unwrap() == 0
                && h.gid().unwrap() == 0
                && h.username().unwrap() == Some("")
                && h.groupname().unwrap() == Some("")
                && h.mtime().unwrap() == 0,
            "{name}: {h:?}"
        );
        assert!(name.starts_with("hexbite-1.0.0/"), "{name} is outside the root");
        let mut body = Vec::new();
        entry.read_to_end(&mut body).unwrap();
        names.push(name);
    }
    for w in names.windows(2) {
        assert!(w[0] < w[1], "entries out of order: {} before {}", w[0], w[1]);
    }
    assert_eq!(names[0], "hexbite-1.0.0/");
    assert!(names.contains(&"hexbite-1.0.0/src/codec/".to_string()), "no folder entry for src/codec: {names:?}");
}

// A path longer than a tar header holds goes in a PAX record, as Go's archive/tar writes it,
// and reads back whole.
#[test]
fn test_pack_long_paths() {
    let toolchain = new_toolchain("0.1.0");
    let long = format!("src/{}/{}.rt", "d".repeat(90), "f".repeat(100));
    let tree = lib_tree(&toolchain.manifest, "hexbite", "1.0.0", &[]).set(&long, b"// long\n");
    let archive = pack("hexbite", "1.0.0", &tree).unwrap();
    let mut tr = tar::Archive::new(flate2::read::GzDecoder::new(archive.as_slice()));
    let names: Vec<String> = tr.entries().unwrap().map(|e| e.unwrap().path().unwrap().to_string_lossy().into_owned()).collect();
    assert!(names.contains(&format!("hexbite-1.0.0/{long}")), "{names:?}");
    assert!(names.contains(&format!("hexbite-1.0.0/src/{}/", "d".repeat(90))), "{names:?}");
}

#[test]
fn test_check_can_accepts_a_library() {
    let toolchain = new_toolchain("0.1.0");
    let tree = lib_tree(&toolchain.manifest, "hexbite", "1.0.0", &[("buzztail", "1.0.0")])
        .set("src/lib.rt", b"// external, externs\nconst S: &str = r#\"an_extern\"#;\nconst C: char = 'e'; fn f<'a>() {}\n#[test]\nfn t() {}\n")
        .set(NOTICE_FILE, b"Notice\n")
        .set("lemmas/More.antt", b"-- lemmas\n");
    // The author's own layout and comments are theirs to keep.
    let manifest = [b"# Hex, both ways.\n", tree.get(rack_project::MANIFEST_FILE).unwrap(), b"\n# The end.\n"].concat();
    let tree = tree.set(rack_project::MANIFEST_FILE, &manifest);
    let can = check_can(&tree, &toolchain.manifest).unwrap();
    assert!(can.manifest.name == "hexbite" && can.metadata.license == "Apache-2.0", "{can:?}");
}

// A program is held to the same rules, with a program's root, and to one more: its command hides no other.
#[test]
fn test_check_can_takes_a_program() {
    let toolchain = new_toolchain("0.1.0");
    let good = program_tree(&toolchain.manifest, "framed");
    assert_eq!(check_can(&good, &toolchain.manifest).unwrap().manifest.kind, "bin");
    let regenerated = |t: Tree| {
        let build = rack_project::Workspace::build_of_package(&Manifest::parse(t.get(rack_project::MANIFEST_FILE).unwrap()).unwrap(), &t.held(), &Default::default(), |_| {}).unwrap();
        t.set(rack_project::BUILD_FILE, &build)
    };
    for (what, tree, rule, says) in [
        ("the name of a command", program_tree(&toolchain.manifest, "ls"), RULE_NAME, "ls is the name of a standard command"),
        ("no root", good.without("src/main.rt"), RULE_FILES, "a program has exactly one root"),
        ("a folder of src/bin with no program", good.set("src/bin/helper/more.rt", b""), RULE_FILES, "src/bin/helper is no program"),
        ("a program's folder of proofs with a file of another kind", good.set("src/bin/a/main.rt", b"fn main() {}\n").set("src/bin/a/proofs/notes.txt", b""), RULE_FILES, "src/bin/a/proofs/notes.txt is not AnTT"),
        ("two programs of one crate", good.set("src/bin/a-b.rt", b"fn main() {}\n").set("src/bin/a_b.rt", b"fn main() {}\n"), RULE_FILES, "src/bin/a-b.rt and src/bin/a_b.rt: keep one"),
        ("proofs that are no program's", good.without("src/main.rt").set("src/bin/helper.rt", b"fn main() {}\n").set("proofs/Lib.antt", b""), RULE_FILES, "move them to the folder of the program"),
        ("another program that cannot be read", regenerated(good.set("src/bin/helper.rt", b"mod gone;\nfn main() {}\n")), RULE_UNREADABLE, "src/bin/helper.rt:1: the module gone has no file"),
        ("two roots", good.set("src/main.rs", b"fn main() {}\n"), RULE_FILES, "a program has exactly one root"),
        ("a crate of Rust", good.set("src/ffi.rt", b"\nextern \"Rust\" {}\n"), RULE_FOREIGN, "src/ffi.rt:2: `extern \"Rust\"`"),
        ("no licence", good.without(LICENSE_FILE), RULE_FILES, "no LICENSE"),
        ("source that cannot be read", good.set("src/main.rt", b"mod gone;\nfn main() {}\n#[test]\nfn t() {}\n"), RULE_UNREADABLE, "the module gone has no file"),
    ] {
        let e = check_can(&tree, &toolchain.manifest).expect_err(what);
        assert!(rule_of(&e) == rule && e.to_string().contains(says), "{what}: {e}");
    }
    // Its programs may be several, with one in src/main.rt or without: BUILD.bazel has the rule of that one alone, and on record what each other is given.
    let several = regenerated(good.set("src/bin/helper.rt", b"fn main() {}\n#[test]\nfn t() {}\n").set("src/bin/on-call/main.rt", b"mod part;\nfn main() {}\n").set("src/bin/on-call/part.rt", b"").set("src/bin/on-call/specs/Allows.antt", b"").set("src/bin/on-call/proofs/deep/Lib.antt", b""));
    let build = |t: &Tree| String::from_utf8(check_can(t, &toolchain.manifest).unwrap().tree.get(rack_project::BUILD_FILE).unwrap().to_vec()).unwrap();
    assert!(build(&several).contains("name = \"framed\"") && !build(&several).contains("name = \"helper\"") && !build(&several).contains("name = \"on_call\""));
    let record = "\nPROGRAMS = {\n    \"helper\": {\n        \"deps\": [],\n        \"test_deps\": [],\n    },\n    \"on_call\": {\n";
    assert!(build(&several).contains(record), "{}", build(&several));
    // One that is not there, and one that is not on record, are not what rack writes.
    let edited = |from: &str, to: &str| {
        let text = build(&several).replace(from, to);
        let body = &text[..text.rfind("# rack-generated").unwrap()];
        several.set(rack_project::BUILD_FILE, format!("{body}# rack-generated sha256:{}\n", rack_project::sha256(body.as_bytes())).as_bytes())
    };
    for (from, to) in [("\"helper\": {", "\"other\": {"), ("    \"helper\": {\n        \"deps\": [],\n        \"test_deps\": [],\n    },\n", ""), ("\"deps\": []", "\"deps\": [\"sockets\"]")] {
        let e = check_can(&edited(from, to), &toolchain.manifest).unwrap_err();
        assert_eq!(rule_of(&e), RULE_GENERATED, "{from}: {e}");
    }
    assert!(check_can(&edited("\"deps\": []", "\"deps\": [\"alloc\", \"process\"]"), &toolchain.manifest).is_ok());
    let mut bare = several.without("src/main.rt");
    for f in several.files.iter().filter(|f| ["specs/", "proofs/", "lemmas/"].iter().any(|top| f.path.starts_with(top))) {
        bare = bare.without(&f.path);
    }
    assert_eq!(check_can(&bare, &toolchain.manifest).err().map(|e| rule_of(&e)), Some(RULE_GENERATED.to_string()), "it still has the program that is gone");
    assert!(!build(&regenerated(bare)).contains("rattle_binary"));
    // A library hides no command, and a module of its may be called main.
    check_can(&lib_tree(&toolchain.manifest, "ls", "1.0.0", &[]).set("src/main.rt", b"// a module\n"), &toolchain.manifest).unwrap();
    // Nothing calls a program's functions, so it is not asked what they may do.
    let manifest = |t: &Tree| Manifest::parse(t.get(rack_project::MANIFEST_FILE).unwrap()).unwrap();
    let library = lib_tree(&toolchain.manifest, "hexbite", "1.0.0", &[]);
    assert_eq!([&good, &library].map(|t| allowances_remark(&manifest(t), t, Reader::Author).is_some()), [false, true]);
}

// Two versions of a can with the same source have the same module file, and the archive still tells
// them apart: by its folder's name, by its rack.toml, and so by its digest.
#[test]
fn test_a_version_is_in_the_archive() {
    let toolchain = new_toolchain("0.1.0");
    let [a, b] = ["1.0.0", "1.0.1"].map(|v| lib_tree(&toolchain.manifest, "hexbite", v, &[]));
    assert_eq!(a.get(rack_project::MODULE_FILE), b.get(rack_project::MODULE_FILE));
    assert_ne!(a.get(rack_project::MANIFEST_FILE), b.get(rack_project::MANIFEST_FILE));
    assert_ne!(pack("hexbite", "1.0.0", &a).unwrap(), pack("hexbite", "1.0.1", &b).unwrap());
}

// Each kind of can the publication policy refuses, with the rule it names (section 8.4,
// T07: name, licence, arbitrary BUILD or hook, FFI or unproved rule, and the file rules).
#[test]
fn test_check_can_refuses() {
    let toolchain = new_toolchain("0.1.0");
    let good = lib_tree(&toolchain.manifest, "hexbite", "1.0.0", &[]);
    let build = good.get(rack_project::BUILD_FILE).unwrap().to_vec();
    let edited = |old: &str, new: &str| {
        let s = String::from_utf8(build.clone()).unwrap();
        assert!(s.contains(old), "generated BUILD.bazel has no {old:?}");
        s.replacen(old, new, 1).into_bytes()
    };
    let manifest = |change: &dyn Fn(&mut Manifest)| {
        let mut m = Manifest::parse(good.get(rack_project::MANIFEST_FILE).unwrap()).unwrap();
        change(&mut m);
        good.set(rack_project::MANIFEST_FILE, m.text().as_bytes())
    };
    let altered = String::from_utf8(rack_licenses::apache2().to_vec()).unwrap().replacen("perpetual", "revocable", 1);
    let cases: Vec<(&str, Tree, &str)> = vec![
        ("a reserved name", manifest(&|m| m.name = "core".into()), RULE_NAME),
        ("licence that is not rack.toml's", manifest(&|m| m.license = Some("MIT".into())), RULE_LICENSE),
        ("licence text altered", good.set(LICENSE_FILE, altered.as_bytes()), RULE_LICENSE),
        ("BUILD with an unproved module", good.set(rack_project::BUILD_FILE, &edited("    ],\n)", "    ],\n    unproved = [\"lib\"],\n)")), RULE_GENERATED),
        ("BUILD that skips proofs", good.set(rack_project::BUILD_FILE, &edited("    ],\n)", "    ],\n    proved = False,\n)")), RULE_GENERATED),
        ("BUILD with a foreign dependency", good.set(rack_project::BUILD_FILE, &edited("    ],\n)", "    ],\n    cc_deps = [],\n)")), RULE_GENERATED),
        ("BUILD with axioms", good.set(rack_project::BUILD_FILE, &edited("    ],\n)", "    ],\n    axioms = [\"Prim.Axiom.lem\"],\n)")), RULE_GENERATED),
        (
            "MODULE with an extra module",
            good.set(rack_project::MODULE_FILE, b"module(name = \"hexbite\")\nbazel_dep(name = \"rules_cc\", version = \"0.2.18\")\n"),
            RULE_GENERATED,
        ),
        ("a Starlark hook", good.set("defs.bzl", b"def hook(): pass\n"), RULE_FILES),
        ("a BUILD file below the root", good.set("src/BUILD.bazel", b"genrule()\n"), RULE_FILES),
        ("a build script", good.set("build.sh", b"#!/bin/sh\n"), RULE_FILES),
        // Its foreign code is no fault, but a BUILD.bazel that does not say so is.
        ("an extern block that BUILD hides", good.set("src/ffi.rt", b"extern \"C\" {\n    fn abort();\n}\n"), RULE_GENERATED),
        ("a build script that BUILD hides", good.set("build.rt", b"fn main() {}\n"), RULE_GENERATED),
        ("a hidden file", good.set("src/.hidden.rt", b"x\n"), RULE_FILES),
        ("a traversal path", good.set("src/../../x.rt", b"x\n"), RULE_FILES),
        ("a binary object", good.set("src/blob.rt", &[0x7f, b'E', b'L', b'F', 0, 0]), RULE_FILES),
        ("an archive inside", good.set("src/vendor.tar.gz", b"x"), RULE_FILES),
        ("names that differ only in case", good.set("src/Codec.rt", b"a\n").set("src/codec.rt", b"b\n"), RULE_FILES),
        ("a folder and file that differ only in case", good.set("src/Codec.rt", b"a\n").set("src/codec.rt/x.rt", b"b\n"), RULE_FILES),
        ("proofs that are not AnTT", good.set("proofs/run.sh", b"x\n"), RULE_FILES),
        ("a file over 4 MiB", good.set("src/big.rt", &vec![b'a'; MAX_FILE_BYTES + 1]), RULE_LIMITS),
        ("a path over 240 bytes", good.set(&format!("src/{}.rt", "a".repeat(240)), b"a\n"), RULE_LIMITS),
        ("no LICENSE", good.without(LICENSE_FILE), RULE_FILES),
        ("two library roots", good.set("src/lib.rs", b"x\n"), RULE_FILES),
        ("rack.toml with an unknown field", good.set(rack_project::MANIFEST_FILE, b"schema = 1\nproved = true\n"), RULE_MANIFEST),
        ("a program without a program's root", manifest(&|m| m.kind = "bin".into()), RULE_FILES),
        ("a library's name with no build script", manifest(&|m| m.links = Some("z".into())), RULE_MANIFEST),
        ("a file no can has", good.set("notes.txt", b"mine\n"), RULE_FILES),
    ];
    for (name, tree, rule) in cases {
        let res = check_can(&tree, &toolchain.manifest);
        assert_eq!(res.as_ref().err().map(rule_of), Some(rule.to_string()), "{name}: {:?}", res.as_ref().err().map(|e| e.to_string()));
        want_rule(res.map(|_| ()), rule);
    }
    // Each field that only publishing needs, missing: the refusal names it.
    for (field, tree) in [
        ("description", manifest(&|m| m.description = None)),
        ("homepage", manifest(&|m| m.homepage = None)),
        ("license", manifest(&|m| m.license = None)),
    ] {
        let err = check_can(&tree, &toolchain.manifest).unwrap_err();
        assert_eq!(rule_of(&err), RULE_MANIFEST, "{err}");
        assert!(err.to_string().contains(&format!("{field}: is required to publish")), "{err}");
    }
    // Another toolchain.
    want_rule(check_can(&good, &new_toolchain("0.2.0").manifest).map(|_| ()), RULE_TOOLCHAIN);
}

// A can may call C and bring a build script, with every file that the script may read, of any kind.
#[test]
fn test_check_can_takes_c_and_a_build_script() {
    let toolchain = new_toolchain("0.1.0");
    let regenerated = |t: Tree| {
        let m = Manifest::parse(t.get(rack_project::MANIFEST_FILE).unwrap()).unwrap();
        t.set(rack_project::BUILD_FILE, &rack_project::generate_build(&m, t.shows()).unwrap())
    };
    let good = regenerated(
        lib_tree(&toolchain.manifest, "hexbite", "1.0.0", &[])
            .set("src/ffi.rt", b"unsafe extern \"C\" { fn encode(); }\n")
            .set("build.rt", b"fn main() {}\n")
            .set("c/hex.c", b"void encode(void) {}\n")
            .set("c/BUILD.bazel", b"cc_library()\n")
            .set("src/table.bin", &[0, 159, 146, 150]),
    );
    let can = check_can(&good, &toolchain.manifest).unwrap();
    assert!(can.tree.shows().script && can.tree.shows().calls_foreign());
    let build = String::from_utf8(good.get(rack_project::BUILD_FILE).unwrap().to_vec()).unwrap();
    for (name, tree, rule) in [
        ("source that is no text", good.set("src/more.rt", &[0, 159]), RULE_FILES),
        ("a package among the sources", good.set("src/BUILD.bazel", b""), RULE_FILES),
        ("a hidden file", good.set("c/.config", b""), RULE_FILES),
        ("the files without the script", good.without("build.rt"), RULE_FILES),
        ("an axiom of the logic", good.set(rack_project::BUILD_FILE, build.replacen("        \"hexbite\",\n    ],\n)", "        \"hexbite\",\n        \"Prim.Axiom.lem\",\n    ],\n)", 1).as_bytes()), RULE_GENERATED),
    ] {
        assert_eq!(check_can(&tree, &toolchain.manifest).err().map(|e| rule_of(&e)), Some(rule.to_string()), "{name}");
    }
    assert!(build.contains("        \"hexbite\",\n    ],\n)"), "{build}");
}

// With a build script, the can has every file that git has or would add, but for hidden ones, other crates' and rack.lock. Without one it has
// what it always had.
#[test]
fn test_a_build_script_brings_the_files_that_it_may_read() {
    let home = Home::new("extent");
    let toolchain = new_toolchain("0.1.0");
    let tree = lib_tree(&toolchain.manifest, "hexbite", "1.0.0", &[]).set("src/ffi.rt", b"unsafe extern \"C\" { fn encode(); }\n");
    let dir = home.path().join("hexbite");
    write_project(&dir, &tree, 0o644, T0);
    for (path, text) in [("c/hex.c", "int x;\n"), ("configure", "#!/bin/sh\n"), (".gitignore", "target\n"), ("target/out.o", "x"), ("rack.lock", "{}"), ("other/rack.toml", ""), ("other/src/lib.rt", "")] {
        write_file(&dir.join(path), text.as_bytes());
    }
    std::fs::set_permissions(dir.join("configure"), std::fs::Permissions::from_mode(0o755)).unwrap();
    let git = |args: &[&str]| assert!(std::process::Command::new("git").arg("-C").arg(&dir).args(["-c", "user.name=a", "-c", "user.email=a@example.org"]).args(args).output().unwrap().status.success(), "git {args:?}");
    git(&["init", "-q"]);
    git(&["add", "-A"]);
    git(&["commit", "-qm", "a"]);
    let names = |t: &Tree| t.files.iter().map(|f| f.path.clone()).collect::<Vec<_>>();
    let without = read_project(&dir, &[]).unwrap();
    assert_eq!(names(&without), names(&tree));
    assert_eq!(left_out(&dir, &without).unwrap(), [".gitignore", "c/", "configure", "other/", "rack.lock", "target/"]);

    write_file(&dir.join("build.rt"), b"fn main() {}\n");
    let with = read_project(&dir, &[]).unwrap();
    let extra: Vec<_> = names(&with).into_iter().filter(|p| tree.get(p).is_none()).collect();
    assert_eq!(extra, ["build.rt", "c/hex.c", "configure"]);
    assert_eq!(left_out(&dir, &with).unwrap(), [".gitignore", "other/", "rack.lock", "target/"]);
    let states = |t: &Tree| match compare_with_commit(&dir, t).unwrap() {
        Compared::Commit { differences, .. } => differences.into_iter().map(|d| (d.path, d.state)).collect::<Vec<_>>(),
        other => panic!("{other:?}"),
    };
    assert_eq!(states(&with), [("build.rt".to_string(), FileState::NotCommitted)]);
    git(&["add", "-A"]);
    git(&["commit", "-qm", "b"]);
    assert_eq!(states(&with), []);
    // A file that nobody has committed yet is told, and not left out in silence.
    write_file(&dir.join("c/new.c"), b"int y;\n");
    assert_eq!(states(&read_project(&dir, &[]).unwrap()), [("c/new.c".to_string(), FileState::NotCommitted)]);
}

// A build script may read any file, and which licence files a can has is still its licence's to say: another licence's text stays out, and one
// that rack does not know is not packed in silence. Those of a library in a folder below are files like any other there.
#[test]
fn test_a_build_script_brings_no_licence_file_that_the_licence_does_not() {
    let home = Home::new("extent-licences");
    let toolchain = new_toolchain("0.1.0");
    let tree = lib_tree(&toolchain.manifest, "hexbite", "1.0.0", &[]).set("build.rt", b"fn main() {}\n").set("c/COPYING", b"As the author of c says.\n");
    let dir = home.path().join("hexbite");
    write_project(&dir, &tree, 0o644, T0);
    git(&dir, &["init", "-q"]);
    write_file(&dir.join("LICENSE-MIT"), &published("MIT"));
    let read = read_project(&dir, &[]).unwrap();
    assert!(read.get(LICENSE_FILE).is_some() && read.get("c/COPYING").is_some() && read.get("LICENSE-MIT").is_none());
    assert_eq!(left_out(&dir, &read).unwrap(), [".gitignore", "LICENSE-MIT", "rack.lock"]);
    write_file(&dir.join("COPYING"), b"Only on Sundays.\n");
    assert_eq!(rule_of(&read_project(&dir, &[]).unwrap_err()), RULE_LICENSE);
    assert!(read_project(&dir, &["COPYING".into()]).unwrap().get("COPYING").is_none());
}

// A can whose items rack cannot read would stop the registry's site: it is refused before it is published, with the place and why.
#[test]
fn test_check_can_refuses_source_that_has_no_reference() {
    let toolchain = new_toolchain("0.1.0");
    let good = lib_tree(&toolchain.manifest, "hexbite", "1.0.0", &[]);
    let source = String::from_utf8(good.get("src/lib.rt").unwrap().to_vec()).unwrap();
    let after = |more: &str| good.set("src/lib.rt", format!("{source}{more}").as_bytes());
    let last = source.lines().count() + 1;
    for (tree, file, line, why) in [
        (after("effect fn later() {}\n"), "src/lib.rt", last, "expected an item, not `effect`"),
        (after("mod gone;\n"), "src/lib.rt", last, "the module gone has no file"),
        (after("mod far;\n").set("src/far.rt", b"\npub fn f(\n"), "src/far.rt", 2, "nothing closes this `(`"),
        (after(&"mod a { ".repeat(100_000)), "src/lib.rt", last, "modules nest more than 64 deep"),
    ] {
        let e = check_can(&tree, &toolchain.manifest).unwrap_err();
        assert_eq!((rule_of(&e).as_str(), e.text("file"), e.number("line")), (RULE_UNREADABLE, Some(file), Some(line as i64)), "{e}");
        assert!(e.to_string().contains(&format!("{file}:{line}: {why}")), "{e}");
    }
}

// A project folder's links, executables and devices are refused as it is read, before anything
// is packed.
#[test]
fn test_read_project_refuses_links_and_executables() {
    let toolchain = new_toolchain("0.1.0");
    let tree = lib_tree(&toolchain.manifest, "hexbite", "1.0.0", &[]);
    let cases: [(&str, &dyn Fn(&Path)); 3] = [
        ("link", &|dir| std::os::unix::fs::symlink("lib.rt", dir.join("src/other.rt")).unwrap()),
        ("executable", &|dir| std::fs::set_permissions(dir.join("src/lib.rt"), std::fs::Permissions::from_mode(0o755)).unwrap()),
        ("fifo", &|dir| {
            let p = std::ffi::CString::new(dir.join("src/pipe.rt").to_string_lossy().as_bytes()).unwrap();
            assert_eq!(unsafe { libc::mkfifo(p.as_ptr(), 0o644) }, 0);
        }),
    ];
    for (name, setup) in cases {
        let home = Home::new("read-project");
        let dir = home.path().join("hexbite");
        write_project(&dir, &tree, 0o644, T0);
        setup(&dir);
        let res = read_project(&dir, &[]);
        assert_eq!(res.as_ref().err().map(rule_of), Some(RULE_FILES.to_string()), "{name}");
    }
}

/// Puts beside a can what its repository has too: programs with their own rack.toml, an agent's skills, executables,
/// links and binary data, none of which a can may hold.
fn write_beside(dir: &Path) {
    write_file(&dir.join("CONTRIBUTING.md"), b"# Working on it\n");
    write_file(&dir.join("conformance/run.sh"), b"#!/bin/sh\n");
    std::fs::set_permissions(dir.join("conformance/run.sh"), std::fs::Permissions::from_mode(0o755)).unwrap();
    write_file(&dir.join("conformance/cases.bin"), &[0, 1, 2]);
    write_file(&dir.join("examples/demo/rack.toml"), b"schema = 1\n");
    write_file(&dir.join("examples/demo/src/main.rt"), b"extern \"C\" {}\n");
    std::os::unix::fs::symlink("conformance/run.sh", dir.join("run")).unwrap();
    write_file(&dir.join(".agents/rack-skills.json"), b"{}\n");
    write_file(&dir.join(".agents/skills/rattle/SKILL.md"), b"extern \"C\" {}\n");
    std::fs::create_dir_all(dir.join(".claude/skills")).unwrap();
    std::os::unix::fs::symlink("../../.agents/skills/rattle", dir.join(".claude/skills/rattle")).unwrap();
}

/// A repository whose one commit has the can `tree` in its folder `at`, with other files beside
/// it.
fn committed_can(home: &Home, at: &str, tree: &Tree) -> std::path::PathBuf {
    let repo = home.path().join("repo");
    let dir = repo.join(at);
    for f in &tree.files {
        write_file(&dir.join(&f.path), &f.data);
    }
    write_beside(&dir);
    write_file(&dir.join(".gitignore"), b"/.rack/\nignored.rt\n");
    git(&repo, &["init", "-q", "-b", "main"]);
    git(&repo, &["add", "-A"]);
    git(&repo, &["commit", "-q", "-m", "can"]);
    dir
}

// A can's repository may hold other files beside it. They are not packed, whatever they are, and
// the author is told of each.
#[test]
fn test_files_beside_the_can_are_left_out_and_named() {
    let home = Home::new("beside");
    let toolchain = new_toolchain("0.1.0");
    let tree = lib_tree(&toolchain.manifest, "hexbite", "1.0.0", &[]);
    let dir = home.path().join("hexbite");
    write_project(&dir, &tree, 0o644, T0);
    write_beside(&dir);
    let read = read_project(&dir, &[]).unwrap();
    assert_eq!(read, tree, "the can is not its own files alone");
    check_can(&read, &toolchain.manifest).unwrap();
    assert_eq!(left_out(&dir, &read_project(&dir, &[]).unwrap()).unwrap(), [".agents/", ".claude/", ".gitignore", "CONTRIBUTING.md", "conformance/", "examples/", "rack.lock", "run"]);
}

// A root entry that a filesystem without case would take for one of the can's is refused, not
// left out.
#[test]
fn test_read_project_refuses_a_root_name_in_another_case() {
    let toolchain = new_toolchain("0.1.0");
    let tree = lib_tree(&toolchain.manifest, "hexbite", "1.0.0", &[]);
    for (path, name) in [("Readme.md", "Readme.md"), ("Specs/Lib.antt", "Specs"), ("license", "license")] {
        let home = Home::new("miscased");
        let dir = home.path().join("hexbite");
        write_project(&dir, &tree, 0o644, T0);
        // Such a filesystem holds one of the two names: here the wrong one.
        let own = dir.join(name);
        if own.is_dir() {
            std::fs::remove_dir_all(&own).unwrap();
        } else if own.exists() {
            std::fs::remove_file(&own).unwrap();
        }
        write_file(&dir.join(path), b"x\n");
        let err = read_project(&dir, &[]).unwrap_err();
        assert_eq!((rule_of(&err).as_str(), err.text("file")), (RULE_FILES, Some(name)), "{path}: {err}");
    }
}

// The can's files are compared with the commit's own bytes and modes: what git's index, filters
// or this clone's settings hide is found and named, and what lies beside the can is not looked at.
#[test]
fn test_can_files_must_be_the_commits() {
    let toolchain = new_toolchain("0.1.0");
    let tree = lib_tree(&toolchain.manifest, "hexbite", "1.0.0", &[]).set("src/codec.rt", b"// codec\n");
    let changed = |dir: &Path| write_file(&dir.join("src/codec.rt"), b"// other\n");
    type Case<'a> = (&'a str, &'a dyn Fn(&Path), &'a [(&'a str, FileState)]);
    let cases: [Case; 12] = [
        ("as committed", &|_| {}, &[]),
        ("changes beside the can", &|d| write_file(&d.join("conformance/new"), b"x"), &[]),
        ("an untracked file", &|d| write_file(&d.join("src/new.rt"), b"// new\n"), &[("src/new.rt", FileState::NotCommitted)]),
        ("an ignored file", &|d| write_file(&d.join("src/ignored.rt"), b"// new\n"), &[("src/ignored.rt", FileState::NotCommitted)]),
        (
            "a file only staged",
            &|d| {
                write_file(&d.join("NOTICE"), b"Notice\n");
                git(d, &["add", "NOTICE"]);
            },
            &[("NOTICE", FileState::NotCommitted)],
        ),
        ("a changed file", &changed, &[("src/codec.rt", FileState::Changed)]),
        (
            "a changed file git assumes unchanged",
            &|d| {
                git(d, &["update-index", "--assume-unchanged", "src/codec.rt"]);
                changed(d);
                assert_eq!(git(d, &["status", "--porcelain"]), "");
            },
            &[("src/codec.rt", FileState::Changed)],
        ),
        (
            "a changed file git skips",
            &|d| {
                git(d, &["update-index", "--skip-worktree", "src/codec.rt"]);
                changed(d);
                assert_eq!(git(d, &["status", "--porcelain"]), "");
            },
            &[("src/codec.rt", FileState::Changed)],
        ),
        (
            "line ends that git converts",
            &|d| {
                git(d, &["config", "core.autocrlf", "true"]);
                std::fs::remove_file(d.join("src/codec.rt")).unwrap();
                git(d, &["checkout", "--", "src/codec.rt"]);
                assert_eq!(std::fs::read(d.join("src/codec.rt")).unwrap(), b"// codec\r\n");
                assert_eq!(git(d, &["status", "--porcelain"]), "");
            },
            &[("src/codec.rt", FileState::Changed)],
        ),
        (
            "a file committed as an executable",
            &|d| {
                git(d, &["config", "core.fileMode", "false"]);
                git(d, &["update-index", "--chmod=+x", "src/codec.rt"]);
                git(d, &["commit", "-q", "-m", "mode"]);
                assert_eq!(git(d, &["status", "--porcelain"]), "");
            },
            &[("src/codec.rt", FileState::Mode)],
        ),
        ("a missing file", &|d| std::fs::remove_file(d.join("src/codec.rt")).unwrap(), &[("src/codec.rt", FileState::Missing)]),
        (
            "an object this clone replaces",
            &|d| {
                changed(d);
                let new = git(d, &["hash-object", "-w", "src/codec.rt"]);
                let old = git(d, &["rev-parse", "HEAD:./src/codec.rt"]);
                git(d, &["replace", &old, &new]);
            },
            &[("src/codec.rt", FileState::Changed)],
        ),
    ];
    for at in ["", "crates/wire"] {
        for (name, setup, want) in &cases {
            let home = Home::new("committed");
            let dir = committed_can(&home, at, &tree);
            setup(&dir);
            let compared = compare_with_commit(&dir, &read_project(&dir, &[]).unwrap()).unwrap();
            let Compared::Commit { commit, differences } = &compared else { panic!("{name}: {compared:?}") };
            assert_eq!(*commit, git(&dir, &["rev-parse", "HEAD"]));
            let got: Vec<_> = differences.iter().map(|d| (d.path.as_str(), d.state)).collect();
            assert_eq!(got, *want, "{name}, at {at:?}");
            match (require_committed(&compared), want.first()) {
                (Ok(()), None) => {}
                (Err(e), Some((path, _))) => {
                    assert_eq!((rule_of(&e).as_str(), e.text("file")), (RULE_UNCOMMITTED, Some(*path)), "{name}: {e}");
                    assert!(e.to_string().contains(path), "{name}: {e}");
                }
                (res, _) => panic!("{name}: {res:?}"),
            }
        }
    }
}

// Only a project in no repository passes with nothing to compare: a repository with no commit,
// or one that rack has no git to read, is refused, saying which.
#[test]
fn test_a_repository_that_cannot_be_compared_is_refused() {
    let home = Home::new("no-commit");
    let toolchain = new_toolchain("0.1.0");
    let tree = lib_tree(&toolchain.manifest, "hexbite", "1.0.0", &[]);
    let dir = home.path().join("hexbite");
    for f in &tree.files {
        write_file(&dir.join(&f.path), &f.data);
    }
    let compared = compare_with_commit(&dir, &tree).unwrap();
    assert_eq!(compared, Compared::NoRepository);
    require_committed(&compared).unwrap();

    git(&dir, &["init", "-q", "-b", "main"]);
    let compared = compare_with_commit(&dir, &tree).unwrap();
    assert_eq!(compared, Compared::NoCommit);
    let err = require_committed(&compared).unwrap_err();
    assert!(rule_of(&err) == RULE_UNCOMMITTED && err.to_string().contains("no commit yet"), "{err}");

    let err = Git::with_program(&dir, "/nonexistent/git").compare(&tree, &|_| true).unwrap_err();
    assert!(err.code == rack_failure::Code::UnsupportedHost && err.to_string().contains("git is not installed"), "{err}");

    // A HEAD that git cannot read is git's error, not a repository with no commit.
    std::fs::write(dir.join(".git/HEAD"), format!("{}\n", "1".repeat(40))).unwrap();
    let err = compare_with_commit(&dir, &tree).unwrap_err();
    assert_eq!(err.code, rack_failure::Code::Io, "{err}");
}

// A can's folder may have other cans in subfolders. Each is a can of its own: the outer one
// leaves it out and names it, and it does not hold the outer one's files.
#[test]
fn test_a_can_in_a_subfolder_is_left_out_of_the_outer_can() {
    let home = Home::new("nested");
    let toolchain = new_toolchain("0.1.0");
    let (outer, inner) = (lib_tree(&toolchain.manifest, "script", "1.0.0", &[]), lib_tree(&toolchain.manifest, "lexer", "1.0.0", &[]));
    let dir = home.path().join("js");
    write_project(&dir, &outer, 0o644, T0);
    write_project(&dir.join("lexer"), &inner, 0o644, T0);
    assert_eq!(read_project(&dir, &[]).unwrap(), outer);
    assert_eq!(left_out(&dir, &read_project(&dir, &[]).unwrap()).unwrap(), [".gitignore", "lexer/", "rack.lock"]);
    assert_eq!(read_project(&dir.join("lexer"), &[]).unwrap(), inner);
}

// A can without a NOTICE, in a repository that has one at its root, is said to lack it. The
// repository's is not packed.
#[test]
fn test_a_notice_outside_the_can_is_named() {
    let home = Home::new("notice");
    let toolchain = new_toolchain("0.1.0");
    let tree = lib_tree(&toolchain.manifest, "hexbite", "1.0.0", &[]);
    let dir = committed_can(&home, "crates/wire", &tree);
    let root = std::fs::canonicalize(home.path().join("repo")).unwrap();
    assert_eq!(notice_outside(&dir, &tree).unwrap(), None, "no NOTICE anywhere");
    write_file(&root.join("NOTICE"), b"Unicode\n");
    let read = read_project(&dir, &[]).unwrap();
    assert_eq!(read, tree, "the repository's NOTICE is in the can");
    assert_eq!(notice_outside(&dir, &read).unwrap(), Some(root.join("NOTICE")));
    assert_eq!(notice_outside(&dir, &tree.set("NOTICE", b"Unicode\n")).unwrap(), None, "the can has its own");
    assert_eq!(notice_outside(&root, &tree).unwrap(), None, "the can is at the repository's root");
}

// What prepare gives the index of a project: its GitHub repository, its folder and commit there,
// and whether the repository is known to have that commit.
#[test]
fn test_source_of_a_project() {
    let home = Home::new("source-of");
    let toolchain = new_toolchain("0.1.0");
    let tree = lib_tree(&toolchain.manifest, "hexbite", "1.0.0", &[]);
    let top = home.path().join("repo");
    let dir = top.join("cans/hexbite");
    for f in &tree.files {
        write_file(&dir.join(&f.path), &f.data);
    }
    let find = || source_of(&dir, &compare_with_commit(&dir, &tree).unwrap(), &[]).unwrap();
    assert_eq!(find(), None, "a project in no repository");
    git(&top, &["init", "-q", "-b", "main"]);
    assert_eq!(find(), None, "a repository with no commit");
    git(&top, &["add", "-A"]);
    git(&top, &["commit", "-q", "-m", "one"]);
    assert_eq!(find(), None, "a repository with no origin");
    git(&top, &["remote", "add", "origin", "https://gitlab.com/alice/tools"]);
    assert_eq!(find(), None, "a repository elsewhere");
    let commit = git(&top, &["rev-parse", "HEAD"]);
    for url in ["https://github.com/alice/tools", "https://github.com/alice/tools.git", "git@github.com:alice/tools.git", "ssh://git@github.com/alice/tools.git"] {
        git(&top, &["remote", "set-url", "origin", url]);
        assert_eq!(find(), Some(Source { repository: "https://github.com/alice/tools".into(), folder: "cans/hexbite".into(), commit: commit.clone(), pushed: false, recipe: None, foreign: vec![], libraries: Default::default(), left_out: vec![] }), "{url}");
    }
    git(&top, &["update-ref", "refs/remotes/origin/main", &commit]);
    assert!(find().unwrap().pushed);
}

fn under(t: &Tree, licence: &str) -> Tree {
    let mut m = Manifest::parse(t.get(rack_project::MANIFEST_FILE).unwrap()).unwrap();
    m.license = Some(licence.into());
    t.set(rack_project::MANIFEST_FILE, m.text().as_bytes())
}

/// A licence as its maker publishes it.
fn published(id: &str) -> Vec<u8> {
    let path = format!("{}/../licenses/testdata/published/{id}", env!("CARGO_MANIFEST_DIR"));
    std::fs::read(&path).unwrap_or_else(|e| panic!("{path}: {e}"))
}

// A can may be under any open-source licence, alone or in an expression, and holds the text of each that it names.
#[test]
fn test_check_can_takes_every_open_licence() {
    let toolchain = new_toolchain("0.1.0");
    let apache = lib_tree(&toolchain.manifest, "hexbite", "1.0.0", &[]);
    let bare = apache.without(LICENSE_FILE);
    let of = |licence: &str, files: &[(&str, &str)]| files.iter().fold(under(&bare, licence), |t, (name, id)| t.set(name, &if *id == "Apache-2.0" { rack_licenses::apache2().to_vec() } else { published(id) }));
    for (licence, files) in [
        ("GPL-3.0-or-later", &[("LICENSE", "GPL-3.0-only")][..]),
        ("GPL-2.0-only", &[("COPYING", "GPL-2.0-only")]),
        ("LGPL-3.0-only", &[("COPYING", "GPL-3.0-only"), ("COPYING.LESSER", "LGPL-3.0-only")]),
        ("LGPL-2.1-or-later", &[("LICENSE", "LGPL-2.1-only")]),
        ("AGPL-3.0-only", &[("LICENSE", "AGPL-3.0-only")]),
        ("MPL-2.0", &[("LICENSE", "MPL-2.0")]),
        ("MIT OR Apache-2.0", &[("LICENSE-MIT", "MIT"), ("LICENSE-APACHE", "Apache-2.0")]),
    ] {
        let can = check_can(&of(licence, files), &toolchain.manifest).unwrap_or_else(|e| panic!("{licence}: {e}"));
        assert_eq!(can.metadata.license, licence);
    }
    for (licence, files, rule, says) in [
        ("GPL-3.0", &[("LICENSE", "GPL-3.0-only")][..], RULE_LICENSE, "say GPL-3.0-only or GPL-3.0-or-later"),
        ("BUSL-1.1", &[("LICENSE", "MIT")], RULE_LICENSE, "BUSL-1.1 is not known to rack as an open-source licence"),
        ("Mine-1.0", &[("LICENSE", "MIT")], RULE_LICENSE, "Mine-1.0 is no licence of the SPDX list"),
        ("GPL-3.0-only", &[("LICENSE", "GPL-2.0-only")], RULE_LICENSE, "LICENSE is not the text of GPL-3.0-only"),
        ("LGPL-3.0-only", &[("LICENSE", "LGPL-3.0-only")], RULE_LICENSE, "lacks the text of GPL-3.0"),
        ("MIT OR Apache-2.0", &[("LICENSE-MIT", "MIT")], RULE_LICENSE, "may be declared alone: license = \"MIT\", with its text in LICENSE"),
        // An older rack refuses a can of the catalog that has any other licence file.
        ("MIT", &[("LICENSE-MIT", "MIT")], RULE_LICENSE, "LICENSE-MIT is not LICENSE"),
        ("MPL-2.0", &[], RULE_FILES, "no LICENSE"),
    ] {
        let e = check_can(&of(licence, files), &toolchain.manifest).expect_err(licence);
        assert!(rule_of(&e) == rule && e.to_string().contains(says), "{licence}: {e}");
    }
    let mut none = Manifest::parse(apache.get(rack_project::MANIFEST_FILE).unwrap()).unwrap();
    none.license = None;
    let e = check_can(&apache.set(rack_project::MANIFEST_FILE, none.text().as_bytes()), &toolchain.manifest).unwrap_err();
    assert!(rule_of(&e) == RULE_MANIFEST && e.to_string().contains("license"), "{e}");
}

// A licence file beside rack.toml that rack does not know may hold a condition of the author's: it is not left out unseen.
#[test]
fn test_an_unknown_licence_file_is_not_dropped_unseen() {
    let toolchain = new_toolchain("0.1.0");
    let tree = lib_tree(&toolchain.manifest, "hexbite", "1.0.0", &[]);
    let home = Home::new("licences");
    let dir = &home.path().join("project");
    std::fs::create_dir_all(dir).unwrap();
    for f in &tree.files {
        write_file(&dir.join(&f.path), &f.data);
    }
    // A known text that rack.toml does not declare is the author's choice.
    write_file(&dir.join("LICENSE-MIT"), &published("MIT"));
    assert_eq!(read_project(dir, &[]).unwrap(), tree);
    assert_eq!(left_out(dir, &tree).unwrap(), ["LICENSE-MIT"]);
    write_file(&dir.join("LICENSE-EXTRA"), b"Additional terms\n\nNot for commercial use.\n");
    let e = read_project(dir, &[]).unwrap_err();
    assert!(rule_of(&e) == RULE_LICENSE && e.to_string().contains("LICENSE-EXTRA is no licence's text that rack knows from line 3 on: \"Not for commercial use.\""), "{e}");
    assert_eq!(read_project(dir, &["LICENSE-EXTRA".into()]).unwrap(), tree);
    let e = read_project(dir, &["LICENSE-EXTRA".into(), "LICENSE-MIT".into()]).unwrap_err();
    assert!(e.to_string().contains("LICENSE-MIT is named as left out, and there is no such licence file, or its text is known"), "{e}");
    std::fs::remove_file(dir.join("LICENSE-EXTRA")).unwrap();
    std::fs::create_dir(dir.join("LICENSES")).unwrap();
    let e = read_project(dir, &[]).unwrap_err();
    assert!(e.to_string().contains("LICENSES is a folder"), "{e}");
}
