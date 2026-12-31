//! rack's tests of holding and pruning cached archives.

use std::collections::BTreeMap;
use std::fs;
use std::io::Read;

use rack_failure::Code;

use crate::extract_test::Scratch;
use crate::{Cas, VIEW_PREFIX, sha256_hex};

/// Adds an entry to the cache as a fetch would leave it.
fn put(c: &Cas, body: &str) -> (String, u64) {
    c.prepare().unwrap();
    let digest = sha256_hex(body.as_bytes());
    fs::write(c.path(&digest), body).unwrap();
    (digest, body.len() as u64)
}

fn one(digest: &str, size: u64) -> BTreeMap<String, u64> {
    BTreeMap::from([(digest.to_string(), size)])
}

// T05: prune keeps what an operation holds and what the caller keeps (the installed toolchains'
// archives), removes the rest, and an archive it removed is a cache miss until fetched again.
#[test]
fn prune_keeps_held_and_kept_entries() {
    let s = Scratch::new("prune");
    let c = Cas::new(s.path().join("cas"));
    let (held, held_size) = put(&c, "a can a build uses");
    let (kept, kept_size) = put(&c, "an installed toolchain's archive");
    let (unused, unused_size) = put(&c, "an archive nothing uses");

    let h = c.hold(&one(&held, held_size)).unwrap();
    let links: Vec<String> = fs::read_dir(h.dir.join("sha256")).unwrap().map(|e| e.unwrap().file_name().to_string_lossy().into_owned()).collect();
    assert_eq!(links, vec![held.clone()], "the view holds {links:?}");
    let res = c.prune(|d| d == kept).unwrap();
    assert_eq!((res.removed_bytes, res.retained_bytes), (unused_size, held_size + kept_size), "prune {res:?}");
    assert_eq!(c.open(&unused, unused_size).unwrap_err().code, Code::CacheMiss, "the pruned entry");
    assert!(h.dir.exists(), "prune removed a held view");
    let view = h.dir.clone();
    h.release();
    assert!(!view.exists(), "a released view remains");
    let res = c.prune(|d| d == kept).unwrap();
    assert_eq!((res.removed_bytes, res.retained_bytes), (held_size, kept_size), "after release: {res:?}");
}

// A view an interrupted operation left is removed by the next prune.
#[test]
fn prune_removes_abandoned_views() {
    let s = Scratch::new("abandoned");
    let c = Cas::new(s.path().join("cas"));
    let (d, size) = put(&c, "x");
    let mut h = c.hold(&one(&d, size)).unwrap();
    // The operation dies: its locks go with it, its view stays.
    h.locks.clear();
    let view = std::mem::take(&mut h.dir);
    drop(h);
    assert!(view.exists());
    c.prune(|_| true).unwrap();
    assert!(!view.exists(), "the abandoned view remains");
}

#[test]
fn hold_checks_each_entry() {
    let s = Scratch::new("hold");
    let c = Cas::new(s.path().join("cas"));
    let (d, size) = put(&c, "x");
    assert_eq!(c.hold(&one(&d, size + 1)).unwrap_err().code, Code::Integrity, "a wrong size");
    let missing = "0".repeat(64);
    assert_eq!(c.hold(&one(&missing, 1)).unwrap_err().code, Code::CacheMiss, "an absent entry");
    let views: Vec<_> = fs::read_dir(&c.dir).unwrap().filter(|e| e.as_ref().unwrap().file_name().to_string_lossy().starts_with(VIEW_PREFIX)).collect();
    assert!(views.is_empty(), "a failed hold left {views:?}");
}

// Open returns the very bytes it checked: a cached file replaced after its digest was checked is
// not what the caller reads (S04).
#[test]
fn open_returns_the_checked_file() {
    let s = Scratch::new("checked");
    let c = Cas::new(s.path().join("cas"));
    let good = b"the cached archive";
    let digest = sha256_hex(good);
    fs::create_dir_all(c.entries()).unwrap();
    fs::write(c.path(&digest), good).unwrap();
    crate::cas::AFTER_CHECK.with(|hook| {
        *hook.borrow_mut() = Some(Box::new(|path: &std::path::Path| {
            let other = path.with_extension("other");
            fs::write(&other, "other bytes, unchecked").unwrap();
            fs::rename(&other, path).unwrap();
        }))
    });
    let opened = c.open(&digest, good.len() as u64);
    crate::cas::AFTER_CHECK.with(|hook| *hook.borrow_mut() = None);
    let mut got = Vec::new();
    opened.unwrap().read_to_end(&mut got).unwrap();
    assert_eq!(got, good, "open returned {:?}, not the checked bytes", String::from_utf8_lossy(&got));
}

// What was made here is kept as a download is: by its digest, once, and in place of a file there that is not what its name says.
#[test]
fn an_archive_made_here_is_cached_by_its_digest() {
    let s = Scratch::new("cas-put");
    let c = Cas::new(s.path().join("cas"));
    let digest = c.put(b"made here").unwrap();
    assert_eq!(digest, crate::cas::sha256_hex(b"made here"));
    std::fs::write(c.path(&digest), "changed since").unwrap();
    for _ in 0..2 {
        assert_eq!(c.put(b"made here").unwrap(), digest);
        assert_eq!(std::fs::read(c.path(&digest)).unwrap(), b"made here");
    }
    assert_eq!(std::fs::read_dir(c.entries()).unwrap().count(), 1, "something is left beside it");
    c.hold(&one(&digest, 9)).unwrap().release();
}
