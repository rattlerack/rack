use std::collections::BTreeSet;
use std::fs::{self, File};
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime};

use rack_failure::Code;
use rack_progress::{Event, Listener, Progress};
use rack_registrytest::Home;
use rack_transport::sha256_hex;

use crate::proofs::{Counts, Moved, Origin, Report, Room, Step, Store, fetch_published, left_by_steps, pack_release, takes_results};

const WAIT: Duration = Duration::from_millis(50);

fn toolchain() -> String {
    sha256_hex(b"a toolchain's archive")
}

fn installed() -> BTreeSet<String> {
    [toolchain()].into()
}

pub(crate) fn key(n: u32) -> String {
    sha256_hex(format!("step {n}").as_bytes())
}

fn plenty() -> rack_failure::Result<Room> {
    Ok(Room { cap: 1 << 30, need: 0, free: 1 << 40, held: 0 })
}

/// A record as Rattle's rules write one, with the key it should hold.
pub(crate) fn record(inside: &str, theorem: &[u8]) -> Vec<u8> {
    let mut tar = tar::Builder::new(Vec::new());
    for (name, data) in [("lib.theorem", theorem), ("key", format!("{inside}\n").as_bytes())] {
        let mut h = tar::Header::new_gnu();
        h.set_size(data.len() as u64);
        h.set_mode(0o644);
        tar.append_data(&mut h, name, data).unwrap();
    }
    tar.into_inner().unwrap()
}

/// A record with a link in it, which could lead out of the folder it is unpacked in.
fn record_with_link(inside: &str) -> Vec<u8> {
    let mut tar = tar::Builder::new(record(inside, b"t"));
    // Goes on after the first archive's members, over its end.
    let data = tar.get_mut();
    data.truncate(data.len() - 1024);
    let mut h = tar::Header::new_gnu();
    h.set_entry_type(tar::EntryType::Symlink);
    h.set_size(0);
    tar.append_link(&mut h, "lib.typing", "/scratch/elsewhere").unwrap();
    tar.into_inner().unwrap()
}

/// Keeps what the user is told.
struct Told(Arc<Mutex<Vec<String>>>);

impl Listener for Told {
    fn hear(&self, event: Event) {
        if let Event::Note(text) | Event::Warning(text) = event {
            self.0.lock().unwrap().push(text);
        }
    }
}

struct Fixture {
    home: Home,
    store: Store,
    /// The notes and warnings.
    said: Arc<Mutex<Vec<String>>>,
}

impl Fixture {
    fn new(name: &str) -> Fixture {
        let home = Home::new(name);
        let store = Store::new(home.path().join("proofs"), WAIT);
        Fixture { home, store, said: Arc::default() }
    }

    /// Files as a run leaves its records.
    fn made(&self, records: &[(String, Vec<u8>)]) -> Vec<PathBuf> {
        let dir = self.home.path().join("made");
        fs::create_dir_all(&dir).unwrap();
        records
            .iter()
            .map(|(key, data)| {
                let path = dir.join(format!("{key}.tar"));
                fs::write(&path, data).unwrap();
                path
            })
            .collect()
    }

    fn add(&self, keys: &[u32]) {
        let records: Vec<_> = keys.iter().map(|n| (key(*n), record(&key(*n), b"proved"))).collect();
        assert_eq!(self.store.add(&toolchain(), &self.made(&records), &plenty, &self.progress()).unwrap(), keys.len());
    }

    fn progress(&self) -> Progress {
        Progress::to(Told(self.said.clone()))
    }

    fn at(&self, origin: Origin, n: u32) -> PathBuf {
        self.home.path().join("proofs").join(toolchain()).join(origin.folder()).join(format!("{}.tar", key(n)))
    }

    fn give(&self) -> rack_failure::Result<Vec<PathBuf>> {
        self.store.give(&toolchain(), &self.progress()).map(|u| u.folders.clone())
    }

    fn export(&self, keys: &[u32]) -> (PathBuf, Moved) {
        let out = self.home.path().join("results.tar.gz");
        let moved = self.store.export(&toolchain(), &keys.iter().map(|n| key(*n)).collect(), &out, &self.progress()).unwrap();
        (out, moved)
    }

    fn records(&self) -> usize {
        fn count(dir: &Path) -> usize {
            fs::read_dir(dir).map_or(0, |d| d.flatten().map(|e| if e.path().is_dir() { count(&e.path()) } else { usize::from(e.path().extension().is_some_and(|x| x == "tar")) }).sum())
        }
        count(&self.home.path().join("proofs"))
    }
}

/// Writes other bytes of the same length in place, and sets the modification time back.
fn change_in_place(file: &Path) {
    let before = fs::metadata(file).unwrap().modified().unwrap();
    let mut data = fs::read(file).unwrap();
    data[600] ^= 1;
    fs::write(file, data).unwrap();
    File::options().write(true).open(file).unwrap().set_modified(before).unwrap();
}

#[test]
fn results_are_kept_privately_and_given_to_a_run() {
    let f = Fixture::new("proofs-kept");
    f.add(&[1, 2]);
    let folders = f.give().unwrap();
    assert_eq!(folders, [Origin::Own, Origin::Imported, Origin::Published].map(|o| f.at(o, 1).parent().unwrap().to_path_buf()));
    assert_eq!(fs::read(f.at(Origin::Own, 1)).unwrap(), record(&key(1), b"proved"));
    assert_eq!(fs::metadata(f.at(Origin::Own, 1)).unwrap().permissions().mode() & 0o777, 0o600);
    assert_eq!(fs::metadata(&folders[0]).unwrap().permissions().mode() & 0o777, 0o700);
    assert!(f.said.lock().unwrap().is_empty());
    // One that is there is not written again.
    let again = f.made(&[(key(1), record(&key(1), b"other bytes"))]);
    assert_eq!(f.store.add(&toolchain(), &again, &plenty, &f.progress()).unwrap(), 0);
    assert_eq!(fs::read(f.at(Origin::Own, 1)).unwrap(), record(&key(1), b"proved"));
}

// The clock that marks changes moves in ticks: a change in the tick in which a record was put or
// checked leaves its stamp as it was, and must be found all the same. Later ones show in the stamp.
#[test]
fn a_change_is_found_however_soon_it_comes() {
    let f = Fixture::new("proofs-tick");
    for (n, wait) in [(1, 0), (2, 0), (3, 40), (4, 40)] {
        f.add(&[n]);
        std::thread::sleep(Duration::from_millis(wait));
        if n % 2 == 0 {
            f.give().unwrap();
        }
        change_in_place(&f.at(Origin::Own, n));
        f.give().unwrap();
        assert!(!f.at(Origin::Own, n).exists(), "record {n}, changed {wait} ms after it was put");
    }
}

#[test]
fn a_damaged_or_unfinished_result_goes_and_is_told() {
    let f = Fixture::new("proofs-damaged");
    f.add(&[1, 2, 3]);
    change_in_place(&f.at(Origin::Own, 1));
    fs::remove_file(f.at(Origin::Own, 2).with_extension("json")).unwrap();
    f.give().unwrap();
    assert!(!f.at(Origin::Own, 1).exists() && !f.at(Origin::Own, 2).exists() && f.at(Origin::Own, 3).exists());
    let said = f.said.lock().unwrap();
    assert!(said.len() == 2 && said.iter().any(|l| l.contains(&key(1)) && l.contains("damaged")) && said.iter().any(|l| l.contains(&key(2)) && l.contains("unfinished")), "{said:?}");
}

// After a copy or a restore the stamps differ, and the files are read whole.
#[test]
fn a_copied_store_is_read_whole_and_used() {
    let f = Fixture::new("proofs-copied");
    f.add(&[1]);
    let (own, was) = (f.at(Origin::Own, 1), f.home.path().join("was"));
    fs::copy(&own, &was).unwrap();
    fs::remove_file(&own).unwrap();
    fs::copy(&was, &own).unwrap();
    f.give().unwrap();
    assert!(own.exists() && f.said.lock().unwrap().is_empty());
}

#[test]
fn a_result_under_another_key_is_an_error_that_names_it() {
    let f = Fixture::new("proofs-misnamed");
    f.add(&[1]);
    // The whole record and its seal, moved to another key's place.
    for ext in ["tar", "json"] {
        fs::rename(f.at(Origin::Own, 1).with_extension(ext), f.at(Origin::Own, 2).with_extension(ext)).unwrap();
    }
    let e = f.give().unwrap_err();
    assert!(e.code == Code::Integrity && e.to_string().contains(&key(2)) && e.to_string().contains("another key"), "{e}");
    assert!(f.at(Origin::Own, 2).exists(), "it is left for its owner to look at");

    // And one whose seal was written for its new name: only the key inside tells.
    let seal = f.at(Origin::Own, 2).with_extension("json");
    let text = fs::read_to_string(&seal).unwrap().replace(&key(1), &key(2));
    let mut v: serde_json::Value = serde_json::from_str(&text).unwrap();
    v["boot"] = "another boot".into();
    fs::write(&seal, v.to_string()).unwrap();
    let e = f.give().unwrap_err();
    assert!(e.code == Code::Integrity && e.to_string().contains(&key(2)) && e.to_string().contains("another key"), "{e}");
}

#[test]
fn a_run_leaves_only_records_of_their_own_key() {
    let f = Fixture::new("proofs-left");
    for (data, why) in [(record(&key(2), b"proved"), "another key"), (record_with_link(&key(1)), "plain files")] {
        let e = f.store.add(&toolchain(), &f.made(&[(key(1), data)]), &plenty, &f.progress()).unwrap_err();
        assert!(e.code == Code::Integrity && e.to_string().contains(why) && e.to_string().contains(&key(1)), "{e}");
    }
    assert_eq!(f.records(), 0);
}

#[test]
fn the_least_recently_used_give_way() {
    let f = Fixture::new("proofs-room");
    f.add(&[1, 2, 3]);
    let ago = |n: u32, secs: u64| {
        let seal = f.at(Origin::Own, n).with_extension("json");
        File::options().write(true).open(seal).unwrap().set_modified(SystemTime::now() - Duration::from_secs(secs)).unwrap();
    };
    ago(1, 300);
    ago(2, 200);
    ago(3, 100);
    f.store.took(&toolchain(), &[(Origin::Own, key(1))]).unwrap();
    let size = record(&key(1), b"proved").len() as u64;
    let room = move || Ok(Room { cap: 3 * size, need: 0, free: 1 << 40, held: 0 });
    let new = f.made(&[(key(4), record(&key(4), b"proved"))]);

    // While another run uses the store nothing goes, and what finds no room is not kept.
    let using = f.store.give(&toolchain(), &f.progress()).unwrap();
    assert_eq!(f.store.add(&toolchain(), &new, &room, &f.progress()).unwrap(), 0);
    assert!(f.said.lock().unwrap().iter().any(|l| l.contains("no room to keep 1 of 1")), "{:?}", f.said.lock().unwrap());
    assert_eq!(f.records(), 3);
    drop(using);

    assert_eq!(f.store.add(&toolchain(), &new, &room, &f.progress()).unwrap(), 1);
    let there = [1, 2, 3, 4].map(|n| f.at(Origin::Own, n).exists());
    assert_eq!(there, [true, false, true, true], "the second was used least recently");
}

// The room that rack asks of a host comes first: the store shrinks to leave it, and a full disk
// keeps nothing and fails nothing.
#[test]
fn the_store_leaves_the_room_that_rack_needs() {
    let f = Fixture::new("proofs-disk");
    f.add(&[1, 2]);
    let size = record(&key(1), b"proved").len() as u64;
    let new = f.made(&[(key(3), record(&key(3), b"proved"))]);
    let room = |free: u64| move || Ok(Room { cap: 1 << 30, need: 100 * size, free, held: 90 * size });
    // With the two that are there: 90 + 2 + 9 = 101 sizes, so one may stay.
    assert_eq!(f.store.add(&toolchain(), &new, &room(9 * size), &f.progress()).unwrap(), 1);
    assert!(f.records() == 1 && f.at(Origin::Own, 3).exists());
    let new = f.made(&[(key(4), record(&key(4), b"proved"))]);
    assert_eq!(f.store.add(&toolchain(), &new, &room(0), &f.progress()).unwrap(), 0);
    assert!(f.records() == 0 && f.said.lock().unwrap().iter().any(|l| l.contains("no room to keep")));
}

#[test]
fn exported_results_are_imported_on_another_machine() {
    let (a, b) = (Fixture::new("proofs-from"), Fixture::new("proofs-to"));
    a.add(&[1, 2, 3]);
    let (file, sent) = a.export(&[1, 2]);
    assert_eq!((sent.records, sent.toolchain_archive_sha256.clone()), (2, toolchain()));
    assert_eq!(sent.sha256, sha256_hex(&fs::read(&file).unwrap()));
    let got = b.store.import(&file, Some(&sent.sha256), &installed(), &plenty).unwrap();
    assert_eq!(got, sent);
    b.give().unwrap();
    for n in [1, 2] {
        assert_eq!(fs::read(b.at(Origin::Imported, n)).unwrap(), fs::read(a.at(Origin::Own, n)).unwrap());
    }
    assert!(b.said.lock().unwrap().is_empty() && b.records() == 2);

    // What was imported can be taken back, and what was proved here stays.
    b.add(&[3]);
    b.store.remove(true).unwrap();
    assert!(!b.at(Origin::Imported, 1).exists() && b.at(Origin::Own, 3).exists());
    b.store.remove(false).unwrap();
    assert_eq!(b.records(), 0);
}

/// The members of an exported file, by name.
type Members = Vec<(String, Vec<u8>)>;

/// Writes a file as an export does, from its members.
pub(crate) fn bundle(path: &Path, members: &[(String, Vec<u8>)]) {
    let mut tar = tar::Builder::new(flate2::write::GzEncoder::new(File::create(path).unwrap(), flate2::Compression::fast()));
    for (name, data) in members {
        let mut h = tar::Header::new_gnu();
        h.set_size(data.len() as u64);
        h.set_mode(0o644);
        tar.append_data(&mut h, name, data.as_slice()).unwrap();
    }
    tar.into_inner().unwrap().finish().unwrap();
}

pub(crate) fn index(toolchain: &str, records: &[(String, &[u8])]) -> (String, Vec<u8>) {
    let records: Vec<_> = records.iter().map(|(key, data)| serde_json::json!({"key": key, "sha256": sha256_hex(data), "size": data.len()})).collect();
    ("index.json".into(), serde_json::json!({"schema": 1, "toolchainArchiveSha256": toolchain, "records": records}).to_string().into_bytes())
}

#[test]
fn an_import_with_any_fault_is_refused_whole_and_says_which() {
    let f = Fixture::new("proofs-refused");
    let file = f.home.path().join("results.tar.gz");
    let good = record(&key(1), b"proved");
    let one = (format!("{}.tar", key(1)), good.clone());
    let two = |data: Vec<u8>| (format!("{}.tar", key(2)), data);
    let other_toolchain = sha256_hex(b"another toolchain's archive");
    let (wrong_key, link, right) = (record(&key(3), b"proved"), record_with_link(&key(2)), record(&key(2), b"proved"));
    let listed = |second: &[u8]| index(&toolchain(), &[(key(1), &good), (key(2), second)]);
    let cases: Vec<(&str, Members, Vec<String>)> = vec![
        ("another toolchain", vec![index(&other_toolchain, &[(key(1), &good)]), one.clone()], vec![other_toolchain.clone(), toolchain()]),
        ("other bytes", vec![listed(&right), one.clone(), two(record(&key(2), b"forged"))], vec![key(2), "not those its index lists".into()]),
        ("a missing record", vec![listed(&right), one.clone()], vec![key(2), "not those its index lists".into()]),
        ("another key inside", vec![listed(&wrong_key), one.clone(), two(wrong_key.clone())], vec![key(2), "another key".into()]),
        ("a link inside", vec![listed(&link), one.clone(), two(link.clone())], vec![key(2), "plain files".into()]),
        ("an unlisted file", vec![listed(&right), one.clone(), two(right.clone()), ("extra".into(), vec![1])], vec!["holds extra".into()]),
        ("no index", vec![one.clone()], vec!["has no index.json".into()]),
        ("a name that leaves the folder", vec![index(&toolchain(), &[("../x".into(), &good)]), one.clone()], vec!["../x".into(), "no digest".into()]),
    ];
    for (what, members, want) in cases {
        bundle(&file, &members);
        let e = f.store.import(&file, None, &installed(), &plenty).unwrap_err();
        assert!(e.code == Code::Integrity && want.iter().all(|w| e.to_string().contains(w.as_str())), "{what}: {e}");
        assert_eq!(f.records(), 0, "{what}: something was taken");
    }
    // The file itself is not the one asked for: both digests are named.
    bundle(&file, &[index(&toolchain(), &[(key(1), &good)]), one.clone()]);
    let (asked, is) = (sha256_hex(b"asked"), sha256_hex(&fs::read(&file).unwrap()));
    let e = f.store.import(&file, Some(&asked), &installed(), &plenty).unwrap_err();
    assert!(e.code == Code::Integrity && e.to_string().contains(&asked) && e.to_string().contains(&is), "{e}");
    // The same file, asked for by its digest, is taken.
    f.store.import(&file, Some(&is), &installed(), &plenty).unwrap();
    assert_eq!(f.records(), 1);
}

#[test]
fn an_import_that_finds_no_room_takes_nothing() {
    let (a, b) = (Fixture::new("proofs-big"), Fixture::new("proofs-small"));
    a.add(&[1, 2]);
    b.add(&[3]);
    let (file, _) = a.export(&[1, 2]);
    let size = record(&key(1), b"proved").len() as u64;
    let e = b.store.import(&file, None, &installed(), &|| Ok(Room { cap: size, need: 0, free: 1 << 40, held: 0 })).unwrap_err();
    assert!(e.code == Code::Io && e.to_string().contains("there is room for"), "{e}");
    assert!(b.records() == 1 && b.at(Origin::Own, 3).exists());
}

#[test]
fn an_export_needs_every_result_and_a_new_file() {
    let f = Fixture::new("proofs-export");
    f.add(&[1]);
    let out = f.home.path().join("out.tar.gz");
    let e = f.store.export(&toolchain(), &[key(1), key(2)].into(), &out, &f.progress()).unwrap_err();
    assert!(e.code == Code::CacheMiss && e.to_string().contains(&key(2)) && !out.exists(), "{e}");
    fs::write(&out, "mine").unwrap();
    let e = f.store.export(&toolchain(), &[key(1)].into(), &out, &f.progress()).unwrap_err();
    assert!(e.code == Code::InvalidArgument && e.to_string().contains("is there already") && fs::read(&out).unwrap() == b"mine", "{e}");
    // Nor is a link followed to a file that is not there yet.
    let (link, to) = (f.home.path().join("link.tar.gz"), f.home.path().join("elsewhere"));
    std::os::unix::fs::symlink(&to, &link).unwrap();
    let e = f.store.export(&toolchain(), &[key(1)].into(), &link, &f.progress()).unwrap_err();
    assert!(e.code == Code::InvalidArgument && !to.exists(), "{e}");
    let below = out.join("below");
    let e = f.store.export(&toolchain(), &[key(1)].into(), &below, &f.progress()).unwrap_err();
    assert!(e.code == Code::Io && e.to_string().contains(&format!("--out {}", below.display())), "{e}");
}

#[test]
fn pruning_forgets_the_results_of_toolchains_that_are_gone() {
    let f = Fixture::new("proofs-prune");
    f.add(&[1]);
    assert_eq!(f.store.prune(&installed()).unwrap().removed_bytes, 0);
    assert_eq!(f.records(), 1);
    let using = f.store.give(&toolchain(), &f.progress()).unwrap();
    assert_eq!(f.store.prune(&BTreeSet::new()).unwrap().removed_bytes, 0, "a run is using it");
    drop(using);
    assert!(f.store.prune(&BTreeSet::new()).unwrap().removed_bytes > 0);
    assert_eq!(f.records(), 0);
}

/// A record that holds these outputs, each with its name for its content.
pub(crate) fn record_of(key: &str, outputs: &[&str]) -> Vec<u8> {
    let mut tar = tar::Builder::new(Vec::new());
    for (name, data) in outputs.iter().map(|o| (*o, o.to_string())).chain([("key", format!("{key}\n"))]) {
        let mut h = tar::Header::new_gnu();
        h.set_size(data.len() as u64);
        h.set_mode(0o644);
        tar.append_data(&mut h, name, data.as_bytes()).unwrap();
    }
    tar.into_inner().unwrap()
}

/// Lays out what proof steps left, by path, and reads it.
fn left(home: &Home, files: &[(String, Vec<u8>)]) -> rack_failure::Result<(Vec<Step>, Vec<PathBuf>)> {
    let dir = home.path().join("gathered");
    rack_project::remove_tree(&dir).unwrap();
    for (path, data) in files {
        let path = dir.join(path);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, data).unwrap();
    }
    left_by_steps(&dir, true)
}

#[test]
fn what_steps_leave_is_read_by_step() {
    let home = Home::new("proofs-steps");
    let contracts = ["wire.contracts", "wire.contracts.below", "wire.contracts.layouts", "wire.contracts.records"];
    let (steps, made) = left(
        &home,
        &[
            (format!("external/can.wire+/wire.contracts.record/{}.tar", key(1)), record_of(&key(1), &contracts)),
            (format!("external/can.wire+/wire.theorem.record/{}.taken", key(2)), b"/given/own\n".to_vec()),
            (format!("app.tests.theorem.record/{}.taken", key(3)), b"/given/imported\n".to_vec()),
            (format!("app.theorem.record/{}.tar", key(4)), record_of(&key(4), &["app.theorem"])),
        ],
    )
    .unwrap();
    let step = |step: &str, n: u32, taken| Step { step: step.into(), key: key(n), taken };
    assert_eq!(
        steps,
        [
            step("//:app.tests.theorem", 3, Some(Origin::Imported)),
            step("//:app.theorem", 4, None),
            step("@wire//:wire.contracts", 1, None),
            step("@wire//:wire.theorem", 2, Some(Origin::Own)),
        ]
    );
    let names: BTreeSet<String> = made.iter().map(|p| p.file_name().unwrap().to_string_lossy().into_owned()).collect();
    assert_eq!(names, [format!("{}.tar", key(1)), format!("{}.tar", key(4))].into());
    assert_eq!(Report { schema: 1, toolchain_archive_sha256: toolchain(), steps, not_proved: vec![], tests_not_proved: vec![] }.counts(), Counts { proved: 2, taken: 2, imported: 1, published: 0 });
    // A build with no proof step left nothing, and a step that failed an empty folder.
    assert_eq!(left(&home, &[]).unwrap(), (vec![], vec![]));
    fs::create_dir_all(home.path().join("gathered/app.theorem.record")).unwrap();
    assert_eq!(left_by_steps(&home.path().join("gathered"), true).unwrap(), (vec![], vec![]));
}

// Whatever wrote into a step's folder, a record goes no further unless it holds that step's own
// outputs.
#[test]
fn a_record_with_another_steps_outputs_is_refused() {
    let home = Home::new("proofs-others");
    let at = |name: &str| format!("external/can.wire+/wire.theorem.record/{name}");
    let tar = |outputs: &[&str]| vec![(at(&format!("{}.tar", key(1))), record_of(&key(1), outputs))];
    let two = vec![(at(&format!("{}.tar", key(1))), record_of(&key(1), &["wire.theorem"])), (at(&format!("{}.tar", key(2))), record_of(&key(2), &["wire.theorem"]))];
    for (what, files, why) in [
        ("another crate's", tar(&["wire.theorem", "left.theorem"]), "holds left.theorem, another step's"),
        ("a name that only starts alike", tar(&["wire.theorem", "wire.theorems"]), "holds wire.theorems, another step's"),
        ("its own missing", tar(&["wire.theorem.below"]), "does not hold wire.theorem"),
        ("two records", two, "left 2 files"),
        ("no key", vec![(at("x.tar"), record_of("x", &["wire.theorem"]))], "is no key"),
        ("a folder it was not given", vec![(at(&format!("{}.taken", key(1))), b"/scratch/mine\n".to_vec())], "/scratch/mine"),
        ("something else", vec![(at(&format!("{}.sh", key(1))), vec![])], "left"),
    ] {
        let e = left(&home, &files).unwrap_err();
        assert!(e.code == Code::Integrity && e.to_string().contains(why) && e.to_string().contains("@wire//:wire.theorem"), "{what}: {e}");
    }
}

#[test]
fn a_toolchain_without_the_option_is_told_of_once() {
    let mut m = crate::generation_toolchain("0.1.0");
    m.bazel.build_flags = vec!["--define=checked=take".into()];
    assert!(!takes_results(&m));
    m.bazel.build_flags.push("--define=reuse=off".into());
    assert!(takes_results(&m));
    let f = Fixture::new("proofs-told");
    let other = sha256_hex(b"another toolchain's archive");
    let told = [f.store.first_told(&toolchain()), f.store.first_told(&toolchain()), f.store.first_told(&other)].map(|t| t.unwrap());
    assert_eq!(told, [true, false, true]);
    // A toolchain that is gone, and comes back, is new.
    f.store.prune(&BTreeSet::new()).unwrap();
    assert!(f.store.first_told(&toolchain()).unwrap());
}

/// Packs what a checked build of `wire` left: its own steps' records, and those of a can below it,
/// which has its own. Each record is as `make` gives it for its key.
fn packed(home: &Home, make: &dyn Fn(&str, &[&str]) -> Vec<u8>) -> rack_failure::Result<Vec<u8>> {
    packed_with(&toolchain(), home, make)
}

/// [`packed`], with the toolchain whose archive has this digest.
fn packed_with(toolchain: &str, home: &Home, make: &dyn Fn(&str, &[&str]) -> Vec<u8>) -> rack_failure::Result<Vec<u8>> {
    let run = home.path().join("run");
    rack_project::remove_tree(&run).unwrap();
    for (folder, n, output) in [("", 1, "wire.contracts"), ("", 2, "wire.theorem"), ("external/can.base+/", 3, "base.theorem")] {
        let dir = run.join(format!("gathered/{folder}{output}.record"));
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join(format!("{}.tar", key(n))), make(&key(n), &[output])).unwrap();
    }
    let out = home.path().join("packed.tar.gz");
    let _ = fs::remove_file(&out);
    assert!(pack_release(toolchain, &|step| step.starts_with("//"), left_by_steps(&run.join("gathered"), true)?, &out, &Default::default())?);
    Ok(fs::read(out).unwrap())
}

#[test]
fn a_release_has_its_own_steps_alone_and_the_same_bytes_each_time() {
    let home = Home::new("proofs-pack");
    let data = packed(&home, &record_of).unwrap();
    assert_eq!(packed(&home, &record_of).unwrap(), data, "the same records packed twice differ");
    let mut names: Vec<String> = Vec::new();
    for entry in tar::Archive::new(flate2::read::GzDecoder::new(&data[..])).entries().unwrap() {
        names.push(entry.unwrap().path().unwrap().to_string_lossy().into_owned());
    }
    names[1..].sort();
    let mut want = vec![format!("{}.tar", key(1)), format!("{}.tar", key(2))];
    want.sort();
    want.insert(0, "index.json".into());
    assert_eq!(names, want, "the can below it has results of its own");
    // The proof of the crate with its tests is among them: whoever uses the can proves no test of it.
    let run = home.path().join("run");
    let tests = run.join("gathered/wire.tests.theorem.record");
    fs::create_dir_all(&tests).unwrap();
    fs::write(tests.join(format!("{}.tar", key(4))), record_of(&key(4), &["wire.tests.theorem"])).unwrap();
    let out = home.path().join("with-tests.tar.gz");
    assert!(pack_release(&toolchain(), &|step| step.starts_with("//"), left_by_steps(&run.join("gathered"), true).unwrap(), &out, &Default::default()).unwrap());
    let entries = tar::Archive::new(flate2::read::GzDecoder::new(fs::File::open(&out).unwrap())).entries().unwrap().map(|e| e.unwrap().path().unwrap().to_string_lossy().into_owned()).collect::<Vec<_>>();
    assert!(entries.len() == 4 && entries.contains(&format!("{}.tar", key(4))), "{entries:?}");
    // A checked build proves everything: one that took a result publishes none.
    fs::remove_file(run.join(format!("gathered/wire.theorem.record/{}.tar", key(2)))).unwrap();
    fs::write(run.join(format!("gathered/wire.theorem.record/{}.taken", key(2))), "/given/own\n").unwrap();
    let e = pack_release(&toolchain(), &|step| step.starts_with("//"), left_by_steps(&run.join("gathered"), true).unwrap(), &home.path().join("other.tar.gz"), &Default::default()).unwrap_err();
    assert!(e.to_string().contains("took the result of //:wire.theorem"), "{e}");
}

/// The can wire as the catalog lists it, with a proof report and results that a registry serves.
struct Published {
    f: crate::workflow_test::Fixture,
    toolchain: rack_schema::ToolchainManifest,
    can: rack_schema::CanRecord,
    report: rack_schema::ProofReport,
}

/// These cans with the reports that their records name for toolchain 0.1.0.
fn reported<'a>(cans: &[&'a rack_schema::CanRecord]) -> impl Iterator<Item = (&'a rack_schema::CanRecord, rack_trust::PublishedReport<'a>)> {
    let reports: Vec<_> = cans.iter().map(|can| (*can, rack_trust::PublishedReport { sha256: &can.proof_report_sha256_by_toolchain["0.1.0"], url: &can.proof_report_url_by_toolchain["0.1.0"] })).collect();
    reports.into_iter()
}

/// Proof results of a release with the toolchain whose archive has this digest, and the names that rack keeps them by.
pub(crate) fn results_with(toolchain: &str) -> (Vec<u8>, BTreeSet<String>) {
    (packed_with(toolchain, &Home::new("proofs-results"), &record_of).unwrap(), [1, 2].map(|n| format!("{}.tar", key(n))).into())
}

impl Published {
    fn new() -> Published {
        let f = crate::workflow_test::Fixture::new();
        let mut m = crate::generation_toolchain("0.1.0");
        m.bazel.build_flags = vec!["--define=reuse=off".into()];
        let library = rack_registrytest::Library::new("wire", "1.0.0", &[], String::new(), &["0.1.0"]);
        let archive = library.archive().unwrap();
        let can = library.record(&archive, rack_schema::Time::now());
        let step = |name: &str| rack_schema::ProofReportStep { targets: vec![name.into()], exit_code: 0, events_sha256: sha256_hex(b"events") };
        let report = rack_schema::ProofReport {
            name: "wire".into(),
            version: "1.0.0".into(),
            archive_sha256: can.archive.sha256.clone(),
            source_repo: can.source_repo.clone(),
            source_commit: can.source_commit.clone(),
            source_path: can.source_path.clone(),
            toolchain: rack_schema::ProofReportToolchain { id: "0.1.0".into(), archive_sha256: toolchain(), compiler_sha256: sha256_hex(b"compiler"), proof_report_sha256: sha256_hex(b"report") },
            graph: vec![],
            build: step("//:wire"),
            test: Some(step("//:wire_test")),
            tests: [("//:wire_test".to_string(), "PASSED".to_string())].into(),
            assumptions: rack_schema::PROOF_TRUST_STATEMENT.into(),
            checked_at: rack_schema::Time::now(),
            results: None,
        };
        Published { f, toolchain: m, can, report }
    }

    /// Serves results, and a report that names them, which the catalog names.
    fn serve(&mut self, results: Option<&[u8]>) {
        let url = format!("{}/wire/release/1.0.0/results.tar.gz", rack_registrytest::RELEASES);
        self.report.results = results.map(|data| rack_schema::Archive { url: url.clone(), sha256: sha256_hex(data), size_bytes: data.len() as i64 });
        if let Some(data) = results {
            self.f.origin.put(&url, data.to_vec());
        }
        let report = rack_schema::canonical(&self.report.value()).unwrap();
        self.can.proof_report_sha256_by_toolchain = [("0.1.0".to_string(), sha256_hex(&report))].into();
        self.f.origin.put(&self.can.proof_report_url_by_toolchain["0.1.0"], report);
    }

    fn fetch(&self) -> rack_failure::Result<()> {
        fetch_published(&self.f.env(), &self.toolchain, &toolchain(), reported(&[&self.can]))
    }

    /// The published records that are kept.
    fn kept(&self) -> BTreeSet<String> {
        let dir = self.f.manager.dirs.proofs().join(toolchain()).join("published");
        fs::read_dir(dir).map_or(BTreeSet::new(), |d| d.flatten().map(|e| e.file_name().to_string_lossy().into_owned()).filter(|n| n.ends_with(".tar")).collect())
    }

    fn report_hits(&self) -> u64 {
        self.f.origin.hits(&self.can.proof_report_url_by_toolchain["0.1.0"])
    }
}

#[test]
fn published_results_are_fetched_once_and_given_to_a_build() {
    let home = Home::new("proofs-published");
    let mut p = Published::new();
    // A toolchain that cannot take them asks for none.
    p.serve(Some(&packed(&home, &record_of).unwrap()));
    fetch_published(&p.f.env(), &crate::generation_toolchain("0.1.0"), &toolchain(), reported(&[&p.can])).unwrap();
    assert_eq!(p.report_hits(), 0);
    p.fetch().unwrap();
    let want: BTreeSet<String> = [1, 2].map(|n| format!("{}.tar", key(n))).into();
    assert_eq!((p.kept(), p.report_hits()), (want.clone(), 1));
    let using = Store::new(p.f.manager.dirs.proofs(), WAIT).give(&toolchain(), &Default::default()).unwrap();
    assert!(using.folders[2].join(format!("{}.tar", key(2))).exists());
    drop(using);
    p.fetch().unwrap();
    assert_eq!(p.report_hits(), 1, "what is here was fetched again");
    // One that gave way is fetched again.
    for ext in ["tar", "json"] {
        fs::remove_file(p.f.manager.dirs.proofs().join(toolchain()).join("published").join(key(1)).with_extension(ext)).unwrap();
    }
    p.fetch().unwrap();
    assert_eq!((p.kept(), p.report_hits()), (want, 2));
    // A release that has none is asked once.
    let mut none = Published::new();
    none.serve(None);
    none.fetch().unwrap();
    none.fetch().unwrap();
    assert_eq!((none.kept().len(), none.report_hits()), (0, 1));
}

// The report, and the results it names, of a can that was published before the registry moved.
#[test]
fn published_results_come_from_the_registrys_own_host() {
    let home = Home::new("proofs-moved");
    let mut p = Published::new();
    let before = |url: &str| url.replace(rack_registrytest::REGISTRY_HOST, "before.rattlerack.test");
    let results = packed(&home, &record_of).unwrap();
    p.serve(Some(&results));
    let named = p.report.results.as_mut().unwrap();
    named.url = before(&named.url);
    let report = rack_schema::canonical(&p.report.value()).unwrap();
    p.can.proof_report_sha256_by_toolchain = [("0.1.0".to_string(), sha256_hex(&report))].into();
    let served = p.can.proof_report_url_by_toolchain["0.1.0"].clone();
    p.f.origin.put(&served, report);
    p.can.proof_report_url_by_toolchain = [("0.1.0".to_string(), before(&served))].into();
    p.fetch().unwrap();
    assert_eq!((p.kept().len(), p.f.origin.hits(&served)), (2, 1), "{}", p.f.said());
}

#[test]
fn published_results_that_do_not_match_are_refused_by_the_can() {
    let home = Home::new("proofs-forged");
    let good = packed(&home, &record_of).unwrap();
    let refused = |what: &str, p: &Published, why: &str| {
        let e = p.fetch().unwrap_err();
        assert!(e.code == Code::Integrity && e.to_string().contains("wire@1.0.0") && e.to_string().contains(why), "{what}: {e}");
        assert!(p.kept().is_empty(), "{what}: something was taken");
    };
    let mut p = Published::new();
    p.serve(Some(&good));
    let url = p.report.results.as_ref().unwrap().url.clone();
    // The bytes at the results' URL, and those at the report's.
    let other = packed(&home, &|key, outputs| record_of(key, &[outputs[0], &format!("{}.more", outputs[0])])).unwrap();
    p.f.origin.put(&url, other);
    refused("other results", &p, "");
    p.f.origin.put(&url, good.clone());
    let report = p.can.proof_report_url_by_toolchain["0.1.0"].clone();
    p.f.origin.put(&report, rack_schema::canonical(&rack_schema::ProofReport { source_commit: "0".repeat(40), ..p.report.clone() }.value()).unwrap());
    refused("another report", &p, "that the registry signed");
    // What the catalog names, but of another release, or for another toolchain.
    let mut p = Published::new();
    p.report.version = "2.0.0".into();
    p.serve(Some(&good));
    refused("another release's report", &p, "wire@2.0.0");
    let mut p = Published::new();
    p.report.toolchain.archive_sha256 = sha256_hex(b"another toolchain");
    p.serve(Some(&good));
    refused("another toolchain's report", &p, "another toolchain");
    // Results that the catalog's chain names, and that are not what they say.
    let mut p = Published::new();
    p.serve(Some(b"no archive"));
    refused("no archive", &p, "no file that `rack proofs export` wrote");
}

// Reuse is no condition of a build: what cannot be had is said, and proved here.
#[test]
fn results_out_of_reach_or_with_no_room_stop_nothing() {
    let home = Home::new("proofs-away");
    let good = packed(&home, &record_of).unwrap();
    let p = Published::new();
    p.fetch().unwrap();
    assert!(p.kept().is_empty() && p.f.said().contains("the published proof results of wire@1.0.0 cannot be fetched, and the proofs are checked here"), "{}", p.f.said());
    let mut p = Published::new();
    p.serve(Some(&good));
    p.f.manager.host.free_bytes = Box::new(|_| Ok(1));
    p.fetch().unwrap();
    assert!(p.kept().is_empty() && p.f.said().contains("the published proof results of wire@1.0.0 are not kept"), "{}", p.f.said());
    // The report says how large they are: what has no room is not downloaded.
    assert_eq!(p.f.origin.hits(&p.report.results.as_ref().unwrap().url), 0, "results with no room for them were fetched");
}

/// Prunes a store once, when it hears of the download of a release's results.
struct Pruning {
    store: Store,
    pruned: Arc<Mutex<Option<rack_failure::Result<()>>>>,
}

impl Listener for Pruning {
    fn hear(&self, event: Event) {
        let mut pruned = self.pruned.lock().unwrap();
        if pruned.is_none() && matches!(&event, Event::Working { what, .. } if what.contains("the proof results of wire@1.0.0")) {
            *pruned = Some(self.store.prune(&BTreeSet::new()).map(drop));
        }
    }
}

// Another rack may prune the store, or empty it, while results are downloaded into it.
#[test]
fn a_prune_during_a_fetch_leaves_the_download() {
    let home = Home::new("proofs-pruned");
    let mut p = Published::new();
    p.serve(Some(&packed(&home, &record_of).unwrap()));
    let store = Store::new(p.f.manager.dirs.proofs(), WAIT);
    let pruned = Arc::new(Mutex::new(None));
    let env = crate::Env { progress: Progress::to(Pruning { store: store.clone(), pruned: pruned.clone() }), ..p.f.env() };
    let step = env.progress.begin("proof results");
    fetch_published(&env, &p.toolchain, &toolchain(), reported(&[&p.can])).unwrap();
    step.done(String::new());
    pruned.lock().unwrap().take().expect("nothing was pruned during the download").unwrap();
    assert_eq!(p.kept().len(), 2, "the results that were downloaded are not kept");
    // What a rack that was killed left of its download goes.
    let left = p.f.manager.dirs.proofs().join("fetching/.rack-tmp-fetch-0");
    fs::create_dir_all(&left).unwrap();
    store.prune(&installed()).unwrap();
    assert!(!left.exists() && p.kept().len() == 2, "a prune left an ended download, or took kept results");
}

// What is noted in the store beside its records is a change of it like any other: a prune, which
// removes the folders that the notes lie in, is waited for.
#[test]
fn notes_in_the_store_wait_for_a_prune() {
    let mut p = Published::new();
    p.serve(None);
    let dir = p.f.manager.dirs.proofs();
    rack_project::ensure_private_dir(&dir).unwrap();
    let pruning = rack_project::acquire(&dir.join("change.lock"), None).unwrap();
    assert_eq!(Store::new(dir, WAIT).first_told(&toolchain()).unwrap_err().code, Code::Locked);
    let env = crate::Env { lock_wait: WAIT, ..p.f.env() };
    assert_eq!(fetch_published(&env, &p.toolchain, &toolchain(), reported(&[&p.can])).unwrap_err().code, Code::Locked);
    pruning.release().unwrap();
    p.fetch().unwrap();
}

// A build that failed before any proof step ended leaves a report of no steps.
#[test]
fn a_build_that_left_no_result_exports_none() {
    let f = Fixture::new("proofs-export-none");
    f.add(&[1]);
    let out = f.home.path().join("results.tar.gz");
    let e = f.store.export(&toolchain(), &BTreeSet::new(), &out, &f.progress()).unwrap_err();
    assert!(e.code == Code::CacheMiss && e.to_string().contains("the last build left no proof result"), "{e}");
    assert!(!out.exists(), "a file of no results was written");
}

// A disk that fills while results are fetched or unpacked, though it was said to have room: here a
// file system of 4 MiB, in a mount namespace of this test's own. A Linux test: macOS has no such
// namespace, and what it tries is the same code there.
#[cfg(target_os = "linux")]
#[test]
fn a_disk_that_fills_on_the_way_stops_nothing() {
    const INSIDE: &str = "RACK_TEST_ON_A_SMALL_DISK";
    if std::env::var_os(INSIDE).is_none() {
        let home = Home::new("proofs-small-disk");
        let script = format!("mount -t tmpfs -o size=4m rack-test {0} && TMPDIR={0} {INSIDE}=1 exec \"$0\" --exact proofs_test::a_disk_that_fills_on_the_way_stops_nothing --nocapture", home.path().display());
        let run = |c: &str| std::process::Command::new("unshare").args(["--user", "--map-root-user", "--mount", "sh", "-c", c]).arg(std::env::current_exe().unwrap()).output();
        if !run("true").is_ok_and(|o| o.status.success()) {
            println!("skipped: this host gives a test no mount namespace of its own");
            return;
        }
        let out = run(&script).unwrap();
        assert!(out.status.success(), "{}{}", String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr));
        return;
    }
    let home = Home::new("proofs-filled");
    // Bytes that do not compress: the archive fits, and not what it unpacks to beside it.
    let noise = |seed: u64| (0..350_000u64).scan(seed, |x, _| { *x = x.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407); Some((*x >> 32) as u32) }).flat_map(u32::to_le_bytes).collect::<Vec<u8>>();
    let record = |key: &str, outputs: &[&str]| {
        let mut tar = tar::Builder::new(Vec::new());
        for (name, data) in [(outputs[0], noise(key.bytes().map(u64::from).sum())), ("key", format!("{key}\n").into_bytes())] {
            let mut h = tar::Header::new_gnu();
            h.set_size(data.len() as u64);
            h.set_mode(0o644);
            tar.append_data(&mut h, name, &data[..]).unwrap();
        }
        tar.into_inner().unwrap()
    };
    let data = {
        // Packed in memory's own file system, not on the small disk.
        let away = Home(PathBuf::from(format!("/dev/shm/rack-test-{}", std::process::id())));
        fs::create_dir_all(away.path()).unwrap();
        packed(&away, &record).unwrap()
    };
    drop(home);
    let mut p = Published::new();
    p.f.manager.host.free_bytes = Box::new(|_| Ok(1 << 40));
    p.serve(Some(&data));
    p.fetch().unwrap();
    assert!(p.kept().is_empty() && p.f.said().contains("the published proof results of wire@1.0.0 are not kept"), "{}", p.f.said());
    let left: Vec<_> = ["", "fetching"].iter().flat_map(|d| fs::read_dir(p.f.manager.dirs.proofs().join(d)).unwrap().flatten()).map(|e| e.file_name()).filter(|n| n.to_string_lossy().starts_with(".rack-tmp-")).collect();
    assert!(left.is_empty(), "what was fetched is left behind: {left:?}");
}

/// A can of this name with a proof report at this host, which no origin serves.
fn at_host(p: &Published, name: &str, host: &str) -> rack_schema::CanRecord {
    let mut can = p.can.clone();
    can.name = name.into();
    can.proof_report_url_by_toolchain = [("0.1.0".to_string(), format!("https://{host}/{name}/report.json"))].into();
    can
}

// A host that does not answer is asked once in a run, not once for each can; one that answers that
// it has no such file is asked for the next.
#[test]
fn a_host_that_does_not_answer_is_asked_once() {
    let home = Home::new("proofs-silent");
    let mut p = Published::new();
    p.serve(Some(&packed(&home, &record_of).unwrap()));
    let missing = at_host(&p, "missing", rack_registrytest::REGISTRY_HOST);
    // Closes each connection before it answers, and counts them.
    let silent = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let (at, asked) = (silent.local_addr().unwrap(), std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0)));
    let count = asked.clone();
    std::thread::spawn(move || {
        for c in silent.incoming() {
            count.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            drop(c);
        }
    });
    let cans = [missing, p.can.clone()];
    fetch_published(&p.f.env(), &p.toolchain, &toolchain(), reported(&cans.iter().collect::<Vec<_>>())).unwrap();
    assert_eq!(p.kept().len(), 2, "a file that is not there kept the next can's results away: {}", p.f.said());

    let mut p = Published::new();
    let mut transport = p.f.manager.archive_policy.transport.clone().unwrap();
    transport.dial = Some(at);
    p.f.manager.archive_policy.transport = Some(transport);
    let cans = ["one", "two", "three"].map(|n| at_host(&p, n, rack_registrytest::REGISTRY_HOST));
    fetch_published(&p.f.env(), &p.toolchain, &toolchain(), reported(&cans.iter().collect::<Vec<_>>())).unwrap();
    let tries = 1 + p.f.manager.archive_policy.delays.len();
    assert!(asked.load(std::sync::atomic::Ordering::SeqCst) <= tries, "{} connections for three cans, where one can takes {tries}", asked.load(std::sync::atomic::Ordering::SeqCst));
    let said = p.f.said();
    assert!(said.lines().filter(|l| l.contains("published proof results")).count() == 1 && ["one@1.0.0", "two@1.0.0", "three@1.0.0"].iter().all(|c| said.contains(c)), "{said}");
}
