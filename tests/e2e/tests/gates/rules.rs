//! What rack knows of Rattle's rules and of its library, against the toolchain's own files.

use std::collections::BTreeSet;

use rack_e2e::rules::{RULE_FILES, taken_by_rules, undecided_attributes, undecided_libraries};
use rack_e2e::*;
use rack_registrytest::Outcome;

/// Every parameter and attribute of the rules, and every crate of the library, is decided on in rack, and each that rack knows is there. One that
/// is new or gone is named: it is decided on in crates/project/src/attributes.rs or crates/schema/src/libraries.rs before the toolchain is released.
pub fn a_toolchains_rules_and_libraries_are_those_rack_knows() -> Outcome {
    let (_, archive) = real_toolchain()?;
    let id = manifest_of(&archive).id;
    let top = format!("{}{id}/rattle/", rack_schema::TOOLCHAIN_ARCHIVE_TOP_PREFIX);
    let texts = RULE_FILES.map(|name| {
        let data = rack_transport::read_member(&archive[..], &format!("{top}bazel/{name}"), 1 << 20).expect("the toolchain's archive");
        String::from_utf8(data.unwrap_or_else(|| panic!("the toolchain has no bazel/{name}"))).expect("the rules are text")
    });
    let folders: BTreeSet<String> = members_of(&archive).into_iter().filter_map(|path| Some(path.strip_prefix(&top)?.strip_prefix("library/")?.strip_suffix("/BUILD.bazel")?.to_string())).filter(|name| !name.contains('/')).collect();
    let rules = taken_by_rules(&texts.each_ref().map(String::as_str)).unwrap_or_else(|why| panic!("the rules of toolchain {id} cannot be read: {why}"));
    let undecided = [undecided_attributes(&rules), undecided_libraries(&folders)].concat();
    assert!(undecided.is_empty(), "toolchain {id} is not the one that rack knows:\n{}", undecided.join("\n"));
    Ok(())
}
