//! What a name may be, and what is already taken (D04).

use crate::names::*;
use crate::{Error, Manifest, ToolchainBazel};

#[test]
fn a_name_is_a_plain_word() {
    let longest = "a".repeat(48);
    for good in ["a", "x9", "hexbite", "base64_url", longest.as_str()] {
        assert!(is_name(good), "{good}");
    }
    let long = "a".repeat(49);
    // The last three: Bazel takes no module that ends in _, and a dot would let a name be a module's.
    for bad in ["", "Hex", "9hex", "_hex", "he-x", "hexé", long.as_str(), "hex_", "can.hex", "hex.bite"] {
        assert!(!is_name(bad), "{bad}");
    }
}

// A project's name is refused where it is given, and the refusal says whose it is.
#[test]
fn taken_names_are_refused_with_whose_they_are() {
    for (name, why) in [
        ("match", "is a keyword of Rattle"),
        ("ghost", "is a keyword of Rattle"),
        ("rattle", "is Rattle's own Bazel module"),
        ("std", "is a crate of Rattle's library"),
        ("arena", "is a crate of Rattle's library"),
        ("process", "is a crate of Rattle's library"),
        ("bazel_tools", "is Bazel's own module"),
        ("rack", "is a name rack and its registries use themselves"),
        ("catalog", "is a name rack and its registries use themselves"),
        ("hexbite_test", "ends in _test, which names a project's tests"),
    ] {
        let Err(Error::Field(e)) = Manifest::new(name, "lib", "0.1.0", "0.1.0").check() else { panic!("{name} is accepted") };
        assert_eq!((e.path.as_str(), e.msg), ("name", format!("{name:?} is reserved: it {why}")));
    }
    for free in ["hexbite", "buzztail", "tincan", "testing", "racket", "cancan"] {
        assert_eq!(reserved(free), None, "{free}");
    }
}

// A program's command would hide these, or they it; each could be a name otherwise, or the list says nothing.
#[test]
fn standard_commands_are_no_programs_names() {
    for name in ["ls", "test", "sudo", "sha256sum", "cd", "python3"] {
        assert!(standard_command(name), "{name}");
    }
    for name in ["flint", "framed", "lsx", ""] {
        assert!(!standard_command(name), "{name}");
    }
    let listed: Vec<&str> = COMMANDS.split_whitespace().collect();
    assert!(listed.iter().all(|c| is_name(c)) && listed.is_sorted_by(|a, b| a < b), "{listed:?}");
}

#[test]
fn a_toolchain_takes_its_crates_and_modules() {
    let bazel = ToolchainBazel { module: "rattle".into(), registry: "bootstrap-registry".into(), distdir: "distfiles".into(), build_flags: vec![] };
    let d = "0".repeat(64);
    let inventory = ["bin/bazel", "bootstrap-registry/bazel_registry.json", "bootstrap-registry/modules/zlib/1.3.1/MODULE.bazel", "rattle/library/BUILD.bazel", "rattle/library/json/src/lib.rt", "rattle/tools/frames/x"]
        .map(|p| format!("{d}  {p}\n"))
        .concat();
    let names = ToolchainNames::read(inventory.as_bytes(), &bazel);
    assert_eq!((names.crates.iter().map(String::as_str).collect::<Vec<_>>(), names.modules.iter().map(String::as_str).collect::<Vec<_>>()), (vec!["json"], vec!["zlib"]));
    // A crate of that name could not be built beside the can; a module is no clash for one already published.
    for (name, new, clash) in [("json", true, true), ("json", false, true), ("zlib", true, true), ("zlib", false, false), ("frames", true, false)] {
        assert_eq!(names.clash(name, new).is_some(), clash, "{name}, new: {new}");
    }
    assert_eq!((module_name("zlib").as_str(), can_of_module("can.zlib"), can_of_module("zlib")), ("can.zlib", Some("zlib"), None));
}

// Whether a toolchain can leave a crate's tests out is read from the parameters of its rule, and from nothing else of the file.
#[test]
fn the_rules_say_whether_tests_can_be_left_out() {
    let rules = |parameters: &str, rest: &str| format!("load(\"x\")\n\ndef rattle_library({parameters}):\n    pass\n{rest}");
    for (text, want) in [
        (rules("name, deps = [], test_deps = [], has_tests = True, **kwargs", ""), true),
        (rules("\n        name,\n        has_tests=True,\n        **kwargs", ""), true),
        (rules("name, deps = [], test_deps = [], **kwargs", "    has_tests = 1\n\ndef rattle_test(name, has_tests = True):\n    pass\n"), false),
        (rules("name, had_has_tests = True, value = has_tests", ""), false),
        ("def other(has_tests):\n    pass\n".to_string(), false),
        (String::new(), false),
    ] {
        assert_eq!(can_leave_tests_out(&text), want, "{text}");
    }
}
