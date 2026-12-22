//! Packages: their archive, their policy, and reading a project's package tree.

use std::io::Read;
use std::os::unix::fs::PermissionsExt;
use std::path::Path;

use rack_registrytest::Home;
use rack_schema::{Manifest, Submission, Time};

use crate::fixture_test::*;
use crate::*;

/// Writes a tree as a project folder, with what a project has besides its package, each file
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
    let sdk = new_sdk("0.1.0");
    let tree = lib_tree(&sdk.manifest, "rt_hex", "1.0.0", &[]);
    let mut results = Vec::new();
    let mut submissions = Vec::new();
    for (i, (mode, mtime)) in [(0o644, T0), (0o600, T0.add(1000 * 3600))].into_iter().enumerate() {
        let dir = home.path().join("place").join(format!("{}", (b'a' + i as u8) as char)).join("rt_hex");
        write_project(&dir, &tree, mode, mtime);
        let read = read_project(&dir).unwrap();
        let res = prepare(&read, &sdk.manifest, &rack_project::sha256(b"lock"), &home.path().join(format!("out-{i}"))).unwrap();
        submissions.push(std::fs::read(&res.manifest_path).unwrap());
        results.push(res);
    }
    let a = std::fs::read(&results[0].archive_path).unwrap();
    let b = std::fs::read(&results[1].archive_path).unwrap();
    assert!(a == b && results[0].sha256 == results[1].sha256 && rack_project::sha256(&a) == results[0].sha256, "two prepares of the same source differ");
    assert!(submissions[0] == submissions[1], "two prepares wrote different submission.json");
    assert_eq!(results[0].archive_path.file_name().unwrap().to_string_lossy(), archive_name("rt_hex", "1.0.0", &results[0].sha256));
    let sub = Submission::parse(&submissions[0]).unwrap();
    assert!(sub.archive_sha256 == results[0].sha256 && sub.size_bytes == a.len() as i64 && sub.source_file_hashes.len() == tree.files.len(), "{sub:?}");
    assert!(!sub.source_file_hashes.contains_key(rack_project::LOCK_FILE), "the lock is in the package");
}

// The archive is the canonical one of section 8.4.
#[test]
fn test_pack_is_canonical() {
    let sdk = new_sdk("0.1.0");
    let tree = lib_tree(&sdk.manifest, "rt_hex", "1.0.0", &[]).set("src/codec/table.rt", b"// table\n");
    let archive = pack("rt_hex", "1.0.0", &tree).unwrap();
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
        assert!(name.starts_with("rt_hex-1.0.0/"), "{name} is outside the root");
        let mut body = Vec::new();
        entry.read_to_end(&mut body).unwrap();
        names.push(name);
    }
    for w in names.windows(2) {
        assert!(w[0] < w[1], "entries out of order: {} before {}", w[0], w[1]);
    }
    assert_eq!(names[0], "rt_hex-1.0.0/");
    assert!(names.contains(&"rt_hex-1.0.0/src/codec/".to_string()), "no folder entry for src/codec: {names:?}");
}

// A path longer than a tar header holds goes in a PAX record, as Go's archive/tar writes it,
// and reads back whole.
#[test]
fn test_pack_long_paths() {
    let sdk = new_sdk("0.1.0");
    let long = format!("src/{}/{}.rt", "d".repeat(90), "f".repeat(100));
    let tree = lib_tree(&sdk.manifest, "rt_hex", "1.0.0", &[]).set(&long, b"// long\n");
    let archive = pack("rt_hex", "1.0.0", &tree).unwrap();
    let mut tr = tar::Archive::new(flate2::read::GzDecoder::new(archive.as_slice()));
    let names: Vec<String> = tr.entries().unwrap().map(|e| e.unwrap().path().unwrap().to_string_lossy().into_owned()).collect();
    assert!(names.contains(&format!("rt_hex-1.0.0/{long}")), "{names:?}");
    assert!(names.contains(&format!("rt_hex-1.0.0/src/{}/", "d".repeat(90))), "{names:?}");
}

#[test]
fn test_check_package_accepts_a_library() {
    let sdk = new_sdk("0.1.0");
    let tree = lib_tree(&sdk.manifest, "rt_hex", "1.0.0", &[("rt_crc32", "1.0.0")])
        .set("src/lib.rt", b"// extern is a word in a comment, \"extern\" in a string\n/* extern /* nested */ extern */\nlet s = r#\"extern\"#;\nlet c = 'e'; fn f<'a>() {}\n")
        .set(NOTICE_FILE, b"Notice\n")
        .set("lemmas/More.antt", b"-- lemmas\n");
    // The author's own layout and comments are theirs to keep.
    let manifest = [b"# Hex, both ways.\n", tree.get(rack_project::MANIFEST_FILE).unwrap(), b"\n# The end.\n"].concat();
    let tree = tree.set(rack_project::MANIFEST_FILE, &manifest);
    let pkg = check_package(&tree, &sdk.manifest).unwrap();
    assert!(pkg.manifest.name == "rt_hex" && pkg.metadata.license == "Apache-2.0", "{pkg:?}");
}

// Each kind of package the publication policy refuses, with the rule it names (section 8.4,
// T07: namespace, licence, arbitrary BUILD or hook, FFI or unproved rule, and the file rules).
#[test]
fn test_check_package_refuses() {
    let sdk = new_sdk("0.1.0");
    let good = lib_tree(&sdk.manifest, "rt_hex", "1.0.0", &[]);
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
        ("name outside the rt_ namespace", lib_tree(&sdk.manifest, "hex", "1.0.0", &[]), RULE_NAMESPACE),
        ("licence that is not rack.toml's", manifest(&|m| m.license = Some("MIT".into())), RULE_LICENSE),
        ("licence text altered", good.set(LICENSE_FILE, altered.as_bytes()), RULE_LICENSE),
        ("BUILD with an unproved module", good.set(rack_project::BUILD_FILE, &edited("    ],\n)", "    ],\n    unproved = [\"lib\"],\n)")), RULE_GENERATED),
        ("BUILD that skips proofs", good.set(rack_project::BUILD_FILE, &edited("    ],\n)", "    ],\n    proved = False,\n)")), RULE_GENERATED),
        ("BUILD with a foreign dependency", good.set(rack_project::BUILD_FILE, &edited("    ],\n)", "    ],\n    cc_deps = [],\n)")), RULE_GENERATED),
        ("BUILD with axioms", good.set(rack_project::BUILD_FILE, &edited("    ],\n)", "    ],\n    axioms = [\"Prim.Axiom.lem\"],\n)")), RULE_GENERATED),
        (
            "MODULE with an extra module",
            good.set(rack_project::MODULE_FILE, b"module(name = \"rt_hex\")\nbazel_dep(name = \"rules_cc\", version = \"0.2.18\")\n"),
            RULE_GENERATED,
        ),
        ("a Starlark hook", good.set("defs.bzl", b"def hook(): pass\n"), RULE_FILES),
        ("a BUILD file below the root", good.set("src/BUILD.bazel", b"genrule()\n"), RULE_FILES),
        ("a build script", good.set("build.sh", b"#!/bin/sh\n"), RULE_FILES),
        ("an extern block", good.set("src/ffi.rt", b"extern \"C\" {\n    fn abort();\n}\n"), RULE_FOREIGN),
        ("an extern function", good.set("src/lib.rt", b"pub extern \"C\" fn call() {}\n"), RULE_FOREIGN),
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
        ("a program", manifest(&|m| m.kind = "bin".into()), RULE_MANIFEST),
        ("a file no package has", good.set("package.json", b"{}\n"), RULE_FILES),
    ];
    for (name, tree, rule) in cases {
        let res = check_package(&tree, &sdk.manifest);
        assert_eq!(res.as_ref().err().map(rule_of), Some(rule.to_string()), "{name}: {:?}", res.as_ref().err().map(|e| e.to_string()));
        want_rule(res.map(|_| ()), rule);
    }
    // Each field that only publishing needs, missing: the refusal names it.
    for (field, tree) in [
        ("description", manifest(&|m| m.description = None)),
        ("homepage", manifest(&|m| m.homepage = None)),
        ("license", manifest(&|m| m.license = None)),
    ] {
        let err = check_package(&tree, &sdk.manifest).unwrap_err();
        assert_eq!(rule_of(&err), RULE_MANIFEST, "{err}");
        assert!(err.to_string().contains(&format!("{field}: is required to publish")), "{err}");
    }
    // Another SDK.
    want_rule(check_package(&good, &new_sdk("0.2.0").manifest).map(|_| ()), RULE_SDK);
}

// A project folder's links, executables and devices are refused as it is read, before anything
// is packed.
#[test]
fn test_read_project_refuses_links_and_executables() {
    let sdk = new_sdk("0.1.0");
    let tree = lib_tree(&sdk.manifest, "rt_hex", "1.0.0", &[]);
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
        let dir = home.path().join("rt_hex");
        write_project(&dir, &tree, 0o644, T0);
        setup(&dir);
        let res = read_project(&dir);
        assert_eq!(res.as_ref().err().map(rule_of), Some(RULE_FILES.to_string()), "{name}");
    }
}
