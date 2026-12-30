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

const NEEDS: &str = "[host] # tested on\nsystem = \"linux\"\nprocessor = \"x86_64\"\nfeatures = [\"avx2\", \"sse4.2\"]\nkernel = \"6.8\"\nallows = [\"user-namespaces\"]\n\n";

// A program names what it needs of the computer it runs on; the lock's digest changes with it, and an edit leaves it.
#[test]
fn a_program_names_what_it_needs_of_its_host() {
    let text = demo("[dep", &format!("{NEEDS}[dep"));
    let m = parse(&text).unwrap();
    let host = m.host.clone().unwrap();
    assert_eq!((host.system.as_deref(), host.processor.as_deref(), host.kernel), (Some("linux"), Some("x86_64"), Some((6, 8))));
    assert_eq!((&host.features[..], &host.allows[..]), (&["avx2".to_string(), "sse4.2".to_string()][..], &["user-namespaces".to_string()][..]));
    assert_eq!(parse(&m.text()).unwrap(), m, "{}", m.text());
    assert!(canon(&m).contains(r#""host":{"allows":["user-namespaces"],"features":["avx2","sse4.2"],"kernel":"6.8","processor":"x86_64","system":"linux"},"#), "{}", canon(&m));
    assert_eq!(edited(&text, add("tincan", "1.1.0")), text.replace("\"1.0.0\"", "\"1.1.0\""));
    // The table may be the last, and the dependencies' without an entry, or not there.
    let last = format!("{}\n{NEEDS}", demo("tincan = \"1.0.0\"\n", ""));
    assert_eq!(edited(&last, add("tincan", "1.0.0")), last.replace("[dependencies]\n", "[dependencies]\ntincan = \"1.0.0\"\n"));
    let alone = format!("{}\n{NEEDS}", demo("\n[dependencies]\ntincan = \"1.0.0\"\n", ""));
    assert_eq!(edited(&alone, add("tincan", "1.0.0")), format!("{alone}\n[dependencies]\ntincan = \"1.0.0\"\n"));
    // One that names nothing needs nothing.
    assert_eq!(parse(&demo("\n[dep", "[host]\n[dep")).unwrap().host, Some(HostNeeds::default()));
}

#[test]
fn what_a_host_cannot_be_asked_is_refused_by_name() {
    for (old, new, want) in [
        ("kind = \"bin\"", "kind = \"lib\"", "line 7: host: is for a program alone"),
        ("kernel", "memory", "line 11: host.memory: is not a known field"),
        ("\"linux\"", "\"windows\"", "line 8: host.system: \"windows\" is not one of linux, macos"),
        ("\"x86_64\"", "\"amd64\"", "line 9: host.processor: \"amd64\" is not one of x86_64, arm64"),
        ("\"avx2\"", "\"AVX2\"", "line 10: host.features: \"AVX2\" is not one of aes, avx, avx2"),
        ("\"sse4.2\"", "\"avx2\"", "line 10: host.features: names \"avx2\" twice"),
        ("[\"avx2\", \"sse4.2\"]", "\"avx2\"", "line 10: host.features: must be a list of strings, not string"),
        ("\"sse4.2\"", "2", "line 10: host.features: must be a list of strings, and has integer in it"),
        ("processor = \"x86_64\"\n", "", "line 9: host.features: are those of an x86_64 processor"),
        ("\"6.8\"", "6.8", "line 11: host.kernel: must be a string, not float"),
        ("\"6.8\"", "\"6\"", "line 11: host.kernel: \"6\" is not MAJOR.MINOR"),
        ("\"6.8\"", "\"6.08\"", "line 11: host.kernel: \"6.08\" is not MAJOR.MINOR"),
        ("\"6.8\"", "\"6.8.0\"", "line 11: host.kernel: \"6.8.0\" is not MAJOR.MINOR"),
        ("\"linux\"", "\"macos\"", "line 11: host.kernel: is of Linux"),
        ("\"user-namespaces\"", "\"root\"", "line 12: host.allows: \"root\" is not one of user-namespaces"),
    ] {
        let text = demo("[dep", &format!("{NEEDS}[dep"));
        assert!(text.contains(old), "{old}");
        let got = parse(&text.replacen(old, new, 1)).expect_err(new).to_string();
        assert!(got.starts_with(want), "{old} to {new}: {got:?}, want {want:?}");
    }
    assert!(parse(&demo("\n[dep", "host = 1\n[dep")).unwrap_err().to_string().starts_with("line 6: host: must be a table, not integer"));
}

// Every refusal names the field, and its line when the file has it.
#[test]
fn refusals_name_the_field_and_its_line() {
    for (what, text, want) in [
        ("unknown field", demo("kind", "registry = \"x\"\nkind"), "line 3: registry: is not a known field"),
        ("a toolchain under another name", demo("toolchain = \"0.1.0\"", "sdk = \"0.1.0\""), "line 5: sdk: is not a known field"),
        ("a second name for the toolchain", demo("toolchain = \"0.1.0\"", "sdk = \"0.1.0\"\ntoolchain = \"0.1.0\""), "line 5: sdk: is not a known field"),
        ("unknown table", format!("{DEMO}\n[tool]\nx = 1\n"), "line 10: tool: is not a known field"),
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
        ("prerelease version", demo("version = \"0.1.0\"", "version = \"1.0.0-rc1\""), "line 4: version: \"1.0.0-rc1\" is not"),
        ("leading zero", demo("toolchain = \"0.1.0\"", "toolchain = \"00.1.0\""), "line 5: toolchain: \"00.1.0\" is not"),
        ("dependency that is no name", demo("tincan", "hex_"), "line 8: dependencies.hex_: \"hex_\" is not a can's name"),
        ("dependency version", demo("\"1.0.0\"", "\"1.0\""), "line 8: dependencies.tincan: \"1.0\" is not"),
        ("empty description", demo("\n[dep", "description = \"\"\n[dep"), "line 6: description: has 0 characters"),
        ("homepage over http", demo("\n[dep", "homepage = \"http://example.test\"\n[dep"), "line 6: homepage: "),
        ("unknown licence", demo("\n[dep", "license = \"GPL-3.0\"\n[dep"), "line 6: license: \"GPL-3.0\" is not one of"),
        ("string for a Boolean", demo("\n[dep", "const-eval = \"true\"\n[dep"), "line 6: const-eval: must be a boolean, not string"),
        ("a number for large", demo("\n[dep", "large = 4\n[dep"), "line 6: large: must be a boolean, not integer"),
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

const SEVERAL: &str = r#"[programs]
helper = "=0.2.0"

[downloads.compiler]
url = "https://cc.example/gcc-15.tar.xz"
sha256 = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa"
license = "GPL-3.0-or-later"
unpack = true
system = "linux"

[files]
"demo" = "script:launcher"
"libexec/Main" = "program:demo"
"libexec/helper" = "program:helper"
"data/fonts" = "fonts"
"data/cc.txt" = "compiler:share/COPYING"

"#;

fn several() -> String {
    demo("\n[dep", &format!("notice = \"For trials\"\n\n{SEVERAL}[dep"))
}

// A program names the programs, the downloads and the files that it is installed with; the lock's digest changes with them, and an
// edit of the dependencies leaves them.
#[test]
fn a_program_names_what_it_is_installed_with() {
    let m = parse(&several()).unwrap();
    let s = &m.several;
    assert_eq!((s.notice.as_deref(), s.programs["helper"].as_str()), (Some("For trials"), "0.2.0"));
    let d = &s.downloads["compiler"];
    assert_eq!((d.file_name(), d.unpack, d.system.as_deref()), ("gcc-15.tar.xz", true, Some("linux")));
    assert_eq!(s.files["demo"], FileSource::Script("launcher".into()));
    assert_eq!(s.files["libexec/helper"], FileSource::Program("helper".into()));
    assert_eq!(s.files["data/fonts"], FileSource::Own("fonts".into()));
    assert_eq!(s.files["data/cc.txt"], FileSource::Download("compiler".into(), "share/COPYING".into()));
    assert_eq!(parse(&m.text()).unwrap(), m, "{}", m.text());
    let one = Manifest { several: Several::default(), ..m.clone() };
    assert_ne!(canon(&m), canon(&one));
    assert!(!["programs", "downloads", "files", "notice"].iter().any(|f| canon(&one).contains(f)), "{}", canon(&one));
    assert_eq!(edited(&several(), add("tincan", "1.1.0")), several().replace("\"1.0.0\"", "\"1.1.0\""));
    // A download alone serves the build script of a program that is one file.
    let alone = demo("\n[dep", "[downloads.words]\nurl = \"https://a.example/words.txt\"\nsha256 = \"aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa\"\nlicense = \"MIT\"\n[dep");
    assert!(parse(&alone).unwrap().several.files.is_empty());
}

#[test]
fn what_cannot_be_installed_together_is_refused_by_name() {
    let inside = "\"data/fonts\" = \"fonts\"";
    for (old, new, want) in [
        ("kind = \"bin\"", "kind = \"lib\"", "line 6: notice: is for a program alone"),
        ("\"=0.2.0\"", "\"0.2.0\"", "line 9: programs.helper: \"0.2.0\" is not an exact version, such as \"=1.2.3\""),
        ("\"=0.2.0\"", "\"=0.2\"", "line 9: programs.helper: "),
        ("helper = \"=0.2.0\"", "demo = \"=0.2.0\"", "line 9: programs.demo: is the project itself"),
        ("https://cc", "http://cc", "line 12: downloads.compiler.url: "),
        ("sha256 = \"aaa", "sha256 = \"AAA", "line 13: downloads.compiler.sha256: "),
        ("license = \"GPL-3.0-or-later\"\n", "", "line 11: downloads.compiler: has no license"),
        ("unpack = true", "unpacked = true", "line 15: downloads.compiler.unpacked: is not a known field"),
        ("unpack = true", "unpack = 1", "line 15: downloads.compiler.unpack: must be a boolean"),
        ("15.tar.xz", "15.zip", "line 15: downloads.compiler.unpack: \"gcc-15.zip\" is no archive that rack unpacks"),
        ("system = \"linux\"", "system = \"bsd\"", "line 16: downloads.compiler.system: \"bsd\" is not one of linux, macos"),
        ("downloads.compiler", "downloads.script", "line 11: downloads.script: "),
        ("\"script:launcher\"", "\"script:../launcher\"", "line 19: files.demo: \"../launcher\" is not a relative path"),
        ("\"data/fonts\"", "\"/data/fonts\"", "line 22: files./data/fonts: \"/data/fonts\" is not a relative path"),
        ("\"data/fonts\"", "\"data/.fonts\"", "line 22: files.data/.fonts: "),
        ("\"demo\" = \"script", "\"start\" = \"script", "line 18: files: has no \"demo\": the file with the project's name is the command"),
        (inside, "\"data\" = \"fonts\"", "line 23: files.data/cc.txt: lies inside \"data\""),
        (inside, "\"DATA/cc.txt\" = \"fonts\"", "line 23: files.data/cc.txt: differs from \"DATA/cc.txt\" only in case"),
        ("\"program:helper\"", "\"program:other\"", "line 21: files.libexec/helper: other is neither this project nor in [programs]"),
        ("\"compiler:", "\"gcc:", "line 23: files.data/cc.txt: gcc is not in [downloads]"),
        ("\"program:demo\"", "\"src\"", "line 18: files: has no \"program:demo\""),
        ("\"libexec/helper\" = \"program:helper\"\n", "", "line 18: files: has no \"program:helper\""),
    ] {
        assert!(several().contains(old), "{old}");
        let got = parse(&several().replacen(old, new, 1)).expect_err(new).to_string();
        assert!(got.starts_with(want), "{old} to {new}: {got:?}, want {want:?}");
    }
    let programs_alone = demo("\n[dep", "[programs]\nhelper = \"=0.2.0\"\n[dep");
    assert!(parse(&programs_alone).unwrap_err().to_string().starts_with("line 7: programs.helper: is installed nowhere"));
}

// The commands that a build script starts.
#[test]
fn a_program_names_the_commands_that_its_build_needs() {
    let text = demo("\n[dep", "[host]\ntools = [\"make\", \"g++\"]\n[dep");
    let m = parse(&text).unwrap();
    assert_eq!(m.host.as_ref().unwrap().tools, ["make", "g++"]);
    assert_eq!(parse(&m.text()).unwrap(), m);
    for (new, want) in [("\"/bin/make\"", "\"/bin/make\" is not the name of a command"), ("\"g++\"", "names \"g++\" twice")] {
        let got = parse(&text.replace("\"make\"", new)).unwrap_err().to_string();
        assert!(got.contains(want), "{got}");
    }
}
