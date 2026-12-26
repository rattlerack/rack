//! HTML that is safe by construction: markup is what this crate's own code says, and any other text is escaped.

/// A piece of a page.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Html(String);

impl Html {
    pub fn new() -> Html {
        Html::default()
    }

    /// Adds markup. It is written in this program, never read from a file.
    pub fn markup(&mut self, markup: &'static str) -> &mut Html {
        self.0.push_str(markup);
        self
    }

    /// Adds text, for the content of an element or the value of an attribute in quotes.
    pub fn text(&mut self, text: &str) -> &mut Html {
        for c in text.chars() {
            match c {
                '&' => self.0.push_str("&amp;"),
                '<' => self.0.push_str("&lt;"),
                '>' => self.0.push_str("&gt;"),
                '"' => self.0.push_str("&quot;"),
                '\'' => self.0.push_str("&#39;"),
                c => self.0.push(c),
            }
        }
        self
    }

    pub fn number(&mut self, n: usize) -> &mut Html {
        self.0.push_str(&n.to_string());
        self
    }

    pub fn html(&mut self, inner: &Html) -> &mut Html {
        self.0.push_str(&inner.0);
        self
    }

    /// Adds an element with a class, or the text alone without one.
    pub fn classed(&mut self, class: Option<&'static str>, text: &str) -> &mut Html {
        let Some(class) = class else { return self.text(text) };
        self.markup("<span class=\"").markup(class).markup("\">").text(text).markup("</span>")
    }

    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }

    pub fn into_string(self) -> String {
        self.0
    }
}
