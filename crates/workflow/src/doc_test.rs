//! rack doc and rack registry reference, without a sandbox: neither runs anything.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use rack_failure::{Code, Failure};

use crate::workflow_test::{Fixture, lock_by_hand, want_code};
use crate::*;

/// Every file below a folder, by its path from it.
fn tree(dir: &Path) -> BTreeMap<String, Vec<u8>> {
    let mut out = BTreeMap::new();
    let mut open = vec![dir.to_path_buf()];
    while let Some(d) = open.pop() {
        for e in std::fs::read_dir(d).unwrap() {
            let path = e.unwrap().path();
            if path.is_dir() { open.push(path) } else { _ = out.insert(path.strip_prefix(dir).unwrap().to_str().unwrap().to_string(), std::fs::read(&path).unwrap()) }
        }
    }
    out
}

/// A library that calls the can `left`, locked.
fn locked(f: &Fixture) -> PathBuf {
    let dir = f.project("mine", "lib");
    add(&f.env(), &dir, &["left@1.0.0".to_string()], Table::Crate).unwrap();
    std::fs::write(dir.join("src/lib.rt"), "//! Mine.\nuse left::left;\n\n/// Says it.\npub fn mine(x: u8) -> u8\n    ensures { result ≡ x -- the same }\n    }\n{ x }\n\nfn within() {}\n\npub use left::left as again;\n").unwrap();
    // As rack lock generates them for it.
    let m = rack_project::read_manifest(&dir).unwrap();
    std::fs::write(dir.join(rack_project::MODULE_FILE), rack_project::generate_module(&m, &generation_toolchain(&m.toolchain)).unwrap()).unwrap();
    std::fs::write(dir.join(rack_project::BUILD_FILE), rack_project::generate_build(&m, rack_project::Shown::default()).unwrap()).unwrap();
    lock_by_hand(f, &dir);
    dir
}

#[test]
fn the_pages_hold_the_project_and_all_its_locked_cans() {
    let f = Fixture::new();
    let dir = locked(&f);
    let r = doc(&f.env(), &dir, &Pick::Here, false, false, None).unwrap();
    assert_eq!(r.index, f.at(&dir, "doc/index.html"));
    assert!(r.crates[0].part == Part::Own && r.crates[0].name == "mine", "{:?}", r.crates);
    let cans: Vec<&str> = r.crates[1..].iter().map(|c| c.name.as_str()).collect();
    assert!(cans.contains(&"left") && cans.len() > 1 && r.crates[1..].iter().all(|c| c.part == Part::Can), "{cans:?}");
    let page = std::fs::read_to_string(&r.crates[0].path).unwrap();
    assert!(page.contains("result ≡ x <span class=\"c\">-- the same }</span>") && page.contains("href=\"../left/docs.html#fn.left\""), "{page}");
    assert!(!page.contains("within"));
    // A can's own links lead to its published source.
    assert!(r.crates.iter().all(|c| c.path.is_file()));

    // What was there goes, and private items come when they are asked for. Offline, all is here.
    std::fs::write(f.at(&dir, "doc/old.html"), "").unwrap();
    let r = doc(&f.env(), &dir, &Pick::Here, true, true, None).unwrap();
    assert!(!f.at(&dir, "doc/old.html").exists());
    assert!(std::fs::read_to_string(&r.crates[0].path).unwrap().contains("within"));
    let left: Vec<_> = std::fs::read_dir(f.at(&dir, "")).unwrap().map(|e| e.unwrap().file_name().into_string().unwrap()).filter(|n| n.contains("doc-")).collect();
    assert!(left.is_empty(), "{left:?}");
}

// A project's own crate shows the licences and notices that its can would have: by whatever names, those of a folder, and those at the root of its repository.
#[test]
fn the_licences_and_notices_of_a_crates_can_are_among_its_files() {
    let f = Fixture::new();
    let top = f.temp("repository");
    std::fs::create_dir_all(top.join(".git")).unwrap();
    let made = locked(&f);
    let dir = top.join("mine");
    std::fs::rename(made, &dir).unwrap();
    std::fs::create_dir(dir.join("licenses")).unwrap();
    // One of another folder is named in rack.toml, and lies among the licences.
    let mut m = rack_project::read_manifest(&dir).unwrap();
    m.license_files = ["data/UNICODE.txt".to_string()].into();
    std::fs::write(dir.join(rack_project::MANIFEST_FILE), m.text()).unwrap();
    std::fs::create_dir(top.join("data")).unwrap();
    lock_by_hand(&f, &dir);
    for (at, data) in [
        (dir.join("LICENSE-MIT"), &b"MIT, by Zoe\n"[..]),
        (dir.join("licenses/zlib.txt"), b"The zlib terms\n"),
        (dir.join("COPYING"), b"By Zo\xeb\n"),
        (dir.join("notes.txt"), b"no part of it\n"),
        (top.join("NOTICE.md"), b"Of the whole repository\n"),
        (top.join("data/UNICODE.txt"), b"The Unicode terms\n"),
        (top.join("LICENSE-MIT"), b"another text\n"),
    ] {
        std::fs::write(at, data).unwrap();
    }
    let r = doc(&f.env(), &dir, &Pick::Here, false, false, None).unwrap();
    let pages = tree(r.index.parent().unwrap());
    let page = |file: &str| String::from_utf8(pages.get(file).unwrap_or_else(|| panic!("no {file} in {:?}", pages.keys())).clone()).unwrap();
    for (file, text) in [("LICENSE-MIT", "MIT, by Zoe"), ("licenses/zlib.txt", "The zlib terms"), ("NOTICE.md", "Of the whole repository"), ("licenses/data/UNICODE.txt", "The Unicode terms"), ("COPYING", "This file is not text, so it is not shown here. It has 7 bytes."), ("LICENSE", "Apache License")] {
        assert!(page("crates/mine/source.html").contains(&format!(">{file}</a>")) && page(&format!("crates/mine/source/{file}.html")).contains(text), "{file}");
    }
    assert!(!page("crates/mine/source.html").contains("notes.txt") && !page("crates/mine/source/LICENSE-MIT.html").contains("another text"));
    // They are those that a can of it has.
    let can = rack_publish::read_project(&dir).unwrap().tree;
    let listed = can.files.iter().filter(|f| rack_licenses::terms(&f.path).is_some()).map(|f| f.path.as_str()).collect::<Vec<_>>();
    assert_eq!(listed, ["COPYING", "LICENSE", "LICENSE-MIT", "NOTICE.md", "licenses/data/UNICODE.txt", "licenses/zlib.txt"]);
}

// The cans of the tests are among the pages, and are told from the others, also where another can brings one.
#[test]
fn the_cans_of_the_tests_are_told_apart() {
    let f = Fixture::new();
    let dir = f.project("mine", "lib");
    let parts = |own: &[&str], tests: &[&str]| {
        let mut m = rack_project::read_manifest(&dir).unwrap();
        let map = |names: &[&str]| names.iter().map(|n| (n.to_string(), "1.0.0".to_string())).collect();
        (m.dependencies, m.test_dependencies) = (map(own), map(tests));
        let files = [(rack_project::MANIFEST_FILE, m.text().into_bytes()), (rack_project::MODULE_FILE, rack_project::generate_module(&m, &generation_toolchain("0.1.0")).unwrap()), (rack_project::BUILD_FILE, rack_project::generate_build(&m, rack_project::project_shows(&dir).unwrap()).unwrap())];
        files.iter().for_each(|(name, data)| std::fs::write(dir.join(name), data).unwrap());
        lock_by_hand(&f, &dir);
        let r = doc(&f.env(), &dir, &Pick::Here, false, false, None).unwrap();
        (r.crates.iter().map(|c| (c.name.clone(), c.part)).collect::<Vec<_>>(), std::fs::read_to_string(&r.index).unwrap(), std::fs::read_to_string(&r.crates[1].path).unwrap())
    };
    let named = |all: &[(&str, Part)]| all.iter().map(|(n, p)| (n.to_string(), *p)).collect::<Vec<_>>();
    let (crates, index, base) = parts(&[], &["left"]);
    assert_eq!(crates, named(&[("mine", Part::Own), ("base", Part::TestCan), ("left", Part::TestCan)]));
    assert!(index.contains("<h2>The cans of its tests</h2>") && !index.contains("<h2>Its cans</h2>") && base.contains("Only the tests of this project can use it."), "{index}");
    let (crates, index, base) = parts(&["base"], &["left"]);
    assert_eq!(crates, named(&[("mine", Part::Own), ("base", Part::Can), ("left", Part::TestCan)]));
    assert!(index.contains("<h2>Its cans</h2>") && index.contains("<h2>The cans of its tests</h2>") && !base.contains("Only the tests of this project"), "{index}");
}

#[test]
fn it_needs_no_toolchain_and_never_locks() {
    let f = Fixture::new();
    let dir = locked(&f);
    doc(&f.env(), &dir, &Pick::Here, false, false, None).unwrap();
    let store = f.manager.dirs.installs();
    std::fs::rename(f.manager.dirs.toolchains(), f.temp("away")).unwrap();
    doc(&f.env(), &dir, &Pick::Here, true, false, None).unwrap();
    assert!(!f.manager.dirs.toolchains().join("0.1.0").exists() && store.exists());
    std::fs::remove_file(dir.join("rack.lock")).unwrap();
    want_code("no lock", doc(&f.env(), &dir, &Pick::Here, true, false, None), Code::StaleLock, "rack lock");
}

#[test]
fn source_that_cannot_be_read_is_named_and_the_old_pages_stay() {
    let f = Fixture::new();
    let dir = locked(&f);
    doc(&f.env(), &dir, &Pick::Here, false, false, None).unwrap();
    let before = tree(&f.at(&dir, "doc"));
    std::fs::write(dir.join("src/lib.rt"), "\npub fn broken(\n").unwrap();
    let e = doc(&f.env(), &dir, &Pick::Here, false, false, None).unwrap_err();
    assert_eq!(e.code, Code::BuildFailed);
    let [Failure::Compiler { place: Some(place), .. }] = &e.failures[..] else { panic!("{:?}", e.failures) };
    assert_eq!((place.file.as_str(), place.line), ("src/lib.rt", 2));
    std::fs::write(dir.join("src/lib.rt"), [0xff, 0xfe]).unwrap();
    want_code("no text", doc(&f.env(), &dir, &Pick::Here, false, false, None), Code::Io, "src/lib.rt is not UTF-8 text");
    std::fs::remove_file(dir.join("src/lib.rt")).unwrap();
    std::os::unix::fs::symlink("/etc/hostname", dir.join("src/lib.rt")).unwrap();
    want_code("a link", doc(&f.env(), &dir, &Pick::Here, false, false, None), Code::Io, "src/lib.rt is not a regular file");
    assert_eq!(tree(&f.at(&dir, "doc")), before);
}

/// A folder with each archive of the fixture's catalog under its digest.
fn archives(f: &Fixture) -> PathBuf {
    let dir = f.temp("archives");
    std::fs::create_dir_all(&dir).unwrap();
    for l in rack_registrytest::fixtures("0.1.0", "0.9.0") {
        let data = l.archive().unwrap();
        std::fs::write(dir.join(rack_project::sha256(&data)), data).unwrap();
    }
    dir
}

#[test]
fn a_registrys_pages_are_of_every_release_whatever_their_order() {
    let f = Fixture::new();
    let (mut payload, archives) = (f.manager.catalog(&f.cancel, false).unwrap().parsed, archives(&f));
    let (a, b, scratch) = (f.temp("a"), f.temp("b"), f.temp("scratch"));
    std::fs::create_dir_all(&scratch).unwrap();
    assert_eq!(registry_reference(&payload, &archives, &a, &scratch).unwrap(), payload.cans.len());
    payload.cans.reverse();
    registry_reference(&payload, &archives, &b, &scratch).unwrap();
    let pages = tree(&a);
    assert_eq!(pages, tree(&b));
    assert_eq!(pages["reference.css"], rack_doc::STYLE.as_bytes());
    for r in &payload.cans {
        let page = String::from_utf8(pages[&format!("{}/{}/docs.html", r.name, r.version)].clone()).unwrap();
        assert!(!page.contains("<html") && page.contains(&format!("href=\"/cans/{}/{}/source/src/lib.rt#L", r.name, r.version)), "{page}");
        assert!(pages.contains_key(&format!("{}/{}/source/rack.toml.html", r.name, r.version)));
    }
    assert_eq!(std::fs::read_dir(&scratch).unwrap().count(), 0);
}

/// The pages of one release whose archive has these files more, or the error.
fn drawn(f: &Fixture, library: rack_registrytest::Library, more: &[(&str, &[u8])]) -> rack_failure::Result<BTreeMap<String, String>> {
    let (archives, out, scratch) = (f.temp("archives"), f.temp("out"), f.temp("scratch"));
    for dir in [&archives, &scratch] {
        std::fs::create_dir_all(dir).unwrap();
    }
    let mut files = library.files().unwrap();
    files.extend(more.iter().map(|(path, data)| (path.to_string(), rack_registrytest::Entry::file(data.to_vec()))));
    let archive = rack_registrytest::pack(&format!("{}-{}", library.name, library.version), &files);
    let record = library.record(&archive, f.manager.catalog(&f.cancel, false)?.parsed.cans[0].published_at);
    std::fs::write(archives.join(&record.archive.sha256), &archive).unwrap();
    let mut payload = f.manager.catalog(&f.cancel, false)?.parsed.clone();
    payload.cans = vec![record];
    registry_reference(&payload, &archives, &out, &scratch)?;
    Ok(tree(&out).into_iter().map(|(file, data)| (file, String::from_utf8(data).unwrap())).collect())
}

#[test]
fn a_program_has_the_pages_of_its_files_and_no_reference() {
    let library = rack_registrytest::Library::new("tool", "1.0.0", &[], String::new(), &["0.1.0"]).as_program();
    let pages = drawn(&Fixture::new(), library, &[("src/bin/one/main.rt", b"fn main() {}\n"), ("src/bin/two/main.rt", b"fn main() {}\n")]).unwrap();
    assert!(pages["tool/1.0.0/docs.html"].contains("This crate is a program. It has no reference"));
    for file in ["src/bin/one/main.rt", "src/bin/two/main.rt", "rack.toml"] {
        assert!(pages["tool/1.0.0/source.html"].contains(&format!("href=\"/cans/tool/1.0.0/source/{file}\"")) && pages[&format!("tool/1.0.0/source/{file}.html")].contains("class=\"source\""), "{file}");
    }
}

#[test]
fn a_licence_under_another_name_is_among_a_cans_files() {
    let library = rack_registrytest::Library::new("lib", "1.0.0", &[], "pub fn f() {}".into(), &["0.1.0"]);
    let pages = drawn(&Fixture::new(), library, &[("LICENSE-Unicode-3.0", b"Terms of it\n")]).unwrap();
    assert!(pages["lib/1.0.0/source.html"].contains(">LICENSE-Unicode-3.0</a>") && pages["lib/1.0.0/source/LICENSE-Unicode-3.0.html"].contains("Terms of it"));
}

#[test]
fn a_file_that_is_no_text_is_listed_and_not_drawn_unless_it_has_to_be_text() {
    let library = || rack_registrytest::Library::new("lib", "1.0.0", &[], "pub fn f() {}".into(), &["0.1.0"]);
    let pages = drawn(&Fixture::new(), library(), &[("build.rt", b"fn main() {}"), ("resources/a.ttf", &[0xff; 2048]), ("resources/b.bin", b"a\0b")]).unwrap();
    for (file, size) in [("resources/a.ttf", "2.0 KiB"), ("resources/b.bin", "3 bytes")] {
        assert!(pages["lib/1.0.0/source.html"].contains(&format!(">{file}</a> <span class=\"small\">{size}</span>")), "{file}");
        let page = &pages[&format!("lib/1.0.0/source/{file}.html")];
        assert!(page.contains(&format!("This file is not text, so it is not shown here. It has {size}.")) && !page.contains("class=\"source\""), "{page}");
    }
    assert!(pages["lib/1.0.0/source/build.rt.html"].contains("main"));
    let e = drawn(&Fixture::new(), library(), &[("src/a.rt", &[0xff])]).unwrap_err();
    assert_eq!(e.to_string(), "can lib@1.0.0 cannot be read: src/a.rt is not UTF-8 text");
}

#[test]
fn a_release_whose_archive_cannot_be_read_ends_the_run_with_its_name() {
    let f = Fixture::new();
    let (payload, archives) = (f.manager.catalog(&f.cancel, false).unwrap().parsed, archives(&f));
    let (out, scratch) = (f.temp("out"), f.temp("scratch"));
    std::fs::create_dir_all(&scratch).unwrap();
    let last = payload.cans.last().unwrap();
    let (key, at) = (format!("{}@{}", last.name, last.version), archives.join(&last.archive.sha256));
    let good = std::fs::read(&at).unwrap();
    std::fs::write(&at, [&good[..], b"x"].concat()).unwrap();
    want_code("a changed archive", registry_reference(&payload, &archives, &out, &scratch), Code::Integrity, &key);
    std::fs::remove_file(&at).unwrap();
    want_code("a missing archive", registry_reference(&payload, &archives, &out, &scratch), Code::Io, &key);

    // An archive that is what the catalog names, and no can.
    let mut bad = payload.clone();
    let junk = b"no archive".to_vec();
    bad.cans.last_mut().unwrap().archive.sha256 = rack_project::sha256(&junk);
    std::fs::write(archives.join(rack_project::sha256(&junk)), junk).unwrap();
    let e = registry_reference(&bad, &archives, &out, &scratch).unwrap_err();
    assert!(e.to_string().contains(&format!("can {key} cannot be read")), "{e}");
    assert!(!out.exists() && std::fs::read_dir(&scratch).unwrap().count() == 0);

    std::fs::write(&at, good).unwrap();
    std::fs::create_dir_all(&out).unwrap();
    std::fs::write(out.join("old"), "").unwrap();
    want_code("a folder in use", registry_reference(&payload, &archives, &out, &scratch), Code::InvalidArgument, "is not empty");
}

// A project may hold an agent's skills: files that are no sources, and links. No page, no can and no staged project has them, and none is refused for them.
#[test]
fn an_agents_skills_are_in_no_page_can_or_stage() {
    let f = Fixture::new();
    let dir = locked(&f);
    let staged = || {
        let pr = crate::frozen::prepare(&f.env(), &dir, &Pick::Here, false).unwrap();
        let at = crate::frozen::frozen_staged(&f.env(), &pr).stage("").unwrap();
        let files = tree(&at);
        rack_project::remove_tree(&at).unwrap();
        pr.close().unwrap();
        files
    };
    let pages = || {
        doc(&f.env(), &dir, &Pick::Here, false, false, None).unwrap();
        tree(&f.at(&dir, "doc"))
    };
    let (stage, page, can) = (staged(), pages(), can_list(&dir).unwrap());
    assert!(stage.contains_key("src/lib.rt") && !can.left_out.iter().any(|p| p == ".agents/"));
    let p = f.open(&dir);
    p.write_skills(&rack_project::Skills::of("0.3.58").unwrap()).unwrap();
    p.close().unwrap();
    assert!(std::fs::symlink_metadata(dir.join(".claude/skills/rattle")).unwrap().is_symlink());
    let with = can_list(&dir).unwrap();
    assert_eq!((staged(), pages(), &with.tree), (stage, page, &can.tree));
    assert_eq!(&with.left_out[..2], [".agents/", ".claude/"]);
}

#[test]
fn the_pages_go_to_a_folder_of_the_users_that_is_empty() {
    let f = Fixture::new();
    let (dir, out) = (locked(&f), f.temp("pages"));
    let r = doc(&f.env(), &dir, &Pick::Here, false, false, Some(&out)).unwrap();
    assert!(r.index == out.join("index.html") && r.crates.iter().all(|c| c.path.starts_with(&out) && c.path.is_file()) && !f.at(&dir, "doc").exists(), "{r:?}");
    let mut written = tree(&out);
    // Pages of an earlier run are replaced, and those that there are no more go.
    std::fs::write(out.join("crates/gone.html"), "an old page").unwrap();
    let list = out.join("rack-pages.sha256");
    let old = format!("{}{}  crates/gone.html\n", std::fs::read_to_string(&list).unwrap(), rack_project::sha256(b"an old page"));
    std::fs::write(&list, old).unwrap();
    doc(&f.env(), &dir, &Pick::Here, false, false, Some(&out)).unwrap();
    assert_eq!(tree(&out), written);
    // Anything else in the folder is somebody's: nothing is touched then, and the refusal says what to do.
    let refused = |what: &str| {
        let before = tree(&out);
        want_code(what, doc(&f.env(), &dir, &Pick::Here, false, false, Some(&out)), Code::InvalidArgument, "give a new folder, or remove this one first");
        assert_eq!(tree(&out), before, "{what}");
    };
    std::fs::write(out.join("notes.txt"), "mine").unwrap();
    refused("a file of theirs");
    std::fs::remove_file(out.join("notes.txt")).unwrap();
    let index = std::fs::read(out.join("index.html")).unwrap();
    std::fs::write(out.join("index.html"), "mine").unwrap();
    refused("a page that was changed");
    std::fs::write(out.join("index.html"), index).unwrap();
    std::fs::rename(&list, out.with_extension("list")).unwrap();
    refused("pages that nothing says are rack's");
    // They are those that go to the cache, which needs no such list.
    doc(&f.env(), &dir, &Pick::Here, false, false, None).unwrap();
    written.remove("rack-pages.sha256").unwrap();
    assert_eq!(tree(&f.at(&dir, "doc")), written);
}

// Whoever hands in the archive may be anybody: one that is not the report's is not even unpacked, and what holds no can is refused by the can's name.
#[test]
fn what_is_proved_is_read_from_the_very_archive_of_the_report() {
    let f = Fixture::new();
    let scratch = f.temp("scratch");
    std::fs::create_dir_all(&scratch).unwrap();
    let data = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../testdata/proved");
    let archive = std::fs::read(data.join("shed.tar.gz")).unwrap();
    let mut report = rack_schema::ProofReport::parse(&std::fs::read(data.join("shed.json")).unwrap()).unwrap();
    let d = registry_proved(&archive, &report, &scratch).unwrap();
    assert_eq!((d.name.as_str(), d.archive.as_str(), d.proved.len()), ("shed", report.archive_sha256.as_str(), 3));
    want_code("a changed archive", registry_proved(&[&archive[..], b"x"].concat(), &report, &scratch), Code::Integrity, "the proof report is of shed@0.3.73, whose archive");
    let junk = b"no archive";
    report.archive_sha256 = rack_project::sha256(junk);
    let e = registry_proved(junk, &report, &scratch).unwrap_err();
    assert!(e.to_string().contains("can shed@0.3.73 cannot be read"), "{e}");
    assert_eq!(std::fs::read_dir(&scratch).unwrap().count(), 0);
}
