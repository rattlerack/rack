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

/// Each envelope `rack registry sign` wrote, with the SHA-256 of its bytes and of its payload
/// as `sha256sum` gave them.
const SIGNED: &[(&str, &str, &str)] = &[
    ("1", "e6f64d6831da3b4fb63b94f745f67f5bb107515067b39bd5a5c33c7013a5106b", "21dd789b6f3239bee96a494d7a91cab433b0350241eab22c695907dd1e05f80c"),
    ("2", "5b21a1eb1d5c02451f11d0a5b6a7ec0a7fa64ac8ef79e34a4a05e29e143e8006", "f9a247ae67d95f0880c15da4f0818e26c9c89517ca903e89d57b68bd7d382ff7"),
    ("3", "2ec93ad99377769297a0fb78f0bf2a4f8ebb649d0a63ba796e71433e2584d5de", "ed5b1c857a1110d2decce2ba4cf0bd519a38fc186bf49e52fd9a9b0e546ce7be"),
    (
        "1-equivocating",
        "2a1ebf58c4371397554ac44222f9a4c00bfe4941a9eef872038fd2318134065d",
        "98542dcebf13fcff3836b77c5602b9dc4f40d643e45d994b4a88e76865b3a5f0",
    ),
    (
        "1-other-registry",
        "b5ae6d7953ece0f07794de27a3afd1e2853e83afedda30973f63dcea4ff003ac",
        "0d956e3e152da25bf4aafd958422e77348221ba237b42992c1a3df1d9ea43439",
    ),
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
        // The signature verifies, and Ed25519 being deterministic, rack's signature of the
        // same payload with the same key is it, byte for byte.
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

// --- The rehearsal's release, and its rewritten snapshot ---------------------------------

fn base64_value(doc: &[u8], name: &str) -> String {
    let Value::Object(members) = schema::parse(doc, Mode::Strict, 0).unwrap() else { panic!("not an object") };
    match &members.iter().find(|m| m.name == name).unwrap().value {
        Value::String(s) => s.clone(),
        v => panic!("{name} is {v:?}"),
    }
}

fn member<'a>(v: &'a Value, name: &str) -> &'a Value {
    let Value::Object(members) = v else { panic!("not an object") };
    &members.iter().find(|m| m.name == name).unwrap_or_else(|| panic!("no {name}")).value
}

// The release manifest of a release candidate, signed with the rehearsal registry's
// key: the signature verifies under the trust root, and the SDK record it names has the digest
// the manifest gives and is canonical.
#[test]
fn release_verifies() {
    let trust_root = read("release/trust-root.json");
    let key = schema::base64::decode_canonical(&base64_value(&trust_root, "publicKey")).unwrap();
    let key: [u8; 32] = key.try_into().unwrap();
    let manifest = read("release/rack-1.0.0-release.json");
    let signature = schema::base64::decode_canonical(std::str::from_utf8(strip_newline(&read("release/rack-1.0.0-release.json.sig"))).unwrap()).unwrap();
    assert!(verify_signature(&key, &manifest, &signature), "the release manifest's signature does not verify");
    let mut altered = manifest.clone();
    altered[10] ^= 1;
    assert!(!verify_signature(&key, &altered, &signature), "an altered manifest verified");

    let doc = schema::parse(strip_newline(&manifest), Mode::Strict, 0).unwrap();
    assert_eq!(canon(&doc), strip_newline(&manifest), "the manifest is canonical JSON and a newline");
    assert_eq!(member(member(&doc, "registry"), "keyId"), &Value::str(sha256_hex(&key)));
    let Value::Array(assets) = member(&doc, "assets") else { panic!("assets") };
    let record_asset = assets.iter().find(|a| member(a, "kind") == &Value::str("sdk-record")).unwrap();
    let record = read("release/sdk-0.1.0-record.json");
    assert_eq!(member(record_asset, "sha256"), &Value::str(sha256_hex(&record)), "the SDK record's digest");
    let parsed = SdkRecord::parse(&record).unwrap();
    assert_eq!(canon(&parsed.value()), strip_newline(&record), "the SDK record written back");
}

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
        let dir = format!("documents/registry/submissions/{name}/1.0.0");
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
// release build's SDK record: each parses, and its canonical form is the one rack writes.
#[test]
fn documents_parse_and_write_back() {
    for path in [
        "documents/examples/demo/rack.json",
        "documents/registry/seeds/rt_crc32/rack.json",
        "documents/registry/seeds/rt_hex/rack.json",
        "documents/registry/seeds/rt_packet/rack.json",
    ] {
        let doc = read(path);
        assert_eq!(canon(&Manifest::parse(&doc).unwrap().value()), doc, "{path}");
    }
    for path in [
        "documents/registry/seeds/rt_crc32/package.json",
        "documents/registry/seeds/rt_hex/package.json",
        "documents/registry/seeds/rt_packet/package.json",
        "documents/templates/lib/package.json",
    ] {
        let doc = read(path);
        let written = canon(&AuthorMetadata::parse(&doc).unwrap().value());
        assert_eq!(written, schema::canonical_bytes(&doc, Mode::Strict, 0).unwrap(), "{path}");
    }
    let record = read("documents/sdk-0.1.0-record.json");
    assert_eq!(canon(&SdkRecord::parse(&record).unwrap().value()), strip_newline(&record));
}
