//! Reads a file's items, by the compiler's grammar of them. Of a function's body, a value or a type it reads only where it ends.
//! What it cannot read is an error that says where: a page that left an item out would say that there is none.

use std::cell::Cell;
use std::collections::BTreeMap;

use crate::items::{Around, Call, Crate, Declaration, Declared, Item, Kind, Lines, Member, Module, Place, Reexport, Seen, Unread, joined};
use crate::lex::{Lexed, Lexeme, is_name, lex};
use crate::names::Generics;

/// One import of a `use`.
#[derive(Debug, Clone)]
pub(crate) struct Use {
    /// It starts with `::`, so with another crate.
    pub global: bool,
    pub path: Vec<String>,
    /// The name it gives here, or `*` for all that a module has.
    pub name: String,
    pub docs: String,
    pub place: Place,
    pub seen: Seen,
}

impl Use {
    pub fn reexport(&self) -> Reexport {
        let to = match self.name.as_str() {
            "*" => "::*".to_string(),
            name if self.path.last().is_some_and(|l| l == name) => String::new(),
            name => format!(" as {name}"),
        };
        let from = if self.global { "::" } else { "" };
        let pub_ = if self.seen == Seen::Public { "pub" } else { "pub(crate)" };
        Reexport { text: format!("{pub_} use {from}{}{to};", self.path.join("::")), path: self.path.clone(), docs: self.docs.clone(), place: self.place.clone(), seen: self.seen }
    }
}

/// An impl block, before its type is found.
#[derive(Debug, Clone)]
pub(crate) struct Impled {
    /// The path of the type it is for.
    pub of: Vec<String>,
    /// The trait, as [`crate::Impl::of`] shows it.
    pub of_trait: Option<String>,
    pub header: String,
    /// What the compiler names it by: `impl` and the words of its header.
    pub name: String,
    pub conditions: Vec<String>,
    pub members: Vec<Member>,
    pub place: Place,
    pub generics: Generics,
}

/// How deep a crate's modules, its blocks of foreign functions and the trees of its imports may nest. People write a handful.
const DEPTH: usize = 64;
/// How many modules a crate may have, and how long a name may be: a path of names is written for each item.
const MODULES: usize = 10_000;
const NAME: usize = 256;
/// How many bytes the paths of a crate's modules and imports may have together, once each is written in full.
const PATHS: usize = 16 << 20;

type Result<T> = std::result::Result<T, Unread>;

/// What stands before an item.
struct Preamble<'a> {
    docs: String,
    attributes: Vec<Attribute>,
    seen: Seen,
    /// The first token of its declaration, `pub` among them.
    start: Lexed<'a>,
    line: usize,
    /// The line of the first of all this.
    first: usize,
}

struct Attribute {
    name: String,
    /// As it is written, `#[` and `]` with it.
    text: String,
    /// The words and marks after its name.
    rest: Vec<String>,
}

impl Preamble<'_> {
    fn marked(&self, name: &str) -> bool {
        self.attributes.iter().any(|a| a.name == name && a.rest.is_empty())
    }

    /// It is there for the crate's tests alone.
    fn for_tests(&self) -> bool {
        self.attributes.iter().any(|a| (a.name == "test" && a.rest.is_empty()) || only_tests(a))
    }

    fn conditions(&self) -> Vec<String> {
        self.attributes.iter().filter(|a| a.name == "cfg").map(|a| a.text.clone()).collect()
    }

    /// The traits it derives.
    fn derived(&self) -> Vec<String> {
        let lists = self.attributes.iter().filter(|a| a.name == "derive");
        lists.flat_map(|a| a.rest.concat().trim_matches(['(', ')']).split(',').map(str::to_string).collect::<Vec<_>>()).filter(|d| !d.is_empty()).collect()
    }
}

fn only_tests(a: &Attribute) -> bool {
    a.name == "cfg" && a.rest == ["(", "test", ")"]
}

/// The text of documentation comments without their marks.
fn docs_of(comments: &[&str]) -> String {
    let one = |c: &&str| match c.strip_prefix("/*") {
        Some(_) => {
            let inside = &c[3..c.len().saturating_sub(2).max(3)];
            let lines = inside.split('\n').map(|l| {
                let bare = l.trim_start_matches([' ', '\t']);
                bare.strip_prefix('*').map_or(l, |r| r.strip_prefix([' ', '\t']).unwrap_or(r))
            });
            lines.collect::<Vec<_>>().join("\n")
        }
        None => c[3..].strip_prefix(' ').unwrap_or(&c[3..]).to_string(),
    };
    comments.iter().map(one).collect::<Vec<_>>().join("\n").trim().to_string()
}

struct Parser<'a> {
    code: &'a str,
    file: &'a str,
    /// Neither spaces nor plain comments.
    tokens: Vec<Lexed<'a>>,
    i: usize,
    /// Where each line starts.
    lines: Vec<usize>,
    /// How many blocks of foreign functions are open.
    foreign: usize,
    /// What is there for the crate's tests alone is read too.
    tests: bool,
}

/// Reads a file, and the files of the modules that it declares, into the module that `around` names.
pub(crate) fn parse_file(c: &mut Crate, files: &BTreeMap<String, String>, file: &str, around: Around) -> Result<()> {
    let code = &files[file];
    let tokens = lex(code).into_iter().filter(|t| !matches!(t.kind, Lexeme::Space | Lexeme::Comment)).collect();
    let lines = std::iter::once(0).chain(code.bytes().enumerate().filter(|(_, b)| *b == b'\n').map(|(i, _)| i + 1)).collect();
    Parser { code, file, tokens, i: 0, lines, foreign: 0, tests: c.tests }.items(c, files, around, None)
}

impl<'a> Parser<'a> {
    fn now(&self) -> Option<Lexed<'a>> {
        self.tokens.get(self.i).copied()
    }

    fn at(&self, ahead: usize, text: &str) -> bool {
        self.tokens.get(self.i + ahead).is_some_and(|t| t.text == text && !t.antt && matches!(t.kind, Lexeme::Word | Lexeme::Mark))
    }

    fn is(&self, text: &str) -> bool {
        self.at(0, text)
    }

    fn eat(&mut self, text: &str) -> bool {
        let is = self.is(text);
        self.i += usize::from(is);
        is
    }

    fn line(&self, at: usize) -> usize {
        self.lines.partition_point(|start| *start <= at)
    }

    fn place(&self, line: usize) -> Place {
        Place { file: self.file.to_string(), line }
    }

    /// The lines from `first` to the last token gone past.
    fn lines_from(&self, first: usize) -> Lines {
        let last = &self.tokens[self.i - 1];
        Lines { first, last: self.line(last.at + last.text.len() - 1) }
    }

    /// Whether it is there for the crate's tests alone, and those are not read.
    fn left_out(&self, p: &Preamble) -> bool {
        !self.tests && p.for_tests()
    }

    fn fail<T>(&self, at: usize, why: impl Into<String>) -> Result<T> {
        Err(Unread { place: self.place(self.line(at)), why: why.into() })
    }

    /// Fails where the parser is.
    fn expected<T>(&self, what: &str) -> Result<T> {
        match self.now() {
            Some(t) => self.fail(t.at, format!("expected {what}, not `{}`", t.text.lines().next().unwrap_or_default())),
            None => self.fail(self.code.len(), format!("expected {what}, but the file ends")),
        }
    }

    fn expect(&mut self, text: &str) -> Result<()> {
        if self.eat(text) { Ok(()) } else { self.expected(&format!("`{text}`")) }
    }

    fn name(&mut self) -> Result<String> {
        match self.now() {
            // These are names in the Rust dialect.
            Some(t) if t.kind == Lexeme::Word && t.text.len() > NAME => self.fail(t.at, format!("a name has more than {NAME} characters")),
            Some(t) if is_name(&t) || (self.file.ends_with(".rs") && matches!(t.text, "ensures" | "gen" | "ghost" | "requires")) => {
                self.i += 1;
                Ok(t.text.to_string())
            }
            _ => self.expected("a name"),
        }
    }

    /// Goes past the bracket here and all it holds, whatever kind of bracket it is.
    fn group(&mut self) -> Result<()> {
        let open = self.now().expect("a bracket is here");
        let mut closers: Vec<&str> = Vec::new();
        while let Some(t) = self.now() {
            self.i += 1;
            match t.kind {
                Lexeme::OpenAntt => {
                    while self.now().is_some_and(|t| t.kind != Lexeme::CloseAntt) {
                        self.i += 1;
                    }
                    if self.now().is_none() {
                        return self.fail(t.at, "no `}` closes this `{`");
                    }
                    self.i += 1;
                }
                Lexeme::Mark => match t.text {
                    "(" => closers.push(")"),
                    "[" => closers.push("]"),
                    "{" => closers.push("}"),
                    ")" | "]" | "}" if closers.pop() != Some(t.text) => return self.fail(t.at, format!("this `{}` closes nothing", t.text)),
                    _ => {}
                },
                _ => {}
            }
            if closers.is_empty() {
                return Ok(());
            }
        }
        self.fail(open.at, format!("nothing closes this `{}`", open.text))
    }

    fn at_bracket(&self) -> bool {
        self.now().is_some_and(|t| t.kind == Lexeme::OpenAntt) || ["(", "[", "{"].iter().any(|b| self.is(b))
    }

    /// The source from a token to the one before the parser. Its lines lose the indent that its first has.
    fn since(&self, start: &Lexed) -> String {
        let last = &self.tokens[self.i - 1];
        let line = self.lines[self.line(start.at) - 1];
        dedent(&self.code[start.at..last.at + last.text.len()], &self.code[line..start.at])
    }

    /// Goes on to the first of `ends` outside every bracket and the angle brackets of types.
    fn until(&mut self, ends: &[&str]) -> Result<()> {
        let mut angle = 0usize;
        while let Some(t) = self.now() {
            if angle == 0 && ends.iter().any(|e| self.is(e)) {
                return Ok(());
            }
            if self.at_bracket() {
                self.group()?;
                continue;
            }
            if t.kind == Lexeme::Mark {
                match t.text {
                    "<" => angle += 1,
                    "<<" => angle += 2,
                    // `where l >= { m + 1 }` bounds a level.
                    ">=" if angle == 0 && self.at(1, "{") => {
                        self.i += 1;
                        self.group()?;
                        continue;
                    }
                    ">" | ">=" => angle = angle.saturating_sub(1),
                    ">>" | ">>=" => angle = angle.saturating_sub(2),
                    ")" | "]" | "}" => break,
                    _ => {}
                }
            }
            self.i += 1;
        }
        self.expected(&ends.iter().map(|e| format!("`{e}`")).collect::<Vec<_>>().join(" or "))
    }

    /// Goes on to the `;` that ends a value, whatever its operators.
    fn until_semicolon(&mut self) -> Result<()> {
        while let Some(t) = self.now() {
            if self.is(";") {
                return Ok(());
            }
            if self.at_bracket() {
                self.group()?;
            } else if t.kind == Lexeme::Mark && matches!(t.text, ")" | "]" | "}") {
                break;
            } else {
                self.i += 1;
            }
        }
        self.expected("`;`")
    }

    /// The names of the generic parameters in the `<…>` here, if one is, which the parser goes past.
    fn generics(&mut self) -> Result<Vec<String>> {
        let mut out = Vec::new();
        if !self.is("<") {
            return Ok(out);
        }
        let open = self.now().expect("a token is here");
        let (mut angle, mut first) = (0usize, false);
        while let Some(t) = self.now() {
            if self.at_bracket() {
                self.group()?;
                first = false;
                continue;
            }
            self.i += 1;
            if t.kind == Lexeme::Mark {
                match t.text {
                    "<" => (angle, first) = (angle + 1, angle == 0),
                    "<<" => (angle, first) = (angle + 2, false),
                    ">" | ">=" => angle -= 1,
                    ">>" | ">>=" => angle = angle.saturating_sub(2),
                    "," => first = angle == 1,
                    _ => first = false,
                }
                if angle == 0 {
                    return Ok(out);
                }
            } else if first && t.text != "const" && !(t.text == "level" && self.now().is_some_and(|n| is_name(&n))) {
                if is_name(&t) {
                    out.push(t.text.to_string());
                }
                first = false;
            }
        }
        self.fail(open.at, "nothing closes this `<`")
    }

    fn attribute(&mut self) -> Result<Attribute> {
        let start = self.now().expect("`#` is here");
        self.i += 1;
        self.eat("!");
        if !self.is("[") {
            return self.expected("`[`");
        }
        let from = self.i + 1;
        self.group()?;
        let inside: Vec<&Lexed> = self.tokens[from..self.i - 1].iter().collect();
        let name = inside.first().map(|t| t.text.to_string()).unwrap_or_default();
        Ok(Attribute { name, text: self.since(&start), rest: inside.iter().skip(1).map(|t| t.text.to_string()).collect() })
    }

    /// Reads what stands before an item, or `None` when nothing follows it.
    fn preamble(&mut self) -> Result<Option<Preamble<'a>>> {
        let (mut docs, mut attributes) = (Vec::new(), Vec::new());
        let first = self.now().map_or(0, |t| self.line(t.at));
        loop {
            match self.now() {
                Some(t) if t.kind == Lexeme::Doc => {
                    docs.push(t.text);
                    self.i += 1;
                }
                Some(t) if t.kind == Lexeme::InnerDoc => return self.fail(t.at, "`//!` stands before what it is about: it is for the start of a file or module"),
                _ if self.is("#") && !self.at(1, "!") => attributes.push(self.attribute()?),
                None => return Ok(None),
                _ if self.is("}") => return Ok(None),
                Some(start) => {
                    let line = self.line(start.at);
                    let mut seen = Seen::Private;
                    if self.eat("pub") {
                        seen = Seen::Public;
                        // `pub (u8, u8)` is a tuple's field.
                        if self.is("(") && ["crate", "self", "super", "in"].iter().any(|w| self.at(1, w)) && (self.at(2, ")") || self.at(1, "in")) {
                            self.group()?;
                            seen = Seen::Restricted;
                        }
                    }
                    if seen == Seen::Public && attributes.iter().any(|a: &Attribute| a.name == "doc" && a.rest == ["(", "hidden", ")"]) {
                        seen = Seen::Restricted;
                    }
                    return Ok(Some(Preamble { docs: docs_of(&docs), attributes, seen, start, line, first }));
                }
            }
        }
    }

    /// Goes past the words before `fn`, `trait` and the like, and gives the `extern "ABI"` among them if it starts a block.
    fn modifiers(&mut self) -> bool {
        self.eat("final");
        if ["async", "unsafe", "extern", "fn", "asm"].iter().any(|w| self.at(1, w)) {
            self.eat("const");
        }
        self.eat("async");
        self.eat("unsafe");
        if self.at(1, "fn") || self.at(1, "static") {
            let _ = self.eat("safe") || self.eat("asm");
        }
        if self.is("extern") && self.tokens.get(self.i + 1).is_some_and(|t| t.kind == Lexeme::Quoted) {
            self.i += 2;
            return !self.is("fn");
        }
        false
    }

    /// Reads a function's header, from its `fn` on: its name, its generic parameters, and to its body or `;`, which it goes past.
    fn function(&mut self, start: &Lexed) -> Result<(String, Vec<String>, String)> {
        self.expect("fn")?;
        let name = self.name()?;
        let generics = self.generics()?;
        self.until(&["{", ";"])?;
        let text = self.since(start);
        self.body()?;
        Ok((name, generics, text))
    }

    /// Goes past a body or the `;` in its place.
    fn body(&mut self) -> Result<()> {
        if self.eat(";") {
            return Ok(());
        }
        self.group()
    }

    /// Whether a macro is called here: a path and `!`, outside `macro_rules!`.
    fn at_call(&self) -> bool {
        let mut i = usize::from(self.at(0, "::"));
        loop {
            let word = self.tokens.get(self.i + i).is_some_and(|t| t.kind == Lexeme::Word && (is_name(t) || matches!(t.text, "crate" | "self" | "super")));
            if !word {
                return false;
            }
            if self.at(i + 1, "!") {
                return !self.at(i, "macro_rules");
            }
            if !self.at(i + 1, "::") {
                return false;
            }
            i += 2;
        }
    }

    fn call(&mut self, p: &Preamble) -> Result<Call> {
        let start = self.now().expect("a call is here");
        while !self.is("!") {
            self.i += 1;
        }
        let name = self.since(&start);
        self.i += 1;
        if !self.at_bracket() {
            return self.expected("the macro's arguments");
        }
        self.group()?;
        self.eat(";");
        Ok(Call { name, place: self.place(p.line), lines: self.lines_from(p.first) })
    }

    /// Reads items into a module, to the file's end or, for a module in braces, past the `}` for the `{` at `open`.
    fn items(&mut self, c: &mut Crate, files: &BTreeMap<String, String>, around: Around, open: Option<usize>) -> Result<()> {
        let here = around.module;
        let mut inner = Vec::new();
        loop {
            match self.now() {
                None => match open {
                    Some(at) => return self.fail(at, "nothing closes this `{`"),
                    None => break,
                },
                Some(t) if t.kind == Lexeme::InnerDoc => {
                    inner.push(t.text);
                    self.i += 1;
                    continue;
                }
                Some(t) if self.is("}") => {
                    if open.is_none() {
                        return self.fail(t.at, "this `}` closes nothing");
                    }
                    self.i += 1;
                    break;
                }
                _ if self.is("#") && self.at(1, "!") => {
                    let a = self.attribute()?;
                    let m = &mut c.modules[here].module;
                    if here == 0 && a.name == "total" && a.rest.is_empty() {
                        c.total = true;
                    } else if a.name == "cfg" {
                        m.conditions.push(a.text);
                    }
                    continue;
                }
                _ => {}
            }
            let Some(p) = self.preamble()? else { continue };
            self.item(c, files, &around, p)?;
        }
        let m = &mut c.modules[here].module;
        m.docs = joined(&m.docs, &docs_of(&inner));
        Ok(())
    }

    fn item(&mut self, c: &mut Crate, files: &BTreeMap<String, String>, around: &Around, p: Preamble<'a>) -> Result<()> {
        let here = around.module;
        let tests = self.left_out(&p);
        if self.at_call() {
            let call = self.call(&p)?;
            if !tests {
                c.modules[here].module.calls.push(call);
            }
            return Ok(());
        }
        if self.modifiers() {
            // A block of foreign functions: each is the module's.
            let at = self.now().map_or(self.code.len(), |t| t.at);
            self.expect("{")?;
            self.foreign += 1;
            if self.foreign > DEPTH {
                return self.fail(at, format!("blocks nest more than {DEPTH} deep"));
            }
            loop {
                if self.eat("}") {
                    self.foreign -= 1;
                    return Ok(());
                }
                let Some(one) = self.preamble()? else {
                    if self.now().is_none() {
                        return self.fail(at, "nothing closes this `{`");
                    }
                    continue;
                };
                let one = Preamble { attributes: if tests { p.attributes.iter().chain(&one.attributes).map(Attribute::copy).collect() } else { one.attributes }, ..one };
                self.item(c, files, around, one)?;
            }
        }
        let (kind, name, generics, text, mut open_text, mut members) = match self.now() {
            _ if self.is("fn") => {
                let (name, generics, text) = self.function(&p.start)?;
                (Kind::Function, name, generics, text, None, vec![])
            }
            _ if self.is("struct") => {
                self.i += 1;
                let name = self.name()?;
                let generics = self.generics()?;
                let (text, open) = self.fields(&p.start)?;
                (Kind::Struct, name, generics, text, open, vec![])
            }
            _ if self.is("enum") || (self.is("union") && self.tokens.get(self.i + 1).is_some_and(is_name)) => {
                let kind = if self.is("enum") { Kind::Enum } else { Kind::Union };
                self.i += 1;
                let name = self.name()?;
                let generics = self.generics()?;
                self.until(&["{"])?;
                self.group()?;
                (kind, name, generics, self.since(&p.start), None, vec![])
            }
            _ if self.is("trait") => {
                self.i += 1;
                let name = self.name()?;
                let generics = self.generics()?;
                self.until(&["{"])?;
                let text = self.since(&p.start);
                let members = self.members(c.total, here, &Generics::within(generics.clone(), &Generics::default()), true)?;
                (Kind::Trait, name, generics, text, None, members)
            }
            _ if self.is("type") => {
                self.i += 1;
                let name = self.name()?;
                let generics = self.generics()?;
                self.until(&[";"])?;
                self.i += 1;
                (Kind::Type, name, generics, self.since(&p.start), None, vec![])
            }
            _ if self.is("const") || self.is("static") => {
                let kind = if self.is("const") { Kind::Const } else { Kind::Static };
                self.i += 1;
                self.eat("mut");
                // `const _` is a check, and has no name to show.
                let name = if self.eat("_") { String::new() } else { self.name()? };
                self.until_semicolon()?;
                self.i += 1;
                (kind, name, vec![], self.since(&p.start), None, vec![])
            }
            _ if self.is("ghost") => {
                self.i += 1;
                if self.now().is_some_and(|t| t.kind == Lexeme::OpenAntt) {
                    // Names for the proofs in this file.
                    self.group()?;
                    return self.expect(";");
                }
                let name = self.name()?;
                self.until_semicolon()?;
                self.i += 1;
                (Kind::Ghost, name, vec![], self.since(&p.start), None, vec![])
            }
            _ if self.is("macro_rules") => {
                self.i += 1;
                self.expect("!")?;
                let name = self.name()?;
                if !self.at_bracket() {
                    return self.expected("the macro's rules");
                }
                self.group()?;
                self.eat(";");
                let text = self.since(&p.start);
                (Kind::Macro, name, vec![], text, None, vec![])
            }
            _ if self.is("mod") => return self.module(c, files, around, p),
            _ if self.is("impl") => {
                let impled = self.impl_block(c.total, here, &p)?;
                if !tests && (self.tests || p.attributes.iter().all(|a| !(a.name == "doc" && a.rest == ["(", "hidden", ")"]))) {
                    c.modules[here].impls.push(impled);
                }
                return Ok(());
            }
            _ if self.is("use") => {
                self.i += 1;
                let mut found = Vec::new();
                self.imports(&mut found, &p, &[], None, 0, &c.paths)?;
                self.expect(";")?;
                if !tests {
                    c.modules[here].uses.extend(found);
                }
                return Ok(());
            }
            _ if self.is("extern") && self.at(1, "crate") => {
                self.i += 2;
                let path = self.now().map(|t| t.text.to_string()).unwrap_or_default();
                self.i += 1;
                let name = if self.eat("as") { self.now().map(|t| t.text.to_string()).unwrap_or_default() } else { path.clone() };
                self.until_semicolon()?;
                self.i += 1;
                c.modules[here].uses.push(Use { global: true, path: vec![path], name, docs: p.docs, place: self.place(p.line), seen: p.seen });
                return Ok(());
            }
            _ => return self.expected("an item"),
        };
        if tests || name.is_empty() {
            return Ok(());
        }
        let mut seen = p.seen;
        if kind == Kind::Macro && p.attributes.iter().any(|a| a.name == "macro_export") {
            seen = Seen::Public;
        }
        if kind == Kind::Macro {
            open_text = Some(format!("macro_rules! {name} {{ … }}"));
        }
        if kind == Kind::Trait {
            open_text = Some(format!("{text} {{ … }}"));
        }
        for m in &mut members {
            m.seen = Seen::Public;
        }
        let impls = p.derived().into_iter().map(|of| crate::Impl { of, header: String::new(), members: vec![], place: self.place(p.line), generics: Generics::default(), home: here }).collect();
        // An exported macro is the crate's own, wherever it is written.
        let to = if kind == Kind::Macro && seen == Seen::Public { 0 } else { here };
        let declared = Declaration { module: to, item: c.modules[to].module.items.len() };
        c.modules[to].module.items.push(Item {
            kind,
            name,
            conditions: p.conditions(),
            text,
            open_text,
            place: self.place(p.line),
            lines: self.lines_from(p.first),
            seen,
            total: kind == Kind::Function && total(&p, c.total),
            docs: p.docs,
            members,
            impls,
            generics: Generics::within(generics, &Generics::default()),
            declared,
        });
        Ok(())
    }

    fn module(&mut self, c: &mut Crate, files: &BTreeMap<String, String>, around: &Around, p: Preamble<'a>) -> Result<()> {
        let at = self.now().expect("`mod` is here").at;
        self.i += 1;
        let name = self.name()?;
        let bare = name.strip_prefix("r#").unwrap_or(&name).to_string();
        if c.modules[around.module].module.path.len() > DEPTH {
            return self.fail(at, format!("modules nest more than {DEPTH} deep"));
        }
        if c.modules.len() >= MODULES {
            return self.fail(at, format!("the crate has more than {MODULES} modules"));
        }
        let mut path = c.modules[around.module].module.path.clone();
        path.push(bare.clone());
        c.paths.set(c.paths.get() + path.iter().map(|n| n.len() + 24).sum::<usize>());
        if c.paths.get() > PATHS {
            return self.fail(at, "the crate's modules and imports have too many names in all");
        }
        let usual = format!("{}/{bare}", around.folder);
        let named = match p.attributes.iter().find(|a| a.name == "path") {
            Some(a) => match a.rest.get(1).and_then(|v| within(&around.start, v.trim_matches('"'))) {
                Some(file) => Some(file),
                None => return self.fail(at, "`#[path]` leads outside the crate"),
            },
            None => None,
        };
        let declared = |place: Place| Declared {
            module: Module { index: c.modules.len(), path, docs: p.docs.clone(), conditions: p.conditions(), place, seen: p.seen, items: vec![], reexports: vec![], calls: vec![] },
            parent: Some(around.module),
            uses: vec![],
            impls: vec![],
        };
        let module = c.modules.len();
        if let Some(open) = self.now().filter(|_| self.is("{")) {
            self.i += 1;
            if self.left_out(&p) {
                self.i -= 1;
                return self.group();
            }
            c.modules.push(declared(self.place(p.line)));
            let folder = named.unwrap_or(usual);
            return self.items(c, files, Around { module, start: folder.clone(), folder }, Some(open.at));
        }
        self.expect(";")?;
        if self.left_out(&p) {
            return Ok(());
        }
        let candidates = match &named {
            Some(file) => vec![file.clone()],
            None => vec![format!("{usual}.rt"), format!("{usual}.rs"), format!("{usual}/mod.rs")],
        };
        let found: Vec<&String> = candidates.iter().filter(|f| files.contains_key(*f)).collect();
        let file = match &found[..] {
            [one] => (*one).clone(),
            // Under a condition that does not hold here, a build needs no file.
            [] if p.attributes.iter().any(|a| a.name == "cfg" || a.name == "cfg_attr") || self.conditional(c, around.module) => return Ok(()),
            [] => return self.fail(at, format!("the module {bare} has no file: neither {}", candidates.join(" nor "))),
            [one, two, ..] => return self.fail(at, format!("the module {bare} has two files, {one} and {two}")),
        };
        let mut ancestor = Some(around.module);
        while let Some(a) = ancestor {
            if c.modules[a].module.place.file == file && c.modules[a].module.place.line == 1 {
                return self.fail(at, format!("the module {bare} is in its own file, {file}"));
            }
            ancestor = c.modules[a].parent;
        }
        c.modules.push(declared(Place { file: file.clone(), line: 1 }));
        let start = file.rsplit_once('/').map_or(String::new(), |(folder, _)| folder.to_string());
        let folder = if named.is_some() { start.clone() } else { usual };
        parse_file(c, files, &file, Around { module, folder, start })
    }

    /// Whether a module is under a condition, or in one that is.
    fn conditional(&self, c: &Crate, at: usize) -> bool {
        !c.modules[at].module.conditions.is_empty() || c.modules[at].parent.is_some_and(|p| self.conditional(c, p))
    }

    /// Reads a struct's fields, and gives its whole text and, when some fields are not public, the text its users see.
    fn fields(&mut self, start: &Lexed<'a>) -> Result<(String, Option<String>)> {
        self.until(&["{", "(", ";"])?;
        if self.eat(";") {
            return Ok((self.since(start), None));
        }
        let header = self.since(start);
        let named = self.is("{");
        let open = self.now().expect("a bracket is here");
        self.i += 1;
        let close = if named { "}" } else { ")" };
        let (mut shown, mut hidden) = (Vec::new(), false);
        while !self.is(close) {
            let from = self.now();
            let Some(p) = self.preamble()? else {
                if self.is(close) {
                    break;
                }
                return self.fail(open.at, format!("nothing closes this `{}`", open.text));
            };
            self.until(&[",", close])?;
            let text = self.since(&from.expect("a field is here"));
            let public = p.seen == Seen::Public;
            hidden |= !public;
            shown.push(if public { Some(text) } else { None });
            self.eat(",");
        }
        self.i += 1;
        let after = self.now();
        if !named {
            self.until(&[";"])?;
        }
        let tail = if named || self.is(";") && after.is_some_and(|t| t.text == ";") { String::new() } else { format!(" {}", self.since(&after.expect("a clause is here"))) };
        if !named {
            self.i += 1;
        }
        let text = self.since(start);
        if !hidden {
            return Ok((text, None));
        }
        if !named {
            let fields: Vec<&str> = shown.iter().map(|f| f.as_deref().unwrap_or("_")).collect();
            return Ok((text, Some(format!("{header}({}){tail};", fields.join(", ")))));
        }
        let mut lines: Vec<String> = shown.iter().flatten().map(|f| f.split('\n').map(|l| if l.is_empty() { l.to_string() } else { format!("    {l}") }).collect::<Vec<_>>().join("\n") + ",").collect();
        lines.push("    // private fields".into());
        Ok((text, Some(format!("{header} {{\n{}\n}}", lines.join("\n")))))
    }

    /// Reads the members of a trait or an impl, from its `{` past its `}`.
    fn members(&mut self, crate_total: bool, home: usize, outer: &Generics, of_trait: bool) -> Result<Vec<Member>> {
        let open = self.now().expect("`{` is here");
        self.expect("{")?;
        let mut out = Vec::new();
        loop {
            if self.eat("}") {
                return Ok(out);
            }
            if self.now().is_some_and(|t| t.kind == Lexeme::InnerDoc) {
                self.i += 1;
                continue;
            }
            if self.is("#") && self.at(1, "!") {
                self.attribute()?;
                continue;
            }
            let Some(p) = self.preamble()? else {
                if self.now().is_none() {
                    return self.fail(open.at, "nothing closes this `{`");
                }
                continue;
            };
            if self.at_call() {
                let call = self.call(&p)?;
                out.push(Member { kind: Kind::Macro, text: format!("{}! {{ … }}", call.name), name: call.name, docs: String::new(), conditions: vec![], place: call.place, lines: call.lines, seen: Seen::Public, total: false, generics: outer.clone(), home });
                continue;
            }
            self.modifiers();
            let (kind, name, own, text) = if self.is("fn") {
                let (name, own, text) = self.function(&p.start)?;
                (Kind::Function, name, own, text)
            } else {
                let kind = if self.eat("const") {
                    Kind::Const
                } else if self.eat("type") {
                    Kind::Type
                } else if self.eat("ghost") {
                    if self.now().is_some_and(|t| t.kind == Lexeme::OpenAntt) {
                        // Names for the proofs of this block.
                        self.group()?;
                        self.expect(";")?;
                        continue;
                    }
                    Kind::Ghost
                } else {
                    return self.expected("a function, a constant, a type or a ghost");
                };
                let name = self.name()?;
                self.until_semicolon()?;
                self.i += 1;
                (kind, name, vec![], self.since(&p.start))
            };
            if self.left_out(&p) {
                continue;
            }
            let hidden = p.attributes.iter().any(|a| a.name == "doc" && a.rest == ["(", "hidden", ")"]);
            out.push(Member {
                kind,
                name,
                conditions: p.conditions(),
                text,
                place: self.place(p.line),
                lines: self.lines_from(p.first),
                seen: if of_trait && !hidden { Seen::Public } else { p.seen },
                total: kind == Kind::Function && total(&p, crate_total),
                docs: p.docs,
                generics: Generics::within(own, outer),
                home,
            });
        }
    }

    fn impl_block(&mut self, crate_total: bool, home: usize, p: &Preamble<'a>) -> Result<Impled> {
        self.expect("impl")?;
        let generics = self.generics()?;
        let from = self.i;
        self.until(&["{"])?;
        let header = self.since(&p.start);
        // `A for B` or a type alone, before `as` or `where`. A `for<'a>` binds a lifetime.
        let (mut angle, mut split, mut end, mut i) = (0i32, None, self.i, from);
        while i < self.i {
            let t = &self.tokens[i];
            let word = |w: &str| t.kind == Lexeme::Word && t.text == w;
            match t.text {
                "<" => angle += 1,
                "<<" => angle += 2,
                ">" => angle -= 1,
                ">>" => angle -= 2,
                _ if angle == 0 && word("for") && self.tokens[i + 1].text != "<" => split = Some(i),
                _ if angle == 0 && (word("where") || word("as")) => {
                    end = i;
                    break;
                }
                _ => {}
            }
            i += 1;
        }
        let text = |from: usize, to: usize| -> String {
            let last = &self.tokens[to - 1];
            self.code[self.tokens[from].at..last.at + last.text.len()].split_whitespace().collect::<Vec<_>>().join(" ")
        };
        let of_from = split.map_or(from, |s| s + 1);
        if of_from >= end {
            return self.expected("a type");
        }
        // The words of the header, up to its `where`.
        let named = self.tokens[from..self.i].iter().take_while(|t| !(t.kind == Lexeme::Word && t.text == "where"));
        let mut name = String::from("impl");
        for t in named {
            for word in t.text.split(|c: char| !c.is_ascii_alphanumeric() && c != '_') {
                let word = word.trim_start_matches('_');
                if !word.is_empty() {
                    name.push('-');
                    name.push_str(word);
                }
            }
        }
        let (of, reference) = type_path(&self.tokens[of_from..end]);
        let of_trait = split.map(|s| if reference { format!("{} for {}", text(from, s), text(of_from, end)) } else { text(from, s) });
        let of = if of.len() == 1 && generics.contains(&of[0]) { vec![] } else { of };
        let generics = Generics::within(generics, &Generics::default());
        let members = self.members(crate_total, home, &generics, split.is_some())?;
        Ok(Impled { of, of_trait, header, name, conditions: p.conditions(), members, place: self.place(p.line), generics })
    }

    /// Reads one tree of a `use`, after the path `before`.
    fn imports(&mut self, out: &mut Vec<Use>, p: &Preamble, before: &[String], global: Option<bool>, depth: usize, paths: &Cell<usize>) -> Result<()> {
        if depth > DEPTH || before.len() > DEPTH {
            let at = self.now().map_or(self.code.len(), |t| t.at);
            return self.fail(at, format!("an import nests more than {DEPTH} deep"));
        }
        paths.set(paths.get() + before.iter().map(|n| n.len() + 24).sum::<usize>());
        if paths.get() > PATHS {
            return self.fail(self.now().map_or(self.code.len(), |t| t.at), "the crate's modules and imports have too many names in all");
        }
        let mut path = before.to_vec();
        let leading = self.eat("::");
        let global = global.unwrap_or(leading);
        let make = |path: Vec<String>, name: String, place: Place| Use { global, path, name, docs: p.docs.clone(), place, seen: p.seen };
        loop {
            if self.eat("*") {
                out.push(make(path, "*".into(), self.place(p.line)));
                return Ok(());
            }
            if self.eat("{") {
                while !self.eat("}") {
                    self.imports(out, p, &path, Some(global), depth + 1, paths)?;
                    if !self.eat(",") && !self.is("}") {
                        return self.expected("`,` or `}`");
                    }
                }
                return Ok(());
            }
            let Some(t) = self.now().filter(|t| t.kind == Lexeme::Word && (is_name(t) || matches!(t.text, "crate" | "self" | "super" | "Self"))) else {
                return self.expected("a name to import");
            };
            if t.text.len() > NAME || path.len() > DEPTH {
                return self.fail(t.at, format!("an import has more than {DEPTH} names, or one of more than {NAME} characters"));
            }
            self.i += 1;
            // `{self}` is the module itself.
            if t.text != "self" || path.is_empty() {
                path.push(t.text.to_string());
            }
            if self.eat("::") {
                continue;
            }
            let own = path.last().cloned().unwrap_or_default();
            let name = if self.eat("as") {
                if self.eat("_") { None } else { Some(self.name()?) }
            } else {
                Some(own)
            };
            // One brought in for its methods alone has no name.
            out.extend(name.map(|name| make(path, name, self.place(p.line))));
            return Ok(());
        }
    }
}

impl Attribute {
    fn copy(&self) -> Attribute {
        Attribute { name: self.name.clone(), text: self.text.clone(), rest: self.rest.clone() }
    }
}

fn total(p: &Preamble, crate_total: bool) -> bool {
    !p.marked("partial") && (crate_total || p.marked("total"))
}

/// The path that a type starts with, without its arguments, and whether the type is a reference to it. A type of another
/// form, such as a slice, has none.
fn type_path(tokens: &[Lexed]) -> (Vec<String>, bool) {
    let mut rest = tokens.iter().peekable();
    let mut reference = false;
    while rest.next_if(|t| matches!(t.text, "&" | "&&" | "mut") || t.kind == Lexeme::Lifetime).is_some() {
        reference = true;
    }
    let mut path = Vec::new();
    let _ = rest.next_if(|t| t.text == "::");
    while let Some(t) = rest.next_if(|t| t.kind == Lexeme::Word && (is_name(t) || matches!(t.text, "crate" | "self" | "super"))) {
        path.push(t.text.to_string());
        if rest.next_if(|t| t.text == "::").is_none() {
            break;
        }
    }
    (path, reference)
}

/// The path `written` from a folder, with no `.` or `..`, unless it leaves the crate's sources.
fn within(folder: &str, written: &str) -> Option<String> {
    let mut path: Vec<&str> = folder.split('/').collect();
    for part in written.split('/') {
        match part {
            "" => return None,
            "." => {}
            ".." => {
                path.pop();
                if path.is_empty() {
                    return None;
                }
            }
            _ => path.push(part),
        }
    }
    (path.first() == Some(&"src")).then(|| path.join("/"))
}

/// A text whose first line had this indent before it, with that taken off its other lines, and the spaces at their ends.
fn dedent(text: &str, before: &str) -> String {
    let indent = &before[..before.len() - before.trim_start().len()];
    let lines = text.split('\n').enumerate().map(|(n, l)| if n > 0 { l.strip_prefix(indent).unwrap_or(l) } else { l }.trim_end());
    lines.collect::<Vec<_>>().join("\n")
}
