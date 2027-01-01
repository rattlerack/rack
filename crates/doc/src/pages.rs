//! What a crate's pages hold inside their frame: its reference, the list of its files, and each file.

use std::collections::{BTreeMap, BTreeSet};

use rack_source::{Crate, Declaration, Generics, Impl, Item, Kind, Member, Module, Seen, Source, Target, Unread, read_crate, spec_names};

use crate::color::{Language, Leads, Nowhere, block, lines};
use crate::links::{encoded, external, followed, has_scheme, relative};
use crate::markdown::{Fit, html};
use crate::{Html, Page, Place};

/// A crate to show.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Subject {
    pub name: String,
    pub version: String,
    /// Its files, by path from its folder.
    pub files: BTreeMap<String, String>,
    /// How many bytes each of its files has that is no text, by path too.
    pub others: BTreeMap<String, usize>,
    /// It is a program. One that is published has no reference: it may be several programs, and no other crate can use what they declare.
    pub program: bool,
    /// Show its private items too.
    pub private: bool,
    /// The version of each crate that it uses, by name.
    pub dependencies: BTreeMap<String, String>,
    /// Where its files are published: `https://github.com/OWNER/REPO`, the commit, and its folder there or `.`.
    pub published: Option<(String, String, String)>,
}

impl Subject {
    fn has_reference(&self) -> bool {
        !self.program || self.published.is_none()
    }

    /// The path of each of its files, in order, and how many bytes it has.
    fn sizes(&self) -> BTreeMap<&str, usize> {
        self.files.iter().map(|(file, text)| (file.as_str(), text.len())).chain(self.others.iter().map(|(file, size)| (file.as_str(), *size))).collect()
    }
}

/// A crate whose source cannot be read.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Unshown {
    pub name: String,
    pub version: String,
    pub unread: Unread,
}

struct Shown {
    subject: Subject,
    /// What its source declares, where it has a reference.
    source: Option<Crate>,
    modules: Vec<Module>,
    /// The id on the reference page of each item that it shows.
    ids: BTreeMap<Declaration, String>,
    specs: BTreeMap<String, rack_source::Place>,
}

/// Crates that are shown together, whose pages lead to each other.
pub struct Shelf {
    place: Place,
    shown: BTreeMap<(String, String), Shown>,
}

const KINDS: [(Kind, &str, &str); 10] = [
    (Kind::Macro, "macro", "Macros"),
    (Kind::Struct, "struct", "Structs"),
    (Kind::Enum, "enum", "Enums"),
    (Kind::Union, "union", "Unions"),
    (Kind::Trait, "trait", "Traits"),
    (Kind::Function, "fn", "Functions"),
    (Kind::Const, "const", "Constants"),
    (Kind::Static, "static", "Statics"),
    (Kind::Type, "type", "Types"),
    (Kind::Ghost, "ghost", "Ghosts"),
];

fn item_id(m: &Module, i: &Item) -> String {
    let kind = KINDS.iter().find(|(k, ..)| *k == i.kind).expect("every kind is listed").1;
    let mut parts: Vec<&str> = m.path[1..].iter().map(String::as_str).collect();
    parts.push(kind);
    parts.push(&i.name);
    parts.join(".")
}

/// How many bytes a file has, for a person.
fn size(n: usize) -> String {
    match n {
        0..1024 => format!("{n} bytes"),
        1024..1_048_576 => format!("{:.1} KiB", n as f64 / 1024.0),
        _ => format!("{:.1} MiB", n as f64 / 1_048_576.0),
    }
}

impl Shelf {
    /// Reads the crates. They are kept by name and version, so their order here says nothing.
    pub fn new(place: Place, subjects: Vec<Subject>) -> Result<Shelf, Unshown> {
        let mut shown = BTreeMap::new();
        for subject in subjects {
            let read = || read_crate(Source { name: &subject.name, files: &subject.files, program: subject.program, tests: false }).map_err(|unread| Unshown { name: subject.name.clone(), version: subject.version.clone(), unread });
            let source = subject.has_reference().then(read).transpose()?;
            let modules = source.as_ref().map_or_else(Vec::new, |s| s.view(subject.private));
            let mut ids = BTreeMap::new();
            for m in &modules {
                for i in &m.items {
                    ids.entry(i.declared).or_insert_with(|| item_id(m, i));
                }
            }
            let specs = spec_names(&subject.files);
            shown.insert((subject.name.clone(), subject.version.clone()), Shown { subject, source, modules, ids, specs });
        }
        Ok(Shelf { place, shown })
    }

    /// Every page of a crate, and the file each is in.
    pub fn pages(&self) -> impl Iterator<Item = (&Subject, Page<'_>)> {
        self.shown.values().flat_map(|s| [Page::Reference, Page::Files].into_iter().chain(s.subject.sizes().into_keys().map(Page::File)).map(move |p| (&s.subject, p)))
    }

    fn get(&self, name: &str, version: &str) -> Option<&Shown> {
        self.shown.get(&(name.to_string(), version.to_string()))
    }

    /// The inside of a page of a crate on this shelf.
    pub fn draw(&self, name: &str, version: &str, page: Page) -> Html {
        let of = self.get(name, version).expect("the crate is on the shelf");
        let at = At { shelf: self, of, page };
        match page {
            Page::Reference => at.reference(),
            Page::Files => at.files(),
            Page::File(file) => at.file(file),
        }
    }

    /// The item that a path of another crate leads to: its crate, and its id there.
    fn elsewhere(&self, from: &Shown, path: &[String], depth: usize) -> Option<(&Shown, &str)> {
        let to = self.get(&path[0], from.subject.dependencies.get(&path[0])?)?;
        match to.source.as_ref()?.target(0, &path[1..], &Generics::default())? {
            Target::Own(d) => Some((to, to.ids.get(&d)?)),
            Target::Other(next) if depth > 0 => self.elsewhere(to, &next, depth - 1),
            Target::Other(_) => None,
        }
    }
}

/// A page as it is drawn.
struct At<'a> {
    shelf: &'a Shelf,
    of: &'a Shown,
    page: Page<'a>,
}

/// The names in a declaration, read where it is written.
struct Declared<'a> {
    at: &'a At<'a>,
    home: usize,
    generics: &'a Generics,
    /// What is declared leads nowhere from itself.
    own: Option<Declaration>,
}

impl Leads for Declared<'_> {
    fn spec(&self, name: &str) -> Option<String> {
        let place = self.at.of.specs.get(name)?;
        Some(self.at.source_line(place))
    }

    fn item(&self, path: &[String]) -> Option<String> {
        match self.at.of.source.as_ref()?.target(self.home, path, self.generics)? {
            Target::Own(d) if Some(d) == self.own => None,
            Target::Own(d) => self.at.of.ids.get(&d).map(|id| self.at.to(&self.at.of.subject, Page::Reference, id)),
            Target::Other(path) => self.at.shelf.elsewhere(self.at.of, &path, 8).map(|(to, id)| self.at.to(&to.subject, Page::Reference, id)),
        }
    }
}

impl At<'_> {
    /// The address of a page from this one, and of the place `id` in it.
    fn to(&self, to: &Subject, page: Page, id: &str) -> String {
        let here = &self.of.subject;
        let end = if id.is_empty() { String::new() } else { format!("#{}", encoded(id)) };
        if (&to.name, &to.version, page) == (&here.name, &here.version, self.page) && !id.is_empty() {
            return end;
        }
        match self.shelf.place {
            Place::Files => relative(&self.page.file(&here.name, &here.version, Place::Files), &page.file(&to.name, &to.version, Place::Files)) + &end,
            Place::Site => {
                let base = format!("/cans/{}/{}", to.name, to.version);
                match page {
                    Page::Reference => format!("{base}/docs{end}"),
                    Page::Files => format!("{base}/source{end}"),
                    Page::File(path) => format!("{base}/source/{}{end}", encoded(path)),
                }
            }
        }
    }

    fn source_line(&self, place: &rack_source::Place) -> String {
        self.to(&self.of.subject, Page::File(&place.file), &format!("L{}", place.line))
    }

    /// Where a link in the documentation of `file` goes: to the web, or to a file of the crate, in its repository once it is published.
    fn authored(&self, file: &str, href: &str) -> Option<String> {
        let href = href.trim();
        if has_scheme(href) {
            return external(href);
        }
        if href.starts_with('#') {
            return None;
        }
        let folder = file.rsplit_once('/').map_or("", |(folder, _)| folder);
        if let Some((repository, commit, top)) = &self.of.subject.published {
            let (path, end) = followed(&top.split('/').chain(folder.split('/')).collect::<Vec<_>>(), href)?;
            return external(&format!("{repository}/blob/{commit}/{}{}", encoded(&path), encoded(&end)));
        }
        let (path, _) = followed(&folder.split('/').collect::<Vec<_>>(), href)?;
        self.of.subject.files.contains_key(&path).then(|| self.to(&self.of.subject, Page::File(&path), ""))
    }

    fn reference(&self) -> Html {
        let modules = &self.of.modules;
        let mut out = Html::new();
        if self.of.source.is_none() {
            out.markup("<p>This crate is a program. It has no reference, since no other crate can use what it declares.</p>\n");
            return out;
        }
        out.markup("<div class=\"columns docs\">\n<nav class=\"side\" aria-label=\"Contents\"><details open><summary>Contents</summary><ul>");
        for m in modules {
            let path = m.path.join("::");
            out.markup("<li><a href=\"#mod.").text(&encoded(&path)).markup("\">").text(&path).markup("</a><ul>");
            for (kind, ..) in KINDS {
                for i in m.items.iter().filter(|i| i.kind == kind) {
                    out.markup("<li><a href=\"#").text(&encoded(&item_id(m, i))).markup("\">").text(&i.name).markup("</a></li>");
                }
            }
            out.markup("</ul></li>");
        }
        out.markup("</ul></details></nav>\n<div class=\"content prose\">\n");
        let mut drawn = Drawn { proses: 0, ids: BTreeSet::new(), numbers: BTreeMap::new() };
        for (n, m) in modules.iter().enumerate() {
            self.module(&mut out, &mut drawn, m, n == 0);
        }
        out.markup(READING).markup(if self.of.subject.private { "declares, its private items too" } else { "makes public" }).markup(READING_ON).markup("</div>\n</div>\n");
        out
    }

    fn module(&self, out: &mut Html, drawn: &mut Drawn, m: &Module, root: bool) {
        let path = m.path.join("::");
        out.markup("<section class=\"module\" id=\"mod.").text(&path).markup("\">\n<h2><span class=\"kind\">").markup(if root { "crate" } else { "module" }).markup("</span> ").text(&path);
        private_mark(out, m.seen);
        out.markup("</h2>\n");
        conditions(out, &m.conditions);
        self.prose(out, drawn, &m.docs, &m.place.file, 3);
        if !m.reexports.is_empty() {
            out.markup("<h3>Re-exports</h3>");
            for r in &m.reexports {
                self.code(out, &r.text, m.index, &Generics::default(), None);
                self.prose(out, drawn, &r.docs, &r.place.file, 4);
            }
        }
        if m.items.is_empty() && m.reexports.is_empty() && m.calls.is_empty() && m.docs.is_empty() {
            out.markup("<p>Nothing public.</p>\n");
        }
        for (kind, _, label) in KINDS {
            let mut items = m.items.iter().filter(|i| i.kind == kind).peekable();
            if items.peek().is_some() {
                out.markup("<h3 class=\"kinds\">").markup(label).markup("</h3>\n");
            }
            for i in items {
                self.item(out, drawn, m, i);
            }
        }
        if !m.calls.is_empty() {
            out.markup("<h3 class=\"kinds\">Written by macros</h3>\n<p>These calls may write more items, which this page does not show.</p>\n<ul class=\"calls\">");
            for c in &m.calls {
                out.markup("<li><code>").text(&c.name).markup("!</code>");
                self.source_link(out, &c.place, &c.name);
                out.markup("</li>");
            }
            out.markup("</ul>\n");
        }
        out.markup("</section>\n");
    }

    fn item(&self, out: &mut Html, drawn: &mut Drawn, m: &Module, i: &Item) {
        let id = drawn.id(item_id(m, i));
        out.markup("<article class=\"item\" id=\"").text(&id).markup("\">\n<h4><a href=\"#").text(&encoded(&id)).markup("\">").text(&i.name).markup("</a>");
        self.marks(out, i.seen, i.total, &i.place, &i.name);
        out.markup("</h4>\n");
        conditions(out, &i.conditions);
        let text = match &i.open_text {
            Some(open) if !(self.of.subject.private && i.kind == Kind::Struct) => open,
            _ => &i.text,
        };
        self.code(out, text, i.declared.module, &i.generics, Some(i.declared));
        self.prose(out, drawn, &i.docs, &i.place.file, 5);
        if !i.impls.is_empty() {
            out.markup("<p class=\"impls\">Implements ");
            for (n, x) in i.impls.iter().enumerate() {
                out.markup(if n > 0 { ", <code>" } else { "<code>" }).text(&x.of).markup("</code>");
            }
            out.markup("</p>\n");
        }
        for x in &i.members {
            self.member(out, drawn, i, &id, x);
        }
        for x in i.impls.iter().filter(|x| !x.members.is_empty()) {
            self.given(out, drawn, i, &id, x);
        }
        out.markup("</article>\n");
    }

    fn member(&self, out: &mut Html, drawn: &mut Drawn, i: &Item, of: &str, x: &Member) {
        let id = drawn.id(format!("{of}.{}", x.name));
        out.markup("<div class=\"member\" id=\"").text(&id).markup("\"><h5><a href=\"#").text(&encoded(&id)).markup("\">").text(&i.name).markup("::").text(&x.name).markup("</a>");
        self.marks(out, x.seen, x.total, &x.place, &x.name);
        out.markup("</h5>\n");
        conditions(out, &x.conditions);
        self.code(out, &x.text, x.home, &x.generics, None);
        self.prose(out, drawn, &x.docs, &x.place.file, 6);
        out.markup("</div>\n");
    }

    /// What an impl says that its trait does not.
    fn given(&self, out: &mut Html, drawn: &mut Drawn, i: &Item, of: &str, x: &Impl) {
        let name: String = x.of.chars().take_while(|c| c.is_alphanumeric() || matches!(c, '_' | ':')).collect();
        let id = drawn.id(format!("{of}.impl.{}", name.rsplit("::").next().unwrap_or_default()));
        out.markup("<div class=\"member\" id=\"").text(&id).markup("\"><h5><a href=\"#").text(&encoded(&id)).markup("\">").text(&i.name).markup(" as ").text(&name).markup("</a>");
        self.source_link(out, &x.place, &x.of);
        out.markup("</h5>\n");
        let members = x.members.iter().map(|m| m.text.lines().map(|l| if l.is_empty() { "\n".to_string() } else { format!("    {l}\n") }).collect::<String>());
        self.code(out, &format!("{} {{\n{}}}", x.header, members.collect::<String>()), x.home, &x.generics, Some(i.declared));
        for m in &x.members {
            self.prose(out, drawn, &m.docs, &m.place.file, 6);
        }
        out.markup("</div>\n");
    }

    fn marks(&self, out: &mut Html, seen: Seen, total: bool, place: &rack_source::Place, name: &str) {
        if total {
            out.markup(" <a class=\"chip total\" href=\"#reading\">total</a>");
        }
        private_mark(out, seen);
        self.source_link(out, place, name);
    }

    fn source_link(&self, out: &mut Html, place: &rack_source::Place, name: &str) {
        out.markup(" <a class=\"small\" href=\"").text(&self.source_line(place)).markup("\" aria-label=\"Source of ").text(name).markup("\">source</a>");
    }

    fn code(&self, out: &mut Html, text: &str, home: usize, generics: &Generics, own: Option<Declaration>) {
        out.markup("<pre data-language=\"rattle\"><code>").html(&block(text, Language::Rattle, &Declared { at: self, home, generics, own })).markup("</code></pre>\n");
    }

    fn prose(&self, out: &mut Html, drawn: &mut Drawn, docs: &str, file: &str, top: usize) {
        if !docs.is_empty() {
            drawn.proses += 1;
            out.html(&html(docs, &Fit { target: &|href| self.authored(file, href), top, prefix: &format!("doc-{}-", drawn.proses) }));
        }
    }

    fn files(&self) -> Html {
        let mut out = Html::new();
        out.markup("<ul class=\"files\">");
        for (file, bytes) in self.of.subject.sizes() {
            out.markup("<li><a href=\"").text(&self.to(&self.of.subject, Page::File(file), "")).markup("\">").text(file).markup("</a> <span class=\"small\">").text(&size(bytes)).markup("</span></li>");
        }
        out.markup("</ul>\n");
        out
    }

    fn file(&self, file: &str) -> Html {
        let mut out = Html::new();
        out.markup("<h2 class=\"path\"><a href=\"").text(&self.to(&self.of.subject, Page::Files, "")).markup("\">Files</a> / ").text(file).markup("</h2>\n");
        let Some(text) = self.of.subject.files.get(file) else {
            out.markup("<p>This file is not text, so it is not shown here. It has ").text(&size(self.of.subject.others[file])).markup(".");
            if let Some(to) = self.authored("", file) {
                out.markup(" <a href=\"").text(&to).markup("\" rel=\"nofollow ugc\">See it in the crate’s repository</a>.");
            }
            out.markup("</p>\n");
            return out;
        };
        let language = Language::named(file.rsplit_once('.').map_or("", |(_, e)| e));
        out.markup("<pre class=\"source\"><code>");
        for (n, line) in lines(text.strip_suffix('\n').unwrap_or(text), language, &Nowhere).iter().enumerate() {
            out.markup("<span class=\"line\" id=\"L").number(n + 1).markup("\"><a href=\"#L").number(n + 1).markup("\" data-line=\"").number(n + 1).markup("\" aria-label=\"Line ").number(n + 1).markup("\" tabindex=\"-1\"></a>");
            out.html(line).markup("\n</span>");
        }
        out.markup("</code></pre>\n");
        out
    }
}

/// What a page has already: how many texts of documentation, and the ids.
struct Drawn {
    proses: usize,
    ids: BTreeSet<String>,
    /// The last number put after each id that came more than once.
    numbers: BTreeMap<String, usize>,
}

impl Drawn {
    /// This id, or with a number after it when the page has it.
    fn id(&mut self, wanted: String) -> String {
        if self.ids.insert(wanted.clone()) {
            return wanted;
        }
        let number = self.numbers.entry(wanted.clone()).or_insert(1);
        loop {
            *number += 1;
            let id = format!("{wanted}-{number}");
            if self.ids.insert(id.clone()) {
                return id;
            }
        }
    }
}

fn private_mark(out: &mut Html, seen: Seen) {
    if seen != Seen::Public {
        out.markup(" <span class=\"chip\">private</span>");
    }
}

fn conditions(out: &mut Html, conditions: &[String]) {
    for c in conditions {
        out.markup("<p class=\"small\">Only with <code>").text(c).markup("</code></p>\n");
    }
}

const READING: &str = "<section id=\"reading\"><h2>How to read it</h2>
<p>This is what the source ";
const READING_ON: &str = ", with its own documentation. A function’s contract is part of it: a caller proves each <code>requires</code>, and <code>ensures</code> holds when the function returns. A name after <code>specs.</code> leads to its definition in the crate’s specifications.</p>
<p><strong>Total</strong> means proved to end, and never to panic, for every input its contract allows. It does not cover running out of memory.</p>
</section>
";
