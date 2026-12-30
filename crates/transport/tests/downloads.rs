//! What a project downloads, over HTTPS from a local origin: taken only with its digest, kept, checked again, and removed.

use std::fs;
use std::io::Write;
use std::os::unix::fs::PermissionsExt;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

use rack_failure::Code;
use rack_progress::Progress;
use rack_registrytest::Home;
use rack_registrytest::https::{Certificates, Request, Responder, Server};
use rack_transport::{Cancel, Download, Downloads, Hosts, InUse, Policy, sha256_hex};

struct Origin {
    server: Server,
    policy: Policy,
    fetched: Arc<AtomicUsize>,
}

/// An origin that has `data` at every path but /moved, which sends a client on to it by another host's name.
fn origin(data: Vec<u8>) -> Origin {
    let fetched = Arc::new(AtomicUsize::new(0));
    let count = fetched.clone();
    let answer = move |r: &Request, w: &mut Responder| {
        if r.path == "/moved" {
            w.header("Location", "https://mirror.example/words");
            w.status(302);
            return;
        }
        count.fetch_add(1, Ordering::SeqCst);
        w.header("Content-Length", &data.len().to_string());
        w.write(&data);
    };
    let server = Server::start(Arc::new(Certificates::new(&["maker.example", "mirror.example"])), Arc::new(answer));
    let policy = Policy { hosts: Hosts::Any, connect: Duration::from_secs(5), deadline: Duration::from_secs(20), delays: vec![], max_retry_after: Duration::ZERO, transport: Some(server.transport()) };
    Origin { server, policy, fetched }
}

impl Origin {
    fn get(&self, all: &Downloads, d: Download) -> rack_failure::Result<InUse> {
        all.get(&Cancel::new(), &self.policy, &Progress::default(), "words", d)
    }

    fn fetched(&self) -> usize {
        self.fetched.load(Ordering::SeqCst)
    }
}

/// What lies in the folder of the downloads, but for the locks.
fn left(home: &Home) -> Vec<String> {
    let mut names: Vec<String> = fs::read_dir(home.path().join("downloads")).unwrap().map(|e| e.unwrap().file_name().into_string().unwrap()).filter(|n| !n.ends_with(".lock")).collect();
    names.sort();
    names
}

fn tar_gz() -> Vec<u8> {
    let mut tar = tar::Builder::new(flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::fast()));
    let mut h = tar::Header::new_gnu();
    h.set_size(10);
    h.set_mode(0o755);
    tar.append_data(&mut h, "cc/bin/gcc", &b"#!/bin/sh\n"[..]).unwrap();
    tar.into_inner().unwrap().finish().unwrap()
}

// Another digest than the project names: nothing is unpacked, and nothing is left.
#[test]
fn a_download_with_another_digest_is_refused_before_it_is_unpacked() {
    let (o, home) = (origin(tar_gz()), Home::new("downloads-refused"));
    let all = Downloads::new(home.path().join("downloads"), Duration::from_secs(5));
    let e = o.get(&all, Download { url: "https://maker.example/cc.tar.gz", sha256: &"a".repeat(64), file: "cc.tar.gz", unpack: true }).unwrap_err();
    assert!(e.code == Code::Integrity && e.to_string().contains("nothing of it was unpacked or started"), "{e}");
    assert_eq!((left(&home), o.fetched()), (vec![], 1));
    drop(o.server);
}

// One that is there is used again, but only as it was unpacked, and is fetched anew where something changed it.
#[test]
fn a_download_is_kept_and_checked_again() {
    let (data, home) = (tar_gz(), Home::new("downloads-kept"));
    let digest = sha256_hex(&data);
    let o = origin(data);
    let all = Downloads::new(home.path().join("downloads"), Duration::from_secs(5));
    let d = Download { url: "https://maker.example/cc.tar.gz", sha256: &digest, file: "cc.tar.gz", unpack: true };
    assert!(all.at_hand(d).unwrap().is_none());
    let there = o.get(&all, d).unwrap();
    assert_eq!(there.folder, all.folder(d));
    let gcc = there.folder.join("cc/bin/gcc");
    assert_eq!(fs::metadata(&gcc).unwrap().permissions().mode() & 0o777, 0o555);
    assert_eq!(fs::metadata(there.folder.join("cc")).unwrap().permissions().mode() & 0o777, 0o555);
    drop((there, o.get(&all, d).unwrap()));
    assert_eq!(o.fetched(), 1);
    let change = |what: &dyn Fn()| {
        fs::set_permissions(gcc.parent().unwrap(), fs::Permissions::from_mode(0o755)).unwrap();
        what();
        assert!(all.at_hand(d).unwrap().is_none(), "it is taken though it was changed");
        let before = o.fetched();
        o.get(&all, d).unwrap();
        assert_eq!((o.fetched(), fs::read_to_string(&gcc).unwrap().as_str()), (before + 1, "#!/bin/sh\n"));
    };
    change(&|| {
        fs::remove_file(&gcc).unwrap();
        fs::File::create(&gcc).unwrap().write_all(b"#!/bin/no\n").unwrap();
        fs::set_permissions(&gcc, fs::Permissions::from_mode(0o555)).unwrap();
    });
    change(&|| fs::set_permissions(&gcc, fs::Permissions::from_mode(0o444)).unwrap());
    change(&|| fs::write(gcc.with_file_name("more"), "").unwrap());
    change(&|| fs::remove_file(&gcc).unwrap());
    // A prune leaves what is in use.
    let there = all.at_hand(d).unwrap().unwrap();
    assert_eq!(all.prune().unwrap(), (0, 10));
    drop(there);
    assert_eq!((all.prune().unwrap(), left(&home)), ((10, 0), vec![]));
}

// A single file is kept by its name, wherever its address sends rack on to.
#[test]
fn a_file_is_fetched_from_any_host_by_its_digest() {
    let (data, home) = (b"one two\n".to_vec(), Home::new("downloads-file"));
    let digest = sha256_hex(&data);
    let o = origin(data);
    let all = Downloads::new(home.path().join("downloads"), Duration::from_secs(5));
    let there = o.get(&all, Download { url: "https://maker.example/moved", sha256: &digest, file: "words.txt", unpack: false }).unwrap();
    assert_eq!(fs::read_to_string(there.folder.join("words.txt")).unwrap(), "one two\n");
    let e = o.get(&all, Download { url: "http://maker.example/words", sha256: &"b".repeat(64), file: "words.txt", unpack: false }).unwrap_err();
    assert_eq!(e.code, Code::Network);
}
