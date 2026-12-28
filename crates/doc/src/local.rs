//! The pages of `rack doc`: files that a browser opens with no server and no network.

use std::collections::BTreeMap;

use crate::links::relative;
use crate::pages::{Shelf, Subject, Unshown};
use crate::{Html, Page, Place, STYLE};

/// A crate, and why it is among the pages.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Local {
    pub subject: Subject,
    pub description: String,
    pub part: Part,
}

/// What a crate is to the project.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Part {
    /// The project's own, or a member of its workspace: what its contracts say is proved once `rack build` passes.
    Own,
    Can,
    /// A can that only its tests use.
    TestCan,
}

/// Files, by path from the folder they are for.
pub type Pages = BTreeMap<String, String>;

/// The first page's file.
pub const INDEX: &str = "index.html";
const STYLE_FILE: &str = "style.css";

/// Styles and fonts from this folder's own files alone, and no script from anywhere.
const POLICY: &str = "default-src 'none'; style-src 'self' file:; font-src data:; base-uri 'none'; form-action 'none'";

const FONTS: [(&str, &[u8]); 5] = [
    ("fonts/lexend.woff2", include_bytes!("../assets/fonts/lexend.woff2")),
    ("fonts/plex-sans.woff2", include_bytes!("../assets/fonts/plex-sans.woff2")),
    ("fonts/plex-sans-italic.woff2", include_bytes!("../assets/fonts/plex-sans-italic.woff2")),
    ("fonts/plex-mono.woff2", include_bytes!("../assets/fonts/plex-mono.woff2")),
    ("fonts/plex-mono-bold.woff2", include_bytes!("../assets/fonts/plex-mono-bold.woff2")),
];
const LICENSES: [(&str, &str); 2] = [("LICENSE-Lexend.txt", include_str!("../../../notices/fonts/LICENSE-Lexend.txt")), ("LICENSE-IBM-Plex.txt", include_str!("../../../notices/fonts/LICENSE-IBM-Plex.txt"))];

/// Standard padded base64.
fn base64(data: &[u8]) -> String {
    const DIGITS: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(data.len().div_ceil(3) * 4);
    for chunk in data.chunks(3) {
        let n = chunk.iter().chain([0, 0].iter()).take(3).fold(0u32, |n, b| n << 8 | u32::from(*b));
        for i in 0..4 {
            out.push(if i <= chunk.len() { DIGITS[(n >> (18 - 6 * i)) as usize & 63] as char } else { '=' });
        }
    }
    out
}

/// The stylesheet with its fonts in it: a browser may take each file of a folder for another site's, and then loads no font from one.
fn style() -> String {
    FONTS.iter().fold(STYLE.to_string(), |css, (file, data)| css.replace(&format!("url(\"{file}\")"), &format!("url(\"data:font/woff2;base64,{}\")", base64(data))))
}

fn page(file: &str, title: &str, body: &Html) -> String {
    let mut out = Html::new();
    out.markup("<!doctype html>\n<html lang=\"en\">\n<head>\n<meta charset=\"utf-8\">\n<meta http-equiv=\"Content-Security-Policy\" content=\"").text(POLICY);
    out.markup("\">\n<meta name=\"viewport\" content=\"width=device-width, initial-scale=1\">\n<title>").text(title).markup("</title>\n<meta name=\"color-scheme\" content=\"light dark\">\n<link rel=\"stylesheet\" href=\"");
    out.text(&relative(file, STYLE_FILE)).markup("\">\n</head>\n<body>\n<main id=\"main\"><div class=\"wrap\">\n").html(body).markup("</div></main>\n</body>\n</html>\n");
    out.into_string()
}

/// Every page of the crates, the project's own first.
pub fn local_pages(crates: Vec<Local>) -> Result<Pages, Unshown> {
    let about: Vec<(Local, String)> = crates.into_iter().map(|c| { let file = Page::Reference.file(&c.subject.name, &c.subject.version, Place::Files); (c, file) }).collect();
    let shelf = Shelf::new(Place::Files, about.iter().map(|(c, _)| c.subject.clone()).collect())?;
    let mut out = Pages::from([(STYLE_FILE.to_string(), style())]);
    out.extend(LICENSES.map(|(name, text)| (name.to_string(), text.to_string())));

    let mut index = Html::new();
    let own: Vec<&str> = about.iter().filter(|(c, _)| c.part == Part::Own).map(|(c, _)| c.subject.name.as_str()).collect();
    index.markup("<h1>Reference</h1>\n");
    for (part, title) in [(Part::Own, "This project"), (Part::Can, "Its cans"), (Part::TestCan, "The cans of its tests")] {
        let mut of = about.iter().filter(|(c, _)| c.part == part).peekable();
        if of.peek().is_none() {
            continue;
        }
        index.markup("<h2>").markup(title).markup("</h2>\n<ul class=\"cans\">\n");
        for (c, file) in of {
            index.markup("<li><h3><a href=\"").text(&relative(INDEX, file)).markup("\">").text(&c.subject.name).markup("</a> <span class=\"version\">").text(&c.subject.version).markup("</span></h3>");
            if !c.description.is_empty() {
                index.markup("<p>").text(&c.description).markup("</p>");
            }
            index.markup("</li>\n");
        }
        index.markup("</ul>\n");
    }
    out.insert(INDEX.into(), page(INDEX, &format!("{} reference", own.join(", ")), &index));

    for (subject, p) in shelf.pages() {
        let (c, _) = about.iter().find(|(c, _)| c.subject.name == subject.name && c.subject.version == subject.version).expect("each page is of a crate given");
        let file = p.file(&subject.name, &subject.version, Place::Files);
        let mut body = Html::new();
        body.markup("<header class=\"can-head\">\n<p class=\"small\"><a href=\"").text(&relative(&file, INDEX)).markup("\">All crates</a></p>\n<h1>").text(&subject.name).markup(" <span class=\"version\">").text(&subject.version).markup("</span></h1>\n");
        if !c.description.is_empty() {
            body.markup("<p class=\"lead\">").text(&c.description).markup("</p>\n");
        }
        body.markup(match c.part {
            Part::Own => "<p>The contracts here are as the source has them. They are proved once <code>rack build</code> passes.</p>\n",
            Part::Can => "",
            Part::TestCan => "<p>Only the tests of this project can use it.</p>\n",
        });
        body.markup("<nav class=\"tabs\" aria-label=\"").text(&subject.name).markup("\">");
        for (label, to) in [("Reference", Page::Reference), ("Source", Page::Files)] {
            let current = (to == Page::Reference) == (p == Page::Reference);
            body.markup("<a href=\"").text(&relative(&file, &to.file(&subject.name, &subject.version, Place::Files))).markup(if current { "\" aria-current=\"page\">" } else { "\">" }).markup(label).markup("</a>");
        }
        body.markup("</nav>\n</header>\n").html(&shelf.draw(&subject.name, &subject.version, p));
        let title = match p {
            Page::Reference => format!("{} {} reference", subject.name, subject.version),
            Page::Files => format!("{} {} source", subject.name, subject.version),
            Page::File(path) => format!("{path} of {} {}", subject.name, subject.version),
        };
        out.insert(file.clone(), page(&file, &title, &body));
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn base64_is_padded() {
        assert_eq!(["", "f", "fo", "foo", "foob"].map(|s| base64(s.as_bytes())), ["", "Zg==", "Zm8=", "Zm9v", "Zm9vYg=="]);
    }

    #[test]
    fn the_stylesheet_names_no_other_file() {
        let css = style();
        assert_eq!(css.matches("url(").count(), FONTS.len());
        assert_eq!(css.matches("url(\"data:font/woff2;base64,").count(), FONTS.len());
    }
}
