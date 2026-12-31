//! What the name at a place of a crate's source leads to, in that crate or in another: for an editor, whose text may not be
//! saved, or not be whole.
//!
//! An item is told only when the source settles that it is meant. Macros are not expanded and conditions not decided, so of what a
//! place declares only a part is known; [`crate::settle`] says what follows from that. A [`World`] is the crates that see each
//! other, each read once.
//!
//! The source may be a stranger's, so all the work of one question has a budget, after which nothing is told.

use std::cell::{Cell, OnceCell, RefCell};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::ops::Range;
use std::rc::Rc;

use crate::items::{Called, Crate, Item, Kind, Member, Part, Seen, Source, Span, Unread, read_leniently};
use crate::lex::{Lexed, Lexeme, is_name, lex};
use crate::parse::{Use, called, imports_of};
use crate::settle::{Finds, beside, brought, imported, nearer};

pub mod offer;

/// A crate as an editor has it.
pub struct Known {
    pub name: String,
    files: BTreeMap<String, String>,
    source: Crate,
    /// What the macros of the crate say, by the macro.
    rules: HashMap<(usize, usize), Rules>,
    /// Some macro of the crate writes macros.
    writes_macros: bool,
    /// The impls that are of no trait, by the last name of their type: each by its module and its place there.
    impls: HashMap<String, Vec<(usize, usize)>>,
}

/// What a macro may write, by its own text.
struct Rules {
    words: HashSet<String>,
    /// The names that it declares as they stand in it.
    declares: HashSet<String>,
    /// It declares a name that it is given.
    declares_given: bool,
    /// None when it is not known.
    calls: Option<Vec<Called>>,
}

/// The words after which an item's name stands.
pub(crate) const DECLARES: [&str; 11] = ["const", "enum", "fn", "macro_rules", "mod", "static", "struct", "trait", "type", "union", "use"];

impl Rules {
    /// Reads what follows `macro_rules! name`.
    fn read(text: &str) -> Rules {
        let code = Code::read(text);
        let tokens = &code.tokens;
        let start = tokens.iter().position(|t| t.text == "!").map_or(tokens.len(), |i| i + 2);
        let words = tokens.iter().skip(start).filter(|t| t.kind == Lexeme::Word).map(|t| t.text.to_string()).collect();
        let (mut declares, mut declares_given) = (HashSet::new(), false);
        let ends = code.next_anywhere(|t| matches!(t.text, "{" | ";" | "=>"));
        let mut i = start;
        while i < tokens.len() {
            let t = &tokens[i];
            i += 1;
            if t.antt || t.kind != Lexeme::Word {
                continue;
            }
            // What is in an impl is no item of the module.
            if t.text == "impl" {
                if code.text(ends[i]) == "{" {
                    i = code.after[ends[i]];
                }
            } else if DECLARES.contains(&t.text) {
                // To the end of the name, or of all that a `use` brings; or to the next such word, which has its own.
                let ends: &[&str] = if t.text == "use" { &[";"] } else { &[";", ":", "=", "(", "<", "{", ",", ")"] };
                while i < tokens.len() && !ends.contains(&tokens[i].text) && !DECLARES.contains(&tokens[i].text) {
                    declares_given |= tokens[i].text == "$";
                    declares.insert(tokens[i].text.to_string());
                    i += 1;
                }
            }
        }
        Rules { words, declares, declares_given, calls: code.calls() }
    }

    /// Whether it may declare a name, given these words.
    fn may_declare(&self, name: &str, given: &HashSet<String>) -> bool {
        // Given a word that declares, it may write that before any other that it is given.
        self.declares.contains(name) || (given.contains(name) && (self.declares_given || DECLARES.iter().any(|d| given.contains(*d))))
    }
}

impl Known {
    /// Reads a crate, and leaves out what of it does not read.
    pub fn read(name: &str, files: BTreeMap<String, String>, program: bool) -> Result<Known, Unread> {
        let source = read_leniently(Source { name, files: &files, program, tests: true })?;
        let mut rules = HashMap::new();
        for (m, declared) in source.modules.iter().enumerate() {
            for (i, item) in declared.module.items.iter().enumerate().filter(|(_, i)| i.kind == Kind::Macro) {
                rules.insert((m, i), Rules::read(&item.text));
            }
        }
        let writes_macros = rules.values().any(|r| r.words.contains("macro_rules"));
        let mut impls: HashMap<String, Vec<(usize, usize)>> = HashMap::new();
        for (m, declared) in source.modules.iter().enumerate() {
            for (i, x) in declared.impls.iter().enumerate().filter(|(_, x)| x.of_trait.is_none()) {
                impls.entry(x.of.last().cloned().unwrap_or_default()).or_default().push((m, i));
            }
        }
        Ok(Known { name: name.into(), files, source, rules, writes_macros, impls })
    }

    pub fn file(&self, file: &str) -> Option<&str> {
        self.files.get(file).map(String::as_str)
    }

    fn item(&self, m: usize, i: usize) -> &Item {
        &self.source.modules[m].module.items[i]
    }

    /// What the names at a byte of a file are read by: nothing in a macro's rules.
    fn span_at(&self, file: &str, byte: usize) -> Option<&Span> {
        let spans = self.source.left.spans.iter().filter(|s| s.file == file && s.bytes.start <= byte && byte <= s.bytes.end);
        spans.min_by_key(|s| s.bytes.len()).filter(|s| s.part != Part::Rules)
    }

    /// Whether a part of the crate that does not read has a name.
    fn lost(&self, name: &str) -> bool {
        self.source.left.lost.values().any(|words| words.contains(name))
    }
}

/// The tokens of a text but its spaces and comments, with what is asked of them again and again found once: a stranger's text may be made so that each
/// of its tokens asks for the same far one.
struct Code<'a> {
    tokens: Vec<Lexed<'a>>,
    /// By the token of a bracket the one after its end, whatever closes it: the last where nothing does.
    after: Vec<usize>,
    /// By the token of a bracket that closes one, that one.
    opened: Vec<Option<usize>>,
    /// Where each word is.
    words: HashMap<&'a str, Vec<usize>>,
    /// What each token stands in, and the first after it that ends what has generic parameters: once asked for.
    places: OnceCell<Places>,
    generic_ends: OnceCell<Vec<usize>>,
}

/// How many brackets may be open around a name, and how many calls of macros in each other: people write a dozen.
const NESTED: usize = 128;

impl<'a> Code<'a> {
    fn read(text: &'a str) -> Code<'a> {
        let tokens: Vec<Lexed> = lex(text).into_iter().filter(|t| !matches!(t.kind, Lexeme::Space | Lexeme::Comment | Lexeme::Doc | Lexeme::InnerDoc)).collect();
        let (mut after, mut opened, mut words) = (vec![tokens.len(); tokens.len()], vec![None; tokens.len()], HashMap::<&str, Vec<usize>>::new());
        let mut open = Vec::new();
        for (i, t) in tokens.iter().enumerate() {
            if opens(t) {
                open.push(i);
            } else if closes(t) && let Some(o) = open.pop() {
                (after[o], opened[i]) = (i + 1, Some(o));
            } else if t.kind == Lexeme::Word {
                words.entry(t.text).or_default().push(i);
            }
        }
        Code { tokens, after, opened, words, places: OnceCell::new(), generic_ends: OnceCell::new() }
    }

    /// The text of the token so many places after another.
    fn text(&self, i: usize) -> &'a str {
        self.tokens.get(i).map_or("", |t| t.text)
    }

    /// Whether a word is among some tokens.
    fn has(&self, word: &str, within: &Range<usize>) -> bool {
        self.words.get(word).is_some_and(|at| at.get(at.partition_point(|i| *i < within.start)).is_some_and(|i| *i < within.end))
    }

    /// By each token the first from it on that `is`, or that closes the bracket around it, not looking into other brackets.
    fn next(&self, is: impl Fn(&Lexed) -> bool) -> Vec<usize> {
        let mut out = vec![self.tokens.len(); self.tokens.len() + 1];
        for (i, t) in self.tokens.iter().enumerate().rev() {
            out[i] = if is(t) || closes(t) { i } else if opens(t) { out[self.after[i]] } else { out[i + 1] };
        }
        out
    }

    /// The same, wherever it is.
    fn next_anywhere(&self, is: impl Fn(&Lexed) -> bool) -> Vec<usize> {
        let mut out = vec![self.tokens.len(); self.tokens.len() + 1];
        for (i, t) in self.tokens.iter().enumerate().rev() {
            out[i] = if is(t) { i } else { out[i + 1] };
        }
        out
    }

    /// By each token the first of its statement, or itself.
    fn statements(&self) -> Vec<usize> {
        let mut out: Vec<usize> = Vec::with_capacity(self.tokens.len());
        for i in 0..self.tokens.len() {
            out.push(if i == 0 || matches!(self.tokens[i - 1].text, ";" | "{" | "}") { i } else { out[i - 1] });
        }
        out
    }

    fn places(&self) -> &Places {
        self.places.get_or_init(|| places(self))
    }

    /// The macros that it calls; none when their calls nest too deep to be told.
    fn calls(&self) -> Option<Vec<Called>> {
        let (tokens, mut around) = (&self.tokens, Vec::new());
        let mut out = Vec::new();
        for (i, t) in tokens.iter().enumerate() {
            if t.text != "!" || i == 0 || !is_word(&tokens[i - 1]) || !tokens.get(i + 1).is_some_and(opens) {
                continue;
            }
            let mut from = i - 1;
            while from >= 2 && tokens[from - 1].text == "::" && is_word(&tokens[from - 2]) {
                from -= 2;
            }
            around.retain(|end| *end > i);
            around.push(self.after[i + 1]);
            if around.len() > NESTED {
                return None;
            }
            out.push(called(&tokens[from..self.after[i + 1]]));
        }
        Some(out)
    }
}

fn is_word(t: &Lexed) -> bool {
    !t.antt && t.kind == Lexeme::Word && (is_name(t) || matches!(t.text, "crate" | "self" | "super" | "Self"))
}

fn opens(t: &Lexed) -> bool {
    !t.antt && matches!(t.kind, Lexeme::Mark | Lexeme::OpenAntt) && matches!(t.text, "(" | "[" | "{")
}

fn closes(t: &Lexed) -> bool {
    !t.antt && matches!(t.kind, Lexeme::Mark | Lexeme::CloseAntt) && matches!(t.text, ")" | "]" | "}")
}

/// Something that a name leads to: by indices into its crate's modules, and into what the module has.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
enum Def {
    Module(usize),
    Item(usize, usize),
    Variant(usize, usize, usize),
    /// A member of an impl, or of a trait.
    OfImpl(usize, usize, usize),
    OfTrait(usize, usize, usize),
}

/// What a name leads to, in a [`World`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Led {
    /// The crate's index.
    pub known: usize,
    def: Def,
}

type Found = Finds<Led>;

/// What a name may stand for beside another of the same name.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
enum Space {
    Type,
    Value,
    Macro,
}

const SPACES: [Space; 3] = [Space::Type, Space::Value, Space::Macro];

/// What the library's crates are to one that uses them.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Library {
    pub core: usize,
    pub std: Option<usize>,
}

/// The crates that one uses, by the name it has for them; `None` for one whose source is not there.
pub type Uses = HashMap<String, Option<usize>>;

/// Crates that see each other.
pub struct World {
    crates: Vec<Rc<Known>>,
    uses: Vec<Uses>,
    libraries: Vec<Option<Library>>,
    found: RefCell<HashMap<Asked, Found>>,
}

/// How much work one question may take: Rattle's own library takes a few thousand.
const WORK: usize = 300_000;
/// How many names may each lead to the next.
const DEPTH: usize = 48;

/// A name asked of a module, and by which module's `use …::*`, if by one: it sees only some.
type Asked = (usize, usize, Space, String, Option<(usize, usize)>);

struct Question {
    /// What is being asked for it, each by how many were open before.
    open: HashMap<Asked, usize>,
    /// The first of those that was asked again before it had its answer, since this was last looked at.
    back: usize,
    work: Cell<usize>,
}

impl Question {
    fn new() -> Question {
        Question { open: HashMap::new(), back: usize::MAX, work: Cell::new(0) }
    }

    /// Asks something, and says whether what was found is without the answer to one of the first `open` questions: it waits for this.
    fn waits<T>(&mut self, open: usize, ask: impl FnOnce(&mut Question) -> T) -> (T, bool) {
        let before = std::mem::replace(&mut self.back, usize::MAX);
        let found = ask(self);
        let waits = self.back < open;
        self.back = self.back.min(before);
        (found, waits)
    }
}

/// The macros of the library whose arguments are code as it stands, and declare nothing.
pub(crate) const TAKES_CODE: [&str; 22] = [
    "assert", "assert_eq", "assert_ne", "dbg", "debug_assert", "debug_assert_eq", "debug_assert_ne", "eprint", "eprintln", "format", "format_args", "panic", "print", "println", "todo",
    "unimplemented", "unreachable", "vec", "write", "writeln", "join", "ready",
];

/// Types that no source declares.
const PRIMITIVES: [&str; 17] = ["bool", "char", "f32", "f64", "i8", "i16", "i32", "i64", "i128", "isize", "str", "u8", "u16", "u32", "u64", "u128", "usize"];

/// Where code stands: its crate, the tokens of the item it is in, and the blocks around it there.
struct Here<'a> {
    known: usize,
    span: &'a Span,
    code: Code<'a>,
    /// The blocks that are open, from the outermost.
    blocks: Vec<Block>,
}

/// What a block of code declares.
#[derive(Default)]
struct Block {
    uses: Vec<Use>,
    /// How many of those give each name.
    used: HashMap<String, usize>,
    items: HashSet<String>,
    /// The macros that it calls, each with the tokens of what it is given.
    calls: Vec<(Vec<String>, Range<usize>)>,
}

impl<'a> Here<'a> {
    /// The place of a token of a text, which is that of a span, and the brackets that are open there. Nothing where they nest too deep to be told.
    fn at(known: usize, span: &'a Span, text: &str, code: Code<'a>, i: usize) -> Option<(Here<'a>, Vec<usize>)> {
        let mut open: Vec<usize> = Vec::new();
        for (n, t) in code.tokens[..i].iter().enumerate() {
            if opens(t) {
                open.push(n);
            } else if closes(t) {
                open.pop();
            }
        }
        if open.len() > NESTED {
            return None;
        }
        // The blocks and, in a part that does not read, what else starts with a `{`.
        let ends = code.next_anywhere(|t| t.text == ";");
        let blocks = open.iter().filter(|b| code.tokens[**b].text == "{").map(|b| block(text, &code, *b, &ends)).collect();
        Some((Here { known, span, code, blocks }, open))
    }
}

impl World {
    /// Each crate with those that it uses, by the name it has for them, and what the library is to it.
    pub fn new(all: Vec<(Rc<Known>, Uses, Option<Library>)>) -> World {
        let mut w = World { crates: vec![], uses: vec![], libraries: vec![], found: RefCell::default() };
        for (known, uses, library) in all {
            w.crates.push(known);
            w.uses.push(uses);
            w.libraries.push(library);
        }
        w
    }

    pub fn known(&self, n: usize) -> &Known {
        &self.crates[n]
    }

    /// The crate by which another knows the library is the library's own.
    fn is_library(&self, k: usize) -> bool {
        self.libraries.iter().flatten().any(|l| l.core == k || l.std == Some(k)) || self.libraries[k].is_some_and(|l| l.std.is_none())
    }

    /// Whether a module sees a thing that another declares: surely, perhaps or not.
    fn sees(&self, (k, m): (usize, usize), seen: Seen, by: Option<(usize, usize)>) -> Option<bool> {
        let Some((bk, bm)) = by else { return Some(true) };
        let within = |top: usize| {
            let mut at = Some(bm);
            std::iter::from_fn(|| {
                let now = at?;
                at = self.crates[k].source.modules[now].parent;
                Some(now)
            })
            .any(|now| now == top)
        };
        match seen {
            Seen::Public => Some(true),
            _ if bk == k && within(m) => Some(true),
            Seen::Crate if bk == k => Some(true),
            Seen::Private | Seen::Crate => None,
            // `pub(super)` and its like, or hidden from the documentation.
            Seen::Restricted => Some(false),
        }
    }

    /// What a module has for a name, for itself or for the `use …::*` of `by`.
    fn in_module(&self, k: usize, m: usize, space: Space, name: &str, by: Option<(usize, usize)>, q: &mut Question) -> Found {
        let asked: Asked = (k, m, space, name.to_string(), by);
        if let Some(found) = self.found.borrow().get(&asked) {
            return found.clone();
        }
        q.work.set(q.work.get() + 1);
        let depth = q.open.len();
        if depth >= DEPTH || q.work.get() > WORK {
            return Finds::Unclear;
        }
        if let Some(at) = q.open.get(&asked) {
            q.back = q.back.min(*at);
            return Finds::Nothing;
        }
        q.open.insert(asked.clone(), depth);
        let (found, waits) = q.waits(depth, |q| self.look_in(k, m, space, name, by, q));
        q.open.remove(&asked);
        // Within a cycle an answer is not whole yet, nor is it once the work is over.
        if !waits && q.work.get() <= WORK {
            self.found.borrow_mut().insert(asked, found.clone());
        }
        found
    }

    fn look_in(&self, k: usize, m: usize, space: Space, name: &str, by: Option<(usize, usize)>, q: &mut Question) -> Found {
        let c = &self.crates[k].source;
        let (declared, names) = (&c.modules[m], &c.index.modules[m]);
        let none: Vec<usize> = Vec::new();
        let of = |all: &HashMap<String, Vec<usize>>| all.get(name).unwrap_or(&none).clone();
        let there = |seen: Seen, conditional: bool, def: Def| match self.sees((k, m), seen, by) {
            None => Finds::Nothing,
            Some(true) if !conditional => Finds::Sure(Led { known: k, def }),
            Some(_) => Finds::Maybe(Led { known: k, def }),
        };
        let mut named = Finds::Nothing;
        for i in of(&names.items) {
            let item = &declared.module.items[i];
            if is_in(item, space) {
                // A macro that is not exported is reached by its own name alone, and by no path.
                let conditional = !item.conditions.is_empty() || (space == Space::Macro && item.seen != Seen::Public && !self.is_library(k));
                named = beside(named, there(item.seen, conditional, Def::Item(m, i)));
            }
        }
        if space == Space::Type {
            for child in of(&names.children) {
                let module = &c.modules[child].module;
                named = beside(named, there(module.seen, !module.conditions.is_empty(), Def::Module(child)));
            }
        }
        for u in of(&names.uses) {
            let u = &declared.uses[u];
            let Some(sure) = self.sees((k, m), u.seen, by) else { continue };
            let found = self.imported(k, m, u, space, q);
            named = beside(named, if sure && !u.conditional { found } else { found.if_there() });
        }
        if matches!(named, Finds::Sure(_)) {
            return named;
        }
        let far = if self.may_write(k, m, space, name, q) { Finds::Unclear } else { self.by_globs((k, m), names.globs.iter().map(|u| &declared.uses[*u]), space, name, by, q) };
        nearer(named, far)
    }

    /// What the `use …::*` of a module bring for a name, to it or to `by`.
    fn by_globs<'a>(&self, (k, m): (usize, usize), globs: impl Iterator<Item = &'a Use>, space: Space, name: &str, by: Option<(usize, usize)>, q: &mut Question) -> Found {
        let mut out = Finds::Nothing;
        for u in globs {
            let Some(sure) = self.sees((k, m), u.seen, by) else { continue };
            let (from, waits) = q.waits(q.open.len(), |q| self.path(k, m, u.global, &u.path, Space::Type, q));
            let inside = match &from {
                Finds::Sure(to) | Finds::Maybe(to) => match to.def {
                    Def::Module(of) => self.in_module(to.known, of, space, name, Some((k, m)), q),
                    Def::Item(of, i) => self.variant(to.known, of, i, name),
                    _ => Finds::Unclear,
                },
                Finds::Nothing | Finds::Unclear => Finds::Nothing,
            };
            let found = brought(&from, waits, inside);
            out = beside(out, if sure && !u.conditional { found } else { found.if_there() });
        }
        out
    }

    /// What an import of the module leads to.
    fn imported(&self, k: usize, m: usize, u: &Use, space: Space, q: &mut Question) -> Found {
        let open = q.open.len();
        let (found, waits) = q.waits(open, |q| self.path(k, m, u.global, &u.path, space, q));
        let elsewhere = found == Finds::Nothing && !waits && SPACES.iter().filter(|s| **s != space).any(|s| {
            let (found, waits) = q.waits(open, |q| self.path(k, m, u.global, &u.path, *s, q));
            found != Finds::Nothing || waits
        });
        imported(found, elsewhere, waits)
    }

    /// Whether what is not read of a module may declare a name: a part that does not read, or a macro that it calls.
    fn may_write(&self, k: usize, m: usize, space: Space, name: &str, q: &mut Question) -> bool {
        let left = &self.crates[k].source.left;
        if left.lost.get(&m).is_some_and(|words| words.contains(name)) {
            return true;
        }
        let calls = left.calls.get(&m).map_or(&[][..], Vec::as_slice);
        self.any_writes(k, m, calls, space, name, q)
    }

    fn any_writes(&self, k: usize, m: usize, calls: &[Called], space: Space, name: &str, q: &mut Question) -> bool {
        // Macros are looked up to answer this, so a macro that writes macros is not followed.
        if space == Space::Macro {
            let c = &self.crates[k];
            if c.writes_macros {
                q.work.set(q.work.get() + (c.rules.len() + calls.len()) / 8);
            }
            return c.writes_macros && !calls.is_empty() && (c.rules.values().any(|r| r.words.contains(name)) || calls.iter().any(|c| c.words.contains(name)));
        }
        calls.iter().any(|c| self.writes(k, m, c, name, 0, q))
    }

    /// Whether a macro that is called in a module may declare a name.
    fn writes(&self, k: usize, m: usize, call: &Called, name: &str, depth: usize, q: &mut Question) -> bool {
        q.work.set(q.work.get() + 1);
        if depth > 8 || q.work.get() > WORK {
            return true;
        }
        let found = self.a_macro(k, m, &call.path, q);
        if self.is_librarys_code(k, m, &call.path, &found, q) {
            return false;
        }
        let Some(Led { known, def: Def::Item(of, i) }) = found.told() else { return true };
        let Some(rules) = self.crates[known].rules.get(&(of, i)) else { return true };
        if rules.may_declare(name, &call.words) {
            return true;
        }
        // The library's declare nothing but what they are given.
        let Some(calls) = rules.calls.as_ref().filter(|_| !self.is_library(known)) else { return !self.is_library(known) };
        calls.iter().any(|next| {
            // Of all that it is given, only these words matter.
            let given = |w: &&str| next.words.contains(*w) || call.words.contains(*w);
            let words = DECLARES.iter().copied().chain([name]).filter(|w| given(w)).map(str::to_string).collect();
            self.writes(known, of, &Called { path: next.path.clone(), words }, name, depth + 1, q)
        })
    }

    /// The macro that a path leads to in a module: one is seen in the modules inside its own too.
    fn a_macro(&self, k: usize, m: usize, path: &[String], q: &mut Question) -> Found {
        let [name] = path else { return self.path(k, m, false, path, Space::Macro, q) };
        nearer(self.around(k, m, name, q), nearer(self.in_module(k, m, Space::Macro, name, None, q), self.prelude(k, Space::Macro, name, q)))
    }

    /// The macro that the modules around one have by its rules.
    fn around(&self, k: usize, m: usize, name: &str, q: &mut Question) -> Found {
        let c = &self.crates[k].source;
        let (mut at, mut out) = (c.modules[m].parent, Finds::Nothing);
        while let Some(m) = at {
            q.work.set(q.work.get() + 1);
            for i in c.index.modules[m].items.get(name).into_iter().flatten().filter(|i| c.modules[m].module.items[**i].kind == Kind::Macro) {
                out = beside(out, Finds::Maybe(Led { known: k, def: Def::Item(m, *i) }));
            }
            at = c.modules[m].parent;
        }
        out
    }

    /// What another crate's name leads to.
    fn a_crate(&self, k: usize, name: &str) -> Found {
        match self.uses[k].get(name) {
            None => Finds::Nothing,
            Some(None) => Finds::Unclear,
            Some(Some(to)) => Finds::Sure(Led { known: *to, def: Def::Module(0) }),
        }
    }

    /// What the library's prelude has for a name.
    fn prelude(&self, k: usize, space: Space, name: &str, q: &mut Question) -> Found {
        let [unconfined, std, core] = self.preludes(k, space, name, q);
        nearer(unconfined, beside(core, std))
    }

    /// The same of each part: what only a crate that is not confined has, before the others, that of `std` and that of `core`.
    fn preludes(&self, k: usize, space: Space, name: &str, q: &mut Question) -> [Found; 3] {
        let Some(library) = self.libraries[k] else { return [Finds::Nothing, Finds::Nothing, Finds::Nothing] };
        let mut of = |known: usize, path: &[&str]| {
            let path: Vec<String> = ["crate"].iter().chain(path).map(|p| p.to_string()).collect();
            match self.path(known, 0, false, &path, Space::Type, q) {
                Finds::Sure(Led { known, def: Def::Module(m) }) => self.in_module(known, m, space, name, Some((k, 0)), q),
                _ => Finds::Unclear,
            }
        };
        let core = of(library.core, &["prelude"]);
        let Some(std) = library.std else { return [Finds::Nothing, Finds::Nothing, core] };
        [of(std, &["prelude", "unconfined"]).if_there(), of(std, &["prelude"]), core]
    }

    /// What a name without a path leads to in a module.
    fn in_scope(&self, k: usize, m: usize, space: Space, name: &str, q: &mut Question) -> Found {
        if space == Space::Macro {
            return self.a_macro(k, m, &[name.to_string()], q);
        }
        let near = self.in_module(k, m, space, name, None, q);
        if matches!(near, Finds::Sure(_)) {
            return near;
        }
        let of_crates = if space == Space::Type { self.a_crate(k, name) } else { Finds::Nothing };
        nearer(near, nearer(of_crates, self.prelude(k, space, name, q)))
    }

    /// What a path leads to in a module.
    fn path(&self, k: usize, m: usize, global: bool, path: &[String], space: Space, q: &mut Question) -> Found {
        self.path_by(k, m, global, path, space, q, |w, space, name, q| w.in_scope(k, m, space, name, q))
    }

    /// The same, where `first` says what its first name leads to.
    #[allow(clippy::too_many_arguments)]
    fn path_by(&self, k: usize, m: usize, global: bool, path: &[String], space: Space, q: &mut Question, first: impl FnOnce(&World, Space, &str, &mut Question) -> Found) -> Found {
        q.work.set(q.work.get() + path.len());
        let (mut at, mut rest) = (m, path);
        while let Some(word) = rest.first() {
            match word.as_str() {
                "crate" => at = 0,
                "self" => {}
                "super" => match self.crates[k].source.modules[at].parent {
                    Some(p) => at = p,
                    None => return Finds::Unclear,
                },
                _ => break,
            }
            rest = &rest[1..];
        }
        let walked = rest.len() < path.len();
        let module = Finds::Sure(Led { known: k, def: Def::Module(at) });
        let Some(name) = rest.first() else { return if space == Space::Type && walked { module } else { Finds::Nothing } };
        let of = |n: usize| if n + 1 == rest.len() { space } else { Space::Type };
        let mut found = match () {
            () if walked => self.step(module, of(0), name, None, q),
            () if global => self.a_crate(k, name),
            () => first(self, of(0), name, q),
        };
        for (n, name) in rest.iter().enumerate().skip(1) {
            found = self.step(found, of(n), name, None, q);
        }
        found
    }

    /// What a name after `::` leads to, for the module `by` alone where one is given.
    fn step(&self, from: Found, space: Space, name: &str, by: Option<(usize, usize)>, q: &mut Question) -> Found {
        let (to, sure) = match from {
            Finds::Sure(to) => (to, true),
            Finds::Maybe(to) => (to, false),
            other => return other,
        };
        let k = to.known;
        let found = match to.def {
            Def::Module(m) => self.in_module(k, m, space, name, by, q),
            Def::Item(m, i) => match self.crates[k].item(m, i).kind {
                Kind::Enum => nearer(self.variant(k, m, i, name), self.own_member(k, m, i, space, name, by, q)),
                Kind::Struct | Kind::Union => self.own_member(k, m, i, space, name, by, q),
                Kind::Trait => members(&self.crates[k].item(m, i).members, space, name, |_| Some(true), |n| Led { known: k, def: Def::OfTrait(m, i, n) }),
                // Another name of a type.
                Kind::Type => Finds::Unclear,
                _ => Finds::Nothing,
            },
            Def::Variant(..) | Def::OfImpl(..) | Def::OfTrait(..) => Finds::Nothing,
        };
        if sure { found } else { found.if_there() }
    }

    fn variant(&self, k: usize, m: usize, i: usize, name: &str) -> Found {
        let all = self.crates[k].item(m, i).variants.iter().enumerate().filter(|(_, v)| v.name == name);
        let found = all.fold(Finds::Nothing, |out, (n, v)| {
            let to = Led { known: k, def: Def::Variant(m, i, n) };
            beside(out, if v.conditions.is_empty() { Finds::Sure(to) } else { Finds::Maybe(to) })
        });
        if found == Finds::Nothing && self.crates[k].lost(name) { Finds::Unclear } else { found }
    }

    /// What a type has by a name itself, and by no trait.
    #[allow(clippy::too_many_arguments)]
    fn own_member(&self, k: usize, m: usize, i: usize, space: Space, name: &str, by: Option<(usize, usize)>, q: &mut Question) -> Found {
        let c = &self.crates[k];
        if c.lost(name) {
            return Finds::Unclear;
        }
        let of = Led { known: k, def: Def::Item(m, i) };
        let mut out = Finds::Nothing;
        let all = c.impls.get(&c.item(m, i).name).map_or(&[][..], Vec::as_slice);
        q.work.set(q.work.get() + all.len());
        for (at, n) in all.iter().copied() {
            let x = &c.source.modules[at].impls[n];
            q.work.set(q.work.get() + x.members.len() / 8);
            let found = members(&x.members, space, name, |member| self.sees((k, at), member.seen, by), |member| Led { known: k, def: Def::OfImpl(at, n, member) });
            if found == Finds::Nothing {
                continue;
            }
            match self.path(k, at, false, &x.of, Space::Type, q) {
                Finds::Sure(to) | Finds::Maybe(to) if to != of => {}
                Finds::Sure(_) if x.conditions.is_empty() => out = beside(out, found),
                Finds::Sure(_) | Finds::Maybe(_) => out = beside(out, found.if_there()),
                Finds::Nothing | Finds::Unclear => out = Finds::Unclear,
            }
        }
        out
    }
}

/// Whether an item is one of those that a name may stand for.
fn is_in(item: &Item, space: Space) -> bool {
    match item.kind {
        Kind::Macro => space == Space::Macro,
        // `struct Unit;` and `struct Pair(u8, u8);` are values too.
        Kind::Struct => space == Space::Type || (space == Space::Value && item.text.ends_with(';')),
        Kind::Enum | Kind::Union | Kind::Trait | Kind::Type => space == Space::Type,
        Kind::Function | Kind::Const | Kind::Static => space == Space::Value,
        Kind::Ghost => false,
    }
}

fn members(all: &[Member], space: Space, name: &str, sees: impl Fn(&Member) -> Option<bool>, led: impl Fn(usize) -> Led) -> Found {
    let is = |m: &Member| m.name == name && match m.kind {
        Kind::Function | Kind::Const => space == Space::Value,
        Kind::Type => space == Space::Type,
        _ => false,
    };
    let found = all.iter().enumerate().filter(|(_, m)| is(m));
    found.fold(Finds::Nothing, |out, (n, m)| beside(out, match sees(m) {
        None => Finds::Nothing,
        Some(true) if m.conditions.is_empty() => Finds::Sure(led(n)),
        Some(_) => Finds::Maybe(led(n)),
    }))
}

/// The token before another, or an empty one.
fn before<'a>(tokens: &[Lexed<'a>], i: usize, n: usize) -> &'a str {
    i.checked_sub(n).map_or("", |i| tokens[i].text)
}

/// The words of a path to the one at `i`, and whether it starts with `::`. `None` for one that starts with a type in `<…>`.
fn path_to(tokens: &[Lexed], i: usize) -> Option<(Vec<String>, bool)> {
    // From its last word back.
    let (mut path, mut at) = (vec![tokens[i].text.to_string()], i);
    while before(tokens, at, 1) == "::" {
        let mut j = at - 1;
        if matches!(before(tokens, j, 1), ">" | ">>") {
            // The arguments of a type, as in `Vec::<u8>::new`.
            let mut depth = 0i32;
            loop {
                j = j.checked_sub(1)?;
                match tokens[j].text {
                    ">" => depth += 1,
                    ">>" => depth += 2,
                    "<" => depth -= 1,
                    "<<" => depth -= 2,
                    ";" | "{" | "}" => return None,
                    _ => {}
                }
                if depth <= 0 {
                    break;
                }
            }
            if before(tokens, j, 1) != "::" {
                return None;
            }
            j -= 1;
        }
        match j.checked_sub(1).map(|n| &tokens[n]) {
            Some(t) if is_word(t) => {
                path.push(t.text.to_string());
                at = j - 1;
            }
            _ if j == at - 1 => return Some((reversed(path), true)),
            _ => return None,
        }
    }
    Some((reversed(path), false))
}

fn reversed(mut path: Vec<String>) -> Vec<String> {
    path.reverse();
    path
}

/// The path that the word at `i` ends in the `use` it is in, whether that starts with `::`, and where the `use` is.
fn import_to(tokens: &[Lexed], i: usize) -> Option<(Vec<String>, bool, usize)> {
    let mut from = i;
    while tokens[from].text != "use" {
        from = from.checked_sub(1)?;
        let t = &tokens[from];
        if t.antt || !(t.kind == Lexeme::Word || matches!(t.text, "::" | "{" | "}" | "," | "*")) {
            return None;
        }
    }
    let (mut path, mut open): (Vec<String>, Vec<Vec<String>>) = (vec![], vec![]);
    let mut n = from + 1;
    while n <= i {
        match tokens[n].text {
            "::" | "*" => {}
            "{" => open.push(path.clone()),
            "}" => path = open.pop()?,
            "," => path = open.last()?.clone(),
            // The name that it gets here is the item's too.
            "as" => n += 1,
            "self" if !path.is_empty() => {}
            word => path.push(word.to_string()),
        }
        n += 1;
    }
    (!path.is_empty()).then(|| (path, before(tokens, from + 2, 1) == "::", from))
}

/// By each token, what a function, a closure, a `let`, a loop or an arm has there.
struct Places {
    /// A pattern, which may name a value.
    patterns: Vec<bool>,
    /// The type of a function's or a closure's parameter, which names none.
    types: Vec<bool>,
}

/// Some ranges of tokens, which may lie in each other.
struct Ranges(Vec<i64>);

impl Ranges {
    fn add(&mut self, from: usize, to: usize) {
        if from < to {
            self.0[from] += 1;
            self.0[to] -= 1;
        }
    }

    /// By each token whether it is in one.
    fn covered(&self) -> Vec<bool> {
        let mut open = 0;
        self.0[..self.0.len() - 1].iter().map(|e| { open += e; open > 0 }).collect()
    }
}

fn places(code: &Code) -> Places {
    let tokens = &code.tokens;
    let (mut patterns, mut types) = (Ranges(vec![0; tokens.len() + 1]), Ranges(vec![0; tokens.len() + 1]));
    let ends_let = code.next(|t| matches!(t.text, "=" | ";" | ":"));
    let ends_for = code.next(|t| matches!(t.text, "in" | "{" | ";"));
    let ends_closure = code.next(|t| matches!(t.text, "|" | ";"));
    let ends_pattern = code.next(|t| matches!(t.text, ":" | ","));
    // The `(` after generic parameters, whose bounds may have a `(` too, as in `<F: Fn(u8)>`.
    let mut after_generics = vec![tokens.len(); tokens.len() + 1];
    for (i, t) in tokens.iter().enumerate().rev() {
        after_generics[i] = if matches!(t.text, "{" | ";") || (t.text == "(" && matches!(before(tokens, i, 1), ">" | ">>")) { i } else { after_generics[i + 1] };
    }
    // Parameters: each a pattern to its `:`, and then a type to the `,` that is in no `<…>`.
    let mut parameters = |from: usize, to: usize| {
        let mut i = from;
        while i < to {
            let colon = ends_pattern[i].min(to);
            patterns.add(i, colon);
            i = colon + 1;
            if code.text(colon) != ":" || colon == to {
                continue;
            }
            let mut angles = 0i32;
            while i < to && !closes(&tokens[i]) && (angles > 0 || tokens[i].text != ",") {
                angles += match tokens[i].text {
                    "<" => 1,
                    "<<" => 2,
                    ">" => -1,
                    ">>" => -2,
                    _ => 0,
                };
                i = if opens(&tokens[i]) { code.after[i].min(to) } else { i + 1 };
            }
            types.add(colon + 1, i);
            i += 1;
        }
    };
    // Where the pattern starts that would end before each token: after the arm before it.
    let mut arms: Vec<usize> = Vec::with_capacity(tokens.len());
    for i in 0..tokens.len() {
        let from = match i.checked_sub(1).map(|n| &tokens[n]) {
            None => i,
            Some(b) if opens(b) || b.text == "," => i,
            // A block that ends the arm before, and not a pattern's own braces.
            Some(b) if b.text == "}" && !matches!(tokens[i].text, "=>" | "|" | "if" | "@" | "," | ")" | "]") => i,
            Some(b) if closes(b) => code.opened[i - 1].map_or(0, |o| arms[o]),
            Some(_) => arms[i - 1],
        };
        arms.push(from);
    }
    for (i, t) in tokens.iter().enumerate().filter(|(_, t)| !t.antt) {
        match t.text {
            "|" if i == 0 || matches!(tokens[i - 1].text, "(" | "," | "=" | "{" | ";" | "}" | "=>" | "move" | "return" | "&&" | "||" | "[" | ":" | "else" | "in") => parameters(i + 1, ends_closure[i + 1]),
            // The type `fn(u8)` names no value.
            "fn" if tokens.get(i + 1).is_some_and(is_name) => {
                let open = if code.text(i + 2) == "<" { after_generics[i + 2] } else { i + 2 };
                if code.text(open) == "(" {
                    parameters(open + 1, code.after[open]);
                }
            }
            _ => {}
        }
    }
    for (i, t) in tokens.iter().enumerate().filter(|(_, t)| !t.antt) {
        match t.text {
            "let" => patterns.add(i + 1, ends_let[i + 1]),
            // A loop's, and not that of `impl Trait for Type` or `for<'a>`.
            "for" if code.text(ends_for[i + 1]) == "in" || !(code.text(i + 1) == "<" || i.checked_sub(1).is_some_and(|n| is_name(&tokens[n]) || matches!(tokens[n].text, ">" | ">>" | ")"))) => patterns.add(i + 1, ends_for[i + 1]),
            "=>" => patterns.add(arms[i], i),
            _ => {}
        }
    }
    Places { patterns: patterns.covered(), types: types.covered() }
}

/// Whether a piece of code may give a name to a value of its own: a parameter, or what a pattern takes apart.
fn binds(code: &Code, name: &str) -> bool {
    let tokens = &code.tokens;
    let Some(all) = code.words.get(name) else { return false };
    let mut all = all.iter().copied().filter(|i| !tokens[*i].antt).peekable();
    if all.peek().is_none() {
        return false;
    }
    let patterns = &code.places().patterns;
    all.any(|i| {
        let (next, last) = (code.text(i + 1), before(tokens, i, 1));
        // The `mut` of `&mut T` and `*mut T` names nothing: in a pattern the place says that.
        let of_pointer = last == "mut" && (matches!(before(tokens, i, 2), "&" | "&&" | "*") || i.checked_sub(2).is_some_and(|n| tokens[n].kind == Lexeme::Lifetime));
        matches!(next, ":" | "@") || (matches!(last, "let" | "mut" | "ref") && !of_pointer) || (patterns[i] && last != "::" && !matches!(next, "(" | "{" | "::" | "!"))
    })
}

/// Whether a piece of code has a generic parameter of a name, beside those of its own item.
fn has_generic(code: &Code, name: &str) -> bool {
    let tokens = &code.tokens;
    let starts = |i: usize| tokens[i].text == "<" && (matches!(before(tokens, i, 1), "impl" | "for") || matches!(before(tokens, i, 2), "fn" | "struct" | "enum" | "trait" | "type" | "union"));
    if !code.words.contains_key(name) {
        return false;
    }
    let ends = code.generic_ends.get_or_init(|| code.next_anywhere(|t| matches!(t.text, "{" | "(" | ";")));
    (0..tokens.len()).any(|i| starts(i) && code.has(name, &(i..ends[i])))
}

/// What the block whose `{` is at `open` declares, as far as its statements say. `ends` has the `;` after each token.
fn block(text: &str, code: &Code, open: usize, ends: &[usize]) -> Block {
    let tokens = &code.tokens;
    let mut out = Block::default();
    let mut i = open + 1;
    let (mut starts, mut conditional) = (true, false);
    while i < tokens.len() && !closes(&tokens[i]) {
        let t = &tokens[i];
        if starts && t.text == "#" && code.text(i + 1) == "[" {
            conditional |= code.text(i + 2) == "cfg";
            i = code.after[i + 1];
            continue;
        }
        if starts && !t.antt && t.kind == Lexeme::Word {
            // The words before an item's own.
            let mut at = i;
            while matches!(code.text(at), "pub" | "unsafe" | "async" | "final" | "extern") || (code.text(at) == "const" && matches!(code.text(at + 1), "fn" | "unsafe" | "async")) {
                at += 1;
                if code.text(at) == "(" {
                    at = code.after[at];
                } else if tokens.get(at).is_some_and(|t| t.kind == Lexeme::Quoted) {
                    at += 1;
                }
            }
            match code.text(at) {
                "use" => {
                    let end = (ends[at] + 1).min(tokens.len());
                    match imports_of(text, &tokens[at..end], conditional) {
                        Some(found) => out.uses.extend(found),
                        None => out.items.extend(tokens[at..end].iter().filter(|t| t.kind == Lexeme::Word).map(|t| t.text.to_string())),
                    }
                    (i, starts, conditional) = (end, true, false);
                    continue;
                }
                "fn" | "struct" | "enum" | "union" | "trait" | "type" | "mod" => drop(out.items.insert(code.text(at + 1).to_string())),
                "const" | "static" => drop(out.items.insert(code.text(if code.text(at + 1) == "mut" { at + 2 } else { at + 1 }).to_string())),
                "macro_rules" => drop(out.items.insert(code.text(at + 2).to_string())),
                _ => {
                    let mut end = i;
                    while code.text(end + 1) == "::" && tokens.get(end + 2).is_some_and(is_word) {
                        end += 2;
                    }
                    if is_word(t) && code.text(end + 1) == "!" && tokens.get(end + 2).is_some_and(opens) {
                        out.calls.push((tokens[i..=end].iter().step_by(2).map(|t| t.text.to_string()).collect(), end + 2..code.after[end + 2]));
                    }
                }
            }
        }
        starts = matches!(t.text, ";" | "{") && !t.antt;
        conditional = false;
        i = if opens(t) { code.after[i] } else { i + 1 };
    }
    for u in &out.uses {
        *out.used.entry(u.name.clone()).or_default() += 1;
    }
    out
}

impl World {
    /// What a name leads to in code: from the blocks around it out.
    fn in_code(&self, here: &Here, space: Space, name: &str, q: &mut Question) -> Found {
        let (k, m) = (here.known, here.span.module);
        let mut found = self.in_scope(k, m, space, name, q);
        for b in &here.blocks {
            let mut named = if b.items.contains(name) { Finds::Unclear } else { Finds::Nothing };
            for u in b.uses.iter().filter(|u| u.name == name) {
                let to = if u.path.len() == 1 && u.path[0] == name { self.path(k, m, u.global, &u.path, space, q) } else { self.imported_in(here, u, space, q) };
                named = beside(named, if u.conditional { to.if_there() } else { to });
            }
            let globs = b.uses.iter().filter(|u| u.name == "*");
            q.work.set(q.work.get() + b.calls.len() + b.uses.len());
            let calls: Vec<Called> = b.calls.iter().map(|(path, given)| {
                let words = DECLARES.iter().copied().chain([name]).filter(|w| here.code.has(w, given)).map(str::to_string).collect();
                Called { path: path.clone(), words }
            }).collect();
            let own_macro = calls.iter().any(|c| here.blocks.iter().any(|b| c.path.first().is_some_and(|p| b.items.contains(p))));
            let far = if own_macro || self.any_writes(k, m, &calls, space, name, q) { Finds::Unclear } else { self.by_globs((k, m), globs, space, name, None, q) };
            found = nearer(nearer(named, far), found);
        }
        found
    }

    /// What an import inside a function leads to. One whose first name the function declares itself is not followed.
    fn imported_in(&self, here: &Here, u: &Use, space: Space, q: &mut Question) -> Found {
        let first = u.path.first().map_or("", String::as_str);
        let own = !u.global && here.blocks.iter().any(|b| b.items.contains(first) || b.used.get(first).is_some_and(|n| *n > usize::from(u.name == first)));
        if own { Finds::Unclear } else { self.imported(here.known, here.span.module, u, space, q) }
    }

    /// What the name at a byte of a crate's file leads to, when the source settles it.
    pub fn at(&self, k: usize, file: &str, byte: usize) -> Option<Led> {
        let known = &self.crates[k];
        if let Some(def) = known.declared_at(file, byte) {
            return Some(Led { known: k, def });
        }
        let span = known.span_at(file, byte)?;
        let whole = known.files.get(file)?;
        let text = whole.get(span.bytes.clone())?;
        // AnTT is told by what comes before it, which the span starts early enough for.
        let code = Code::read(text);
        let tokens = &code.tokens;
        let byte = byte - span.bytes.start;
        let touches = |t: &&Lexed| !t.antt && is_word(t) && t.at <= byte && byte <= t.at + t.text.len();
        let i = tokens.iter().position(|t| touches(&t))?;
        let mut q = Question::new();
        let (here, open) = Here::at(k, span, text, code, i)?;
        self.told_at(&here, i, &open, &mut q).filter(|_| q.work.get() <= WORK)
    }

    /// Whether what is in these brackets is read as code: it is in no attribute, no other macro's arguments and no impl inside a function.
    fn is_code(&self, here: &Here, open: &[usize], q: &mut Question) -> bool {
        let tokens = &here.code.tokens[..];
        let statements = here.code.statements();
        for b in open {
            match before(tokens, *b, 1) {
                // An attribute.
                "#" => return false,
                "!" if tokens[*b].text == "[" && before(tokens, *b, 2) == "#" => return false,
                "!" => {
                    let path = b.checked_sub(2).filter(|n| is_word(&tokens[*n])).and_then(|n| path_to(tokens, n));
                    if !path.is_some_and(|(path, _)| self.takes_code(here, &path, q)) {
                        return false;
                    }
                }
                name if before(tokens, *b, 2) == "!" && !name.is_empty() && before(tokens, *b, 3) == "macro_rules" => return false,
                _ => {}
            }
            // An impl or a trait inside a function has a `Self` and generics of its own.
            let statement = tokens[statements[*b]].text;
            if matches!(statement, "impl" | "trait") {
                return false;
            }
        }
        true
    }

    fn told_at(&self, here: &Here, i: usize, open: &[usize], q: &mut Question) -> Option<Led> {
        let (k, m, tokens) = (here.known, here.span.module, &here.code.tokens[..]);
        let next = |n: usize| tokens.get(i + n).map_or("", |t| t.text);
        let one = |found: Vec<Found>| found.into_iter().fold(Finds::Nothing, beside).told();
        if let Some((path, global, from)) = import_to(tokens, i) {
            if from > 0 && here.span.part == Part::Lost && !matches!(before(tokens, from, 1), "pub" | ")" | "]" | ";" | "{" | "}") {
                return None;
            }
            let u = Use { global, name: String::new(), path, docs: String::new(), place: crate::Place { file: String::new(), line: 0 }, seen: Seen::Private, conditional: false };
            let spaces = if next(1) == "::" { &SPACES[..1] } else { &SPACES[..] };
            return one(spaces.iter().map(|s| if here.blocks.is_empty() { self.path(k, m, u.global, &u.path, *s, q) } else { self.imported_in_place(here, &u, *s, q) }).collect());
        }
        // Of a part that does not read, only code is taken for code.
        if here.span.part == Part::Lost {
            let first = tokens.iter().scan(false, |skip, t| Some((std::mem::replace(skip, t.text == "#"), t))).find(|(_, t)| matches!(t.text, "fn" | "impl" | "trait" | "struct" | "enum" | "mod" | "use" | "macro_rules" | "type" | "union" | "ghost"));
            if first.is_none_or(|(_, t)| t.text != "fn") {
                return None;
            }
        }
        if !self.is_code(here, open, q) {
            return None;
        }
        let name = tokens[i].text;
        let last = next(1) != "::" || next(2) == "<";
        match before(tokens, i, 1) {
            // A method, a field, or what is being declared.
            "." | "$" | "fn" | "struct" | "enum" | "union" | "trait" | "type" | "static" | "mod" | "ghost" | "const" | "macro_rules" => return None,
            "!" if before(tokens, i, 2) == "macro_rules" => return None,
            "crate" if before(tokens, i, 2) == "extern" => return self.a_crate(k, name).told(),
            _ => {}
        }
        let (path, global) = path_to(tokens, i)?;
        let single = path.len() == 1 && !global;
        // A field, a parameter or an associated type.
        if single && (next(1) == ":" || (next(1) == "=" && matches!(before(tokens, i, 1), "<" | ","))) {
            return None;
        }
        let spaces: &[Space] = match next(1) {
            "::" if !last => &[Space::Type],
            "!" if matches!(next(2), "(" | "[" | "{") => &[Space::Macro],
            "(" => &[Space::Value],
            _ => &[Space::Type, Space::Value],
        };
        let first = path[0].as_str();
        if !global && (here.span.generics.has(first) || has_generic(&here.code, first)) {
            return None;
        }
        if single && last && PRIMITIVES.contains(&name) {
            return None;
        }
        let found = spaces.iter().map(|space| {
            let found = if first == "Self" { self.of_self(here, &path[1..], *space, q) } else { self.path_by(k, m, global, &path, *space, q, |w, s, name, q| w.in_code(here, s, name, q)) };
            match &found {
                // A module is neither a type nor a value.
                Finds::Sure(l) | Finds::Maybe(l) if last && matches!(l.def, Def::Module(_)) => Finds::Nothing,
                // Only a function gives way to a local of its name.
                Finds::Sure(l) if self.is_no_function(*l) => found,
                _ if single && *space == Space::Value && binds(&here.code, name) => Finds::Unclear,
                _ => found,
            }
        });
        one(found.collect())
    }

    /// What the path of a `use` that stands in a block leads to.
    fn imported_in_place(&self, here: &Here, u: &Use, space: Space, q: &mut Question) -> Found {
        let first = u.path.first().map_or("", String::as_str);
        if !u.global && here.blocks.iter().any(|b| b.items.contains(first)) { Finds::Unclear } else { self.path(here.known, here.span.module, u.global, &u.path, space, q) }
    }

    fn is_no_function(&self, l: Led) -> bool {
        match l.def {
            Def::Item(m, i) => self.crates[l.known].item(m, i).kind != Kind::Function,
            Def::Variant(..) => true,
            _ => false,
        }
    }

    /// What `Self`, and a path from it, leads to: the type that the impl is for.
    fn of_self(&self, here: &Here, rest: &[String], space: Space, q: &mut Question) -> Found {
        let (k, m) = (here.known, here.span.module);
        let Some(of) = here.span.of.and_then(|n| self.crates[k].source.modules[m].impls.get(n)).map(|x| &x.of).filter(|of| !of.is_empty()) else { return Finds::Unclear };
        if rest.is_empty() && space != Space::Type {
            return Finds::Nothing;
        }
        let found = self.path(k, m, false, of, Space::Type, q);
        rest.iter().enumerate().fold(found, |found, (n, name)| self.step(found, if n + 1 == rest.len() { space } else { Space::Type }, name, None, q))
    }

    /// Whether a macro that is called in code is one of the library's whose arguments are code as it stands.
    fn takes_code(&self, here: &Here, path: &[String], q: &mut Question) -> bool {
        let (k, m) = (here.known, here.span.module);
        let found = self.path_by(k, m, false, path, Space::Macro, q, |w, s, name, q| w.in_code(here, s, name, q));
        let own = here.blocks.iter().any(|b| !b.uses.is_empty() || path.first().is_some_and(|p| b.items.contains(p)));
        (found != Finds::Unclear || !own) && self.is_librarys_code(k, m, path, &found, q)
    }

    /// Whether a path in a module that leads to `found` is one of those macros. The library has two of some, one for a crate that is confined: then it is
    /// enough that no other comes before them.
    fn is_librarys_code(&self, k: usize, m: usize, path: &[String], found: &Found, q: &mut Question) -> bool {
        let Some(name) = path.last().filter(|n| TAKES_CODE.contains(&n.as_str())) else { return false };
        match found {
            Finds::Sure(l) | Finds::Maybe(l) => self.is_library(l.known),
            Finds::Nothing => false,
            Finds::Unclear => path.len() == 1 && nearer(self.around(k, m, name, q), self.in_module(k, m, Space::Macro, name, None, q)) == Finds::Nothing,
        }
    }
}

/// What a name leads to, for a person.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Named {
    /// Its path, from its crate's name.
    pub path: Vec<String>,
    /// Its declaration as it is written, with its contract.
    pub text: Text,
    /// The header of the impl that it is in.
    pub header: Option<String>,
    pub conditions: Vec<String>,
    /// A function that has to be proved to end without a panic.
    pub total: bool,
    pub docs: String,
    pub file: String,
    /// The line that its declaration starts on, from 1.
    pub line: usize,
    /// Where its name is in the file, in bytes. A module's is the start of its file.
    pub at: Range<usize>,
}

/// A declaration's text.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Text {
    pub whole: String,
    /// What its users see of it, where that is less.
    pub open: Option<String>,
}

impl World {
    /// Describes what a name leads to.
    pub fn named(&self, led: Led) -> Named {
        let known = &self.crates[led.known];
        let modules = &known.source.modules;
        let at = |at: usize, name: &str| at..at + name.len();
        let within = |m: usize, names: &[&str]| modules[m].module.path.iter().map(String::as_str).chain(names.iter().copied()).map(str::to_string).collect();
        let member = |m: usize, of: &str, header: Option<String>, conditions: &[String], x: &Member| Named {
            path: within(m, &[of, &x.name]),
            text: Text { whole: x.text.clone(), open: None },
            header,
            conditions: conditions.iter().chain(&x.conditions).cloned().collect(),
            total: x.total,
            docs: x.docs.clone(),
            file: x.place.file.clone(),
            line: x.place.line,
            at: at(x.at, &x.name),
        };
        match led.def {
            Def::Module(m) => {
                let module = &modules[m].module;
                let name = module.path.last().map_or("", String::as_str);
                // One in braces is where its name is, and another is its file.
                let inline = module.named.as_ref().filter(|(file, _)| *file == module.place.file);
                Named {
                    path: module.path.clone(),
                    text: Text { whole: format!("{} {name}", if m == 0 { "crate" } else { "mod" }), open: None },
                    header: None,
                    conditions: module.conditions.clone(),
                    total: false,
                    docs: module.docs.clone(),
                    file: module.place.file.clone(),
                    line: module.place.line,
                    at: inline.map_or(0..0, |(_, n)| at(*n, name)),
                }
            }
            Def::Item(m, i) => {
                let item = known.item(m, i);
                Named {
                    path: within(m, &[&item.name]),
                    text: Text { whole: item.text.clone(), open: item.open_text.clone() },
                    header: None,
                    conditions: item.conditions.clone(),
                    total: item.total,
                    docs: item.docs.clone(),
                    file: item.place.file.clone(),
                    line: item.place.line,
                    at: at(item.at, &item.name),
                }
            }
            Def::Variant(m, i, n) => {
                let (item, v) = (known.item(m, i), &known.item(m, i).variants[n]);
                Named {
                    path: within(m, &[&item.name, &v.name]),
                    text: Text { whole: v.text.clone(), open: None },
                    header: Some(format!("enum {}", item.name)),
                    conditions: v.conditions.clone(),
                    total: false,
                    docs: v.docs.clone(),
                    file: v.place.file.clone(),
                    line: v.place.line,
                    at: at(v.at, &v.name),
                }
            }
            Def::OfImpl(m, i, n) => {
                let x = &modules[m].impls[i];
                member(m, x.of.last().map_or("", String::as_str), Some(x.header.clone()), &x.conditions, &x.members[n])
            }
            Def::OfTrait(m, i, n) => {
                let item = known.item(m, i);
                member(m, &item.name, Some(item.text.clone()), &item.conditions, &item.members[n])
            }
        }
    }

    /// The item that has this path in the compiler, from its crate's name on: a method is in `impl` and the words of its impl's header. Nothing
    /// where the source alone does not settle which one that is.
    pub fn by_path(&self, k: usize, path: &[String]) -> Option<Led> {
        let modules = &self.crates[k].source.modules;
        let led = |def| Some(Led { known: k, def });
        // The longest path of a module that it starts with, with the names that are left.
        let (m, rest) = modules.iter().enumerate().filter_map(|(m, d)| Some((m, path.strip_prefix(&d.module.path[1..])?))).min_by_key(|(_, rest)| rest.len())?;
        if modules.iter().filter(|d| d.module.path == modules[m].module.path).count() > 1 {
            return None;
        }
        let one = |mut found: Vec<usize>| if found.len() == 1 { found.pop() } else { None };
        let named = |name: &str| one(modules[m].module.items.iter().enumerate().filter(|(_, i)| i.name == name && i.kind != Kind::Macro).map(|(n, _)| n).collect());
        let member = |all: &[Member], name: &str| one(all.iter().enumerate().filter(|(_, x)| x.name == name && matches!(x.kind, Kind::Function | Kind::Const)).map(|(n, _)| n).collect());
        match rest {
            [] => led(Def::Module(m)),
            [name] => led(Def::Item(m, named(name)?)),
            [of, name] => {
                if let Some(i) = named(of).filter(|i| modules[m].module.items[*i].kind == Kind::Trait) {
                    return led(Def::OfTrait(m, i, member(&modules[m].module.items[i].members, name)?));
                }
                // The compiler numbers impls that share a name, in an order that conditions change; and a level is no part of one.
                let (base, nth) = of.rsplit_once('-').and_then(|(b, n)| Some((b, n.parse::<usize>().ok().filter(|n| *n > 1)?))).unwrap_or((of, 1));
                let find = |name: &str, nth: usize| {
                    let same: Vec<usize> = modules[m].impls.iter().enumerate().filter(|(_, x)| x.name == name).map(|(n, _)| n).collect();
                    let settled = same.iter().all(|i| (same.len() == 1 || modules[m].impls[*i].conditions.is_empty()) && !modules[m].impls[*i].header.contains("level "));
                    same.get(nth - 1).copied().filter(|_| settled)
                };
                // A number may also be a word of the header, as in `impl-Of-4`.
                let i = match (find(of, 1), (nth > 1).then(|| find(base, nth)).flatten()) {
                    (Some(i), None) | (None, Some(i)) => i,
                    _ => return None,
                };
                led(Def::OfImpl(m, i, member(&modules[m].impls[i].members, name)?))
            }
            _ => None,
        }
    }

    /// A variant of an enum.
    pub fn variant_of(&self, of: Led, name: &str) -> Option<Led> {
        let Def::Item(m, i) = of.def else { return None };
        let n = self.crates[of.known].item(m, i).variants.iter().position(|v| v.name == name)?;
        Some(Led { known: of.known, def: Def::Variant(m, i, n) })
    }

    /// Where a field of a struct or a variant has its name in its file, in bytes, if it has one there.
    pub fn field(&self, of: Led, name: &str) -> Option<Range<usize>> {
        let known = &self.crates[of.known];
        let (item, at) = match of.def {
            Def::Item(m, i) => (known.item(m, i), known.item(m, i).at),
            Def::Variant(m, i, n) => (known.item(m, i), known.item(m, i).variants[n].at),
            _ => return None,
        };
        let text = known.file(&item.place.file)?;
        // From its own name to the end of the item's last line.
        let end = text.split_inclusive('\n').take(item.lines.last).map(str::len).sum::<usize>();
        let code = Code::read(text.get(at..end)?);
        let open = code.tokens.iter().position(|t| matches!(t.text, "{" | "(" | ";" | ","))?;
        if code.text(open) != "{" {
            return None;
        }
        let mut i = open + 1;
        while i + 1 < code.after[open] {
            if code.tokens[i].text == name && !code.tokens[i].antt && code.text(i + 1) == ":" && matches!(code.text(i - 1), "{" | "," | "pub" | "pin" | ")" | "]") {
                let from = at + code.tokens[i].at;
                return Some(from..from + name.len());
            }
            i = if opens(&code.tokens[i]) { code.after[i] } else { i + 1 };
        }
        None
    }

    /// Whether an item is a macro or a trait, which are shown without what is in them.
    pub fn is_shown_closed(&self, led: Led) -> bool {
        matches!(led.def, Def::Item(m, i) if matches!(self.crates[led.known].item(m, i).kind, Kind::Macro | Kind::Trait))
    }
}

impl Known {
    /// What a name that is declared at a byte of a file is the name of.
    fn declared_at(&self, file: &str, byte: usize) -> Option<Def> {
        let holds = |at: usize, name: &str| (at..=at + name.len()).contains(&byte);
        for (m, declared) in self.source.modules.iter().enumerate() {
            let module = &declared.module;
            if module.named.as_ref().is_some_and(|(f, at)| f == file && holds(*at, module.path.last().map_or("", String::as_str))) {
                return Some(Def::Module(m));
            }
            for (i, item) in module.items.iter().enumerate().filter(|(_, i)| i.place.file == file) {
                if holds(item.at, &item.name) {
                    return Some(Def::Item(m, i));
                }
                if let Some(n) = item.variants.iter().position(|v| holds(v.at, &v.name)) {
                    return Some(Def::Variant(m, i, n));
                }
                if let Some(n) = item.members.iter().position(|x| x.kind != Kind::Macro && holds(x.at, &x.name)) {
                    return Some(Def::OfTrait(m, i, n));
                }
            }
            for (i, x) in declared.impls.iter().enumerate().filter(|(_, x)| x.place.file == file) {
                if let Some(n) = x.members.iter().position(|x| x.kind != Kind::Macro && holds(x.at, &x.name)) {
                    return Some(Def::OfImpl(m, i, n));
                }
            }
        }
        None
    }
}
