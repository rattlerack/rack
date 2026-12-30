//! What a BUILD.bazel that somebody else wrote says, as far as its text alone tells: the calls that it makes, each with its arguments. Nothing is run.
//!
//! Read are plain values, the constants of the file's own top level and `+` on them, which is how nearly all such files are written. What is
//! anything else, such as a `select`, is [`Value::Unread`], with what stands there. A file is a stranger's: reading it takes time and memory
//! in proportion to its size, and its brackets are never followed deeper than [`MAX_NESTING`].

use std::collections::{HashMap, HashSet};
use std::fmt;

/// The longest file that is read. Those that people write have some thousand bytes.
pub const MAX_BYTES: usize = 1 << 20;

/// How deep the lists of a value may lie in each other.
pub const MAX_NESTING: usize = 32;

/// The most that all uses of constants together may copy, in values and bytes: `B = A + A`, `C = B + B` and so on would else fill the memory.
const MAX_COPIED: usize = 1 << 18;

/// The most arguments that a call may have. Rattle's rules take some fifty.
const MAX_ARGUMENTS: usize = 512;

/// The longest name that is told of.
const MAX_SHOWN: usize = 64;

/// The words that start a statement which no BUILD file may have.
const STATEMENTS: [&str; 15] = ["assert", "break", "class", "continue", "def", "elif", "else", "for", "from", "if", "import", "pass", "return", "while", "with"];

/// What a token is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Name,
    Number,
    /// A string, with its quotes and what stands before them.
    Text,
    /// Punctuation.
    Mark,
    /// The end of a statement: a line's, outside all brackets, or a `;`.
    End,
}

/// A token of a text. Spaces and comments are none.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Token<'a> {
    pub kind: Kind,
    pub text: &'a str,
    /// Where it starts, in bytes.
    pub at: usize,
    pub line: usize,
    /// Of a bracket that opens, where the one is that closes it. Of any other, its own place.
    pub closes: usize,
}

/// Why a file is not read at all.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Unplain {
    /// None where it is of the whole file.
    pub line: Option<usize>,
    pub why: String,
}

impl fmt::Display for Unplain {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self.line {
            Some(line) => write!(f, "in line {line} {}", self.why),
            None => f.write_str(&self.why),
        }
    }
}

fn unplain<T>(line: usize, why: impl Into<String>) -> Result<T, Unplain> {
    Err(Unplain { line: Some(line), why: why.into() })
}

fn is_word(b: u8) -> bool {
    b == b'_' || b.is_ascii_alphanumeric()
}

const MARKS: [&[u8]; 19] = [b"//=", b"<<=", b">>=", b"**", b"//", b"<<", b">>", b"<=", b">=", b"==", b"!=", b"+=", b"-=", b"*=", b"/=", b"%=", b"&=", b"|=", b"^="];

/// The length of the string that starts `s` with a quote, or none where nothing closes it. A backslash keeps what follows it from closing the
/// string, in a raw one too.
fn string_length(s: &[u8]) -> Option<usize> {
    let quote = s[0];
    let triple = s.len() >= 3 && s[1] == quote && s[2] == quote;
    let mut i = if triple { 3 } else { 1 };
    while i < s.len() {
        match s[i] {
            b'\\' if s[i + 1..].starts_with(b"\r\n") => i += 3,
            b'\\' => i += 2,
            b'\n' if !triple => return None,
            b if b == quote && !triple => return Some(i + 1),
            b if b == quote && s[i..].len() >= 3 && s[i + 1] == quote && s[i + 2] == quote => return Some(i + 3),
            _ => i += 1,
        }
    }
    None
}

/// The tokens of Starlark, a BUILD file's or a .bzl file's.
pub fn tokens(text: &str) -> Result<Vec<Token<'_>>, Unplain> {
    let s = text.as_bytes();
    let mut out: Vec<Token> = Vec::new();
    let mut open: Vec<usize> = Vec::new();
    let (mut i, mut line) = (0, 1);
    while i < s.len() {
        let (kind, len) = match s[i] {
            b'\n' | b';' if open.is_empty() => (Kind::End, 1),
            b'\n' | b' ' | b'\t' | b'\r' => {
                line += usize::from(s[i] == b'\n');
                i += 1;
                continue;
            }
            b'#' => {
                i += s[i..].iter().position(|b| *b == b'\n').unwrap_or(s.len() - i);
                continue;
            }
            b'\\' if s[i + 1..].starts_with(b"\n") || s[i + 1..].starts_with(b"\r\n") => {
                i += if s[i + 1] == b'\n' { 2 } else { 3 };
                line += 1;
                continue;
            }
            b'"' | b'\'' => match string_length(&s[i..]) {
                Some(len) => (Kind::Text, len),
                None => return unplain(line, "a string has no end"),
            },
            b if b.is_ascii_digit() || (b == b'.' && s.get(i + 1).is_some_and(u8::is_ascii_digit)) => (Kind::Number, s[i..].iter().take_while(|b| is_word(**b) || **b == b'.').count()),
            b if is_word(b) => {
                let len = s[i..].iter().take_while(|b| is_word(**b)).count();
                let prefix = matches!(&s[i..i + len], b"r" | b"b" | b"rb" | b"br");
                match s.get(i + len).filter(|b| prefix && matches!(b, b'"' | b'\'')).map(|_| string_length(&s[i + len..])) {
                    None => (Kind::Name, len),
                    Some(Some(quoted)) => (Kind::Text, len + quoted),
                    Some(None) => return unplain(line, "a string has no end"),
                }
            }
            b if b"+-*/%=<>|&^~.,:()[]{}".contains(&b) || s[i..].starts_with(b"!=") => (Kind::Mark, MARKS.iter().find(|m| s[i..].starts_with(m)).map_or(1, |m| m.len())),
            _ => {
                let c = text[i..].chars().next().unwrap_or_default();
                return unplain(line, format!("there is {c:?}, which has no place in a BUILD file"));
            }
        };
        let (here, text, at) = (out.len(), &text[i..i + len], i);
        match text {
            "(" | "[" | "{" => open.push(here),
            ")" | "]" | "}" => match open.pop() {
                Some(from) if matches!((out[from].text, text), ("(", ")") | ("[", "]") | ("{", "}")) => out[from].closes = here,
                _ => return unplain(line, format!("`{text}` closes nothing")),
            },
            _ => {}
        }
        if kind != Kind::End || out.last().is_some_and(|t| t.kind != Kind::End) {
            out.push(Token { kind, text, at, line, closes: here });
        }
        line += text.bytes().filter(|b| *b == b'\n').count();
        i += len;
    }
    match open.last() {
        Some(at) => unplain(out[*at].line, format!("nothing closes `{}`", out[*at].text)),
        None => Ok(out),
    }
}

/// What a string in quotes stands for.
pub fn unquoted(text: &str) -> String {
    let quote = text.find(['"', '\'']).unwrap_or_default();
    let (prefix, rest) = text.split_at(quote);
    let marks = if rest.len() >= 6 && (rest.starts_with("\"\"\"") || rest.starts_with("'''")) { 3 } else { 1 };
    let inner = rest.get(marks..rest.len().saturating_sub(marks)).unwrap_or_default();
    if prefix.contains('r') || !inner.contains('\\') {
        return inner.into();
    }
    let (mut out, mut rest) = (String::with_capacity(inner.len()), inner);
    while let Some(at) = rest.find('\\') {
        out.push_str(&rest[..at]);
        rest = &rest[at + 1..];
        let Some(c) = rest.chars().next() else { break };
        let numbered = |from: usize, most: usize, base: u32| {
            let digits = rest[from..].bytes().take(most).take_while(|b| (*b as char).is_digit(base)).count();
            let number = u32::from_str_radix(&rest[from..from + digits], base).ok().and_then(char::from_u32);
            number.map(|n| (n, from + digits))
        };
        let (stands_for, len) = match c {
            '\n' => (None, 1),
            '\r' if rest.starts_with("\r\n") => (None, 2),
            'n' => (Some('\n'), 1),
            'r' => (Some('\r'), 1),
            't' => (Some('\t'), 1),
            '\\' | '\'' | '"' => (Some(c), 1),
            '0'..='7' => numbered(0, 3, 8).map_or((Some(c), 1), |(n, len)| (Some(n), len)),
            'x' | 'u' | 'U' => numbered(1, match c { 'x' => 2, 'u' => 4, _ => 8 }, 16).map_or((Some(c), 1), |(n, len)| (Some(n), len)),
            _ => {
                out.push('\\');
                (Some(c), c.len_utf8())
            }
        };
        out.extend(stands_for);
        rest = &rest[len..];
    }
    out.push_str(rest);
    out
}

/// A value of an argument.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Value {
    None,
    Bool(bool),
    Int(i64),
    Text(String),
    /// A list or a tuple. What of it is not read is in its place there, as in `[":a"] + select(…)`.
    List(Vec<Value>),
    Dict(Vec<(Value, Value)>),
    /// The files that `glob` finds by these patterns, less those that it leaves out.
    Files(Vec<String>),
    /// What stands there instead of a plain value, in a few words.
    Unread(String),
}

impl Value {
    /// What of it was not read, if anything: the first.
    pub fn unread(&self) -> Option<&str> {
        match self {
            Value::Unread(what) => Some(what),
            Value::List(all) => all.iter().find_map(Value::unread),
            Value::Dict(all) => all.iter().find_map(|(k, v)| k.unread().or(v.unread())),
            _ => None,
        }
    }

    /// How much it holds, in values and bytes, and how deep.
    fn measure(&self) -> (usize, usize) {
        let of = |all: &mut dyn Iterator<Item = &Value>| all.map(Value::measure).fold((1, 0), |(size, depth), (s, d)| (size + s, depth.max(d + 1)));
        match self {
            Value::List(all) => of(&mut all.iter()),
            Value::Dict(all) => of(&mut all.iter().flat_map(|(k, v)| [k, v])),
            Value::Text(text) | Value::Unread(text) => (1 + text.len(), 0),
            Value::Files(all) => (1 + all.iter().map(|p| 1 + p.len()).sum::<usize>(), 0),
            Value::None | Value::Bool(_) | Value::Int(_) => (1, 0),
        }
    }
}

/// As Starlark writes it.
impl fmt::Display for Value {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let list = |f: &mut fmt::Formatter<'_>, all: &mut dyn Iterator<Item = String>| write!(f, "[{}]", all.collect::<Vec<_>>().join(", "));
        match self {
            Value::None => f.write_str("None"),
            Value::Bool(true) => f.write_str("True"),
            Value::Bool(false) => f.write_str("False"),
            Value::Int(n) => write!(f, "{n}"),
            Value::Text(text) => write!(f, "{text:?}"),
            Value::List(all) => list(f, &mut all.iter().map(Value::to_string)),
            Value::Dict(all) => write!(f, "{{{}}}", all.iter().map(|(k, v)| format!("{k}: {v}")).collect::<Vec<_>>().join(", ")),
            Value::Files(all) => {
                f.write_str("glob(")?;
                list(f, &mut all.iter().map(|p| format!("{p:?}")))?;
                f.write_str(")")
            }
            Value::Unread(what) => f.write_str(what),
        }
    }
}

/// How an argument is given.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Given {
    Named(String),
    /// By its place, counted from zero.
    At(usize),
    /// With a star or two before it: a list or a dictionary of arguments.
    Spread,
}

/// An argument of a call.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Argument {
    pub given: Given,
    pub value: Value,
    pub line: usize,
}

/// A call of a function by its name.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Call {
    pub function: String,
    pub arguments: Vec<Argument>,
    pub line: usize,
}

/// A name that a file takes from another.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Load {
    /// The other file's label.
    pub from: String,
    /// What it is called here, and there.
    pub name: String,
    pub theirs: String,
}

/// What a BUILD file says.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct File {
    pub loads: Vec<Load>,
    /// Its calls, in their order: each statement's, and each in brackets, as in a comprehension, but those of `load`, `glob` and `select`.
    pub calls: Vec<Call>,
}

/// A name as a message has it.
fn cut(name: &str) -> String {
    if name.len() <= MAX_SHOWN { name.into() } else { format!("{}…", &name[..MAX_SHOWN]) }
}

/// The names that a comprehension or a lambda gives of its own, wherever the file has one: such a name stands for no constant.
fn bound<'a>(tokens: &[Token<'a>]) -> HashSet<&'a str> {
    let mut names = HashSet::new();
    let mut until = None;
    for t in tokens {
        match (t.kind, t.text) {
            (Kind::Name, "for") => until = Some("in"),
            (Kind::Name, "lambda") => until = Some(":"),
            (_, text) if until == Some(text) => until = None,
            (Kind::Name, name) if until.is_some() => drop(names.insert(name)),
            _ => {}
        }
    }
    names
}

struct Reader<'a> {
    text: &'a str,
    tokens: Vec<Token<'a>>,
    constants: HashMap<&'a str, (Value, usize, usize)>,
    bound: HashSet<&'a str>,
    /// What uses of constants may still copy.
    left: usize,
}

type Span = std::ops::Range<usize>;

impl<'a> Reader<'a> {
    /// The text of the token at a place before `end`, or nothing.
    fn at(&self, i: usize, end: usize) -> &'a str {
        if i < end { self.tokens[i].text } else { "" }
    }

    /// The first of these tokens that is `mark` and in no bracket among them.
    fn find(&self, span: Span, mark: &str) -> Option<usize> {
        let mut i = span.start;
        while i < span.end {
            if self.tokens[i].kind == Kind::Mark && self.tokens[i].text == mark {
                return Some(i);
            }
            i = self.tokens[i].closes.max(i) + 1;
        }
        None
    }

    /// The parts of a bracket's inside between its commas, but for an empty one after the last.
    fn parts(&self, inside: Span) -> Vec<Span> {
        let (mut parts, mut from) = (Vec::new(), inside.start);
        while from < inside.end {
            let to = self.find(from..inside.end, ",").unwrap_or(inside.end);
            parts.push(from..to);
            from = to + 1;
        }
        parts
    }

    /// An expression that is not read, as the file has it.
    fn unread(&self, span: Span) -> Value {
        let (from, last) = (self.tokens[span.start].at, self.tokens[span.end - 1]);
        let written = &self.text[from..last.at + last.text.len()];
        let start: String = written.chars().take(MAX_SHOWN).collect();
        let shown = start.split_whitespace().collect::<Vec<_>>().join(" ");
        Value::Unread(if start.len() < written.len() { format!("`{shown}…`") } else { format!("`{shown}`") })
    }

    /// The value of an expression, in this many brackets.
    fn value(&mut self, span: Span, depth: usize) -> Value {
        let (first, mut i) = self.operand(span.clone(), depth);
        let mut sum = first;
        while i < span.end {
            match self.at(i, span.end) {
                "+" => {
                    let (next, end) = self.operand(i + 1..span.end, depth);
                    (sum, i) = (added(sum, next), end);
                }
                "for" => return Value::Unread("a comprehension".into()),
                _ => return self.unread(span),
            }
        }
        sum
    }

    /// The operand that starts these tokens, and where it ends.
    fn operand(&mut self, span: Span, depth: usize) -> (Value, usize) {
        let Some(t) = self.tokens.get(span.start).filter(|_| !span.is_empty()).copied() else {
            return (Value::Unread("nothing".into()), span.end);
        };
        let next = t.closes.max(span.start) + 1;
        let value = match (t.kind, t.text) {
            (Kind::Text, text) if text.starts_with('b') => Value::Unread("bytes".into()),
            (Kind::Text, text) => Value::Text(unquoted(text)),
            (Kind::Number, text) => number(text, false),
            (Kind::Mark, "-") if self.tokens[span.start + 1..span.end].first().is_some_and(|t| t.kind == Kind::Number) => return (number(self.tokens[span.start + 1].text, true), next + 1),
            (Kind::Mark, "(" | "[" | "{") if depth == MAX_NESTING => Value::Unread(format!("brackets in more than {MAX_NESTING} others")),
            (Kind::Mark, open @ ("(" | "[")) => {
                let parts = self.parts(span.start + 1..next - 1);
                let is_tuple = parts.len() != 1 || self.tokens[next - 2].text == ",";
                match &parts[..] {
                    [one] if open == "(" && !is_tuple => self.value(one.clone(), depth + 1),
                    _ => Value::List(parts.into_iter().map(|part| self.value(part, depth + 1)).collect()),
                }
            }
            (Kind::Mark, "{") => {
                let parts = self.parts(span.start + 1..next - 1);
                let entries = parts.into_iter().map(|part| match self.find(part.clone(), ":") {
                    Some(colon) => (self.value(part.start..colon, depth + 1), self.value(colon + 1..part.end, depth + 1)),
                    None => (self.value(part, depth + 1), Value::Unread("nothing".into())),
                });
                Value::Dict(entries.collect())
            }
            (Kind::Name, name) => return self.named(name, span, depth),
            _ => return (self.unread(span.clone()), span.end),
        };
        (value, next)
    }

    /// What a name stands for, or the call or the member that starts with it, and where that ends.
    fn named(&mut self, name: &str, span: Span, depth: usize) -> (Value, usize) {
        let mut end = span.start + 1;
        while matches!(self.at(end, span.end), "." | "(" | "[") {
            end = self.tokens[end].closes + if self.tokens[end].text == "." { 2 } else { 1 };
        }
        let end = end.min(span.end);
        if matches!(name, "not" | "lambda") {
            return (self.unread(span.clone()), span.end);
        }
        if end == span.start + 1 {
            return (self.constant(name, depth), end);
        }
        let called = self.tokens[span.start + 1..end].iter().take_while(|t| t.kind == Kind::Name || t.text == ".").map(|t| t.text).fold(name.to_string(), |all, part| if all.len() > MAX_SHOWN { all } else { all + part });
        let is_call = self.tokens[end - 1].text == ")";
        if is_call && matches!(called.as_str(), "glob" | "native.glob") && let Some(files) = self.glob(span.start..end, depth) {
            return (files, end);
        }
        (Value::Unread(if is_call { format!("`{}(…)`", cut(&called)) } else { format!("`{}…`", cut(&called)) }), end)
    }

    /// The patterns of a `glob`, if they are plain.
    fn glob(&mut self, call: Span, depth: usize) -> Option<Value> {
        let open = self.find_open(call.clone())?;
        if depth == MAX_NESTING || self.tokens[open].closes + 1 != call.end {
            return None;
        }
        let first = self.parts(open + 1..call.end - 1).into_iter().next()?;
        let from = if self.at(first.start, first.end) == "include" { first.start + 2 } else { first.start };
        match self.value(from..first.end, depth + 1) {
            Value::List(all) => all.into_iter().map(|p| if let Value::Text(p) = p { Some(p) } else { None }).collect::<Option<_>>().map(Value::Files),
            _ => None,
        }
    }

    fn find_open(&self, span: Span) -> Option<usize> {
        span.into_iter().find(|i| self.tokens[*i].text == "(")
    }

    fn constant(&mut self, name: &str, depth: usize) -> Value {
        match name {
            "None" => return Value::None,
            "True" => return Value::Bool(true),
            "False" => return Value::Bool(false),
            _ => {}
        }
        let unread = || Value::Unread(format!("the name `{}`", cut(name)));
        if self.bound.contains(name) {
            return unread();
        }
        match self.constants.get(name) {
            Some((value, size, deep)) if *size <= self.left && depth + deep <= MAX_NESTING => {
                self.left -= size;
                value.clone()
            }
            Some(_) => Value::Unread(format!("the name `{}`, whose value is too large", cut(name))),
            None => unread(),
        }
    }

    /// The arguments between a call's brackets.
    fn arguments(&mut self, inside: Span) -> Vec<Argument> {
        let mut out = Vec::new();
        for part in self.parts(inside) {
            let Some(first) = self.tokens.get(part.start).filter(|_| !part.is_empty()).copied() else { continue };
            let (given, from) = if matches!(first.text, "*" | "**") {
                (Given::Spread, part.start + 1)
            } else if first.kind == Kind::Name && self.at(part.start + 1, part.end) == "=" {
                (Given::Named(first.text.into()), part.start + 2)
            } else {
                (Given::At(out.len()), part.start)
            };
            let value = self.value(from..part.end, 0);
            out.push(Argument { given, value, line: first.line });
        }
        out
    }

    fn load(&mut self, inside: Span, loads: &mut Vec<Load>) {
        let mut from = None;
        for a in self.arguments(inside) {
            let Value::Text(text) = a.value else { continue };
            match (&from, a.given) {
                (None, _) => from = Some(text),
                (Some(from), Given::Named(name)) => loads.push(Load { from: from.clone(), name, theirs: text }),
                (Some(from), _) => loads.push(Load { from: from.clone(), name: text.clone(), theirs: text }),
            }
        }
    }

    fn file(mut self) -> Result<File, Unplain> {
        let mut out = File::default();
        let mut from = 0;
        while from < self.tokens.len() {
            let to = self.tokens[from..].iter().position(|t| t.kind == Kind::End).map_or(self.tokens.len(), |n| from + n);
            self.statement(from..to, &mut out)?;
            from = to + 1;
        }
        Ok(out)
    }

    fn statement(&mut self, span: Span, out: &mut File) -> Result<(), Unplain> {
        let first = self.tokens[span.start];
        if first.kind == Kind::Name && STATEMENTS.contains(&first.text) {
            return unplain(first.line, format!("there is `{}`, which no BUILD file may have", first.text));
        }
        for i in span.clone() {
            let t = self.tokens[i];
            let is_called = t.kind == Kind::Name && self.at(i + 1, span.end) == "(" && (i == span.start || self.tokens[i - 1].text != ".");
            if !is_called {
                continue;
            }
            let inside = i + 2..self.tokens[i + 1].closes;
            match t.text {
                "load" => self.load(inside, &mut out.loads),
                "glob" | "select" => {}
                function => {
                    let arguments = self.arguments(inside);
                    if arguments.len() > MAX_ARGUMENTS {
                        return unplain(t.line, format!("a call has more than {MAX_ARGUMENTS} arguments"));
                    }
                    out.calls.push(Call { function: function.into(), arguments, line: t.line });
                }
            }
        }
        if first.kind == Kind::Name && matches!(self.at(span.start + 1, span.end), "=" | "+=") {
            // Bazel refuses a second value of a name, so neither is taken for it.
            let value = if self.at(span.start + 1, span.end) == "+=" || self.constants.contains_key(first.text) {
                Value::Unread(format!("the name `{}`, which is given more than one value", cut(first.text)))
            } else {
                self.value(span.start + 2..span.end, 0)
            };
            let (size, deep) = value.measure();
            self.constants.insert(first.text, (value, size, deep));
        }
        Ok(())
    }
}

/// The sum of two values.
fn added(a: Value, b: Value) -> Value {
    match (a, b) {
        (Value::Text(a), Value::Text(b)) => Value::Text(a + &b),
        (Value::Int(a), Value::Int(b)) => a.checked_add(b).map_or_else(|| Value::Unread("a number too large".into()), Value::Int),
        (Value::List(mut a), Value::List(b)) => {
            a.extend(b);
            Value::List(a)
        }
        (Value::Files(mut a), Value::Files(b)) => {
            a.extend(b);
            Value::Files(a)
        }
        (Value::List(mut a), b @ (Value::Unread(_) | Value::Files(_))) => {
            a.push(b);
            Value::List(a)
        }
        (a @ (Value::Unread(_) | Value::Files(_)), Value::List(b)) => Value::List([a].into_iter().chain(b).collect()),
        (a @ Value::Files(_), b @ Value::Unread(_)) | (a @ Value::Unread(_), b @ Value::Files(_)) => Value::List(vec![a, b]),
        (a @ Value::Unread(_), _) => a,
        (_, b @ Value::Unread(_)) => b,
        _ => Value::Unread("a sum of two kinds of values".into()),
    }
}

fn number(text: &str, negative: bool) -> Value {
    let lower = text.to_ascii_lowercase();
    let (digits, base) = match lower.get(..2) {
        Some("0x") => (&lower[2..], 16),
        Some("0o") => (&lower[2..], 8),
        _ => (&lower[..], 10),
    };
    match i64::from_str_radix(digits, base) {
        Ok(n) if digits.starts_with(|c: char| c.is_ascii_alphanumeric()) => Value::Int(if negative { -n } else { n }),
        _ => Value::Unread(format!("the number {}", cut(text))),
    }
}

/// Reads a BUILD file. One that is none, or that cannot be told, is refused as a whole, with why.
pub fn read(data: &[u8]) -> Result<File, Unplain> {
    if data.len() > MAX_BYTES {
        return Err(Unplain { line: None, why: format!("it has {} bytes, and more than {MAX_BYTES} are not read", data.len()) });
    }
    let text = std::str::from_utf8(data).map_err(|e| Unplain { line: Some(1 + data[..e.valid_up_to()].iter().filter(|b| **b == b'\n').count()), why: "there is what is no UTF-8 text".into() })?;
    let tokens = tokens(text)?;
    let bound = bound(&tokens);
    Reader { text, tokens, constants: HashMap::new(), bound, left: MAX_COPIED }.file()
}
