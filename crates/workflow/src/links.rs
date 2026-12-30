//! One crate for each C library (specification sections 7.1, 8.2 and 8.3). Two that say in rack.toml that they bring the same one are refused
//! as rack locks. Two whose build scripts link different static libraries of one name are refused once the scripts have run, whatever they say:
//! the linker takes the first and is quiet about it.

use std::collections::BTreeMap;

use rack_failure::{Code, Error, Result};
use rack_project::{Owner, Workspace, clash};
use rack_schema::{Manifest, ReadFrom, in_variable};

use crate::archive::Cans;
use crate::staged::Staged;

/// Refuses two crates of a graph, members or cans, that say that they bring the same library.
pub(crate) fn check_owners(w: &Workspace, cans: &Cans) -> Result<()> {
    let all: BTreeMap<&str, &Manifest> = w.members.iter().map(|m| &m.manifest).chain(cans.values().map(|can| &can.manifest)).map(|m| (m.name.as_str(), m)).collect();
    let owners: Vec<Owner> = all.values().filter_map(|m| Some(Owner { name: m.name.clone(), library: in_variable(m.links.as_deref()?) })).collect();
    let Some((one, other)) = clash(&owners) else { return Ok(()) };
    let is_member = |name: &str| w.by_name(name).is_some();
    let told = |name: &str| {
        let m = all[name];
        let place = |m: &Manifest| if is_member(&m.name) { ReadFrom::Folder } else { ReadFrom::Registry };
        let users: Vec<&str> = all.values().filter(|user| user.asks(place(user)).contains_key(name)).map(|user| user.name.as_str()).collect();
        let used = match users.split_last() {
            None => "which no other crate here uses".into(),
            Some((last, [])) => format!("which {last} uses"),
            Some((last, rest)) => format!("which {} and {last} use", rest.join(", ")),
        };
        if is_member(name) { format!("{name} here, {used}") } else { format!("{name}@{}, {used}", m.version) }
    };
    let library = all[one.name.as_str()].links.as_deref().unwrap_or_default();
    let message = format!("two crates bring the C library {library:?}, and only one may: {}; and {}", told(&one.name), told(&other.name));
    Err(Error::new(Code::Resolution, message).with("library", library).with("crates", format!("{},{}", one.name, other.name)).hint("have them all use one of the two, or a version of a crate above that does; `links` in a crate's rack.toml says which library it brings"))
}

/// Refuses a program, or the tests of a crate, that is linked with different static libraries of one name from two crates. The same file from
/// both, such as the system's own, is one library.
pub(crate) fn check_static(st: &Staged) -> Result<()> {
    for target in &st.targets {
        let Some((_, linked)) = st.code.get(target) else { continue };
        let mut owners: Vec<(Owner, String)> = vec![];
        for name in linked.program.crates.union(&linked.tests.crates) {
            // The programs of a package have the one script that it has.
            let script = st.workspace.by_name(name).map_or_else(|| st.scripts.get(name), |m| st.script_of(m));
            let Some(script) = script else { continue };
            for (library, digest) in script.static_libraries()? {
                if !owners.iter().any(|(o, held)| o.library == library && *held == digest) {
                    owners.push((Owner { name: name.clone(), library }, digest));
                }
            }
        }
        let owners: Vec<Owner> = owners.into_iter().map(|(o, _)| o).collect();
        if let Some((one, other)) = clash(&owners) {
            let message = format!("{target} is linked with two static libraries called {:?} that are not the same: the build script of {} links one, and that of {} the other. The program would have the functions of only one of them", one.library, one.name, other.name);
            return Err(Error::new(Code::BuildFailed, message).with("library", &one.library).with("crates", format!("{},{}", one.name, other.name)).hint("have one crate bring the library and the other use that crate, or give one of the two another name"));
        }
    }
    Ok(())
}
