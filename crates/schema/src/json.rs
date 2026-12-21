//! The strict JSON every rack document uses (RFC 8259, with RFC 8785's and rack's
//! restrictions).

use std::collections::HashSet;
use std::fmt;

use crate::Error;

/// The type of a JSON value.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Null,
    Bool,
    Number,
    String,
    Array,
    Object,
}

impl fmt::Display for Kind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Kind::Null => "null",
            Kind::Bool => "boolean",
            Kind::Number => "number",
            Kind::String => "string",
            Kind::Array => "array",
            Kind::Object => "object",
        })
    }
}

/// One name/value pair of an object, in document order.
#[derive(Debug, Clone, PartialEq)]
pub struct Member {
    pub name: String,
    pub value: Value,
}

/// A parsed JSON value. A number is held as an IEEE 754 double, which RFC 8785 requires of its
/// input; in strict mode it is also an exact integer.
#[derive(Debug, Clone, PartialEq)]
pub enum Value {
    Null,
    Bool(bool),
    Number(f64),
    String(String),
    Array(Vec<Value>),
    Object(Vec<Member>),
}

impl Value {
    /// The value's kind.
    pub fn kind(&self) -> Kind {
        match self {
            Value::Null => Kind::Null,
            Value::Bool(_) => Kind::Bool,
            Value::Number(_) => Kind::Number,
            Value::String(_) => Kind::String,
            Value::Array(_) => Kind::Array,
            Value::Object(_) => Kind::Object,
        }
    }
}

/// The largest integer that JSON carries exactly between implementations (2^53 - 1), and the
/// bound on every integer rack accepts.
pub const MAX_SAFE_INTEGER: i64 = (1 << 53) - 1;

/// The bound on the nesting of arrays and objects, so that no input can exhaust the stack.
pub const MAX_DEPTH: usize = 64;

/// Which JSON numbers a parse accepts.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    /// Only integers within ±[`MAX_SAFE_INTEGER`] written without a fraction, an exponent or a
    /// minus zero. Every rack document is strict.
    Strict,
    /// Any number that is a finite IEEE 754 double (RFC 7493), the input RFC 8785
    /// canonicalizes.
    IJson,
}

/// Malformed or rejected JSON at a byte offset.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SyntaxError {
    pub offset: usize,
    pub msg: String,
}

impl fmt::Display for SyntaxError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "JSON at byte {}: {}", self.offset, self.msg)
    }
}

/// Parses one JSON document. It rejects invalid UTF-8, a byte order mark, lone surrogates in
/// escapes, duplicate member names, numbers the mode does not accept, nesting deeper than 64,
/// and anything after the value but whitespace. A limit of zero means no limit.
pub fn parse(data: &[u8], mode: Mode, limit: usize) -> Result<Value, Error> {
    if limit > 0 && data.len() > limit {
        return Err(Error::TooLarge { size: data.len(), limit });
    }
    if let Err(e) = std::str::from_utf8(data) {
        return Err(SyntaxError { offset: e.valid_up_to(), msg: "invalid UTF-8".into() }.into());
    }
    let mut p = Parser { data, pos: 0, mode };
    p.skip_space();
    let v = p.value(0)?;
    p.skip_space();
    if p.pos != data.len() {
        return Err(p.fail("data after the JSON value"));
    }
    Ok(v)
}

struct Parser<'a> {
    data: &'a [u8],
    pos: usize,
    mode: Mode,
}

impl Parser<'_> {
    fn fail(&self, msg: impl Into<String>) -> Error {
        SyntaxError { offset: self.pos, msg: msg.into() }.into()
    }

    fn peek(&self) -> Option<u8> {
        self.data.get(self.pos).copied()
    }

    fn skip_space(&mut self) {
        while let Some(b' ' | b'\t' | b'\n' | b'\r') = self.peek() {
            self.pos += 1;
        }
    }

    fn value(&mut self, depth: usize) -> Result<Value, Error> {
        let Some(c) = self.peek() else {
            return Err(self.fail("unexpected end of input"));
        };
        match c {
            b'{' => self.object(depth),
            b'[' => self.array(depth),
            b'"' => Ok(Value::String(self.string()?)),
            b't' => self.literal("true", Value::Bool(true)),
            b'f' => self.literal("false", Value::Bool(false)),
            b'n' => self.literal("null", Value::Null),
            b'-' | b'0'..=b'9' => self.number(),
            _ => Err(self.fail(format!("unexpected character {:?}", c as char))),
        }
    }

    fn literal(&mut self, word: &str, v: Value) -> Result<Value, Error> {
        if !self.data[self.pos..].starts_with(word.as_bytes()) {
            return Err(self.fail("invalid literal"));
        }
        self.pos += word.len();
        Ok(v)
    }

    fn object(&mut self, depth: usize) -> Result<Value, Error> {
        if depth >= MAX_DEPTH {
            return Err(self.fail(format!("nesting deeper than {MAX_DEPTH}")));
        }
        self.pos += 1; // {
        let mut members = Vec::new();
        let mut seen = HashSet::new();
        self.skip_space();
        if self.peek() == Some(b'}') {
            self.pos += 1;
            return Ok(Value::Object(members));
        }
        loop {
            self.skip_space();
            if self.peek() != Some(b'"') {
                return Err(self.fail("expected a member name"));
            }
            let at = self.pos;
            let name = self.string()?;
            if !seen.insert(name.clone()) {
                return Err(SyntaxError { offset: at, msg: format!("duplicate member name {name:?}") }.into());
            }
            self.skip_space();
            if self.peek() != Some(b':') {
                return Err(self.fail("expected ':' after member name"));
            }
            self.pos += 1;
            self.skip_space();
            let value = self.value(depth + 1)?;
            members.push(Member { name, value });
            self.skip_space();
            match self.peek() {
                None => return Err(self.fail("unexpected end of input in an object")),
                Some(b',') => self.pos += 1,
                Some(b'}') => {
                    self.pos += 1;
                    return Ok(Value::Object(members));
                }
                Some(_) => return Err(self.fail("expected ',' or '}' in an object")),
            }
        }
    }

    fn array(&mut self, depth: usize) -> Result<Value, Error> {
        if depth >= MAX_DEPTH {
            return Err(self.fail(format!("nesting deeper than {MAX_DEPTH}")));
        }
        self.pos += 1; // [
        let mut elements = Vec::new();
        self.skip_space();
        if self.peek() == Some(b']') {
            self.pos += 1;
            return Ok(Value::Array(elements));
        }
        loop {
            self.skip_space();
            elements.push(self.value(depth + 1)?);
            self.skip_space();
            match self.peek() {
                None => return Err(self.fail("unexpected end of input in an array")),
                Some(b',') => self.pos += 1,
                Some(b']') => {
                    self.pos += 1;
                    return Ok(Value::Array(elements));
                }
                Some(_) => return Err(self.fail("expected ',' or ']' in an array")),
            }
        }
    }

    /// Parses a string token and returns its value. The input is already known to be valid
    /// UTF-8; escapes must not leave a lone surrogate.
    fn string(&mut self) -> Result<String, Error> {
        self.pos += 1; // opening quote
        let mut out = String::new();
        loop {
            let Some(c) = self.peek() else {
                return Err(self.fail("unterminated string"));
            };
            match c {
                b'"' => {
                    self.pos += 1;
                    return Ok(out);
                }
                0..=0x1f => return Err(self.fail(format!("unescaped control character U+{c:04X} in a string"))),
                b'\\' => out.push(self.escape()?),
                _ => {
                    // Copy the run of plain bytes up to the next quote, escape or control
                    // character; it is valid UTF-8 and ends on a character boundary.
                    let start = self.pos;
                    while let Some(b) = self.peek() {
                        if b == b'"' || b == b'\\' || b < 0x20 {
                            break;
                        }
                        self.pos += 1;
                    }
                    out.push_str(std::str::from_utf8(&self.data[start..self.pos]).expect("validated UTF-8"));
                }
            }
        }
    }

    fn escape(&mut self) -> Result<char, Error> {
        if self.pos + 1 >= self.data.len() {
            return Err(self.fail("unterminated escape"));
        }
        let c = self.data[self.pos + 1];
        self.pos += 2;
        Ok(match c {
            b'"' | b'\\' | b'/' => c as char,
            b'b' => '\u{8}',
            b'f' => '\u{c}',
            b'n' => '\n',
            b'r' => '\r',
            b't' => '\t',
            b'u' => {
                let r = self.hex4()?;
                if (0xD800..=0xDFFF).contains(&r) {
                    if r >= 0xDC00 {
                        return Err(self.fail(format!("lone low surrogate \\u{r:04X}")));
                    }
                    if self.pos + 1 >= self.data.len() || self.data[self.pos] != b'\\' || self.data[self.pos + 1] != b'u' {
                        return Err(self.fail(format!("lone high surrogate \\u{r:04X}")));
                    }
                    self.pos += 2;
                    let low = self.hex4()?;
                    if !(0xDC00..=0xDFFF).contains(&low) {
                        return Err(self.fail(format!("high surrogate \\u{r:04X} not followed by a low surrogate")));
                    }
                    let code = 0x10000 + ((r - 0xD800) << 10) + (low - 0xDC00);
                    return Ok(char::from_u32(code).expect("a surrogate pair decodes to a scalar value"));
                }
                char::from_u32(r).expect("a non-surrogate code unit is a scalar value")
            }
            _ => return Err(self.fail(format!("invalid escape \\{}", c as char))),
        })
    }

    fn hex4(&mut self) -> Result<u32, Error> {
        if self.pos + 4 > self.data.len() {
            return Err(self.fail("truncated \\u escape"));
        }
        let mut r = 0u32;
        for &c in &self.data[self.pos..self.pos + 4] {
            let d = match c {
                b'0'..=b'9' => c - b'0',
                b'a'..=b'f' => c - b'a' + 10,
                b'A'..=b'F' => c - b'A' + 10,
                _ => return Err(self.fail("invalid hex digit in \\u escape")),
            };
            r = r << 4 | d as u32;
        }
        self.pos += 4;
        Ok(r)
    }

    fn digits(&mut self) -> bool {
        let start = self.pos;
        while let Some(b'0'..=b'9') = self.peek() {
            self.pos += 1;
        }
        self.pos > start
    }

    /// Parses a number token by RFC 8259's grammar, then applies the mode.
    fn number(&mut self) -> Result<Value, Error> {
        let start = self.pos;
        if self.peek() == Some(b'-') {
            self.pos += 1;
        }
        match self.peek() {
            None => return Err(self.fail("truncated number")),
            Some(b'0') => self.pos += 1,
            Some(b'1'..=b'9') => {
                self.digits();
            }
            Some(_) => return Err(self.fail("invalid number")),
        }
        let mut integral = true;
        if self.peek() == Some(b'.') {
            integral = false;
            self.pos += 1;
            if !self.digits() {
                return Err(self.fail("a fraction needs a digit"));
            }
        }
        if let Some(b'e' | b'E') = self.peek() {
            integral = false;
            self.pos += 1;
            if let Some(b'+' | b'-') = self.peek() {
                self.pos += 1;
            }
            if !self.digits() {
                return Err(self.fail("an exponent needs a digit"));
            }
        }
        let token = std::str::from_utf8(&self.data[start..self.pos]).expect("ASCII number");
        let at = |msg: String| -> Error { SyntaxError { offset: start, msg }.into() };
        if self.mode == Mode::Strict {
            if !integral {
                return Err(at(format!("number {token} is not an integer: rack's JSON has no floating-point numbers")));
            }
            if token == "-0" {
                return Err(at("minus zero is not a canonical integer".into()));
            }
            return match token.parse::<i64>() {
                Ok(n) if (-MAX_SAFE_INTEGER..=MAX_SAFE_INTEGER).contains(&n) => Ok(Value::Number(n as f64)),
                _ => Err(at(format!("integer {token} is outside ±(2^53-1)"))),
            };
        }
        match token.parse::<f64>() {
            Ok(f) if f.is_finite() => Ok(Value::Number(f)),
            _ => Err(at(format!("number {token} is not a finite IEEE 754 double"))),
        }
    }
}
