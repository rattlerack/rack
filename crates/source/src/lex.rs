//! The tokens of Rattle and AnTT. Together they are the text, byte for byte.
//!
//! Rattle holds AnTT between braces, in clauses, ghosts and `prove!`. AnTT has comments, strings and names of its own, so
//! where such a text starts and ends decides how the rest is read. Both follow the compiler: [`Finder`] is its rule for the
//! start, and [`antt_token`] steps as its scan for the end does.

/// What a token is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Lexeme {
    Space,
    Comment,
    /// `///` or `/** */`, the documentation of what follows.
    Doc,
    /// `//!` or `/*! */`, the documentation of what it is in.
    InnerDoc,
    /// A string, a character or a byte.
    Quoted,
    Lifetime,
    Number,
    Word,
    /// Punctuation, or a character that has no place in the language.
    Mark,
    /// The braces of Rattle around an AnTT text.
    OpenAntt,
    CloseAntt,
}

/// A token of a text.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Lexed<'a> {
    pub kind: Lexeme,
    pub text: &'a str,
    /// Where it starts, in bytes.
    pub at: usize,
    /// It is AnTT.
    pub antt: bool,
}

fn byte(s: &[u8], i: usize) -> u8 {
    s.get(i).copied().unwrap_or(0)
}

fn is_word(b: u8) -> bool {
    b == b'_' || b.is_ascii_alphanumeric()
}

fn word_end(s: &[u8], from: usize) -> usize {
    from + s[from.min(s.len())..].iter().take_while(|b| is_word(**b)).count()
}

fn line_end(s: &[u8]) -> usize {
    s.iter().position(|b| *b == b'\n').unwrap_or(s.len())
}

/// The length of the block comment that starts `s`, or all of it when none closes it.
fn block_comment(s: &[u8], open: &[u8], close: &[u8]) -> usize {
    let (mut depth, mut i) = (0usize, 0);
    while i < s.len() {
        if s[i..].starts_with(open) {
            depth += 1;
            i += open.len();
        } else if s[i..].starts_with(close) {
            depth -= 1;
            i += close.len();
            if depth == 0 {
                return i;
            }
        } else {
            i += 1;
        }
    }
    s.len()
}

/// The length of the raw string that starts `s`, if one does: r"…", r#"…"#, br"…" or cr"…".
fn raw_string(s: &[u8]) -> Option<usize> {
    let letters = if matches!(byte(s, 0), b'b' | b'c') { 2 } else { 1 };
    if byte(s, letters - 1) != b'r' {
        return None;
    }
    let hashes = s[letters.min(s.len())..].iter().take_while(|b| **b == b'#').count();
    let open = letters + hashes;
    if byte(s, open) != b'"' {
        return None;
    }
    let closes = |i: usize| s[i] == b'"' && s.len() - i > hashes && s[i + 1..i + 1 + hashes].iter().all(|b| *b == b'#');
    Some((open + 1..s.len()).find(|i| closes(*i)).map_or(s.len(), |i| i + 1 + hashes))
}

/// Where a quote was looked for that never came. A string that nothing closes is only its quote, and what follows is read as
/// code, with its own quotes: each would else be a search to the end of the text.
#[derive(Default)]
pub(crate) struct Unclosed {
    /// By the quote, `"` or `'`: whether such a search has passed each place of the text. Empty before the first.
    passed: [Vec<bool>; 2],
}

/// The token of `text` at `at` that starts with a quote: a string, a character or a lifetime.
fn quoted(text: &[u8], at: usize, unclosed: &mut Unclosed) -> (Lexeme, usize) {
    let s = &text[at..];
    let (quote, first) = (byte(s, 0), byte(s, 1));
    let one = match first {
        0..0x80 => 1,
        0x80..0xe0 => 2,
        0xe0..0xf0 => 3,
        _ => 4,
    };
    if quote == b'"' || first == b'\\' || byte(s, 1 + one) == quote {
        let passed = &mut unclosed.passed[usize::from(quote == b'\'')];
        let mut i = 1;
        while i < s.len() && s[i] != quote && !passed.get(at + i).is_some_and(|p| *p) {
            i += if s[i] == b'\\' { 2 } else { 1 };
        }
        if i < s.len() && s[i] == quote {
            return (Lexeme::Quoted, i + 1);
        }
        let end = i.min(s.len());
        passed.resize(text.len(), false);
        i = 1;
        while i < end {
            passed[at + i] = true;
            i += if s[i] == b'\\' { 2 } else { 1 };
        }
        return (Lexeme::Mark, 1);
    }
    if is_word(first) { (Lexeme::Lifetime, word_end(s, 1)) } else { (Lexeme::Mark, 1) }
}

fn number(s: &[u8]) -> usize {
    let digits = |from: usize| from + s[from.min(s.len())..].iter().take_while(|b| b.is_ascii_digit() || **b == b'_').count();
    let mut end = digits(0);
    if byte(s, end) == b'.' && byte(s, end + 1) != b'.' && !is_word(byte(s, end + 1)) {
        return end + 1;
    }
    if byte(s, end) == b'.' && byte(s, end + 1).is_ascii_digit() {
        end = digits(end + 1);
    }
    if matches!(byte(s, end), b'e' | b'E') && matches!(byte(s, end + 1), b'+' | b'-') {
        end += 2;
    }
    word_end(s, end)
}

const MARKS: [&[u8]; 26] = [
    b"<<=", b">>=", b"..=", b"<<", b">>", b"<=", b">=", b"==", b"!=", b"&&", b"||", b"::", b"->", b"=>", b"..", b"+=", b"-=", b"*=", b"/=", b"%=", b"&=", b"|=", b"^=", b"/*", b"*/", b"//",
];

/// Rattle's token in `text` at `at`, which is before its end.
pub(crate) fn rattle_token(text: &[u8], at: usize, unclosed: &mut Unclosed) -> (Lexeme, usize) {
    let s = &text[at..];
    let c = s[0];
    if c.is_ascii_whitespace() {
        return (Lexeme::Space, s.iter().take_while(|b| b.is_ascii_whitespace()).count());
    }
    if s.starts_with(b"//") {
        let kind = match (byte(s, 2), byte(s, 3)) {
            (b'/', b'/') => Lexeme::Comment,
            (b'/', _) => Lexeme::Doc,
            (b'!', _) => Lexeme::InnerDoc,
            _ => Lexeme::Comment,
        };
        return (kind, line_end(s));
    }
    if s.starts_with(b"/*") {
        let kind = match (byte(s, 2), byte(s, 3)) {
            (b'!', _) => Lexeme::InnerDoc,
            (b'*', b'*' | b'/') => Lexeme::Comment,
            (b'*', _) => Lexeme::Doc,
            _ => Lexeme::Comment,
        };
        return (kind, block_comment(s, b"/*", b"*/"));
    }
    if c == b'"' || c == b'\'' {
        return quoted(text, at, unclosed);
    }
    if c.is_ascii_digit() {
        return (Lexeme::Number, number(s));
    }
    if is_word(c) {
        if let Some(len) = raw_string(s) {
            return (Lexeme::Quoted, len);
        }
        // `b'a` is a name and a lifetime.
        let lifetime_second = byte(s, 1) == b'\'' && is_word(byte(s, 2)) && byte(s, 3) != b'\'';
        if (c == b'b' && matches!(byte(s, 1), b'"' | b'\'') && !lifetime_second) || (c == b'c' && byte(s, 1) == b'"') {
            let (kind, len) = quoted(text, at + 1, unclosed);
            return if kind == Lexeme::Quoted { (kind, 1 + len) } else { (Lexeme::Word, 1) };
        }
        if s.starts_with(b"r#") && is_word(byte(s, 2)) {
            let end = word_end(s, 2);
            if may_be_raw(&s[2..end]) {
                return (Lexeme::Word, end);
            }
        }
        return (Lexeme::Word, word_end(s, 0));
    }
    if c >= 0x80 {
        return (Lexeme::Mark, s.iter().take_while(|b| **b >= 0x80).count());
    }
    (Lexeme::Mark, MARKS.iter().find(|m| s.starts_with(m)).map_or(1, |m| m.len()))
}

/// Rattle's keywords, some of them kept for later.
const KEYWORDS: [&str; 55] = [
    "as", "break", "continue", "else", "ensures", "false", "fn", "if", "let", "loop", "mut", "pub", "requires", "return", "true", "use", "while", "Self", "abstract", "async", "await",
    "become", "box", "const", "crate", "do", "dyn", "enum", "extern", "final", "for", "gen", "ghost", "impl", "in", "macro", "match", "mod", "move", "override", "priv", "ref", "self",
    "static", "struct", "super", "trait", "try", "type", "typeof", "unsafe", "unsized", "virtual", "where", "yield",
];

/// Words that are keywords only where a clause or an item may start.
const SOMETIMES: [&str; 6] = ["always", "canceled", "macro_rules", "panics_only_if", "total_if", "union"];

const ANTT_KEYWORDS: [&str; 16] = ["abbrev", "as", "case", "data", "def", "elim", "from", "in", "let", "mod", "mutual", "pub", "record", "use", "where", "within"];

fn may_be_raw(word: &[u8]) -> bool {
    KEYWORDS.iter().any(|k| k.as_bytes() == word) && !matches!(word, b"crate" | b"Self" | b"self" | b"super" | b"ensures" | b"ghost" | b"requires")
}

/// A name, and no keyword.
pub(crate) fn is_name(t: &Lexed) -> bool {
    t.kind == Lexeme::Word && t.text != "_" && !KEYWORDS.contains(&t.text)
}

/// Whether a page shows the token as a keyword of its language.
pub fn is_keyword(t: &Lexed) -> bool {
    t.kind == Lexeme::Word && if t.antt { ANTT_KEYWORDS.contains(&t.text) || t.text == "λ" } else { KEYWORDS.contains(&t.text) || SOMETIMES.contains(&t.text) }
}

/// Whether a character ends a word of AnTT.
fn ends_antt_word(s: &[u8]) -> bool {
    matches!(byte(s, 0), 0 | b' ' | b'\n' | b'(' | b')' | b'{' | b'}' | b'.' | b';' | b',' | b'@' | b'"') || s.starts_with("«".as_bytes()) || s.starts_with("»".as_bytes()) || s.starts_with("⦃".as_bytes()) || s.starts_with("⦄".as_bytes())
}

/// The length of AnTT's byte literal at the start of `s`, such as `b'}'`, if one is there.
fn antt_byte(s: &[u8]) -> Option<usize> {
    if !s.starts_with(b"b'") {
        return None;
    }
    let len = match (byte(s, 2), byte(s, 3)) {
        (b'\\', b'\\' | b'"' | b'\'' | b'n' | b'r' | b't' | b'0') => 5,
        (b'\\' | b'\'', _) => return None,
        (b' '..=b'~', _) => 4,
        _ => return None,
    };
    // At the end of a text there is no byte, which ends no literal for the compiler: its `}` always follows.
    (byte(s, len - 1) == b'\'' && s.len() > len && ends_antt_word(&s[len..])).then_some(len)
}

/// AnTT's token at the start of `s`, which is not empty. `after_dot` says that a `.` comes right before it, where `b'` starts
/// a name.
fn antt_token(s: &[u8], after_dot: bool) -> (Lexeme, usize) {
    if matches!(s[0], b' ' | b'\n') {
        return (Lexeme::Space, s.iter().take_while(|b| matches!(b, b' ' | b'\n')).count());
    }
    if s.starts_with(b"--") {
        return (Lexeme::Comment, line_end(s));
    }
    if s.starts_with(b"{-") {
        return (Lexeme::Comment, block_comment(s, b"{-", b"-}"));
    }
    if !after_dot && let Some(len) = antt_byte(s) {
        return (Lexeme::Quoted, len);
    }
    if s[0] == b'"' {
        let mut i = 1;
        while i < s.len() && s[i] != b'\n' {
            if s[i] == b'"' {
                return (Lexeme::Quoted, i + 1);
            }
            i += if s[i] == b'\\' && byte(s, i + 1) != b'\n' { 2 } else { 1 };
        }
        return (Lexeme::Quoted, i.min(s.len()));
    }
    let (open, close) = ("«".as_bytes(), "»".as_bytes());
    if s.starts_with(open) {
        let line = &s[..line_end(s)];
        let end = line.windows(close.len()).position(|w| w == close);
        return (Lexeme::Word, end.map_or(line.len(), |i| i + close.len()));
    }
    if matches!(s[0], b'(' | b')' | b'{' | b'}' | b'.' | b';' | b',' | b'@') {
        return (Lexeme::Mark, 1);
    }
    for wide in ["⦃", "⦄", "»"] {
        if s.starts_with(wide.as_bytes()) {
            return (Lexeme::Mark, wide.len());
        }
    }
    let blank = |b: &u8| matches!(b, b'\t' | b'\r');
    if blank(&s[0]) {
        return (Lexeme::Space, s.iter().take_while(|b| blank(b)).count());
    }
    let mut i = 1;
    while i < s.len() && !ends_antt_word(&s[i..]) && !s[i..].starts_with(b"{-") && !blank(&s[i]) {
        i += 1;
    }
    let all_digits = s[..i].iter().all(u8::is_ascii_digit);
    (if all_digits { Lexeme::Number } else { Lexeme::Word }, i)
}

/// What the last tokens of Rattle were, for [`Finder`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum After {
    Other,
    Dollar,
    /// One that a name has to follow, such as `->`.
    Prefix,
    Fn,
    /// A clause's keyword, and its `*` if it has one.
    Keyword,
    /// `for`, in a function's header.
    For,
    Ghost,
    GhostName,
    Prove,
    /// A clause's label, the `:` or `=` of a ghost, or the `!` of a `prove!`.
    Opening,
    Text,
}

/// Finds the braces that hold AnTT, by the tokens before them, as the compiler does where it has not parsed them.
struct Finder {
    after: After,
    /// How many brackets are open.
    depth: usize,
    /// That of the function's header it is in. Only there does a word such as `spec` start a clause.
    header: Option<usize>,
}

impl Finder {
    /// Takes the next token, neither space nor comment, and says whether it is a `{` that opens AnTT.
    fn opens(&mut self, t: &Lexed) -> bool {
        if t.text == "{" && matches!(self.after, After::Keyword | After::Ghost | After::Opening) {
            self.after = After::Text;
            return true;
        }
        let (text, after, name) = (t.text, self.after, is_name(t));
        let in_header = self.header == Some(self.depth);
        if after == After::Fn && (name || text == "$") {
            self.header = Some(self.depth);
        } else if in_header && matches!(text, ";" | "{" | "}" | ")" | "]") {
            self.header = None;
        }
        match text {
            "(" | "[" | "{" => self.depth += 1,
            ")" | "]" | "}" => self.depth = self.depth.saturating_sub(1),
            _ => {}
        }
        self.after = match text {
            "$" => After::Dollar,
            _ if after == After::Dollar && name => After::Other,
            "prove" if !matches!(after, After::Keyword | After::Ghost) => After::Prove,
            "!" if after == After::Prove => After::Opening,
            ":" if after == After::GhostName => After::Opening,
            "->" | ":" | "::" | "+" | "&" | "const" | "dyn" | "impl" | "mut" => After::Prefix,
            _ if after == After::Prefix && name => After::Other,
            "fn" => After::Fn,
            "ensures" | "requires" => After::Keyword,
            "always" | "canceled" | "panics_only_if" | "spec" | "total_if" if in_header => After::Keyword,
            "for" if in_header => After::For,
            _ if after == After::For && t.kind == Lexeme::Quoted => After::Opening,
            "ghost" if after != After::Dollar => After::Ghost,
            "*" if after == After::Keyword => After::Keyword,
            "=" if matches!(after, After::GhostName | After::Text) => After::Opening,
            _ if name && after == After::Keyword => After::Opening,
            _ if name && after == After::Ghost => After::GhostName,
            _ => After::Other,
        };
        false
    }
}

/// Reads AnTT from `i` on, to its end or, with `inside`, to the `}` that closes it, which is left.
fn read_antt<'a>(code: &'a str, mut i: usize, inside: bool, out: &mut Vec<Lexed<'a>>) -> usize {
    let s = code.as_bytes();
    let (mut depth, mut after_dot) = (0usize, false);
    while i < s.len() {
        let (kind, len) = antt_token(&s[i..], after_dot);
        let text = &code[i..i + len];
        if kind == Lexeme::Mark {
            match text {
                "{" => depth += 1,
                "}" if depth == 0 && inside => return i,
                "}" => depth = depth.saturating_sub(1),
                _ => {}
            }
        }
        after_dot = text == ".";
        out.push(Lexed { kind, text, at: i, antt: true });
        i += len;
    }
    i
}

/// The tokens of Rattle source.
pub fn lex(code: &str) -> Vec<Lexed<'_>> {
    let s = code.as_bytes();
    let mut out = Vec::new();
    let mut unclosed = Unclosed::default();
    let mut finder = Finder { after: After::Other, depth: 0, header: None };
    let mut i = 0;
    // A byte order mark is no part of the source.
    if let Some(mark) = code.get(..3).filter(|m| *m == "\u{feff}") {
        out.push(Lexed { kind: Lexeme::Space, text: mark, at: 0, antt: false });
        i = mark.len();
    }
    // Nor is a line for the shell.
    if s[i..].starts_with(b"#!") && s[i + 2..].iter().find(|b| !b.is_ascii_whitespace()) != Some(&b'[') {
        let end = i + line_end(&s[i..]);
        out.push(Lexed { kind: Lexeme::Comment, text: &code[i..end], at: i, antt: false });
        i = end;
    }
    while i < s.len() {
        let (kind, len) = rattle_token(s, i, &mut unclosed);
        let t = Lexed { kind, text: &code[i..i + len], at: i, antt: false };
        i += len;
        if matches!(kind, Lexeme::Space | Lexeme::Comment | Lexeme::Doc | Lexeme::InnerDoc) || !finder.opens(&t) {
            out.push(t);
            continue;
        }
        out.push(Lexed { kind: Lexeme::OpenAntt, ..t });
        i = read_antt(code, i, true, &mut out);
        if i < s.len() {
            out.push(Lexed { kind: Lexeme::CloseAntt, text: &code[i..i + 1], at: i, antt: false });
            i += 1;
        }
    }
    out
}

/// The tokens of AnTT source, a file of a crate's specs or proofs.
pub fn lex_antt(code: &str) -> Vec<Lexed<'_>> {
    let mut out = Vec::new();
    read_antt(code, 0, false, &mut out);
    out
}
