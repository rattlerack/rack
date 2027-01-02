//! rack's tests of the registry's promotion list: what it may say next, and that racks take all that is signed.

use ed25519_dalek::Signer;
use rack_failure::{Code, Result};
use rack_schema::{Change as Event, Envelope, LINUX_X86_64, MACOS_ARM64, PlatformFile, Promotions, Status};
use rack_trust::{Client, Place};

use crate::registry_test::{Fixture, platform_file};
use crate::*;

/// A registry whose signed catalog has toolchains 0.1.0, 0.2.0 and 0.3.0 for Linux, and the first two for a Mac.
fn registry() -> Fixture {
    let mut f = Fixture::new();
    for id in ["0.1.0", "0.2.0", "0.3.0"] {
        let now = f.tick();
        if id != "0.1.0" {
            let mut r = rack_registrytest::record(&f.toolchain.manifest.clone(), id.as_bytes(), Status::Active, now);
            (r.id, r.toolchain_module_version) = (id.into(), id.into());
            f.state.append(Event::AddToolchain(r), now).unwrap();
        }
        for platform in [LINUX_X86_64, MACOS_ARM64].iter().filter(|p| id != "0.3.0" || **p == LINUX_X86_64) {
            f.state.append(Event::AddFile(PlatformFile { toolchain: id.into(), ..platform_file(platform) }), now).unwrap();
        }
    }
    f.snapshot();
    f
}

fn made(f: &mut Fixture, change: PromotionChange) -> Result<NextPromotions> {
    let (now, out) = (f.tick(), f.temp("promotions.json"));
    let made = make_promotions(&f.state, &change, now, &out);
    assert_eq!(out.exists(), made.is_ok(), "a refused list is not written");
    made
}

fn signed(f: &Fixture, payload: &[u8]) -> Vec<u8> {
    let env = Envelope { key_id: f.state.root().key_id(), payload: payload.to_vec(), signature: f.key.sign(payload).to_bytes().to_vec() };
    rack_schema::canonical(&env.value()).unwrap()
}

fn put(f: &Fixture, number: i64, payload: &[u8]) {
    write_new(&f.repo.join(STATE_DIR).join(PROMOTIONS_DIR).join(snapshot_file(number)), &signed(f, payload)).unwrap();
}

/// Makes, signs and records the next list, and has a user's rack on each platform take it after those before it.
fn sign_next(f: &mut Fixture, change: PromotionChange) -> NextPromotions {
    let next = made(f, change).unwrap();
    std::fs::create_dir_all(f.repo.join(STATE_DIR).join(PROMOTIONS_DIR)).unwrap();
    put(f, next.number, &next.payload);
    f.reopen();
    next
}

fn promote<'a>(toolchain: &'a str, platform: &'a str) -> PromotionChange<'a> {
    PromotionChange::Promote { toolchain, platform, rack: "0.1.0" }
}

fn take_back<'a>(toolchain: &'a str, platform: &'a str) -> PromotionChange<'a> {
    PromotionChange::TakeBack { toolchain, platform, reason: "it loses proofs" }
}

const FIRST: PromotionChange = PromotionChange::First { last: "0.1.0", rack: "0.1.0" };

fn of(pairs: &[(&str, &str)]) -> Vec<(String, String)> {
    pairs.iter().map(|(p, t)| (p.to_string(), t.to_string())).collect()
}

// Each platform is promoted by itself, and racks take every list that the registry makes, one after another.
#[test]
fn racks_take_every_list_that_is_made() {
    let mut f = registry();
    let catalog = f.state.latest().unwrap().envelope.clone();
    let clients = [LINUX_X86_64, MACOS_ARM64].map(|platform| (Client::this(platform), f.client()));
    for (_, store) in &clients {
        f.taken(store, &catalog).unwrap();
    }
    for (change, want) in [
        (PromotionChange::First { last: "0.2.0", rack: "0.1.0" }, [(LINUX_X86_64, "0.2.0"), (MACOS_ARM64, "0.2.0")]),
        (promote("0.3.0", LINUX_X86_64), [(LINUX_X86_64, "0.3.0"), (MACOS_ARM64, "0.2.0")]),
        (take_back("0.3.0", LINUX_X86_64), [(LINUX_X86_64, "0.2.0"), (MACOS_ARM64, "0.2.0")]),
        (take_back("0.2.0", MACOS_ARM64), [(LINUX_X86_64, "0.2.0"), (MACOS_ARM64, "0.1.0")]),
    ] {
        let next = sign_next(&mut f, change);
        assert_eq!((&next.promoted, &promoted_now(&f.state).unwrap()), (&of(&want), &of(&want)));
        for (client, store) in &clients {
            let list = store.accept_promotions(&signed(&f, &next.payload), client).unwrap();
            let now = want.iter().find(|(p, _)| *p == client.platform).unwrap().1;
            assert_eq!(list.current().unwrap().toolchain, now, "{} by list {}", client.platform, next.number);
        }
    }
    let last = &f.state.promotions.last().unwrap().parsed;
    assert_eq!((last.number, last.promotions.len()), (4, 5), "no entry goes");
    let list = clients[0].1.accept_promotions(&signed(&f, &rack_schema::canonical(&last.value()).unwrap()), &clients[0].0).unwrap();
    assert_eq!(list.place("0.3.0"), Place::TakenBack("it loses proofs".into()));
}

#[test]
fn what_may_not_be_promoted_or_taken_back_is_refused_by_name() {
    let mut f = registry();
    let refused = |f: &mut Fixture, change: PromotionChange, code: Code, says: &str| {
        let what = format!("{change:?}");
        let e = made(f, change).expect_err(&what);
        assert!(e.code == code && e.to_string().contains(says), "{what}: {e}");
    };
    refused(&mut f, promote("0.2.0", LINUX_X86_64), Code::Policy, "the registry has no promotion list yet");
    refused(&mut f, PromotionChange::First { last: "0.9.0", rack: "0.1.0" }, Code::Policy, "the signed catalog has no active toolchain 0.9.0");
    sign_next(&mut f, FIRST);
    refused(&mut f, FIRST, Code::Policy, "the registry has its first promotion list");
    let no_file = "the signed catalog and its platform list have no active file of the toolchain there";
    for (toolchain, platform) in [("0.9.0", LINUX_X86_64), ("0.3.0", MACOS_ARM64), ("0.2.0", "plan9-riscv64")] {
        refused(&mut f, promote(toolchain, platform), Code::Policy, &format!("toolchain {toolchain} is not promoted for {platform}: {no_file}"));
    }
    refused(&mut f, promote("0.1.0", LINUX_X86_64), Code::Policy, "toolchain 0.1.0 is not promoted for linux-x86_64: it is not newer than the one that is promoted there, 0.1.0");
    refused(&mut f, take_back("0.2.0", LINUX_X86_64), Code::Policy, "toolchain 0.2.0 is not taken back for linux-x86_64: it is not promoted there, or was taken back");
    refused(&mut f, take_back("0.1.0", LINUX_X86_64), Code::Policy, "toolchain 0.1.0 is not taken back for linux-x86_64: no toolchain that was promoted there before could take its place");
    sign_next(&mut f, promote("0.2.0", LINUX_X86_64));
    for (change, field) in [
        (PromotionChange::Promote { toolchain: "0.3.0", platform: LINUX_X86_64, rack: "latest" }, "rack: \"latest\""),
        (PromotionChange::Promote { toolchain: "0.3", platform: LINUX_X86_64, rack: "0.1.0" }, "toolchain: \"0.3\""),
        (PromotionChange::TakeBack { toolchain: "0.2.0", platform: LINUX_X86_64, reason: "a\nb" }, "takenBack: has a control character"),
        (PromotionChange::TakeBack { toolchain: "0.2.0", platform: LINUX_X86_64, reason: &"x".repeat(513) }, "takenBack: has 513 characters"),
    ] {
        refused(&mut f, change, Code::InvalidArgument, field);
    }
    // A toolchain that was withdrawn since the catalog was signed has to be in a signed catalog to count.
    let now = f.tick();
    set_toolchain(&mut f.reg.state, "0.3.0", Status::Yanked, "slow", now).unwrap();
    f.snapshot();
    refused(&mut f, promote("0.3.0", LINUX_X86_64), Code::Policy, no_file);
}

// What is signed here is read as racks read it, one list after another: none that they would refuse stays unseen, nor is one followed that this rack does
// not understand.
#[test]
fn a_signed_list_that_racks_would_refuse_is_found() {
    type Change = fn(&mut Promotions);
    let cases: [(&str, Change, &str); 6] = [
        ("an entry changed", |l| l.promotions[0].rack = "0.2.0".into(), "a rack on linux-x86_64 would refuse it: it changes a promotion, or its place, in the trusted one"),
        ("an entry dropped", |l| l.promotions.truncate(1), "it drops a promotion that the trusted one has"),
        ("another before it", |l| l.previous_payload_sha256 = Some("0".repeat(64)), "it does not chain to the trusted one"),
        ("a file that is not listed for a Mac", |l| { let e = rack_schema::Promotion::new(MACOS_ARM64, "0.3.0", "0.1.0", l.issued_at).unwrap(); l.promotions.push(e); }, "a rack on macos-arm64 would refuse it"),
        ("a catalog that is not here", |l| l.catalog_sequence = 9, "it was made with catalog 9, which is not signed here"),
        ("a need that this rack lacks", |l| l.needs.push("feathers".into()), "it needs what this rack does not understand (feathers)"),
    ];
    for (what, change, says) in cases {
        let mut f = registry();
        sign_next(&mut f, FIRST);
        let next = made(&mut f, promote("0.2.0", LINUX_X86_64)).unwrap();
        let mut list = Promotions::parse(&next.payload).unwrap();
        change(&mut list);
        put(&f, 2, &rack_schema::canonical(&list.value()).unwrap());
        let e = State::open(&f.repo).expect_err(what);
        assert!(e.code == Code::Integrity && e.to_string().contains("signed promotion list 2.json is not valid") && e.to_string().contains(says), "{what}: {e}");
    }
}

// A list that somebody else signed, that is another registry's or that lies under another number is none of this registry's.
#[test]
fn a_list_that_is_not_this_registrys_is_found() {
    let mut f = registry();
    let next = made(&mut f, FIRST).unwrap();
    let file = f.repo.join(STATE_DIR).join(PROMOTIONS_DIR).join(snapshot_file(1));
    std::fs::create_dir_all(file.parent().unwrap()).unwrap();
    let refused = |envelope: Vec<u8>, says: &str| {
        std::fs::write(&file, envelope).unwrap();
        let e = State::open(&f.repo).expect_err(says);
        assert!(e.code == Code::Integrity && e.to_string().contains(says), "{e}");
    };
    let mut bad = Envelope::parse(&signed(&f, &next.payload)).unwrap();
    bad.signature[0] ^= 1;
    refused(rack_schema::canonical(&bad.value()).unwrap(), "its signature does not verify with the registry's key");
    let with = |change: fn(&mut Promotions)| {
        let mut list = Promotions::parse(&next.payload).unwrap();
        change(&mut list);
        signed(&f, &rack_schema::canonical(&list.value()).unwrap())
    };
    refused(with(|l| (l.number, l.previous_payload_sha256) = (2, Some("0".repeat(64)))), "it says that it is list 2, and list 1 comes here");
    refused(with(|l| l.registry_id = "00000000-0000-4000-8000-000000000000".into()), &format!("it is of registry 00000000-0000-4000-8000-000000000000, and this is {}", f.state.config.registry_id));
}

// The command that signs reads the list as racks do, so it signs none that they would refuse, nor one that is not the next of this registry.
#[test]
fn nothing_is_signed_that_racks_would_refuse() {
    let mut f = registry();
    let first = made(&mut f, FIRST).unwrap();
    let read = |f: &Fixture, dir: &str| std::fs::read(f.repo.join(STATE_DIR).join(dir).join("1.json")).unwrap();
    let (catalog, platforms) = (read(&f, SNAPSHOTS_DIR), read(&f, PLATFORMS_DIR));
    let sign = |f: &Fixture, list: &[u8], previous: Option<&[u8]>| sign_promotions(list, &f.key, (&catalog, &platforms), previous);
    let one = sign(&f, &first.payload, None).unwrap();
    assert_eq!(one, signed(&f, &first.payload), "what it signs is the payload as it is");
    sign_next(&mut f, FIRST);
    let before = read(&f, PROMOTIONS_DIR);
    let next = made(&mut f, promote("0.2.0", LINUX_X86_64)).unwrap();
    assert!(sign(&f, &next.payload, Some(&before)).is_ok());
    assert!(sign(&f, &next.payload, None).unwrap_err().to_string().contains("the promotion list follows another: give the signed one it follows"));
    type Change = fn(&mut Promotions);
    let cases: [(Change, &str); 8] = [
        (|l| l.promotions[0].rack = "0.2.0".into(), "a rack on linux-x86_64 would refuse it: it changes a promotion"),
        (|l| l.promotions.truncate(1), "it drops a promotion that the trusted one has"),
        (|l| l.previous_payload_sha256 = Some("0".repeat(64)), "it does not chain to the trusted one"),
        (|l| l.promotions[0].platform = "Linux".into(), "the promotion list is invalid: promotions[0].platform"),
        (|l| l.number = 3, "the promotion list has number 3, which is not the next"),
        (|l| l.registry_id = "00000000-0000-4000-8000-000000000000".into(), "of another registry than the catalog"),
        (|l| l.catalog_sequence = 2, "the promotion list was made with catalog 2, and catalog 1 is given"),
        (|l| l.needs.push("feathers".into()), "it needs what this rack does not understand (feathers)"),
    ];
    for (change, says) in cases {
        let mut list = Promotions::parse(&next.payload).unwrap();
        change(&mut list);
        let e = sign(&f, &rack_schema::canonical(&list.value()).unwrap(), Some(&before)).expect_err(says);
        assert!(e.to_string().contains(says), "{says}: {e}");
    }
}
