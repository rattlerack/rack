//! What is proved of a release of a can, as its page says it: the sentences that the release's own source and proof report give, and whether
//! what a person wrote beside them may be shown. Nothing of the crate is run, and no README is read.

use std::collections::{BTreeMap, BTreeSet};

use rack_failure::{Code, Error, Result};
use rack_schema::{Manifest, ProofReport, Statement, format_time};
use rack_project::{Member, Workspace};
use rack_source::{Allowance, Allowed, Held, HeldFunction, Place, Source, read_allowances, read_held, shows_a_value};

use crate::prepare::ALLOWANCES_FILE;

/// A public function, and whether it has a contract on its result.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Contracted {
    pub name: String,
    pub has_contract: bool,
}

/// What the decision about a statement needs of a release.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProvedFacts {
    pub archive: String,
    pub functions: Vec<Contracted>,
    pub unsettled: Vec<String>,
}

/// Why a statement may not be shown.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ProvedRefusal {
    OtherArchive,
    Unsettled(Vec<String>),
    Unknown(String),
    NoContract(String),
    Unnamed(Vec<String>),
}

/// Whether a statement, written of `archive` and naming the functions `named`, may be shown of a release. It follows the model's
/// `Rack.Proved.decide`.
pub fn decide_statement(f: &ProvedFacts, archive: &str, named: &[String]) -> Option<ProvedRefusal> {
    let contracted: Vec<&String> = f.functions.iter().filter(|x| x.has_contract).map(|x| &x.name).collect();
    if f.archive != archive {
        return Some(ProvedRefusal::OtherArchive);
    }
    if !f.unsettled.is_empty() {
        return Some(ProvedRefusal::Unsettled(f.unsettled.clone()));
    }
    if let Some(n) = named.iter().find(|n| !contracted.contains(n)) {
        let known = f.functions.iter().any(|x| &x.name == n);
        return Some(if known { ProvedRefusal::NoContract(n.clone()) } else { ProvedRefusal::Unknown(n.clone()) });
    }
    let missing: Vec<String> = contracted.into_iter().filter(|n| !named.contains(n)).cloned().collect();
    if missing.is_empty() { None } else { Some(ProvedRefusal::Unnamed(missing)) }
}

/// What a release's source and proof report say is proved of it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Derived {
    pub name: String,
    pub version: String,
    pub archive: String,
    pub toolchain: String,
    /// The day that the registry checked it, `YYYY-MM-DD`.
    pub checked: String,
    pub held: Held,
    /// What the functions may do besides; none when the crate does not say.
    pub allowed: Option<Vec<Allowed>>,
    /// The cans that it is built on, with their versions: its own dependencies and theirs, not those of its tests.
    pub relies: Vec<(String, String)>,
    /// What the source gives that a person need not write.
    pub proved: Vec<String>,
    pub not_proved: Vec<String>,
}

/// What a proof rests on, whatever the crate. Its link is Markdown's, as its code would be.
pub const TRUSTED: &str = "The Rattle compiler, proof checker and standard library, and their model of the computer, are trusted: a mistake in one of them could let a false proof pass. [Rattle's security notes](https://github.com/anthropics/rattle#security-considerations) say more about this, and about the holes that are known. A program can still stop when it runs out of memory or stack.";

/// How a sentence starts that claims something of what the functions do: the claim holds if what it rests on does.
const ASSUMING: &str = "Under Rattle's assumptions,";
/// What a function does that panics, for a reader who does not know the word.
const PANICS: &str = "panics (stops the program with an error)";
const ARRAYS: &str = "accesses an array out of bounds";

fn at(p: &Place) -> String {
    format!("{}:{}", p.file, p.line)
}

/// Words in a list, as a sentence has them.
fn listed(items: &[String]) -> String {
    match items {
        [] => String::new(),
        [one] => one.clone(),
        [most @ .., last] => format!("{} and {last}", most.join(", ")),
    }
}

fn quoted<'a>(names: impl IntoIterator<Item = &'a String>) -> String {
    listed(&names.into_iter().map(|n| format!("`{n}`")).collect::<Vec<_>>())
}

fn shows(f: &HeldFunction) -> bool {
    shows_a_value(f.of_trait.as_deref(), &f.own_name)
}

/// How a sentence ends about what is not proved of functions, one or more: that they end, and never panic where that is not proved either.
fn open(one: bool, never_panics: bool) -> &'static str {
    match (one, never_panics) {
        (true, true) => "ends",
        (false, true) => "end",
        (true, false) => "ends and never panics",
        (false, false) => "end and never panic",
    }
}

/// Which functions end and never panic.
fn endings(h: &Held, proved: &mut Vec<String>, not_proved: &mut Vec<String>) {
    let partial: Vec<&HeldFunction> = h.functions.iter().filter(|f| !f.total).collect();
    let inputs = if h.functions.iter().any(|f| f.public && f.requires) { "every input that its contract allows" } else { "every input" };
    let whole = partial.is_empty() && h.partial_types.is_empty();
    let no_error = partial.iter().all(|f| f.never_panics) && (h.partial_types.is_empty() || h.never_panics);
    let but = format!("every function but those named under Not proved gives a result for {inputs}. None of them runs forever");
    let said = match (whole, partial.len() < h.functions.len(), no_error) {
        (true, _, _) => format!("every function gives a result for {inputs}. None runs forever, {PANICS} or {ARRAYS}"),
        (_, true, false) => format!("{but} or {PANICS}. No function at all {ARRAYS}"),
        (_, true, true) => format!("{but}. No function at all {PANICS} or {ARRAYS}"),
        (_, false, false) => format!("no function {ARRAYS}"),
        (_, false, true) => format!("no function {PANICS} or {ARRAYS}"),
    };
    proved.push(format!("{ASSUMING} {said}."));
    if h.functions.iter().any(|f| f.total && f.public && f.takes_code) {
        proved.push("A function that runs code that its caller gives it, such as a closure, does so as long as that code does.".into());
    }
    let calm: Vec<&String> = partial.iter().filter(|f| f.never_panics && f.public).map(|f| &f.name).collect();
    if !no_error && !calm.is_empty() {
        let panics = if calm.len() == 1 { PANICS } else { "panic (stop the program with an error)" };
        proved.push(format!("{ASSUMING} {} never {panics}.", quoted(calm)));
    }
    let every_shown = h.functions.iter().filter(|f| shows(f)).count();
    for never_panics in [true, false] {
        let (shown, others): (Vec<&HeldFunction>, Vec<&HeldFunction>) = partial.iter().filter(|f| f.never_panics == never_panics).partition(|f| shows(f));
        if !shown.is_empty() {
            let traits: BTreeSet<String> = shown.iter().filter_map(|f| f.of_trait.as_deref()?.rsplit("::").next().map(str::to_string)).collect();
            let of = if shown.len() == every_shown { String::new() } else { format!(", for {}", quoted(&shown.iter().map(|f| f.name.clone()).collect::<Vec<_>>())) };
            not_proved.push(format!("That writing a value as text, by {}{of}, {}.", quoted(&traits), open(true, never_panics)));
        }
        let named: Vec<String> = others.iter().filter(|f| f.public).map(|f| f.name.clone()).collect();
        if !named.is_empty() {
            not_proved.push(format!("That {} {}.", quoted(&named), open(named.len() == 1, never_panics)));
        }
        let inner = others.len() - named.len();
        if inner > 0 {
            not_proved.push(format!("That {inner} of the crate's inner functions {}.", open(inner == 1, never_panics)));
        }
    }
    if !h.partial_types.is_empty() {
        let derive = if h.partial_types.len() == 1 { "derives" } else { "derive" };
        not_proved.push(format!("That what {} {derive}, such as a comparison, {}.", quoted(h.partial_types.iter().map(|(n, _)| n)), open(true, h.never_panics)));
    }
}

/// Whether Rattle itself holds every function of a crate to do no input and output of its own: nothing here is `unconfined`, whatever calls something
/// that is has to be so too, and nothing is left unsettled, such as a contract on input and output. Only a method that a type derives or an impl
/// inherits needs no word of it, so a crate that is built on others, whose source is not read here, is told only when it has no such method.
fn does_no_io(h: &Held, alone: bool) -> bool {
    h.unconfined.is_empty() && h.unsettled.is_empty() && (alone || !h.takes_methods)
}

/// What the functions of a crate do, when it has no file that says what they may: `quiet` is [`does_no_io`]. Nobody calls those of a program.
fn unlimited(quiet: bool, program: bool) -> String {
    match (quiet, program) {
        (false, _) => "What the functions do beside giving their results: the crate sets them no limit.".into(),
        (true, true) => "That the functions use no heap memory. They do no IO of their own.".into(),
        (true, false) => format!("That the functions use no heap memory. They do no IO of their own, but the crate has no `{ALLOWANCES_FILE}`, so a crate that limits its own functions cannot call them."),
    }
}

/// What the functions may do besides, by the crate's own file.
fn effects(allowed: &[Allowed], proved: &mut Vec<String>, not_proved: &mut Vec<String>) {
    let open = unlimited(false, false);
    let Some(whole) = allowed.iter().find(|a| a.path.is_empty()) else { return not_proved.push(open) };
    let calls = |a: &Allowance| match a {
        Allowance::CallsNamed(c) => Some(c.clone()),
        _ => None,
    };
    let quiet = |a: &Allowed| !matches!(a.allowance, Allowance::Unrestricted | Allowance::CallsNamed(_));
    let but: Vec<&Allowed> = allowed.iter().filter(|a| !a.path.is_empty() && !quiet(a)).collect();
    let who = if but.is_empty() { "The functions".to_string() } else { format!("The functions outside {}", quoted(but.iter().map(|a| &a.path))) };
    match &whole.allowance {
        Allowance::Unrestricted => return not_proved.push(open),
        Allowance::CallsNamed(c) => proved.push(format!("{who} may use memory and make the system calls {}, and do nothing else.", quoted(c))),
        Allowance::NoMore if allowed.iter().filter(|a| quiet(a)).all(|a| a.allowance == Allowance::NoMore) => {
            proved.push(format!("{who} do nothing but give their results: they take no memory, and reach no file, network or clock."));
        }
        _ => proved.push(format!("{who} may use memory, and do nothing else: they reach no file, network or clock.")),
    }
    for a in but {
        match calls(&a.allowance) {
            Some(c) => proved.push(format!("Those in `{}` may use memory and make the system calls {}, and do nothing else.", a.path, quoted(&c))),
            None => not_proved.push(format!("What the functions in `{}` do beside giving their results: the crate sets them no limit.", a.path)),
        }
    }
}

/// The cans that a release is built on, from its report's graph.
fn relied_on(m: &Manifest, report: &ProofReport) -> Result<Vec<(String, String)>> {
    let mut wanted: Vec<&String> = m.dependencies.keys().collect();
    let mut out = BTreeMap::new();
    while let Some(name) = wanted.pop() {
        let can = report.graph.iter().find(|c| &c.name == name).ok_or_else(|| Error::new(Code::Integrity, format!("the proof report of {}@{} has no {name}, which it is built on", report.name, report.version)))?;
        if out.insert(can.name.clone(), can.version.clone()).is_none() {
            wanted.extend(can.dependencies.keys());
        }
    }
    Ok(out.into_iter().collect())
}

/// What the source of one crate of a can says is proved, and what it lets its functions do. The places are the author's, and of a program of `src/bin`
/// each name starts with that of its crate.
#[allow(clippy::type_complexity)]
fn read_one(c: &Member, sources: &BTreeMap<String, &[u8]>) -> std::result::Result<(Held, Option<Vec<Allowed>>), (Place, String)> {
    let place = |p: Place| Place { file: c.authors_path(&p.file), line: p.line };
    let read = c.files(sources).map_err(|e| (Place { file: rack_project::BINS.into(), line: 1 }, e.message))?;
    let files: BTreeMap<String, String> = read.into_iter().filter_map(|(path, data)| Some((path, String::from_utf8(data).ok()?))).collect();
    let mut held = read_held(Source { name: &c.manifest.name, files: &files, program: c.manifest.kind == "bin", tests: false }).map_err(|u| (place(u.place), u.why))?;
    let allowed = match files.get(ALLOWANCES_FILE).map(|text| read_allowances(text)) {
        None => None,
        Some(Ok(list)) => Some(list),
        Some(Err((line, why))) => {
            held.unsettled.push(rack_source::Unsettled { place: Place { file: ALLOWANCES_FILE.into(), line }, why });
            None
        }
    };
    // The tests' own allowance says nothing of the crate as it ships.
    let shipped = |a: &Allowed| a.path != "tests" || held.functions.iter().any(|f| f.name.starts_with("tests::"));
    let mut allowed = allowed.map(|l| l.into_iter().filter(shipped).collect::<Vec<_>>());
    let named = |name: &mut String| {
        if c.is_bin() {
            *name = if name.is_empty() { c.manifest.name.clone() } else { format!("{}::{name}", c.manifest.name) };
        }
    };
    for f in &mut held.functions {
        named(&mut f.name);
        f.place = place(f.place.clone());
    }
    for (name, at) in held.partial_types.iter_mut().chain(&mut held.promises) {
        named(name);
        *at = place(at.clone());
    }
    held.unsafe_code.iter_mut().chain(&mut held.unconfined).for_each(|at| *at = place(at.clone()));
    held.unsettled.iter_mut().for_each(|u| u.place = place(u.place.clone()));
    allowed.iter_mut().flatten().filter(|a| !a.path.is_empty()).for_each(|a| named(&mut a.path));
    Ok((held, allowed))
}

/// Derives what is proved of a release from its archive's files, whose digest the report names, and that report.
pub fn derive(files: &BTreeMap<String, String>, report: &ProofReport) -> Result<Derived> {
    let key = format!("{}@{}", report.name, report.version);
    let integrity = |what: String| Error::new(Code::Integrity, what).with("can", key.clone());
    let manifest = files.get(rack_project::MANIFEST_FILE).ok_or_else(|| integrity(format!("{key} has no {}", rack_project::MANIFEST_FILE)))?;
    let manifest = Manifest::parse(manifest.as_bytes()).map_err(|e| Error::wrap(Code::Integrity, e, format!("{key} has an invalid {}", rack_project::MANIFEST_FILE)))?;
    if (&manifest.name, &manifest.version) != (&report.name, &report.version) {
        return Err(integrity(format!("the archive is of {}@{}, and the proof report of {key}", manifest.name, manifest.version)));
    }
    let sources = files.iter().map(|(path, text)| (path.clone(), text.as_bytes())).collect::<BTreeMap<_, _>>();
    let w = Workspace::alone(manifest.clone(), vec![]).and_then(|w| w.unrolled(&sources)).map_err(|e| Error::wrap(Code::Integrity, e, format!("{key} is no package that rack builds")))?;
    let crates: Vec<&Member> = w.members.iter().filter(|c| c.is_built()).collect();
    let (mut held, mut allowed, mut limits) = (Held { never_panics: true, ..Held::default() }, Some(vec![]), (vec![], vec![]));
    for c in &crates {
        let (one, its) = read_one(c, &sources).map_err(|(place, why)| integrity(format!("{key} cannot be read: {}: {why}", at(&place))))?;
        let (mut may, mut may_not) = (vec![], vec![]);
        match &its {
            Some(list) => effects(list, &mut may, &mut may_not),
            None => may_not.push(unlimited(does_no_io(&one, manifest.dependencies.is_empty()), c.is_bin())),
        }
        // Of several programs each has limits of its own.
        let told = |text: String| if crates.len() == 1 { text } else { format!("In the program `{}`: {text}", c.program()) };
        limits.0.extend(may.into_iter().map(told));
        limits.1.extend(may_not.into_iter().map(told));
        allowed = allowed.zip(its).map(|(mut all, its): (Vec<Allowed>, Vec<Allowed>)| {
            all.extend(its);
            all
        });
        held.functions.extend(one.functions);
        held.partial_types.extend(one.partial_types);
        held.never_panics &= one.never_panics;
        held.promises.extend(one.promises);
        held.unsafe_code.extend(one.unsafe_code);
        held.unconfined.extend(one.unconfined);
        held.takes_methods |= one.takes_methods;
        held.unsettled.extend(one.unsettled);
    }
    let relies = relied_on(&manifest, report)?;
    let (mut proved, mut not_proved) = (Vec::new(), Vec::new());
    endings(&held, &mut proved, &mut not_proved);
    proved.extend(limits.0);
    not_proved.extend(limits.1);
    let mut places: Vec<String> = held.unsafe_code.iter().map(|p| p.file.clone()).collect();
    places.dedup();
    proved.push(if places.is_empty() { "There is no `unsafe` code.".into() } else { format!("There is `unsafe` code, in {}. It is proved as all the other code is.", quoted(&places)) });
    let checked = format_time(report.checked_at)[..10].to_string();
    Ok(Derived { name: manifest.name, version: manifest.version, archive: report.archive_sha256.clone(), toolchain: report.toolchain.id.clone(), checked, held, allowed, relies, proved, not_proved })
}

impl Derived {
    pub fn facts(&self) -> ProvedFacts {
        ProvedFacts {
            archive: self.archive.clone(),
            functions: self.held.functions.iter().filter(|f| f.public).map(|f| Contracted { name: f.name.clone(), has_contract: f.ensures }).collect(),
            unsettled: self.held.unsettled.iter().map(|u| format!("{}: {}", at(&u.place), u.why)).collect(),
        }
    }

    /// What it relies on beside the toolchain, in a sentence.
    pub fn relies_on(&self) -> Option<String> {
        let cans: Vec<String> = self.relies.iter().map(|(n, v)| format!("{n} {v}")).collect();
        match cans.len() {
            0 => None,
            1 => Some(format!("The crate {}. Its proofs were checked together with these.", cans[0])),
            _ => Some(format!("The crates {}. Their proofs were checked together with these.", listed(&cans))),
        }
    }

    /// Who checked it, when and with what.
    pub fn checked_by(&self) -> String {
        const MONTHS: [&str; 12] = ["January", "February", "March", "April", "May", "June", "July", "August", "September", "October", "November", "December"];
        let part = |from: usize, to: usize| self.checked[from..to].parse::<usize>().expect("a day is digits");
        format!("Proofs checked by the registry on {} {} {}, with Rattle toolchain {}.", part(8, 10), MONTHS[part(5, 7) - 1], part(0, 4), self.toolchain)
    }

    /// Refuses a statement that may not be shown of this release.
    pub fn check(&self, s: &Statement) -> Result<()> {
        let key = format!("{}@{}", self.name, self.version);
        let Some(r) = decide_statement(&self.facts(), &s.archive, &s.named()) else { return Ok(()) };
        let places = |names: &[String]| {
            let place = |n: &String| self.held.functions.iter().find(|f| &f.name == n).map_or(n.clone(), |f| format!("{n} ({})", at(&f.place)));
            names.iter().map(place).collect::<Vec<_>>().join(", ")
        };
        Err(Error::new(Code::Policy, match r {
            ProvedRefusal::OtherArchive => format!("the statement is of the archive {}, and that of {key} is {}: read this version's source, and write its own", s.archive, self.archive),
            ProvedRefusal::Unsettled(what) => format!("what is proved of {key} is not settled by its source: {}", what.join("; ")),
            ProvedRefusal::Unknown(n) => format!("the statement names {n}, and {key} has no public function of that path"),
            ProvedRefusal::NoContract(n) => format!("the statement says what {} gives, and that has no contract on its result: nothing is proved of it", places(&[n])),
            ProvedRefusal::Unnamed(names) => format!("the statement does not say what is proved of {}: each has a contract on its result", places(&names)),
        })
        .with("can", key))
    }
}
