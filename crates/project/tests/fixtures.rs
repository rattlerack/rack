//! rack's project files against the recorded ones (testdata/README.md describes them): the manifest,
//! MODULE.bazel and BUILD.bazel with their seals of the demo project and the seed libraries, and the
//! projects `rack init` makes, byte for byte; and a lock built from those files' digests, which rack
//! accepts as fresh.

use std::collections::BTreeMap;
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::time::Duration;

use rack_failure::Code;
use rack_project::*;
use rack_registrytest::{Home, SyntheticSdk};
use rack_schema::{Lock, LockedPackage, Manifest, SdkManifest};

fn testdata(rel: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../testdata").join(rel)
}

fn read(path: &Path) -> Vec<u8> {
    fs::read(path).unwrap_or_else(|e| panic!("{}: {e}", path.display()))
}

/// The SDK the recorded files are for: the synthetic SDK 0.1.0, whose sdk.json the init fixture
/// holds, byte for byte.
fn sdk() -> SdkManifest {
    let syn = SyntheticSdk::new("0.1.0");
    assert_eq!(
        rack_schema::canonical(&syn.manifest.value()).unwrap(),
        read(&testdata("init/sdk.json")),
        "the synthetic SDK is not the one the recorded init projects were made with"
    );
    syn.manifest
}

/// The recorded projects whose generated files are compared: each folder holds rack.json,
/// MODULE.bazel and BUILD.bazel as recorded.
const GENERATED: [&str; 6] = [
    "documents/examples/demo",
    "documents/registry/submissions/rt_crc32/1.0.0/source",
    "documents/registry/submissions/rt_hex/1.0.0/source",
    "documents/registry/submissions/rt_packet/1.0.0/source",
    "init/demo",
    "init/rt_example",
];

// rack writes each recorded project's rack.json and generates its MODULE.bazel and
// BUILD.bazel, seals included, byte for byte as recorded.
#[test]
fn generated_files_are_the_recorded_ones() {
    let sdk = sdk();
    for rel in GENERATED {
        let dir = testdata(rel);
        let m = read_manifest(&dir).unwrap_or_else(|e| panic!("{rel}: {e}"));
        assert_eq!(encode_manifest(&m).unwrap(), read(&dir.join(MANIFEST_FILE)), "{rel}: rack.json");
        let module = read(&dir.join(MODULE_FILE));
        let build = read(&dir.join(BUILD_FILE));
        assert!(sealed(&module) && sealed(&build), "{rel}: the recorded files carry seals that hold");
        assert_eq!(String::from_utf8(generate_module(&m, &sdk).unwrap()).unwrap(), String::from_utf8(module).unwrap(), "{rel}: MODULE.bazel");
        assert_eq!(String::from_utf8(generate_build(&m).unwrap()).unwrap(), String::from_utf8(build).unwrap(), "{rel}: BUILD.bazel");
    }
}

/// Every file under `root`, by slash path, with its bytes and whether it is executable.
fn tree(root: &Path) -> BTreeMap<String, (bool, Vec<u8>)> {
    fn walk(root: &Path, dir: &Path, out: &mut BTreeMap<String, (bool, Vec<u8>)>) {
        for e in fs::read_dir(dir).unwrap() {
            let p = e.unwrap().path();
            let info = fs::symlink_metadata(&p).unwrap();
            if info.is_dir() {
                walk(root, &p, out);
            } else {
                let rel = p.strip_prefix(root).unwrap().to_string_lossy().into_owned();
                out.insert(rel, (info.permissions().mode() & 0o111 != 0, fs::read(&p).unwrap()));
            }
        }
    }
    let mut out = BTreeMap::new();
    walk(root, root, &mut out);
    out
}

// rack init makes the recorded project, file for file and byte for byte.
#[test]
fn init_makes_the_recorded_projects() {
    let sdk = sdk();
    let home = Home::new("init");
    for (name, kind) in [("demo", "bin"), ("rt_example", "lib")] {
        let res = init(home.path(), name, kind, &sdk).unwrap();
        let (got, want) = (tree(&res.path), tree(&testdata("init").join(name)));
        assert_eq!(got.keys().collect::<Vec<_>>(), want.keys().collect::<Vec<_>>(), "{name}: files");
        for (path, (exe, bytes)) in &want {
            let (got_exe, got_bytes) = &got[path];
            assert_eq!(String::from_utf8_lossy(got_bytes), String::from_utf8_lossy(bytes), "{name}: {path}");
            assert_eq!(got_exe, exe, "{name}: {path}'s executable bit");
        }
    }
}

fn copy_project(from: &Path, to: &Path) {
    fs::create_dir_all(to).unwrap();
    for f in [MANIFEST_FILE, MODULE_FILE, BUILD_FILE] {
        fs::copy(from.join(f), to.join(f)).unwrap();
    }
}

/// A lock for a recorded project, its manifest and generated digests those of its own
/// files; the demo's packages are the seed libraries it depends on.
fn recorded_lock(dir: &Path, m: &Manifest) -> Lock {
    let packages = if m.dependencies.is_empty() {
        vec![]
    } else {
        vec![
            LockedPackage { name: "rt_crc32".into(), version: "1.0.0".into(), archive_sha256: "1c1289b9acc132ea95caef0f8372c3af29621f40fb8efa9e248d8b2b0366ee23".into(), dependencies: BTreeMap::new() },
            LockedPackage { name: "rt_hex".into(), version: "1.0.0".into(), archive_sha256: "9376d51baad9fe21077e65e29781828f02184f9b76f09aafdeba1e8552819d7c".into(), dependencies: BTreeMap::new() },
            LockedPackage {
                name: "rt_packet".into(),
                version: "1.0.0".into(),
                archive_sha256: "53c86a2ceec68883ea7f61394ddd1db9660ae8c81553ff0aeb11c5e1a5e87b69".into(),
                dependencies: BTreeMap::from([("rt_crc32".into(), "1.0.0".into()), ("rt_hex".into(), "1.0.0".into())]),
            },
        ]
    };
    Lock {
        manifest_sha256: sha256(&read(&dir.join(MANIFEST_FILE))),
        registry_id: "0421c466-9ad0-4401-82a0-9cf238ef46a1".into(),
        catalog_sequence: 7,
        catalog_payload_sha256: "099d5aea0aa1153d1a8b118058ed80dd72d311445999d1ae8e2e73ed0c70ab2a".into(),
        sdk_id: m.sdk.clone(),
        sdk_archive_sha256: "981dfc4af0df23123a536cbbc97ac45014ebfa268527c9e7c1af36830112edc9".into(),
        bazel_version: "9.3.1".into(),
        packages,
        upstream_inputs_sha256: sha256(b"upstream inputs"),
        generated_module_sha256: sha256(&read(&dir.join(MODULE_FILE))),
        generated_build_sha256: sha256(&read(&dir.join(BUILD_FILE))),
    }
}

// A recorded project, with a lock that records its files' digests, is fresh for
// rack; a hand edit of a generated file, or a lock of other files, is not.
#[test]
fn accepts_as_fresh_a_recorded_project() {
    let sdk = sdk();
    let home = Home::new("fresh");
    for rel in ["documents/examples/demo", "init/demo", "init/rt_example"] {
        let from = testdata(rel);
        let dir = home.path().join(rel.replace('/', "-"));
        copy_project(&from, &dir);
        let m = read_manifest(&dir).unwrap();
        let lock = recorded_lock(&from, &m);
        assert_eq!(lock.manifest_sha256, manifest_sha256(&m).unwrap(), "{rel}: the manifest's digest is that of the recorded rack.json");
        let data = encode_lock(&lock).unwrap();
        fs::write(dir.join(LOCK_FILE), &data).unwrap();
        let p = Project::open(&dir, Duration::from_secs(5)).unwrap();
        let (l, raw) = read_lock(&dir).unwrap().expect("the lock just written");
        assert_eq!(raw, data);
        p.check_fresh(&m, Some(&l), &sdk).unwrap_or_else(|e| panic!("{rel}: {e}"));

        let module = dir.join(MODULE_FILE);
        let mut edited = read(&module);
        edited.extend_from_slice(b"# mine\n");
        fs::write(&module, &edited).unwrap();
        let err = p.check_fresh(&m, Some(&l), &sdk).unwrap_err();
        assert!(err.code == Code::StaleLock && err.to_string().contains("edited by hand"), "{rel}: a hand edit: {err}");
        fs::copy(from.join(MODULE_FILE), &module).unwrap();
        let mut other = l.clone();
        other.generated_build_sha256 = sha256(b"another BUILD.bazel");
        let err = p.check_fresh(&m, Some(&other), &sdk).unwrap_err();
        assert!(err.code == Code::StaleLock && err.to_string().contains("records other generated files"), "{rel}: a lock of other files: {err}");
        p.close().unwrap();
    }
}
