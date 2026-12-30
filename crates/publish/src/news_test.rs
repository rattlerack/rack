use std::collections::BTreeMap;

use rack_failure::Code;
use rack_schema::{Entry, Manifest, Seen, SeenCan, SeenTag};

use crate::index::{Index, Indexed};
use crate::news::*;
use crate::recipe::Recipe;

fn commit(c: char) -> String {
    c.to_string().repeat(40)
}

fn recipe(name: &str, version: &str) -> Vec<u8> {
    format!("# by hand\nschema = 1\nname = \"{name}\"\nkind = 'lib'\nversion = '{version}'   # the author's\ntoolchain = \"0.1.0\"\ndescription = \"Version {version} of it\"\n").into_bytes()
}

/// An index with one can of these versions, each with its commit and whether a recipe packages it.
fn index(name: &str, head: &str, versions: &[(&str, char, bool)]) -> Index {
    let mut text = format!("schema = 1\nowner = \"alice\"\nowner-id = 5\n{head}");
    let mut recipes = BTreeMap::new();
    for (version, at, by_recipe) in versions {
        text +=
            &format!("\n[[version]]\nversion = \"{version}\"\nrepository = \"https://github.com/alice/tools\"\nfolder = \"{name}\"\ncommit = \"{}\"\nsha256 = \"{}\"\n", commit(*at), "ab".repeat(32));
        if *by_recipe {
            let data = recipe(name, version);
            text += &format!("recipe = \"{}\"\n", rack_project::sha256(&data));
            recipes.insert((name.to_string(), version.to_string()), Recipe { manifest: data, script: None });
        }
    }
    let entry = Entry::parse(name, text.as_bytes()).unwrap();
    Index { entries: [(name.to_string(), Indexed { entry, data: text.into_bytes() })].into(), recipes }
}

fn seen(tags: &[(&str, char)], pre: &[&str], pulls: &[&str]) -> SeenCan {
    let texts = |l: &[&str]| l.iter().map(|s| s.to_string()).collect();
    SeenCan { tags: tags.iter().map(|(name, at)| SeenTag { name: name.to_string(), commit: commit(*at) }).collect(), pre_releases: texts(pre), pulls: texts(pulls) }
}

fn news(index: &Index, seen: &SeenCan) -> News {
    let cans = followed(index).unwrap();
    assert_eq!(cans.len(), 1);
    cans[0].news(seen).unwrap()
}

#[test]
fn test_the_newest_stable_tag_is_brought_with_the_last_recipe() {
    let i = index("wire", "", &[("1.9.0", 'a', true), ("1.10.0", 'b', true)]);
    let tags = [("v1.9.0", 'a'), ("v1.10.0", 'b'), ("v1.11.0", 'c'), ("v1.12.0", 'd'), ("v2.0.0", 'e'), ("v2.0.0-rc.1", 'f'), ("v3.0", 'f'), ("vv3.0.0", 'f'), ("other-3.0.0", 'f'), ("v03.0.0", 'f')];
    let n = news(&i, &seen(&tags, &["v2.0.0"], &["1.11.0"]));
    let b = n.brought.unwrap();
    assert_eq!((b.version.as_str(), b.commit, b.tag.as_str()), ("1.12.0", commit('d'), "v1.12.0"));
    // The version alone is another: not even the description that names the old one.
    let want = String::from_utf8(recipe("wire", "1.10.0")).unwrap().replace("'1.10.0'", "\"1.12.0\"");
    assert_eq!(String::from_utf8(b.recipe.manifest.clone()).unwrap(), want);
    assert_eq!(Manifest::parse(&b.recipe.manifest).unwrap().version, "1.12.0");
}

#[test]
fn test_each_reason_to_bring_nothing_is_told() {
    let i = index("wire", "", &[("1.0.0", 'a', true)]);
    let nothing = |i: &Index, s: &SeenCan, next: Next, why: &str| {
        let n = news(i, s);
        assert_eq!((&n.next, &n.brought), (&next, &None));
        assert!(n.why.contains(why), "{}", n.why);
    };
    let own = ("v1.0.0", 'a');
    let v = |s: &str| s.to_string();
    nothing(&i, &seen(&[own, ("v0.9.0", 'b')], &[], &[]), Next::Current, "no tag is newer than wire@1.0.0");
    nothing(&i, &seen(&[own, ("v1.1.0", 'b'), ("v1.2.0", 'c')], &[], &["1.2.0"]), Next::Asked { version: v("1.2.0") }, "a pull request");
    nothing(
        &i,
        &seen(&[own, ("v1.1.0", 'b'), ("1.1.0", 'c')], &[], &[]),
        Next::Unclear { version: v("1.1.0") },
        &format!("the tag v1.1.0 is at commit {}, and the tag 1.1.0 is at commit {}", commit('b'), commit('c')),
    );
    // A repository of many libraries: its tags are of another, whose number this one never had.
    nothing(&i, &seen(&[("v1.4.0", 'b')], &[], &[]), Next::Untagged { version: v("1.0.0") }, "is not at a tag of its number: https://github.com/alice/tools has no tag 1.0.0 or v1.0.0");
    // Moved since, or another library's: both commits are named.
    let n = news(&i, &seen(&[("v1.0.0", 'c'), ("v1.4.0", 'b')], &[], &[]));
    assert_eq!((n.next, n.brought), (Next::Moved { version: v("1.0.0") }, None));
    for part in ["is not at a tag of its number", &commit('a'), &commit('c'), "moved since", "another library's"] {
        assert!(n.why.contains(part), "{}", n.why);
    }
    let stopped = index("wire", "bot = false\n", &[("1.0.0", 'a', true)]);
    nothing(&stopped, &seen(&[own, ("v1.1.0", 'b')], &[], &[]), Next::Stopped, "bot = false");
    // Two tags of the version at one commit are one.
    assert!(news(&i, &seen(&[own, ("v1.1.0", 'b'), ("1.1.0", 'b')], &[], &[])).brought.is_some());
}

#[test]
fn test_a_can_is_followed_by_its_newest_version() {
    // Withdrawn or not, and in whatever order they are listed.
    assert_eq!(followed(&index("wire", "", &[("2.0.0", 'b', true), ("1.0.0", 'a', false)])).unwrap()[0].newest.version, "2.0.0");
    assert!(followed(&index("wire", "", &[("1.0.0", 'a', true), ("2.0.0", 'b', false)])).unwrap().is_empty());
    // A recipe that is not the one its version names is refused.
    let mut i = index("wire", "", &[("1.0.0", 'a', true)]);
    i.recipes.insert(("wire".into(), "1.0.0".into()), Recipe { manifest: recipe("wire", "1.0.1"), script: None });
    assert_eq!(followed(&i).unwrap_err().code, Code::Policy);
}

#[test]
fn test_what_was_seen_is_of_the_cans_that_are_followed() {
    let i = index("wire", "", &[("1.0.0", 'a', true)]);
    let of = |names: &[&str]| Seen { cans: names.iter().map(|n| (n.to_string(), SeenCan::default())).collect() };
    let refused = |i: &Index, s: &Seen, what: &str| {
        let e = match_seen(&followed(i).unwrap(), s).unwrap_err();
        assert!(e.code == Code::InvalidArgument && e.to_string().contains(what), "{e}");
    };
    refused(&i, &of(&[]), "tells nothing of wire");
    refused(&i, &of(&["wire", "hexbite"]), "tells of hexbite");
    assert!(match_seen(&followed(&i).unwrap(), &of(&["wire"])).unwrap()[0].is_some());
    let stopped = index("wire", "bot = false\n", &[("1.0.0", 'a', true)]);
    assert!(match_seen(&followed(&stopped).unwrap(), &of(&[])).unwrap()[0].is_none());
}

// The author's C may need the script in the next version as it did in the last.
#[test]
fn test_a_new_version_keeps_the_build_script_of_the_last() {
    let mut i = index("wire", "", &[("1.0.0", 'a', true)]);
    let last = Recipe { manifest: recipe("wire", "1.0.0"), script: Some(b"fn main() {}\n".to_vec()) };
    let entry = i.entries.get_mut("wire").unwrap();
    entry.entry.versions[0].recipe = Some(last.digest());
    i.recipes.insert(("wire".into(), "1.0.0".into()), last.clone());
    let b = news(&i, &seen(&[("v1.0.0", 'a'), ("v1.1.0", 'b')], &[], &[])).brought.unwrap();
    assert_eq!((b.recipe.script.clone(), Manifest::parse(&b.recipe.manifest).unwrap().version.as_str()), (last.script, "1.1.0"));
}

// A can whose newest version is a pre-release gets the next one, and its release once that is tagged. One that has had a later release gets
// no more pre-releases by itself.
#[test]
fn test_a_pre_release_is_followed_by_the_next_and_by_its_release() {
    let i = index("wire", "", &[("0.1.0-preview.9", 'a', true)]);
    let of = |i: &Index, tags: &[(&str, char)], pre: &[&str]| news(i, &seen(tags, pre, &[])).brought.map(|b| (b.version, b.tag, Manifest::parse(&b.recipe.manifest).unwrap().version));
    let brings = |version: &str| Some((version.to_string(), format!("v{version}"), version.to_string()));
    let tags = [("v0.1.0-preview.9", 'a'), ("v0.1.0-preview.23", 'b'), ("v0.1.0-preview.10", 'c'), ("v0.1.0-nightly", 'd'), ("v0.1.0-preview.024", 'e')];
    // Its own release on GitHub is marked as a pre-release, as it is.
    assert_eq!(of(&i, &tags, &["v0.1.0-preview.23"]), brings("0.1.0-preview.23"));
    let with = |more: &[(&'static str, char)]| tags.iter().chain(more).copied().collect::<Vec<_>>();
    assert_eq!(of(&i, &with(&[("v0.1.0", 'f'), ("v0.2.0-preview.1", 'e')]), &[]), brings("0.1.0"));
    assert_eq!(of(&i, &with(&[("v0.1.0", 'f')]), &["v0.1.0"]), brings("0.1.0-preview.23"), "a release that its author marks as a pre-release");
    let released = index("wire", "", &[("0.1.0-preview.9", 'a', true), ("0.1.0", 'f', true)]);
    assert_eq!(of(&released, &with(&[("v0.1.0", 'f'), ("v0.2.0-preview.1", 'e')]), &[]), None);
    // A tag may say what the version is built from, and what follows the plus sign is kept.
    assert_eq!(of(&index("wire", "", &[("2.0.8+zstd.1.5.4", 'a', true)]), &[("v2.0.8+zstd.1.5.4", 'a'), ("v2.0.9+zstd.1.5.5", 'b')], &[]), brings("2.0.9+zstd.1.5.5"));
}
