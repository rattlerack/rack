//! The index's files, and what a run does to follow them.

use rack_schema::{ReviewPolicy, Status};

use crate::fixture_test::*;
use crate::registry_test::Fixture;
use crate::*;

fn steps(f: &Fixture) -> Vec<String> {
    let mut out = Vec::new();
    for s in f.state.ledger.plan(&f.index()).unwrap() {
        out.push(match s {
            Step::SetOwner { name, owner } => format!("owner {name} {owner}"),
            Step::SetState { name, version, state } => format!("{state} {name}@{version}"),
            Step::Publish { release, owner } => format!("publish {}@{} of {owner}", release.name, release.version),
        });
    }
    out
}

// A run finds what is new, does it, and then finds nothing: a version, a yank and a change of
// owner, each once.
#[test]
fn test_a_run_does_what_the_index_says_once() {
    let mut f = Fixture::with(ReviewPolicy::Required);
    assert_eq!(steps(&f), Vec::<String>::new(), "an empty index and an empty registry");
    let hex = f.submit_tree("hexbite", "1.0.0", &[], "alice");
    let buzz = f.submit_tree("buzztail", "1.0.0", &[], "bob");
    assert_eq!(steps(&f), ["publish buzztail@1.0.0 of bob", "publish hexbite@1.0.0 of alice"]);
    f.publish(&hex);
    assert_eq!(steps(&f), ["publish buzztail@1.0.0 of bob"]);
    f.publish(&buzz);
    assert_eq!(steps(&f), Vec::<String>::new());

    let entry = std::fs::read_to_string(f.entry_file("hexbite")).unwrap();
    std::fs::write(f.entry_file("hexbite"), format!("{entry}yanked = \"a bug in decode\"\n")).unwrap();
    f.edit_entry("buzztail", "\"bob\"", "\"carol\"");
    assert_eq!(steps(&f), ["owner buzztail carol", "yanked hexbite@1.0.0"]);
    let now = f.tick();
    let index = f.index();
    let events = follow(&mut f.reg.state, &index, now).unwrap();
    assert_eq!(events.len(), 2);
    f.reopen();
    assert_eq!(f.state.ledger.release("hexbite", "1.0.0").unwrap().reason.as_deref(), Some("a bug in decode"));
    assert_eq!(f.state.ledger.owner("buzztail"), Some("carol"));
    assert_eq!(steps(&f), Vec::<String>::new());
    let (now, index) = (f.tick(), f.index());
    assert!(follow(&mut f.reg.state, &index, now).unwrap().is_empty(), "a second run did something");

    // Taken back, it is active again.
    f.edit_entry("hexbite", "yanked = \"a bug in decode\"\n", "");
    let (now, index) = (f.tick(), f.index());
    follow(&mut f.reg.state, &index, now).unwrap();
    assert_eq!(f.state.ledger.release("hexbite", "1.0.0").map(|r| (r.state, r.reason.clone())), Some((Status::Active, None)));
}

// An index that takes back what was published is refused, naming the version and the can's file.
#[test]
fn test_an_index_that_changes_what_is_published_is_refused() {
    let mut f = Fixture::new();
    let s = f.submit_tree("hexbite", "1.0.0", &[], "alice");
    f.publish(&s);
    let entry = std::fs::read_to_string(f.entry_file("hexbite")).unwrap();
    let commit = f.index().entries["hexbite"].entry.versions[0].commit.clone();
    let refused = |f: &Fixture, what: &str| {
        let err = f.state.ledger.plan(&f.index()).unwrap_err();
        assert!(rule_of(&err) == RULE_INDEX && err.to_string().contains(what) && err.to_string().contains("hexbite@1.0.0"), "{err}");
        assert_eq!(err.details.get("file").map(String::as_str), Some("cans/hexbite.toml"));
    };
    for (old, new) in [(commit.as_str(), "0123456789abcdef0123456789abcdef01234567"), ("alice/hexbite", "alice/other"), ("folder = \".\"", "folder = \"x\"")] {
        f.edit_entry("hexbite", old, new);
        refused(&f, "from another source");
        std::fs::write(f.entry_file("hexbite"), &entry).unwrap();
    }
    f.edit_entry("hexbite", "version = \"1.0.0\"", "version = \"1.0.1\"");
    refused(&f, "no longer lists it");
    std::fs::remove_file(f.entry_file("hexbite")).unwrap();
    refused(&f, "no longer lists it");
    let table = &entry[entry.find("[[version]]").unwrap()..];
    std::fs::write(f.entry_file("hexbite"), format!("{entry}\n{table}")).unwrap();
    refused(&f, "twice");
    std::fs::write(f.entry_file("hexbite"), format!("{entry}revoked = \"stolen key\"\n")).unwrap();
    let (now, index) = (f.tick(), f.index());
    follow(&mut f.reg.state, &index, now).unwrap();
    std::fs::write(f.entry_file("hexbite"), format!("{entry}yanked = \"stolen key\"\n")).unwrap();
    refused(&f, "a revocation is final");
}

// The folder of entries holds entries alone, each a regular file named as its can.
#[test]
fn test_the_index_holds_entries_alone() {
    let f = Fixture::new();
    f.submit_tree("hexbite", "1.0.0", &[], "alice");
    let cans = f.index_dir().join(CANS_DIR);
    assert_eq!(f.index().entries.keys().collect::<Vec<_>>(), ["hexbite"]);
    let refused = |what: &str| {
        let err = Index::read(&f.index_dir()).unwrap_err();
        assert!(rule_of(&err) == RULE_INDEX && err.to_string().contains(what), "{err}");
    };
    let entry = std::fs::read(f.entry_file("hexbite")).unwrap();
    for name in ["notes.txt", "Hexbite.toml", "core.toml", ".hidden.toml"] {
        // A filesystem without case holds one of two such names: here the wrong one.
        if cans.join(name).exists() {
            std::fs::remove_file(cans.join(name)).unwrap();
        }
        write_file(&cans.join(name), &entry);
        refused(&format!("cans/{name}"));
        std::fs::remove_file(cans.join(name)).unwrap();
        write_file(&f.entry_file("hexbite"), &entry);
    }
    std::os::unix::fs::symlink(f.entry_file("hexbite"), cans.join("link.toml")).unwrap();
    refused("cans/link.toml");
    std::fs::remove_file(cans.join("link.toml")).unwrap();
    std::fs::create_dir(cans.join("dir.toml")).unwrap();
    refused("cans/dir.toml");
    std::fs::remove_dir(cans.join("dir.toml")).unwrap();
    f.edit_entry("hexbite", "owner-id = 5", "owner-id = -5");
    refused("line 3: owner-id");
}
