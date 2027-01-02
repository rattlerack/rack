//! What a crate's source says is proved of it, for whoever puts that in words: its functions with their marks and whether each has a contract
//! on its result, and whatever the source alone does not settle. All of it is a claim of the source: it holds once the compiler has checked it.

use std::collections::{BTreeMap, BTreeSet};

use crate::items::{Crate, Declaration, Item, Kind, Member, Place, Seen, Source, Unread, read_crate};
use crate::lex::{Lexed, Lexeme, lex, lex_antt};
use crate::parse::Impled;

/// A function of a crate, outside its tests.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HeldFunction {
    /// The path that the crate's users have for it, such as `Jar::load` or `<Date as Display>::fmt`; of one that they do not see, its path in
    /// the crate.
    pub name: String,
    /// Its name alone.
    pub own_name: String,
    /// The trait that it is of, in an impl of one.
    pub of_trait: Option<String>,
    pub public: bool,
    /// Proved to end and never to panic.
    pub total: bool,
    /// Proved never to panic, though it may not end.
    pub never_panics: bool,
    /// It has a contract of its own on its result, or on what it changes: an `ensures`, or what its impl's ghosts make its trait's contract say.
    /// What writes a value as text is left out of the latter: such a ghost says of the text what a reader sees.
    pub ensures: bool,
    /// Its only clauses on its result say that a loop over it ends.
    pub only_ends: bool,
    /// It asks something of its callers: a `requires`.
    pub requires: bool,
    /// It runs code that its caller chooses, through a trait's bound, a `dyn` or a function pointer. Its mark assumes the same of that code.
    pub takes_code: bool,
    pub place: Place,
}

/// What the source alone does not settle.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Unsettled {
    pub place: Place,
    pub why: String,
}

/// What a crate's source says is proved of it.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Held {
    /// By file and line.
    pub functions: Vec<HeldFunction>,
    /// The types whose derived functions are not proved to end and never to panic.
    pub partial_types: Vec<(String, Place)>,
    /// The crate's own mark has all its functions, those of `partial_types` too, proved never to panic.
    pub never_panics: bool,
    /// The types that keep a promise, in a ghost field, by the path that users have for each, or its path in the crate.
    pub promises: Vec<(String, Place)>,
    /// Where the word `unsafe` stands in its code.
    pub unsafe_code: Vec<Place>,
    /// Where its code lets a function do any input and output: the word `unconfined`, and `dialect` or a file in Rust's dialect, which can let every
    /// function. Without any of these, and with nothing unsettled, a function does none of its own.
    pub unconfined: Vec<Place>,
    /// A type derives a method, or an impl of a trait may inherit one. Such a method may do what the code of another crate that it names may do, with no
    /// word of it here.
    pub takes_methods: bool,
    pub unsettled: Vec<Unsettled>,
}

fn code(text: &str) -> Vec<Lexed<'_>> {
    lex(text).into_iter().filter(|t| !matches!(t.kind, Lexeme::Space | Lexeme::Comment | Lexeme::Doc | Lexeme::InnerDoc)).collect()
}

fn word(t: &Lexed, text: &str) -> bool {
    t.kind == Lexeme::Word && !t.antt && t.text == text
}

/// Whether what starts with `<` at `from` gives a type parameter a bound that is more than a lifetime.
fn bounds(tokens: &[Lexed], from: usize) -> bool {
    let (mut depth, mut constant) = (0i32, false);
    for (i, t) in tokens.iter().enumerate().skip(from) {
        match t.text {
            "<" => depth += 1,
            "<<" => depth += 2,
            ">" => depth -= 1,
            ">>" => depth -= 2,
            "," if depth == 1 => constant = false,
            "const" if depth == 1 => constant = true,
            ":" if depth == 1 && !constant && tokens.get(i + 1).is_some_and(|n| n.kind != Lexeme::Lifetime) => return true,
            _ => {}
        }
        if depth <= 0 {
            return false;
        }
    }
    false
}

/// Whether a header, of a function or an impl, lets its user choose code that runs: `after` is the word that its generics follow.
fn takes_code(header: &str, after: &str) -> bool {
    let tokens = code(header);
    let start = tokens.iter().position(|t| word(t, after)).map_or(0, |i| i + 1);
    let generics = start + usize::from(after == "fn");
    let bounded = tokens.get(generics).is_some_and(|t| matches!(t.text, "<" | "<<")) && bounds(&tokens, generics);
    bounded || tokens[start..].iter().enumerate().any(|(i, t)| ["impl", "dyn", "where"].iter().any(|w| word(t, w)) || (word(t, "fn") && tokens.get(start + i + 1).is_some_and(|n| n.text == "(")))
}

/// Why a function's declaration says more than its marks and clauses tell here.
fn beyond(text: &str) -> Option<&'static str> {
    let tokens = code(text);
    if tokens.iter().any(|t| word(t, "async")) {
        return Some("an async function: its marks speak of each poll, and not of the whole");
    }
    if tokens.iter().any(|t| word(t, "asm")) {
        return Some("a function in assembly");
    }
    for w in tokens.windows(2) {
        if word(&w[0], "spec") && w[1].kind == Lexeme::OpenAntt {
            return Some("a `spec`, which may say anything of the function");
        }
        if ["requires", "ensures", "always"].iter().any(|c| word(&w[0], c)) && word(&w[1], "io") {
            return Some("a contract on input and output");
        }
    }
    None
}

/// Whether the compiler proves what a type derives of a trait to end and never to panic, with no mark on the type or the crate: a drop, a clone and a
/// `Debug`, if the type's fields allow it. `Copy` and `Eq` have no function. A comparison, a hash and all else take a mark, however plain the fields.
fn needs_no_mark(derived: &str) -> bool {
    let name = match derived.split("::").collect::<Vec<_>>()[..] {
        [name] => name,
        ["std" | "core", .., name] => name,
        _ => return false,
    };
    matches!(name, "Clone" | "Copy" | "Debug" | "Drop" | "Eq")
}

/// The words that a type's text may have, in a crate without a mark of its own, for its drop, clone and `Debug` to be sure to end: none of them leads
/// back to the type, or to code of another crate.
const PLAIN: [&str; 24] =
    ["Box", "Option", "Result", "String", "Vec", "bool", "char", "i128", "i16", "i32", "i64", "i8", "isize", "str", "u128", "u16", "u32", "u64", "u8", "usize", "mut", "pub", "crate", "super"];

/// Whether a type's fields are all of such types, or of those of the crate's own that `settled` has.
fn is_plain(item: &Item, settled: &BTreeSet<&str>) -> bool {
    let tokens = code(&item.text);
    // Before the type's own word may stand who sees it, `pub(crate)`.
    let Some(start) = tokens.iter().position(|t| ["struct", "enum", "union"].iter().any(|w| word(t, w))) else { return false };
    let Some(open) = tokens[start..].iter().position(|t| matches!(t.text, "{" | "(" | ";")).map(|n| start + n) else { return false };
    // A lifetime is no type.
    if let Some(generics) = tokens[..open].iter().position(|t| t.text == "<" && t.kind == Lexeme::Mark)
        && tokens[generics..open].iter().any(|t| t.kind == Lexeme::Word)
    {
        return false;
    }
    let mut depth = 0i32;
    tokens[open..].iter().enumerate().all(|(i, t)| {
        depth += i32::from(matches!(t.text, "{" | "(" | "[")) - i32::from(matches!(t.text, "}" | ")" | "]"));
        let next = tokens.get(open + i + 1).map_or("", |n| n.text);
        // A field's name, or a variant's. A ghost field is a proof, and holds no data.
        let names = next == ":" || (word(t, "ghost") && tokens.get(open + i + 2).is_some_and(|n| n.text == ":")) || (item.kind == Kind::Enum && depth == 1);
        t.kind != Lexeme::Word || t.antt || names || PLAIN.contains(&t.text) || settled.contains(t.text)
    })
}

/// Whether a function writes a value as text: `fmt` of `Debug` or `Display`.
pub fn shows_a_value(of_trait: Option<&str>, name: &str) -> bool {
    name == "fmt" && of_trait.is_some_and(|t| matches!(t.rsplit("::").next(), Some("Debug" | "Display")))
}

/// Whether a type has a ghost field that promises something.
fn keeps_a_promise(item: &Item) -> bool {
    let tokens = code(&item.text);
    item.kind != Kind::Trait && tokens.windows(4).any(|w| word(&w[0], "ghost") && w[1].kind == Lexeme::Word && w[2].text == ":" && w[3].kind == Lexeme::OpenAntt)
}

/// The library's count from which on it promises nothing of a loop, and the module that it is in.
const ENDLESS: &str = "endless";
const ENDING: &str = "Rattle.core.specs.Traits.Iterator.Ending";
/// How many tokens an import's path may have, its dots among them. One that has more is none that is known here.
const PATH: usize = 64;

/// Whether `specs.endless` in a crate's clauses is the library's: the crate's specs bring it from there, directly or through modules of their own, and
/// have no other thing of that name, nor bring all of a module that is not theirs.
fn endless_is_the_librarys(name: &str, files: &BTreeMap<String, String>) -> bool {
    let own = format!("Rattle.{name}.specs");
    let mut brought = false;
    for text in files.iter().filter(|(f, _)| f.starts_with("specs/")).map(|(_, t)| t) {
        let tokens: Vec<Lexed> = lex_antt(text).into_iter().filter(|t| !matches!(t.kind, Lexeme::Space | Lexeme::Comment)).collect();
        for (i, t) in tokens.iter().enumerate() {
            let next = tokens.get(i + 1).map_or("", |n| n.text);
            let before = i.checked_sub(1).map_or("", |b| tokens[b].text);
            if t.text == ENDLESS && (matches!(before, "as" | "pub" | "abbrev") || matches!(next, ":" | "=" | "{" | "(")) {
                return false;
            }
            if t.text != "from" {
                continue;
            }
            let Some(uses) = tokens[i..].iter().take(PATH).position(|u| u.text == "use").map(|n| i + n) else { continue };
            let path: String = tokens[i + 1..uses].iter().map(|p| p.text).collect();
            // The names go on to the line's end, and past it after a comma.
            let names = tokens[uses + 1..].iter().scan(uses, |last, n| {
                let (l, at) = (tokens[*last], *last);
                *last += 1;
                (n.text != "from" && (at == uses || l.text == "," || !text[l.at..n.at].contains('\n'))).then_some(n.text)
            });
            let its_own = !path.starts_with("Rattle.") || path == own || path.starts_with(&format!("{own}."));
            for n in names {
                match n {
                    ENDLESS if path == ENDING => brought = true,
                    ENDLESS | "*" if !its_own => return false,
                    _ => {}
                }
            }
        }
    }
    brought
}

/// The clauses `ensures` of a declaration: of each, whether it says only that a loop over the value ends. That is told by its shape alone, a count
/// `< specs.endless` and nothing beside it, since a real contract may be called `ends` too. No other clause is told that says nothing: `⊤`, or that a
/// length is at least 0, counts as a contract, and whoever puts it in words sees it.
fn promises(text: &str, endless: bool) -> Vec<bool> {
    let tokens = code(text);
    let shadowed = tokens.iter().any(|t| word(t, "specs"));
    let mut out = Vec::new();
    for (i, _) in tokens.iter().enumerate().filter(|(_, t)| word(t, "ensures")) {
        // A name, or a star, may stand before its brace.
        let Some(open) = tokens[i..].iter().take(4).position(|t| t.kind == Lexeme::OpenAntt).map(|n| i + n + 1) else {
            out.push(false);
            continue;
        };
        let inside: Vec<&str> = tokens[open..].iter().take_while(|t| t.kind != Lexeme::CloseAntt).map(|t| t.text).collect();
        let count = inside.strip_suffix(&["<", "specs", ".", ENDLESS]).or_else(|| inside.strip_suffix(&["<", "specs.endless"]));
        // What a count is written with: names, numbers and sums of them. Anything else may say more.
        let plain = |t: &&str| matches!(*t, "." | "(" | ")" | "+" | "-" | "*" | "/") || (!matches!(*t, "elim" | "let" | "in" | "if") && t.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'.' | b'-')));
        out.push(endless && !shadowed && count.is_some_and(|c| !c.is_empty() && c.iter().all(plain)));
    }
    out
}

/// Whether a declaration has a contract on its result.
fn ensures(text: &str, endless: bool) -> bool {
    promises(text, endless).contains(&false)
}

/// Whether all that a declaration says of its result is that a loop over it ends.
fn only_ends(text: &str, endless: bool) -> bool {
    let all = promises(text, endless);
    !all.is_empty() && !all.contains(&false)
}

/// Reads what a crate's source says is proved of it. Its tests are left out.
pub fn read_held(source: Source) -> Result<Held, Unread> {
    let c = read_crate(Source { tests: false, ..source })?;
    let mut out = Held::default();
    for (file, text) in source.files.iter().filter(|(f, _)| f.starts_with("src/")) {
        if file.ends_with(".rs") {
            out.unconfined.push(Place { file: file.clone(), line: 1 });
        }
        for t in code(text) {
            let place = || Place { file: file.clone(), line: 1 + text[..t.at].matches('\n').count() };
            if word(&t, "unsafe") {
                out.unsafe_code.push(place());
            } else if ["unconfined", "dialect"].iter().any(|w| word(&t, w)) {
                out.unconfined.push(place());
            } else if word(&t, "extern") {
                out.unsettled.push(Unsettled { place: place(), why: "foreign code, whose contracts are taken without a proof".into() });
            }
        }
    }
    out.unsettled.extend(c.choices.iter().map(|(place, text)| Unsettled { place: place.clone(), why: format!("`{text}`: rack does not decide a condition") }));
    out.never_panics = c.marks.never_panics;
    c.hold(&mut out, endless_is_the_librarys(source.name, source.files));
    c.followed(&Place { file: c.root().to_string(), line: 1 })?;
    let by_place = |a: &Place, b: &Place| (&a.file, a.line).cmp(&(&b.file, b.line));
    out.functions.sort_by(|a, b| by_place(&a.place, &b.place).then_with(|| a.name.cmp(&b.name)));
    out.unsettled.sort_by(|a, b| by_place(&a.place, &b.place));
    Ok(out)
}

/// What an impl or a trait gives the functions in it.
struct Around<'a> {
    path: String,
    of_trait: Option<&'a str>,
    public: bool,
    takes_code: bool,
    /// It is an impl that says by a ghost what its trait's contract leaves open.
    says: bool,
    /// See [`endless_is_the_librarys`].
    endless: bool,
}

/// The crate's own types whose drop, clone and `Debug` are sure to end, by their names: a type leads to none but plain ones and others of them, so that
/// none leads back to itself, and no impl of a trait for one has a function that may not end. A name that two types have is none.
fn settled<'a>(types: &[&'a Item], loose: &BTreeSet<Declaration>) -> BTreeSet<&'a str> {
    let alone = |i: &&&Item| types.iter().filter(|o| o.name == i.name).count() == 1;
    let mut open: Vec<&&Item> = types.iter().filter(alone).filter(|i| i.marked != Some(false) && !loose.contains(&i.declared)).collect();
    let mut out = BTreeSet::new();
    loop {
        let (now, later): (Vec<&&Item>, Vec<&&Item>) = open.into_iter().partition(|i| is_plain(i, &out));
        if now.is_empty() {
            return out;
        }
        out.extend(now.iter().map(|i| i.name.as_str()));
        open = later;
    }
}

impl Crate {
    /// The shortest path that the crate's users have for each item that they see.
    fn paths(&self) -> BTreeMap<Declaration, String> {
        let mut out: BTreeMap<Declaration, String> = BTreeMap::new();
        for m in self.view(false) {
            for i in &m.items {
                let path = m.path[1..].iter().chain([&i.name]).cloned().collect::<Vec<_>>().join("::");
                let better = out.get(&i.declared).is_none_or(|old| (path.matches("::").count(), &path) < (old.matches("::").count(), old));
                if better {
                    out.insert(i.declared, path);
                }
            }
        }
        out
    }

    fn hold(&self, out: &mut Held, endless: bool) {
        let paths = self.paths();
        let mut unmarked: Vec<(&Item, String)> = Vec::new();
        for declared in &self.modules {
            let m = &declared.module;
            for call in &m.calls {
                out.unsettled.push(Unsettled { place: call.place.clone(), why: format!("the macro `{}!` is called, and what it writes is not known here", call.name) });
            }
            for i in &m.items {
                let public = paths.contains_key(&i.declared);
                let path = paths.get(&i.declared).cloned().unwrap_or_else(|| m.path[1..].iter().chain([&i.name]).cloned().collect::<Vec<_>>().join("::"));
                match i.kind {
                    Kind::Function => {
                        out.unsettled.extend(beyond(&i.text).map(|why| Unsettled { place: i.place.clone(), why: format!("`{path}` is {why}") }));
                        out.functions.push(HeldFunction { name: path, own_name: i.name.clone(), of_trait: None, public, total: i.total, never_panics: i.never_panics, ensures: ensures(&i.text, endless), only_ends: only_ends(&i.text, endless), requires: has(&i.text, "requires"), takes_code: takes_code(&i.text, "fn"), place: i.place.clone() });
                    }
                    // Whoever writes an impl chooses what a trait's own bodies run.
                    Kind::Trait => self.hold_members(out, &i.members, &Around { path, of_trait: None, public, takes_code: true, says: false, endless }),
                    Kind::Struct | Kind::Enum | Kind::Union => {
                        if keeps_a_promise(i) {
                            out.promises.push((path.clone(), i.place.clone()));
                        }
                        let derived: Vec<&str> = i.impls.iter().filter(|x| x.header.is_empty()).map(|x| x.of.as_str()).collect();
                        let unproved = match i.marked {
                            Some(is_total) => !is_total,
                            None => !self.derives_total && !derived.iter().all(|d| needs_no_mark(d)),
                        };
                        if derived.is_empty() {
                            continue;
                        }
                        out.takes_methods = true;
                        if unproved {
                            out.partial_types.push((path, i.place.clone()));
                        } else if i.marked.is_none() && !self.derives_total {
                            unmarked.push((i, path));
                        }
                    }
                    _ => {}
                }
            }
        }
        let mut loose = BTreeSet::new();
        for (at, declared) in self.modules.iter().enumerate() {
            for (x, hidden) in declared.impls.iter().map(|x| (x, false)).chain(declared.hidden.iter().map(|x| (x, true))) {
                self.hold_impl(out, at, (x, hidden), &paths, endless);
                out.takes_methods |= x.of_trait.is_some();
                if x.of_trait.is_some() && x.members.iter().any(|m| m.kind == Kind::Macro || (m.kind == Kind::Function && !m.total)) {
                    loose.extend(self.type_of(at, &x.of));
                }
            }
        }
        if !unmarked.is_empty() {
            let types: Vec<&Item> = self.modules.iter().flat_map(|d| &d.module.items).filter(|i| matches!(i.kind, Kind::Struct | Kind::Enum | Kind::Union)).collect();
            let sure = settled(&types, &loose);
            // Its own impls do not matter to what it derives, but its fields' do.
            for (i, path) in unmarked.into_iter().filter(|(i, _)| !is_plain(i, &sure)) {
                out.unsettled.push(Unsettled { place: i.place.clone(), why: format!("whether what `{path}` derives ends: neither the type nor the crate is marked `total`") });
            }
        }
    }

    fn hold_impl(&self, out: &mut Held, at: usize, (x, hidden): (&Impled, bool), paths: &BTreeMap<Declaration, String>, endless: bool) {
        let of = self.type_of(at, &x.of);
        let shown = of.and_then(|d| paths.get(&d));
        let written = || if x.of.is_empty() { x.header.split_whitespace().collect::<Vec<_>>().join(" ") } else { x.of.join("::") };
        let of_type = shown.cloned().unwrap_or_else(written);
        // An impl for a type that is not the crate's reaches whoever sees the trait, and one of a trait that users do not see reaches none.
        let unseen_trait = x.of_trait.as_ref().is_some_and(|t| {
            let path: Vec<String> = t.split(['<', ' ']).next().unwrap_or_default().split("::").filter(|p| !p.is_empty()).map(str::to_string).collect();
            self.type_of(at, &path).is_some_and(|d| !paths.contains_key(&d))
        });
        let public = !hidden && !unseen_trait && (shown.is_some() || of.is_none());
        let (path, of_trait) = match &x.of_trait {
            None => (of_type, None),
            Some(of) => {
                let (name, whole) = of.split_once(" for ").map_or((of.as_str(), of_type), |(name, reference)| (name, reference.to_string()));
                (format!("<{whole} as {name}>"), Some(name))
            }
        };
        self.hold_members(out, &x.members, &Around { path, of_trait, public, takes_code: takes_code(&x.header, "impl"), says: of_trait.is_some() && x.members.iter().any(|m| m.kind == Kind::Ghost), endless });
    }

    fn hold_members(&self, out: &mut Held, members: &[Member], around: &Around) {
        for m in members {
            let name = format!("{}::{}", around.path, m.name);
            match m.kind {
                Kind::Macro => out.unsettled.push(Unsettled { place: m.place.clone(), why: format!("the macro `{}!` is called, and what it writes is not known here", m.name) }),
                Kind::Function => {
                    let says_by_a_ghost = around.says && !shows_a_value(around.of_trait, &m.name);
                    out.unsettled.extend(beyond(&m.text).map(|why| Unsettled { place: m.place.clone(), why: format!("`{name}` is {why}") }));
                    out.functions.push(HeldFunction {
                        name,
                        own_name: m.name.clone(),
                        of_trait: around.of_trait.map(str::to_string),
                        // What an impl of a trait gives is as public as the trait and the type are.
                        public: around.public && (around.of_trait.is_some() || m.seen == Seen::Public),
                        total: m.total,
                        never_panics: m.never_panics,
                        ensures: ensures(&m.text, around.endless) || says_by_a_ghost,
                        only_ends: !says_by_a_ghost && only_ends(&m.text, around.endless),
                        requires: has(&m.text, "requires"),
                        takes_code: around.takes_code || takes_code(&m.text, "fn"),
                        place: m.place.clone(),
                    });
                }
                _ => {}
            }
        }
    }
}

/// Whether a declaration has a clause of this word.
fn has(text: &str, clause: &str) -> bool {
    code(text).iter().any(|t| word(t, clause))
}
