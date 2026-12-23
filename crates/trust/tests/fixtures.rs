//! rack on every reference document (testdata/, whose README describes them): it reproduces their
//! canonical JSON and digests, accepts the signed catalogs that hold, and refuses each of the others for
//! its reason.

use std::fs;
use std::path::{Path, PathBuf};

use ed25519_dalek::{Signer, SigningKey};
use rack_failure::Code;
use rack_schema::{self as schema, Envelope, Manifest, Payload, SdkRecord, Submission, Time, Value};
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
    Root { origin: "https://registry.example".into(), registry_id: REGISTRY_ID.into(), public_key: signing_key().verifying_key().to_bytes(), review: schema::ReviewPolicy::Required }
}

/// Each signed catalog, with the SHA-256 of its envelope and of its payload as testdata/README.md
/// says they were made.
const SIGNED: &[(&str, &str, &str)] = &[
    ("1", "5c4b5e3a25dad364689b774d138ab88305cd82d547a2e3c31d2b30ff6bfc4196", "3b790161ee535c8ba6f43904e061ab743f55b1e2ee0f9dc116834e46526a28c5"),
    ("2", "97cd96a24c3e17b57fd708fb98134f0d5565e68ca5b233c77066c23870a408bc", "9145053643b0694a3accc0d842a8c99a15f2d20216211576a19cacaaba7916cd"),
    ("3", "99ca761536ffac1990de36204ad55e658427460998ed650ab30c194b0af95a3a", "44a957801b1bb88872b09bec10b91179d8d76c397a30d9bf9cedd362c708680b"),
    ("1-equivocating", "0a742ef2b128d274a357d1959bee3dcbc408aa34a64e12019b9b5d72195d1202", "0c6da7fb3a7a3641550d4e41a6790772414d5453ad857b852be9e15822a8ef89"),
    ("1-other-registry", "719ce5001da871e6f234f85fe418c075ab5110b3e04072753db9f77c24da810b", "fbdd8efcf3b3c90811619bead4858a7eb80046cd5e104105b1dad8ad8501cc54"),
];

fn signed(name: &str) -> Vec<u8> {
    read(&format!("signed/{name}.json"))
}

/// An hour after the last of the catalogs was issued.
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
    let cat = s.0.current().unwrap();
    assert_eq!(cat.use_can("hexbite", "1.0.0", Use::Fresh).unwrap_err().code, Code::Yanked);
    assert_eq!(
        cat.use_can("hexbite", "1.0.0", Use::Locked(Status::Active)).unwrap(),
        Some("hexbite@1.0.0 is yanked: decodes «Ab» wrongly → use 1.0.1".to_string())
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

    // A year after its issue, 1 is accepted, and said to be old.
    let s = store("old", root());
    let cat = s.0.accept(&signed("1"), NOW.add(365 * 24 * 60 * 60)).unwrap();
    assert!(cat.age_warning(NOW.add(365 * 24 * 60 * 60)).unwrap().contains("catalog 1 is 365 days old"));
    assert_eq!(cat.age_warning(NOW), None);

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
        review: schema::ReviewPolicy::Required,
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

// The seeds' submissions: each is canonical JSON that rack writes back byte for byte, its manifest
// digest and every source file digest are those of its source, and its author metadata is the
// source's rack.toml's.
#[test]
fn submissions_are_reproduced() {
    for name in ["buzztail", "hexbite", "tincan"] {
        let dir = format!("../registry/submissions/{name}/1.0.0");
        let doc = read(&format!("{dir}/submission.json"));
        let s = Submission::parse(&doc).unwrap();
        assert_eq!(canon(&s.value()), doc, "{name}: the submission written back");
        let m = Manifest::parse(&read(&format!("{dir}/source/rack.toml"))).unwrap();
        assert_eq!(s.manifest_sha256, sha256_hex(&canon(&m.value())), "{name}: the manifest's digest");
        assert_eq!((m.name.as_str(), m.version.as_str()), (s.name.as_str(), s.version.as_str()));
        for (path, digest) in &s.source_file_hashes {
            assert_eq!(&sha256_hex(&read(&format!("{dir}/source/{path}"))), digest, "{name}: {path}");
        }
        assert_eq!(m.author_metadata().unwrap(), s.author_metadata, "{name}: the author metadata");
    }
}

// The release builds' SDK records: each parses, and its canonical form is the one rack writes.
#[test]
fn sdk_records_parse_and_write_back() {
    for path in ["documents/sdk-0.1.0-record.json", "release/sdk-0.1.0-record.json"] {
        let record = read(path);
        assert_eq!(canon(&SdkRecord::parse(&record).unwrap().value()), strip_newline(&record), "{path}");
    }
}
