//! Documentation comments as pages show them. HTML in one is shown as text, a link goes only where `target` says, and an image is
//! a link to it: so no page loads anything from elsewhere.

use std::collections::{HashMap, HashSet};

use pulldown_cmark::{CodeBlockKind, Event, HeadingLevel, Options, Parser, Tag, TagEnd, TextMergeStream};

use crate::color::{Language, Nowhere, block};
use crate::links::external;
use crate::Html;

/// How a text is fitted into its page.
pub(crate) struct Fit<'a> {
    /// The address of a link, or none: the words then stand without one.
    pub target: &'a dyn Fn(&str) -> Option<String>,
    /// The level its first headings get.
    pub top: usize,
    /// What the id of each of its headings starts with.
    pub prefix: &'a str,
}

/// Documentation as Markdown that an editor may draw as it is: HTML in it is text, an image is a link to it, and so is a link that leads to
/// the web or to mail; any other is text.
pub fn tame(docs: &str) -> String {
    let mut text = docs.to_string();
    // What is mended may come to be read another way, so it is read again.
    for _ in 0..4 {
        let edits = wild(&text);
        if edits.is_empty() {
            return text;
        }
        let (mut mended, mut done) = (String::with_capacity(text.len() + 4 * edits.len()), 0);
        for (at, taken, put) in edits {
            mended.push_str(&text[done..at]);
            mended.push_str(put);
            done = at + taken;
        }
        mended.push_str(&text[done..]);
        text = mended;
    }
    let longest = docs.split(|c| c != '`').map(str::len).max().unwrap_or(0);
    let fence = "`".repeat(longest.max(2) + 1);
    format!("{fence}text\n{docs}\n{fence}")
}

/// What in a Markdown text is HTML, an image or a link elsewhere: where each has a character to change, how many there go, and what comes in their place.
fn wild(text: &str) -> Vec<(usize, usize, &'static str)> {
    let mut out = Vec::new();
    for (event, range) in Parser::new_ext(text, Options::ENABLE_TABLES | Options::ENABLE_STRIKETHROUGH).into_offset_iter() {
        match event {
            Event::Html(_) | Event::InlineHtml(_) => out.extend(text[range.clone()].match_indices('<').map(|(i, _)| (range.start + i, 1, "&lt;"))),
            Event::Start(Tag::Image { dest_url, .. }) if external(&dest_url).is_some() => out.push((range.start, 1, "")),
            Event::Start(Tag::Image { dest_url: to, .. } | Tag::Link { dest_url: to, .. }) if external(&to).is_none() => match text[range.clone()].find(['[', '<']) {
                Some(i) if text.as_bytes()[range.start + i] == b'<' => out.push((range.start + i, 1, "&lt;")),
                Some(i) => out.push((range.start + i, 0, "\\")),
                None => {}
            },
            _ => {}
        }
    }
    out.sort_unstable();
    out.dedup();
    out
}

/// The id that GitHub gives a heading.
fn slug(text: &str) -> String {
    text.trim().to_lowercase().chars().filter(|c| c.is_alphanumeric() || matches!(c, '_' | '-' | ' ')).map(|c| if c == ' ' { '-' } else { c }).collect()
}

const OPEN: [&str; 6] = ["<h1 id=\"", "<h2 id=\"", "<h3 id=\"", "<h4 id=\"", "<h5 id=\"", "<h6 id=\""];
const CLOSE: [&str; 6] = ["</h1>\n", "</h2>\n", "</h3>\n", "</h4>\n", "</h5>\n", "</h6>\n"];

fn open_link(out: &mut Html, to: &str) {
    out.markup("<a href=\"").text(to).markup("\"").markup(if to.get(..4).is_some_and(|s| s.eq_ignore_ascii_case("http")) { " rel=\"nofollow ugc\">" } else { ">" });
}

/// Text, with a link from each address of the web in it, which ends before the punctuation of its sentence.
fn linked(out: &mut Html, text: &str) {
    let mut rest = text;
    // `searched` is where in the rest an address may start next.
    let mut searched = 0;
    while let Some(found) = rest[searched..].find("http") {
        let at = searched + found;
        if !["http://", "https://"].iter().any(|s| rest[at..].starts_with(s)) {
            searched = at + "http".len();
            continue;
        }
        searched = 0;
        let (before, from) = rest.split_at(at);
        let mut end = from.find(|c: char| c.is_whitespace() || c.is_control() || matches!(c, '<' | '>' | '"' | '`')).unwrap_or(from.len());
        let (opened, mut closed) = (from[..end].matches('(').count(), from[..end].matches(')').count());
        while let Some(c) = from[..end].chars().next_back() {
            match c {
                ')' if closed > opened => closed -= 1,
                '.' | ',' | ';' | ':' | '!' | '?' | '\'' | '*' | '_' | ']' => {}
                _ => break,
            }
            end -= c.len_utf8();
        }
        let address = &from[..end];
        out.text(before);
        match external(address).filter(|_| !address.ends_with("//") && !before.ends_with(char::is_alphanumeric)) {
            Some(to) => {
                open_link(out, &to);
                out.text(address).markup("</a>");
            }
            None => {
                out.text(address);
            }
        }
        rest = &from[end..];
        if end == 0 {
            break;
        }
    }
    out.text(rest);
}

pub(crate) fn html(source: &str, fit: &Fit) -> Html {
    let events: Vec<Event> = TextMergeStream::new(Parser::new_ext(source, Options::ENABLE_TABLES | Options::ENABLE_STRIKETHROUGH)).collect();
    let level = |l: &HeadingLevel| *l as usize;
    let least = events.iter().filter_map(|e| if let Event::Start(Tag::Heading { level: l, .. }) = e { Some(level(l)) } else { None }).min().unwrap_or(1);
    let mut out = Html::new();
    let (mut seen, mut numbers) = (HashSet::new(), HashMap::new());
    let mut headings: Vec<usize> = Vec::new();
    // Whether each open link has an address, how many images are open, and whether a table's row is of its head.
    let (mut links, mut images, mut head) = (Vec::new(), Vec::new(), false);
    // How many of them have one.
    let mut addressed = 0usize;
    let (mut code, mut raw): (Option<(String, String)>, Option<String>) = (None, None);
    for (n, e) in events.iter().enumerate() {
        match e {
            Event::Start(tag) => match tag {
                Tag::Paragraph => _ = out.markup("<p>"),
                Tag::Heading { level: l, .. } => {
                    let shown = (level(l) + fit.top - least).clamp(1, 6);
                    let words: String = events[n..].iter().take_while(|e| !matches!(e, Event::End(TagEnd::Heading(_)))).filter_map(|e| if let Event::Text(t) | Event::Code(t) | Event::InlineHtml(t) = e { Some(&**t) } else { None }).collect();
                    let base = slug(&words);
                    let mut id = base.clone();
                    while seen.contains(&id) {
                        let number = numbers.entry(base.clone()).or_insert(0);
                        *number += 1;
                        id = format!("{base}-{number}");
                    }
                    out.markup(OPEN[shown - 1]).text(fit.prefix).text(&id).markup("\">");
                    seen.insert(id);
                    headings.push(shown);
                }
                Tag::BlockQuote(_) => _ = out.markup("<blockquote>\n"),
                Tag::CodeBlock(kind) => {
                    let language = if let CodeBlockKind::Fenced(info) = kind { info.split_whitespace().next().unwrap_or_default().to_string() } else { String::new() };
                    code = Some((language, String::new()));
                }
                Tag::HtmlBlock => raw = Some(String::new()),
                Tag::List(None) => _ = out.markup("<ul>\n"),
                Tag::List(Some(1)) => _ = out.markup("<ol>\n"),
                Tag::List(Some(from)) => _ = out.markup("<ol start=\"").text(&from.to_string()).markup("\">\n"),
                Tag::Item => _ = out.markup("<li>"),
                Tag::Table(_) => _ = out.markup("<div class=\"scroll\"><table>\n"),
                Tag::TableHead => {
                    head = true;
                    out.markup("<thead>\n<tr>\n");
                }
                Tag::TableRow => _ = out.markup("<tr>\n"),
                Tag::TableCell => _ = out.markup(if head { "<th>" } else { "<td>" }),
                Tag::Emphasis => _ = out.markup("<em>"),
                Tag::Strong => _ = out.markup("<strong>"),
                Tag::Strikethrough => _ = out.markup("<s>"),
                Tag::Link { dest_url, .. } => {
                    let to = (fit.target)(dest_url);
                    if let Some(to) = &to {
                        open_link(&mut out, to);
                    }
                    addressed += usize::from(to.is_some());
                    links.push(to.is_some());
                }
                Tag::Image { dest_url, .. } => {
                    // In a link, its words are the link's.
                    let to = if addressed > 0 { None } else { (fit.target)(dest_url) };
                    if let Some(to) = &to {
                        open_link(&mut out, to);
                    }
                    if matches!(events.get(n + 1), Some(Event::End(TagEnd::Image))) {
                        out.text("image");
                    }
                    addressed += usize::from(to.is_some());
                    images.push(to.is_some());
                }
                _ => {}
            },
            Event::End(tag) => match tag {
                TagEnd::Paragraph => _ = out.markup("</p>\n"),
                TagEnd::Heading(_) => _ = out.markup(CLOSE[headings.pop().expect("a heading is open") - 1]),
                TagEnd::BlockQuote(_) => _ = out.markup("</blockquote>\n"),
                TagEnd::CodeBlock => {
                    let (language, text) = code.take().expect("a code block is open");
                    out.markup("<pre");
                    if !language.is_empty() && language.bytes().all(|b| b.is_ascii_lowercase()) {
                        out.markup(" data-language=\"").text(&language).markup("\"");
                    }
                    out.markup("><code>").html(&block(&text, Language::named(&language), &Nowhere)).markup("</code></pre>\n");
                }
                TagEnd::HtmlBlock => _ = out.markup("<p>").text(raw.take().expect("a block of HTML is open").trim_end()).markup("</p>\n"),
                TagEnd::List(ordered) => _ = out.markup(if *ordered { "</ol>\n" } else { "</ul>\n" }),
                TagEnd::Item => _ = out.markup("</li>\n"),
                TagEnd::Table => _ = out.markup("</tbody>\n</table></div>\n"),
                TagEnd::TableHead => {
                    head = false;
                    out.markup("</tr>\n</thead>\n<tbody>\n");
                }
                TagEnd::TableRow => _ = out.markup("</tr>\n"),
                TagEnd::TableCell => _ = out.markup(if head { "</th>\n" } else { "</td>\n" }),
                TagEnd::Emphasis => _ = out.markup("</em>"),
                TagEnd::Strong => _ = out.markup("</strong>"),
                TagEnd::Strikethrough => _ = out.markup("</s>"),
                TagEnd::Link | TagEnd::Image => {
                    let open = if *tag == TagEnd::Link { &mut links } else { &mut images };
                    if open.pop() == Some(true) {
                        addressed -= 1;
                        out.markup("</a>");
                    }
                }
                _ => {}
            },
            Event::Text(t) => match &mut code {
                Some((_, text)) => text.push_str(t),
                None if addressed > 0 => _ = out.text(t),
                None => linked(&mut out, t),
            },
            Event::Html(t) => match &mut raw {
                Some(text) => text.push_str(t),
                None => _ = out.text(t),
            },
            Event::Code(t) => {
                // A short word of code, such as a flag, is not broken at its hyphens.
                let word = t.chars().count() <= 24 && !t.is_empty() && !t.contains(char::is_whitespace);
                out.markup(if word { "<code class=\"word\">" } else { "<code>" }).text(t).markup("</code>");
            }
            Event::SoftBreak => _ = out.markup("\n"),
            Event::HardBreak => _ = out.markup("<br>\n"),
            Event::Rule => _ = out.markup("<hr>\n"),
            Event::InlineHtml(t) => _ = out.text(t),
            other => {
                // Nothing else is asked of the parser.
                debug_assert!(false, "{other:?}");
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn shown(source: &str) -> String {
        let target = |to: &str| if crate::links::has_scheme(to) { external(to) } else { to.strip_prefix("ok/").map(str::to_string) };
        html(source, &Fit { target: &target, top: 5, prefix: "doc-1-" }).into_string()
    }

    #[test]
    fn html_is_shown_as_text_and_no_link_runs_a_script() {
        assert_eq!(shown("a <script>alert(1)</script> b"), "<p>a &lt;script&gt;alert(1)&lt;/script&gt; b</p>\n");
        assert_eq!(shown("<img src=x onerror=alert(1)>\n<b>x</b>"), "<p>&lt;img src=x onerror=alert(1)&gt;\n&lt;b&gt;x&lt;/b&gt;</p>\n");
        assert_eq!(shown("[a](javascript:alert(1)) [b](<java\tscript:x>) ![c](data:text/html,x)"), "<p>a b c</p>\n");
        assert_eq!(shown("[a](https://x.y/\"onclick=\"z)"), "<p><a href=\"https://x.y/%22onclick=%22z\" rel=\"nofollow ugc\">a</a></p>\n");
        assert_eq!(shown("```\"><script>\n</code></pre><script>\n```"), "<pre><code>&lt;/code&gt;&lt;/pre&gt;&lt;script&gt;\n</code></pre>\n");
        assert_eq!(shown("# <script>\"'"), "<h5 id=\"doc-1-script\">&lt;script&gt;&quot;&#39;</h5>\n");
    }

    #[test]
    fn what_documentation_uses_is_shown() {
        assert_eq!(shown("# One\n### Two\n# One"), "<h5 id=\"doc-1-one\">One</h5>\n<h6 id=\"doc-1-two\">Two</h6>\n<h5 id=\"doc-1-one-1\">One</h5>\n");
        assert_eq!(shown("1. a\n2. `--flag-name` ~~b~~\n\n- c\n\n  d"), "<ol>\n<li>a</li>\n<li><code class=\"word\">--flag-name</code> <s>b</s></li>\n</ol>\n<ul>\n<li><p>c</p>\n<p>d</p>\n</li>\n</ul>\n");
        assert_eq!(shown("|a|\n|-|\n|b|"), "<div class=\"scroll\"><table>\n<thead>\n<tr>\n<th>a</th>\n</tr>\n</thead>\n<tbody>\n<tr>\n<td>b</td>\n</tr>\n</tbody>\n</table></div>\n");
        assert_eq!(shown("```rattle\nlet x = 1;\n```"), "<pre data-language=\"rattle\"><code><span class=\"k\">let</span> x = <span class=\"n\">1</span>;\n</code></pre>\n");
        assert_eq!(shown("![](ok/x.png) [![shot](ok/y.png)](ok/z)"), "<p><a href=\"x.png\">image</a> <a href=\"z\">shot</a></p>\n");
    }

    #[test]
    fn an_address_in_a_text_is_a_link_to_its_own_end() {
        let link = |to: &str| format!("<a href=\"{to}\" rel=\"nofollow ugc\">{to}</a>");
        assert_eq!(shown("See https://a.b/c_(d), (http://e.f)."), format!("<p>See {}, ({}).</p>\n", link("https://a.b/c_(d)"), link("http://e.f")));
        assert_eq!(shown("`https://a.b` xhttps://a.b https://"), "<p><code class=\"word\">https://a.b</code> xhttps://a.b https://</p>\n");
        assert_eq!(shown("[https://a.b](ok/c)"), "<p><a href=\"c\">https://a.b</a></p>\n");
    }

    /// A stranger's comment never makes a page take long.
    #[test]
    fn deep_and_unclosed_marks_end_soon() {
        let start = std::time::Instant::now();
        for source in [">".repeat(20_000) + " a", "[".repeat(50_000), "[a](".repeat(20_000), "*a_ ".repeat(20_000), "![".repeat(30_000), "https://".repeat(20_000), "http://a ".repeat(100_000), format!("http://{}", ")".repeat(400_000)), "# a\n".repeat(50_000), format!("{}{}", "![".repeat(2_000), "](a)".repeat(2_000))] {
            shown(&source);
        }
        assert!(start.elapsed().as_secs() < 10, "{:?}", start.elapsed());
    }

    #[test]
    fn what_an_editor_draws_is_made_soon() {
        for (piece, end) in [("<b> ", ""), ("![a](b) ", ""), ("[a](b) ", ""), ("![", "](a)"), ("<div>\n\n", ""), ("[", ""), ("` ", "")] {
            let docs = format!("{}{}", piece.repeat((1 << 20) / piece.len()), end.repeat((1 << 19) / 4));
            let start = std::time::Instant::now();
            tame(&docs);
            assert!(start.elapsed() < std::time::Duration::from_secs(5), "{piece:?} took {:?}", start.elapsed());
        }
    }

    #[test]
    fn what_an_editor_draws_has_no_html_no_image_and_no_link_elsewhere() {
        assert_eq!(tame("Plain `<b>` and [a](https://a.b/c), <https://a.b>.\n\n```\n<b>\n```"), "Plain `<b>` and [a](https://a.b/c), <https://a.b>.\n\n```\n<b>\n```");
        assert_eq!(tame("a <img src=x onerror=y> b\n\n<div>\nx\n</div>"), "a &lt;img src=x onerror=y> b\n\n&lt;div>\nx\n&lt;/div>");
        assert_eq!(tame("![p](https://a.b/p.png)"), "[p](https://a.b/p.png)");
        for (wild, no) in [("[a](command:run)", "command:"), ("[a](../b.md)", "../b.md"), ("![a](javascript:x)", "javascript:"), ("[![a](javascript:x)](https://ok)", "javascript:"), ("<javascript:x>", "javascript:"), ("[a][b]\n\n[b]: command:run", "command:")] {
            let html = html(&tame(wild), &Fit { target: &|to| Some(to.to_string()), top: 1, prefix: "" }).into_string();
            assert!(!html.contains(&format!("href=\"{no}")) && !html.contains("<img"), "{wild} became {html}");
        }
    }
}
