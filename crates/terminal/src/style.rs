//! How words are marked: in colour where a stream takes it, and with marks the locale can show.

use unicode_width::UnicodeWidthChar;

/// What a piece of text is, as its colour says beside its words.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Paint {
    #[default]
    Plain,
    /// A name the user types, or a heading.
    Name,
    /// Something said in passing.
    Aside,
    /// What runs now, or is selected; `hint:`.
    Active,
    Good,
    /// `error:`, and what failed.
    Bad,
    /// `warning:`.
    Doubtful,
}

/// How one stream is written to.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Style {
    pub colour: bool,
    /// Whether the locale is UTF-8.
    pub unicode: bool,
}

impl Style {
    pub fn paint(self, paint: Paint, text: &str) -> String {
        let code = match paint {
            _ if !self.colour || text.is_empty() => return text.to_string(),
            Paint::Plain => return text.to_string(),
            Paint::Name => "1",
            Paint::Aside => "2",
            Paint::Active => "1;36",
            Paint::Good => "32",
            Paint::Bad => "1;31",
            Paint::Doubtful => "1;33",
        };
        format!("\x1b[{code}m{text}\x1b[0m")
    }

    /// The Unicode mark, or what stands for it where the locale cannot show it.
    pub fn mark(self, unicode: &'static str, ascii: &'static str) -> &'static str {
        if self.unicode { unicode } else { ascii }
    }

    pub fn tick(self) -> &'static str {
        self.mark("✓", "+")
    }

    pub fn cross(self) -> &'static str {
        self.mark("✗", "x")
    }

    /// Before the path of what was made.
    pub fn arrow(self) -> &'static str {
        self.mark("→", "->")
    }

    /// Between two facts of one line.
    pub fn dot(self) -> &'static str {
        self.mark(" · ", ", ")
    }

    /// Before what is selected.
    pub fn pointer(self) -> &'static str {
        self.mark("›", ">")
    }
}

/// One row of a block: pieces of text, each with its paint.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Row(Vec<(Paint, String)>);

fn columns(c: char) -> usize {
    c.width().unwrap_or(0)
}

/// How many columns a text takes.
pub fn width(text: &str) -> usize {
    text.chars().map(columns).sum()
}

impl Row {
    pub fn new() -> Row {
        Row::default()
    }

    /// The row with `text` after it. A control character, which could move the cursor, is a space.
    pub fn with(mut self, paint: Paint, text: &str) -> Row {
        self.0.push((paint, text.chars().map(|c| if c.is_control() { ' ' } else { c }).collect()));
        self
    }

    pub fn width(&self) -> usize {
        self.0.iter().map(|(_, t)| width(t)).sum()
    }

    /// The row with `text` at its right end, in `room` columns.
    pub fn right(self, room: usize, paint: Paint, text: &str) -> Row {
        let gap = room.saturating_sub(self.width() + width(text)).max(2);
        self.with(Paint::Plain, &" ".repeat(gap)).with(paint, text)
    }

    /// The row in at most `room` columns, what does not fit cut and marked.
    pub fn render(&self, style: Style, room: usize) -> String {
        let cut = style.mark("…", "...");
        let whole = self.width() <= room;
        let mut left = if whole { room } else { room.saturating_sub(width(cut)) };
        let mut out = String::new();
        for (paint, text) in &self.0 {
            let mut fits = String::new();
            for c in text.chars() {
                if columns(c) > left {
                    left = 0;
                    break;
                }
                left -= columns(c);
                fits.push(c);
            }
            if !fits.is_empty() {
                out.push_str(&style.paint(*paint, &fits));
            }
        }
        if !whole {
            out.push_str(cut);
        }
        out
    }
}

/// Whether the locale that these variables name is UTF-8: the first that is set to something
/// decides, `LC_ALL`, `LC_CTYPE`, then `LANG`.
pub fn utf8_locale(value: impl Fn(&str) -> Option<String>) -> bool {
    ["LC_ALL", "LC_CTYPE", "LANG"]
        .into_iter()
        .find_map(|name| value(name).filter(|v| !v.is_empty()))
        .is_some_and(|v| v.split_once('.').is_some_and(|(_, set)| ["utf-8", "utf8"].contains(&set.split('@').next().unwrap_or_default().to_ascii_lowercase().as_str())))
}

/// `41 s`, `1 min 12 s`, `1 h 2 min`.
pub fn time_text(seconds: u64) -> String {
    match seconds {
        0..60 => format!("{seconds} s"),
        60..3600 => format!("{} min {} s", seconds / 60, seconds % 60),
        _ => format!("{} h {} min", seconds / 3600, seconds % 3600 / 60),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const PLAIN: Style = Style { colour: false, unicode: true };

    #[test]
    fn the_first_locale_variable_that_is_set_decides() {
        let locale = |vars: &[(&str, &str)]| utf8_locale(|k| vars.iter().find(|(n, _)| *n == k).map(|(_, v)| v.to_string()));
        assert!(locale(&[("LANG", "en_GB.UTF-8")]));
        assert!(locale(&[("LC_ALL", ""), ("LC_CTYPE", "C.utf8")]));
        assert!(locale(&[("LANG", "de_DE.UTF-8@euro")]));
        assert!(!locale(&[("LC_ALL", "C"), ("LANG", "en_GB.UTF-8")]));
        assert!(!locale(&[("LANG", "en_GB.ISO-8859-1")]));
        assert!(!locale(&[]));
    }

    #[test]
    fn a_plain_style_adds_nothing() {
        let plain = Style::default();
        assert_eq!((plain.paint(Paint::Bad, "error:").as_str(), plain.tick(), plain.arrow(), plain.dot()), ("error:", "+", "->", ", "));
        assert_eq!(Style { colour: true, unicode: true }.paint(Paint::Bad, "error:"), "\x1b[1;31merror:\x1b[0m");
    }

    #[test]
    fn a_row_is_cut_to_its_room_by_columns() {
        let row = Row::new().with(Paint::Name, "ab").with(Paint::Plain, "漢字cd");
        assert_eq!(row.width(), 8);
        assert_eq!(row.render(PLAIN, 8), "ab漢字cd");
        assert_eq!(row.render(PLAIN, 7), "ab漢字…");
        // Half of a wide character is none of it.
        assert_eq!(row.render(PLAIN, 6), "ab漢…");
        assert_eq!(row.render(Style::default(), 7), "ab漢...");
    }

    #[test]
    fn a_row_moves_no_cursor() {
        assert_eq!(Row::new().with(Paint::Plain, "a\x1b[2J\r\nb").render(PLAIN, 80), "a [2J  b");
    }

    #[test]
    fn times_are_told_in_two_units() {
        assert_eq!([0, 59, 60, 72, 3599, 3720].map(time_text), ["0 s", "59 s", "1 min 0 s", "1 min 12 s", "59 min 59 s", "1 h 2 min"]);
    }
}
