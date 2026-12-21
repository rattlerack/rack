//! rack's tests of the generated files and the manifest.

use std::collections::BTreeMap;
use std::fs;

use rack_failure::Code;
use rack_schema::{Manifest, SdkBazel, SdkManifest, SdkTools};

use super::*;
use crate::race_test::temp_dir;

/// The SDK the tests generate for: only its id, module version and Bazel module matter.
pub(crate) fn test_sdk() -> SdkManifest {
    SdkManifest {
        id: "0.1.0".into(),
        sdk_module_version: "0.1.0".into(),
        target: String::new(),
        source_repo: String::new(),
        source_commit: String::new(),
        patch_set_sha256: String::new(),
        deps_lock_sha256: String::new(),
        bazel_version: String::new(),
        compiler_sha256: String::new(),
        proof_report_sha256: String::new(),
        tools: SdkTools { bazel: String::new(), rattle: String::new(), antt: String::new() },
        bazel: SdkBazel { module: "rattle".into(), registry: String::new(), distdir: String::new(), build_flags: vec![] },
        proof_report: String::new(),
        sbom: String::new(),
    }
}

pub(crate) fn manifest(name: &str, kind: &str, version: &str, sdk: &str, deps: &[(&str, &str)]) -> Manifest {
    Manifest {
        name: name.into(),
        kind: kind.into(),
        version: version.into(),
        sdk: sdk.into(),
        dependencies: deps.iter().map(|(n, v)| (n.to_string(), v.to_string())).collect::<BTreeMap<_, _>>(),
    }
}

pub(crate) fn demo() -> Manifest {
    manifest("demo", "bin", "0.1.0", "0.1.0", &[("rt_packet", "1.0.0"), ("rt_hex", "1.1.0")])
}

/// Checks that `data` ends with a valid seal and returns the rest.
pub(crate) fn without_seal(data: &[u8]) -> String {
    assert!(sealed(data), "not sealed:\n{}", String::from_utf8_lossy(data));
    let s = std::str::from_utf8(data).unwrap();
    let i = s.trim_end_matches('\n').rfind('\n').unwrap();
    s[..i + 1].to_string()
}

// The generated files of section 8.3, byte for byte.
#[test]
fn generated_files_are_exactly_section_8_3() {
    let module = generate_module(&demo(), &test_sdk()).unwrap();
    let want_module = HEADER.to_string()
        + r#"
module(
    name = "demo",
    version = "0.1.0",
)

bazel_dep(name = "rattle", version = "0.1.0")
local_path_override(
    module_name = "rattle",
    path = ".rack/sdk/rattle",
)

bazel_dep(name = "rt_hex", version = "1.1.0")
bazel_dep(name = "rt_packet", version = "1.0.0")
"#;
    assert_eq!(without_seal(&module), want_module);

    let build = generate_build(&demo()).unwrap();
    let want_build = HEADER.to_string()
        + r#"
load("@rattle//bazel:rules.bzl", "rattle_binary", "rattle_test")

rattle_binary(
    name = "demo",
    deps = [
        "@rattle//library/std",
        "@rt_hex//:rt_hex",
        "@rt_packet//:rt_packet",
    ],
    o3 = True,
)

rattle_test(
    name = "demo_test",
    crate = ":demo",
)
"#;
    assert_eq!(without_seal(&build), want_build);

    let lib = manifest("rt_example", "lib", "1.0.0", "0.1.0", &[]);
    let got = without_seal(&generate_build(&lib).unwrap());
    assert!(got.contains("rattle_library(\n    name = \"rt_example\",\n    deps = [\n        \"@rattle//library/std\",\n    ],\n)\n") && !got.contains("o3"), "library BUILD.bazel:\n{got}");
    let got = without_seal(&generate_module(&lib, &test_sdk()).unwrap());
    assert_eq!(got.matches("bazel_dep(").count(), 1, "a library with no dependencies depends on rattle only:\n{got}");
}

// Generation depends on the manifest's content only.
#[test]
fn generation_is_deterministic() {
    let first = generate_module(&demo(), &test_sdk()).unwrap();
    for i in 0..50 {
        assert_eq!(generate_module(&demo(), &test_sdk()).unwrap(), first, "generation {i} differs");
    }
}

#[test]
fn generation_refuses_what_the_schema_refuses() {
    for m in [
        manifest("Demo", "bin", "0.1.0", "0.1.0", &[]),
        manifest("demo", "bin", "0.1.0", "0.1.0", &[("hex", "1.0.0")]),
        manifest("demo", "bin", "01.0.0", "0.1.0", &[]),
        manifest("demo", "tool", "0.1.0", "0.1.0", &[]),
        manifest("rattle", "lib", "0.1.0", "0.1.0", &[]),
        manifest("demo", "bin", "0.1.0", "0.1.0", &[("rt_x", "1.0.0\"\n)")]),
    ] {
        assert_eq!(generate_build(&m).unwrap_err().code, Code::InvalidManifest, "{m:?}: BUILD");
        assert_eq!(generate_module(&m, &test_sdk()).unwrap_err().code, Code::InvalidManifest, "{m:?}: MODULE");
    }
    let mut m = demo();
    m.sdk = "0.2.0".into();
    assert!(generate_module(&m, &test_sdk()).is_err(), "MODULE.bazel generated for another SDK than the manifest selects");
}

#[test]
fn classify_generated_states() {
    let now = generate_module(&demo(), &test_sdk()).unwrap();
    let mut older = demo();
    older.dependencies.remove("rt_hex");
    let before = generate_module(&older, &test_sdk()).unwrap();
    let edited = String::from_utf8(now.clone()).unwrap().replacen(r#"version = "1.1.0""#, r#"version = "1.2.0""#, 1);
    let mut after_seal = now.clone();
    after_seal.extend_from_slice(b"# more\n");
    let cases: [(&str, Option<Vec<u8>>, GeneratedState); 8] = [
        ("same", Some(now.clone()), GeneratedState::Current),
        ("from an earlier manifest", Some(before), GeneratedState::Stale),
        ("absent", None, GeneratedState::Missing),
        ("edited by hand", Some(edited.into_bytes()), GeneratedState::Modified),
        ("seal removed", Some(without_seal(&now).into_bytes()), GeneratedState::Modified),
        ("text after the seal", Some(after_seal), GeneratedState::Modified),
        ("empty", Some(vec![]), GeneratedState::Modified),
        ("no final newline", Some(now[..now.len() - 1].to_vec()), GeneratedState::Modified),
    ];
    for (name, on_disk, want) in cases {
        assert_eq!(classify_generated(on_disk.as_deref(), &now), want, "{name}");
    }
}

// The manifest is written canonically, and hashed canonically whatever spacing its file has.
#[test]
fn manifest_encoding_and_hash() {
    let data = encode_manifest(&demo()).unwrap();
    let want = r#"{"dependencies":{"rt_hex":"1.1.0","rt_packet":"1.0.0"},"kind":"bin","name":"demo","schema":1,"sdk":"0.1.0","version":"0.1.0"}"#;
    assert_eq!(String::from_utf8(data).unwrap(), want);
    let dir = temp_dir("manifest");
    let pretty = "{\n  \"schema\": 1,\n  \"name\": \"demo\",\n  \"kind\": \"bin\",\n  \"version\": \"0.1.0\",\n  \"sdk\": \"0.1.0\",\n  \"dependencies\": {\"rt_packet\": \"1.0.0\", \"rt_hex\": \"1.1.0\"}\n}\n";
    fs::write(dir.join(MANIFEST_FILE), pretty).unwrap();
    let m = read_manifest(&dir).unwrap();
    assert_eq!(manifest_sha256(&m).unwrap(), sha256(want.as_bytes()), "manifestSha256 depends on the file's spacing");
    remove_tree(&dir).unwrap();
}

#[test]
fn read_manifest_rejects() {
    let too_large = format!("{{\"schema\":1,{}}}", " ".repeat(rack_schema::MAX_MANIFEST_BYTES));
    let cases = [
        ("unknown field", r#"{"schema":1,"name":"demo","kind":"bin","version":"0.1.0","sdk":"0.1.0","dependencies":{},"registry":"x"}"#),
        ("duplicate key", r#"{"schema":1,"name":"demo","name":"demo","kind":"bin","version":"0.1.0","sdk":"0.1.0","dependencies":{}}"#),
        ("duplicate dep", r#"{"schema":1,"name":"demo","kind":"bin","version":"0.1.0","sdk":"0.1.0","dependencies":{"rt_a":"1.0.0","rt_a":"1.0.1"}}"#),
        ("invalid dep", r#"{"schema":1,"name":"demo","kind":"bin","version":"0.1.0","sdk":"0.1.0","dependencies":{"rt_a":"^1.0"}}"#),
        ("missing field", r#"{"schema":1,"name":"demo","kind":"bin","version":"0.1.0","dependencies":{}}"#),
        ("schema 2", r#"{"schema":2,"name":"demo","kind":"bin","version":"0.1.0","sdk":"0.1.0","dependencies":{}}"#),
        ("self dependent", r#"{"schema":1,"name":"rt_a","kind":"lib","version":"0.1.0","sdk":"0.1.0","dependencies":{"rt_a":"1.0.0"}}"#),
        ("too large", too_large.as_str()),
    ];
    for (name, body) in cases {
        let dir = temp_dir("reject");
        fs::write(dir.join(MANIFEST_FILE), body).unwrap();
        let err = read_manifest(&dir).expect_err(name);
        assert_eq!(err.code, Code::InvalidManifest, "{name}: {err}");
        remove_tree(&dir).unwrap();
    }
    let dir = temp_dir("none");
    assert_eq!(read_manifest(&dir).unwrap_err().code, Code::InvalidArgument, "no rack.json");
    remove_tree(&dir).unwrap();
}
