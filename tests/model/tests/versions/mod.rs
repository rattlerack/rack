//! A version of rack's as the Lean model has it (`Rack.Project.Version`), and versions to draw from.
#![allow(dead_code)]

use lungo::Nat;
use rack_model::project as formal;
use rack_schema::version::Part;
use rack_schema::Version;

/// Versions that only their numbers, only their pre-release parts or only their build metadata tell apart, and whose order as text is another.
pub const VERSIONS: [&str; 16] = [
    "0.1.0-preview.9", "0.1.0-preview.23", "0.1.0", "0.9.0", "0.10.0", "1.0.0-1", "1.0.0-rc", "1.0.0-rc.2", "1.0.0-rc.10", "1.0.0-rc.a", "1.0.0-RC.2", "1.0.0", "1.0.0+zstd.1.5.5", "1.1.0-rc.1", "1.1.0", "2.0.0",
];

pub fn model_version(v: &Version) -> formal::Version {
    let part = |p: &Part| match p {
        Part::Number(n) => formal::Part::Number { n: Nat::from(*n) },
        Part::Word(w) => formal::Part::Word { codes: w.bytes().map(|b| Nat::from(u64::from(b))).collect() },
    };
    formal::Version { major: Nat::from(v.major), minor: Nat::from(v.minor), patch: Nat::from(v.patch), pre: v.pre.iter().map(part).collect() }
}

pub fn model_of(v: &str) -> formal::Version {
    model_version(&Version::of(v))
}

/// A version of rack's or of a toolchain, three numbers.
pub fn model_plain(v: rack_release::Version) -> formal::Version {
    model_of(&v.to_string())
}
