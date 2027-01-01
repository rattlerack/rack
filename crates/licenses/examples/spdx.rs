//! Makes `spdx/table.gz`, what rack knows of the SPDX licence list, from checkouts of two repositories, each at the
//! version that [`SPDX_VERSION`] and [`FEDORA_VERSION`] name:
//!
//! - github.com/spdx/license-list-data, tag `v3.29.0`;
//! - gitlab.com/fedora/legal/fedora-license-data, tag `fedora-license-data-1.75-1`
//!   (commit e7676ee986caff7f5a4cacc8ef17894af7120139), whose data are under CC0-1.0.
//!
//!     cargo run -p rack-licenses --example spdx -- SPDX FEDORA crates/licenses/spdx/asks.txt crates/licenses/spdx/table.gz
//!
//! A licence is taken that the OSI has approved, the FSF calls free or Fedora allows for code. What Fedora allows for
//! content, documentation, fonts or firmware alone is not taken for that. [`BY_NAME`] has the few that none of the three
//! has. `asks.txt` names those of them that ask
//! something of whoever passes on a program, one on each line, which SPDX does not say.
//!
//! The registry's site reads the table too, for which licences ask something: gzip of lines, each of words parted by a
//! space, of which `L ID asks|free` is a licence that is taken. A change of that form is a change of the site.

use std::collections::BTreeSet;
use std::io::Write;
use std::path::Path;

use rack_schema::{Mode, Value, parse};

/// The versions of the lists that the table is made from. Another one is another table, to be read before it is taken.
const SPDX_VERSION: &str = "3.29.0";
const FEDORA_VERSION: &str = "1.75";

/// Identifiers that Fedora allows and that name no licence: `any` of those that the OSI has approved.
const NO_LICENCE: &[&str] = &["any-OSI", "any-OSI-perl-modules"];

/// Open-source licences that none of the three has, each with why it is taken.
const BY_NAME: &[(&str, &str)] = &[
    // Fedora has libpng-2.0 alone, which libpng has been under since 1.6.36.
    ("Libpng", "zlib's terms, with the names of libpng's authors: of libpng before 1.6.36, which is in Debian main and shipped with every system"),
];

/// The licences that Fedora allows for code, by their SPDX identifiers. An expression of several, or one of Fedora's own
/// names, is no licence of the SPDX list.
fn allowed_by_fedora(checkout: &Path) -> BTreeSet<String> {
    let read = |p: &Path| std::fs::read_to_string(p).unwrap_or_else(|e| panic!("{}: {e}", p.display()));
    let spec = read(&checkout.join("fedora-license-data.spec"));
    let version = spec.lines().find_map(|l| l.strip_prefix("Version:")).map(str::trim);
    assert_eq!(version, Some(FEDORA_VERSION), "the version of Fedora's list");
    let mut allowed = BTreeSet::new();
    for file in std::fs::read_dir(checkout.join("data")).unwrap() {
        let path = file.unwrap().path();
        if path.extension().is_none_or(|e| e != "toml") {
            continue;
        }
        let doc = toml_edit::Document::parse(read(&path)).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
        let status = doc["license"]["status"].as_array().unwrap_or_else(|| panic!("{} has no status", path.display()));
        if status.iter().any(|s| s.as_str() == Some("allowed")) {
            allowed.insert(doc["license"]["expression"].as_str().unwrap().to_string());
        }
    }
    allowed.retain(|id| !NO_LICENCE.contains(&id.as_str()));
    allowed
}

fn json(path: &Path) -> Value {
    let data = std::fs::read(path).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
    parse(&data, Mode::IJson, 0).unwrap_or_else(|e| panic!("{}: {e}", path.display()))
}

fn field<'a>(v: &'a Value, name: &str) -> Option<&'a Value> {
    match v {
        Value::Object(members) => members.iter().find(|m| m.name == name).map(|m| &m.value),
        _ => None,
    }
}

fn text<'a>(v: &'a Value, name: &str) -> &'a str {
    match field(v, name) {
        Some(Value::String(s)) => s,
        other => panic!("{name} is {other:?}"),
    }
}

fn yes(v: &Value, name: &str) -> bool {
    matches!(field(v, name), Some(Value::Bool(true)))
}

fn list<'a>(v: &'a Value, name: &str) -> &'a [Value] {
    match field(v, name) {
        Some(Value::Array(items)) => items,
        other => panic!("{name} is {other:?}"),
    }
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let [checkout, fedora, asks, out] = &args[..] else { panic!("usage: spdx SPDX FEDORA ASKS OUT") };
    let dir = Path::new(checkout).join("json");
    let asks: BTreeSet<String> = std::fs::read_to_string(asks).unwrap().lines().filter(|l| !l.is_empty() && !l.starts_with('#')).map(str::to_string).collect();
    let all = json(&dir.join("licenses.json"));
    assert_eq!(text(&all, "licenseListVersion"), SPDX_VERSION, "the version of SPDX's list");
    let mut lines = vec![format!("V {SPDX_VERSION} {FEDORA_VERSION}")];
    let fedora = allowed_by_fedora(Path::new(fedora));
    for (id, _) in BY_NAME {
        assert!(!fedora.contains(*id), "Fedora has {id} now: it need not be taken by name");
    }
    // Whether one of the three has it. `-or-later` gives all that `-only` does, and more.
    let taken = |l: &Value| {
        let id = text(l, "licenseId");
        let only = id.strip_suffix("-or-later").map(|base| format!("{base}-only"));
        yes(l, "isOsiApproved") || yes(l, "isFsfLibre") || fedora.contains(id) || BY_NAME.iter().any(|(name, _)| *name == id) || only.is_some_and(|only| fedora.contains(&only))
    };
    let (mut open, mut gone) = (BTreeSet::new(), Vec::new());
    for l in list(&all, "licenses") {
        let id = text(l, "licenseId");
        if yes(l, "isDeprecatedLicenseId") {
            gone.push(id);
        } else if taken(l) {
            lines.push(format!("L {id} {}", if asks.contains(id) { "asks" } else { "free" }));
            open.insert(id);
        } else {
            lines.push(format!("N {id}"));
        }
    }
    for id in gone {
        let base = id.trim_end_matches('+');
        let choices: Vec<String> = [format!("{base}-only"), format!("{base}-or-later")].into_iter().filter(|c| open.contains(c.as_str())).collect();
        lines.push(if choices.is_empty() { format!("W {id}") } else { format!("U {id} {}", choices.join(",")) });
    }
    for id in &asks {
        assert!(open.contains(id.as_str()), "asks.txt names {id}, which is no open licence of the list");
    }
    let all = json(&dir.join("exceptions.json"));
    lines.extend(list(&all, "exceptions").iter().filter(|e| !yes(e, "isDeprecatedLicenseId")).map(|e| format!("X {}", text(e, "licenseExceptionId"))));
    let mut gz = flate2::GzBuilder::new().mtime(0).write(Vec::new(), flate2::Compression::best());
    gz.write_all((lines.join("\n") + "\n").as_bytes()).unwrap();
    let data = gz.finish().unwrap();
    std::fs::write(out, &data).unwrap();
    println!("{} licences taken, {} bytes", open.len(), data.len());
}
