//! How rack speaks in each place it can run in: a journey for every row of the table in the command
//! reference (docs/reference/cli.md, "Where rack runs").

use rack_journeys::{Cmd, Ended, TOLD_ONCE, World, timeless};
use rack_schema::Lock;

fn world(name: &str) -> World {
    World::new(env!("CARGO_BIN_EXE_rack-on-a-world"), name)
}

/// Progress as lines: on stderr, or on the screen where that is the terminal, and nothing drawn.
#[track_caller]
fn tells_lines(e: &Ended) {
    let told = format!("{}\n{}", e.screen.join("\n"), e.stderr);
    for line in ["[1/4] inputs  started", "[1/4] inputs  done: rack.lock, toolchain 0.1.0 and 0 cans checked", "[2/4] proof results  done: none: toolchain 0.1.0 takes none", "[3/4] build  started", "[3/4] build  done: every proof checked", "[4/4] result  done"] {
        assert!(told.contains(line), "no {line:?} in\n{told}");
    }
    assert!(!e.drawn.contains("\x1b[?25l") && !told.contains("Ctrl-C cancel"), "a view was drawn:\n{told}");
    assert_eq!(e.code, 0, "{told}");
}

/// A live view, cleared at the end: only the summary is left.
#[track_caller]
fn draws_a_view(e: &Ended, screen: &[&str]) {
    assert!(e.drawn.contains("Ctrl-C cancel"), "no view was drawn: {:?}", e.drawn);
    assert!(!e.drawn.contains("[1/4]"), "lines were told beside the view");
    // How long it took is looked at only where the journey says it.
    let shown: Vec<&str> = e.screen.iter().enumerate().map(|(n, line)| if screen.get(n).is_some_and(|want| timeless(want) != *want) { line } else { timeless(line) }).collect();
    assert_eq!(shown, screen);
    assert!(e.given_back, "the terminal was not given back");
    assert_eq!(e.code, 0);
}

fn build(w: &World) -> Cmd {
    w.rack("app", &["build"])
}

#[test]
fn a_terminal_shows_a_live_view_and_the_path_once() {
    let w = world("terminal");
    let app = w.kept("app", "out/app").to_string_lossy().into_owned();
    let mut s = build(&w).terminals(true, true, true).size(100, 30).slow(20).start();
    s.sees("rack build · app · toolchain 0.1.0").sees("of 100   Taking the theorem of @rattle//library/core:core");
    let screen = s.screen();
    assert_eq!(screen[0], TOLD_ONCE);
    assert!(screen[2].starts_with(" ✓ inputs          rack.lock, toolchain 0.1.0 and 0 cans checked"), "{screen:?}");
    assert!(screen[3].starts_with(" ✓ proof results   none: toolchain 0.1.0 takes none"), "{screen:?}");
    assert!(screen[4].starts_with("›◐ build           ━"), "{screen:?}");
    assert_eq!(screen[5], " · result");
    assert!(screen[6].starts_with(" Ctrl-C cancel"), "{screen:?}");
    let e = s.end();
    let took = e.screen[2].rsplit(" · ").next().unwrap().to_string();
    draws_a_view(&e, &[TOLD_ONCE, &app, &format!("✓ built app, every proof checked · {took}")]);
}

// A build of what has not changed ends at once, with the same path, and says since when.
#[test]
fn a_build_of_the_same_says_since_when_nothing_has_changed() {
    let w = world("unchanged");
    let app = w.kept("app", "out/app").to_string_lossy().into_owned();
    build(&w).run();
    let e = build(&w).run();
    assert!(e.code == 0 && e.stdout == format!("{app}\n") && e.screen[0].starts_with("✓ app has not changed since the build at "), "{e:?}");
    let e = w.rack("app", &["--json", "build"]).terminals(false, false, false).run();
    let last: serde_json::Value = serde_json::from_str(e.stdout.lines().last().unwrap()).unwrap();
    assert!(last["result"]["unchangedSince"].is_string() && last["result"]["artifactPath"] == app.as_str() && last["result"]["proofsChecked"] == true, "{last}");
    assert!(!e.stdout.contains("\"step\":\"build\""), "{e:?}");
}

#[test]
fn stdout_in_a_pipe_leaves_the_view_and_names_the_path_in_both() {
    let w = world("stdout-pipe");
    let app = w.kept("app", "out/app").to_string_lossy().into_owned();
    let e = build(&w).run();
    assert_eq!(e.stdout, format!("{app}\n"));
    draws_a_view(&e, &[TOLD_ONCE, "✓ built app, every proof checked", &format!("  → {app}")]);
}

#[test]
fn stderr_in_a_pipe_tells_lines() {
    let w = world("stderr-pipe");
    let e = build(&w).terminals(true, true, false).run();
    tells_lines(&e);
    assert!(!e.stderr.contains('\x1b'), "a pipe was coloured: {:?}", e.stderr);
}

#[test]
fn stdin_in_a_pipe_tells_lines() {
    let e = build(&world("stdin-pipe")).input("").run();
    tells_lines(&e);
    assert!(e.drawn.contains("\x1b[32mdone\x1b[0m"), "stderr is a terminal, which takes colour: {:?}", e.drawn);
}

#[test]
fn ci_tells_lines_on_a_terminal_too() {
    let w = world("ci");
    tells_lines(&build(&w).env("CI", Some("true")).run());
    // "CI=false" is no CI.
    let e = build(&w).env("CI", Some("false")).run();
    assert!(e.drawn.contains("\x1b[?25l"), "no view: {:?}", e.drawn);
}

#[test]
fn a_job_in_the_background_tells_lines_and_is_not_stopped() {
    let e = build(&world("background")).shell("\"$@\" & wait $!").run();
    tells_lines(&e);
}

#[test]
fn a_terminal_that_moves_no_cursor_tells_lines_without_colour() {
    let w = world("dumb");
    for term in [Some("dumb"), None] {
        w.edit("app/src/main.rt");
        let e = build(&w).env("TERM", term).run();
        tells_lines(&e);
        assert!(!e.drawn.contains('\x1b'), "TERM {term:?}: {:?}", e.drawn);
    }
}

#[test]
fn colour_is_the_users_to_refuse_and_to_ask_for() {
    let w = world("colour");
    for (cmd, coloured) in [
        (build(&w), true),
        (build(&w).env("NO_COLOR", Some("1")), false),
        (w.rack("app", &["build", "--color", "never"]), false),
        (w.rack("app", &["build", "--color=always"]).env("NO_COLOR", Some("1")), true),
    ] {
        w.edit("app/src/main.rt");
        let e = cmd.run();
        // The view is drawn all the same: moving the cursor is no colour.
        assert!(e.drawn.contains("\x1b[?25l"));
        assert_eq!(e.drawn.contains("\x1b[32m"), coloured, "{:?}", e.drawn);
    }
    let e = w.rack("app", &["--color", "always", "search", "base"]).terminals(false, false, false).run();
    assert!(e.stdout.contains("\x1b[1mbase\x1b[0m"), "{:?}", e.stdout);
}

#[test]
fn a_locale_without_unicode_gets_ascii_marks() {
    let w = world("ascii");
    let e = build(&w).env("LANG", Some("C")).run();
    let app = w.kept("app", "out/app");
    draws_a_view(&e, &[TOLD_ONCE, "+ built app, every proof checked", &format!("  -> {}", app.display())]);
    assert!(e.drawn.is_ascii(), "{:?}", e.drawn);
}

#[test]
fn no_input_asks_nothing_and_tells_lines() {
    tells_lines(&world("no-input").rack("app", &["build", "--no-input"]).run());
}

/// The records of a command run with --json, each one's own line.
fn records(e: &Ended) -> Vec<serde_json::Value> {
    assert!(e.stderr.is_empty() && e.screen.is_empty(), "said beside its records: {:?} {:?}", e.stderr, e.screen);
    e.stdout.lines().map(|l| serde_json::from_str(l).unwrap_or_else(|why| panic!("{l:?}: {why}"))).collect()
}

#[test]
fn json_gives_records_and_the_answer_last() {
    let w = world("json");
    for terminals in [(false, false, false), (true, false, true)] {
        w.edit("app/src/main.rt");
        let e = w.rack("app", &["--json", "build"]).terminals(terminals.0, terminals.1, terminals.2).slow(15).run();
        let r = records(&e);
        assert_eq!(r[0], serde_json::json!({ "type": "step", "step": "inputs", "index": 1, "of": 4, "state": "running" }));
        let far: Vec<_> = r.iter().filter(|r| r["step"] == "build" && r["unit"] == "actions").collect();
        assert!(!far.is_empty() && far.len() < 10 && far.iter().all(|r| r["total"] == 100 && r["done"].as_u64().unwrap() <= 100), "{far:?}");
        assert!(r.iter().any(|r| r["step"] == "build" && r["state"] == "done"));
        let last = r.last().unwrap();
        assert!(last["type"] == "result" && last["ok"] == true && last["result"]["target"] == "//:app", "{last}");
        assert_eq!(r.iter().filter(|r| r["type"] == "result").count(), 1);
    }
}

#[test]
fn json_answers_a_failure_too_and_alone_when_asked() {
    let w = world("json-fails");
    let e = w.rack("app", &["--json", "build"]).build("refuted").run();
    let r = records(&e);
    let last = r.last().unwrap();
    assert!(e.code == 6 && last["type"] == "result" && last["ok"] == false, "{last}");
    assert!(last["error"]["code"] == "PROOF_FAILED" && last["error"]["details"]["failures"][0]["goals"][0]["line"] == 21, "{last}");
    assert!(r.iter().any(|r| r["step"] == "build" && r["state"] == "failed"));
    for args in [&["--json", "--progress", "none", "build"][..], &["--json", "-q", "build"]] {
        assert_eq!(records(&w.rack("app", args).run()).len(), 1, "{args:?}");
    }
}

#[test]
fn progress_says_which_form_whatever_the_place() {
    let w = world("progress");
    tells_lines(&w.rack("app", &["build", "--progress", "plain"]).run());
    w.edit("app/src/main.rt");
    let live = w.rack("app", &["build", "--progress", "live"]).env("CI", Some("1")).run();
    assert!(live.code == 0 && live.drawn.contains("\x1b[?25l"), "{live:?}");
    let refused = w.rack("app", &["build", "--progress", "live"]).terminals(true, true, false).run();
    assert!(refused.code == 2 && refused.stderr.contains("--progress live needs stdin and stderr to be a terminal"), "{refused:?}");
    w.edit("app/src/main.rt");
    let none = w.rack("app", &["build", "--progress", "none"]).terminals(false, false, false).run();
    assert!(none.code == 0 && none.stderr.starts_with("✓ built app") && none.stderr.lines().count() == 2, "{none:?}");
    let quiet = w.rack("app", &["build", "-q"]).terminals(false, false, false).run();
    assert!(quiet.code == 0 && quiet.stderr.is_empty() && quiet.stdout.ends_with("/app\n"), "{quiet:?}");
}

#[test]
fn verbose_tells_each_action_and_digests() {
    let w = world("verbose");
    let e = w.rack("app", &["-v", "build"]).terminals(false, false, false).run();
    assert!(e.stderr.contains("[3/4] build  1 of 100, Running the object step") && e.stderr.contains("[3/4] build  60 of 100, Checking the theorem of //:app"), "{}", e.stderr);
    let digest = |args: &[&str]| w.rack("app", args).terminals(false, false, false).run().stdout.split_whitespace().any(|w| w.len() == 64);
    assert!(digest(&["-v", "info", "base"]) && !digest(&["info", "base"]));
}

#[test]
fn a_download_says_how_far_it_is() {
    let w = world("download");
    let mut s = w.rack("", &["toolchain", "install", "0.2.0"]).env("RACK_WORLD_PACE_MS", Some("120")).start();
    s.sees("›◐ download").sees(" MB/s · ").sees(" left   toolchain 0.2.0");
    let e = s.end();
    assert!(e.code == 0 && e.screen[0].starts_with("✓ installed toolchain 0.2.0 · "), "{:?}", e.screen);
    let e = w.rack("", &["toolchain", "install", "0.2.0"]).terminals(false, false, false).run();
    assert!(e.stderr.contains("[6/6] install  done: toolchain 0.2.0 was installed from this archive, and is whole"), "{}", e.stderr);
}

/// The line of a failure that says how to read its log.
const READ_LOG: &str = "  to read it whole: less \"$(rack path log)\"";

// Each says what in the log matters, where the whole log is, and how to read it: the line works as it stands.
#[test]
fn a_failed_build_test_and_verify_open_their_log() {
    let w = world("open-log");
    let clamp = "  error: `clamp` has goals that its tactic doesn't prove";
    for (command, script, matters, log) in [("build", "refuted", clamp, "build.log"), ("test", "fails", "  FAILED app::adds: panicked", "test.log"), ("verify", "refuted", clamp, "verify.log")] {
        let e = w.rack("app", &[command]).build(script).size(200, 40).run();
        let log = w.kept("app", &format!("reports/{log}"));
        let at = |line: &str| e.screen.iter().position(|l| l == line).unwrap_or_else(|| panic!("{command}: no {line:?}: {e:?}"));
        assert!(at(matters) < at(&format!("  log: {}", log.display())) && at(READ_LOG) + 1 == e.screen.len() && e.code == 6, "{command}: {e:?}");
        let found = w.rack("app", &["path", "log"]).terminals(false, false, false).run();
        assert_eq!(found.stdout, format!("{}\n", log.display()), "{command}");
        assert!(std::fs::read_to_string(&log).unwrap().contains(matters.trim().split(' ').nth(1).unwrap()), "{command}");
    }
}

/// What a person should know stands above the view while it is drawn, and stays when it is cleared.
#[track_caller]
fn stands_above_and_stays(cmd: Cmd, title: &str, says: &str) {
    let mut s = cmd.terminals(true, true, true).size(160, 30).slow(20).start();
    s.sees(title).sees(says).sees("of 100");
    let screen = s.screen();
    let at = |text: &str| screen.iter().position(|l| l.contains(text)).unwrap_or_else(|| panic!("no {text:?}: {screen:?}"));
    assert!(at(says) < at(title) && at(title) < at("Ctrl-C cancel"), "{screen:?}");
    let e = s.end();
    assert!(e.code == 0 && e.screen.iter().filter(|l| l.contains(says)).count() == 1 && !e.screen.iter().any(|l| l.contains("Ctrl-C cancel")), "{e:?}");
}

#[test]
fn a_warning_stands_above_the_view_and_stays() {
    let w = world("warns");
    for args in [&["add", "left@1.0.0"][..], &["lock"]] {
        let e = w.rack("app", args).terminals(false, false, false).run();
        assert_eq!(e.code, 0, "{args:?}: {e:?}");
    }
    // In catalog 4 the can is yanked.
    stands_above_and_stays(w.rack("app", &["build"]).env("RACK_WORLD_CATALOG", Some("4")), "rack build · app", "warning: left@1.0.0 is yanked");
}

#[test]
fn a_test_that_takes_long_is_named_above_the_view_and_stays() {
    let w = world("slow-view");
    stands_above_and_stays(w.rack("app", &["test"]).build("slow"), "rack test · app", "app::adds has been running for over a minute");
}

#[test]
fn a_failure_shows_what_and_where_and_what_next() {
    let w = world("failure");
    let e = build(&w).build("refuted").run();
    let log = w.kept("app", "reports/build.log");
    assert_eq!(
        e.screen,
        [
            TOLD_ONCE,
            "error: a proof does not check: //:app (RattleTheorem)",
            "  error: `clamp` has goals that its tactic doesn't prove",
            "    --> src/main.rt:19:1",
            "    not proved when `clamp` returns at line 21: result ≤ 9",
            "      goal returns, where result = args.n",
            "      -- at `known.args.n` = `10`",
            "  exitCode: 1",
            &format!("  log: {}", log.display()),
            READ_LOG,
        ]
    );
    assert!(e.code == 6 && e.given_back && e.stdout.is_empty());
}

// A proof step that a limit stopped refutes no proof: the build and the check name the limit, and say nothing of a
// proof that does not check. A build that passes in spite of a refusal passes.
#[test]
fn a_limit_that_stops_a_proof_is_what_the_failure_names() {
    let w = world("limits");
    // rack names fewer CPUs than it has, and none where it has one.
    let hint = std::thread::available_parallelism().unwrap().get() > 1;
    for (script, says) in [("crowded", "processes and threads, so it did not finish, and that decides nothing"), ("starved", "ran out of memory, so it did not finish, and that decides nothing")] {
        for command in ["build", "test", "verify", "check"] {
            let e = w.rack("app", &[command]).build(script).terminals(false, false, false).run();
            assert!(e.code == 10 && e.stderr.contains(says) && e.stderr.contains("taskset -c 0") == hint, "{command}: {e:?}");
            assert!(e.stderr.contains("reached rack's limit of ") == (script == "crowded") && !e.stderr.contains("kept in memory"), "{command}: {e:?}");
            // The end of what the build said goes with it.
            assert!(!e.stderr.contains("a proof does not check") && e.stderr.contains("diagnostics: "), "{command}: {e:?}");
        }
        // The kernel may end Bazel itself, or refuse it a thread, while it writes its build events.
        for events in ["cut", "nothing"] {
            let e = w.rack("app", &["build"]).build(script).env("RACK_WORLD_EVENTS", Some(events)).terminals(false, false, false).run();
            assert!(e.code == 10 && e.stderr.contains(says) && !e.stderr.contains("do not parse"), "{events}: {e:?}");
        }
        let e = w.rack("app", &["--json", "build"]).build(script).run();
        assert!(records(&e).last().unwrap()["error"]["code"] == "UNFINISHED", "{e:?}");
    }
    for command in ["build", "check"] {
        assert_eq!(w.rack("app", &[command]).build("squeezed").run().code, 0, "{command}");
    }
}

// A test that takes long is named while it runs, and passes when it is done.
#[test]
fn a_test_that_takes_long_is_named() {
    let w = world("slow-test");
    for args in [&["test"][..], &["test", "app::adds", "--again"]] {
        let e = w.rack("app", args).build("slow").terminals(false, false, false).run();
        assert!(e.code == 0 && e.stderr.contains("app::adds has been running for over a minute"), "{args:?}: {e:?}");
    }
    let e = w.rack("app", &["test", "--again"]).terminals(false, false, false).run();
    assert!(e.code == 0 && !e.stderr.contains("has been running"), "{e:?}");
}

// Nor does one that a full disk stopped, which every command names with what to do. Build events that were cut
// with room left are rack's own error.
#[test]
fn a_full_disk_is_what_the_failure_names() {
    let w = world("filled");
    for command in ["build", "test", "verify", "check"] {
        let e = w.rack("app", &[command]).build("filled").terminals(false, false, false).run();
        for says in ["had no room left for its files: the disk that holds rack's folder for them is full, so it did not finish, and that decides nothing about the code or its proofs", "hint: free some room on that disk", "limit: scratch", "scratchLeft: 0"] {
            assert!(e.stderr.contains(says), "{command}: {says}: {e:?}");
        }
        assert!(e.code == 10 && !e.stderr.contains("does not check"), "{command}: {e:?}");
    }
    let cut = |script: &str| w.rack("app", &["build"]).build(script).env("RACK_WORLD_EVENTS", Some("cut")).terminals(false, false, false).run();
    let e = cut("filled");
    assert!(e.code == 10 && e.stderr.contains("had no room left for its files") && !e.stderr.contains("do not parse"), "{e:?}");
    let e = cut("refuted");
    assert!(e.code == 6 && e.stderr.contains("Bazel's build events do not parse") && !e.stderr.contains("no room left"), "{e:?}");
}

// Nor does one that a signal ended, whoever sent it: the failure names the step and the signal, for a person and for a program.
#[test]
fn a_step_that_a_signal_ended_is_not_finished() {
    let w = world("ended");
    for (script, signal, hint) in [("terminated", "SIGTERM", "rack did not end it"), ("killed", "SIGKILL", "rack did not end it"), ("crashed", "SIGSEGV", "it crashed")] {
        for (command, what) in [("build", "//:app (RattleTheorem)"), ("test", "(RattleTheorem)"), ("verify", "(RattleTheorem)"), ("check", "the check")] {
            let e = w.rack("app", &[command]).build(script).terminals(false, false, false).run();
            let says = format!("{what} was ended by {signal}, so it did not finish, and that decides nothing about the code or its proofs");
            assert!(e.code == 10 && e.stderr.contains(&says) && e.stderr.contains(hint) && !e.stderr.contains("does not check"), "{command}: {e:?}");
            let e = w.rack("app", &["--json", command]).build(script).run();
            let last = records(&e).pop().unwrap();
            let error = &last["error"];
            assert!(e.code == 10 && error["code"] == "UNFINISHED" && error["details"]["signal"] == signal && error["message"].as_str().unwrap().contains(&says), "{command}: {e:?}");
        }
    }
}

#[test]
fn a_stdout_that_cannot_be_written_is_an_error() {
    let w = world("full");
    // Its end lies past what a file may hold, and the shell has a write there fail.
    std::fs::File::create(w.at("full")).unwrap().set_len(4 << 20).unwrap();
    let full = format!("trap '' XFSZ; ulimit -f 1024; {{ cat > /dev/null; \"$@\" >&0; }} 0<> '{}'", w.at("full").display());
    for args in [&["search"][..], &["--json", "search"], &["--version"], &["--help"]] {
        let e = w.rack("app", args).terminals(false, false, false).shell(&full).run();
        assert!(e.code == 7 && e.stderr.contains("stdout cannot be written: File too large"), "{args:?}: {e:?}");
    }
    // A reader that has what it wanted is no error.
    let e = w.rack("app", &["search"]).terminals(false, false, false).shell("\"$@\" | true; exit ${PIPESTATUS[0]}").run();
    assert_eq!(e.code, 0, "{e:?}");
}

/// The steps that a command's own help declares, and those its records report as done.
fn steps(w: &World, dir: &str, args: &[&str]) -> (Vec<String>, Vec<String>) {
    let words: Vec<&str> = args.iter().copied().take_while(|a| !a.starts_with('-') && !a.contains(['.', '/'])).collect();
    let help = records(&w.rack("", &[&["--json", "--help"], &words[..]].concat()).terminals(false, false, false).run());
    let declared = help[0]["result"]["steps"].as_array().unwrap_or_else(|| panic!("{words:?}: {}", help[0])).iter().map(|s| s.as_str().unwrap().to_string()).collect();
    let e = w.rack(dir, &[&["--json"], args].concat()).terminals(false, false, false).run();
    assert_eq!(e.code, 0, "{args:?}: {e:?}");
    let done = records(&e).iter().filter(|r| r["type"] == "step" && r["state"] == "done").map(|r| r["step"].as_str().unwrap().to_string()).collect();
    (declared, done)
}

#[test]
fn each_long_command_reports_the_steps_it_declares() {
    let w = world("steps");
    for (dir, args) in [
        ("app", &["build"][..]),
        ("site", &["build", "--all"]),
        ("app", &["test"]),
        ("app", &["check"]),
        ("app", &["verify"]),
        ("frames", &["lock"]),
        ("app", &["fetch"]),
        ("", &["toolchain", "install", "0.2.0"]),
        ("", &["toolchain", "default", "0.2.0"]),
        ("app", &["toolchain", "use", "0.2.0"]),
    ] {
        let (declared, done) = steps(&w, dir, args);
        assert!(!declared.is_empty() && declared == done, "{args:?} declares {declared:?} and reports {done:?}");
        // As lines, those that do the same when they are run again.
        if !dir.is_empty() {
            // A build and tests do nothing again where nothing has changed.
            ["app/src/main.rt", "site/wire/src/lib.rt"].iter().filter(|f| f.starts_with(&format!("{dir}/"))).for_each(|f| w.edit(f));
            let e = w.rack(dir, args).terminals(false, false, false).run();
            let told: Vec<&str> = e.stderr.lines().filter(|l| l.starts_with('[')).collect();
            for (n, step) in declared.iter().enumerate() {
                let at = format!("[{}/{}] {step}  ", n + 1, declared.len());
                let of_it: Vec<&str> = told.iter().filter_map(|l| l.strip_prefix(&at)).collect();
                assert!(of_it.first() == Some(&"started") && of_it.last().is_some_and(|l| l.starts_with("done")), "{args:?} tells {told:#?}");
            }
        }
    }
}

#[test]
fn setting_up_and_preparing_a_can_report_their_steps() {
    let w = world("steps-more");
    let out = w.at("prepared").to_string_lossy().into_owned();
    // The default is there, so none is checked to become it.
    let (mut declared, done) = steps(&w, "", &["setup", "--toolchain", "0.2.0"]);
    declared.retain(|s| s != "check");
    assert_eq!(declared, done);
    assert_eq!(steps(&w, "frames", &["lock"]).1, ["catalog", "resolve", "cans", "libraries", "write"]);
    // Only a member of a workspace is resolved for its can alone.
    let (mut declared, done) = steps(&w, "frames", &["can", "prepare", "--out", &out]);
    declared.retain(|s| s != "resolve");
    assert_eq!(declared, done);
    let (declared, done) = steps(&w, "site/wire", &["can", "prepare", "--out", &format!("{out}-wire")]);
    assert_eq!(declared, done);
}

// A member's can is resolved for the can alone, so the workspace's lock is not the one it was built with: that
// one is kept beside the archive. A project of its own has its lock in its folder.
#[test]
fn a_members_lock_is_kept_beside_its_archive() {
    let w = world("member-lock");
    let (member, own) = (w.at("prepared-wire"), w.at("prepared-frames"));
    let before = std::fs::read(w.at("site/rack.lock")).ok();
    assert_eq!(w.rack("site/wire", &["can", "prepare", "--out", &member.to_string_lossy()]).run().code, 0);
    let lock = Lock::parse(&std::fs::read(member.join("rack.lock")).expect("no lock beside the member's archive")).unwrap();
    assert_eq!(lock.members.iter().map(|m| m.name.as_str()).collect::<Vec<_>>(), ["wire"]);
    assert_eq!(std::fs::read(w.at("site/rack.lock")).ok(), before, "preparing a member changed the workspace's lock");
    assert_eq!(w.rack("frames", &["lock"]).run().code, 0);
    assert_eq!(w.rack("frames", &["can", "prepare", "--out", &own.to_string_lossy()]).run().code, 0);
    assert!(own.is_dir() && !own.join("rack.lock").exists(), "a project's lock was kept twice");
}

#[test]
fn a_command_that_is_over_at_once_gives_its_answer_alone() {
    let w = world("brief");
    for args in [&["search"][..], &["info", "base"], &["toolchain", "list"], &["add", "base@1.0.0"], &["remove", "base"], &["deps"]] {
        if args != ["deps"] {
            assert!(steps(&w, "app", args).0.is_empty(), "{args:?}");
        }
        let run = |args: &[&str]| w.rack("app", args).terminals(false, false, false).run();
        assert_eq!(records(&run(&[&["--json"], args].concat())).len(), 1, "{args:?}");
        assert!(!run(args).stderr.contains("started"), "{args:?}");
    }
}

/// Takes the world's toolchain away, as on a computer that never had one.
fn without_toolchain(w: &World) {
    for path in ["home/.local/share/rattlerack/installs/0.1.0.json", "home/.config/rattlerack/config.json"] {
        std::fs::remove_file(w.at(path)).unwrap();
    }
    std::fs::remove_dir_all(w.at("home/.cache/rattlerack/cas")).unwrap();
}

fn has_toolchain(w: &World) -> bool {
    w.at("home/.local/share/rattlerack/installs/0.1.0.json").exists()
}

// A project from another computer builds with one command: the toolchain that its lock names is fetched first, and the
// user is told of it. Offline, the command says what is missing and how to get it.
#[test]
fn a_missing_toolchain_is_fetched_by_the_command_that_needs_it() {
    let w = world("fetches");
    let run = |dir: &str, args: &[&str]| w.rack(dir, args).terminals(false, false, false).run();
    for (dir, args) in [("app", &["build"][..]), ("app", &["check"]), ("app", &["test"]), ("app", &["verify"]), ("app", &["fetch"]), ("frames", &["lock"]), ("app", &["toolchain", "use", "0.1.0"])] {
        without_toolchain(&w);
        if matches!(args[0], "build" | "check" | "test" | "verify") {
            let e = run(dir, &[&["--offline"], args].concat());
            assert!(e.code == 3 && e.stderr.contains("toolchain 0.1.0 is not installed, and --offline keeps rack off the network: go online and run `rack fetch` once"), "{args:?}: {e:?}");
            assert!(!has_toolchain(&w));
        }
        let e = run(dir, args);
        assert!(e.code == 0 && has_toolchain(&w), "{args:?}: {e:?}");
        assert!(e.stderr.contains("toolchain 0.1.0 is not installed: fetching it from "), "{args:?}: {}", e.stderr);
        assert!(!run(dir, args).stderr.contains("fetching it from"), "{args:?} fetched it again");
        // For the next command, which takes the default away again.
        assert_eq!(run("", &["toolchain", "default", "0.1.0"]).code, 0);
    }
}

// A build that finds the default toolchain damaged names one command. That one, and rack setup, say that it is damaged
// and install it anew, and the build passes. Whole, it is not installed again.
#[test]
fn a_damaged_default_toolchain_is_put_right_by_the_command_that_rack_names() {
    use std::os::unix::fs::PermissionsExt;
    let w = world("damaged");
    let run = |dir: &str, args: &[&str]| w.rack(dir, args).terminals(false, false, false).run();
    let folder = w.at("home/.local/share/rattlerack/toolchains/0.1.0");
    let delete = || {
        assert!(std::process::Command::new("chmod").args(["-R", "u+w"]).arg(&folder).status().unwrap().success());
        std::fs::remove_dir_all(&folder).unwrap();
    };
    let change = || {
        let file = folder.join("bin/rattle");
        std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o755)).unwrap();
        std::fs::write(&file, "#!/bin/sh\nexit 1\n").unwrap();
    };
    for damage in [&delete as &dyn Fn(), &change] {
        for mend in [&["toolchain", "install", "0.1.0"][..], &["setup"], &["setup", "--toolchain", "0.1.0"]] {
            damage();
            w.edit("app/src/main.rt");
            let e = run("app", &["build"]);
            assert!(e.code == 4 && e.stderr.contains("toolchain 0.1.0 is damaged: run `rack toolchain install 0.1.0`, which installs it anew"), "{e:?}");
            let e = run("", mend);
            assert!(e.code == 0 && e.stderr.contains("toolchain 0.1.0 is damaged: installing it anew from "), "{mend:?}: {e:?}");
            let e = run("app", &["build"]);
            assert!(e.code == 0, "{mend:?}: {e:?}");
            let e = run("", &["--json", "toolchain", "list"]);
            assert!(e.stdout.contains(r#""default":true"#), "{mend:?}: {e:?}");
            let e = run("", mend);
            assert!(e.code == 0 && !e.stderr.contains("installing it anew") && !e.stderr.contains("unpack"), "{mend:?} of a whole one: {e:?}");
        }
    }
    let e = run("", &["toolchain", "remove", "0.1.0"]);
    assert!(e.code == 2 && e.stderr.contains("is the default"), "{e:?}");
}

// A project whose last test is taken away is stale until it is locked; rack test then says that it has none, and
// passes. In a workspace the members with tests are told from those without.
#[test]
fn a_project_without_tests_passes_and_says_so() {
    let w = world("untested");
    let run = |dir: &str, args: &[&str]| w.rack(dir, args).terminals(false, false, false).run();
    for (dir, source) in [("app", "app/src/main.rt"), ("site", "site/wire/src/lib.rt")] {
        let text = std::fs::read_to_string(w.at(source)).unwrap();
        std::fs::write(w.at(source), text.split("#[test]").next().unwrap()).unwrap();
        let e = run(dir, &["test"]);
        assert!(e.code == 5 && e.stderr.contains("run `rack lock`"), "{e:?}");
        assert_eq!(run(dir, &["lock"]).code, 0);
    }
    let e = run("app", &["test"]);
    assert!(e.code == 0 && e.stderr.contains("✓ app has no tests, every proof checked"), "{e:?}");
    assert!(e.stderr.contains("build and tests  done: every proof checked, no tests") && !e.stderr.contains("0 tests"), "{e:?}");
    let e = run("app", &["--json", "test"]);
    assert!(e.code == 0 && e.stdout.contains(r#""target":null"#) && e.stdout.contains(r#""tests":[]"#), "{e:?}");
    let e = run("site", &["test"]);
    assert!(e.code == 0 && e.stderr.contains("; wire has no tests, every proof checked") && e.stderr.contains("policy: "), "{e:?}");
    assert_eq!(run("app", &["verify"]).code, 0);
    let report = std::fs::read_to_string(w.kept("app", "reports/trust-report.md")).unwrap();
    assert!(report.contains("`app` has no tests"), "{report}");
}

// rack test NAME says which tests ran and that others did not, as text and as JSON, and refuses a name of none.
#[test]
fn a_test_is_run_by_its_name() {
    let w = world("named");
    let run = |args: &[&str]| w.rack("app", args).terminals(false, false, false).run();
    let e = run(&["test", "clamps"]);
    assert!(e.code == 0 && e.stderr.contains("✓ app: 1 of 2 tests passed, every proof checked"), "{e:?}");
    assert!(e.stderr.contains("ran app::clamps") && e.stderr.contains("1 other test did not run: `rack test` runs them all"), "{e:?}");
    let e = run(&["--json", "test", "clamps"]);
    assert!(e.code == 0 && e.stdout.contains(r#""tests":["app::clamps"],"notRun":1,"unchangedSince":""#) && e.stdout.contains(r#","passed":true,"only":"clamps""#), "{e:?}");
    // All of them, once passed, answer for each until a file changes, or somebody asks for a run.
    let all = run(&["test"]);
    assert!(all.stderr.contains("✓ app: 2 tests passed, every proof checked"), "{all:?}");
    let e = run(&["test", "clamps"]);
    assert!(e.code == 0 && e.stderr.contains("✓ app: 1 of 2 tests passed at ") && e.stderr.contains(", and nothing has changed since") && e.stderr.contains("passed then: app::clamps"), "{e:?}");
    assert!(e.stderr.contains("`rack test --again` runs them again") && !e.stderr.contains("build and tests"), "{e:?}");
    assert!(run(&["test", "--again"]).stderr.contains("✓ app: 2 tests passed, every proof checked"));
    let refused = run(&["test", "clamp_s"]);
    assert!(refused.code == 2 && refused.stderr.contains("there are: app::clamps, app::adds") && !refused.stderr.contains("build and tests"), "{refused:?}");
    w.edit("app/src/main.rt");
    let e = run(&["test", "clamp_s"]);
    assert!(e.code == 2 && e.stderr.contains("no test of app has clamp_s in its name; there are: app::clamps, app::adds"), "{e:?}");
}

// With no toolchain at all, the first project gets the promoted one, and so does the next. A project that
// cannot be made fetches nothing.
#[test]
fn the_first_project_fetches_the_toolchain_that_rack_ships_with() {
    let w = world("first");
    without_toolchain(&w);
    let run = |args: &[&str]| w.rack("", args).terminals(false, false, false).run();
    for args in [["init", "Demo", "--kind", "bin"], ["init", "app", "--kind", "bin"], ["init", "demo", "--kind", "tool"]] {
        let e = run(&args);
        assert!(e.code == 2 && !has_toolchain(&w), "{args:?}: {e:?}");
    }
    let e = run(&["init", "demo", "--kind", "bin"]);
    assert!(e.code == 0 && has_toolchain(&w) && e.stderr.contains("toolchain  done: toolchain 0.1.0 is installed"), "{e:?}");
    assert!(std::fs::read_to_string(w.at("demo/rack.toml")).unwrap().contains("toolchain = \"0.1.0\""));
    assert!(std::fs::read_to_string(w.at("home/.config/rattlerack/config.json")).unwrap().contains("0.1.0"), "it is not the default");
    assert!(!run(&["init", "next", "--kind", "lib"]).stderr.contains("fetching it from"));
}

// Each command that takes another toolchain runs with it and leaves the project as it was, its last build among it.
#[test]
fn a_command_runs_with_another_toolchain_and_changes_nothing_here() {
    let w = world("with-another");
    let run = |args: &[&str]| w.rack("app", args).terminals(false, false, false).run();
    assert_eq!(run(&["build"]).code, 0);
    let own = run(&["path"]).stdout;
    let before = w.files("app");
    for args in [&["check"][..], &["build"], &["test"], &["verify"]] {
        let e = run(&[&["--json"], args, &["--toolchain", "0.2.0"]].concat());
        assert_eq!(e.code, 0, "{args:?}: {e:?}");
        // The answer of rack test names no toolchain.
        assert_eq!(e.stdout.contains(r#""toolchain":"0.2.0""#), args != ["test"], "{args:?}: {e:?}");
        assert!(e.stdout.contains("toolchain 0.2.0 was never promoted"), "{args:?}: {e:?}");
    }
    let e = run(&["run", "--toolchain", "0.2.0", "--", "once", "there"]);
    assert!(e.code == 0 && e.stdout == "hello there\n", "{e:?}");
    assert!(w.files("app") == before, "the project changed");
    assert_eq!(run(&["path"]).stdout, own);
    assert!(!own.contains("/with/") && run(&["build"]).stderr.contains("has not changed since"));
    for (args, says) in [(&["build", "--toolchain", "newest"][..], "is not a toolchain id"), (&["build", "--toolchain", "9.9.9"], "the catalog lists no toolchain 9.9.9"), (&["lock", "--toolchain", "0.2.0"], "--toolchain")] {
        let e = run(args);
        assert!(e.code != 0 && e.stderr.contains(says), "{args:?}: {e:?}");
    }
}
