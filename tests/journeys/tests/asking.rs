//! What rack asks a person, and that it never waits for an answer where nobody can give one.

use rack_journeys::{Session, World, timeless};

const UP: &str = "\x1b[A";
const DOWN: &str = "\x1b[B";
const ESC: &str = "\x1b";

fn world(name: &str) -> World {
    World::new(env!("CARGO_BIN_EXE_rack-on-a-world"), name)
}

fn ask(w: &World, dir: &str, args: &[&str]) -> Session {
    w.rack(dir, args).start()
}

#[test]
fn a_new_project_is_asked_for_what_it_needs() {
    let w = world("init");
    let mut s = ask(&w, "", &["init"]);
    s.sees("The project's name: _").types("wirf\x7fe").sees("The project's name: wire_").types("\r");
    s.sees("Choose what wire is:").sees("› bin  a program").sees("the same as --kind bin");
    s.types(DOWN).sees("› lib  a library crate, for other crates to use").types("\r");
    let e = s.end();
    let path = w.at("wire").to_string_lossy().into_owned();
    assert_eq!(e.screen, ["the same, asking nothing: rack init wire --kind lib", "✓ made the library crate wire for toolchain 0.1.0", &format!("  → {path}")]);
    assert!(e.code == 0 && e.stdout == format!("{path}\n") && e.given_back);
    assert!(std::fs::read_to_string(w.at("wire/rack.toml")).unwrap().contains("kind = \"lib\""));
}

// A newer promoted toolchain is asked about before anything is changed. Who keeps the own one is asked again only by `rack toolchain update`.
#[test]
fn a_newer_promoted_toolchain_is_taken_only_by_who_says_so() {
    let w = world("promoted");
    let run = |args: &[&str]| w.rack("", args).env("RACK_WORLD_PROMOTED", Some("0.2.0"));
    let default = || run(&["toolchain", "list"]).terminals(false, false, false).run().stdout;
    const QUESTION: &str = "Choose the default toolchain:";
    let mut s = run(&["setup"]).start();
    s.sees(QUESTION).sees("› 0.1.0  keep your default").sees("0.2.0  the promoted toolchain: install it, and make it the default for new projects").types("\r");
    let e = s.end();
    assert!(e.code == 0 && e.screen.iter().any(|l| l.contains("new projects use toolchain 0.1.0")), "{e:?}");
    assert!(default().contains("* 0.1.0  installed, was promoted\n"), "{}", default());

    let e = run(&["setup"]).start().end();
    assert!(e.code == 0 && !e.screen.iter().any(|l| l.contains(QUESTION)), "asked twice: {e:?}");
    let e = run(&["init", "kept", "--kind", "bin"]).start().end();
    assert!(e.code == 0 && std::fs::read_to_string(w.at("kept/rack.toml")).unwrap().contains("toolchain = \"0.1.0\""), "{e:?}");

    let mut s = run(&["toolchain", "update"]).start();
    s.sees(QUESTION).types(ESC);
    let e = s.end();
    assert!(e.code == 130 && default().contains("* 0.1.0"), "{e:?}");
    // Who says here that the own one stays hears no more of it, and is asked again where the command is an explicit one.
    let fresh = world("promoted-kept");
    let run_there = |args: &[&str]| fresh.rack("", args).env("RACK_WORLD_PROMOTED", Some("0.2.0"));
    let mut s = run_there(&["toolchain", "update"]).start();
    s.sees(QUESTION).types("\r");
    assert_eq!(s.end().code, 0);
    let declined = fresh.at("home/.cache/rattlerack/promoted-toolchain.json");
    assert!(std::fs::read_to_string(&declined).unwrap().contains(r#""declined":"0.2.0""#));
    assert!(!run_there(&["setup"]).start().end().screen.iter().any(|l| l.contains(QUESTION)));
    let mut s = run_there(&["toolchain", "update"]).start();
    s.sees(QUESTION).types(ESC);
    s.end();
    let mut s = run(&["toolchain", "update"]).start();
    s.sees(QUESTION).types(DOWN).sees("› 0.2.0").types("\r");
    let e = s.end();
    assert!(e.code == 0 && e.screen.iter().any(|l| l.contains("installed toolchain 0.2.0, the default for new projects in place of 0.1.0")), "{e:?}");
    assert!(default().starts_with("* 0.2.0  installed, promoted\n  0.1.0  installed, was promoted\n"), "{}", default());
}

#[test]
fn a_can_is_found_by_typing_and_its_version_chosen() {
    let w = world("add");
    let mut s = ask(&w, "app", &["add"]);
    s.sees("Choose a can to add:").sees("type to filter").types("library bas").sees("Choose a can to add: library bas  1/").types("\r");
    s.sees("Choose the least version of base:").sees("› base@2.0.0  the newest").types(DOWN).types(DOWN).types(UP).sees("› base@1.2.0").types("\r");
    let e = s.end();
    assert_eq!([&e.screen[0], timeless(&e.screen[1])], ["the same, asking nothing: rack add base@1.2.0", "✓ rack.toml requires base 1.2.0 or later, under Apache-2.0"], "{:?}", e.screen);
    assert_eq!(e.screen[2], "  rack.lock is stale now: run `rack lock`");
    assert!(std::fs::read_to_string(w.at("app/rack.toml")).unwrap().contains("base = \"1.2.0\""));

    // A name alone leaves its version open, and one can of several is asked for by itself.
    let mut s = ask(&w, "app", &["add", "left@1.0.0", "base"]);
    s.sees("Choose the least version of base:").types("\r");
    let e = s.end();
    assert_eq!(e.screen[0], "the same, asking nothing: rack add left@1.0.0 base@2.0.0", "{:?}", e.screen);

    let mut s = ask(&w, "app", &["remove"]);
    s.sees("Choose a dependency to remove:").types(DOWN).sees("› left").types("\r");
    assert_eq!(s.end().screen[1], "✓ removed left from rack.toml");
}

#[test]
fn declining_changes_nothing_and_ends_as_cancelled() {
    let w = world("decline");
    let before = w.files("app");
    for (what, keys) in [("Esc", ESC), ("Ctrl-C", "\x03")] {
        let mut s = ask(&w, "app", &["add"]);
        s.sees("Choose a can to add:").types(keys);
        let e = s.end();
        assert!(e.code == 130 && e.given_back, "{what}: {e:?}");
        assert_eq!(e.screen.len(), 1, "{what} left the picker on the screen: {:?}", e.screen);
        assert!(w.files("app") == before, "{what} changed the project");
    }
}

#[test]
fn an_edited_file_is_replaced_only_when_the_user_says_so() {
    let w = world("edited");
    let file = w.at("app/BUILD.bazel");
    let mine = std::fs::read_to_string(&file).unwrap() + "# mine\n";
    std::fs::write(&file, &mine).unwrap();
    let mut s = ask(&w, "app", &["lock"]);
    s.sees("Choose what to do about BUILD.bazel, which was edited by hand:").sees("› keep").types("\r");
    let e = s.end();
    assert!(e.code == 2 && std::fs::read_to_string(&file).unwrap() == mine, "{e:?}");
    let mut s = ask(&w, "app", &["lock"]);
    s.sees("› keep").types(DOWN).sees("› replace").types("\r");
    let e = s.end();
    assert!(e.code == 0 && !std::fs::read_to_string(&file).unwrap().contains("mine"), "{e:?}");
    assert!(e.screen.contains(&"the same, asking nothing: rack lock --regenerate".to_string()), "{:?}", e.screen);
}

#[test]
fn a_workspaces_program_and_a_toolchain_are_chosen() {
    let w = world("choose");
    let mut s = ask(&w, "site", &["run", "--", "once", "there"]);
    s.sees("Choose a program to run:").sees("› policy").types(DOWN).sees("› probe").types("\r");
    let e = s.end();
    assert!(e.code == 0 && e.stdout == "hello there\n", "{e:?}");

    // The one toolchain there is to use is asked about too: a setting is never changed unasked.
    let mut s = ask(&w, "app", &["toolchain", "use"]);
    s.sees("Choose the project's toolchain:").sees("› 0.1.0  the default toolchain").types("\r");
    assert_eq!(s.end().code, 0);
    let e = w.rack("", &["toolchain", "default"]).run();
    assert!(e.code == 2 && e.screen[0] == "error: no toolchain but the default is installed: run `rack toolchain install` for another", "{e:?}");
    assert_eq!(w.rack("", &["toolchain", "install", "0.2.0"]).terminals(false, false, false).run().code, 0);
    let mut s = ask(&w, "", &["toolchain", "default"]);
    s.sees("Choose the default toolchain:").sees("› 0.2.0").types("\x1b");
    assert_eq!(s.end().code, 130);

    // So is the one that can be removed.
    let mut s = ask(&w, "", &["toolchain", "remove"]);
    s.sees("Choose a toolchain to remove:").sees("› 0.2.0").types("\r");
    assert_eq!(s.end().screen[1], "✓ removed toolchain 0.2.0");
}

#[test]
fn rack_and_all_it_keeps_go_only_when_the_user_says_so() {
    let w = world("uninstall");
    let toolchain = w.at("home/.local/share/rattlerack/toolchains/0.1.0");
    let mut s = ask(&w, "", &["self", "uninstall"]);
    s.sees("this removes ").sees("› keep").types("\r");
    assert!(s.end().code == 130 && toolchain.exists());
    let mut s = ask(&w, "", &["self", "uninstall"]);
    s.sees("› keep").types(DOWN).types("\r");
    assert!(s.end().code == 0 && !toolchain.exists());
}

/// Every command line that can ask, and what gives the answer instead.
const ASKS: [(&str, &[&str], &str); 16] = [
    ("", &["init"], "NAME"),
    ("", &["init", "new"], "--kind"),
    ("", &["toolchain", "install"], "ID"),
    ("app", &["toolchain", "use"], "ID"),
    ("", &["toolchain", "remove"], "ID"),
    ("", &["toolchain", "default"], "ID"),
    ("app", &["add"], "NAME@MINIMUM"),
    ("app", &["add", "base"], "NAME@MINIMUM"),
    ("app", &["remove"], "NAME"),
    ("app", &["update"], "NAME@MINIMUM"),
    ("app", &["update", "base"], "NAME@MINIMUM"),
    ("app", &["info"], "NAME"),
    ("site", &["run"], "--member"),
    ("frames", &["can", "prepare"], "--out"),
    ("app", &["lock"], "--regenerate"),
    ("", &["self", "uninstall"], "--yes"),
];

// Nothing is typed, and the harness fails a command that waits.
#[test]
fn nobody_is_asked_where_nobody_can_answer() {
    let w = world("nobody");
    assert_eq!(w.rack("app", &["add", "left@1.0.0", "base@1.0.0"]).terminals(false, false, false).run().code, 0);
    let build = w.at("app/BUILD.bazel");
    std::fs::write(&build, std::fs::read_to_string(&build).unwrap() + "# mine\n").unwrap();
    let (app, site) = (w.files("app"), w.files("site"));
    for (dir, args, gives) in ASKS {
        // The ones before ask for a toolchain that is not installed yet, and for the only one that is. From
        // here on there are two, of which one is not the default.
        if args == ["toolchain", "remove"] {
            assert_eq!(w.rack("", &["toolchain", "install", "0.2.0"]).terminals(false, false, false).run().code, 0);
        }
        let places = [
            ("a pipe", w.rack(dir, args).terminals(false, false, false)),
            ("a pipe for stdin", w.rack(dir, args).input("bin\n")),
            ("CI", w.rack(dir, args).env("CI", Some("1"))),
            ("a dumb terminal", w.rack(dir, args).env("TERM", Some("dumb"))),
            ("--no-input", w.rack(dir, &[args, &["--no-input"]].concat())),
            ("--json", w.rack(dir, &[args, &["--json"]].concat())),
        ];
        // All at once: each is a command of its own. A program that owns stdout takes no --json.
        let started: Vec<_> = places.into_iter().filter(|(place, _)| !(args == ["run"] && *place == "--json")).map(|(place, cmd)| (place, cmd.start())).collect();
        for (place, s) in started {
            let e = s.end();
            let told = format!("{}{}{}", e.screen.join("\n"), e.stderr, e.stdout);
            assert!(e.code == 2 && told.contains(gives), "{args:?} in {place}: {} {told}", e.code);
            assert!(!e.drawn.contains("\x1b[?25l"), "{args:?} in {place} drew something");
            if place == "--json" {
                let last: serde_json::Value = serde_json::from_str(e.stdout.lines().last().unwrap()).unwrap();
                assert!(last["type"] == "result" && last["ok"] == false, "{last}");
            }
        }
    }
    assert!(w.files("app") == app && w.files("site") == site, "a refused command changed a project");
}

#[test]
fn a_program_is_told_what_it_can_choose() {
    let w = world("choices");
    let e = w.rack("app", &["--json", "add", "base"]).terminals(false, false, false).run();
    let last: serde_json::Value = serde_json::from_str(e.stdout.lines().last().unwrap()).unwrap();
    let details = &last["error"]["details"];
    assert_eq!(details["flag"], "NAME@MINIMUM");
    assert_eq!(details["choices"][0], serde_json::json!({ "value": "base@2.0.0", "what": "the newest" }));
    let again = details["choices"][0]["value"].as_str().unwrap().to_string();
    assert_eq!(w.rack("app", &["--json", "add", &again]).terminals(false, false, false).run().code, 0);
}

#[test]
fn a_program_gives_a_command_as_json() {
    let w = world("input");
    let run = |args: &[&str], input: &str| {
        let e = w.rack("app", args).terminals(false, false, false).input(input).run();
        let last: serde_json::Value = serde_json::from_str(e.stdout.lines().last().unwrap()).unwrap();
        (e.code, last)
    };
    let (code, r) = run(&["--json", "--input", "-", "add"], r#"{"cans":["left@1.0.0","base@1.1.0"]}"#);
    assert_eq!((code, &r["result"]), (0, &serde_json::json!({ "cans": [{ "name": "left", "minimum": "1.0.0", "license": "Apache-2.0" }, { "name": "base", "minimum": "1.1.0", "license": "Apache-2.0" }], "checkedWith": [], "licencesThatAsk": [], "lockStale": true })));
    // All or none.
    let before = w.files("app");
    let (code, r) = run(&["--json", "--input", "-", "add"], r#"{"cans":["right@1.0.0","nothing@1.0.0"]}"#);
    assert!(code == 5 && r["ok"] == false && w.files("app") == before, "{r}");
    let (code, r) = run(&["--json", "--input", "-", "add"], r#"{"can":["left@1.0.0"]}"#);
    assert!(code == 2 && r["error"]["details"]["field"] == "can", "{r}");
    let (code, _) = run(&["--json", "--input=-", "lock"], "{}");
    assert_eq!(code, 0);
    let (_, r) = run(&["--json", "deps"], "");
    let locked: Vec<_> = r["result"]["cans"].as_array().unwrap().iter().map(|c| format!("{}@{}", c["name"].as_str().unwrap(), c["version"].as_str().unwrap())).collect();
    assert_eq!(locked, ["base@1.1.0", "left@1.0.0"]);
    let (code, r) = run(&["--json", "init", "--help"], "");
    assert!(code == 0 && r["result"]["arguments"][0]["name"] == "name" && r["result"]["flags"][0]["name"] == "kind", "{r}");
}

// The members are decided on with the new project before anything is made.
#[test]
fn a_member_that_is_refused_is_not_made() {
    let w = world("member");
    let before = w.files("site");
    std::fs::create_dir(w.at("site/more")).unwrap();
    for (args, why) in [(&["init", "wire", "--kind", "lib"][..], "wire"), (&["init", "other", "--kind", "lib", "--toolchain", "9.9.9"], "toolchain 9.9.9")] {
        let e = w.rack("site/more", args).terminals(false, false, false).run();
        assert!(e.code != 0 && e.stderr.contains(why), "{args:?}: {e:?}");
        assert!(w.files("site") == before, "{args:?} made or changed something");
    }
    let e = w.rack("site/more", &["init", "other", "--kind", "lib"]).terminals(false, false, false).run();
    assert!(e.code == 0 && e.stderr.contains("made the library crate other for toolchain 0.1.0, a member of the workspace"), "{e:?}");
    assert!(std::fs::read_to_string(w.at("site/rack-workspace.toml")).unwrap().contains("\"more/other\""));
}

// A member's name stands for the member, whose version is its own: nothing of the registry is asked.
#[test]
fn another_member_is_added_by_its_name_alone() {
    let w = world("add-member");
    let policy = || std::fs::read_to_string(w.at("site/policy/rack.toml")).unwrap();
    let e = w.rack("site/policy", &["add", "wire"]).terminals(false, false, false).env("RACK_WORLD_NO_NETWORK", Some("1")).run();
    assert!(e.code == 0 && policy().contains("wire = \"0.1.0\""), "{e:?}");
    assert!(e.stderr.contains("the same, asking nothing: rack add wire@0.1.0"), "{}", e.stderr);

    // Of a dependency that is a member, an update takes the version it has now.
    let toml = w.at("site/wire/rack.toml");
    std::fs::write(&toml, std::fs::read_to_string(&toml).unwrap().replace("version = \"0.1.0\"", "version = \"0.2.0\"")).unwrap();
    let e = w.rack("site/policy", &["update", "wire"]).terminals(false, false, false).run();
    assert!(e.code == 0 && policy().contains("wire = \"0.2.0\""), "{e:?}");
}

#[test]
fn the_other_members_are_offered_beside_the_cans() {
    let w = world("offer-members");
    let mut s = ask(&w, "site/policy", &["add"]);
    s.sees("Choose a can to add:").types("member").sees("Choose a can to add: member  1/").sees("› wire  a member of the workspace, 0.1.0").types("\r");
    let e = s.end();
    assert!(e.code == 0 && e.screen.contains(&"the same, asking nothing: rack add wire@0.1.0".to_string()), "{e:?}");
    let mut s = ask(&w, "site/policy", &["update"]);
    s.sees("› wire  0.1.0 or later, a member of the workspace").types("\r");
    assert_eq!(s.end().code, 0);
}
