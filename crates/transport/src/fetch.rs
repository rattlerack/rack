//! Fetches over HTTPS under a policy (specification section 8.6): approved hosts only, the
//! request's and every redirect's; bounded connection and whole-fetch times; transient failures
//! retried at most twice, honouring a capped Retry-After; anything else fails at once.

use std::io::{self, Read, Write};
use std::net::{Shutdown, SocketAddr, TcpStream};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, OnceLock, Weak};
use std::time::{Duration, Instant};

use rack_failure::{Code, Error, Result};

/// How a fetch talks to its origin.
#[derive(Clone, Debug)]
pub struct Policy {
    /// The hosts a fetch may reach, by exact name, the request's and every redirect's: the
    /// registry origin for catalogs, and the release registry for archives.
    pub hosts: Vec<String>,
    /// Bounds the connection and TLS handshake.
    pub connect: Duration,
    /// Bounds the whole fetch, every attempt included.
    pub deadline: Duration,
    /// The waits before each retry, at most two (1 s then 3 s).
    pub delays: Vec<Duration>,
    /// Caps a server's Retry-After (60 s).
    pub max_retry_after: Duration,
    /// Carries the requests; `None` means connections to the URL's host trusting the system's
    /// roots. Tests give one that trusts their server.
    pub transport: Option<Transport>,
}

/// Where a fetch connects and whom it trusts, in place of the host's name and the system's
/// roots.
#[derive(Clone, Debug)]
pub struct Transport {
    /// The certificate authorities a server's certificate must chain to.
    pub roots: Arc<rustls::RootCertStore>,
    /// The address every connection is made to, whatever the URL's host; `None` resolves it.
    pub dial: Option<SocketAddr>,
}

/// The most redirects a fetch follows.
pub const MAX_REDIRECTS: usize = 5;

/// The policy for catalog documents: 10 s to connect, 60 s in all (section 8.6).
pub fn catalog_policy<S: AsRef<str>>(hosts: &[S]) -> Policy {
    Policy {
        hosts: hosts.iter().map(|h| h.as_ref().to_string()).collect(),
        connect: Duration::from_secs(10),
        deadline: Duration::from_secs(60),
        delays: vec![Duration::from_secs(1), Duration::from_secs(3)],
        max_retry_after: Duration::from_secs(60),
        transport: None,
    }
}

/// The policy for archives: 30 s to connect, 30 min in all.
pub fn archive_policy<S: AsRef<str>>(hosts: &[S]) -> Policy {
    Policy {
        hosts: hosts.iter().map(|h| h.as_ref().to_string()).collect(),
        connect: Duration::from_secs(30),
        deadline: Duration::from_secs(30 * 60),
        delays: vec![Duration::from_secs(1), Duration::from_secs(3)],
        max_retry_after: Duration::from_secs(60),
        transport: None,
    }
}

/// Cancels the fetches given it: cancelling ends their connections at once, and each fails with
/// NETWORK. A fetch given a token that was never cancelled runs to its deadline.
#[derive(Clone, Default)]
pub struct Cancel {
    inner: Arc<CancelInner>,
}

#[derive(Default)]
struct CancelInner {
    /// What the command runs now.
    running: Mutex<Option<Arc<dyn Running>>>,
    cancelled: AtomicBool,
    /// What took interrupts itself was passed one.
    interrupted: AtomicBool,
    /// The connections of the fetches under way.
    watches: Mutex<Vec<Weak<Watch>>>,
}

/// The connections one fetch made.
#[derive(Default)]
struct Watch {
    sockets: Mutex<Vec<TcpStream>>,
}

/// What a command runs that signals of the terminal must reach: a sandboxed program or build.
pub trait Running: Send + Sync {
    /// Passes an interrupt on, and says whether what runs takes interrupts itself, as a user's own
    /// program does.
    fn interrupt(&self) -> bool;
    /// Stops what runs where it is, or lets it go on. Its time limit does not run meanwhile.
    fn freeze(&self, frozen: bool);
}

/// Keeps what runs known to its [`Cancel`] until dropped.
pub struct Known<'a>(&'a Cancel);

impl Drop for Known<'_> {
    fn drop(&mut self) {
        *self.0.running() = None;
    }
}

impl Cancel {
    fn running(&self) -> std::sync::MutexGuard<'_, Option<Arc<dyn Running>>> {
        self.inner.running.lock().expect("what runs is never poisoned")
    }

    /// Has [`Cancel::interrupt`] and [`Cancel::freeze`] reach `r` until what this returns is dropped.
    #[must_use = "what runs is forgotten when this is dropped"]
    pub fn runs(&self, r: Arc<dyn Running>) -> Known<'_> {
        *self.running() = Some(r);
        Known(self)
    }

    /// Passes an interrupt to what runs, and says whether that takes interrupts itself: the command
    /// is then not to be cancelled.
    pub fn interrupt(&self) -> bool {
        let Some(r) = self.running().clone() else { return false };
        // Said first: what is interrupted may have ended before this returns.
        let before = self.inner.interrupted.swap(true, Ordering::SeqCst);
        let takes = r.interrupt();
        if !takes {
            self.inner.interrupted.store(before, Ordering::SeqCst);
        }
        takes
    }

    /// Whether an interrupt went to something that takes them itself.
    pub fn passed_interrupt(&self) -> bool {
        self.inner.interrupted.load(Ordering::SeqCst)
    }

    /// Stops what runs where it is, or lets it go on.
    pub fn freeze(&self, frozen: bool) {
        let r = self.running().clone();
        if let Some(r) = r {
            r.freeze(frozen);
        }
    }

    /// A token nothing has cancelled.
    pub fn new() -> Cancel {
        Cancel::default()
    }

    /// Cancels every fetch given this token, now and from now on.
    pub fn cancel(&self) {
        self.inner.cancelled.store(true, Ordering::SeqCst);
        let watches = self.inner.watches.lock().expect("the cancel token's lock is never poisoned");
        for w in watches.iter().filter_map(Weak::upgrade) {
            for s in w.sockets.lock().expect("a watch's lock is never poisoned").iter() {
                let _ = s.shutdown(Shutdown::Both);
            }
        }
    }

    /// Whether the token was cancelled.
    pub fn is_cancelled(&self) -> bool {
        self.inner.cancelled.load(Ordering::SeqCst)
    }

    fn watch(&self) -> Arc<Watch> {
        let w = Arc::new(Watch::default());
        let mut watches = self.inner.watches.lock().expect("the cancel token's lock is never poisoned");
        watches.retain(|w| w.strong_count() > 0);
        watches.push(Arc::downgrade(&w));
        w
    }

    fn add_socket(&self, w: &Watch, s: TcpStream) {
        // Registered first, checked after: a cancel in between still finds the socket.
        let shut = s.try_clone();
        w.sockets.lock().expect("a watch's lock is never poisoned").push(s);
        if self.is_cancelled()
            && let Ok(s) = shut {
                let _ = s.shutdown(Shutdown::Both);
            }
    }
}

/// One fetch's bounds: its token and its deadline.
pub(crate) struct Ctx<'a> {
    pub cancel: &'a Cancel,
    pub deadline: Instant,
    /// Asks caches on the way for the origin's current bytes: a document and its signature are
    /// replaced together, and a stale one beside a fresh one reads as a forgery.
    pub fresh: bool,
}

impl Ctx<'_> {
    /// Why the fetch must stop, if it must: Go's context errors, which rack's messages carry.
    pub fn err(&self) -> Option<&'static str> {
        if self.cancel.is_cancelled() {
            Some("context canceled")
        } else if Instant::now() >= self.deadline {
            Some("context deadline exceeded")
        } else {
            None
        }
    }

    fn remaining(&self) -> Duration {
        self.deadline.saturating_duration_since(Instant::now())
    }
}

/// A successful response's body and its announced length, if it announced one.
pub(crate) struct Response {
    pub body: Box<dyn Read + Send + Sync>,
    pub length: Option<u64>,
    /// The fetch's connections, which a cancel ends while the body is read.
    _watch: Arc<Watch>,
}

/// How an attempt failed.
enum Failed {
    /// For good: no attempt is made again.
    Fatal(Error),
    /// Worth another attempt, after the server's Retry-After if it gave one.
    Retry { err: Error, after: Duration },
}

impl Policy {
    fn allows(&self, host: &str) -> bool {
        self.hosts.iter().any(|h| h.eq_ignore_ascii_case(host))
    }

    /// Validates a URL rack is about to fetch: https, well formed, and on an allowed host.
    fn check_url(&self, raw: &str) -> Result<()> {
        let u = rack_schema::parse_https_url(raw).map_err(|e| Error::wrap(Code::Network, io::Error::other(e), format!("refusing to fetch {raw:?}")))?;
        if !self.allows(u.hostname()) {
            return Err(Error::new(Code::Network, format!("refusing to fetch from {}, which is not an approved host", u.hostname())).with("url", raw));
        }
        Ok(())
    }

    fn agent(&self, ctx: &Ctx, watch: Arc<Watch>) -> Result<ureq::Agent> {
        let roots = match &self.transport {
            Some(t) => t.roots.clone(),
            None => system_roots()?,
        };
        // ring, as QuickRust uses: rustls marks it deprecated for lacking post-quantum key
        // exchange, which only its aws-lc-rs provider (a C library rack does not build) offers.
        #[allow(deprecated)]
        let provider = Arc::new(rustls::crypto::ring::default_provider());
        let config = rustls::ClientConfig::builder_with_provider(provider)
            .with_safe_default_protocol_versions()
            .map_err(|e| Error::wrap(Code::Internal, e, "cannot configure TLS"))?
            .with_root_certificates(roots)
            .with_no_client_auth();
        let connector = Connector { config: Arc::new(config), cancel: ctx.cancel.clone(), watch, handshake: self.connect };
        let mut b = ureq::AgentBuilder::new()
            .tls_connector(Arc::new(connector))
            .timeout_connect(self.connect)
            .redirects(0)
            .max_idle_connections(0)
            .user_agent("rack");
        if let Some(addr) = self.transport.as_ref().and_then(|t| t.dial) {
            b = b.resolver(move |_: &str| Ok(vec![addr]));
        }
        Ok(b.build())
    }

    /// Fetches `raw` with the policy's retries: a network error, a timeout, 408, 429 and 5xx are
    /// retried, honouring Retry-After; anything else fails at once.
    pub(crate) fn get(&self, ctx: &Ctx, raw: &str) -> Result<Response> {
        self.check_url(raw)?;
        let watch = ctx.cancel.watch();
        let agent = self.agent(ctx, watch.clone())?;
        let mut attempt = 0;
        loop {
            match self.attempt(ctx, &agent, raw) {
                Ok((body, length)) => return Ok(Response { body, length, _watch: watch }),
                Err(Failed::Fatal(e)) => return Err(e),
                Err(Failed::Retry { err, after }) => {
                    if attempt >= self.delays.len() || attempt >= 2 {
                        return Err(err);
                    }
                    let wait = if after > Duration::ZERO { after.min(self.max_retry_after) } else { self.delays[attempt] };
                    if let Some(why) = sleep(ctx, wait) {
                        return Err(Error::wrap(Code::Network, io::Error::other(why), format!("fetching {raw} was cancelled")));
                    }
                    attempt += 1;
                }
            }
        }
    }

    fn attempt(&self, ctx: &Ctx, agent: &ureq::Agent, raw: &str) -> std::result::Result<(Box<dyn Read + Send + Sync>, Option<u64>), Failed> {
        let mut url = raw.to_string();
        let mut redirects = 0;
        loop {
            let mut request = agent.get(&url).set("User-Agent", "rack").timeout(ctx.remaining());
            if ctx.fresh {
                request = request.set("Cache-Control", "no-cache");
            }
            let resp = match request.call() {
                Ok(resp) => resp,
                Err(ureq::Error::Status(code, resp)) => {
                    let status = format!("{code} {}", resp.status_text());
                    let err = Error::new(Code::Network, format!("{raw} answered {status}")).with("status", i64::from(code));
                    if code == 408 || code == 429 || code >= 500 {
                        return Err(Failed::Retry { err, after: retry_after(resp.header("Retry-After")) });
                    }
                    return Err(Failed::Fatal(err));
                }
                Err(ureq::Error::Transport(t)) => {
                    if let Some(why) = ctx.err() {
                        return Err(Failed::Fatal(Error::wrap(Code::Network, io::Error::other(why), format!("fetching {raw} was cancelled or timed out"))));
                    }
                    return Err(Failed::Retry { err: Error::wrap(Code::Network, t, format!("cannot fetch {raw}")), after: Duration::ZERO });
                }
            };
            let code = resp.status();
            if matches!(code, 301 | 302 | 303 | 307 | 308)
                && let Some(location) = resp.header("Location") {
                    redirects += 1;
                    if redirects > MAX_REDIRECTS {
                        return Err(Failed::Fatal(Error::new(Code::Network, format!("more than {MAX_REDIRECTS} redirects"))));
                    }
                    let next = resolve_reference(&url, location);
                    self.check_url(&next).map_err(Failed::Fatal)?;
                    url = next;
                    continue;
                }
            if code == 200 {
                let length = resp.header("Content-Length").and_then(|v| v.trim().parse::<u64>().ok());
                return Ok((resp.into_reader(), length));
            }
            let status = format!("{code} {}", resp.status_text());
            return Err(Failed::Fatal(Error::new(Code::Network, format!("{raw} answered {status}")).with("status", i64::from(code))));
        }
    }
}

/// Waits `wait`, or less if the fetch must stop: then it says why.
fn sleep(ctx: &Ctx, wait: Duration) -> Option<&'static str> {
    let end = Instant::now() + wait;
    loop {
        if let Some(why) = ctx.err() {
            return Some(why);
        }
        let now = Instant::now();
        if now >= end {
            return None;
        }
        std::thread::sleep((end - now).min(Duration::from_millis(10)));
    }
}

/// The trusted roots of the system, loaded once.
fn system_roots() -> Result<Arc<rustls::RootCertStore>> {
    static ROOTS: OnceLock<std::result::Result<Arc<rustls::RootCertStore>, String>> = OnceLock::new();
    ROOTS
        .get_or_init(|| {
            let found = rustls_native_certs::load_native_certs();
            let mut store = rustls::RootCertStore::empty();
            let (added, _) = store.add_parsable_certificates(found.certs);
            if added == 0 {
                let why = found.errors.first().map(|e| e.to_string()).unwrap_or_else(|| "it holds no certificate".into());
                return Err(format!("this host's trusted certificate store cannot be used: {why}"));
            }
            Ok(Arc::new(store))
        })
        .clone()
        .map_err(|e| Error::new(Code::Network, e))
}

/// Makes TLS connections with rack's configuration, and gives each connection's socket to the
/// fetch's watch, so that a cancel ends it.
struct Connector {
    config: Arc<rustls::ClientConfig>,
    cancel: Cancel,
    watch: Arc<Watch>,
    handshake: Duration,
}

impl ureq::TlsConnector for Connector {
    fn connect(&self, dns_name: &str, mut io: Box<dyn ureq::ReadWrite>) -> std::result::Result<Box<dyn ureq::ReadWrite>, ureq::Error> {
        if let Some(sock) = io.socket() {
            self.cancel.add_socket(&self.watch, sock.try_clone()?);
            sock.set_read_timeout(Some(self.handshake))?;
            sock.set_write_timeout(Some(self.handshake))?;
        }
        let name = dns_name.strip_prefix('[').and_then(|n| n.strip_suffix(']')).unwrap_or(dns_name);
        let server = rustls::pki_types::ServerName::try_from(name.to_string()).map_err(|e| io::Error::new(io::ErrorKind::InvalidInput, e))?;
        let mut conn = rustls::ClientConnection::new(self.config.clone(), server).map_err(io::Error::other)?;
        while conn.is_handshaking() {
            conn.complete_io(&mut io)?;
        }
        if let Some(sock) = io.socket() {
            sock.set_read_timeout(None)?;
            sock.set_write_timeout(None)?;
        }
        Ok(Box::new(TlsStream(rustls::StreamOwned::new(conn, io))))
    }
}

struct TlsStream(rustls::StreamOwned<rustls::ClientConnection, Box<dyn ureq::ReadWrite>>);

impl std::fmt::Debug for TlsStream {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("TlsStream")
    }
}

impl ureq::ReadWrite for TlsStream {
    fn socket(&self) -> Option<&TcpStream> {
        self.0.get_ref().socket()
    }
}

impl Read for TlsStream {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        self.0.read(buf)
    }
}

impl Write for TlsStream {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        self.0.write(buf)
    }

    fn flush(&mut self) -> io::Result<()> {
        self.0.flush()
    }
}

/// Resolves a redirect's Location against the URL that answered it: an absolute URL, one
/// relative to the scheme, to the host, or to the answering URL's folder.
fn resolve_reference(base: &str, location: &str) -> String {
    if location.contains("://") {
        return location.to_string();
    }
    let (scheme, rest) = base.split_once("://").unwrap_or(("https", base));
    if let Some(net) = location.strip_prefix("//") {
        return format!("{scheme}://{net}");
    }
    let host_end = rest.find(['/', '?', '#']).unwrap_or(rest.len());
    let origin = format!("{scheme}://{}", &rest[..host_end]);
    if location.starts_with('/') {
        return origin + location;
    }
    let path = &rest[host_end..];
    let path = &path[..path.find(['?', '#']).unwrap_or(path.len())];
    let dir = &path[..path.rfind('/').map(|i| i + 1).unwrap_or(0)];
    let dir = if dir.is_empty() { "/" } else { dir };
    format!("{origin}{dir}{location}")
}

/// Reads a Retry-After header as seconds or an HTTP date.
fn retry_after(h: Option<&str>) -> Duration {
    let Some(h) = h.filter(|h| !h.is_empty()) else { return Duration::ZERO };
    if let Ok(s) = h.parse::<i64>()
        && s >= 0 {
            return Duration::from_secs(s as u64);
        }
    if let Some(t) = parse_http_date(h) {
        let now = rack_schema::Time::now().unix();
        if t > now {
            return Duration::from_secs((t - now) as u64);
        }
    }
    Duration::ZERO
}

/// Parses an HTTP date in the three forms HTTP/1.1 allows (RFC 9110 section 5.6.7), as Go's
/// http.ParseTime does: IMF-fixdate, RFC 850 and asctime. It returns Unix seconds.
fn parse_http_date(s: &str) -> Option<i64> {
    const MONTHS: [&str; 12] = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"];
    let month = |m: &str| MONTHS.iter().position(|x| *x == m).map(|i| i as i64 + 1);
    let num = |t: &str, width: usize| -> Option<i64> { (t.len() == width && t.bytes().all(|b| b.is_ascii_digit())).then(|| t.parse().ok()).flatten() };
    let clock = |t: &str| -> Option<(i64, i64, i64)> {
        let mut p = t.split(':');
        let r = (num(p.next()?, 2)?, num(p.next()?, 2)?, num(p.next()?, 2)?);
        p.next().is_none().then_some(r)
    };
    let f: Vec<&str> = s.split(' ').collect();
    let (y, mo, d, (h, mi, sec)) = match f.as_slice() {
        // Mon, 02 Jan 2006 15:04:05 GMT
        [wd, d, mo, y, t, "GMT"] if wd.ends_with(',') && wd.len() == 4 => (num(y, 4)?, month(mo)?, num(d, 2)?, clock(t)?),
        // Monday, 02-Jan-06 15:04:05 GMT
        [wd, date, t, "GMT"] if wd.ends_with(',') => {
            let mut p = date.split('-');
            let (d, mo, y) = (num(p.next()?, 2)?, month(p.next()?)?, num(p.next()?, 2)?);
            // Go reads a two-digit year as 1969 to 2068.
            (if y >= 69 { 1900 + y } else { 2000 + y }, mo, d, clock(t)?)
        }
        // Mon Jan  2 15:04:05 2006
        [_, mo, "", d, t, y] => (num(y, 4)?, month(mo)?, num(d, 1)?, clock(t)?),
        [_, mo, d, t, y] if d.len() == 2 => (num(y, 4)?, month(mo)?, num(d, 2)?, clock(t)?),
        _ => return None,
    };
    rack_schema::from_civil(y, mo, d, h, mi, sec).map(|t| t.unix())
}

/// Fetches a document of at most `limit` bytes, such as a catalog envelope, within the policy's
/// deadline, as its origin has it now and not as a cache on the way remembers it.
pub fn fetch_bytes(cancel: &Cancel, p: &Policy, raw: &str, limit: u64) -> Result<Vec<u8>> {
    let ctx = Ctx { cancel, deadline: Instant::now() + p.deadline, fresh: true };
    let resp = p.get(&ctx, raw)?;
    if let Some(n) = resp.length.filter(|n| *n > limit) {
        return Err(Error::new(Code::Integrity, format!("{raw} is {n} bytes, more than the {limit} allowed")));
    }
    let mut data = Vec::new();
    resp.body.take(limit + 1).read_to_end(&mut data).map_err(|e| Error::wrap(Code::Network, e, format!("cannot read {raw}")))?;
    if data.len() as u64 > limit {
        return Err(Error::new(Code::Integrity, format!("{raw} is more than the {limit} bytes allowed")));
    }
    Ok(data)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn redirects_resolve_as_go_resolves_them() {
        let base = "https://127.0.0.1:8443/two?q=1";
        assert_eq!(resolve_reference(base, "/one"), "https://127.0.0.1:8443/one");
        assert_eq!(resolve_reference(base, "https://evil.example/final"), "https://evil.example/final");
        assert_eq!(resolve_reference(base, "http://127.0.0.1:8443/final"), "http://127.0.0.1:8443/final");
        assert_eq!(resolve_reference(base, "//other.test/x"), "https://other.test/x");
        assert_eq!(resolve_reference("https://h/a/b/c", "d"), "https://h/a/b/d");
        assert_eq!(resolve_reference("https://h", "d"), "https://h/d");
    }

    #[test]
    fn retry_after_reads_seconds_and_dates() {
        assert_eq!(retry_after(Some("3600")), Duration::from_secs(3600));
        assert_eq!(retry_after(Some("-1")), Duration::ZERO);
        assert_eq!(retry_after(None), Duration::ZERO);
        assert_eq!(retry_after(Some("Mon, 02 Jan 2006 15:04:05 GMT")), Duration::ZERO, "a date in the past");
        assert_eq!(parse_http_date("Mon, 02 Jan 2006 15:04:05 GMT"), Some(1136214245));
        assert_eq!(parse_http_date("Monday, 02-Jan-06 15:04:05 GMT"), Some(1136214245));
        assert_eq!(parse_http_date("Mon Jan  2 15:04:05 2006"), Some(1136214245));
        assert_eq!(parse_http_date("Mon, 02 Jan 2006 15:04:05 UTC"), None);
        let later = retry_after(Some("Fri, 31 Dec 9999 23:59:59 GMT"));
        assert!(later > Duration::from_secs(3600 * 24 * 365), "a date far ahead: {later:?}");
    }
}
