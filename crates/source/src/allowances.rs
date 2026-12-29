//! What a crate's functions may do beside giving their results, as its specs/Allows.antt says. The compiler proves that they do no more.
//!
//! The file is AnTT, in which much could stand. Here it is read only when it is written as Rattle's documentation has it: the imports of the
//! words, and one list. Anything else is refused, with its line, since a word may then mean something else.

use crate::lex::{Lexed, Lexeme, lex_antt};

/// What one word lets a function do.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Allowance {
    /// Nothing more than the methods of its bounds do.
    NoMore,
    HeapAborts,
    FallibleAllocations,
    Allocations,
    /// What `allocations` lets it, and the system calls of these names.
    CallsNamed(Vec<String>),
    Unrestricted,
}

/// What the functions below a path of the crate may do; the path of the whole crate is empty.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Allowed {
    pub path: String,
    pub allowance: Allowance,
}

/// What a file may import, and from where. No other word has a place in it.
const IMPORTS: [(&str, &[&str]); 4] = [
    ("Prim.Native.String", &["String"]),
    ("RattleDescriptions.Mode", &["Allowance", "allocations", "fallible_allocations", "heap_aborts", "no_more", "unrestricted"]),
    ("RattleGenerated.Prelude.Allowed", &["calls_named"]),
    ("std.List", &["List", "[]", "◌∷◌"]),
];

/// The declaration of the list, without its spaces, up to its first entry.
const HEAD: &str = "abbrevpuballowances{𝓁}:List(String×Allowance{𝓁})allowances=[";

struct Reader<'a> {
    text: &'a str,
    tokens: Vec<Lexed<'a>>,
    i: usize,
}

type Refused = (usize, String);

impl<'a> Reader<'a> {
    fn now(&self) -> &'a str {
        self.tokens.get(self.i).map_or("", |t| t.text)
    }

    fn eat(&mut self, text: &str) -> bool {
        let is = self.now() == text;
        self.i += usize::from(is);
        is
    }

    fn refuse<T>(&self, expected: &str) -> Result<T, Refused> {
        let at = self.tokens.get(self.i).map_or(self.text.len(), |t| t.at);
        let found = if self.now().is_empty() { "the file ends".to_string() } else { format!("there is `{}`", self.now().lines().next().unwrap_or_default()) };
        Err((1 + self.text[..at].matches('\n').count(), format!("expected {expected}, and {found}")))
    }

    fn expect(&mut self, text: &str) -> Result<(), Refused> {
        if self.eat(text) { Ok(()) } else { self.refuse(&format!("`{text}`")) }
    }

    fn quoted(&mut self) -> Result<String, Refused> {
        match self.tokens.get(self.i) {
            Some(t) if t.kind == Lexeme::Quoted && t.text.len() >= 2 && !t.text.contains('\\') => {
                self.i += 1;
                Ok(t.text.trim_matches('"').to_string())
            }
            _ => self.refuse("a name in quotes"),
        }
    }

    /// Takes tokens until their text is `whole`, and says whether it came to that.
    fn takes(&mut self, whole: &str) -> bool {
        let mut rest = whole;
        while !rest.is_empty() {
            match rest.strip_prefix(self.now()) {
                Some(r) if !self.now().is_empty() => rest = r,
                _ => return false,
            }
            self.i += 1;
        }
        true
    }

    fn import(&mut self) -> Result<(), Refused> {
        let Some((path, names)) = IMPORTS.iter().find(|(path, _)| {
            let from = self.i;
            let is = self.takes(path) && self.now() == "use";
            if !is {
                self.i = from;
            }
            is
        }) else {
            return self.refuse("a module that this file takes its words from");
        };
        self.expect("use")?;
        loop {
            if !names.iter().any(|n| {
                let from = self.i;
                let is = self.takes(n) && matches!(self.now(), "," | "from" | "abbrev");
                if !is {
                    self.i = from;
                }
                is
            }) {
                return self.refuse(&format!("a word of {path}, by its own name"));
            }
            if !self.eat(",") {
                return Ok(());
            }
        }
    }

    fn allowance(&mut self) -> Result<Allowance, Refused> {
        let simple = match self.now() {
            "no_more" => Allowance::NoMore,
            "heap_aborts" => Allowance::HeapAborts,
            "fallible_allocations" => Allowance::FallibleAllocations,
            "allocations" => Allowance::Allocations,
            "unrestricted" => Allowance::Unrestricted,
            "calls_named" => {
                self.i += 1;
                self.expect("[")?;
                let mut calls = Vec::new();
                while !self.eat("]") {
                    calls.push(self.quoted()?);
                    if !self.eat(",") && self.now() != "]" {
                        return self.refuse("`,` or `]`");
                    }
                }
                return Ok(Allowance::CallsNamed(calls));
            }
            _ => return self.refuse("an allowance"),
        };
        self.i += 1;
        Ok(simple)
    }
}

/// Reads specs/Allows.antt. One that is not written as the documentation has it is refused, with the line and why.
pub fn read_allowances(text: &str) -> Result<Vec<Allowed>, Refused> {
    let tokens = lex_antt(text).into_iter().filter(|t| !matches!(t.kind, Lexeme::Space | Lexeme::Comment)).collect();
    let mut r = Reader { text, tokens, i: 0 };
    while r.eat("from") {
        r.import()?;
    }
    if !r.takes(HEAD) {
        return r.refuse("the list `allowances`, as Rattle's documentation declares it");
    }
    let mut out: Vec<Allowed> = Vec::new();
    while !r.eat("]") {
        r.expect("(")?;
        let path = r.quoted()?;
        r.expect(",")?;
        let allowance = r.allowance()?;
        r.expect(")")?;
        if out.iter().any(|a| a.path == path) {
            return r.refuse(&format!("one entry for \"{path}\""));
        }
        out.push(Allowed { path, allowance });
        if !r.eat(",") && r.now() != "]" {
            return r.refuse("`,` or `]`");
        }
    }
    if r.i < r.tokens.len() { r.refuse("nothing after the list") } else { Ok(out) }
}
