use std::collections::BTreeMap;

use crate::*;

const DEMO: &str = r#"schema = 1
name = "demo"
kind = "bin"
version = "0.1.0"
sdk = "0.1.0"

[dependencies]
rt_packet = "1.0.0"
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
    assert_eq!((m.name.as_str(), m.kind.as_str(), m.version.as_str(), m.sdk.as_str()), ("demo", "bin", "0.1.0", "0.1.0"));
    assert_eq!(m.dependencies, BTreeMap::from([("rt_packet".to_string(), "1.0.0".to_string())]));
    assert_eq!((&m.description, &m.homepage, &m.license), (&None, &None, &None));
    let m = parse(&demo("\n[dep", "description = \"Hex\"\nhomepage = \"https://example.test/x\"\nlicense = \"MIT\"\n\n[dep")).unwrap();
    let a = m.author_metadata().unwrap();
    assert_eq!((a.description.as_str(), a.homepage.as_str(), a.license.as_str()), ("Hex", "https://example.test/x", "MIT"));
    assert!(parse(&demo("\n[dependencies]\nrt_packet = \"1.0.0\"\n", "")).unwrap().dependencies.is_empty(), "a manifest may name no dependency");
}

// What the lock and the submission hash is the content alone.
#[test]
fn canonical_form_is_of_the_content() {
    let want = r#"{"dependencies":{"rt_hex":"1.1.0","rt_packet":"1.0.0"},"kind":"bin","name":"demo","schema":1,"sdk":"0.1.0","version":"0.1.0"}"#;
    for text in [
        demo("rt_packet", "rt_hex = \"1.1.0\"\nrt_packet"),
        demo("rt_packet = \"1.0.0\"\n", "# frames\r\n  rt_packet='1.0.0' # pinned\r\n\"rt_hex\"   = \"1.1.0\""),
        "# mine\ndependencies = { rt_packet = \"1.0.0\", rt_hex = \"1.1.0\" }\nsdk = \"0.1.0\"\nversion = \"0.1.0\"\nkind = \"bin\"\nname = \"demo\"\nschema = 1\n".to_string(),
        "dependencies.rt_packet = \"1.0.0\"\ndependencies.rt_hex = \"1.1.0\"\nsdk = \"0.1.0\"\nversion = \"0.1.0\"\nkind = \"bin\"\nname = \"demo\"\nschema = 1\n".to_string(),
    ] {
        assert_eq!(canon(&parse(&text).unwrap()), want, "{text}");
    }
    let bare = parse(&demo("\n[dependencies]\nrt_packet = \"1.0.0\"\n", "")).unwrap();
    assert_eq!(bare, parse(&demo("rt_packet = \"1.0.0\"\n", "")).unwrap());
    assert_eq!(canon(&bare), r#"{"dependencies":{},"kind":"bin","name":"demo","schema":1,"sdk":"0.1.0","version":"0.1.0"}"#);
    let described = parse(&demo("\n[dep", "description = \"Hex\"\n\n[dep")).unwrap();
    assert!(canon(&described).starts_with(r#"{"dependencies":{"rt_packet":"1.0.0"},"description":"Hex","kind":"bin""#), "{}", canon(&described));
}

// Every refusal names the field, and its line when the file has it.
#[test]
fn refusals_name_the_field_and_its_line() {
    for (what, text, want) in [
        ("unknown field", demo("kind", "registry = \"x\"\nkind"), "line 3: registry: is not a known field"),
        ("unknown table", format!("{DEMO}\n[tool]\nx = 1\n"), "line 10: tool: is not a known field"),
        ("missing field", demo("sdk = \"0.1.0\"\n", ""), "sdk: is required"),
        ("missing schema", demo("schema = 1\n", ""), "schema: is required"),
        ("schema 2", demo("schema = 1", "schema = 2"), "line 1: schema: must be 1, not 2"),
        ("float schema", demo("schema = 1", "schema = 1.0"), "line 1: schema: must be an integer, not float"),
        ("number for a string", demo("version = \"0.1.0\"", "version = 1"), "line 4: version: must be a string, not integer"),
        ("date for a string", demo("version = \"0.1.0\"", "version = 2026-12-22"), "line 4: version: must be a string, not datetime"),
        ("string for a table", demo("[dependencies]\nrt_packet = \"1.0.0\"", "dependencies = \"rt_packet\""), "line 7: dependencies: must be a table, not string"),
        ("array of tables", demo("[dependencies]", "[[dependencies]]"), "line 7: dependencies: must be a table, not array of tables"),
        ("number for a dependency", demo("\"1.0.0\"", "1"), "line 8: dependencies.rt_packet: must be a string, not integer"),
        ("table for a dependency", demo("\"1.0.0\"", "{ version = \"1.0.0\" }"), "line 8: dependencies.rt_packet: must be a string, not inline table"),
        ("duplicate key", demo("kind", "name = \"other\"\nkind"), "line 3: duplicate key name"),
        ("duplicate dependency", format!("{DEMO}rt_packet = \"1.1.0\"\n"), "line 9: duplicate key rt_packet"),
        ("duplicate table", format!("{DEMO}\n[dependencies]\n"), "line 10: duplicate key"),
        ("reserved name", demo("\"demo\"", "\"rattle\""), "line 2: name: \"rattle\" is reserved"),
        ("bad name", demo("\"demo\"", "\"Demo\""), "line 2: name: \"Demo\" is not a project name"),
        ("name of a dependency", demo("\"demo\"", "\"rt_packet\""), "line 2: name: \"rt_packet\" is also the name of a dependency"),
        ("bad kind", demo("\"bin\"", "\"app\""), "line 3: kind: \"app\" is not one of bin, lib"),
        ("prerelease version", demo("version = \"0.1.0\"", "version = \"1.0.0-rc1\""), "line 4: version: \"1.0.0-rc1\" is not"),
        ("leading zero", demo("sdk = \"0.1.0\"", "sdk = \"00.1.0\""), "line 5: sdk: \"00.1.0\" is not"),
        ("dependency outside rt_", demo("rt_packet", "hex"), "line 8: dependencies.hex: \"hex\" is not a package name"),
        ("dependency version", demo("\"1.0.0\"", "\"1.0\""), "line 8: dependencies.rt_packet: \"1.0\" is not"),
        ("empty description", demo("\n[dep", "description = \"\"\n[dep"), "line 6: description: has 0 characters"),
        ("homepage over http", demo("\n[dep", "homepage = \"http://example.test\"\n[dep"), "line 6: homepage: "),
        ("unknown licence", demo("\n[dep", "license = \"GPL-3.0\"\n[dep"), "line 6: license: \"GPL-3.0\" is not one of"),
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
    let mut m = Manifest::new("rt_example", "lib", "0.1.0", "0.1.0");
    assert_eq!(m.text(), "schema = 1\nname = \"rt_example\"\nkind = \"lib\"\nversion = \"0.1.0\"\nsdk = \"0.1.0\"\n\n[dependencies]\n");
    m.description = Some("Quotes \" and ' and \\ and é".into());
    m.homepage = Some("https://example.test/rt_example".into());
    m.license = Some("Apache-2.0".into());
    m.dependencies = (0..100).map(|i| (format!("rt_d{i}"), "1.0.0".to_string())).collect();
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
    let mine = "# My project.\nname='demo'   # its name\nschema = 1\nkind = \"bin\"\nversion = \"0.1.0\"\nsdk   =   '0.1.0' # the one I tested\n\n[dependencies] # few\n  # frames\n  rt_packet = \"1.0.0\" # pinned\n\n  # last\n  rt_zlib = \"2.0.0\"\n# the end";
    assert_eq!(edited(mine, |_| {}), mine);
    assert_eq!(edited(mine, |m| m.sdk = "0.2.0".into()), mine.replace("'0.1.0'", "\"0.2.0\""));
    assert_eq!(edited(mine, add("rt_packet", "1.1.0")), mine.replace("\"1.0.0\"", "\"1.1.0\""));
    assert_eq!(edited(mine, add("rt_quic", "1.0.0")), mine.replace("# pinned\n", "# pinned\n  rt_quic = \"1.0.0\"\n"));
    assert_eq!(edited(mine, add("rt_hex", "1.0.0")), mine.replace("# few\n", "# few\n  rt_hex = \"1.0.0\"\n"));
    assert_eq!(edited(mine, add("rt_zoo", "1.0.0")), mine.replace("\"2.0.0\"\n", "\"2.0.0\"\n  rt_zoo = \"1.0.0\"\n"));
    assert_eq!(edited(mine, remove("rt_packet")), mine.replace("  rt_packet = \"1.0.0\" # pinned\n", ""));
    assert_eq!(edited(mine, |m| m.dependencies.clear()), mine.replace("  rt_packet = \"1.0.0\" # pinned\n", "").replace("  rt_zlib = \"2.0.0\"\n", ""));
    let windows = mine.replace('\n', "\r\n");
    assert_eq!(edited(&windows, add("rt_quic", "1.0.0")), windows.replace("# pinned\r\n", "# pinned\r\n  rt_quic = \"1.0.0\"\r\n"));
    assert_eq!(edited(&windows, remove("rt_packet")), windows.replace("  rt_packet = \"1.0.0\" # pinned\r\n", ""));
}

const HEAD: &str = "schema = 1\nname = \"demo\"\nkind = \"bin\"\nversion = \"0.1.0\"\nsdk = \"0.1.0\"\n";

#[test]
fn edits_reach_every_way_of_writing_dependencies() {
    let two = |m: &mut Manifest| {
        add("rt_b", "1.0.0")(m);
        add("rt_a", "1.0.0")(m);
    };
    for (what, before, change, after) in [
        ("no table", "", &two as &dyn Fn(&mut Manifest), "\n[dependencies]\nrt_a = \"1.0.0\"\nrt_b = \"1.0.0\"\n"),
        ("an empty table", "[dependencies]", &two, "[dependencies]\nrt_a = \"1.0.0\"\nrt_b = \"1.0.0\"\n"),
        ("a last line with no newline", "[dependencies]\nrt_a = \"1.0.0\"", &|m| add("rt_b", "1.0.0")(m), "[dependencies]\nrt_a = \"1.0.0\"\nrt_b = \"1.0.0\"\n"),
        ("an empty inline table", "dependencies = {}\n", &two, "dependencies = { rt_a = \"1.0.0\", rt_b = \"1.0.0\" }\n"),
        ("an inline table", "dependencies = { rt_b = '1.0.0' } # b\n", &|m| { add("rt_a", "1.0.0")(m); add("rt_c", "1.0.0")(m) }, "dependencies = { rt_a = \"1.0.0\", rt_b = '1.0.0', rt_c = \"1.0.0\" } # b\n"),
        ("the last of an inline table", "dependencies = { rt_a = \"1.0.0\", rt_b = \"1.0.0\" }\n", &|m| remove("rt_b")(m), "dependencies = { rt_a = \"1.0.0\" }\n"),
        ("the first of an inline table", "dependencies = { rt_a = \"1.0.0\", rt_b = \"1.0.0\" }\n", &|m| remove("rt_a")(m), "dependencies = { rt_b = \"1.0.0\" }\n"),
        ("the only one of an inline table", "dependencies = { rt_a = \"1.0.0\" }\n", &|m| remove("rt_a")(m), "dependencies = { }\n"),
        (
            "an inline table over lines",
            "dependencies = {\n  rt_a = \"1.0.0\", # a, the first\n  rt_b = \"1.0.0\" # b, the last\n}\n",
            &|m| remove("rt_b")(m),
            "dependencies = {\n  rt_a = \"1.0.0\" # a, the first\n  # b, the last\n}\n",
        ),
        ("dotted keys", "dependencies.rt_b = \"1.0.0\"\n", &|m| { add("rt_a", "1.0.0")(m); add("rt_c", "1.0.0")(m) }, "dependencies.rt_b = \"1.0.0\"\ndependencies.rt_c = \"1.0.0\"\ndependencies.rt_a = \"1.0.0\"\n"),
        ("the only dotted key", "dependencies.rt_b = \"1.0.0\"\n", &|m| remove("rt_b")(m), ""),
    ] {
        assert_eq!(edited(&format!("{HEAD}{before}"), change), format!("{HEAD}{after}"), "{what}");
    }
}

#[test]
fn an_edit_refuses_what_it_cannot_write() {
    let mut m = parse(DEMO).unwrap();
    m.version = "0.2.0".into();
    assert!(m.edit(DEMO.as_bytes()).is_err(), "an edit of another field");
    let mut m = parse(DEMO).unwrap();
    add("hex", "1.0.0")(&mut m);
    assert_eq!(m.edit(DEMO.as_bytes()).unwrap_err().field().unwrap().path, "dependencies.hex");
}
