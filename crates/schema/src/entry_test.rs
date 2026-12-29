use crate::*;

const COMMIT: &str = "0123456789abcdef0123456789abcdef01234567";

fn entry() -> String {
    let sha = "ab".repeat(32);
    format!(
        r#"schema = 1
owner = "alice"
owner-id = 583231

[[version]]
version = "1.0.0"
repository = "https://github.com/alice/hexbite"
folder = "."
commit = "{COMMIT}"
sha256 = "{sha}"
yanked = "a bug in decode"

[[version]]
version = "1.0.1"
repository = "https://github.com/alice/tools"
folder = "cans/hexbite"
commit = "{COMMIT}"
sha256 = "{sha}"
"#
    )
}

fn parse(text: &str) -> Result<Entry, Error> {
    Entry::parse("hexbite", text.as_bytes())
}

#[test]
fn reads_an_entry() {
    let e = parse(&entry()).unwrap();
    assert_eq!((e.name.as_str(), e.owner.as_str(), e.owner_id, e.versions.len()), ("hexbite", "alice", 583231, 2));
    let v = e.version("1.0.0").unwrap();
    assert_eq!((v.folder.as_str(), v.state, v.reason.as_deref()), (".", Status::Yanked, Some("a bug in decode")));
    let v = e.version("1.0.1").unwrap();
    assert_eq!((v.repository.as_str(), v.folder.as_str(), v.commit.as_str()), ("https://github.com/alice/tools", "cans/hexbite", COMMIT));
    assert_eq!((v.state, &v.reason), (Status::Active, &None));
    assert!(e.version("9.9.9").is_none());
}

// New versions are looked for unless the entry says that they are not to be.
#[test]
fn reads_whether_new_versions_are_looked_for() {
    let with = |line: &str| parse(&entry().replace("owner-id = 583231\n", &format!("owner-id = 583231\n{line}"))).unwrap().bot;
    assert!(with("") && with("bot = true\n") && !with("bot = false\n"));
}

// The table an author is given to paste reads back as itself, whatever the reason holds.
#[test]
fn a_versions_text_reads_back() {
    let mut e = parse(&entry()).unwrap();
    e.versions[0].reason = Some("it said \"no\" \\ to é".into());
    e.versions[1].state = Status::Revoked;
    e.versions[1].reason = Some("stolen key".into());
    let text = format!("schema = 1\nowner = \"alice\"\nowner-id = 583231\n\n{}\n{}", e.versions[0].text(), e.versions[1].text());
    assert_eq!(parse(&text).unwrap(), e, "{text}");
}

// Every refusal names the field and the line it is on.
#[test]
fn refuses_by_field_and_line() {
    let cases = [
        ("schema = 1", "schema = 2", "line 1: schema: must be 1, not 2"),
        ("schema = 1\n", "", "schema: is required"),
        ("owner = \"alice\"", "owner = \"-alice\"", "line 2: owner:"),
        ("owner-id = 583231", "owner-id = 0", "line 3: owner-id: must be a GitHub account's id, not 0"),
        ("owner-id = 583231", "owner-id = \"583231\"", "line 3: owner-id: must be an integer"),
        ("owner-id = 583231\n", "owner-id = 583231\nmaintainers = []\n", "line 4: maintainers: is not a known field"),
        ("owner-id = 583231\n", "owner-id = 583231\nbot = \"no\"\n", "line 4: bot: must be a boolean, not string"),
        ("version = \"1.0.0\"", "version = \"1.0\"", "line 6: version[0].version:"),
        ("https://github.com/alice/hexbite", "https://gitlab.com/alice/hexbite", "line 7: version[0].repository:"),
        ("https://github.com/alice/hexbite", "http://github.com/alice/hexbite", "line 7: version[0].repository:"),
        ("folder = \".\"", "folder = \"../x\"", "line 8: version[0].folder:"),
        ("folder = \".\"", "folder = \"/x\"", "line 8: version[0].folder:"),
        (COMMIT, "main", "line 9: version[0].commit:"),
        (COMMIT, "0123456", "line 9: version[0].commit:"),
        ("yanked = \"a bug in decode\"", "yanked = \"\"", "line 11: version[0].yanked:"),
        ("yanked = \"a bug in decode\"", "yanked = true", "line 11: version[0].yanked: must be a string"),
        ("yanked = \"a bug in decode\"", "yanked = \"x\"\nrevoked = \"y\"", "line 11: version[0].yanked: is given with revoked"),
        ("folder = \"cans/hexbite\"\n", "", "version[1].folder: is required"),
        ("folder = \"cans/hexbite\"\n", "folder = \"cans/hexbite\"\nbranch = \"main\"\n", "line 17: version[1].branch: is not a known field"),
    ];
    for (old, new, want) in cases {
        let text = entry();
        assert!(text.contains(old), "the entry has no {old:?}");
        let e = parse(&text.replacen(old, new, 1)).expect_err(new).to_string();
        assert!(e.contains(want), "{new:?}: {e:?} lacks {want:?}");
    }
    let top = &entry()[..entry().find("[[version]]").unwrap()];
    assert!(parse(top).unwrap_err().to_string().contains("version: is required"));
    assert!(parse(&format!("{top}version = \"1.0.0\"\n")).unwrap_err().to_string().contains("[[version]]"));
    assert!(parse(&format!("{}owner = \"bob\"\n", top)).is_err(), "a field given twice");
    assert!(Entry::parse("Hex", entry().as_bytes()).is_err(), "a name that is no can's");
    assert!(matches!(parse(&format!("{}#{}", entry(), "x".repeat(MAX_ENTRY_BYTES))), Err(Error::TooLarge { .. })));
}

// Which cans below a version call C is said where a recipe packages it, and nowhere else.
#[test]
fn a_version_by_a_recipe_names_the_cans_below_it_that_call_c() {
    let recipe = format!("sha256 = \"{0}\"\nrecipe = \"{0}\"\n", "ab".repeat(32));
    let with = |line: &str| parse(&entry().replace(&format!("sha256 = \"{}\"\nyanked", "ab".repeat(32)), &format!("{recipe}{line}yanked")));
    assert_eq!(with("").unwrap().versions[0].foreign, Vec::<String>::new());
    let v = with("foreign = [\"crc\", \"tls\"]\n").unwrap().versions.remove(0);
    assert_eq!(v.foreign, ["crc", "tls"]);
    assert!(v.text().contains("\nforeign = [\"crc\", \"tls\"]\n"), "{}", v.text());
    for (line, why) in [
        ("foreign = []\n", "at least one can"),
        ("foreign = [\"tls\", \"crc\"]\n", "in the order of the alphabet"),
        ("foreign = [\"crc\", \"crc\"]\n", "each once"),
        ("foreign = \"crc\"\n", "must be an array"),
        ("foreign = [1]\n", "must hold strings alone"),
        ("foreign = [\"No Name\"]\n", "foreign"),
    ] {
        let e = with(line).unwrap_err().to_string();
        assert!(e.contains(why), "{line}: {e}");
    }
    let own = parse(&entry().replace("yanked", "foreign = [\"crc\"]\nyanked")).unwrap_err().to_string();
    assert!(own.contains("is for a version that a recipe packages"), "{own}");
}

#[test]
fn a_version_names_the_packages_that_its_build_needs() {
    let with = |line: &str| parse(&entry().replace("yanked", &format!("{line}yanked")));
    let v = with("packages = [\"libssl-dev\", \"zlib1g-dev\"]\n").unwrap().versions.remove(0);
    assert_eq!(v.packages, ["libssl-dev", "zlib1g-dev"]);
    assert!(v.text().contains("\npackages = [\"libssl-dev\", \"zlib1g-dev\"]\n"), "{}", v.text());
    // They are given to a package manager that runs with every right.
    for bad in ["-y", "libssl-dev; reboot", "Lib", "x", "", "../x", "a b", "$(id)"] {
        let e = with(&format!("packages = [{bad:?}]\n")).unwrap_err().to_string();
        assert!(e.contains("is not the name of a package"), "{bad}: {e}");
    }
    assert!(with("packages = []\n").unwrap_err().to_string().contains("at least one package"));
}

// The licence files that a version leaves out are named, each once, and read back.
#[test]
fn reads_the_licence_files_that_are_left_out() {
    let with = |line: &str| parse(&entry().replace("yanked = ", &format!("{line}yanked = ")));
    assert!(with("").unwrap().versions[0].left_out.is_empty());
    let e = with("licences-left-out = [\"LICENSE\", \"crates/hexbite/COPYING\"]\n").unwrap();
    assert_eq!(e.versions[0].left_out, ["LICENSE", "crates/hexbite/COPYING"]);
    let text = format!("schema = 1\nowner = \"alice\"\nowner-id = 583231\n\n{}\n{}", e.versions[0].text(), e.versions[1].text());
    assert_eq!(parse(&text).unwrap(), e);
    for (line, why) in [
        ("licences-left-out = []\n", "must name 1 to 32"),
        ("licences-left-out = \"LICENSE\"\n", "must be a list of strings"),
        ("licences-left-out = [1]\n", "must be a list of strings"),
        ("licences-left-out = [\"LICENSE\", \"LICENSE\"]\n", "names \"LICENSE\" twice"),
        ("licences-left-out = [\"../LICENSE\"]\n", "licences-left-out"),
    ] {
        let e = with(line).unwrap_err().to_string();
        assert!(e.contains(why), "{line}: {e}");
    }
}
