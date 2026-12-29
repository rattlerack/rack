//! rack's publication against the recorded one (testdata/publish): the seed cans, listed in an
//! index and published at the recorded times and signed with the recorded key, give the recorded
//! ledger, snapshots, signatures and release records, byte for byte.

use std::path::Path;

use rack_publish::*;
use rack_registrytest::Home;
use rack_schema::{Payload, Time};

mod seed_registry;
use seed_registry::*;

fn fixture() -> std::path::PathBuf {
    testdata().join("publish")
}

/// Makes snapshot `seq` of the registry at the recorded issue time and signs it, and checks both
/// against the recorded ones; it records the signed snapshot in the repository, as the maintainer does.
fn snapshot_as_recorded(dir: &Path, seq: i64) {
    let repo = dir.join("repo");
    let recorded = fixture().join(format!("snapshot-{seq}"));
    let recorded_payload = std::fs::read(recorded.join(PAYLOAD_FILE)).unwrap();
    let issued: Time = Payload::parse(&recorded_payload).unwrap().issued_at;
    let mut s = State::open(&repo).unwrap();
    // The recorded ledger is from before the platform list. The list that is made beside the snapshot needs Linux's file of each
    // toolchain, which is given here and not recorded.
    s.ledger.files = s.ledger.toolchains.iter().map(rack_registrytest::linux_file).collect();
    let out = dir.join(format!("snapshot-{seq}"));
    let Made { payload, platforms: list, cans } = make_snapshot(&s, seq, issued, &out).unwrap();
    assert!(payload == recorded_payload, "snapshot {seq}'s payload is not the recorded one");
    let mut written: Vec<_> = std::fs::read_dir(&out).unwrap().map(|e| e.unwrap().file_name()).collect();
    written.sort();
    assert_eq!(written, [CANS_FILE, PAYLOAD_FILE, PLATFORMS_FILE], "a snapshot writes its payload and the two lists beside it alone");
    assert!(std::fs::read(out.join(PAYLOAD_FILE)).unwrap() == payload && std::fs::read(out.join(PLATFORMS_FILE)).unwrap() == list && std::fs::read(out.join(CANS_FILE)).unwrap() == cans, "what was written is not what was made");
    let key = ed25519_dalek::SigningKey::from_bytes(&SEED);
    let previous = s.latest().map(|l| l.envelope.clone());
    let envelope = sign(&payload, &key, previous.as_deref(), rack_schema::ReviewPolicy::Required, issued).unwrap();
    assert!(envelope == std::fs::read(fixture().join(format!("{seq}.json"))).unwrap(), "snapshot {seq}'s envelope is not the recorded one");
    write_new(&repo.join(STATE_DIR).join(SNAPSHOTS_DIR).join(snapshot_file(seq)), &envelope).unwrap();
}

fn ledger_is_the_recorded_one(dir: &Path, events: usize) {
    let ledger = dir.join("repo").join(STATE_DIR).join(LEDGER_DIR);
    let names: Vec<String> = std::fs::read_dir(&ledger).unwrap().map(|e| e.unwrap().file_name().to_string_lossy().into_owned()).collect();
    assert_eq!(names.len(), events);
    for name in names {
        let want = std::fs::read(fixture().join("ledger").join(&name)).unwrap();
        assert!(std::fs::read(ledger.join(&name)).unwrap() == want, "ledger event {name} is not the recorded one");
    }
}

// The seed cans, published, give the recorded ledger; the two snapshots of it and
// their signatures, the second after a yank and chained to the first, are the recorded ones; and
// each release.json a checked build wrote is the record the catalog lists, but for its review and time.
#[test]
fn publishes_the_seeds_as_recorded() {
    let home = Home::new("publish");
    let releases = publish_seeds(home.path());
    ledger_is_the_recorded_one(home.path(), 4);
    snapshot_as_recorded(home.path(), 1);
    let recorded_catalog = Payload::parse(&std::fs::read(fixture().join("snapshot-1").join(PAYLOAD_FILE)).unwrap()).unwrap();
    assert_eq!(recorded_catalog.cans.len(), SEEDS.len());
    for record in &recorded_catalog.cans {
        // Who reviewed a release and when it is published are settled after its build.
        let mut built = rack_schema::CanRecord::parse(&releases[&record.name]).unwrap();
        assert!(!built.reviewed && record.reviewed, "{}", record.name);
        (built.reviewed, built.published_at) = (true, record.published_at);
        assert!(built == *record, "{}'s release.json is not the record the recorded catalog lists", record.name);
    }
    // A can's name need not say what it does, so a search for the plain word finds it by its description.
    for (word, want) in [("hexadecimal", &["hexbite"][..]), ("crc", &["buzztail", "tincan"]), ("packet", &["tincan"])] {
        let found: Vec<String> = rack_registry::search(&recorded_catalog, word).unwrap().cans.into_iter().map(|c| c.name).collect();
        assert_eq!(found, want, "rack search {word}");
    }
    yank(home.path());
    ledger_is_the_recorded_one(home.path(), 5);
    snapshot_as_recorded(home.path(), 2);
}
