//! What an archive that a project downloads may have, and what it may not.

use std::fs;
use std::io::Write;
use std::os::unix::fs::PermissionsExt;

use rack_failure::{Code, Result};
use rack_registrytest::Home;

use crate::extract::Limits;
use crate::unpack::{DOWNLOAD_LIMITS, unpack};

/// An entry: its kind, its name, where it leads, its mode and its text.
type Entry<'a> = (u8, &'a str, &'a str, u32, &'a str);

/// A tar with these names just as they are given: a builder would refuse some of them.
fn archive(entries: &[Entry]) -> Vec<u8> {
    let mut out = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::fast());
    for (kind, name, target, mode, text) in entries {
        let mut h = tar::Header::new_gnu();
        h.as_mut_bytes()[..name.len()].copy_from_slice(name.as_bytes());
        h.as_mut_bytes()[157..157 + target.len()].copy_from_slice(target.as_bytes());
        h.set_entry_type(tar::EntryType::new(*kind));
        h.set_mode(*mode);
        h.set_size(text.len() as u64);
        h.set_cksum();
        out.write_all(h.as_bytes()).unwrap();
        out.write_all(text.as_bytes()).unwrap();
        out.write_all(&vec![0; text.len().next_multiple_of(512) - text.len()]).unwrap();
    }
    out.write_all(&[0; 1024]).unwrap();
    out.finish().unwrap()
}

fn unpacked(home: &Home, entries: &[Entry], limits: Limits) -> (Result<()>, std::path::PathBuf) {
    let root = home.path().join("root");
    rack_project::remove_tree(&root).unwrap();
    fs::create_dir(&root).unwrap();
    (unpack(&archive(entries)[..], "a.tar.gz", &root, limits), root)
}

// What a compiler's archive has: links of both kinds, names that differ only in case, and names from `./` on.
#[test]
fn an_archive_with_links_is_unpacked() {
    let home = Home::new("unpack-links");
    let (done, root) = unpacked(
        &home,
        &[
            (b'g', "pax_global_header", "", 0o644, "19 comment=0123456\n"),
            (b'5', "./", "", 0o755, ""),
            (b'5', "./cc/", "", 0o755, ""),
            (b'0', "./cc/bin/gcc", "", 0o755, "the compiler"),
            (b'1', "./cc/bin/gcc-15", "./cc/bin/gcc", 0o755, ""),
            (b'2', "./cc/lib64", "lib", 0o777, ""),
            (b'2', "./cc/bin/cc", "../bin/gcc", 0o777, ""),
            (b'0', "cc/lib/mark.h", "", 0o644, "small"),
            (b'0', "cc/lib/MARK.h", "", 0o644, "large"),
        ],
        DOWNLOAD_LIMITS,
    );
    done.unwrap();
    let text = |at: &str| fs::read_to_string(root.join(at)).unwrap();
    assert_eq!([text("cc/bin/gcc-15"), text("cc/bin/cc"), text("cc/lib64/mark.h")], ["the compiler", "the compiler", "small"]);
    let mode = |at: &str| fs::metadata(root.join(at)).unwrap().permissions().mode() & 0o777;
    assert_eq!((mode("cc/bin/gcc"), mode("cc/lib/mark.h")), (0o555, 0o444));
    if cfg!(target_os = "linux") {
        assert_eq!(text("cc/lib/MARK.h"), "large");
    }
}

#[test]
fn an_archive_compressed_by_xz_is_unpacked() {
    let home = Home::new("unpack-xz");
    let hex = "fd377a585a000004e6d6b44604c08501805021011c00000000000000133e39e2e027ff007d5d003b9bcaaad4b0b85e9255bed478743440667c4cd55fad3b3641e63825030ff8b552009e7bbb427c9f28332d7ac75d35cec11b89d71e9faab533b3eec08e77c675e72c273ee995a6aa41ead706e25821e85f9e4c390ed80820a9d54a9f0b16a77338932fe058b25b2b41c60fc340d1255f763321aced8f0a23d3a656390000000000fa64e6c8aa3cc2be0001a10180500000ada790adb1c467fb020000000004595a";
    let data: Vec<u8> = (0..hex.len()).step_by(2).map(|i| u8::from_str_radix(&hex[i..i + 2], 16).unwrap()).collect();
    unpack(&data[..], "words.tar.xz", home.path(), DOWNLOAD_LIMITS).unwrap();
    assert_eq!(fs::read_to_string(home.path().join("words/a.txt")).unwrap(), "kept in xz\n");
    // It is not taken for whole where it was cut.
    let cut = home.path().join("cut");
    fs::create_dir(&cut).unwrap();
    assert_eq!(unpack(&data[..data.len() / 2], "words.tar.xz", &cut, DOWNLOAD_LIMITS).unwrap_err().code, Code::Integrity);
}

// Nothing is written or leads outside the folder.
#[test]
fn an_archive_that_reaches_outside_is_refused() {
    let home = Home::new("unpack-outside");
    fs::write(home.path().join("mine"), "mine").unwrap();
    let file = |name| (b'0', name, "", 0o644, "x");
    let link = |name, to| (b'2', name, to, 0o777, "");
    for (entries, says) in [
        (vec![file("../mine")], "path segment"),
        (vec![file("/mine")], "absolute path"),
        (vec![link("a", "../mine")], "leads out of the archive"),
        (vec![link("a", "/etc/passwd")], "leads out of the archive"),
        (vec![link("d/a", "../../mine")], "leads out of the archive"),
        // By way of another link this would lead further up than it says.
        (vec![file("d/e/f"), link("l", "d/e"), link("a", "l/../../mine")], "leads out of the archive"),
        (vec![link("a", "."), file("a/mine")], "which is no folder"),
        (vec![file("a"), file("a/b")], "which is no folder"),
        (vec![file("a"), file("a")], "comes twice"),
        (vec![file("a/b"), link("a", "c")], "comes twice"),
        (vec![(b'1', "a", "../mine", 0o644, "")], "path segment"),
        (vec![(b'1', "a", "b", 0o644, "")], "which is no file before it"),
        (vec![link("b", "c"), (b'1', "a", "b", 0o644, "")], "which is no file before it"),
        (vec![(b'3', "a", "", 0o644, "")], "character device"),
        (vec![], "it has no file"),
    ] {
        let (done, _) = unpacked(&home, &entries, DOWNLOAD_LIMITS);
        let e = done.expect_err(says);
        assert!(e.code == Code::Integrity && e.to_string().contains(says), "{says}: {e}");
        assert_eq!(fs::read_to_string(home.path().join("mine")).unwrap(), "mine");
    }
}

#[test]
fn an_archive_past_the_limits_is_refused() {
    let home = Home::new("unpack-limits");
    let all = [(b'0', "a", "", 0o644, "12345"), (b'0', "b", "", 0o644, "12345")];
    let limits = Limits { files: 2, bytes: 10, file_bytes: 5 };
    unpacked(&home, &all, limits).0.unwrap();
    for less in [Limits { files: 1, ..limits }, Limits { bytes: 9, ..limits }, Limits { file_bytes: 4, ..limits }] {
        assert_eq!(unpacked(&home, &all, less).0.unwrap_err().code, Code::Integrity, "{less:?}");
    }
}
