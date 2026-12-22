//! Gives the command the id of the SDK it ships with: what release/versions/sdk.txt holds.

use std::path::Path;

fn main() {
    let file = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../release/versions/sdk.txt");
    println!("cargo::rerun-if-changed={}", file.display());
    let data = std::fs::read_to_string(&file).unwrap_or_else(|e| panic!("cannot read {}: {e}", file.display()));
    let id = data.strip_suffix('\n').unwrap_or(&data);
    let numbers: Vec<&str> = id.split('.').collect();
    let number = |n: &&str| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()) && (*n == "0" || !n.starts_with('0'));
    assert!(numbers.len() == 3 && numbers.iter().all(number), "{}: {id:?} is not MAJOR.MINOR.PATCH", file.display());
    println!("cargo::rustc-env=RACK_SDK_ID={id}");
}
