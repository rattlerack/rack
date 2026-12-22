//! Gives the command its version and the id of the SDK it ships with: what release/versions/cli.txt and
//! sdk.txt hold.

use std::path::Path;

fn main() {
    for (name, variable) in [("cli", "RACK_CLI_VERSION"), ("sdk", "RACK_SDK_ID")] {
        let file = Path::new(env!("CARGO_MANIFEST_DIR")).join(format!("../../release/versions/{name}.txt"));
        println!("cargo::rerun-if-changed={}", file.display());
        let data = std::fs::read_to_string(&file).unwrap_or_else(|e| panic!("cannot read {}: {e}", file.display()));
        let version = data.strip_suffix('\n').unwrap_or(&data);
        let numbers: Vec<&str> = version.split('.').collect();
        let number = |n: &&str| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()) && (*n == "0" || !n.starts_with('0'));
        assert!(numbers.len() == 3 && numbers.iter().all(number), "{}: {version:?} is not MAJOR.MINOR.PATCH", file.display());
        println!("cargo::rustc-env={variable}={version}");
    }
}
