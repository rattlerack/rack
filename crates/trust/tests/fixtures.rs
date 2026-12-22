//! rack on every reference document (testdata/, whose README describes them): it reproduces their
//! canonical JSON and digests, accepts the signed catalogs that hold, and refuses each of the others for
//! its reason.

use std::fs;
use std::path::{Path, PathBuf};

use ed25519_dalek::{Signer, SigningKey};
use rack_failure::Code;
use rack_schema::{self as schema, AuthorMetadata, Envelope, Manifest, Mode, Payload, SdkRecord, Submission, Time, Value};
use rack_trust::*;

fn testdata(path: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../testdata").join(path)
}

fn read(path: &str) -> Vec<u8> {
    fs::read(testdata(path)).unwrap_or_else(|e| panic!("{path}: {e}"))
}

fn canon(v: &Value) -> Vec<u8> {
    schema::canonical(v).unwrap()
}

fn strip_newline(b: &[u8]) -> &[u8] {
    b.strip_suffix(b"\n").expect("the file ends in a newline")
}

// --- Signed catalogs --------------------------------------------------------------------

/// The registry of the signed catalogs, with the test signing key, seed(1).
const REGISTRY_ID: &str = "3f1c2a64-7b1e-4c0d-9a55-2f6b8e9d1c42";

fn signing_key() -> SigningKey {
    SigningKey::from_bytes(&[1; 32])
}

fn root() -> Root {
    Root { origin: "https://registry.example".into(), registry_id: REGISTRY_ID.into(), public_key: signing_key().verifying_key().to_bytes() }
}

/// Each signed catalog, with the SHA-256 of its envelope and of its payload as testdata/README.md
/// says they were made.
const SIGNED: &[(&str, &str, &str)] = &[
    ("1", "82a6b139254980a39c4abb779943534108fbefb914da7455d228504c3e7f0298", "55123d0f3da1cc5e31288c469c8777dc39f34f2b772591e1f2d50da8e0a1bc73"),
    ("2", "08f9668764d073d35bd039d7bab3afb18ceec91f991a3d243a0ce397de088b6e", "ae0598f20e4167a4579cb08d8841f1f5b11f331a2f0fcaecea48683bf859c026"),
    ("3", "d94f1326d8aa3db85bfc295c8c668549e1e3e3ef73033536bc303e04e89c50ef", "e99d74764ab2075adf79a59dc0789dfb932f1ab0dd3e6760239cff72f2b75ed6"),
    ("1-equivocating", "3a5b61d59e0ca1ff8e74e6c3ddfcb7ccb5e251e95c3c6cdb8ee80699af99a171", "1f2e0d881027cc28960cbb5e51c3c9828f190e5f04f75612732282dee032557a"),
    ("1-other-registry", "bd0652c640afbca525d6696e680cf078bb3cc5c893ad615f4c3b2cd48aa73b99", "0ffce13f3b80c152e4b27d289d3fd19c706b09fcf0598e2d7d56a0b30e2fe7c9"),
];

fn signed(name: &str) -> Vec<u8> {
    read(&format!("signed/{name}.json"))
}

/// An hour after the last of the catalogs was issued, well within their lifetime.
const NOW: Time = Time::from_unix(1797830400); // 2026-12-21T05:20:00Z

#[test]
fn signed_catalogs_are_reproduced_byte_for_byte() {
    assert_eq!(schema::format_time(NOW), "2026-12-21T05:20:00Z");
    for (name, envelope_sha256, payload_sha256) in SIGNED {
        let envelope = signed(name);
        assert_eq!(sha256_hex(&envelope), *envelope_sha256, "{name}: the envelope's digest");
        let env = Envelope::parse(&envelope).unwrap();
        // The envelope's canonical JSON is the fixture's, byte for byte.
        assert_eq!(canon(&env.value()), envelope, "{name}: the envelope's canonical form");
        assert_eq!(env.key_id, root().key_id(), "{name}: the key id");
        // The payload is the one that was signed, in its canonical form, with its digest.
        assert_eq!(env.payload, read(&format!("signed/{name}.payload.json")), "{name}: the payload");
        assert_eq!(payload_hash(&env.payload), *payload_sha256, "{name}: the payload's digest");
        let p = Payload::parse(&env.payload).unwrap();
        assert_eq!(canon(&p.value()), env.payload, "{name}: the payload written back");
        // OpenSSL's signature verifies, and Ed25519 being deterministic, rack's signature of the
        // same payload with the same key is OpenSSL's, byte for byte.
        assert!(verify_signature(&root().public_key, &env.payload, &env.signature), "{name}: the signature does not verify");
        assert_eq!(signing_key().sign(&env.payload).to_bytes().to_vec(), env.signature, "{name}: the signature");
    }
    // Each payload chains to the one before it, by its digest.
    for (prev, next) in [("1", "2"), ("2", "3")] {
        let p = Payload::parse(&Envelope::parse(&signed(next)).unwrap().payload).unwrap();
        let previous = Envelope::parse(&signed(prev)).unwrap().payload;
        assert_eq!(p.previous_payload_sha256.as_deref(), Some(payload_hash(&previous).as_str()), "{next} chains to {prev}");
    }
}

struct TempStore(Store, PathBuf);

impl Drop for TempStore {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.1);
    }
}

fn store(name: &str, root: Root) -> TempStore {
    let base = std::env::temp_dir().join(format!("rack-fixtures-{name}-{}", std::process::id()));
    let _ = fs::remove_dir_all(&base);
    TempStore(Store::new(root, base.join("rattlerack")), base)
}

fn refusal(s: &Store, envelope: &[u8], at: Time) -> (Code, String) {
    match s.accept(envelope, at) {
        Ok(cat) => panic!("accepted sequence {}", cat.parsed.sequence),
        Err(e) => (e.code, e.to_string()),
    }
}

#[test]
fn signed_catalogs_get_their_verdicts() {
    // The chain is accepted in order, and each envelope is kept as it is.
    let s = store("chain", root());
    for name in ["1", "2", "3"] {
        let cat = s.0.accept(&signed(name), NOW).unwrap_or_else(|e| panic!("{name}: {e}"));
        assert_eq!(fs::read(s.0.catalog_path(cat.parsed.sequence)).unwrap(), signed(name));
    }
    // A rollback to 2 is refused: INTEGRITY, exit 4.
    let (code, msg) = refusal(&s.0, &signed("2"), NOW);
    assert_eq!((code, code.exit_status()), (Code::Integrity, 4));
    assert_eq!(msg, "catalog refused: the catalog's sequence is lower than the trusted one (a rollback)");
    // The use policy on the yanked release of 3, whose reason is not ASCII.
    let cat = s.0.current(NOW).unwrap();
    assert_eq!(cat.use_package("rt_hex", "1.0.0", Use::Fresh).unwrap_err().code, Code::Yanked);
    assert_eq!(
        cat.use_package("rt_hex", "1.0.0", Use::Locked(Status::Active)).unwrap(),
        Some("rt_hex@1.0.0 is yanked: decodes «Ab» wrongly → use 1.0.1".to_string())
    );
    assert_eq!(cat.use_sdk("0.1.0", Use::Fresh).unwrap(), None);

    // Skipping ahead from 1 to 3 keeps every record of 1, so it is accepted.
    let s = store("skip", root());
    s.0.accept(&signed("1"), NOW).unwrap();
    s.0.accept(&signed("3"), NOW).unwrap();

    // Another sequence 1 after the first is equivocation.
    let s = store("equivocation", root());
    s.0.accept(&signed("1"), NOW).unwrap();
    let (code, msg) = refusal(&s.0, &signed("1-equivocating"), NOW);
    assert_eq!(code, Code::Integrity);
    assert!(msg.ends_with(&Reason::Equivocation.to_string()), "{msg}");

    // A catalog of another registry, signed with the trusted key.
    let s = store("registry", root());
    let (code, msg) = refusal(&s.0, &signed("1-other-registry"), NOW);
    assert_eq!(code, Code::Signature);
    assert!(msg.ends_with(&Reason::WrongRegistry.to_string()), "{msg}");

    // The same catalogs under a root with another key: the key id does not match.
    let mut other = root();
    other.public_key = SigningKey::from_bytes(&[2; 32]).verifying_key().to_bytes();
    let s = store("key", other);
    let (code, msg) = refusal(&s.0, &signed("1"), NOW);
    assert_eq!(code, Code::Signature);
    assert!(msg.ends_with(&Reason::WrongKey.to_string()), "{msg}");

    // At the moment 1 expires.
    let s = store("expired", root());
    let (code, msg) = refusal(&s.0, &signed("1"), Time::from_unix(1797830400 - 80 * 60 + schema::CATALOG_LIFETIME));
    assert_eq!(code, Code::ExpiredCatalog);
    assert!(msg.ends_with(&Reason::Expired.to_string()), "{msg}");

    // One byte of the payload changed: the signature no longer holds.
    let mut env = Envelope::parse(&signed("1")).unwrap();
    let i = env.payload.iter().position(|&b| b == b'9').unwrap();
    env.payload[i] = b'8';
    let s = store("altered", root());
    let (code, msg) = refusal(&s.0, &canon(&env.value()), NOW);
    assert_eq!(code, Code::Signature);
    assert!(msg.ends_with(&Reason::BadSignature.to_string()), "{msg}");
}

// --- The rehearsal's rewritten snapshot ---------------------------------

// One of the rehearsal's seven snapshots, whose payload was altered after it was signed:
// it is refused for its signature. Its payload is still canonical JSON.
#[test]
fn rewritten_rehearsal_snapshot_is_refused_for_its_signature() {
    let key = schema::base64::decode_canonical("Dew6iu/KLKsjAvUg8KIIOdp641xI8RyHwXJGG/3zalo=").unwrap();
    let rehearsal = Root {
        origin: "https://registry.rehearsal.rack.test".into(),
        registry_id: "0421c466-9ad0-4401-82a0-9cf238ef46a1".into(),
        public_key: key.try_into().unwrap(),
    };
    let envelope = read("documents/altered-snapshot.json");
    let env = Envelope::parse(&envelope).unwrap();
    assert_eq!(canon(&env.value()), envelope);
    assert_eq!(env.key_id, rehearsal.key_id(), "the snapshot names the rehearsal key");
    assert_eq!(canon(&Payload::parse(&env.payload).unwrap().value()), env.payload);
    let s = store("rewritten", rehearsal);
    let (code, msg) = refusal(&s.0, &envelope, Time::from_unix(schema::parse_time("2026-12-20T16:05:14Z").unwrap().unix()));
    assert_eq!(code, Code::Signature);
    assert!(msg.ends_with(&Reason::BadSignature.to_string()), "{msg}");
}

// --- Documents --------------------------------------------------------------------------

// The three submissions: each is canonical JSON that rack writes back byte
// for byte, its manifest digest and every source file digest are those of the copied source,
// and its author metadata is the source's package.json.
#[test]
fn submissions_are_reproduced() {
    for name in ["rt_crc32", "rt_hex", "rt_packet"] {
        let dir = format!("../registry/submissions/{name}/1.0.0");
        let doc = read(&format!("{dir}/submission.json"));
        let s = Submission::parse(&doc).unwrap();
        assert_eq!(canon(&s.value()), doc, "{name}: the submission written back");
        let manifest = read(&format!("{dir}/source/rack.json"));
        assert_eq!(s.manifest_sha256, sha256_hex(&manifest), "{name}: the manifest's digest");
        let m = Manifest::parse(&manifest).unwrap();
        assert_eq!(canon(&m.value()), manifest, "{name}: the manifest written back");
        assert_eq!((m.name.as_str(), m.version.as_str()), (s.name.as_str(), s.version.as_str()));
        for (path, digest) in &s.source_file_hashes {
            assert_eq!(&sha256_hex(&read(&format!("{dir}/source/{path}"))), digest, "{name}: {path}");
        }
        let metadata = read(&format!("{dir}/source/package.json"));
        assert_eq!(AuthorMetadata::parse(&metadata).unwrap(), s.author_metadata, "{name}: the author metadata");
        assert_eq!(canon(&s.author_metadata.value()), schema::canonical_bytes(&metadata, Mode::Strict, 0).unwrap());
    }
}

// The seeds' and the demo's manifests, the seeds' and the template's author metadata, and the
// release builds' SDK records: each parses, and its canonical form is the one rack writes.
#[test]
fn documents_parse_and_write_back() {
    for path in [
        "../examples/demo/rack.json",
        "../registry/seeds/rt_crc32/rack.json",
        "../registry/seeds/rt_hex/rack.json",
        "../registry/seeds/rt_packet/rack.json",
    ] {
        let doc = read(path);
        assert_eq!(canon(&Manifest::parse(&doc).unwrap().value()), doc, "{path}");
    }
    for path in [
        "../registry/seeds/rt_crc32/package.json",
        "../registry/seeds/rt_hex/package.json",
        "../registry/seeds/rt_packet/package.json",
        "../templates/lib/package.json",
    ] {
        let doc = read(path);
        let written = canon(&AuthorMetadata::parse(&doc).unwrap().value());
        assert_eq!(written, schema::canonical_bytes(&doc, Mode::Strict, 0).unwrap(), "{path}");
    }
    for path in ["documents/sdk-0.1.0-record.json", "release/sdk-0.1.0-record.json"] {
        let record = read(path);
        assert_eq!(canon(&SdkRecord::parse(&record).unwrap().value()), strip_newline(&record), "{path}");
    }
}
