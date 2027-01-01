//! The pages of crates, as a reader's browser gets them.

use std::collections::BTreeMap;

use rack_doc::{INDEX, Local, Page, Pages, Part, Place, Shelf, Subject, local_pages};

fn subject(name: &str, files: &[(&str, &str)]) -> Subject {
    Subject { name: name.into(), version: "1.0.0".into(), files: files.iter().map(|(p, t)| (p.to_string(), t.to_string())).collect(), ..Subject::default() }
}

fn seed(name: &str) -> Subject {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../registry/seeds").join(name);
    let mut files = BTreeMap::new();
    let mut open = vec![root.clone()];
    while let Some(dir) = open.pop() {
        for e in std::fs::read_dir(dir).unwrap() {
            let path = e.unwrap().path();
            if path.is_dir() { open.push(path) } else { _ = files.insert(path.strip_prefix(&root).unwrap().to_str().unwrap().to_string(), std::fs::read_to_string(&path).unwrap()) }
        }
    }
    Subject { files, ..subject(name, &[]) }
}

fn local(subjects: Vec<Subject>) -> Pages {
    local_pages(subjects.into_iter().map(|subject| Local { subject, description: "<b>about</b>".into(), part: Part::Own }).collect()).unwrap()
}

/// What a browser shows of a page.
fn seen(html: &str) -> String {
    let mut out = String::new();
    let mut rest = html;
    while let Some(i) = rest.find('<') {
        out.push_str(&rest[..i]);
        rest = &rest[i + rest[i..].find('>').expect("a tag closes")..][1..];
    }
    out.push_str(rest);
    [("&lt;", "<"), ("&gt;", ">"), ("&quot;", "\""), ("&#39;", "'"), ("&amp;", "&")].iter().fold(out, |t, (from, to)| t.replace(from, to))
}

/// The tags of a page, each as it is written.
fn tags(html: &str) -> Vec<&str> {
    html.split('<').skip(1).map(|t| t.split('>').next().unwrap()).collect()
}

/// The one promise of a page: a contract on it is the source's, byte for byte.
#[test]
fn a_contract_on_a_page_is_word_for_word_the_sources() {
    let mut contracts = 0;
    for name in ["hexbite", "buzztail", "tincan"] {
        let of = seed(name);
        let code = of.files["src/lib.rt"].clone();
        let pages = local(vec![Subject { private: true, ..of }]);
        let shown = seen(&pages[&format!("crates/{name}/docs.html")]);
        // Each function of these files: from its `fn` to the brace of its body, at the start of a line.
        for from in code.match_indices("fn ").map(|(i, _)| code[..i].rfind('\n').unwrap() + 1).filter(|i| !code[*i..].starts_with([' ', '/'])) {
            let text = &code[from..from + code[from..].find("\n{").unwrap_or(0)];
            if text.contains("ensures") {
                assert!(shown.contains(text), "{name}: {text}");
                contracts += 1;
            }
        }
    }
    assert!(contracts > 5, "{contracts}");
}

const HOSTILE: &str = r#"//! Said: <script>alert(1)</script> [x](javascript:alert(1)) <img src=x onerror=alert(1)> ![i](https://evil.example/i.png)

/// "><script>alert(2)</script> [y](data:text/html,<script>x</script>) <https://ok.example/"onload="x>
pub fn f(x: &str) -> bool
    ensures { result ≡ "</code></pre><script>alert(3)</script>" }
{ true }

/** <style>*{}</style> */
pub const C: &str = "<iframe src=javascript:alert(4)>";
"#;

/// Nothing that an author wrote is more than text and links to the web, in either place.
#[test]
fn no_text_of_a_crate_can_run_a_script() {
    let of = subject("x", &[("src/lib.rt", HOSTILE), ("src/<script>alert(5)<.rt", "</code><script>alert(6)</script>"), ("README.md", "<script>alert(7)</script>")]);
    let mut all: Vec<String> = local(vec![of.clone()]).into_iter().filter(|(f, _)| f.ends_with(".html")).map(|(_, h)| h).collect();
    let shelf = Shelf::new(Place::Site, vec![of]).unwrap();
    all.extend(shelf.pages().map(|(s, p)| shelf.draw(&s.name, &s.version, p).into_string()));
    assert_eq!(all.len(), 11);
    const KNOWN: [&str; 38] = [
        "html", "head", "meta", "title", "link", "body", "main", "div", "header", "nav", "h1", "h2", "h3", "h4", "h5", "h6", "p", "a", "span", "code", "pre", "ul", "ol", "li", "details", "summary", "section", "article", "strong", "em", "s", "blockquote", "table", "thead", "tbody", "tr", "th",
        "td",
    ];
    for html in &all {
        for tag in tags(html).into_iter().filter(|t| *t != "!doctype html") {
            let name = tag.trim_start_matches('/').split([' ', '\n']).next().unwrap();
            assert!(KNOWN.contains(&name), "<{tag}>");
            // An attribute's name is one of rack's own, so none is a handler.
            for attribute in tag.split("=\"").map(|a| a.rsplit(' ').next().unwrap()).take(tag.matches("=\"").count()) {
                assert!(["class", "id", "href", "rel", "lang", "charset", "http-equiv", "content", "name", "aria-label", "aria-current", "data-language", "data-line", "tabindex", "start"].contains(&attribute), "{attribute} in <{tag}>");
            }
            if let Some(to) = tag.split("href=\"").nth(1).map(|h| h.split('"').next().unwrap()) {
                assert!(!to.contains(':') || to.starts_with("https://"), "{to}");
            }
        }
    }
    let reference = &all.iter().find(|h| h.contains("alert(1)") && h.contains("Contents")).unwrap();
    assert!(seen(reference).contains("<script>alert(1)</script> x <img src=x onerror=alert(1)> i"), "{}", seen(reference));
    assert!(!reference.contains("evil.example\"") && reference.contains("href=\"https://evil.example/i.png\""));
}

/// Each link within the pages leads to a file among them, and to an id in it.
fn whole(pages: &Pages) {
    let ids: BTreeMap<&String, Vec<&str>> = pages.iter().map(|(f, h)| (f, h.split(" id=\"").skip(1).map(|r| r.split('"').next().unwrap()).collect())).collect();
    let mut followed = 0;
    for (file, html) in pages.iter().filter(|(f, _)| f.ends_with(".html")) {
        let mut own = ids[file].clone();
        own.sort();
        own.dedup();
        assert_eq!(own.len(), ids[file].len(), "{file} has an id twice");
        for to in html.split("href=\"").skip(1).map(|r| r.split('"').next().unwrap()).filter(|t| !t.starts_with("https:")) {
            let (path, id) = to.split_once('#').unwrap_or((to, ""));
            let mut at: Vec<&str> = file.split('/').collect();
            if !path.is_empty() {
                at.pop();
                for p in path.split('/') {
                    if p == ".." { _ = at.pop() } else { at.push(p) }
                }
            }
            let at = at.join("/");
            assert!(pages.contains_key(&at), "{file}: {to} leads to {at}");
            assert!(id.is_empty() || ids[&at].contains(&id), "{file}: {to} names no id of {at}");
            followed += 1;
        }
    }
    assert!(followed > 50, "{followed}");
}

#[test]
fn every_link_between_the_pages_leads_somewhere() {
    whole(&local(vec![seed("hexbite"), Subject { private: true, ..seed("buzztail") }, seed("tincan")]));
}

fn two() -> Vec<Subject> {
    let user = Subject {
        dependencies: [("lib".to_string(), "1.0.0".to_string())].into(),
        ..subject("user", &[("src/lib.rt", "use lib::{Thing, Gone};\npub struct Own;\npub fn f<Own2>(t: Thing, o: Own, g: Gone, v: Vec<lib::deep::Far>, thing: Own2) -> *const Own {}\npub use lib::Thing as Mine;\npub fn g<Own>(o: Own) {}\n")])
    };
    vec![user, subject("lib", &[("src/lib.rt", "mod inner; pub use inner::Thing; pub mod deep { pub struct Far; }\nstruct Gone;\n"), ("src/inner.rt", "/// See [the root](lib.rt) and [nothing](gone.md).\npub struct Thing;")])]
}

#[test]
fn a_type_leads_to_its_item_when_the_source_settles_which_it_is() {
    let pages = local(two());
    whole_small(&pages);
    let page = &pages["crates/user/docs.html"];
    for link in ["<a href=\"../lib/docs.html#struct.Thing\">Thing</a>, o: <a href=\"#struct.Own\">Own</a>, g: Gone", "lib::deep::<a href=\"../lib/docs.html#deep.struct.Far\">Far</a>", "*<span class=\"k\">const</span> <a href=\"#struct.Own\">Own</a>", "lib::<a href=\"../lib/docs.html#struct.Thing\">Thing</a> <span class=\"k\">as</span> ", "&lt;Own&gt;(o: Own)"] {
        assert!(page.contains(link), "{link}\n{page}");
    }
    assert!(pages["crates/lib/docs.html"].contains("See <a href=\"source/src/lib.rt.html\">the root</a> and nothing."));

    let shelf = Shelf::new(Place::Site, two()).unwrap();
    let html = shelf.draw("user", "1.0.0", Page::Reference).into_string();
    assert!(html.contains("<a href=\"/cans/lib/1.0.0/docs#struct.Thing\">Thing</a>") && html.contains("href=\"/cans/user/1.0.0/source/src/lib.rt#L2\""), "{html}");
}

/// The name of a clause is its own, whatever function has the same.
#[test]
fn the_name_of_a_clause_is_no_link() {
    let shelf = Shelf::new(Place::Site, vec![subject("x", &[("src/lib.rt", "pub fn sum(x: u8) -> u8\n    requires io { ⊤ }\n    ensures sum { ⊤ }\n{ x }\npub fn io() {}\npub fn of(s: [u8; sum(1)]) {}\n")])]).unwrap();
    let html = shelf.draw("x", "1.0.0", Page::Reference).into_string();
    assert!(html.contains("<span class=\"k\">requires</span> io { ⊤ }\n    <span class=\"k\">ensures</span> sum { ⊤ }") && html.contains("<a href=\"#fn.sum\">sum</a>("), "{html}");
}

fn whole_small(pages: &Pages) {
    assert!(pages.contains_key(INDEX) && pages.contains_key("style.css"));
    for (file, html) in pages.iter().filter(|(f, _)| f.ends_with(".html")) {
        assert!(!html.contains("<script") && html.contains("Content-Security-Policy"), "{file}");
    }
}

/// The pages of a can are the same wherever they are read, but for their frame and the addresses in them.
#[test]
fn a_page_is_the_same_in_both_places_but_for_its_addresses() {
    let bare = |html: &str| html.split("href=\"").enumerate().map(|(n, p)| if n == 0 { p } else { &p[p.find('"').unwrap()..] }).collect::<String>();
    let files = local(two());
    let shelf = Shelf::new(Place::Site, two()).unwrap();
    for (s, p) in shelf.pages() {
        let site = bare(shelf.draw(&s.name, &s.version, p).as_str());
        assert!(bare(&files[&p.file(&s.name, &s.version, Place::Files)]).contains(&site), "{} {p:?}", s.name);
    }
}

#[test]
fn a_published_cans_own_links_lead_to_its_repository() {
    let of = Subject { published: Some(("https://github.com/a/b".into(), "c".repeat(40), "cans/x".into())), ..subject("x", &[("src/lib.rt", "//! [a](../docs/a.md#b) [c](../../../../../out) [d](/top.md)")]) };
    let html = Shelf::new(Place::Site, vec![of]).unwrap().draw("x", "1.0.0", Page::Reference).into_string();
    let at = format!("https://github.com/a/b/blob/{}", "c".repeat(40));
    assert!(html.contains(&format!("<p><a href=\"{at}/cans/x/docs/a.md#b\" rel=\"nofollow ugc\">a</a> c <a href=\"{at}/top.md\" rel=\"nofollow ugc\">d</a></p>")), "{html}");
}

/// A stranger's crate is drawn in the time that its size needs, whatever its names are.
#[test]
fn a_page_of_repeated_names_is_drawn_soon() {
    let start = std::time::Instant::now();
    let members = "pub fn f(x: A, y: Unknown) {} ".repeat(30_000);
    let glob = |m: usize| (0..40).filter(|o| *o != m).map(|o| format!("pub use super::m{o}::*; ")).collect::<String>();
    let modules: String = (0..40).map(|m| format!("pub mod m{m} {{ {} pub fn g{m}(a: Unknown, b: g{}) {{}} }}\n", glob(m), (m + 1) % 40)).collect();
    let shelf = Shelf::new(Place::Site, vec![subject("x", &[("src/lib.rt", &format!("pub struct A;\nimpl A {{ {members} }}\n{modules}"))])]).unwrap();
    let html = shelf.draw("x", "1.0.0", Page::Reference).into_string();
    assert!(html.contains("id=\"struct.A.f-30000\"") && start.elapsed().as_secs() < 20, "{:?}", start.elapsed());
}

/// A published can whose files are not all text or sources.
fn program_can() -> Subject {
    Subject {
        program: true,
        published: Some(("https://github.com/a/b".into(), "c".repeat(40), "cans/x".into())),
        others: [("resources/a.ttf".to_string(), 2048)].into(),
        ..subject("x", &[("src/bin/one/main.rt", "fn main() {}"), ("LICENSE-MIT", "MIT <b>"), ("build.rt", "fn main() {}")])
    }
}

/// A program that is published may be several, and no crate uses what it declares: it has its files, and no reference.
#[test]
fn a_published_program_has_its_files_and_says_that_it_has_no_reference() {
    let shelf = Shelf::new(Place::Site, vec![program_can()]).unwrap();
    let html = |p| shelf.draw("x", "1.0.0", p).into_string();
    assert_eq!(html(Page::Reference), "<p>This crate is a program. It has no reference, since no other crate can use what it declares.</p>\n");
    assert!(html(Page::File("src/bin/one/main.rt")).contains("<span class=\"k\">fn</span> main() {}"));
    let drawn: Vec<String> = shelf.pages().map(|(s, p)| p.file(&s.name, &s.version, Place::Site)).collect();
    assert_eq!(drawn, ["docs.html", "source.html", "source/LICENSE-MIT.html", "source/build.rt.html", "source/resources/a.ttf.html", "source/src/bin/one/main.rt.html"].map(|f| format!("x/1.0.0/{f}")));
    // One of a project's own is a single program, whose author may want to read it.
    assert!(Shelf::new(Place::Files, vec![Subject { program: true, private: true, ..subject("own", &[("src/main.rt", "fn main() {}")]) }]).unwrap().draw("own", "1.0.0", Page::Reference).as_str().contains("id=\"fn.main\""));
}

#[test]
fn a_file_that_is_no_text_is_listed_and_its_page_says_what_it_is() {
    let shelf = Shelf::new(Place::Site, vec![program_can()]).unwrap();
    let html = |p| shelf.draw("x", "1.0.0", p).into_string();
    let list = seen(&html(Page::Files));
    assert_eq!(list, "LICENSE-MIT 7 bytesbuild.rt 12 bytesresources/a.ttf 2.0 KiBsrc/bin/one/main.rt 12 bytes\n");
    let page = html(Page::File("resources/a.ttf"));
    assert!(page.ends_with(&format!("<p>This file is not text, so it is not shown here. It has 2.0 KiB. <a href=\"https://github.com/a/b/blob/{}/cans/x/resources/a.ttf\" rel=\"nofollow ugc\">See it in the crate’s repository</a>.</p>\n", "c".repeat(40))), "{page}");
    assert!(!page.contains("class=\"source\""));
}

#[test]
fn a_crate_that_cannot_be_read_is_named_with_the_place() {
    let e = Shelf::new(Place::Site, vec![subject("good", &[("src/lib.rt", "")]), subject("bad", &[("src/lib.rt", "\npub fn")])]).err().unwrap();
    assert_eq!((e.name.as_str(), e.version.as_str(), e.unread.place.line), ("bad", "1.0.0", 2));
}

#[test]
fn a_page_says_what_macros_and_conditions_leave_open() {
    let html = Shelf::new(Place::Site, vec![subject("x", &[("src/lib.rs", "make!(a, b);\n#[cfg(windows)]\npub fn w() {}\nstruct S;")])]).unwrap().draw("x", "1.0.0", Page::Reference).into_string();
    assert!(html.contains("<code>make!</code>") && html.contains("source/src/lib.rs#L1") && html.contains("Only with <code>#[cfg(windows)]</code>"), "{html}");
    assert!(!html.contains(">S<"));
}
