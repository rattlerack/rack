//! URL parsing as Go's `net/url.Parse` does it (Go 1.26), for the parts rack's checks read: a
//! URL rack accepts must be accepted by these rules everywhere, whatever another URL
//! standard would make of it. The rules are those of `src/net/url/url.go` at go1.26.12: the
//! scheme, the query split (with `ForceQuery`), the opaque form, the authority and its host
//! (strict colons for http and https, bracketed IPv6 literals), and the path's escaping.

use std::net::Ipv6Addr;

/// The parts of a parsed URL that rack reads.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Url {
    pub scheme: String,
    pub opaque: String,
    /// Whether the authority carried user information (Go's `User != nil`).
    pub has_user: bool,
    pub host: String,
    pub path: String,
    pub raw_path: String,
    pub raw_query: String,
    pub force_query: bool,
    pub fragment: String,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Encoding {
    Path,
    Host,
    Zone,
    UserPassword,
    Fragment,
}

fn is_hex(c: u8) -> bool {
    c.is_ascii_hexdigit()
}

fn unhex(c: u8) -> u8 {
    match c {
        b'0'..=b'9' => c - b'0',
        b'a'..=b'f' => c - b'a' + 10,
        _ => c - b'A' + 10,
    }
}

/// Go's `shouldEscape`, for the modes rack's parse reaches.
fn should_escape(c: u8, mode: Encoding) -> bool {
    if c.is_ascii_alphanumeric() {
        return false;
    }
    if matches!(mode, Encoding::Host | Encoding::Zone)
        && matches!(c, b'!' | b'$' | b'&' | b'\'' | b'(' | b')' | b'*' | b'+' | b',' | b';' | b'=' | b':' | b'[' | b']' | b'<' | b'>' | b'"')
    {
        return false;
    }
    match c {
        b'-' | b'_' | b'.' | b'~' => return false,
        b'$' | b'&' | b'+' | b',' | b'/' | b':' | b';' | b'=' | b'?' | b'@' => match mode {
            Encoding::Path => return c == b'?',
            Encoding::UserPassword => return c == b'@' || c == b'/' || c == b'?' || c == b':',
            Encoding::Fragment => return false,
            Encoding::Host | Encoding::Zone => {}
        },
        _ => {}
    }
    if mode == Encoding::Fragment && matches!(c, b'!' | b'(' | b')' | b'*') {
        return false;
    }
    true
}

/// Go's `unescape`: checks every escape and, in a host, that nothing needs one.
fn unescape(s: &str, mode: Encoding) -> Result<String, String> {
    let b = s.as_bytes();
    let mut n = 0;
    let mut i = 0;
    while i < b.len() {
        match b[i] {
            b'%' => {
                n += 1;
                if i + 2 >= b.len() || !is_hex(b[i + 1]) || !is_hex(b[i + 2]) {
                    let end = (i + 3).min(b.len());
                    return Err(format!("invalid URL escape {:?}", &s[i..end]));
                }
                if mode == Encoding::Host && unhex(b[i + 1]) < 8 && &s[i..i + 3] != "%25" {
                    return Err(format!("invalid URL escape {:?}", &s[i..i + 3]));
                }
                if mode == Encoding::Zone {
                    let v = unhex(b[i + 1]) << 4 | unhex(b[i + 2]);
                    if &s[i..i + 3] != "%25" && v != b' ' && should_escape(v, Encoding::Host) {
                        return Err(format!("invalid URL escape {:?}", &s[i..i + 3]));
                    }
                }
                i += 3;
            }
            c => {
                if matches!(mode, Encoding::Host | Encoding::Zone) && c < 0x80 && should_escape(c, mode) {
                    return Err(format!("invalid character {:?} in host name", c as char));
                }
                i += 1;
            }
        }
    }
    if n == 0 {
        return Ok(s.to_string());
    }
    let mut out = Vec::with_capacity(b.len() - 2 * n);
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%' {
            out.push(unhex(b[i + 1]) << 4 | unhex(b[i + 2]));
            i += 3;
        } else {
            out.push(b[i]);
            i += 1;
        }
    }
    // Go strings hold any bytes; rack's URLs are printable ASCII, so an escape that decodes to
    // invalid UTF-8 is refused here, as nothing rack reads could use it.
    String::from_utf8(out).map_err(|_| format!("URL escape in {s:?} decodes to invalid UTF-8"))
}

/// Go's `escape`.
fn escape(s: &str, mode: Encoding) -> String {
    const UPPER: &[u8; 16] = b"0123456789ABCDEF";
    let mut out = String::with_capacity(s.len());
    for &c in s.as_bytes() {
        if should_escape(c, mode) {
            out.push('%');
            out.push(UPPER[(c >> 4) as usize] as char);
            out.push(UPPER[(c & 15) as usize] as char);
        } else {
            out.push(c as char);
        }
    }
    out
}

fn get_scheme(raw: &str) -> Result<(&str, &str), String> {
    for (i, c) in raw.bytes().enumerate() {
        match c {
            b'a'..=b'z' | b'A'..=b'Z' => {}
            b'0'..=b'9' | b'+' | b'-' | b'.' => {
                if i == 0 {
                    return Ok(("", raw));
                }
            }
            b':' => {
                if i == 0 {
                    return Err("missing protocol scheme".into());
                }
                return Ok((&raw[..i], &raw[i + 1..]));
            }
            _ => return Ok(("", raw)),
        }
    }
    Ok(("", raw))
}

fn valid_optional_port(port: &str) -> bool {
    port.is_empty() || (port.starts_with(':') && port[1..].bytes().all(|b| b.is_ascii_digit()))
}

/// Go's `netip.ParseAddr` for what an IP-literal holds: an IPv6 address with an optional
/// non-empty zone, or an IPv4 address (which the caller refuses).
fn parse_ip_literal(s: &str) -> Result<bool, String> {
    let (addr, zone) = match s.split_once('%') {
        Some((a, z)) => (a, Some(z)),
        None => (s, None),
    };
    if !addr.contains(':') {
        return match addr.parse::<std::net::Ipv4Addr>() {
            Ok(_) if zone.is_none() => Ok(true),
            Ok(_) => Err(format!("ParseAddr({s:?}): IPv4 addresses cannot have a zone")),
            Err(_) => Err(format!("ParseAddr({s:?}): unable to parse IP")),
        };
    }
    if zone == Some("") {
        return Err(format!("ParseAddr({s:?}): zone must be a non-empty string"));
    }
    addr.parse::<Ipv6Addr>().map(|_| false).map_err(|_| format!("ParseAddr({s:?}): unable to parse IP"))
}

fn parse_host(scheme: &str, host: &str) -> Result<String, String> {
    if let Some(open) = host.rfind('[') {
        if open > 0 {
            return Err("invalid IP-literal".into());
        }
        let Some(close) = host.rfind(']') else {
            return Err("missing ']' in host".into());
        };
        let colon_port = &host[close + 1..];
        if !valid_optional_port(colon_port) {
            return Err(format!("invalid port {colon_port:?} after host"));
        }
        let unescaped_port = unescape(colon_port, Encoding::Host)?;
        // The host starts with '[', so the last ']' is after it.
        let hostname = &host[open + 1..close];
        let unescaped = match hostname.find("%25") {
            Some(zone) => unescape(&hostname[..zone], Encoding::Host)? + &unescape(&hostname[zone..], Encoding::Zone)?,
            None => unescape(hostname, Encoding::Host)?,
        };
        let is4 = parse_ip_literal(&unescaped).map_err(|e| format!("invalid host: {e}"))?;
        if is4 {
            return Err("invalid IP-literal".into());
        }
        return Ok(format!("[{unescaped}]{unescaped_port}"));
    }
    if let Some(first) = host.find(':') {
        let last = host.rfind(':').expect("a colon was found");
        // Go 1.26 enforces strict colons for http and https: a second colon is part of what
        // must be a port, and so fails.
        let i = if last != first && scheme != "http" && scheme != "https" { last } else { first };
        let colon_port = &host[i..];
        if !valid_optional_port(colon_port) {
            return Err(format!("invalid port {colon_port:?} after host"));
        }
    }
    unescape(host, Encoding::Host)
}

fn valid_userinfo(s: &str) -> bool {
    s.chars().all(|r| {
        r.is_ascii_alphanumeric()
            || matches!(r, '-' | '.' | '_' | ':' | '~' | '!' | '$' | '&' | '\'' | '(' | ')' | '*' | '+' | ',' | ';' | '=' | '%' | '@')
    })
}

fn parse_authority(scheme: &str, authority: &str) -> Result<(bool, String), String> {
    let at = authority.rfind('@');
    let host = parse_host(scheme, match at {
        Some(i) => &authority[i + 1..],
        None => authority,
    })?;
    let Some(i) = at else {
        return Ok((false, host));
    };
    let userinfo = &authority[..i];
    if !valid_userinfo(userinfo) {
        return Err("net/url: invalid userinfo".into());
    }
    match userinfo.split_once(':') {
        None => {
            unescape(userinfo, Encoding::UserPassword)?;
        }
        Some((user, password)) => {
            unescape(user, Encoding::UserPassword)?;
            unescape(password, Encoding::UserPassword)?;
        }
    }
    Ok((true, host))
}

fn parse_no_fragment(raw: &str) -> Result<Url, String> {
    if raw.bytes().any(|b| b < b' ' || b == 0x7f) {
        return Err("net/url: invalid control character in URL".into());
    }
    let mut url = Url::default();
    if raw == "*" {
        url.path = "*".into();
        return Ok(url);
    }
    let (scheme, rest) = get_scheme(raw)?;
    url.scheme = scheme.to_ascii_lowercase();
    let mut rest = rest;
    if rest.ends_with('?') && rest.matches('?').count() == 1 {
        url.force_query = true;
        rest = &rest[..rest.len() - 1];
    } else if let Some((before, query)) = rest.split_once('?') {
        url.raw_query = query.to_string();
        rest = before;
    }
    if !rest.starts_with('/') {
        if !url.scheme.is_empty() {
            url.opaque = rest.to_string();
            return Ok(url);
        }
        let segment = rest.split('/').next().unwrap_or("");
        if segment.contains(':') {
            return Err("first path segment in URL cannot contain colon".into());
        }
    }
    let mut path = rest;
    if (!url.scheme.is_empty() || !rest.starts_with("///")) && rest.starts_with("//") {
        let mut authority = &rest[2..];
        path = "";
        if let Some(i) = authority.find('/') {
            path = &authority[i..];
            authority = &authority[..i];
        }
        let (has_user, host) = parse_authority(&url.scheme, authority)?;
        url.has_user = has_user;
        url.host = host;
    }
    url.path = unescape(path, Encoding::Path)?;
    url.raw_path = if escape(&url.path, Encoding::Path) == path { String::new() } else { path.to_string() };
    Ok(url)
}

/// Parses a URL as Go's `url.Parse` does.
pub fn parse(raw: &str) -> Result<Url, String> {
    let (u, frag) = match raw.split_once('#') {
        Some((u, f)) => (u, Some(f)),
        None => (raw, None),
    };
    let mut url = parse_no_fragment(u).map_err(|e| format!("parse {u:?}: {e}"))?;
    if let Some(frag) = frag.filter(|f| !f.is_empty()) {
        url.fragment = unescape(frag, Encoding::Fragment).map_err(|e| format!("parse {raw:?}: {e}"))?;
    }
    Ok(url)
}

/// Go's `validEncoded`.
fn valid_encoded(s: &str, mode: Encoding) -> bool {
    s.bytes().all(|c| {
        matches!(c, b'!' | b'$' | b'&' | b'\'' | b'(' | b')' | b'*' | b'+' | b',' | b';' | b'=' | b':' | b'@' | b'[' | b']' | b'%')
            || !should_escape(c, mode)
    })
}

impl Url {
    /// Go's `URL.EscapedPath`.
    pub fn escaped_path(&self) -> String {
        if !self.raw_path.is_empty() && valid_encoded(&self.raw_path, Encoding::Path) {
            if let Ok(p) = unescape(&self.raw_path, Encoding::Path) {
                if p == self.path {
                    return self.raw_path.clone();
                }
            }
        }
        if self.path == "*" {
            return "*".into();
        }
        escape(&self.path, Encoding::Path)
    }

    /// Go's `URL.Hostname`: the host without a valid port, and without an IPv6 literal's
    /// brackets.
    pub fn hostname(&self) -> &str {
        let mut host = self.host.as_str();
        if let Some(colon) = host.rfind(':') {
            if valid_optional_port(&host[colon..]) {
                host = &host[..colon];
            }
        }
        if host.starts_with('[') && host.ends_with(']') {
            host = &host[1..host.len() - 1];
        }
        host
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_as_go_does() {
        let u = parse("https://github.com/o/r/releases/download/t/f.tar.gz").unwrap();
        assert_eq!((u.scheme.as_str(), u.host.as_str(), u.path.as_str()), ("https", "github.com", "/o/r/releases/download/t/f.tar.gz"));
        assert_eq!(u.escaped_path(), "/o/r/releases/download/t/f.tar.gz");

        let u = parse("HTTPS://h:8443/x?y=1").unwrap();
        assert_eq!((u.scheme.as_str(), u.host.as_str(), u.hostname(), u.raw_query.as_str()), ("https", "h:8443", "h", "y=1"));
        assert!(parse("https://h/x?").unwrap().force_query);
        assert!(parse("https://user@host/").unwrap().has_user);
        assert_eq!(parse("https://h/#f").unwrap().fragment, "f");
        assert_eq!(parse("https:///x").unwrap().host, "");
        assert_eq!(parse("javascript:alert(1)").unwrap().opaque, "alert(1)");
        assert_eq!(parse("https://[::1]:443/").unwrap().hostname(), "::1");
        assert_eq!(parse("https://[fe80::1%25en0]/").unwrap().host, "[fe80::1%en0]");
        // An escaped separator stays escaped in the escaped path.
        let u = parse("https://h/a%2Fb").unwrap();
        assert_eq!((u.path.as_str(), u.escaped_path()), ("/a/b", "/a%2Fb".to_string()));
        assert_eq!(parse("https://h/a b").unwrap().escaped_path(), "/a%20b");

        for bad in [
            "https://h:x/",       // a port that is not a number
            "https://h:1:2/",     // strict colons for https
            "https://[1.2.3.4]/", // an IPv4 address in brackets
            "https://[::1/",      // no closing bracket
            "https://a[::1]/",    // a bracket not at the start
            "https://h%41/",      // an escaped ASCII byte in a host
            "https://h^/",        // a character a host cannot have
            "https://h/%zz",      // a broken escape
            "https://a b@h/",     // invalid user information
            ":x",                 // missing scheme
            "https://h/\u{7f}",   // a control character
        ] {
            assert!(parse(bad).is_err(), "{bad} parsed as {:?}", parse(bad));
        }
        // Colons in a host are lax outside http and https.
        assert_eq!(parse("ssh://h:1:2/").unwrap().host, "h:1:2");
    }
}
