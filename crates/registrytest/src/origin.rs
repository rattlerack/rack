//! The fixture origin: it serves bytes by host and path, for the registry's
//! catalogs and its release registry alike.

use std::collections::BTreeMap;
use std::net::SocketAddr;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use rack_schema::{PlatformFile, ToolchainRecord};
use rack_transport::{Policy, archive_policy, catalog_policy};

use crate::https::{Certificates, Request, Responder, Server};

/// The registry's host.
pub const REGISTRY_HOST: &str = "registry.rattlerack.test";

/// The host of the toolchains it lists, which the same server answers for.
pub const TOOLCHAIN_HOST: &str = "toolchains.rattlerack.test";

#[derive(Default)]
struct Files {
    bodies: BTreeMap<String, Arc<[u8]>>,
    cut: BTreeMap<String, usize>,
    paced: BTreeMap<String, Duration>,
    /// Where a request is sent on to.
    moved: BTreeMap<String, String>,
    /// The toolchains' archives, by digest.
    toolchains: BTreeMap<String, Arc<[u8]>>,
    hits: BTreeMap<String, u64>,
}

/// The fixture origin. It stops when dropped.
pub struct Origin {
    pub server: Server,
    files: Arc<Mutex<Files>>,
}

/// A URL's host and escaped path, by which the origin keeps its files.
fn key(raw: &str) -> String {
    let u = rack_schema::gourl::parse(raw).unwrap_or_else(|e| panic!("fixture URL {raw:?}: {e}"));
    format!("{}{}", u.hostname(), u.escaped_path())
}

impl Origin {
    /// Starts the origin on a free port of the loopback, which the transport of [`Origin::policies`]
    /// dials.
    pub fn new() -> Origin {
        Origin::at("127.0.0.1:0".parse().expect("an address")).expect("a loopback port")
    }

    /// Starts the origin at `addr`: at the loopback's port 443, with [`REGISTRY_HOST`] and [`TOOLCHAIN_HOST`] mapped to the
    /// loopback, a rack that trusts its authority reaches it as it reaches a public registry.
    pub fn at(addr: SocketAddr) -> std::io::Result<Origin> {
        let certs = Arc::new(Certificates::new(&[&[REGISTRY_HOST, TOOLCHAIN_HOST], rack_schema::DOWNLOAD_HOSTS].concat()));
        let files = Arc::new(Mutex::new(Files::default()));
        let shared = files.clone();
        let server = Server::start_at(addr, certs, Arc::new(move |req: &Request, w: &mut Responder| serve(&shared, req, w)))?;
        Ok(Origin { server, files })
    }

    /// Serves `body` at the URL.
    pub fn put(&self, raw: &str, body: Vec<u8>) {
        self.put_shared(raw, body.into());
    }

    fn put_shared(&self, raw: &str, body: Arc<[u8]>) {
        let mut f = self.files.lock().unwrap();
        f.bodies.insert(key(raw), body);
        f.cut.remove(&key(raw));
    }

    /// Serves a toolchain's archive where the catalog's `record` says, and at its address on GitHub, which sends
    /// a client on to the address where the bytes are ([`download_url`](crate::download_url)). A real one is near 1 GB: it is held once.
    pub fn put_toolchain(&self, record: &ToolchainRecord, archive: Vec<u8>) {
        let archive: Arc<[u8]> = archive.into();
        self.put_shared(&record.archive.url, archive.clone());
        self.files.lock().unwrap().toolchains.insert(record.archive.sha256.clone(), archive.clone());
        self.put_file_shared(&crate::linux_file(record), archive);
    }

    /// The archives of the toolchains it serves, by digest.
    pub fn toolchains(&self) -> BTreeMap<String, Arc<[u8]>> {
        self.files.lock().unwrap().toolchains.clone()
    }

    /// Serves a platform's file as GitHub does.
    pub fn put_file(&self, file: &PlatformFile, archive: Vec<u8>) {
        self.put_file_shared(file, archive.into());
    }

    fn put_file_shared(&self, file: &PlatformFile, archive: Arc<[u8]>) {
        let to = crate::download_url(&file.archive.sha256);
        self.put_shared(&to, archive);
        self.redirect(&file.archive.url, &to);
    }

    /// Serves nothing at the URL any more.
    pub fn remove(&self, raw: &str) {
        self.files.lock().unwrap().bodies.remove(&key(raw));
    }

    /// Sends whoever asks for the URL on to another.
    pub fn redirect(&self, raw: &str, to: &str) {
        self.files.lock().unwrap().moved.insert(key(raw), to.into());
    }

    /// Makes the URL's next responses announce the whole body and stop after `n` bytes, closing
    /// the connection: an interrupted download.
    pub fn cut(&self, raw: &str, n: usize) {
        self.files.lock().unwrap().cut.insert(key(raw), n);
    }

    /// Serves the URL a piece of 64 KiB at a time, each after `wait`: a slow network.
    pub fn pace(&self, raw: &str, wait: Duration) {
        self.files.lock().unwrap().paced.insert(key(raw), wait);
    }

    /// How often the URL was requested.
    pub fn hits(&self, raw: &str) -> u64 {
        self.files.lock().unwrap().hits.get(&key(raw)).copied().unwrap_or(0)
    }

    /// The policies of a client of the origin for its catalog, its cans, its toolchains and the addresses that the
    /// catalog gives of these, with short retry delays.
    pub fn policies(&self) -> (Policy, Policy, Policy, Policy) {
        let mut catalog = catalog_policy(&[REGISTRY_HOST]);
        let mut archive = archive_policy(&[REGISTRY_HOST]);
        let mut toolchain = archive_policy(rack_schema::DOWNLOAD_HOSTS);
        let mut recorded = archive_policy(&[TOOLCHAIN_HOST]);
        for p in [&mut catalog, &mut archive, &mut toolchain, &mut recorded] {
            p.transport = Some(self.server.transport());
            p.delays = vec![Duration::from_millis(10), Duration::from_millis(20)];
            p.deadline = Duration::from_secs(60);
        }
        (catalog, archive, toolchain, recorded)
    }
}

impl Default for Origin {
    fn default() -> Origin {
        Origin::new()
    }
}

fn serve(files: &Mutex<Files>, req: &Request, w: &mut Responder) {
    let k = format!("{}{}", req.host, req.path);
    let (body, cut, paced) = {
        let mut f = files.lock().unwrap();
        *f.hits.entry(k.clone()).or_default() += 1;
        if let Some(to) = f.moved.get(&k) {
            return w.redirect(to, 302);
        }
        (f.bodies.get(&k).cloned(), f.cut.get(&k).copied(), f.paced.get(&k).copied())
    };
    let Some(body) = body else {
        w.status(404);
        w.write(b"404 page not found\n");
        return;
    };
    w.header("Content-Length", &body.len().to_string());
    match cut {
        None => match paced {
            None => w.write(&body),
            Some(wait) => body.chunks(64 << 10).for_each(|piece| {
                std::thread::sleep(wait);
                w.write(piece);
                w.flush();
            }),
        },
        Some(n) => {
            w.write(&body[..n.min(body.len())]);
            w.abort();
        }
    }
}
