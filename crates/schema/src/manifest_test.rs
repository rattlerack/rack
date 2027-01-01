use std::collections::BTreeMap;

use crate::*;

const DEMO: &str = r#"schema = 1
name = "demo"
kind = "bin"
version = "0.1.0"
toolchain = "0.1.0"

[dependencies]
tincan = "1.0.0"
"#;

fn parse(text: &str) -> Result<Manifest, Error> {
    Manifest::parse(text.as_bytes())
}

/// DEMO with `old` replaced.
fn demo(old: &str, new: &str) -> String {
    assert!(DEMO.contains(old), "the demo has no {old:?}");
    DEMO.replacen(old, new, 1)
}

fn canon(m: &Manifest) -> String {
    String::from_utf8(canonical(&m.value()).unwrap()).unwrap()
}

#[test]
fn reads_every_field() {
    let m = parse(DEMO).unwrap();
    assert_eq!((m.name.as_str(), m.kind.as_str(), m.version.as_str(), m.toolchain.as_str()), ("demo", "bin", "0.1.0", "0.1.0"));
    assert_eq!(m.dependencies, BTreeMap::from([("tincan".to_string(), "1.0.0".to_string())]));
    assert_eq!((&m.description, &m.homepage, &m.license), (&None, &None, &None));
    let m = parse(&demo("\n[dep", "description = \"Hex\"\nhomepage = \"https://example.test/x\"\nlicense = \"MIT\"\n\n[dep")).unwrap();
    let a = m.author_metadata().unwrap();
    assert_eq!((a.description.as_str(), a.homepage.as_str(), a.license.as_str()), ("Hex", "https://example.test/x", "MIT"));
    assert!(parse(&demo("\n[dependencies]\ntincan = \"1.0.0\"\n", "")).unwrap().dependencies.is_empty(), "a manifest may name no dependency");
}

// What the lock hashes is the content alone, without the version.
#[test]
fn canonical_form_is_of_the_content() {
    let want = r#"{"dependencies":{"hexbite":"1.1.0","tincan":"1.0.0"},"kind":"bin","name":"demo","schema":1,"toolchain":"0.1.0"}"#;
    for text in [
        demo("tincan", "hexbite = \"1.1.0\"\ntincan"),
        demo("tincan", "hexbite = \"1.1.0\"\ntincan").replacen("version = \"0.1.0\"", "version = \"0.2.7\"", 1),
        demo("tincan = \"1.0.0\"\n", "# frames\r\n  tincan='1.0.0' # pinned\r\n\"hexbite\"   = \"1.1.0\""),
        "# mine\ndependencies = { tincan = \"1.0.0\", hexbite = \"1.1.0\" }\ntoolchain = \"0.1.0\"\nversion = \"0.1.0\"\nkind = \"bin\"\nname = \"demo\"\nschema = 1\n".to_string(),
        "dependencies.tincan = \"1.0.0\"\ndependencies.hexbite = \"1.1.0\"\ntoolchain = \"0.1.0\"\nversion = \"0.1.0\"\nkind = \"bin\"\nname = \"demo\"\nschema = 1\n".to_string(),
    ] {
        assert_eq!(canon(&parse(&text).unwrap()), want, "{text}");
    }
    let bare = parse(&demo("\n[dependencies]\ntincan = \"1.0.0\"\n", "")).unwrap();
    assert_eq!(bare, parse(&demo("tincan = \"1.0.0\"\n", "")).unwrap());
    assert_eq!(canon(&bare), r#"{"dependencies":{},"kind":"bin","name":"demo","schema":1,"toolchain":"0.1.0"}"#);
    let described = parse(&demo("\n[dep", "description = \"Hex\"\n\n[dep")).unwrap();
    assert!(canon(&described).starts_with(r#"{"dependencies":{"tincan":"1.0.0"},"description":"Hex","kind":"bin""#), "{}", canon(&described));
}

// const-eval is off unless declared, and declaring it off is not declaring it: the lock of a
// manifest without it stays fresh.
#[test]
fn const_eval_is_off_unless_declared() {
    let off = parse(DEMO).unwrap();
    assert!(!off.const_eval);
    assert_eq!(parse(&demo("\n[dep", "const-eval = false\n\n[dep")).unwrap(), off);
    assert!(!off.text().contains("const-eval"), "{}", off.text());
    let text = demo("\n[dep", "const-eval = true # a table of Moves\n\n[dep");
    let on = parse(&text).unwrap();
    assert!(on.const_eval);
    assert_eq!(canon(&on), r#"{"const-eval":true,"dependencies":{"tincan":"1.0.0"},"kind":"bin","name":"demo","schema":1,"toolchain":"0.1.0"}"#);
    assert_eq!(parse(&on.text()).unwrap(), on);
    assert_eq!(edited(&text, add("tincan", "1.1.0")), text.replace("\"1.0.0\"", "\"1.1.0\""));
}

// The library that a crate brings is part of what its lock rests on, and a crate that says none is as it was.
#[test]
fn links_names_a_library_as_the_linker_does() {
    let off = parse(&demo("", "")).unwrap();
    assert_eq!((&off.links, off.text().contains("links"), canon(&off).contains("links")), (&None, false, false));
    let on = parse(&demo("\n[dep", "links = \"git-2\" # libgit-2\n\n[dep")).unwrap();
    assert_eq!(on.links.as_deref(), Some("git-2"));
    assert_eq!(canon(&on), r#"{"dependencies":{"tincan":"1.0.0"},"kind":"bin","links":"git-2","name":"demo","schema":1,"toolchain":"0.1.0"}"#);
    assert_eq!(parse(&on.text()).unwrap(), on);
    assert_eq!((in_variable("git-2"), in_variable("zstd")), ("GIT_2".into(), "ZSTD".into()));
    for bad in ["", "z.so", "lib z", "a/b", "é", &"z".repeat(65)] {
        let e = parse(&demo("\n[dep", &format!("links = {bad:?}\n\n[dep"))).unwrap_err().to_string();
        assert!(e.contains("line 6: links: must be the name of a library as the linker knows it"), "{bad:?}: {e}");
    }
    assert!(parse(&demo("\n[dep", "links = [\"z\"]\n\n[dep")).unwrap_err().to_string().contains("line 6: links: must be a string, not array"));
}

// large is off unless declared, and declaring it off is not declaring it: the lock of a manifest without it stays fresh.
#[test]
fn large_is_off_unless_declared() {
    let off = parse(DEMO).unwrap();
    assert!(!off.large);
    assert_eq!(parse(&demo("\n[dep", "large = false\n\n[dep")).unwrap(), off);
    assert!(!off.text().contains("large"), "{}", off.text());
    let text = demo("\n[dep", "large = true # 12 GB without it\n\n[dep");
    let on = parse(&text).unwrap();
    assert!(on.large && !on.const_eval);
    assert_eq!(canon(&on), r#"{"dependencies":{"tincan":"1.0.0"},"kind":"bin","large":true,"name":"demo","schema":1,"toolchain":"0.1.0"}"#);
    assert_eq!(parse(&on.text()).unwrap(), on);
    assert_eq!(edited(&text, add("tincan", "1.1.0")), text.replace("\"1.0.0\"", "\"1.1.0\""));
}

// How a crate is compiled is in its rack.toml only where its author says it, and reads back as it was written.
#[test]
fn features_edition_and_variables_are_read_and_written() {
    let off = parse(DEMO).unwrap();
    assert!(!off.has_settings() && !off.text().contains("crate-"), "{}", off.text());
    let text = demo("\n[dep", "crate-features = [\"std\", \"a-b\"]\ncrate-edition = \"2021\"\n\n[crate-env]\nCARGO_PKG_VERSION = \"1.2.3\" # the author's\nEMPTY = \"\"\n\n[dep");
    let on = parse(&text).unwrap();
    assert!(on.has_settings() && on.crate_edition.as_deref() == Some("2021") && on.crate_env["CARGO_PKG_VERSION"] == "1.2.3");
    assert_eq!(canon(&on), r#"{"crate-edition":"2021","crate-env":{"CARGO_PKG_VERSION":"1.2.3","EMPTY":""},"crate-features":["a-b","std"],"dependencies":{"tincan":"1.0.0"},"kind":"bin","name":"demo","schema":1,"toolchain":"0.1.0"}"#);
    assert_eq!(parse(&on.text()).unwrap(), on);
    assert_eq!(edited(&text, add("tincan", "1.1.0")), text.replace("\"1.0.0\"", "\"1.1.0\""));
}

// The licence files of other folders are paths inside the repository, each named once.
#[test]
fn licence_files_of_other_folders_are_read_and_written() {
    let text = demo("\n[dep", "license-files = [\"third_party/zlib-LICENSE\", \"data/UNICODE.txt\"]\n\n[dep");
    let on = parse(&text).unwrap();
    assert!(on.has_settings() && parse(&on.text()).unwrap() == on && canon(&on).contains(r#""license-files":["data/UNICODE.txt","third_party/zlib-LICENSE"]"#), "{}", canon(&on));
    for (path, why) in [("/etc/passwd", "is not a file's path"), ("../x", "is not a file's path"), ("a/./b", "is not a file's path"), ("a/", "is not a file's path"), ("", "is not a file's path"), ("a\", \"a", "names \"a\" twice")] {
        let got = parse(&demo("\n[dep", &format!("license-files = [\"{path}\"]\n[dep"))).unwrap_err().to_string();
        assert!(got.starts_with("line 6: license-files: ") && got.contains(why), "{path}: {got}");
    }
}

// A variable that the compiler, rack or Bazel gives a value is no rack.toml's to set, nor one that its rule or the compiler would read otherwise.
#[test]
fn a_variable_that_is_given_is_refused_by_name() {
    let of = |name: &str, value: &str| parse(&demo("\n[dep", &format!("\n[crate-env]\n{name} = {value}\n\n[dep")));
    for name in ["PATH", "OUT_DIR", "RATTLE_TRUST", "ANTT_CACHE_DIR", "XDG_CACHE_HOME", "RACK_INSTALL_DIR", "CARGO_FEATURE_STD", "CARGO_CFG_UNIX", "CARGO_MANIFEST_DIR", "BAZEL_X", "LD_PRELOAD", "DEP_Z_INCLUDE"] {
        assert_eq!(of(name, "\"x\"").unwrap_err().to_string(), format!("line 8: crate-env.{name}: is a variable that the compiler, rack or Bazel sets itself, and rack.toml has no value for it"));
    }
    for (name, value, why) in [("\"A=B\"", "\"\"", "is not a variable's name"), ("1A", "\"\"", "is not a variable's name"), ("A", "'a\"b'", "on one line"), ("A", "'a\\b'", "on one line"), ("A", "\"a\\nb\"", "on one line"), ("A", "1", "must be a string, not integer")] {
        let got = of(name, value).unwrap_err().to_string();
        assert!(got.starts_with("line 8: crate-env.") && got.contains(why), "{name} = {value}: {got}");
    }
    assert!(of("PATHS", "\"$(location :x)\"").is_ok());
}

// Every refusal names the field, and its line when the file has it.
#[test]
fn refusals_name_the_field_and_its_line() {
    for (what, text, want) in [
        ("unknown field", demo("kind", "registry = \"x\"\nkind"), "line 3: registry: is not a known field"),
        ("a toolchain under another name", demo("toolchain = \"0.1.0\"", "sdk = \"0.1.0\""), "line 5: sdk: is not a known field"),
        ("a second name for the toolchain", demo("toolchain = \"0.1.0\"", "sdk = \"0.1.0\"\ntoolchain = \"0.1.0\""), "line 5: sdk: is not a known field"),
        ("unknown table", format!("{DEMO}\n[tool]\nx = 1\n"), "line 10: tool: is not a known field"),
        ("what a program needs of a computer, which it says itself", format!("{DEMO}\n[host]\nsystem = \"linux\"\n"), "line 10: host: is not a known field"),
        ("missing field", demo("toolchain = \"0.1.0\"\n", ""), "toolchain: is required"),
        ("missing schema", demo("schema = 1\n", ""), "schema: is required"),
        ("schema 2", demo("schema = 1", "schema = 2"), "line 1: schema: must be 1, not 2"),
        ("float schema", demo("schema = 1", "schema = 1.0"), "line 1: schema: must be an integer, not float"),
        ("number for a string", demo("version = \"0.1.0\"", "version = 1"), "line 4: version: must be a string, not integer"),
        ("date for a string", demo("version = \"0.1.0\"", "version = 2026-12-22"), "line 4: version: must be a string, not datetime"),
        ("string for a table", demo("[dependencies]\ntincan = \"1.0.0\"", "dependencies = \"tincan\""), "line 7: dependencies: must be a table, not string"),
        ("array of tables", demo("[dependencies]", "[[dependencies]]"), "line 7: dependencies: must be a table, not array of tables"),
        ("number for a dependency", demo("\"1.0.0\"", "1"), "line 8: dependencies.tincan: must be a string, not integer"),
        ("table for a dependency", demo("\"1.0.0\"", "{ version = \"1.0.0\" }"), "line 8: dependencies.tincan: must be a string, not inline table"),
        ("duplicate key", demo("kind", "name = \"other\"\nkind"), "line 3: duplicate key name"),
        ("duplicate dependency", format!("{DEMO}tincan = \"1.1.0\"\n"), "line 9: duplicate key tincan"),
        ("duplicate table", format!("{DEMO}\n[dependencies]\n"), "line 10: duplicate key"),
        ("reserved name", demo("\"demo\"", "\"rattle\""), "line 2: name: \"rattle\" is reserved"),
        ("bad name", demo("\"demo\"", "\"Demo\""), "line 2: name: \"Demo\" is not a project's name"),
        ("name of a dependency", demo("\"demo\"", "\"tincan\""), "line 2: name: \"tincan\" is also the name of a dependency"),
        ("bad kind", demo("\"bin\"", "\"app\""), "line 3: kind: \"app\" is not one of bin, lib"),
        ("pre-release with a leading zero", demo("version = \"0.1.0\"", "version = \"1.0.0-rc.01\""), "line 4: version: \"1.0.0-rc.01\" is not a version: its pre-release number, 01, begins with a zero"),
        ("pre-release that is empty", demo("version = \"0.1.0\"", "version = \"1.0.0-\""), "line 4: version: \"1.0.0-\" is not a version: its pre-release has an empty part"),
        ("version that no file name holds", demo("version = \"0.1.0\"", &format!("version = \"1.0.0-{}\"", "a".repeat(81))), "line 4: version: has 87 bytes, more than 86: files that are published for a version"),
        ("toolchain that is a pre-release", demo("toolchain = \"0.1.0\"", "toolchain = \"0.1.0-rc.1\""), "line 5: toolchain: \"0.1.0-rc.1\" is not"),
        ("leading zero", demo("toolchain = \"0.1.0\"", "toolchain = \"00.1.0\""), "line 5: toolchain: \"00.1.0\" is not"),
        ("dependency that is no name", demo("tincan", "hex_"), "line 8: dependencies.hex_: \"hex_\" is not a can's name"),
        ("dependency version", demo("\"1.0.0\"", "\"1.0\""), "line 8: dependencies.tincan: \"1.0\" is not"),
        ("empty description", demo("\n[dep", "description = \"\"\n[dep"), "line 6: description: has 0 characters"),
        ("homepage over http", demo("\n[dep", "homepage = \"http://example.test\"\n[dep"), "line 6: homepage: "),
        ("no licence expression", demo("\n[dep", "license = \"MIT/Apache-2.0\"\n[dep"), "line 6: license: \"MIT/Apache-2.0\" has \"MIT/Apache-2.0\", which is not an SPDX identifier"),
        ("string for a Boolean", demo("\n[dep", "const-eval = \"true\"\n[dep"), "line 6: const-eval: must be a boolean, not string"),
        ("a number for large", demo("\n[dep", "large = 4\n[dep"), "line 6: large: must be a boolean, not integer"),
        ("one feature for a list", demo("\n[dep", "crate-features = \"std\"\n[dep"), "line 6: crate-features: must be an array of strings, not string"),
        ("a feature that is no string", demo("\n[dep", "crate-features = [1]\n[dep"), "line 6: crate-features: must be an array of strings, not one with integer"),
        ("a feature twice", demo("\n[dep", "crate-features = [\"a\", \"a\"]\n[dep"), "line 6: crate-features: names \"a\" twice"),
        ("no feature's name", demo("\n[dep", "crate-features = [\"a b\"]\n[dep"), "line 6: crate-features: \"a b\" is not a feature's name"),
        ("an edition that is none", demo("\n[dep", "crate-edition = \"2020\"\n[dep"), "line 6: crate-edition: \"2020\" is not one of 2015, 2018, 2021, 2024"),
        ("the rule's own spelling", demo("\n[dep", "const_eval = true\n[dep"), "line 6: const_eval: is not a known field"),
        ("not TOML", r#"{"schema":1}"#.to_string(), "line 1: "),
        ("an unfinished string", demo("\"bin\"", "\"bin"), "line 3: "),
    ] {
        let got = parse(&text).expect_err(what).to_string();
        assert!(got.starts_with(want), "{what}: {got:?}, want {want:?}");
    }
    assert_eq!(Manifest::parse(b"schema = 1\nname = \"\xff\"\n").unwrap_err().to_string(), "line 2: invalid UTF-8");
    assert!(matches!(Manifest::parse(" ".repeat(MAX_MANIFEST_BYTES + 1).as_bytes()), Err(Error::TooLarge { .. })), "oversize manifest");
}

#[test]
fn publishing_needs_the_description_homepage_and_license() {
    let full = "description = \"Hex\"\nhomepage = \"https://example.test/x\"\nlicense = \"MIT\"\n";
    for name in ["description", "homepage", "license"] {
        let kept: String = full.lines().filter(|l| !l.starts_with(name)).map(|l| format!("{l}\n")).collect();
        let m = parse(&demo("\n[dep", &format!("{kept}\n[dep"))).unwrap();
        assert_eq!(m.author_metadata().unwrap_err().to_string(), format!("{name}: is required to publish"));
    }
}

#[test]
fn a_new_manifest_reads_back() {
    let mut m = Manifest::new("example", "lib", "0.1.0", "0.1.0");
    assert_eq!(m.text(), "schema = 1\nname = \"example\"\nkind = \"lib\"\nversion = \"0.1.0\"\ntoolchain = \"0.1.0\"\n\n[dependencies]\n");
    m.description = Some("Quotes \" and ' and \\ and é".into());
    m.homepage = Some("https://example.test/example".into());
    m.license = Some("Apache-2.0".into());
    m.dependencies = (0..100).map(|i| (format!("d{i}"), "1.0.0".to_string())).collect();
    assert_eq!(parse(&m.text()).unwrap(), m);
}

/// `text` after its manifest is changed.
fn edited(text: &str, change: impl FnOnce(&mut Manifest)) -> String {
    let mut m = parse(text).unwrap();
    change(&mut m);
    let out = String::from_utf8(m.edit(text.as_bytes()).unwrap()).unwrap();
    assert_eq!(parse(&out).unwrap(), m);
    out
}

fn add(name: &'static str, version: &'static str) -> impl FnOnce(&mut Manifest) {
    move |m| {
        m.dependencies.insert(name.into(), version.into());
    }
}

fn remove(name: &'static str) -> impl FnOnce(&mut Manifest) {
    move |m| {
        m.dependencies.remove(name).expect("the dependency is there");
    }
}

// An edit changes its own entry and leaves every other byte, whatever the author's layout.
#[test]
fn edits_leave_the_authors_layout() {
    let mine = "# My project.\nname='demo'   # its name\nschema = 1\nkind = \"bin\"\nversion = \"0.1.0\"\ntoolchain   =   '0.1.0' # the one I tested\n\n[dependencies] # few\n  # frames\n  tincan = \"1.0.0\" # pinned\n\n  # last\n  zlib = \"2.0.0\"\n# the end";
    assert_eq!(edited(mine, |_| {}), mine);
    assert_eq!(edited(mine, |m| m.toolchain = "0.2.0".into()), mine.replace("'0.1.0'", "\"0.2.0\""));
    let next = edited(mine, |m| m.version = "7.8.9".into());
    let changed: Vec<_> = mine.lines().zip(next.lines()).filter(|(a, b)| a != b).collect();
    assert!(next.lines().count() == mine.lines().count() && changed.len() == 1 && changed[0].1.contains("\"7.8.9\""), "{changed:?}");
    assert_eq!(edited(mine, add("tincan", "1.1.0")), mine.replace("\"1.0.0\"", "\"1.1.0\""));
    assert_eq!(edited(mine, add("unpack", "1.0.0")), mine.replace("# pinned\n", "# pinned\n  unpack = \"1.0.0\"\n"));
    assert_eq!(edited(mine, add("hexbite", "1.0.0")), mine.replace("# few\n", "# few\n  hexbite = \"1.0.0\"\n"));
    assert_eq!(edited(mine, add("zoo", "1.0.0")), mine.replace("\"2.0.0\"\n", "\"2.0.0\"\n  zoo = \"1.0.0\"\n"));
    assert_eq!(edited(mine, remove("tincan")), mine.replace("  tincan = \"1.0.0\" # pinned\n", ""));
    assert_eq!(edited(mine, |m| m.dependencies.clear()), mine.replace("  tincan = \"1.0.0\" # pinned\n", "").replace("  zlib = \"2.0.0\"\n", ""));
    let windows = mine.replace('\n', "\r\n");
    assert_eq!(edited(&windows, add("unpack", "1.0.0")), windows.replace("# pinned\r\n", "# pinned\r\n  unpack = \"1.0.0\"\r\n"));
    assert_eq!(edited(&windows, remove("tincan")), windows.replace("  tincan = \"1.0.0\" # pinned\r\n", ""));
}

const HEAD: &str = "schema = 1\nname = \"demo\"\nkind = \"bin\"\nversion = \"0.1.0\"\ntoolchain = \"0.1.0\"\n";

#[test]
fn edits_reach_every_way_of_writing_dependencies() {
    let two = |m: &mut Manifest| {
        add("b", "1.0.0")(m);
        add("a", "1.0.0")(m);
    };
    for (what, before, change, after) in [
        ("no table", "", &two as &dyn Fn(&mut Manifest), "\n[dependencies]\na = \"1.0.0\"\nb = \"1.0.0\"\n"),
        ("an empty table", "[dependencies]", &two, "[dependencies]\na = \"1.0.0\"\nb = \"1.0.0\"\n"),
        ("a last line with no newline", "[dependencies]\na = \"1.0.0\"", &|m| add("b", "1.0.0")(m), "[dependencies]\na = \"1.0.0\"\nb = \"1.0.0\"\n"),
        ("an empty inline table", "dependencies = {}\n", &two, "dependencies = { a = \"1.0.0\", b = \"1.0.0\" }\n"),
        ("an inline table", "dependencies = { b = '1.0.0' } # b\n", &|m| { add("a", "1.0.0")(m); add("c", "1.0.0")(m) }, "dependencies = { a = \"1.0.0\", b = '1.0.0', c = \"1.0.0\" } # b\n"),
        ("the last of an inline table", "dependencies = { a = \"1.0.0\", b = \"1.0.0\" }\n", &|m| remove("b")(m), "dependencies = { a = \"1.0.0\" }\n"),
        ("the first of an inline table", "dependencies = { a = \"1.0.0\", b = \"1.0.0\" }\n", &|m| remove("a")(m), "dependencies = { b = \"1.0.0\" }\n"),
        ("the only one of an inline table", "dependencies = { a = \"1.0.0\" }\n", &|m| remove("a")(m), "dependencies = { }\n"),
        (
            "an inline table over lines",
            "dependencies = {\n  a = \"1.0.0\", # a, the first\n  b = \"1.0.0\" # b, the last\n}\n",
            &|m| remove("b")(m),
            "dependencies = {\n  a = \"1.0.0\" # a, the first\n  # b, the last\n}\n",
        ),
        ("dotted keys", "dependencies.b = \"1.0.0\"\n", &|m| { add("a", "1.0.0")(m); add("c", "1.0.0")(m) }, "dependencies.b = \"1.0.0\"\ndependencies.c = \"1.0.0\"\ndependencies.a = \"1.0.0\"\n"),
        ("the only dotted key", "dependencies.b = \"1.0.0\"\n", &|m| remove("b")(m), ""),
    ] {
        assert_eq!(edited(&format!("{HEAD}{before}"), change), format!("{HEAD}{after}"), "{what}");
    }
}

#[test]
fn an_edit_refuses_what_it_cannot_write() {
    let mut m = parse(DEMO).unwrap();
    m.kind = if m.kind == "bin" { "lib" } else { "bin" }.into();
    assert!(m.edit(DEMO.as_bytes()).is_err(), "an edit of another field");
    let mut m = parse(DEMO).unwrap();
    add("hex_", "1.0.0")(&mut m);
    assert_eq!(m.edit(DEMO.as_bytes()).unwrap_err().field().unwrap().path, "dependencies.hex_");
}

// Cans that only the tests need have a table of their own, which is edited as the other is, and is part of what a lock
// rests on only where it names one.
#[test]
fn test_dependencies_have_a_table_of_their_own() {
    let plain = format!("{HEAD}\n[dependencies]\na = \"1.0.0\"\n");
    let to_tests = |name: &'static str| move |m: &mut Manifest| drop(m.test_dependencies.insert(name.into(), "1.0.0".into()));
    let with = edited(&plain, to_tests("b"));
    assert_eq!(with, format!("{plain}\n[test-dependencies]\nb = \"1.0.0\"\n"));
    assert_eq!(edited(&with, to_tests("c")), format!("{with}c = \"1.0.0\"\n"));
    assert_eq!(edited(&with, add("c", "1.0.0")), with.replace("a = \"1.0.0\"\n", "a = \"1.0.0\"\nc = \"1.0.0\"\n"));
    assert_eq!(edited(&with, |m| m.test_dependencies.clear()), format!("{plain}\n[test-dependencies]\n"));
    assert_eq!(edited(&format!("{HEAD}test-dependencies = {{ b = '1.0.0' }}\n"), to_tests("a")), format!("{HEAD}test-dependencies = {{ a = \"1.0.0\", b = '1.0.0' }}\n"));

    let m = parse(&with).unwrap();
    assert_eq!(parse(&m.text()).unwrap(), m);
    assert_eq!(m.asks(ReadFrom::Folder).into_keys().collect::<Vec<_>>(), ["a", "b"]);
    assert_eq!(m.asks(ReadFrom::Registry).into_keys().collect::<Vec<_>>(), ["a"]);
    let canonical = |m: &Manifest| String::from_utf8(crate::canonical(&m.value()).unwrap()).unwrap();
    assert!(canonical(&m).contains(r#""test-dependencies":{"b":"1.0.0"}"#), "{}", canonical(&m));
    assert_eq!(canonical(&parse(&plain).unwrap()), canonical(&parse(&format!("{plain}[test-dependencies]\n")).unwrap()));
    assert!(!canonical(&parse(&plain).unwrap()).contains("test-dependencies"));

    for (text, want) in [
        (format!("{plain}[test-dependencies]\na = \"1.0.0\"\n"), "line 10: test-dependencies.a: is in [dependencies] too"),
        (format!("{plain}[test-dependencies]\nb = \"1.0\"\n"), "line 10: test-dependencies.b: "),
        (format!("{plain}[test-dependencies]\nb = 1\n"), "line 10: test-dependencies.b: must be a string"),
        (format!("{plain}[test-dependencies]\ndemo = \"1.0.0\"\n"), "also the name of a dependency"),
        (format!("test-dependencies = 1\n{plain}"), "line 1: test-dependencies: must be a table"),
    ] {
        let e = parse(&text).unwrap_err().to_string();
        assert!(e.contains(want), "{e}, want {want}");
    }
}

// Those of the build script have a table too. One of them may be the crate's own as well, unlike one of the tests: the two
// are given to different programs, and the greater of the versions is asked for.
#[test]
fn build_dependencies_have_a_table_of_their_own() {
    let plain = format!("{HEAD}\n[dependencies]\na = \"1.9.0\"\n");
    let to_script = |name: &'static str, version: &'static str| move |m: &mut Manifest| drop(m.build_dependencies.insert(name.into(), version.into()));
    let with = edited(&plain, to_script("cc", "1.0.0"));
    assert_eq!(with, format!("{plain}\n[build-dependencies]\ncc = \"1.0.0\"\n"));
    let both = edited(&with, to_script("a", "1.10.0"));
    assert_eq!(both, with.replace("cc = ", "a = \"1.10.0\"\ncc = "));
    assert_eq!(edited(&both, |m| m.build_dependencies.clear()), format!("{plain}\n[build-dependencies]\n"));

    let m = parse(&both).unwrap();
    assert_eq!(parse(&m.text()).unwrap(), m);
    for place in [ReadFrom::Folder, ReadFrom::Registry] {
        let asked: Vec<_> = m.asks(place).into_iter().collect();
        assert_eq!(asked, [("a".to_string(), "1.10.0".to_string()), ("cc".into(), "1.0.0".into())], "{place:?}");
    }
    let canonical = |m: &Manifest| String::from_utf8(crate::canonical(&m.value()).unwrap()).unwrap();
    assert!(canonical(&m).contains(r#""build-dependencies":{"a":"1.10.0","cc":"1.0.0"}"#), "{}", canonical(&m));
    assert_eq!(canonical(&parse(&plain).unwrap()), canonical(&parse(&format!("{plain}[build-dependencies]\n")).unwrap()));

    for (text, want) in [
        (format!("{plain}[build-dependencies]\ncc = \"1.0\"\n"), "line 10: build-dependencies.cc: "),
        (format!("{plain}[build-dependencies]\ndemo = \"1.0.0\"\n"), "also the name of a dependency"),
        (format!("build-dependencies = 1\n{plain}"), "line 1: build-dependencies: must be a table"),
    ] {
        let e = parse(&text).unwrap_err().to_string();
        assert!(e.contains(want), "{e}, want {want}");
    }
}

// A crate and what it uses may have any version that Cargo's may, written and read back as it is.
#[test]
fn a_manifest_takes_the_versions_that_cargo_takes() {
    for version in ["0.1.0-preview.23", "1.0.0-rc.1", "2.0.9+zstd.1.5.5", "0.0.20231215120000", &format!("1.0.0-{}", "a".repeat(80))] {
        let text = DEMO.replace("version = \"0.1.0\"", &format!("version = \"{version}\"")).replace("tincan = \"1.0.0\"", &format!("tincan = \"{version}\""));
        let m = Manifest::parse(text.as_bytes()).unwrap_or_else(|e| panic!("{version}: {e}"));
        assert_eq!((m.version.as_str(), m.dependencies["tincan"].as_str()), (version, version));
        assert_eq!(Manifest::parse(m.text().as_bytes()).unwrap(), m);
    }
}
