//! The daily check and the note: once a day, only where allowed, and only for a newer release.

use std::path::PathBuf;

use rack_registrytest::{Home, Origin, RELEASES, ReleaseLine, stand_in};
use rack_schema::Time;
use rack_transport::Cancel;

use crate::published_test::{source, version};
use crate::*;

const DAY: i64 = 86_400;
const ALLOWED: Setting = Setting { released: true, ci: false, off: false, looks: true };

fn state_in(home: &Home) -> PathBuf {
    home.path().join("cache/self-update.json")
}

#[test]
fn a_check_starts_at_most_once_a_day() {
    let (home, origin) = (Home::new("check-daily"), Origin::new());
    let (path, line, now) = (state_in(&home), source(&origin).line, Time::now());
    assert!(start_check(&path, &line, ALLOWED, now), "the first command starts one");
    assert!(!start_check(&path, &line, ALLOWED, now), "one was just started");
    assert!(!start_check(&path, &line, ALLOWED, now.add(DAY - 1)), "less than a day ago");
    assert!(start_check(&path, &line, ALLOWED, now.add(DAY)), "a day later");
    assert!(start_check(&path, &line, ALLOWED, now), "the clock was set back");
}

#[test]
fn no_check_starts_and_nothing_is_told_where_it_is_not_allowed() {
    let (home, origin) = (Home::new("check-allowed"), Origin::new());
    let (path, source, now) = (state_in(&home), source(&origin), Time::now());
    ReleaseLine::new().publish(&origin, "9.0.0", stand_in("9.0.0"));
    check(&path, &source, &Cancel::new(), now).unwrap();
    let before = load(&path);
    let later = now.add(DAY);
    for (why, setting) in [
        ("a build from source", Setting { released: false, ..ALLOWED }),
        ("in CI", Setting { ci: true, ..ALLOWED }),
        ("turned off", Setting { off: true, ..ALLOWED }),
        ("a command that does not look", Setting { looks: false, ..ALLOWED }),
    ] {
        assert!(!start_check(&path, &source.line, setting, later), "{why}: a check starts");
        assert_eq!(note(&path, &source.line, setting, version("1.0.0"), later), None, "{why}: a release is told");
        assert_eq!(load(&path), before, "{why}: the state changes");
    }
    assert!(note(&path, &source.line, ALLOWED, version("1.0.0"), later).is_some() && start_check(&path, &source.line, ALLOWED, later));
}

#[test]
fn the_newest_release_a_check_records_is_told_once_a_day() {
    let (home, origin) = (Home::new("check-note"), Origin::new());
    let (path, source, now) = (state_in(&home), source(&origin), Time::now());
    ReleaseLine::new().publish(&origin, "9.0.0", stand_in("9.0.0"));
    assert_eq!(note(&path, &source.line, ALLOWED, version("1.0.0"), now), None, "nothing was found yet");
    let found = check(&path, &source.bounded(), &Cancel::new(), now).unwrap().unwrap();
    assert_eq!(found.version, version("9.0.0"));
    let state = load(&path);
    assert_eq!((state.latest.as_deref(), state.registry.as_str(), state.checked_at), (Some("9.0.0"), RELEASES, now.unix() as u64));

    for current in ["9.0.0", "9.0.1", "10.0.0"] {
        assert_eq!(note(&path, &source.line, ALLOWED, version(current), now), None, "rack {current} is as new");
    }
    let tell = |at: Time| note(&path, &source.line, ALLOWED, version("1.10.0"), at);
    assert_eq!(tell(now), Some(version("9.0.0")));
    assert_eq!(tell(now), None, "just told");
    assert_eq!(tell(now.add(DAY - 1)), None, "told less than a day ago");
    assert_eq!(tell(now.add(DAY)), Some(version("9.0.0")));
    // Found on another registry or channel, it is no news for this rack.
    let other = Line { channel: "release".into(), ..source.line.clone() };
    assert_eq!(note(&path, &other, ALLOWED, version("1.0.0"), now.add(3 * DAY)), None);
}

#[test]
fn a_check_that_fails_asks_once_and_keeps_what_was_found() {
    let (home, mut origin) = (Home::new("check-fails"), Origin::new());
    let (path, source, now) = (state_in(&home), source(&origin).bounded(), Time::now());
    ReleaseLine::new().publish(&origin, "9.0.0", stand_in("9.0.0"));
    check(&path, &source, &Cancel::new(), now).unwrap();
    // The manifest changed and its signature not.
    origin.put(&format!("{RELEASES}/rack/manifest"), ReleaseLine::manifest("9.9.9", &"a".repeat(64), 10));
    let before = origin.server.hits();
    let e = check(&path, &source, &Cancel::new(), now.add(DAY)).unwrap_err();
    assert_eq!(origin.server.hits(), before + 4, "each document is asked for once");
    let state = load(&path);
    assert_eq!((state.latest.as_deref(), state.failed), (Some("9.0.0"), Some(e.to_string())));
    origin.server.stop();
    assert!(check(&path, &source, &Cancel::new(), now.add(2 * DAY)).is_err());
    // On another line, what was found before is forgotten.
    let other = Source { line: Line { channel: "release".into(), ..source.line.clone() }, ..source };
    check(&path, &other, &Cancel::new(), now.add(3 * DAY)).unwrap_err();
    assert_eq!(load(&path).latest, None);
    std::fs::write(&path, "{ not json").unwrap();
    assert_eq!(load(&path), State::default(), "a file that is not a state is one with nothing found");
}
