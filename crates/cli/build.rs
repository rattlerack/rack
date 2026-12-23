//! Gives the command the toolchain it ships with, which toolchain.txt names by its published archive's file name: the
//! version and the SHA-256 in it. It reads that one line and nothing else, so a build needs no network.

use std::path::Path;

fn main() {
    let file = Path::new(env!("CARGO_MANIFEST_DIR")).join("toolchain.txt");
    println!("cargo::rerun-if-changed={}", file.display());
    let data = std::fs::read_to_string(&file).unwrap_or_else(|e| panic!("cannot read {}: {e}", file.display()));
    let name = data.strip_suffix('\n').unwrap_or(&data);
    let (id, sha256) = parse(name).unwrap_or_else(|| {
        panic!("{}: {name:?} is not the file name of a published toolchain, toolchain-MAJOR.MINOR.PATCH-linux-x86_64-avx2-SHA256.tar.gz", file.display())
    });
    println!("cargo::rustc-env=RACK_TOOLCHAIN_ID={id}");
    println!("cargo::rustc-env=RACK_TOOLCHAIN_SHA256={sha256}");
}

include!("src/toolchain_name.rs");
