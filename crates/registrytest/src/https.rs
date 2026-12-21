//! A local HTTPS origin for tests: a fixture certificate authority, a server certificate it
//! signed, and an HTTP/1.1 server that answers each request through a handler, one request per
//! connection.
//!
//! The request reading is adapted from QuickRust's test server (`src/net.rs`, `testserver`,
//! github.com/machinefabric/quickrust at 651ee2f, Apache-2.0); NOTICE records the copy.

use std::collections::BTreeMap;
use std::io::{self, BufRead, BufReader, Read, Write};
use std::net::{Shutdown, SocketAddr, TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::Arc;
use std::thread::JoinHandle;

use rcgen::{BasicConstraints, CertificateParams, DnType, ExtendedKeyUsagePurpose, IsCa, KeyPair, KeyUsagePurpose};
use rustls::pki_types::{CertificateDer, PrivateKeyDer, PrivatePkcs8KeyDer};

/// A fixture certificate authority and a server certificate it signed.
pub struct Certificates {
    /// The authority's certificate, DER.
    pub ca_der: Vec<u8>,
    /// The roots a client of the origin trusts: the authority alone.
    pub roots: Arc<rustls::RootCertStore>,
    server: Arc<rustls::ServerConfig>,
}

impl Certificates {
    /// A fresh authority and a server certificate for `names`: host names, or IP addresses.
    pub fn new<S: AsRef<str>>(names: &[S]) -> Certificates {
        let ca_key = KeyPair::generate().expect("a fixture key");
        let mut ca_params = CertificateParams::new(Vec::<String>::new()).expect("fixture authority parameters");
        ca_params.is_ca = IsCa::Ca(BasicConstraints::Unconstrained);
        ca_params.distinguished_name.push(DnType::CommonName, "rack fixture authority");
        ca_params.key_usages = vec![KeyUsagePurpose::KeyCertSign];
        let ca = ca_params.self_signed(&ca_key).expect("the fixture authority");
        let key = KeyPair::generate().expect("a fixture key");
        let mut params = CertificateParams::new(names.iter().map(|n| n.as_ref().to_string()).collect::<Vec<_>>()).expect("fixture server parameters");
        params.distinguished_name.push(DnType::CommonName, names[0].as_ref());
        params.key_usages = vec![KeyUsagePurpose::DigitalSignature];
        params.extended_key_usages = vec![ExtendedKeyUsagePurpose::ServerAuth];
        let leaf = params.signed_by(&key, &ca, &ca_key).expect("the fixture server certificate");
        let ca_der = ca.der().to_vec();
        let mut roots = rustls::RootCertStore::empty();
        roots.add(CertificateDer::from(ca_der.clone())).expect("the fixture authority is a root");
        #[allow(deprecated)]
        let provider = Arc::new(rustls::crypto::ring::default_provider());
        let server = rustls::ServerConfig::builder_with_provider(provider)
            .with_safe_default_protocol_versions()
            .expect("TLS versions")
            .with_no_client_auth()
            .with_single_cert(vec![leaf.der().clone()], PrivateKeyDer::Pkcs8(PrivatePkcs8KeyDer::from(key.serialize_der())))
            .expect("the fixture server certificate is usable");
        Certificates { ca_der, roots: Arc::new(roots), server: Arc::new(server) }
    }

    /// The authority's certificate as PEM, as SSL_CERT_FILE names it to a rack that trusts it.
    pub fn ca_pem(&self) -> String {
        let lines: Vec<String> = rack_schema::base64::encode(&self.ca_der).as_bytes().chunks(64).map(|l| String::from_utf8_lossy(l).into_owned()).collect();
        format!("-----BEGIN CERTIFICATE-----\n{}\n-----END CERTIFICATE-----\n", lines.join("\n"))
    }

    /// Roots that trust the authority whose DER certificate is `der`, as a helper process reads
    /// them from a file.
    pub fn roots_of(der: &[u8]) -> Arc<rustls::RootCertStore> {
        let mut roots = rustls::RootCertStore::empty();
        roots.add(CertificateDer::from(der.to_vec())).expect("a fixture authority");
        Arc::new(roots)
    }
}

/// A request the server read.
#[derive(Clone, Debug)]
pub struct Request {
    pub method: String,
    /// The request target's path, as sent, without its query.
    pub path: String,
    /// The Host header's name, without its port.
    pub host: String,
    /// Headers by lower-case name.
    pub headers: BTreeMap<String, String>,
}

/// Answers one request. Headers go out at the first write that needs them; with no
/// Content-Length, a body flushed before the handler returns is sent chunked, and one that is
/// not is sent with its length.
pub struct Responder<'a> {
    out: &'a mut dyn Write,
    status: u16,
    headers: Vec<(String, String)>,
    sent_head: bool,
    chunked: bool,
    buffered: Vec<u8>,
    aborted: bool,
}

fn reason(code: u16) -> &'static str {
    match code {
        200 => "OK",
        301 => "Moved Permanently",
        302 => "Found",
        404 => "Not Found",
        408 => "Request Timeout",
        429 => "Too Many Requests",
        500 => "Internal Server Error",
        502 => "Bad Gateway",
        503 => "Service Unavailable",
        _ => "Status",
    }
}

impl Responder<'_> {
    /// Sets the status, before anything is written.
    pub fn status(&mut self, code: u16) {
        assert!(!self.sent_head, "the status is set before the body");
        self.status = code;
    }

    /// Adds a header, before anything is written.
    pub fn header(&mut self, name: &str, value: &str) {
        assert!(!self.sent_head, "headers are set before the body");
        self.headers.push((name.to_string(), value.to_string()));
    }

    fn has_length(&self) -> bool {
        self.headers.iter().any(|(k, _)| k.eq_ignore_ascii_case("Content-Length"))
    }

    fn head(&mut self, length: Option<usize>) -> io::Result<()> {
        let mut h = format!("HTTP/1.1 {} {}\r\nConnection: close\r\n", self.status, reason(self.status));
        for (k, v) in &self.headers {
            h.push_str(&format!("{k}: {v}\r\n"));
        }
        if let Some(n) = length {
            h.push_str(&format!("Content-Length: {n}\r\n"));
        } else if self.chunked {
            h.push_str("Transfer-Encoding: chunked\r\n");
        }
        h.push_str("\r\n");
        self.sent_head = true;
        self.out.write_all(h.as_bytes())
    }

    /// Writes body bytes.
    pub fn write(&mut self, data: &[u8]) {
        if self.aborted {
            return;
        }
        let r = if self.sent_head {
            self.send(data)
        } else if self.has_length() {
            self.head(None).and_then(|()| self.send(data))
        } else {
            self.buffered.extend_from_slice(data);
            Ok(())
        };
        if r.is_err() {
            self.aborted = true;
        }
    }

    fn send(&mut self, data: &[u8]) -> io::Result<()> {
        if self.chunked {
            if data.is_empty() {
                return Ok(());
            }
            write!(self.out, "{:x}\r\n", data.len())?;
            self.out.write_all(data)?;
            self.out.write_all(b"\r\n")
        } else {
            self.out.write_all(data)
        }
    }

    /// Sends what is written so far: the head, and the body so far, chunked when no length was
    /// set.
    pub fn flush(&mut self) {
        if self.aborted {
            return;
        }
        let r = (|| {
            if !self.sent_head {
                self.chunked = !self.has_length();
                self.head(None)?;
                let pending = std::mem::take(&mut self.buffered);
                self.send(&pending)?;
            }
            self.out.flush()
        })();
        if r.is_err() {
            self.aborted = true;
        }
    }

    /// Redirects to `location` with `code`, as Go's http.Redirect does.
    pub fn redirect(&mut self, location: &str, code: u16) {
        self.status(code);
        self.header("Location", location);
        self.write(format!("<a href=\"{location}\">{}</a>.\n\n", reason(code)).as_bytes());
    }

    /// Ends the connection now, without finishing the response.
    pub fn abort(&mut self) {
        let _ = self.out.flush();
        self.aborted = true;
    }

    fn finish(&mut self) -> io::Result<()> {
        if self.aborted {
            return Ok(());
        }
        if !self.sent_head {
            let body = std::mem::take(&mut self.buffered);
            self.head(Some(body.len()))?;
            self.out.write_all(&body)?;
        } else if self.chunked {
            self.out.write_all(b"0\r\n\r\n")?;
        }
        self.out.flush()
    }
}

/// What answers each request.
pub type Handler = Arc<dyn Fn(&Request, &mut Responder) + Send + Sync>;

/// An origin, running unless stopped. It stops when dropped.
pub struct Server {
    pub addr: SocketAddr,
    pub certs: Arc<Certificates>,
    handler: Handler,
    hits: Arc<AtomicU64>,
    running: Option<(Arc<AtomicBool>, JoinHandle<()>)>,
}

impl Server {
    /// Starts an origin on a free port of the loopback with `certs`, answering through `handler`.
    pub fn start(certs: Arc<Certificates>, handler: Handler) -> Server {
        Server::start_at("127.0.0.1:0".parse().expect("an address"), certs, handler).expect("a loopback port")
    }

    /// Starts an origin at `addr`.
    pub fn start_at(addr: SocketAddr, certs: Arc<Certificates>, handler: Handler) -> io::Result<Server> {
        let mut server = Server { addr, certs, handler, hits: Arc::new(AtomicU64::new(0)), running: None };
        server.resume()?;
        Ok(server)
    }

    /// Starts a stopped origin again, at its address.
    pub fn resume(&mut self) -> io::Result<()> {
        if self.running.is_some() {
            return Ok(());
        }
        let listener = TcpListener::bind(self.addr)?;
        self.addr = listener.local_addr()?;
        let stop = Arc::new(AtomicBool::new(false));
        let (config, handler, counter, stopping) = (self.certs.server.clone(), self.handler.clone(), self.hits.clone(), stop.clone());
        let accept = std::thread::spawn(move || {
            for stream in listener.incoming() {
                if stopping.load(Ordering::SeqCst) {
                    return;
                }
                let Ok(stream) = stream else { continue };
                let (config, handler, counter) = (config.clone(), handler.clone(), counter.clone());
                std::thread::spawn(move || serve(stream, config, &*handler, &counter));
            }
        });
        self.running = Some((stop, accept));
        Ok(())
    }

    /// Stops the origin: once this returns, nothing listens at its address.
    pub fn stop(&mut self) {
        if let Some((stop, accept)) = self.running.take() {
            stop.store(true, Ordering::SeqCst);
            // Wakes the accept loop so that it sees the stop and closes the listener.
            if TcpStream::connect(self.addr).is_ok() {
                let _ = accept.join();
            }
        }
    }

    /// The origin's base URL by address: `https://127.0.0.1:PORT`.
    pub fn url(&self) -> String {
        format!("https://{}", self.addr)
    }

    /// The requests answered so far.
    pub fn hits(&self) -> u64 {
        self.hits.load(Ordering::SeqCst)
    }

    /// A transport that trusts the origin's authority and connects every host to it.
    pub fn transport(&self) -> rack_transport::Transport {
        rack_transport::Transport { roots: self.certs.roots.clone(), dial: Some(self.addr) }
    }
}

impl Drop for Server {
    fn drop(&mut self) {
        self.stop();
    }
}

fn serve(stream: TcpStream, config: Arc<rustls::ServerConfig>, handler: &(dyn Fn(&Request, &mut Responder) + Send + Sync), hits: &AtomicU64) {
    let Ok(conn) = rustls::ServerConnection::new(config) else { return };
    let raw = stream.try_clone().ok();
    let mut tls = rustls::StreamOwned::new(conn, stream);
    let Some(req) = read_request(&mut tls) else { return };
    hits.fetch_add(1, Ordering::SeqCst);
    let mut r = Responder { out: &mut tls, status: 200, headers: Vec::new(), sent_head: false, chunked: false, buffered: Vec::new(), aborted: false };
    handler(&req, &mut r);
    let aborted = r.aborted;
    let _ = r.finish();
    if !aborted {
        tls.conn.send_close_notify();
        let _ = tls.flush();
    }
    if let Some(raw) = raw {
        let _ = raw.shutdown(Shutdown::Both);
    }
}

fn read_request(tls: &mut impl Read) -> Option<Request> {
    let mut reader = BufReader::new(tls);
    let mut line = String::new();
    if reader.read_line(&mut line).ok()? == 0 {
        return None;
    }
    let mut parts = line.split_whitespace();
    let method = parts.next()?.to_string();
    let target = parts.next()?.to_string();
    let mut headers = BTreeMap::new();
    loop {
        let mut h = String::new();
        if reader.read_line(&mut h).ok()? == 0 {
            return None;
        }
        let h = h.trim_end();
        if h.is_empty() {
            break;
        }
        if let Some((k, v)) = h.split_once(':') {
            headers.insert(k.trim().to_ascii_lowercase(), v.trim().to_string());
        }
    }
    let host = headers.get("host").cloned().unwrap_or_default();
    let host = if let Some(rest) = host.strip_prefix('[') {
        rest.split(']').next().unwrap_or_default().to_string()
    } else {
        match host.rsplit_once(':') {
            Some((name, port)) if port.bytes().all(|b| b.is_ascii_digit()) => name.to_string(),
            _ => host,
        }
    };
    let path = target.split('?').next().unwrap_or("/").to_string();
    Some(Request { method, path, host, headers })
}
