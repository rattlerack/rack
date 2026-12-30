//! rack's tests of fetching and the archive cache over HTTPS, against a local origin.

use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::PathBuf;
use std::process::Command;
use std::sync::atomic::{AtomicI64, Ordering};
use std::sync::{Arc, Mutex, mpsc};
use std::time::{Duration, Instant};

use rack_failure::{Code, Error};
use rack_registrytest::Home;
use rack_registrytest::https::{Certificates, Request, Responder, Server};
use rack_transport::{Cancel, Cas, Hosts, Policy, Transport, fetch_bytes, sha256_hex};

fn archive() -> Vec<u8> {
    "rattle archive bytes ".repeat(1000).into_bytes()
}

/// A local HTTPS origin answering through `h`.
fn serve(h: impl Fn(&Request, &mut Responder) + Send + Sync + 'static) -> Server {
    Server::start(Arc::new(Certificates::new(&["127.0.0.1"])), Arc::new(h))
}

fn policy(s: &Server) -> Policy {
    Policy {
        hosts: Hosts::Named(vec!["127.0.0.1".into()]),
        connect: Duration::from_secs(5),
        deadline: Duration::from_secs(20),
        delays: vec![Duration::from_millis(10), Duration::from_millis(20)],
        max_retry_after: Duration::from_millis(50),
        transport: Some(Transport { roots: s.certs.roots.clone(), dial: None }),
    }
}

fn new_cas(home: &Home) -> Cas {
    Cas::new(home.path().join("cas"))
}

/// Checks that nothing temporary is left in the cache's entries.
fn no_temp(c: &Cas) {
    if let Ok(entries) = fs::read_dir(c.entries()) {
        for e in entries {
            let name = e.unwrap().file_name().to_string_lossy().into_owned();
            assert!(!name.starts_with(rack_project::TEMP_PREFIX), "temporary file {name} left in the cache");
        }
    }
}

fn no_entry(c: &Cas, digest: &str) {
    assert!(fs::symlink_metadata(c.path(digest)).is_err(), "the cache holds {digest}");
    no_temp(c);
}

fn want_code<T: std::fmt::Debug>(name: &str, r: Result<T, Error>, code: Code) {
    match r {
        Ok(v) => panic!("{name}: succeeded with {v:?}, want {code}"),
        Err(e) => assert_eq!(e.code, code, "{name}: {e}"),
    }
}

#[test]
fn fetch_caches_only_verified_bytes() {
    let s = serve(|_, w| w.write(&archive()));
    let home = Home::new("fetch-verified");
    let c = new_cas(&home);
    let data = archive();
    let digest = sha256_hex(&data);
    let path = c.fetch(&Cancel::new(), &policy(&s), &format!("{}/a.tar.gz", s.url()), &digest, data.len() as u64).unwrap();
    assert_eq!(fs::read(&path).unwrap(), data, "cached bytes differ");
    assert_eq!(fs::metadata(&path).unwrap().permissions().mode() & 0o777, 0o444, "entry mode");
    no_temp(&c);
    // A second fetch takes the cached entry, rechecked, and asks nothing.
    c.fetch(&Cancel::new(), &policy(&s), &format!("{}/a.tar.gz", s.url()), &digest, data.len() as u64).unwrap();
    assert_eq!(s.hits(), 1, "requests");
}

#[test]
fn fetch_refuses_wrong_digest_or_size() {
    let s = serve(|r, w| {
        if r.path == "/no-length" {
            w.header("Content-Type", "application/octet-stream");
            w.flush(); // no Content-Length: the body is streamed
        }
        w.write(&archive());
    });
    let home = Home::new("fetch-wrong");
    let c = new_cas(&home);
    let data = archive();
    let right = sha256_hex(&data);
    let wrong = sha256_hex(b"other");
    let n = data.len() as u64;
    let p = policy(&s);
    let cancel = Cancel::new();
    want_code("wrong digest", c.fetch(&cancel, &p, &format!("{}/a", s.url()), &wrong, n), Code::Integrity);
    no_entry(&c, &wrong);
    want_code("announced size differs", c.fetch(&cancel, &p, &format!("{}/a", s.url()), &right, n - 1), Code::Integrity);
    want_code("more bytes than recorded", c.fetch(&cancel, &p, &format!("{}/no-length", s.url()), &right, n - 1), Code::Integrity);
    want_code("fewer bytes than recorded", c.fetch(&cancel, &p, &format!("{}/no-length", s.url()), &right, n + 1), Code::Integrity);
    no_entry(&c, &right);
    // Integrity failures are never retried.
    assert_eq!(s.hits(), 4, "an integrity failure must not be retried");
}

#[test]
fn fetch_cancelled_leaves_no_state() {
    let (sent_tx, sent_rx) = mpsc::channel::<()>();
    let (release_tx, release_rx) = mpsc::channel::<()>();
    let sent_tx = Mutex::new(sent_tx);
    let release_rx = Mutex::new(release_rx);
    let s = serve(move |_, w| {
        let data = archive();
        w.header("Content-Length", &data.len().to_string());
        w.write(&data[..data.len() / 2]);
        w.flush();
        sent_tx.lock().unwrap().send(()).unwrap();
        let _ = release_rx.lock().unwrap().recv_timeout(Duration::from_secs(30));
    });
    let home = Home::new("fetch-cancel");
    let c = new_cas(&home);
    let data = archive();
    let digest = sha256_hex(&data);
    let cancel = Cancel::new();
    let canceller = cancel.clone();
    let t = std::thread::spawn(move || {
        sent_rx.recv().unwrap();
        std::thread::sleep(Duration::from_millis(50));
        canceller.cancel();
    });
    // The cancel ends the transfer itself, long before the policy's 20 s deadline would.
    let start = Instant::now();
    let err = c.fetch(&cancel, &policy(&s), &format!("{}/a", s.url()), &digest, data.len() as u64).expect_err("a cancelled fetch");
    assert_eq!(err.code, Code::Network, "cancelled: {err}");
    assert!(err.to_string().contains("context canceled"), "cancelled: {err}");
    assert!(start.elapsed() < Duration::from_secs(5), "the cancelled fetch ran {:?}: the cancel did not end it", start.elapsed());
    drop(release_tx);
    t.join().unwrap();
    no_entry(&c, &digest);
}

#[test]
fn fetch_recovers_from_interrupted_and_corrupt_state() {
    let s = serve(|_, w| w.write(&archive()));
    let home = Home::new("fetch-recover");
    let c = new_cas(&home);
    let data = archive();
    let digest = sha256_hex(&data);
    c.prepare().unwrap();
    // What a killed fetch left: a partial temporary file.
    fs::write(c.entries().join(format!("{}{digest}-123", rack_project::TEMP_PREFIX)), &data[..10]).unwrap();
    // And a damaged entry: the right name, the wrong bytes.
    fs::write(c.path(&digest), "corrupt").unwrap();
    want_code("damaged entry", c.open(&digest, data.len() as u64), Code::Integrity);
    assert!(fs::symlink_metadata(c.path(&digest)).is_err(), "the damaged entry was kept");
    let path = c.fetch(&Cancel::new(), &policy(&s), &format!("{}/a", s.url()), &digest, data.len() as u64).unwrap();
    assert_eq!(fs::read(path).unwrap(), data, "refetched bytes differ");
    no_temp(&c);
}

#[test]
fn fetch_retries_transient_failures() {
    let fails = Arc::new(AtomicI64::new(2));
    let f = fails.clone();
    let s = serve(move |r, w| match r.path.as_str() {
        "/flaky" => {
            if f.fetch_sub(1, Ordering::SeqCst) > 0 {
                w.header("Retry-After", "3600");
                w.status(503);
                return;
            }
            w.write(&archive());
        }
        "/down" => w.status(502),
        "/busy" => w.status(429),
        "/missing" => w.status(404),
        _ => {}
    });
    let p = policy(&s);
    let cancel = Cancel::new();
    let start = Instant::now();
    assert_eq!(fetch_bytes(&cancel, &p, &format!("{}/flaky", s.url()), 1 << 20).expect("flaky origin"), archive());
    // Retry-After asked for an hour; the policy caps it.
    assert!(start.elapsed() < Duration::from_secs(5), "retries took {:?}: Retry-After was not capped", start.elapsed());
    for path in ["/down", "/busy"] {
        let before = s.hits();
        want_code(path, fetch_bytes(&cancel, &p, &format!("{}{path}", s.url()), 1 << 20), Code::Network);
        assert_eq!(s.hits() - before, 3, "{path}: attempts, want 3 (two retries)");
    }
    let before = s.hits();
    want_code("404", fetch_bytes(&cancel, &p, &format!("{}/missing", s.url()), 1 << 20), Code::Network);
    assert_eq!(s.hits() - before, 1, "404: attempts");
}

#[test]
fn fetch_follows_only_safe_redirects() {
    let base = Arc::new(Mutex::new(String::new()));
    let b = base.clone();
    let s = serve(move |r, w| {
        let path = r.path.as_str();
        match path {
            "/final" => w.write(&archive()),
            "/two" => w.redirect("/one", 302),
            "/one" => w.redirect("/final", 302),
            "/to-http" => {
                let to = b.lock().unwrap().replacen("https://", "http://", 1) + "/final";
                w.redirect(&to, 302)
            }
            "/to-other-host" => w.redirect("https://evil.example/final", 302),
            _ if path.starts_with("/loop") => w.redirect(&format!("{path}x"), 302),
            _ => {}
        }
    });
    *base.lock().unwrap() = s.url();
    let p = policy(&s);
    let cancel = Cancel::new();
    assert_eq!(fetch_bytes(&cancel, &p, &format!("{}/two", s.url()), 1 << 20).expect("two redirects"), archive());
    for path in ["/to-http", "/to-other-host", "/loop"] {
        want_code(path, fetch_bytes(&cancel, &p, &format!("{}{path}", s.url()), 1 << 20), Code::Network);
    }
}

#[test]
fn fetch_refuses_unsafe_urls() {
    let s = serve(|_, w| w.write(&archive()));
    let p = policy(&s);
    let hostport = s.url().trim_start_matches("https://").to_string();
    for u in [
        format!("http://{hostport}/a"),
        "https://evil.example/a".into(),
        format!("https://user:pw@{hostport}/a"),
        "ftp://127.0.0.1/a".into(),
        format!("{}/a#frag", s.url()),
    ] {
        want_code(&u, fetch_bytes(&Cancel::new(), &p, &u, 1 << 20), Code::Network);
    }
    assert_eq!(s.hits(), 0, "requests reached the server");
}

#[test]
fn fetch_bytes_enforces_limit() {
    let s = serve(|_, w| w.write(&archive()));
    want_code("over the limit", fetch_bytes(&Cancel::new(), &policy(&s), &format!("{}/a", s.url()), archive().len() as u64 - 1), Code::Integrity);
}

#[test]
fn fetch_refuses_past_cache_cap() {
    let s = serve(|_, w| w.write(&archive()));
    let home = Home::new("fetch-cap");
    let mut c = new_cas(&home);
    let data = archive();
    c.cap = data.len() as u64 - 1;
    let err = c.fetch(&Cancel::new(), &policy(&s), &format!("{}/a", s.url()), &sha256_hex(&data), data.len() as u64).unwrap_err();
    assert_eq!(err.code, Code::CacheMiss, "past the cap: {err}");
    assert_eq!(err.code.exit_status(), 3);
    assert_eq!(s.hits(), 0, "the fetch started before the cap was checked");
}

/// Fetches one archive into a cache when the test binary is started by
/// two_processes_fetch_one_archive.
#[test]
fn helper_process() {
    if std::env::var("RACK_TEST_HELPER").as_deref() != Ok("fetch") {
        return; // run by two_processes_fetch_one_archive
    }
    let env = |k: &str| std::env::var(k).unwrap();
    let ca = fs::read(env("RACK_TEST_CA")).unwrap_or_else(|_| std::process::exit(2));
    let p = Policy {
        hosts: Hosts::Named(vec!["127.0.0.1".into()]),
        connect: Duration::from_secs(5),
        deadline: Duration::from_secs(60),
        delays: vec![Duration::from_millis(10)],
        max_retry_after: Duration::from_secs(60),
        transport: Some(Transport { roots: Certificates::roots_of(&ca), dial: None }),
    };
    let c = Cas::new(PathBuf::from(env("RACK_TEST_CAS")));
    if let Err(e) = c.fetch(&Cancel::new(), &p, &env("RACK_TEST_URL"), &env("RACK_TEST_DIGEST"), env("RACK_TEST_SIZE").parse().unwrap()) {
        eprintln!("{e}");
        std::process::exit(3);
    }
    std::process::exit(0);
}

// T05: two processes installing the same archive at once leave one complete, verified entry,
// fetched once, and nothing temporary.
#[test]
fn two_processes_fetch_one_archive() {
    let s = serve(|_, w| {
        let data = archive();
        w.header("Content-Length", &data.len().to_string());
        w.write(&data[..data.len() / 2]);
        w.flush();
        std::thread::sleep(Duration::from_millis(300)); // both processes are now under way
        w.write(&data[data.len() / 2..]);
    });
    let home = Home::new("fetch-race");
    let ca = home.path().join("ca.der");
    fs::write(&ca, &s.certs.ca_der).unwrap();
    let c = new_cas(&home);
    let data = archive();
    let digest = sha256_hex(&data);
    let exe = std::env::current_exe().unwrap();
    let procs: Vec<_> = (0..2)
        .map(|_| {
            Command::new(&exe)
                .args(["--exact", "helper_process", "--nocapture", "--test-threads=1"])
                .env("RACK_TEST_HELPER", "fetch")
                .env("RACK_TEST_CA", &ca)
                .env("RACK_TEST_CAS", &c.dir)
                .env("RACK_TEST_URL", format!("{}/a.tar.gz", s.url()))
                .env("RACK_TEST_DIGEST", &digest)
                .env("RACK_TEST_SIZE", data.len().to_string())
                .spawn()
                .unwrap()
        })
        .collect();
    for mut p in procs {
        let status = p.wait().unwrap();
        assert!(status.success(), "helper {}: {status}", p.id());
    }
    assert_eq!(s.hits(), 1, "downloads, want 1: the second process must wait and take the entry");
    c.open(&digest, data.len() as u64).unwrap();
    no_temp(&c);
}
