//! rack's tests of the decision on a promotion list, and of the one that a user's store keeps. The catalog has toolchains 0.1.0, 0.2.0 and
//! 0.3.0, each with a file for Linux and for a Mac.

use ed25519_dalek::{Signer, SigningKey};
use rack_failure::{Code, Result};
use rack_schema::version::Version;
use rack_schema::{Envelope, Promotion, Promotions, ReviewPolicy, Time};

use super::*;

const REGISTRY_ID: &str = "3f1c2a64-7b1e-4c0d-9a55-2f6b8e9d1c42";
const LINUX: &str = "linux-x86_64";
const MAC: &str = "macos-arm64";

fn key() -> SigningKey {
    SigningKey::from_bytes(&[1; 32])
}

fn root() -> Root {
    Root { origin: "https://registry.example".into(), registry_id: REGISTRY_ID.into(), public_key: key().verifying_key().to_bytes(), review: ReviewPolicy::Optional }
}

fn catalog(sequence: i64) -> Snapshot {
    let toolchain = |id: &str| ToolchainFact { id: id.into(), immutable: "1".repeat(64), status: Status::Active };
    Snapshot { sequence, payload_hash: sha256_hex(&sequence.to_be_bytes()), previous_hash: None, toolchains: ["0.1.0", "0.2.0", "0.3.0"].map(toolchain).to_vec(), cans: vec![] }
}

fn files() -> Vec<FileFact> {
    let file = |id: &str, platform: &str| FileFact { toolchain: id.into(), platform: platform.into(), immutable: "2".repeat(64), status: Status::Active };
    ["0.1.0", "0.2.0", "0.3.0"].iter().flat_map(|id| [file(id, LINUX), file(id, MAC)]).collect()
}

fn entry(platform: &str, toolchain: &str, rack: &str) -> Promotion {
    Promotion::new(platform, toolchain, rack, Time::from_unix(1798848000)).unwrap()
}

fn payload(p: &Promotions) -> Vec<u8> {
    rack_schema::canonical(&p.value()).unwrap()
}

fn signed(k: &SigningKey, payload: &[u8]) -> Vec<u8> {
    let env = Envelope { key_id: sha256_hex(k.verifying_key().as_bytes()), payload: payload.to_vec(), signature: k.sign(payload).to_bytes().to_vec() };
    rack_schema::canonical(&env.value()).unwrap()
}

/// List 1: 0.1.0 for both platforms, made with catalog 5.
fn one() -> Promotions {
    Promotions {
        registry_id: REGISTRY_ID.into(),
        number: 1,
        issued_at: Time::from_unix(1798848000),
        catalog_sequence: 5,
        catalog_payload_sha256: catalog(5).payload_hash,
        promotions: vec![entry(LINUX, "0.1.0", "0.1.0"), entry(MAC, "0.1.0", "0.1.0")],
        previous_payload_sha256: None,
    }
}

/// The list after `before`.
fn next(before: &Promotions) -> Promotions {
    Promotions { number: before.number + 1, previous_payload_sha256: Some(sha256_hex(&payload(before))), ..before.clone() }
}

/// List 2: 0.2.0 for Linux too.
fn two() -> Promotions {
    let mut p = next(&one());
    p.promotions.push(entry(LINUX, "0.2.0", "0.1.0"));
    p
}

/// Takes `p` with catalog 6, after list 2 was taken.
fn after_two(p: &Promotions) -> Result<Promoted> {
    taken(&signed(&key(), &payload(p)))
}

fn taken(envelope: &[u8]) -> Result<Promoted> {
    let prior = accept_promotions(&root(), &signed(&key(), &payload(&two())), &catalog(6), &files(), None).unwrap();
    accept_promotions(&root(), envelope, &catalog(6), &files(), Some(&prior.listing))
}

#[track_caller]
fn refused(what: &str, r: Result<Promoted>, code: Code, why: PromotionReason) {
    let e = r.expect_err(what);
    assert!(e.code == code && e.to_string().ends_with(&why.to_string()), "{what}: {e}");
}

// Neither GitHub nor the bucket can make a list: it takes the registry's key, over these very bytes, for this registry.
#[test]
fn a_promotion_list_that_the_registry_did_not_sign_is_refused() {
    let three = next(&two());
    assert!(after_two(&three).is_ok());
    refused("another key", taken(&signed(&SigningKey::from_bytes(&[2; 32]), &payload(&three))), Code::Signature, PromotionReason::WrongKey);
    let mut env = Envelope::parse(&signed(&key(), &payload(&three))).unwrap();
    let mut changed = three.clone();
    changed.promotions.push(entry(LINUX, "0.3.0", "0.1.0"));
    env.payload = payload(&changed);
    refused("a changed payload", taken(&rack_schema::canonical(&env.value()).unwrap()), Code::Signature, PromotionReason::BadSignature);
    let other = Promotions { registry_id: "00000000-7b1e-4c0d-9a55-2f6b8e9d1c42".into(), ..three };
    refused("another registry", after_two(&other), Code::Signature, PromotionReason::WrongRegistry);
}

#[test]
fn an_older_promotion_list_takes_nobody_back() {
    refused("list 1 after list 2", after_two(&one()), Code::Integrity, PromotionReason::Rollback);
    let mut other = two();
    other.promotions.pop();
    refused("another list 2", after_two(&other), Code::Integrity, PromotionReason::Equivocation);
    refused("a list 3 that follows another list 2", after_two(&next(&other)), Code::Integrity, PromotionReason::BrokenChain);
    // A rack that has not looked for a while takes a later one, if it keeps what was promoted.
    assert!(after_two(&next(&next(&two()))).is_ok());
    assert!(after_two(&two()).is_ok(), "the same list again");
}

#[test]
fn a_promotion_list_names_only_what_the_platform_list_has() {
    let mut p = next(&two());
    p.promotions.push(entry("plan9-riscv64", "0.3.0", "0.1.0"));
    refused("a file that is not there", after_two(&p), Code::Integrity, PromotionReason::UnlistedFile);
    let later = Promotions { catalog_sequence: 7, ..next(&two()) };
    refused("a list of a catalog to come", after_two(&later), Code::Integrity, PromotionReason::LaterCatalog);
    let other = Promotions { catalog_sequence: 6, ..next(&two()) };
    refused("a list of another catalog 6", after_two(&other), Code::Integrity, PromotionReason::OtherCatalog);
}

// An entry keeps its place and its fields, those too that this rack does not know, and one that was taken back stays so.
#[test]
fn a_newer_promotion_list_changes_and_drops_no_entry() {
    for (what, change, why) in [
        ("an entry dropped", (|p| { p.promotions.pop(); }) as fn(&mut Promotions), PromotionReason::EntryRemoved),
        ("two entries in each other's place", |p| p.promotions.swap(0, 1), PromotionReason::EntryChanged),
        ("another rack", |p| p.promotions[0] = entry(LINUX, "0.1.0", "0.0.9"), PromotionReason::EntryChanged),
        ("another time", |p| p.promotions[0] = Promotion::new(LINUX, "0.1.0", "0.1.0", Time::from_unix(1798848001)).unwrap(), PromotionReason::EntryChanged),
    ] {
        let mut p = next(&two());
        change(&mut p);
        refused(what, after_two(&p), Code::Integrity, why);
    }
    let mut back = next(&two());
    back.promotions[2] = back.promotions[2].take_back("it loses proofs").unwrap();
    let prior = after_two(&back).unwrap();
    let after_back = |reason: Option<&str>| {
        let mut p = next(&back);
        p.promotions[2] = reason.map_or(Ok(entry(LINUX, "0.2.0", "0.1.0")), |r| p.promotions[2].take_back(r)).unwrap();
        accept_promotions(&root(), &signed(&key(), &payload(&p)), &catalog(6), &files(), Some(&prior.listing))
    };
    refused("promoted again", after_back(None), Code::Integrity, PromotionReason::EntryRestored);
    refused("another reason", after_back(Some("it is slow")), Code::Integrity, PromotionReason::EntryRestored);
    assert!(after_back(Some("it loses proofs")).is_ok());
}

#[test]
fn the_promoted_toolchain_is_the_last_that_this_computer_can_use() {
    let rack = Version::of("0.5.0");
    let of = |p: &Promoted, platform: &str| p.current(platform, &rack).map(|e| e.toolchain.clone());
    let mut p = next(&two());
    let now = after_two(&p).unwrap();
    assert_eq!((of(&now, LINUX).as_deref(), of(&now, MAC).as_deref()), (Some("0.2.0"), Some("0.1.0")), "each platform by itself; 0.3.0 is published and not promoted");
    assert_eq!(of(&now, "plan9-riscv64"), None);

    // One that needs a later rack is passed over, and named.
    p.promotions.push(entry(LINUX, "0.3.0", "0.6.0"));
    let now = after_two(&p).unwrap();
    assert_eq!(of(&now, LINUX).as_deref(), Some("0.2.0"));
    assert_eq!(now.waits(LINUX, &rack).map(|e| (e.toolchain.as_str(), e.rack.to_string())), Some(("0.3.0", "0.6.0".into())));
    assert_eq!((now.waits(LINUX, &Version::of("0.6.0")), now.waits(MAC, &rack)), (None, None));
    assert_eq!(now.current(LINUX, &Version::of("0.6.0")).unwrap().toolchain, "0.3.0");
    assert_eq!((now.needs(LINUX, "0.3.0").map(Version::to_string), now.needs(MAC, "0.3.0")), (Some("0.6.0".into()), None));

    // One that was taken back gives way to the one before it, and so does one that is withdrawn.
    p.promotions[2] = p.promotions[2].take_back("it loses proofs").unwrap();
    let now = after_two(&p).unwrap();
    assert_eq!((of(&now, LINUX).as_deref(), now.taken_back(LINUX, "0.2.0"), now.taken_back(LINUX, "0.1.0")), (Some("0.1.0"), Some("it loses proofs"), None));
    for status in [Status::Yanked, Status::Revoked] {
        let (mut here, mut all) = (files(), catalog(6));
        here[2].status = status;
        let envelope = signed(&key(), &payload(&two()));
        assert_eq!(of(&accept_promotions(&root(), &envelope, &all, &here, None).unwrap(), LINUX).as_deref(), Some("0.1.0"), "its file for Linux is {status:?}");
        all.toolchains[1].status = status;
        assert_eq!(of(&accept_promotions(&root(), &envelope, &all, &files(), None).unwrap(), LINUX).as_deref(), Some("0.1.0"), "the toolchain is {status:?}");
    }
}
