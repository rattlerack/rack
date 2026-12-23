//! rack's publication against the recorded one (testdata/publish): the seed cans' submissions,
//! published at the recorded times and signed with the recorded key, give the recorded ledger,
//! snapshots, sites, signatures and release records, byte for byte.

use std::collections::BTreeMap;
use std::path::Path;

use rack_publish::*;
use rack_registrytest::Home;
use rack_schema::{Payload, Time};

mod seed_registry;
use seed_registry::*;

fn fixture() -> std::path::PathBuf {
    testdata().join("publish")
}

fn read_tree(root: &Path) -> BTreeMap<String, Vec<u8>> {
    fn walk(root: &Path, dir: &Path, out: &mut BTreeMap<String, Vec<u8>>) {
        for e in std::fs::read_dir(dir).unwrap() {
            let p = e.unwrap().path();
            if p.is_dir() {
                walk(root, &p, out);
            } else {
                out.insert(p.strip_prefix(root).unwrap().to_string_lossy().into_owned(), std::fs::read(&p).unwrap());
            }
        }
    }
    let mut out = BTreeMap::new();
    walk(root, root, &mut out);
    out
}

/// Makes snapshot `seq` of the registry at the recorded issue time and signs it, and checks both
/// against the recorded ones; it records the signed snapshot in the repository, as the maintainer does.
fn snapshot_as_recorded(dir: &Path, seq: i64) {
    let repo = dir.join("repo");
    let recorded = fixture().join(format!("snapshot-{seq}"));
    let recorded_payload = std::fs::read(recorded.join(PAYLOAD_FILE)).unwrap();
    let issued: Time = Payload::parse(&recorded_payload).unwrap().issued_at;
    let s = State::open(&repo).unwrap();
    let out = dir.join(format!("snapshot-{seq}"));
    let payload = make_snapshot(&s, seq, issued, &out).unwrap();
    assert!(payload == recorded_payload, "snapshot {seq}'s payload is not the recorded one");
    let (site, recorded_site) = (read_tree(&out.join(SITE_DIR)), read_tree(&recorded.join(SITE_DIR)));
    assert_eq!(site.keys().collect::<Vec<_>>(), recorded_site.keys().collect::<Vec<_>>(), "snapshot {seq}'s site has other files than the recorded one");
    for (path, data) in &site {
        assert!(data == &recorded_site[path], "snapshot {seq}'s {path} is not the recorded one:\n{}", String::from_utf8_lossy(data));
    }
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

// The seed cans' submissions, published, give the recorded ledger; the two snapshots of it, their
// sites and their signatures, the second after a yank and chained to the first, are the recorded ones; and
// each release.json a checked build wrote is the record the catalog lists.
#[test]
fn publishes_the_seeds_as_recorded() {
    let home = Home::new("publish");
    let releases = publish_seeds(home.path());
    ledger_is_the_recorded_one(home.path(), 4);
    snapshot_as_recorded(home.path(), 1);
    let recorded_catalog = Payload::parse(&std::fs::read(fixture().join("snapshot-1").join(PAYLOAD_FILE)).unwrap()).unwrap();
    assert_eq!(recorded_catalog.cans.len(), SEEDS.len());
    for record in &recorded_catalog.cans {
        let listed = rack_schema::canonical(&record.value()).unwrap();
        assert!(releases[&record.name] == listed, "{}'s release.json is not the record the recorded catalog lists", record.name);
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
