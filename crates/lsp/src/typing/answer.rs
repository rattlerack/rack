//! What rattle-names answers. The program is not proved and reads what may be a stranger's text, so an answer is a stranger's text too: one that is not
//! wholly what an answer to this very question can be is none, and what it says is shown as text, never as Markdown.

use std::ops::Range;

use serde_json::{Map, Value};

/// The longest line that is read, and the longest type that is shown.
pub const MAX_ANSWER: usize = 64 << 10;
const MAX_TYPE: usize = 4 << 10;
const MAX_WORDS: usize = 1 << 10;

/// What was asked, by which an answer is judged.
#[derive(Debug, Clone, Copy)]
pub struct Asked<'a> {
    pub number: u64,
    pub version: i64,
    /// The file that the question is about.
    pub text: &'a str,
    pub offset: usize,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Kind {
    Expression,
    /// Declared at these bytes of the same file.
    Local(Range<usize>),
    Field { name: String, variant: Option<String> },
    Variant(String),
    Method,
    Function,
    Constant,
    Static,
    Type,
}

/// An item, by the compiler's own path.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Item {
    pub krate: String,
    pub path: Vec<String>,
}

impl Item {
    /// What rack's reader of sources calls a function in its crate, such as `vec-impl-Vec-T-A-push`.
    pub fn joined(&self) -> String {
        self.path.join("-")
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Found {
    pub kind: Kind,
    pub span: Range<usize>,
    pub ty: Option<String>,
    pub item: Option<Item>,
    /// It read an item that has changed since the headers that it rests on.
    pub doubt: bool,
}

/// The error for which an answer rests on the headers from before it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Before {
    pub path: String,
    pub offset: usize,
    pub text: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Answer {
    /// Why there is nothing to say, or what there is.
    pub found: Result<Found, String>,
    /// `None` if it rests on the headers as they are now.
    pub before: Option<Before>,
}

/// The program's first answer: the commit it is of, and which compiler's interfaces it reads.
pub fn hello(line: &[u8]) -> Result<(String, String), String> {
    let v: Value = serde_json::from_slice(line).map_err(|_| "its first answer is not JSON".to_string())?;
    let is = |t: &str, n: usize| t.len() == n && t.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'));
    match (v["commit"].as_str(), v["compiler"].as_str()) {
        (Some(commit), Some(compiler)) if is(commit, 40) && is(compiler, 16) => Ok((commit.into(), compiler.into())),
        _ => Err("its first answer does not say what it is".into()),
    }
}

/// Reads a line, without its end. An error says what is wrong with it, for the log.
pub fn read(line: &[u8], asked: Asked) -> Result<Answer, String> {
    if line.len() > MAX_ANSWER {
        return Err(format!("an answer of {} bytes", line.len()));
    }
    let Ok(Value::Object(v)) = serde_json::from_slice(line) else { return Err("an answer that is no JSON object".into()) };
    if v.get("n").and_then(Value::as_u64) != Some(asked.number) || v.get("version").and_then(Value::as_i64) != Some(asked.version) {
        return Err("an answer to another question".into());
    }
    let before = match (words(&v, "headers", MAX_WORDS)?.as_str(), v.get("error")) {
        ("now", None) => None,
        ("before", Some(Value::Object(e))) => Some(Before { path: words(e, "path", MAX_TYPE)?, offset: number(e.get("offset")).ok_or("an error at no place")?, text: words(e, "text", MAX_TYPE)? }),
        _ => return Err("an answer that does not say which headers it rests on".into()),
    };
    if v.contains_key("none") {
        return Ok(Answer { found: Err(words(&v, "none", MAX_WORDS)?), before });
    }

    let span = bytes(v.get("span"), asked.text).ok_or("an answer about no place of the file")?;
    if !span.contains(&asked.offset) {
        return Err("an answer about another place".into());
    }
    let kind = match words(&v, "kind", MAX_WORDS)?.as_str() {
        "expression" => Kind::Expression,
        "local" => Kind::Local(bytes(v.get("declared"), asked.text).ok_or("a local that is declared nowhere")?),
        "field" => Kind::Field { name: words(&v, "field", MAX_WORDS)?, variant: v.contains_key("variant").then(|| words(&v, "variant", MAX_WORDS)).transpose()? },
        "variant" => Kind::Variant(words(&v, "variant", MAX_WORDS)?),
        "method" => Kind::Method,
        "function" => Kind::Function,
        "constant" => Kind::Constant,
        "static" => Kind::Static,
        "type" => Kind::Type,
        other => return Err(format!("an answer of the kind {other:?}")),
    };
    // What a name means is said of that very name.
    let name = &asked.text[span.clone()];
    match &kind {
        Kind::Local(at) if asked.text[at.clone()] != *name => return Err("a local of another name".into()),
        Kind::Field { name: n, .. } | Kind::Variant(n) if n != name => return Err("a field or a variant of another name".into()),
        _ => {}
    }
    let item = match v.get("item") {
        None => None,
        Some(Value::Object(i)) => {
            let path = i.get("path").and_then(Value::as_array).filter(|p| p.len() <= 64).ok_or("an item with no path")?;
            let path = path.iter().map(|p| p.as_str().filter(|p| is_word(p)).map(str::to_string)).collect::<Option<Vec<_>>>().ok_or("an item whose path has no names")?;
            Some(Item { krate: words(i, "crate", MAX_WORDS)?, path })
        }
        _ => return Err("an item that is none".into()),
    };
    let ty = v.contains_key("type").then(|| words(&v, "type", MAX_TYPE)).transpose()?;
    let doubt = match v.get("doubt") {
        None => false,
        Some(Value::Bool(d)) => *d,
        _ => return Err("a doubt that is none".into()),
    };
    Ok(Answer { found: Ok(Found { kind, span, ty, item, doubt }), before })
}

/// A text of one line, with nothing in it that moves or hides what is around it.
fn is_word(t: &str) -> bool {
    !t.is_empty() && t.chars().all(|c| !c.is_control() && !matches!(c, '\u{200b}'..='\u{200f}' | '\u{2028}'..='\u{202e}' | '\u{2060}'..='\u{206f}' | '\u{feff}'))
}

fn words(v: &Map<String, Value>, key: &str, most: usize) -> Result<String, String> {
    match v.get(key).and_then(Value::as_str) {
        Some(t) if t.len() <= most && is_word(t) => Ok(t.to_string()),
        _ => Err(format!("an answer whose {key} is no text of one line")),
    }
}

fn number(v: Option<&Value>) -> Option<usize> {
    v?.as_u64()?.try_into().ok()
}

/// Bytes of a text, at whose ends characters start.
fn bytes(v: Option<&Value>, text: &str) -> Option<Range<usize>> {
    let [start, end] = v?.as_array()?.as_slice() else { return None };
    let range = number(Some(start))?..number(Some(end))?;
    (range.start < range.end && text.get(range.clone()).is_some()).then_some(range)
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    const TEXT: &str = "fn f(all: Vec<u8>) { let «n = all.len(); n }";

    fn asked(offset: usize) -> Asked<'static> {
        Asked { number: 3, version: 9, text: TEXT, offset }
    }

    fn method() -> Value {
        json!({"n": 3, "version": 9, "span": [35, 38], "kind": "method", "type": "usize", "item": {"crate": "alloc", "path": ["vec", "impl-Vec-T-A", "len"]}, "headers": "now"})
    }

    fn with(key: &str, value: Value) -> Value {
        let mut v = method();
        v[key] = value;
        v
    }

    fn of(v: &Value) -> Result<Answer, String> {
        read(v.to_string().as_bytes(), asked(36))
    }

    #[test]
    fn an_answer_is_read() {
        assert_eq!(&TEXT[35..38], "len");
        let a = of(&method()).unwrap();
        let found = a.found.unwrap();
        assert_eq!((found.kind, found.span, found.ty.as_deref(), found.doubt, a.before), (Kind::Method, 35..38, Some("usize"), false, None));
        assert_eq!(found.item.unwrap().joined(), "vec-impl-Vec-T-A-len");

        let mut v = with("headers", json!("before"));
        v["error"] = json!({"path": "src/lib.rt", "offset": 4, "text": "nothing named `x` is in scope"});
        v["doubt"] = json!(true);
        let a = of(&v).unwrap();
        assert!(a.before.unwrap().text.contains("`x`") && a.found.unwrap().doubt);

        let v = json!({"n": 3, "version": 9, "none": "no function is here", "headers": "now"});
        assert_eq!(of(&v).unwrap().found, Err("no function is here".into()));
    }

    /// Each is what a program that reads a stranger's text might be made to say.
    #[test]
    fn what_no_answer_can_be_is_none() {
        let long = "x".repeat(MAX_TYPE + 1);
        for (v, why) in [
            (with("n", json!(4)), "another question"),
            (with("version", json!(8)), "another question"),
            (with("n", json!("3")), "another question"),
            (with("span", json!([35, 4000])), "no place"),
            (with("span", json!([38, 35])), "no place"),
            (with("span", json!([26, 38])), "no place"), // inside a character
            (with("span", json!([-1, 38])), "no place"),
            (with("span", json!([0, 2])), "another place"),
            (with("kind", json!("command")), "kind"),
            (with("kind", json!("local")), "declared nowhere"),
            (with("type", json!("a\nb")), "type is no text of one line"),
            (with("type", json!("a\u{202e}b")), "type is no text of one line"),
            (with("type", json!(long)), "type is no text of one line"),
            (with("type", json!({"a": 1})), "type is no text of one line"),
            (with("item", json!({"crate": "alloc"})), "no path"),
            (with("item", json!({"crate": "alloc", "path": ["a", "\u{1b}[2J"]})), "no names"),
            (with("item", json!("file:///etc/passwd")), "that is none"),
            (with("headers", json!("before")), "which headers"),
            (with("headers", json!("later")), "which headers"),
            (with("doubt", json!("no")), "doubt"),
            (json!([1, 2]), "no JSON object"),
        ] {
            let e = of(&v).unwrap_err();
            assert!(e.contains(why), "{v}: {e}");
        }
        assert!(read(b"{\"n\":3", asked(36)).unwrap_err().contains("no JSON object"));
        assert!(read(b"\xff\xfe", asked(36)).unwrap_err().contains("no JSON object"));
        assert!(read(&vec![b' '; MAX_ANSWER + 1], asked(36)).is_err());
        assert!(read(&b"[".repeat(MAX_ANSWER), asked(36)).is_err());
    }

    #[test]
    fn a_name_is_said_to_mean_only_what_has_that_name() {
        let local = |span: [usize; 2], declared: [usize; 2]| json!({"n": 3, "version": 9, "span": span, "declared": declared, "kind": "local", "type": "usize", "headers": "now"});
        let at = TEXT.rfind('n').unwrap();
        assert!(read(local([at, at + 1], [27, 28]).to_string().as_bytes(), asked(at)).is_ok(), "{}", &TEXT[27..28]);
        assert!(read(local([at, at + 1], [5, 8]).to_string().as_bytes(), asked(at)).unwrap_err().contains("another name"));
        let mut field = with("kind", json!("field"));
        field["field"] = json!("rm -rf");
        assert!(of(&field).unwrap_err().contains("another name"));
    }

    #[test]
    fn a_program_says_what_it_is() {
        let of = |commit: &str, compiler: &str| hello(json!({"commit": commit, "compiler": compiler}).to_string().as_bytes());
        assert!(of(&"a".repeat(40), "0123456789abcdef").is_ok());
        assert!(of("HEAD", "0123456789abcdef").is_err() && of(&"a".repeat(40), "").is_err() && hello(b"hello").is_err());
    }
}
