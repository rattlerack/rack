//! Where a page of a crate is, and where a link that its author wrote may lead.

/// Where a set of pages is read.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Place {
    /// Files on this machine, each link by the way from one to the other.
    Files,
    /// rattlerack.com.
    Site,
}

/// A page of a crate.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Page<'a> {
    Reference,
    /// The list of its files.
    Files,
    /// A file, by its path in the crate.
    File(&'a str),
}

impl Page<'_> {
    /// The page's file, from the folder that holds every crate's.
    pub fn file(&self, name: &str, version: &str, place: Place) -> String {
        let folder = match place {
            Place::Files => format!("crates/{name}"),
            Place::Site => format!("{name}/{version}"),
        };
        match self {
            Page::Reference => format!("{folder}/docs.html"),
            Page::Files => format!("{folder}/source.html"),
            Page::File(path) => format!("{folder}/source/{path}.html"),
        }
    }
}

/// A character of an address that is not one of a path is written as its bytes.
pub(crate) fn encoded(text: &str) -> String {
    let mut out = String::new();
    for b in text.bytes() {
        if b.is_ascii_graphic() && !matches!(b, b'"' | b'<' | b'>' | b'\\' | b'^' | b'`' | b'{' | b'|' | b'}') { out.push(b as char) } else { out.push_str(&format!("%{b:02X}")) }
    }
    out
}

/// The path to `to` from the page `from`, both files below one folder.
pub(crate) fn relative(from: &str, to: &str) -> String {
    let (from, to): (Vec<&str>, Vec<&str>) = (from.split('/').collect(), to.split('/').collect());
    let shared = from.iter().zip(&to).take_while(|(a, b)| a == b).count().min(from.len() - 1).min(to.len() - 1);
    let up = "../".repeat(from.len() - 1 - shared);
    // A first part with a colon would be a scheme.
    let path = to[shared..].iter().map(|p| encoded(p).replace('?', "%3F").replace('#', "%23")).collect::<Vec<_>>().join("/");
    if up.is_empty() && path.contains(':') { format!("./{path}") } else { format!("{up}{path}") }
}

/// Where an address with a scheme leads, when it is one a page may link to: never a script.
pub(crate) fn external(href: &str) -> Option<String> {
    let (scheme, _) = href.split_once(':')?;
    let plain = !href.chars().any(|c| c.is_control() || c.is_whitespace());
    (plain && ["http", "https", "mailto"].iter().any(|s| scheme.eq_ignore_ascii_case(s))).then(|| encoded(href))
}

/// Whether an address starts with a scheme.
pub(crate) fn has_scheme(href: &str) -> bool {
    href.find([':', '/', '?', '#']).is_some_and(|i| href.as_bytes()[i] == b':')
}

/// The path from the top that `href` names in a file of the folder `folder`, and what follows it from `?` or `#` on. None when it leaves the top.
pub(crate) fn followed(folder: &[&str], href: &str) -> Option<(String, String)> {
    if href.is_empty() || href.starts_with("//") || href.contains('\\') || href.chars().any(char::is_control) {
        return None;
    }
    let (path, end) = href.split_at(href.find(['?', '#']).unwrap_or(href.len()));
    let mut parts: Vec<&str> = if path.starts_with('/') { vec![] } else { folder.iter().copied().filter(|p| !p.is_empty() && *p != ".").collect() };
    for p in path.split('/') {
        match p {
            ".." => {
                parts.pop()?;
            }
            "" | "." => {}
            p => parts.push(p),
        }
    }
    Some((parts.join("/"), end.to_string()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_page_leads_to_another_from_where_it_is() {
        let from = Page::File("src/a/b.rt").file("one", "1.0.0", Place::Files);
        assert_eq!(from, "crates/one/source/src/a/b.rt.html");
        assert_eq!(relative(&from, "crates/one/docs.html"), "../../../docs.html");
        assert_eq!(relative(&from, "crates/two/docs.html"), "../../../../two/docs.html");
        assert_eq!(relative("index.html", "crates/two/docs.html"), "crates/two/docs.html");
        assert_eq!(relative("a/x.html", "a/src/b#c?.html"), "src/b%23c%3F.html");
        assert_eq!(relative("a/x.html", "a/js:y.html"), "./js:y.html");
    }

    #[test]
    fn only_an_address_of_the_web_or_of_mail_is_led_to() {
        assert_eq!(external("https://a.b/c d"), None);
        assert_eq!(external("HTTPS://a.b/é?x=\"").as_deref(), Some("HTTPS://a.b/%C3%A9?x=%22"));
        for refused in ["javascript:alert(1)", "java\nscript:x", "data:text/html,x", "vbscript:x", " https://a", "file:///etc/passwd"] {
            assert_eq!(external(refused), None, "{refused}");
        }
        assert!(has_scheme("javascript:x") && !has_scheme("a/b:c") && !has_scheme("#a:b"));
        assert_eq!(followed(&["cans", "x", "src"], "../../b.md#c"), Some(("cans/b.md".into(), "#c".into())));
        assert_eq!(followed(&["src"], "/top.md?x"), Some(("top.md".into(), "?x".into())));
        for refused in ["../../b", "//evil.example/x", "a\\b", ""] {
            assert_eq!(followed(&["src"], refused), None, "{refused}");
        }
    }
}
