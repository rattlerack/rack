//! The release line a build is given, whole or not at all.

use std::collections::BTreeMap;

use rack_registrytest::{RELEASES, ReleaseLine};

use crate::*;

type Inputs = BTreeMap<&'static str, String>;

fn bake_of(inputs: &Inputs) -> std::result::Result<Option<String>, String> {
    bake(&|name| inputs.get(name).cloned().unwrap_or_default())
}

#[test]
fn a_release_build_carries_the_line_it_is_given() {
    let fixture = ReleaseLine::new();
    let line = parse_baked(&bake_of(&fixture.build_inputs()).unwrap().expect("a release build has a line"));
    assert_eq!((line.registry.as_str(), line.channel.as_str(), line.environment.as_str()), (RELEASES, "nightly", "staging"));
    let keys = fixture.roots.each_ref().map(|k| k.public()).to_vec();
    assert_eq!((&line.roots, &line.charter_roots), (&keys, &keys));
}

// The registry and roots describe a registry, and may surround any build: the channel alone makes
// one a release.
#[test]
fn a_build_without_a_channel_is_one_from_source() {
    assert_eq!(bake_of(&Inputs::new()), Ok(None));
    let mut inputs = ReleaseLine::new().build_inputs();
    inputs.remove("RATTLERACK_RELEASE_CHANNEL");
    assert_eq!(bake_of(&inputs), Ok(None));
    assert_eq!(baked(), None, "this test build carries a release line; build the tests without RATTLERACK_*");
}

#[test]
fn a_release_build_with_part_of_a_line_fails_and_names_what_is_wrong() {
    let whole = ReleaseLine::new().build_inputs();
    let keys: Vec<String> = whole["RATTLERACK_ROOT_PUBKEYS"].split(',').map(str::to_string).collect();
    for (name, value, want) in [
        ("RATTLERACK_RELEASES_REGISTRY_URL", String::new(), "is not given RATTLERACK_RELEASES_REGISTRY_URL"),
        ("RATTLERACK_ROOT_PUBKEYS", String::new(), "is not given RATTLERACK_ROOT_PUBKEYS"),
        ("RATTLERACK_CHARTER_ROOT_PUBKEYS", String::new(), "is not given RATTLERACK_CHARTER_ROOT_PUBKEYS"),
        ("RATTLERACK_RELEASES_REGISTRY_URL", "http://releases.test".into(), "must be an https URL"),
        ("RATTLERACK_RELEASES_REGISTRY_URL", "https://releases.test/".into(), "with no trailing slash"),
        ("RATTLERACK_RELEASE_CHANNEL", "stable".into(), "must be release or nightly"),
        ("RATTLERACK_SIGNING_ENVIRONMENT", "dev".into(), "must be prod or staging"),
        ("RATTLERACK_ROOT_PUBKEYS", keys[..2].join(","), "RATTLERACK_ROOT_PUBKEYS has 2 root(s)"),
        ("RATTLERACK_CHARTER_ROOT_PUBKEYS", format!("{},{},{}", keys[0], keys[1], keys[0]), "twice"),
        ("RATTLERACK_ROOT_PUBKEYS", format!("{},{},not-a-key", keys[0], keys[1]), "is not a minisign public key"),
    ] {
        let mut inputs = whole.clone();
        inputs.insert(name, value.clone());
        let refused = bake_of(&inputs).unwrap_err();
        assert!(refused.contains(want), "{name}={value:?}: {refused}");
    }
}
