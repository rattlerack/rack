use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use rack_project::{PartAction, Reason, decide_part};
use rack_registrytest::Home;

use crate::kept::{Part, boot};

fn part(home: &Home, key: &str) -> Part {
    Part { dir: home.path().join("state/part"), key: key.into() }
}

fn made(home: &Home) -> PathBuf {
    let dir = home.path().join("made");
    fs::create_dir_all(dir.join("lib")).unwrap();
    fs::write(dir.join("lib/std"), "contracts").unwrap();
    fs::write(dir.join("tool"), "a compiler").unwrap();
    dir
}

fn put(home: &Home, key: &str) -> Part {
    let p = part(home, key);
    p.put(&made(home), &BTreeMap::from([("lib/link".to_string(), "/toolchain/lib/x".to_string())])).unwrap();
    p
}

/// Writes other bytes of the same length in place, and sets the modification time back.
fn change_in_place(file: &Path) {
    let before: SystemTime = fs::metadata(file).unwrap().modified().unwrap();
    let mut data = fs::read(file).unwrap();
    data[0] ^= 1;
    fs::write(file, data).unwrap();
    fs::File::options().write(true).open(file).unwrap().set_modified(before).unwrap();
}

fn copy_tree(from: &Path, to: &Path) {
    let out = std::process::Command::new("cp").arg("-R").arg(from).arg(to).output().unwrap();
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
}

#[test]
fn a_part_is_used_as_it_was_put() {
    let home = Home::new("kept-put");
    assert_eq!(decide_part(part(&home, "k").look()), PartAction::Make);
    let p = put(&home, "k");
    assert_eq!(decide_part(p.look()), PartAction::Use);
    assert_eq!(fs::read_to_string(p.files().join("lib/std")).unwrap(), "contracts");
    assert_eq!(p.links().unwrap(), BTreeMap::from([("lib/link".to_string(), "/toolchain/lib/x".to_string())]));
    assert_eq!(decide_part(part(&home, "other").look()), PartAction::Remake(Reason::Outdated));
}

type Harm = fn(&Part);

// Each harm is seen, also one that keeps a file's size and modification time.
#[test]
fn a_damaged_part_is_never_used() {
    let cases: [(&str, Harm); 6] = [
        ("changed in place, its time set back", |p| change_in_place(&p.files().join("lib/std"))),
        ("a file gone", |p| fs::remove_file(p.files().join("tool")).unwrap()),
        ("a file more", |p| fs::write(p.files().join("lib/more"), "x").unwrap()),
        ("a link moved", |p| {
            fs::remove_file(p.files().join("lib/link")).unwrap();
            std::os::unix::fs::symlink("/etc/passwd", p.files().join("lib/link")).unwrap();
        }),
        ("a link in place of a file", |p| {
            fs::remove_file(p.files().join("tool")).unwrap();
            std::os::unix::fs::symlink("/toolchain/tool", p.files().join("tool")).unwrap();
        }),
        ("all files gone", |p| fs::remove_dir_all(p.files()).unwrap()),
    ];
    for (name, harm) in cases {
        let home = Home::new("kept-harm");
        let p = put(&home, "k");
        harm(&p);
        assert_eq!(decide_part(p.look()), PartAction::Remake(Reason::Damaged), "{name}");
        assert_eq!(decide_part(put(&home, "k").look()), PartAction::Use, "{name}: put again");
    }
}

// A copy or a restore changes every inode and change time: the bytes decide, and the next look
// need not read them again.
#[test]
fn a_copied_part_is_used_once_its_files_are_hashed() {
    let home = Home::new("kept-copy");
    let p = put(&home, "k");
    let copy = Part { dir: home.path().join("state/copy"), key: "k".into() };
    copy_tree(&p.dir, &copy.dir);
    // Stamps count only once the clock's tick in which the files were written is over.
    std::thread::sleep(std::time::Duration::from_millis(50));
    let record = fs::read(copy.dir.join("record.json")).unwrap();
    assert_eq!(decide_part(copy.look()), PartAction::Use);
    let again = fs::read(copy.dir.join("record.json")).unwrap();
    assert_ne!(record, again, "the record keeps the stamps of the files it was copied from");
    assert_eq!(decide_part(copy.look()), PartAction::Use);
    assert_eq!(fs::read(copy.dir.join("record.json")).unwrap(), again, "the files were hashed again");

    let bad = Part { dir: home.path().join("state/bad"), key: "k".into() };
    copy_tree(&p.dir, &bad.dir);
    change_in_place(&bad.files().join("tool"));
    assert_eq!(decide_part(bad.look()), PartAction::Remake(Reason::Damaged));
}

// A crash of the host may leave a file with its stamp and without its bytes, so in another boot the
// bytes decide.
#[test]
fn stamps_count_only_in_their_boot() {
    let home = Home::new("kept-boot");
    let p = put(&home, "k");
    let record = p.dir.join("record.json");
    let boot = boot();
    assert!(!boot.is_empty(), "this host names no boot");
    let before = fs::read_to_string(&record).unwrap();
    assert_eq!(before.matches(boot.as_str()).count(), 1, "{before}");
    let earlier = before.replace(boot.as_str(), "an-earlier-boot");
    fs::write(&record, &earlier).unwrap();
    assert_eq!(decide_part(p.look()), PartAction::Use);
    assert_eq!(fs::read_to_string(&record).unwrap(), before, "the record keeps the earlier boot");

    // The stamp is the file's, and its bytes are not the recorded ones.
    fs::write(&record, earlier.replace(&rack_project::sha256(b"contracts"), &rack_project::sha256(b"other"))).unwrap();
    assert_eq!(decide_part(p.look()), PartAction::Remake(Reason::Damaged));
}

// What an ended put leaves is not a part, and the next making removes it.
#[test]
fn an_unfinished_part_is_never_used() {
    let home = Home::new("kept-unfinished");
    let p = put(&home, "k");
    fs::remove_file(p.dir.join("record.json")).unwrap();
    assert_eq!(decide_part(p.look()), PartAction::Remake(Reason::Unfinished));
    fs::write(p.dir.join("record.json"), "{\"key\":\"k\"").unwrap();
    assert_eq!(decide_part(p.look()), PartAction::Remake(Reason::Unfinished));

    let left = p.dir.with_file_name(".rack-tmp-part-1");
    copy_tree(&p.dir, &left);
    fs::remove_dir_all(&p.dir).unwrap();
    assert_eq!(decide_part(p.look()), PartAction::Make);
    p.workshop().unwrap();
    assert!(!left.exists(), "what an ended put left is still there");
}

// The clock that marks changes moves in ticks: a change in the tick in which the part was made leaves
// the stamps as they were.
#[test]
fn a_change_is_found_however_soon_it_comes() {
    let home = Home::new("kept-tick");
    for round in 0..20 {
        let p = put(&home, "k");
        change_in_place(&p.files().join("tool"));
        assert_eq!(decide_part(p.look()), PartAction::Remake(Reason::Damaged), "round {round}");
    }
}
