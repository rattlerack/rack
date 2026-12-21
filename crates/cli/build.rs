//! Gives the command its version and the id of the SDK it ships with: the `cli` and `sdk` that
//! release/versions.json names, which every release script reads too.

use std::path::Path;

fn main() {
    let file = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../release/versions.json");
    println!("cargo::rerun-if-changed={}", file.display());
    let data = std::fs::read(&file).unwrap_or_else(|e| panic!("cannot read {}: {e}", file.display()));
    let versions: serde_json::Value = serde_json::from_slice(&data).unwrap_or_else(|e| panic!("{}: {e}", file.display()));
    for (member, variable) in [("cli", "RACK_CLI_VERSION"), ("sdk", "RACK_SDK_ID")] {
        let version = versions[member].as_str().unwrap_or_else(|| panic!("{} names no {member}", file.display()));
        let numbers: Vec<&str> = version.split('.').collect();
        let number = |n: &&str| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()) && (*n == "0" || !n.starts_with('0'));
        assert!(numbers.len() == 3 && numbers.iter().all(number), "{}: {member} {version:?} is not MAJOR.MINOR.PATCH", file.display());
        println!("cargo::rustc-env={variable}={version}");
    }
}
