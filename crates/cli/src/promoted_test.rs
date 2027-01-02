//! The promoted toolchains in the commands: what setup, a new project and `rack toolchain update` take, what each state of the list makes them
//! say, and what is told once a day. Whoever is asked at a terminal is in tests/journeys.

use std::path::Path;

use rack_registrytest::{Catalog, ORIGIN, Origin, promotions_after, serve_promotions};
use rack_schema::{LINUX_X86_64, MACOS_ARM64, Promotion, Promotions, Status};
use serde_json::{Value, json};

use crate::cli_test::{Fixture, released, run_as};
use crate::VERSION;

const LATER: &str = "999.0.0";

struct World {
    f: Fixture,
    cat: Catalog,
    list: Promotions,
}

impl World {
    /// Toolchains 0.1.0, 0.2.0, 0.3.0 and 0.10.0 are published, and the first is promoted.
    fn new(name: &str) -> World {
        let w = World::before_the_first_list(name);
        serve_promotions(&w.f.origin, &w.list);
        w
    }

    fn before_the_first_list(name: &str) -> World {
        let f = Fixture::new(name);
        std::fs::create_dir_all(f.home.path().join("home")).unwrap();
        let cat = f.serve(&[("0.1.0", Status::Active), ("0.2.0", Status::Active), ("0.3.0", Status::Active), ("0.10.0", Status::Active)]);
        let list = cat.promotions(&[(LINUX_X86_64, "0.1.0", VERSION)]);
        World { f, cat, list }
    }

    /// Serves the next list, changed so.
    fn next(&mut self, change: impl FnOnce(&mut Promotions)) {
        self.list = promotions_after(&self.list);
        change(&mut self.list);
        serve_promotions(&self.f.origin, &self.list);
    }

    fn promote(&mut self, toolchain: &str, rack: &str) {
        let e = Promotion::new(LINUX_X86_64, toolchain, rack, self.cat.issued).unwrap();
        self.next(|l| l.promotions.push(e));
    }

    fn run(&self, code: i32, args: &[&str]) -> (Value, String) {
        let ran = run_as(&self.f, &released(&self.f), &[&["--json"], args].concat());
        assert_eq!(ran.code, code, "{args:?}: {} {}", ran.stdout, ran.stderr);
        (serde_json::from_str(ran.answer()).unwrap(), ran.stdout)
    }

    fn result(&self, args: &[&str]) -> Value {
        self.run(0, args).0["result"].take()
    }

    /// The code and the message of a refusal.
    fn refused(&self, code: i32, args: &[&str]) -> (String, String) {
        let e = self.run(code, args).0["error"].take();
        (e["code"].as_str().unwrap().into(), e["message"].as_str().unwrap().into())
    }

    fn default(&self) -> Value {
        let listed = self.result(&["toolchain", "list"]);
        listed["installed"].as_array().unwrap().iter().find(|t| t["default"] == true).map_or(Value::Null, |t| t["id"].clone())
    }

    fn installed(&self) -> usize {
        self.result(&["toolchain", "list"])["installed"].as_array().unwrap().len()
    }
}

fn lose(origin: &Origin) {
    origin.remove(&format!("{ORIGIN}/catalog/promotions/latest.json"));
}

#[test]
fn what_is_published_is_given_to_nobody_before_it_is_promoted() {
    let mut w = World::new("cli-promoted");
    assert_eq!(w.result(&["setup"])["toolchain"], "0.1.0");
    assert_eq!(w.default(), "0.1.0");
    assert_eq!(w.result(&["toolchain", "update"]), json!({"default": "0.1.0", "was": "0.1.0", "promoted": "0.1.0", "needsNewerRack": null}));
    // One that was never promoted is there by its number, and a promotion for a Mac is no Linux's.
    assert_eq!(w.result(&["toolchain", "install", "0.3.0"])["id"], "0.3.0");
    let mac = Promotion::new(MACOS_ARM64, "0.3.0", VERSION, w.cat.issued).unwrap();
    w.next(|l| l.promotions.push(mac));
    assert_eq!((w.result(&["toolchain", "update"])["promoted"].clone(), w.default()), (json!("0.1.0"), json!("0.1.0")));

    // Once 0.2.0 is promoted, nobody has it without saying so, and a project keeps its own.
    assert_eq!(w.result(&["init", "before", "--kind", "bin"])["toolchain"], "0.1.0");
    w.promote("0.2.0", VERSION);
    assert_eq!(w.result(&["setup"])["toolchain"], "0.1.0");
    let (code, message) = w.refused(2, &["toolchain", "update"]);
    assert_eq!((code.as_str(), message.as_str()), ("INVALID_ARGUMENT", "toolchain 0.2.0 is promoted, and your default is 0.1.0"));
    assert_eq!(w.default(), "0.1.0");
    assert_eq!(w.result(&["toolchain", "update", "--yes"]), json!({"default": "0.2.0", "was": "0.1.0", "promoted": "0.2.0", "needsNewerRack": null}));
    assert_eq!((w.default(), w.installed()), (json!("0.2.0"), 3), "the one before stays for the projects that name it");
    assert_eq!(w.result(&["init", "after", "--kind", "bin"])["toolchain"], "0.2.0");
    assert!(std::fs::read_to_string(w.f.home.path().join("before/rack.toml")).unwrap().contains("toolchain = \"0.1.0\""));
    // Nobody goes back who chose a newer one.
    w.result(&["toolchain", "default", "0.3.0"]);
    assert_eq!(w.result(&["toolchain", "update", "--yes"])["default"], "0.3.0");
}

#[test]
fn a_first_project_takes_the_promoted_toolchain_and_makes_it_the_default() {
    let mut w = World::new("cli-promoted-init");
    w.promote("0.2.0", VERSION);
    assert_eq!(w.result(&["init", "app", "--kind", "bin"])["toolchain"], "0.2.0");
    assert_eq!((w.default(), w.installed()), (json!("0.2.0"), 1));
}

// Without a list that rack ever took, it guesses no toolchain, changes nothing and says why. By its number any published one is there.
#[test]
fn where_no_list_was_ever_taken_rack_guesses_no_toolchain() {
    let w = World::before_the_first_list("cli-promoted-none");
    for args in [&["setup"][..], &["init", "app", "--kind", "bin"], &["toolchain", "update"], &["toolchain", "update", "--yes"]] {
        let (code, message) = w.refused(4, args);
        assert_eq!(code, "NETWORK", "{args:?}");
        assert!(message.contains("rack does not know which toolchain is promoted for this computer: the registry serves no promotion list at https://"), "{args:?}: {message}");
    }
    assert_eq!(w.installed(), 0);
    assert!(!w.f.home.path().join("home/.local/share/rattlerack/bin/rack").exists() && !w.f.home.path().join("app").exists(), "a command that stops changes nothing");
    assert_eq!(w.result(&["init", "app", "--kind", "bin", "--toolchain", "0.2.0"])["toolchain"], "0.2.0");
    assert_eq!(w.result(&["setup", "--toolchain", "0.2.0"])["toolchain"], "0.2.0");
    // An install by a number needs none, and its step says what came of it: a registry without a list is no failure.
    let told = run_as(&w.f, &released(&w.f), &["toolchain", "install", "0.3.0"]).stderr;
    assert!(told.contains("] promotions  done: the registry has none\n") && !told.contains("failed"), "{told}");
    // With a default there is nothing to guess: rack goes on with it, and says so.
    let (answer, told) = w.run(0, &["setup"]);
    assert_eq!(answer["result"]["toolchain"], "0.2.0");
    assert!(told.contains("rack has no promotion list: the registry serves no promotion list at ") && told.contains("rack goes on with toolchain 0.2.0, your default"), "{told}");
    w.refused(4, &["toolchain", "update"]);
}

// Whatever keeps the newest list from being taken, the last one that was taken counts, and rack says why it is not the newest.
#[test]
fn the_last_list_counts_where_the_newest_cannot_be_had_or_is_refused() {
    let mut w = World::new("cli-promoted-last");
    w.result(&["setup"]);
    w.promote("0.2.0", VERSION);
    assert!(w.refused(2, &["toolchain", "update"]).1.contains("0.2.0 is promoted"));
    let taken = w.list.clone();
    let needs = |needs: &str| Promotions { needs: vec![needs.into()], ..promotions_after(&taken) };
    let signed = |l: &Promotions| rack_registrytest::sign(rack_schema::canonical(&l.value()).unwrap());
    let other = {
        let mut l = taken.clone();
        l.promotions.pop();
        l
    };
    let url = format!("{ORIGIN}/catalog/promotions/latest.json");
    let forged = {
        let mut env = rack_schema::Envelope::parse(&signed(&promotions_after(&taken))).unwrap();
        env.payload = rack_schema::canonical(&needs("nothing").value()).unwrap();
        rack_schema::canonical(&env.value()).unwrap()
    };
    let mut malformed = serde_json::from_slice::<Value>(&rack_schema::canonical(&promotions_after(&taken).value()).unwrap()).unwrap();
    malformed["promotions"][1]["rack"] = json!(7);
    for (what, served, why) in [
        ("lost", None, "the registry serves no promotion list"),
        ("forged", Some(forged), "its signature does not verify"),
        ("older", Some(signed(&w.cat.promotions(&[(LINUX_X86_64, "0.1.0", VERSION)]))), "its number is lower than the trusted one's (a rollback)"),
        ("another of its number", Some(signed(&other)), "equivocation"),
        ("of a later form", Some(signed(&needs("feathers"))), "it needs what this rack does not understand (feathers): run `rack self update`"),
        ("malformed", Some(rack_registrytest::sign(serde_json::to_vec(&malformed).unwrap())), "promotions[1].rack: must be a string, not number"),
        ("no list", Some(b"{".to_vec()), "the promotion list's envelope is malformed"),
        // Last, since an address that was moved stays so.
        ("out of reach", Some(vec![]), "refusing to fetch from elsewhere.test, which is not an approved host"),
    ] {
        match served {
            Some(body) if body.is_empty() => w.f.origin.redirect(&url, "https://elsewhere.test/"),
            Some(body) => w.f.origin.put(&url, body),
            None => lose(&w.f.origin),
        }
        let ran = run_as(&w.f, &released(&w.f), &["toolchain", "update"]);
        assert!(ran.code == 2 && ran.stderr.contains("so rack goes by list 2, which it took before: ") && ran.stderr.contains(why) && ran.stderr.contains("toolchain 0.2.0 is promoted"), "{what}: {}", ran.stderr);
        // An install by a number goes on, and says why it has no newer list, but for a registry that has none.
        let installed = run_as(&w.f, &released(&w.f), &["toolchain", "install", "0.3.0"]);
        assert!(installed.code == 0 && installed.stderr.contains(&format!("so rack goes by list 2, which it took before: {}", if what == "no list" { "the" } else { "" })) == (what != "lost"), "{what}: {}", installed.stderr);
        assert_eq!(installed.stderr.contains(why), what != "lost", "{what}: {}", installed.stderr);
        assert!(installed.stderr.contains(if what == "lost" { "] promotions  done: the registry has none, and rack goes by list 2\n" } else { "] promotions  failed\n" }), "{what}: {}", installed.stderr);
        let listed = run_as(&w.f, &released(&w.f), &["toolchain", "list"]);
        assert!(listed.code == 0 && listed.stdout.contains(why) && listed.stdout.contains("0.2.0   published, promoted\n"), "{what}: {}", listed.stdout);
    }
    // Offline it counts too.
    assert!(w.result(&["--offline", "toolchain", "list"])["promotionList"] == 2);
}

// A promotion that this rack cannot use is passed over, and said; by its number the toolchain is refused, with what it needs.
#[test]
fn a_toolchain_that_needs_a_newer_rack_is_named_and_not_taken() {
    let mut w = World::new("cli-promoted-newer");
    w.promote("0.10.0", LATER);
    let waits = json!({"toolchain": "0.10.0", "rack": LATER, "needs": []});
    assert_eq!(w.result(&["toolchain", "update"]), json!({"default": "0.1.0", "was": null, "promoted": "0.1.0", "needsNewerRack": waits}));
    let said = format!("toolchain 0.10.0 is promoted, and needs rack {LATER} or newer, and this is {VERSION}: run `rack self update`");
    assert!(run_as(&w.f, &released(&w.f), &["toolchain", "update"]).stderr.contains(&said));
    for args in [&["toolchain", "install", "0.10.0"][..], &["init", "app", "--kind", "bin", "--toolchain", "0.10.0"]] {
        let (code, message) = w.refused(3, args);
        assert!(code == "TOOLCHAIN_MISSING" && message == format!("toolchain 0.10.0 needs rack {LATER} or newer, and this is {VERSION}: run `rack self update`"), "{message}");
    }
    // The same of a need that this rack has no name for.
    let mut fresh = World::new("cli-promoted-feathers");
    let e = Promotion { needs: vec!["feathers".into()], ..Promotion::new(LINUX_X86_64, "0.3.0", VERSION, fresh.cat.issued).unwrap() };
    fresh.next(|l| l.promotions.push(e));
    assert!(fresh.refused(3, &["toolchain", "install", "0.3.0"]).1.contains("toolchain 0.3.0 needs what this rack does not understand (feathers): run `rack self update`"));
    // Where no other is promoted, nothing is left to take.
    let mut alone = World::before_the_first_list("cli-promoted-alone");
    alone.list = alone.cat.promotions(&[(LINUX_X86_64, "0.10.0", LATER)]);
    serve_promotions(&alone.f.origin, &alone.list);
    let (code, message) = alone.refused(3, &["setup"]);
    assert!(code == "TOOLCHAIN_MISSING" && message.contains("no toolchain that this rack can use is promoted for this computer") && message.contains("run `rack self update`"), "{message}");
}

#[test]
fn a_toolchain_that_was_taken_back_gives_way_and_says_why() {
    let mut w = World::new("cli-promoted-back");
    w.promote("0.2.0", VERSION);
    w.result(&["setup"]);
    assert_eq!(w.default(), "0.2.0");
    w.next(|l| l.promotions[1] = l.promotions[1].take_back("it loses proofs").unwrap());
    let ran = run_as(&w.f, &released(&w.f), &["toolchain", "update"]);
    assert!(ran.code == 2 && ran.stderr.contains("toolchain 0.2.0, your default, was taken back: it loses proofs") && ran.stderr.contains("toolchain 0.1.0 is promoted, and your default is 0.2.0"), "{}", ran.stderr);
    let listed = run_as(&w.f, &released(&w.f), &["toolchain", "list"]).stdout;
    assert_eq!(listed, "  0.10.0  published, not promoted\n  0.3.0   published, not promoted\n* 0.2.0   installed, taken back: it loses proofs\n  0.1.0   published, promoted\n");
    // It keeps working until its user says so.
    assert_eq!(w.result(&["init", "app", "--kind", "bin"])["toolchain"], "0.2.0");
    assert_eq!(w.result(&["toolchain", "update", "--yes"])["default"], "0.1.0");
    assert_eq!(w.installed(), 2);
}

// A later command at a terminal says it, once a day, by what was found in the background; a script, CI and who turned it off hear nothing.
#[test]
fn a_newer_promoted_toolchain_is_told_once_a_day_at_a_terminal() {
    let mut w = World::new("cli-promoted-told");
    w.result(&["setup"]);
    w.promote("0.2.0", VERSION);
    const LINE: &str = "hint: toolchain 0.2.0 is promoted, and your default is 0.1.0: run `rack toolchain update` to install it\n";
    let list = ["cache", "list"];
    let mut rack = released(&w.f);
    rack.terminal = true;
    assert!(!run_as(&w.f, &rack, &list).stderr.contains("promoted"), "nothing was found yet");
    run_as(&w.f, &rack, &["self", "check", "--background"]);
    rack.terminal = false;
    assert!(!run_as(&w.f, &rack, &list).stderr.contains("promoted"), "a script was told");
    rack.terminal = true;
    for (name, value) in [("CI", "true"), ("RACK_SELF_UPDATE_CHECK", "off")] {
        rack.env.insert(name, value.into());
        assert!(!run_as(&w.f, &rack, &list).stderr.contains("promoted"), "{name}");
        rack.env.remove(name);
    }
    for quiet in [&["--json", "cache", "list"][..], &["-q", "cache", "list"], &["--offline", "cache", "list"], &["toolchain", "list"]] {
        assert!(!run_as(&w.f, &rack, quiet).stderr.contains("hint: toolchain"), "{quiet:?}");
    }
    let told = run_as(&w.f, &rack, &list);
    assert!(told.stderr.ends_with(LINE) && !told.stdout.contains("0.2.0"), "{:?}", told.stderr);
    assert!(!run_as(&w.f, &rack, &list).stderr.contains("promoted"), "told twice in one day");
}

// A reason is somebody's own words: it ends as a sentence does, with one full stop and not two.
#[test]
fn a_default_that_was_taken_back_is_told_in_two_sentences() {
    for (reason, ends) in [("it loses proofs", "it loses proofs. "), ("it loses proofs.", "it loses proofs. "), ("does it prove? No!", "does it prove? No! ")] {
        let mut w = World::new("cli-promoted-sentence");
        w.promote("0.2.0", VERSION);
        w.result(&["setup"]);
        w.next(|l| l.promotions[1] = l.promotions[1].take_back(reason).unwrap());
        let mut rack = released(&w.f);
        run_as(&w.f, &rack, &["self", "check", "--background"]);
        rack.terminal = true;
        let told = run_as(&w.f, &rack, &["cache", "list"]).stderr;
        assert!(told.ends_with(&format!("hint: toolchain 0.2.0, your default, was taken back: {ends}`rack toolchain update` installs 0.1.0, which is promoted\n")), "{told:?}");
    }
}

// The steps that a command numbers begin in their order and each once.
#[test]
fn the_list_is_fetched_once_and_the_steps_count_up() {
    let mut w = World::new("cli-promoted-steps");
    let begun = |out: &str| -> Vec<i64> {
        let records = out.lines().map(|l| serde_json::from_str::<Value>(l).unwrap());
        let mut told: Vec<i64> = records.filter(|r| r["type"] == "step").filter_map(|r| r["index"].as_i64()).collect();
        told.dedup();
        told
    };
    for args in [&["setup"][..], &["toolchain", "update", "--yes"], &["setup", "--toolchain", "0.3.0"], &["toolchain", "install", "0.10.0"]] {
        let (_, out) = w.run(0, args);
        let begun = begun(&out);
        assert!(begun.len() > 4 && begun.is_sorted_by(|a, b| a < b), "{args:?}: {begun:?} in {out}");
        if args == ["setup"] {
            w.promote("0.2.0", VERSION);
        }
    }
}

// Nobody who goes back to an older rack meets a file that it refuses: config.json keeps its one key.
#[test]
fn what_rack_keeps_of_promotions_is_in_files_of_its_own() {
    let w = World::new("cli-promoted-files");
    w.result(&["setup"]);
    let home = w.f.home.path().join("home");
    assert_eq!(std::fs::read_to_string(home.join(".config/rattlerack/config.json")).unwrap(), r#"{"defaultToolchain":"0.1.0","schema":1}"#);
    assert!(Path::new(&home.join(".cache/rattlerack/promotions.json")).is_file());
}
