//! rack's tests of the decision on a platform list. The catalog it stands beside has toolchains 0.1.0 and
//! 0.2.0, and the release left 1.0.0.

use ed25519_dalek::{Signer, SigningKey};
use rack_failure::Code;
use rack_schema::{Archive, Envelope, PlatformFile, PlatformProof, Platforms, ReviewPolicy, Status as RecordStatus, Time};

use super::*;

const REGISTRY_ID: &str = "3f1c2a64-7b1e-4c0d-9a55-2f6b8e9d1c42";

fn digest(c: char) -> String {
    c.to_string().repeat(64)
}

fn key() -> SigningKey {
    SigningKey::from_bytes(&[1; 32])
}

fn root() -> Root {
    Root { origin: "https://registry.example".into(), registry_id: REGISTRY_ID.into(), public_key: key().verifying_key().to_bytes(), review: ReviewPolicy::Required }
}

fn catalog(sequence: i64) -> Snapshot {
    let toolchain = |id: &str| ToolchainFact { id: id.into(), immutable: digest('1'), status: Status::Active };
    let left = CanFact { name: "left".into(), version: "1.0.0".into(), immutable: digest('2'), reviewed: true, state: Status::Active, supported: vec!["0.1.0".into()], reports: vec![] };
    Snapshot { sequence, payload_hash: sha256_hex(&sequence.to_be_bytes()), previous_hash: None, toolchains: vec![toolchain("0.1.0"), toolchain("0.2.0")], cans: vec![left] }
}

fn file(toolchain: &str, platform: &str) -> PlatformFile {
    PlatformFile {
        toolchain: toolchain.into(),
        platform: platform.into(),
        archive: Archive { url: format!("https://github.com/rattlerack/rattle/releases/download/v1/{toolchain}-{platform}.tar.gz"), sha256: digest('a'), size_bytes: 1000 },
        compiler_sha256: digest('b'),
        upstream_inputs_sha256: digest('c'),
        proof_report_sha256: digest('d'),
        created_at: Time::from_unix(1797638400),
        status: RecordStatus::Active,
        notes: String::new(),
    }
}

fn proof(platform: &str) -> PlatformProof {
    PlatformProof { name: "left".into(), version: "1.0.0".into(), toolchain: "0.1.0".into(), platform: platform.into(), report_sha256: digest('e'), report_url: "https://registry.example/left/release/1.0.0/report.json".into() }
}

fn list(sequence: i64, previous: Option<String>) -> Platforms {
    Platforms {
        registry_id: REGISTRY_ID.into(),
        sequence,
        catalog_payload_sha256: catalog(sequence).payload_hash,
        files: vec![file("0.1.0", "linux-x86_64"), file("0.1.0", "macos-arm64")],
        proofs: vec![proof("macos-arm64")],
        previous_payload_sha256: previous,
    }
}

fn payload(p: &Platforms) -> Vec<u8> {
    rack_schema::canonical(&p.value()).unwrap()
}

fn signed(k: &SigningKey, payload: &[u8]) -> Vec<u8> {
    let env = Envelope { key_id: sha256_hex(k.verifying_key().as_bytes()), payload: payload.to_vec(), signature: k.sign(payload).to_bytes().to_vec() };
    rack_schema::canonical(&env.value()).unwrap()
}

/// Takes `p` beside the catalog of `beside`, after the list 6 was taken.
fn after_six(p: &Platforms, beside: i64) -> rack_failure::Result<PlatformListing> {
    let six = accept_platforms(&root(), &signed(&key(), &payload(&list(6, None))), &catalog(6), None).unwrap().1;
    accept_platforms(&root(), &signed(&key(), &payload(p)), &catalog(beside), Some(&six)).map(|(_, l)| l)
}

fn seven() -> Platforms {
    list(7, Some(sha256_hex(&payload(&list(6, None)))))
}

#[track_caller]
fn refused(what: &str, r: rack_failure::Result<PlatformListing>, code: Code, why: PlatformReason) {
    let e = r.expect_err(what);
    assert!(e.code == code && e.to_string().ends_with(&why.to_string()), "{what}: {e}");
}

// A list goes with one catalog: neither can be served without the other, nor either turned back alone.
#[test]
fn a_platform_list_is_taken_only_beside_its_catalog() {
    assert!(after_six(&seven(), 7).is_ok());
    refused("the old list beside the new catalog", after_six(&list(6, None), 7), Code::Integrity, PlatformReason::OtherCatalog);
    refused("the new list beside the old catalog", after_six(&seven(), 6), Code::Integrity, PlatformReason::OtherCatalog);
    let mut another = seven();
    another.catalog_payload_sha256 = digest('9');
    refused("a list of another catalog with the same number", after_six(&another, 7), Code::Integrity, PlatformReason::OtherCatalog);
    refused("both turned back", after_six(&list(5, None), 5), Code::Integrity, PlatformReason::Rollback);
    let mut other_six = list(6, None);
    other_six.files.pop();
    other_six.proofs.clear();
    refused("another list of the trusted number", after_six(&other_six, 6), Code::Integrity, PlatformReason::Equivocation);
    let mut unchained = seven();
    unchained.previous_payload_sha256 = Some(digest('9'));
    refused("a list that skips the trusted one", after_six(&unchained, 7), Code::Integrity, PlatformReason::BrokenChain);
}

// What was published stays: of every platform, one that this rack does not know too.
#[test]
fn a_newer_platform_list_changes_and_drops_nothing() {
    for (what, change, why) in [
        ("a file dropped", (|p| { p.files.pop(); p.proofs.clear() }) as fn(&mut Platforms), PlatformReason::FileRemoved),
        ("a file with another digest", |p| p.files[1].archive.sha256 = digest('9'), PlatformReason::FileMutated),
        ("a proof withdrawn", |p| p.proofs.clear(), PlatformReason::ProofWithdrawn),
        ("a file of a toolchain that is not listed", |p| p.files.push(file("9.9.9", "macos-arm64")), PlatformReason::UnlistedToolchain),
        ("a proof of a release that is not listed", |p| p.proofs[0].version = "2.0.0".into(), PlatformReason::UnlistedRelease),
        ("a proof with a file that it does not have", |p| p.proofs.push(proof("windows-x86_64")), PlatformReason::UnlistedRelease),
    ] {
        let mut p = seven();
        change(&mut p);
        refused(what, after_six(&p, 7), Code::Integrity, why);
    }
    let mut more = seven();
    more.files.push(file("0.1.0", "plan9-riscv64"));
    more.files[0].status = RecordStatus::Yanked;
    let taken = after_six(&more, 7).expect("a platform that rack does not know, and a file yanked");
    assert_eq!(taken.files[2].platform, "plan9-riscv64");

    let next = |status, previous: &Platforms| {
        let mut p = list(8, Some(sha256_hex(&payload(previous))));
        p.files.push(file("0.1.0", "plan9-riscv64"));
        p.files[2].status = status;
        signed(&key(), &payload(&p))
    };
    let mut revoked = more.clone();
    revoked.files[2].status = RecordStatus::Revoked;
    let trusted = after_six(&revoked, 7).unwrap();
    let e = accept_platforms(&root(), &next(RecordStatus::Active, &revoked), &catalog(8), Some(&trusted)).unwrap_err();
    assert!(e.to_string().ends_with(&PlatformReason::FileUnrevoked.to_string()), "{e}");
    accept_platforms(&root(), &next(RecordStatus::Revoked, &revoked), &catalog(8), Some(&trusted)).unwrap();
}

#[test]
fn a_platform_list_is_the_registrys_own() {
    let bytes = payload(&list(6, None));
    let take = |envelope: &[u8]| accept_platforms(&root(), envelope, &catalog(6), None).map(|(_, l)| l);
    take(&signed(&key(), &bytes)).unwrap();
    refused("another key", take(&signed(&SigningKey::from_bytes(&[2; 32]), &bytes)), Code::Signature, PlatformReason::WrongKey);
    let mut env = Envelope::parse(&signed(&key(), &bytes)).unwrap();
    env.signature[0] ^= 1;
    refused("a changed signature", take(&rack_schema::canonical(&env.value()).unwrap()), Code::Signature, PlatformReason::BadSignature);
    let mut other = list(6, None);
    other.registry_id = "00000000-0000-4000-8000-000000000000".into();
    refused("another registry", take(&signed(&key(), &payload(&other))), Code::Signature, PlatformReason::WrongRegistry);
    // The two documents are signed with one key, and neither passes for the other.
    assert!(rack_schema::Payload::parse(&bytes).is_err(), "a platform list was read as a catalog");
}

// A file is downloaded from a GitHub release and from nowhere else, whatever a signed list says.
#[test]
fn a_file_has_its_address_on_github() {
    let good = file("0.1.0", "macos-arm64").archive.url;
    for url in [
        "https://release.rattlerack.com/rattle-toolchain/release/0.1.0/x.tar.gz".to_string(),
        good.replace("https:", "http:"),
        good.replace("github.com/", "github.com.example.org/"),
        good.replace("github.com/", "github.com:444/"),
        good.replace("github.com/", "user@github.com/"),
        good.replace("/v1/", "/../"),
        good.replace("releases/download", "raw/main"),
        format!("{good}?x"),
        format!("{good}/y"),
    ] {
        let mut p = list(6, None);
        p.files[1].archive.url = url.clone();
        assert!(Platforms::parse(&payload(&p)).unwrap_err().to_string().contains("files[1].archive.url"), "{url}");
    }
}

// Withdrawing the toolchain stops every platform's file, and withdrawing a file stops that one.
#[test]
fn a_file_is_used_only_where_its_toolchain_may_be() {
    use Status::{Active, Revoked, Yanked};
    let locked = Use::Locked(Active);
    assert_eq!(file_use(Some(Active), Some(Active), Use::Fresh), UseVerdict::Allow);
    for (t, f) in [(Yanked, Active), (Active, Yanked), (Yanked, Yanked)] {
        assert_eq!((file_use(Some(t), Some(f), Use::Fresh), file_use(Some(t), Some(f), locked)), (UseVerdict::RejectYanked, UseVerdict::AllowWithWarning), "{t:?} {f:?}");
    }
    for (t, f) in [(Revoked, Active), (Active, Revoked), (Yanked, Revoked), (Revoked, Yanked)] {
        assert_eq!(file_use(Some(t), Some(f), locked), UseVerdict::RejectRevoked, "{t:?} {f:?}");
    }
    assert_eq!(file_use(Some(Active), None, locked), UseVerdict::RejectUnknown, "a toolchain with no file for the platform");
}

// Linux's report is the catalog's own, and every other platform's is the list's: each release and toolchain has its own.
#[test]
fn a_release_is_proved_on_the_platforms_that_have_its_report() {
    let library = |version: &str, toolchains: &[&str]| {
        let of = |what: &str| toolchains.iter().map(|id| (id.to_string(), what.to_string())).collect();
        rack_schema::CanRecord { proof_report_sha256_by_toolchain: of(&digest('1')), proof_report_url_by_toolchain: of("https://registry.example/linux.json"), ..crate::store_test::release("left", version) }
    };
    let on = |version: &str, toolchain: &str, platform: &str| PlatformProof { version: version.into(), toolchain: toolchain.into(), ..proof(platform) };
    let mut l = list(6, None);
    l.proofs = vec![on("1.0.0", "0.1.0", "macos-arm64"), on("1.0.0", "0.2.0", "windows-x86_64"), on("1.0.0", "0.1.0", "linux-x86_64"), on("3.0.0", "0.1.0", "macos-arm64")];
    let parsed = rack_schema::Payload {
        registry_id: REGISTRY_ID.into(),
        sequence: 6,
        issued_at: Time::from_unix(1797638400),
        toolchains: vec![],
        cans: vec![library("1.0.0", &["0.1.0"]), library("2.0.0", &["0.1.0", "0.2.0"])],
        owners: Default::default(),
        previous_payload_sha256: None,
    };
    let c = Catalog { envelope: vec![], payload: vec![], parsed, platforms: Some(l), later: vec![] };
    let (linux, mac) = (PublishedReport { sha256: &digest('1'), url: "https://registry.example/linux.json" }, PublishedReport { sha256: &digest('e'), url: "https://registry.example/left/release/1.0.0/report.json" });
    for (version, toolchain, platform, here, platforms) in [
        ("1.0.0", "0.1.0", "linux-x86_64", Some(linux), vec!["linux-x86_64", "macos-arm64"]),
        ("1.0.0", "0.1.0", "macos-arm64", Some(mac), vec!["linux-x86_64", "macos-arm64"]),
        ("1.0.0", "0.1.0", "windows-x86_64", None, vec!["linux-x86_64", "macos-arm64"]),
        ("1.0.0", "0.2.0", "linux-x86_64", None, vec!["windows-x86_64"]),
        ("2.0.0", "0.2.0", "macos-arm64", None, vec!["linux-x86_64"]),
        ("3.0.0", "0.1.0", "macos-arm64", None, vec![]),
    ] {
        assert_eq!(c.proved("left", version, toolchain, platform), Proved { here, platforms }, "{version} with {toolchain} on {platform}");
    }
    assert_eq!(c.proved("right", "1.0.0", "0.1.0", "macos-arm64"), Proved::default());
    // A catalog that was taken without a list has Linux's alone.
    let c = Catalog { platforms: None, ..c };
    assert_eq!(c.proved("left", "1.0.0", "0.1.0", "macos-arm64"), Proved { here: None, platforms: vec!["linux-x86_64"] });
}
