//! NOTICE names what the released rack is made of: each crate that is linked into it, with its version and licence.

use std::collections::BTreeSet;
use std::path::Path;
use std::process::Command;

/// The target of the released executable, which NOTICE describes.
const TARGET: &str = "x86_64-unknown-linux-musl";

/// What Cargo links into rack for the released target, without build scripts and procedural macros: rack's own crates by
/// name, and each other's name, version and licence.
fn linked(root: &Path) -> (BTreeSet<String>, BTreeSet<String>) {
    // A test binary that runs by itself has no Cargo named: QuickRust then finds the crates that it built it from.
    let cargo = std::env::var_os("CARGO").unwrap_or_else(|| "qrust".into());
    let out = Command::new(&cargo)
        .args(["tree", "--locked", "--offline", "-p", "rack-cli", "-e", "normal,no-proc-macro", "--target", TARGET, "--prefix", "none", "--format", "{p}|{l}"])
        .current_dir(root)
        .env("DBUS_SESSION_BUS_ADDRESS", "disabled:")
        .output()
        .unwrap_or_else(|e| panic!("cannot run {cargo:?}: {e}"));
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    let (mut own, mut others) = (BTreeSet::new(), BTreeSet::new());
    for line in String::from_utf8(out.stdout).unwrap().lines() {
        let (package, licence) = line.trim_end_matches(" (*)").split_once('|').unwrap_or_else(|| panic!("{line:?}"));
        let mut words = package.split(' ');
        let (name, version) = (words.next().unwrap(), words.next().unwrap().trim_start_matches('v'));
        if words.next().is_some() {
            own.insert(name.to_string());
        } else {
            // Cargo's older form A/B means A OR B.
            others.insert(format!("{name} {version} {}", licence.split('/').map(str::trim).collect::<Vec<_>>().join(" OR ")));
        }
    }
    (own, others)
}

/// The part of a text between two others, each of which it has.
fn between<'a>(text: &'a str, from: &str, to: &str) -> &'a str {
    let rest = &text[text.find(from).unwrap_or_else(|| panic!("NOTICE has no {from:?}")) + from.len()..];
    &rest[..rest.find(to).unwrap_or_else(|| panic!("NOTICE has no {to:?} after {from:?}"))]
}

#[test]
fn notice_lists_the_crates_that_rack_links_with_their_versions_and_licences() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let notice = std::fs::read_to_string(root.join("NOTICE")).unwrap();
    let (own, others) = linked(&root);
    assert!(own.contains("rack-cli") && others.len() > 50, "{own:?} {others:?}");

    let listed: BTreeSet<String> = between(&notice, "The crates rack's libraries use:\n", "\nRun only while compiling them").lines().filter(|l| !l.is_empty()).map(|l| l.split_whitespace().collect::<Vec<_>>().join(" ")).collect();
    let (lacks, extra): (Vec<_>, Vec<_>) = (others.difference(&listed).collect(), listed.difference(&others).collect());
    assert!(lacks.is_empty() && extra.is_empty(), "NOTICE does not list what rack links.\nIt lacks: {lacks:#?}\nIt has, and rack does not link: {extra:#?}");

    let named: BTreeSet<String> = between(&notice, "(crates/cli) is rack's libraries (", ")").split([',', ' ', '\n']).filter(|w| w.starts_with("rack-")).map(str::to_string).collect();
    assert_eq!(named, own, "the libraries of rack's own that NOTICE names");
}

/// Without this feature of sha2's, a toolchain's check on such a processor takes ten times as long, and nothing else tells.
#[test]
#[cfg(target_arch = "aarch64")]
fn a_64_bit_arm_processors_own_sha_256_instructions_are_used() {
    let cargo = std::env::var_os("CARGO").unwrap_or_else(|| "qrust".into());
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let out = Command::new(&cargo)
        .args(["tree", "--locked", "--offline", "-p", "rack-cli", "-e", "normal", "-i", "sha2", "--depth", "0", "--format", "{f}"])
        .current_dir(root)
        .env("DBUS_SESSION_BUS_ADDRESS", "disabled:")
        .output()
        .unwrap_or_else(|e| panic!("cannot run {cargo:?}: {e}"));
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    let features = String::from_utf8(out.stdout).unwrap();
    assert!(features.trim().split(',').any(|f| f == "asm"), "sha2's features: {features}");
}
