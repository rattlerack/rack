//! What Ctrl-C, Ctrl-Z, a window that changes and a crash do, and what the next command finds.

use std::time::{Duration, Instant};

use rack_journeys::{Session, TOLD_ONCE, World};

const CTRL_C: &str = "\x03";
const CTRL_Z: &str = "\x1a";

fn world(name: &str) -> World {
    World::new(env!("CARGO_BIN_EXE_rack-on-a-world"), name)
}

fn building(w: &World) -> Session {
    let mut s = w.rack("app", &["build"]).slow(50).start();
    s.sees("of 100");
    s
}

/// A build of the project works, at once.
#[track_caller]
fn builds(w: &World) {
    let began = Instant::now();
    let e = w.rack("app", &["build"]).terminals(false, false, false).run();
    assert!(e.code == 0 && !e.stderr.contains("waiting"), "{e:?}");
    assert!(began.elapsed() < Duration::from_secs(5), "it took {:?}", began.elapsed());
}

#[test]
fn ctrl_c_cancels_and_leaves_all_as_it_was() {
    let w = world("cancel");
    let before = w.files("app");
    let mut s = building(&w);
    s.types(CTRL_C);
    let e = s.end();
    let (told, after) = e.screen.split_first().unwrap();
    assert_eq!(told, TOLD_ONCE);
    assert_eq!(after, &["^C".to_string(), "error: rack build was cancelled before it was done".into()][usize::from(!after[0].contains("^C"))..]);
    assert!(e.code == 130 && e.given_back && e.stdout.is_empty(), "{e:?}");
    assert!(w.files("app") == before && !w.kept("app", "out/app").exists());
    builds(&w);
}

#[test]
fn a_program_is_told_that_its_command_was_cancelled() {
    let w = world("cancel-json");
    let answer = |stdout: &str| -> serde_json::Value { serde_json::from_str(stdout.lines().last().unwrap()).unwrap() };
    const BUILDING: &str = "\"unit\":\"actions\"";
    let mut s = w.rack("app", &["--json", "build"]).slow(20).build("stubborn").start();
    s.tells(BUILDING);
    // The first interrupt cancels; this build does not hear it, so the second ends rack itself.
    s.types(CTRL_C).waits(300).types(CTRL_C);
    let e = s.end();
    let last = answer(&e.stdout);
    assert!(e.code == 130 && last["type"] == "result" && last["ok"] == false && last["error"]["code"] == "CANCELLED", "{e:?}");

    let mut s = w.rack("app", &["--json", "build"]).slow(20).start();
    s.tells(BUILDING).types(CTRL_C);
    let e = s.end();
    assert!(e.code == 130 && answer(&e.stdout)["error"]["code"] == "CANCELLED", "{e:?}");
}

#[test]
fn a_second_ctrl_c_ends_rack_at_once_and_the_next_command_goes_on() {
    let w = world("twice");
    let mut s = w.rack("app", &["build"]).slow(10).build("stubborn").start();
    s.sees("of 100").types(CTRL_C).waits(500);
    let pressed = Instant::now();
    s.types(CTRL_C);
    let e = s.end();
    assert!(pressed.elapsed() < Duration::from_secs(1), "it took {:?}", pressed.elapsed());
    assert!(e.code == 130 && e.given_back, "{e:?}");
    // It held the project's lock and had staged the project: neither is in the way.
    let left = |w: &World| std::fs::read_dir(w.kept("app", "")).unwrap().filter(|f| f.as_ref().unwrap().file_name().to_string_lossy().starts_with(".rack-tmp-")).count();
    assert!(left(&w) > 0, "this journey no longer shows what is left behind");
    builds(&w);
    assert_eq!(left(&w), 0, "what the ended rack staged is still there");
}

// A lock is held by the process that took it, and ends with it, however that ends.
#[test]
fn a_lock_is_free_once_its_rack_is_ended() {
    let w = world("lock");
    let s = building(&w);
    let mut waiting = w.rack("app", &["build"]).terminals(false, false, false).start();
    waiting.tells("waiting for another rack, which holds ");
    // SAFETY: the process is the one this test started, and is not waited for yet.
    unsafe { libc::kill(s.pid(), libc::SIGKILL) };
    let e = waiting.end();
    assert_eq!(e.code, 0, "{e:?}");
    drop(s.end());
    builds(&w);
}

#[test]
fn a_wait_for_another_rack_is_shown_and_can_be_cancelled() {
    let w = world("wait");
    let mut first = w.rack("app", &["build"]).slow(60).start();
    first.sees("of 100");
    let mut second = w.rack("app", &["build"]).start();
    second.sees("◐ waiting         another rack, which holds ").types(CTRL_C);
    let e = second.end();
    assert!(e.code == 130 && e.given_back, "{e:?}");
    assert_eq!(first.end().code, 0);
}

#[test]
fn a_running_program_has_ctrl_c_and_its_own_status() {
    let w = world("run");
    let mut s = w.rack("app", &["run"]).terminals(true, true, true).start();
    s.sees("ready").types(CTRL_C);
    let e = s.end();
    assert_eq!(e.code, 7, "{e:?}");
    // The user stopped it, so nothing is said of files that it was not given.
    let said: Vec<&str> = e.screen.iter().map(|l| l.trim_start_matches("^C")).collect();
    assert_eq!(said, [TOLD_ONCE, "ready", "interrupted"]);
    // It is built by now, and starts with no build.
    let mut s = w.rack("app", &["run"]).terminals(true, true, true).start();
    s.sees("ready").types(CTRL_C);
    let e = s.end();
    assert!(e.code == 7 && e.screen[0].starts_with("uses the program built at ") && !e.screen.iter().any(|l| l.contains("builds again")), "{e:?}");
    // Before the program has started, Ctrl-C is rack's.
    let source = w.at("app/src/main.rt");
    std::fs::write(&source, std::fs::read_to_string(&source).unwrap() + "\n").unwrap();
    let mut s = w.rack("app", &["run"]).slow(30).start();
    s.sees("of 100").types(CTRL_C);
    let e = s.end();
    assert!(e.code == 130 && !e.stdout.contains("ready"), "{e:?}");
}

/// What rack left in the project's folder of its own that is no result.
fn staged(w: &World) -> Vec<String> {
    let names = std::fs::read_dir(w.kept("app", "")).unwrap().map(|f| f.unwrap().file_name().to_string_lossy().into_owned());
    names.filter(|n| n.starts_with(".rack-tmp-")).collect()
}

#[test]
fn a_running_program_leaves_the_project_to_other_commands() {
    let w = world("beside");
    builds(&w);
    let start = || {
        let mut s = w.rack("app", &["run"]).terminals(true, true, true).start();
        s.sees("ready");
        s
    };
    let mut s = start();
    w.edit("app/src/main.rt");
    for args in [&["check"][..], &["build"], &["test"], &["cache", "prune"], &["run", "--", "once", "there"]] {
        let e = w.rack("app", args).terminals(false, false, false).run();
        assert!(e.code == 0 && !e.stderr.contains("waiting"), "rack {args:?} beside a running program: {e:?}");
        assert_eq!(staged(&w), [""; 0], "after rack {args:?}");
    }
    // It ran on, and still ends as it likes.
    s.types(CTRL_C);
    let e = s.end();
    assert!(e.code == 7 && e.screen.iter().any(|l| l.trim_start_matches("^C") == "interrupted"), "{e:?}");
    assert_eq!(staged(&w), [""; 0]);
    // It is one process, so a signal to what was rack is the program's.
    for (signal, code) in [(libc::SIGTERM, 128 + libc::SIGTERM), (libc::SIGKILL, 128 + libc::SIGKILL)] {
        let s = start();
        // SAFETY: the process is the one this test started, and is not waited for yet.
        unsafe { libc::kill(s.pid(), signal) };
        assert_eq!(s.end().code, code);
        assert_eq!(staged(&w), [""; 0], "after signal {signal}");
    }
}

// rack becomes the program: it has the folder, the variables, the files, the input and the terminal of whoever ran it, as if they had
// started it themselves, and nothing of rack's.
#[test]
fn a_running_program_has_what_the_person_has() {
    let w = world("mine");
    builds(&w);
    std::fs::write(w.at("mine.txt"), "a file of mine\n").unwrap();
    let says = "use Cwd; open F, '../mine.txt' or die; print <F>; print Cwd::getcwd(), qq(\n); print $ENV{MINE}, qq(\n), exists $ENV{RACK_IN_SCOPE} ? 'in a scope' : 'none of racks', qq(\n), scalar <STDIN>, -t STDERR ? 1 : 0, qq(\n); exit 9";
    let e = w.rack("app", &["run", "--", "perl", "-e", says]).env("MINE", Some("my variable")).env("RACK_IN_SCOPE", Some("1")).input("typed\n").run();
    let folder = std::fs::canonicalize(w.at("app")).unwrap();
    assert_eq!(e.stdout.lines().collect::<Vec<_>>(), ["a file of mine", folder.to_str().unwrap(), "my variable", "none of racks", "typed", "1"], "{e:?}");
    assert_eq!(e.code, 9);
}

// It runs for as long as it likes, with the network: a server that is first asked after more than a minute answers.
#[test]
fn a_running_server_is_not_ended_and_can_be_asked() {
    use std::io::{Read, Write};
    let w = world("server");
    builds(&w);
    let serve = "use IO::Socket::INET; $| = 1; my $s = IO::Socket::INET->new(Listen => 1, LocalAddr => '127.0.0.1') or die; print 'port ', $s->sockport, qq(.\n); my $c = $s->accept; my $asked = <$c>; print $c qq(you asked $asked); close $c";
    let mut s = w.rack("app", &["run", "--", "perl", "-e", serve]).terminals(true, true, true).start();
    s.sees("port ").sees(".");
    let port: u16 = s.screen().iter().find_map(|l| l.strip_prefix("port ")?.strip_suffix('.')?.parse().ok()).unwrap();
    s.waits(61_000);
    let mut asks = std::net::TcpStream::connect(("127.0.0.1", port)).expect("the server is there");
    asks.write_all(b"after a minute\n").unwrap();
    let mut answer = String::new();
    asks.read_to_string(&mut answer).unwrap();
    assert_eq!(answer, "you asked after a minute\n");
    assert_eq!(s.end().code, 0);
}

#[test]
fn ctrl_z_stops_the_build_with_rack_and_fg_goes_on() {
    let w = world("suspend");
    let mut s = w.rack("app", &["build"]).terminals(true, true, true).slow(30).dash("\"$@\"; echo \"stopped $?\"; read -r line; echo \"typed $line\"; fg > /dev/null; echo \"ended $?\"").start();
    s.sees("of 100").types(CTRL_Z).sees(&format!("stopped {}", 128 + libc::SIGTSTP));
    let (then, _) = (s.screen(), s.waits(1000));
    assert_eq!(s.screen(), then, "something is drawn while rack is stopped");
    assert!(!then.iter().any(|r| r.contains("Ctrl-C cancel")), "the view was left on the screen: {then:?}");
    assert_eq!(std::fs::read_to_string(w.at("told")).unwrap(), "stop\n", "the sandbox was not stopped with rack");
    // The shell has the terminal as it was: what is typed is echoed.
    s.types("hello\r").sees("typed hello").sees("of 100");
    let e = s.end();
    assert_eq!(std::fs::read_to_string(w.at("told")).unwrap(), "stop\ngo on\n");
    assert!(e.screen.iter().any(|r| r.starts_with("hello")) && e.screen.last().unwrap() == "ended 0", "{:?}", e.screen);
    assert!(e.given_back);
}

#[test]
fn a_window_that_changes_keeps_the_view_whole() {
    let w = world("resize");
    let mut s = building(&w);
    s.resize(60, 20).waits(300);
    let narrow = s.screen();
    let view: Vec<_> = narrow.iter().filter(|r| r.contains("◐ build") || r.contains("Ctrl-C cancel")).collect();
    assert!(view.len() == 2 && narrow.iter().all(|r| r.chars().count() <= 60), "{narrow:?}");
    s.resize(120, 30).waits(300).sees("of 100   ");
    let e = s.end();
    assert!(e.code == 0 && e.given_back && e.screen.last().unwrap().contains("→"), "{e:?}");
}

#[test]
fn the_views_key_shows_the_log_and_the_arrows_do_nothing() {
    let w = world("keys");
    let mut s = w.rack("app", &["build"]).slow(40).start();
    s.sees("l log").types("l").sees("   warning: unused variable `x`").sees("l hide log");
    s.types("l").sees("l log").types("\x1b[A").types("\x1b[A").waits(300);
    let screen = s.screen();
    assert!(screen.iter().any(|r| r.starts_with("›◐ build")) && screen.last().unwrap() == " Ctrl-C cancel · l log", "{screen:?}");
    assert!(!screen.iter().any(|r| r.contains("unused variable")), "{screen:?}");
    assert_eq!(s.end().code, 0);
}

#[test]
fn a_crash_gives_the_terminal_back_and_is_reported_whole() {
    let e = world("crash").rack("app", &["build"]).build("panics").run();
    assert!(e.code == 101 && e.given_back, "{e:?}");
    assert!(e.screen.iter().any(|r| r == "a defect in rack") && !e.screen.iter().any(|r| r.contains("Ctrl-C cancel")), "{:?}", e.screen);
}
