//! The goal panel: what a check left of each function's goals, and what is said of the function at a place of a file.
//!
//! A function is known by its name and not by its line, so its goals stay with it while the file is edited. The source as the
//! check read it says which function each goal is of, and the source as it is now where that one is.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::SystemTime;

use crate::lies::Lies;
use rack_source::{Function, Source, Unread, read_functions};
use serde_json::{Value, json};

use crate::decide::{Answer, PanelFacts, ProofsFile, Says, Start, StartFacts, panel, start};
use crate::place;
use crate::proofs::{Beginning, Insertion, Proofs};

pub const PROOFS: &str = "proofs";
pub const LIBRARY: &str = "proofs/Lib.antt";

/// A project, or a member of a workspace.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Member {
    pub name: String,
    /// Its package, whose build script is its own.
    pub package: String,
    /// The package's folder.
    pub folder: PathBuf,
    pub lies: Lies,
    pub program: bool,
    /// The name by which it is asked for, which a program of `src/bin` may have beside its crate's.
    pub asked: String,
    pub version: String,
    pub toolchain: String,
    /// The cans and members that it names.
    pub dependencies: Vec<String>,
}

/// The crates of the project at `top`: each program of a package, and each member of a workspace. None when they cannot be told, which the check says.
pub fn members(top: &Path) -> Vec<Member> {
    let Ok(w) = rack_project::locate(top).and_then(|at| at.read()?.unrolled(top)) else { return Vec::new() };
    let dir = |folder: &str| if folder == "." { top.to_path_buf() } else { top.join(folder) };
    w.members.iter().filter(|m| m.is_built()).map(|m| Member { name: m.manifest.name.clone(), package: m.package().into(), folder: dir(&m.folder), lies: Lies::of(top, m), program: m.manifest.kind == "bin", asked: m.program().into(), version: m.manifest.version.clone(), toolchain: m.manifest.toolchain.clone(), dependencies: m.manifest.asks(rack_schema::ReadFrom::Folder).into_keys().collect() }).collect()
}

/// The texts of source files, by path.
pub type Texts = BTreeMap<PathBuf, Rc<str>>;

/// The folders of a crate that hold its sources.
const TREES: [&str; 4] = ["src", "specs", "lemmas", PROOFS];

/// How long the first check takes, which on a Mac is many times as long as on Linux.
const FIRST_CHECK: &str = if cfg!(target_os = "macos") {
    "The first check with a toolchain takes about eleven minutes, and the first with a new rack.lock four to five."
} else {
    "The first check with a toolchain or a new rack.lock takes a minute or so."
};

/// Calls `each` with every file of the members' sources on disk.
fn walk(members: &[Member], each: &mut impl FnMut(PathBuf, &fs::DirEntry)) {
    fn within(dir: &Path, each: &mut impl FnMut(PathBuf, &fs::DirEntry)) {
        for e in fs::read_dir(dir).into_iter().flatten().flatten() {
            match e.file_type() {
                Ok(kind) if kind.is_dir() => within(&e.path(), each),
                Ok(kind) if kind.is_file() => each(e.path(), &e),
                _ => {}
            }
        }
    }
    // Those of the programs of src/bin are among their package's.
    let mut folders: Vec<&PathBuf> = members.iter().map(|m| &m.folder).collect();
    folders.dedup();
    folders.into_iter().flat_map(|folder| TREES.map(|tree| folder.join(tree))).for_each(|dir| within(&dir, each));
}

/// The members' sources on disk. One that cannot be read is left out, as the check says so.
pub fn on_disk(members: &[Member]) -> Texts {
    let mut out = Texts::new();
    walk(members, &mut |path, _| {
        if let Ok(text) = fs::read_to_string(&path) {
            out.insert(path, text.into());
        }
    });
    out
}

/// What tells whether a file was written since: its time, its size and its inode.
type Stamps = BTreeMap<PathBuf, Option<(SystemTime, u64, u64)>>;

fn stamps(members: &[Member]) -> Stamps {
    let mut out = Stamps::new();
    walk(members, &mut |path, e| {
        let stamp = e.metadata().ok().and_then(|m| Some((m.modified().ok()?, m.len(), m.ino())));
        out.insert(path, stamp);
    });
    out
}

/// The members' sources as they were on disk when they were read.
#[derive(Debug)]
pub struct Disk {
    pub texts: Texts,
    stamps: Stamps,
}

impl Disk {
    pub fn read(members: &[Member]) -> Disk {
        // A file that is written in between has another stamp than this one, and is read again.
        let stamps = stamps(members);
        Disk { texts: on_disk(members), stamps }
    }

    /// Whether every file is still the one that was read.
    pub fn is_current(&self, members: &[Member]) -> bool {
        self.stamps == stamps(members)
    }
}

fn functions(m: &Member, texts: &Texts) -> Result<Vec<Function>, Unread> {
    let files = texts.iter().filter(|(p, _)| m.lies.is_source(p)).filter_map(|(p, t)| Some((m.lies.holds(p)?, t.to_string()))).collect();
    read_functions(Source { name: &m.name, files: &files, program: m.program, tests: true })
}

/// The lines of a function in its file's text.
fn text_of(m: &Member, f: &Function, texts: &Texts) -> Option<String> {
    let text = texts.get(&m.lies.at(&f.file))?;
    Some(text.lines().skip(f.lines.first - 1).take(f.lines.last + 1 - f.lines.first).collect::<Vec<_>>().join("\n"))
}

/// The function that a name of proofs/ is about: `f` itself, or `f-GOAL`. The longest that fits, and none when the source does
/// not settle that one's name.
fn function_of<'a>(name: &str, functions: &'a [Function]) -> Option<&'a Function> {
    let of = |f: &Function| f.name.clone().unwrap_or_else(|| f.id.clone());
    let fits = functions.iter().filter(|f| name.strip_prefix(&of(f)).is_some_and(|rest| rest.is_empty() || rest.starts_with('-')));
    fits.max_by_key(|f| of(f).len()).filter(|f| f.name.is_some())
}

/// An open goal, in the compiler's words.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Goal {
    /// The name of its answer in proofs/: that of what the error is about, and the goal's.
    answer: String,
    name: String,
    line: Option<usize>,
    statement: String,
    names: String,
    why: String,
    known: String,
    cut: bool,
    start: Option<String>,
}

impl Goal {
    /// What the goal's error is about: a function, or a closure or a function in one.
    fn of(&self) -> &str {
        self.answer.strip_suffix(&self.name).and_then(|of| of.strip_suffix('-')).unwrap_or(&self.answer)
    }

    /// Whether what proofs/ declares under a name is this goal's proof: its own, or that of all its function's goals.
    fn is_answered_by(&self, name: &str) -> bool {
        name == self.answer || name == self.of() || name.strip_suffix("-by_hand") == Some(self.of())
    }
}

/// An error of a check.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Failure {
    file: Option<PathBuf>,
    line: usize,
    message: String,
    goals: Vec<Goal>,
    more_goals: u64,
    advice: String,
}

impl Failure {
    fn read(f: &Value, top: &Path) -> Failure {
        let text = |v: &Value, name: &str| v[name].as_str().unwrap_or("").to_string();
        let message = text(f, "message");
        let of = message.strip_prefix('`').and_then(|m| m.split_once("` has goals")).map(|(f, _)| f.to_string());
        let goal = |g: &Value| {
            let name = text(g, "name");
            Goal {
                answer: of.as_ref().map_or(name.clone(), |f| format!("{f}-{name}")),
                name,
                line: g["line"].as_u64().map(|l| l as usize),
                statement: text(g, "statement"),
                names: text(g, "names"),
                why: text(g, "why"),
                known: text(g, "known"),
                cut: g["cut"] == true,
                start: g["start"].as_str().map(str::to_string),
            }
        };
        let mut goals: Vec<Goal> = f["goals"].as_array().into_iter().flatten().map(goal).collect();
        // Each has what the ones before it do not.
        for i in 1..goals.len() {
            let (before, g) = (goals[i - 1].known.clone(), &mut goals[i]);
            g.known = [before, std::mem::take(&mut g.known)].into_iter().filter(|k| !k.is_empty()).collect::<Vec<_>>().join("\n");
        }
        for i in 1..goals.len() {
            goals[i].cut |= goals[i - 1].cut;
        }
        // Beside the source line that the compiler draws, it may say what is known at a hole.
        let rest = text(f, "text");
        let drawn = |l: &&str| l.split_once('|').is_some_and(|(n, _)| n.trim().chars().all(|c| c.is_ascii_digit()));
        let rest: Vec<&str> = rest.lines().skip_while(drawn).collect();
        let indent = rest.iter().filter(|l| !l.trim().is_empty()).map(|l| l.len() - l.trim_start_matches(' ').len()).min().unwrap_or(0);
        let rest = rest.iter().map(|l| l.get(indent..).unwrap_or("")).collect::<Vec<_>>().join("\n");
        // What rack itself says of the cause comes before the compiler's words: before its advice where it lists goals, which stand by themselves.
        let after = |note: String, said: String| [note, said].into_iter().filter(|t| !t.is_empty()).collect::<Vec<_>>().join("\n");
        let said = if rest.trim().is_empty() { message.clone() } else { format!("{message}\n{rest}") };
        let (message, advice) = if goals.is_empty() { (after(text(f, "note"), said), text(f, "advice")) } else { (said, after(text(f, "note"), text(f, "advice"))) };
        Failure {
            file: f["file"].as_str().map(|p| top.join(p)),
            line: f["line"].as_u64().unwrap_or(1) as usize,
            message,
            goals,
            more_goals: f["moreGoals"].as_u64().unwrap_or(0),
            advice,
        }
    }
}

/// What a check left: its answer, and the sources that it read.
pub struct Checked {
    answer: Answer,
    compiled: bool,
    /// Why the project is not checked.
    notice: String,
    failures: Vec<Failure>,
    more: bool,
    /// The log that has all that the check said.
    log: Option<String>,
    unreached: Vec<PathBuf>,
    members: Vec<Member>,
    texts: Texts,
    /// Each member's functions, by its folder.
    functions: BTreeMap<PathBuf, Vec<Function>>,
}

impl Checked {
    /// What the last record of a check says, of the sources `texts`.
    pub fn new(record: &Value, top: &Path, answer: Answer, notice: String, unreached: Vec<PathBuf>, members: Vec<Member>, texts: Texts) -> Checked {
        let (error, details) = (&record["error"], &record["error"]["details"]);
        let functions = members.iter().map(|m| (m.lies.dir.clone(), functions(m, &texts).unwrap_or_default())).collect();
        let failures = if answer == Answer::Failed { details["failures"].as_array().into_iter().flatten().map(|f| Failure::read(f, top)).collect() } else { vec![] };
        Checked { answer, compiled: error["code"] != "BUILD_FAILED", notice, failures, more: !details["moreFailures"].is_null(), log: details["log"].as_str().map(str::to_string), unreached, members, texts, functions }
    }

    /// Where a person finds all that the check said.
    fn whole(&self) -> &str {
        self.log.as_deref().unwrap_or("the check's log, which `rack path log` finds")
    }

    fn function(&self, m: &Member, id: &str) -> Option<&Function> {
        self.functions.get(&m.lies.dir)?.iter().find(|f| f.id == id)
    }

    /// The failures of a function that are in its own lines.
    fn within<'a>(&'a self, m: &Member, f: &Function) -> impl Iterator<Item = &'a Failure> {
        let (file, lines) = (m.lies.at(&f.file), f.lines);
        self.failures.iter().filter(move |x| x.file.as_ref() == Some(&file) && (lines.first..=lines.last).contains(&x.line))
    }

    /// The errors in what proofs/ declares for a function, each with the name declared.
    fn in_proofs<'a>(&'a self, m: &'a Member, f: &'a Function) -> impl Iterator<Item = (String, &'a Failure)> {
        self.failures.iter().filter_map(move |x| {
            let file = x.file.as_ref().filter(|p| p.starts_with(m.lies.dir.join(PROOFS)))?;
            let read = Proofs::read(self.texts.get(file)?);
            let name = &read.at(x.line as u32)?.name;
            (function_of(name, self.functions.get(&m.lies.dir)?)?.id == f.id).then(|| (name.clone(), x))
        })
    }
}

/// The goals of a function as they were last listed, with its text then.
#[derive(Debug, Clone)]
struct LastSeen {
    text: String,
    goals: BTreeMap<String, Goal>,
}

/// The sources of a project as they are now.
pub struct Now {
    pub members: Vec<Member>,
    pub texts: Texts,
    functions: BTreeMap<PathBuf, Rc<Result<Vec<Function>, Unread>>>,
    /// The files of proofs/.
    proofs: BTreeMap<PathBuf, Rc<Proofs>>,
}

impl Now {
    /// The members' sources `disk`, but the files that are `open` as they are there. What did not change since `before` is not
    /// read again: a person types while this is asked for.
    pub fn new(members: Vec<Member>, disk: &Texts, open: &Texts, before: Option<Now>) -> Now {
        let in_trees = |p: &Path| members.iter().any(|m| p.strip_prefix(&m.folder).is_ok_and(|rest| TREES.iter().any(|tree| rest.starts_with(tree))));
        let mut texts = disk.clone();
        texts.extend(open.iter().filter(|(p, _)| in_trees(p)).map(|(p, t)| (p.clone(), t.clone())));
        let same = |was: &Texts, p: &Path| was.get(p) == texts.get(p);
        let functions = members.iter().map(|m| {
            let of = |all: &Texts| all.iter().filter(|(p, _)| m.lies.is_source(p)).map(|(p, t)| (p.clone(), t.clone())).collect::<Texts>();
            let kept = before.as_ref().filter(|b| b.members.contains(m) && of(&b.texts) == of(&texts)).and_then(|b| b.functions.get(&m.lies.dir).cloned());
            (m.lies.dir.clone(), kept.unwrap_or_else(|| Rc::new(functions(m, &texts))))
        });
        let functions = functions.collect();
        let is_proofs = |p: &Path| p.extension().is_some_and(|e| e == "antt") && members.iter().any(|m| p.starts_with(m.lies.dir.join(PROOFS)));
        let proofs = texts.iter().filter(|(p, _)| is_proofs(p)).map(|(p, t)| {
            let kept = before.as_ref().filter(|b| same(&b.texts, p)).and_then(|b| b.proofs.get(p).cloned());
            (p.clone(), kept.unwrap_or_else(|| Rc::new(Proofs::read(t))))
        });
        let proofs = proofs.collect();
        Now { members, texts, functions, proofs }
    }

    fn member(&self, file: &Path) -> Option<&Member> {
        self.members.iter().filter(|m| file.starts_with(&m.lies.dir)).max_by_key(|m| m.lies.dir.components().count())
    }

    /// The function at a line, from 1, of a source file, or the one that is proved at a line of a file of proofs/.
    fn at(&self, file: &Path, line: usize) -> At<'_> {
        let Some(m) = self.member(file) else { return At::None };
        let functions = match &*self.functions[&m.lies.dir] {
            Ok(all) => all,
            Err(why) => return At::Unread(m, why),
        };
        let found = match self.proofs.get(file) {
            Some(p) => p.at(line as u32).and_then(|d| function_of(&d.name, functions)),
            None => functions.iter().find(|f| m.lies.at(&f.file) == file && (f.lines.first..=f.lines.last).contains(&line)),
        };
        found.map_or(At::None, |f| At::Function(m, f))
    }

    /// Where proofs/ proves a function: each file with the lines of a declaration and its name.
    fn proofs_of(&self, m: &Member, f: &Function) -> Vec<(&PathBuf, u32, &str)> {
        let Ok(functions) = &*self.functions[&m.lies.dir] else { return vec![] };
        let own = self.proofs.iter().filter(|(p, _)| p.starts_with(m.lies.dir.join(PROOFS)));
        own.flat_map(|(p, read)| read.declared.iter().map(move |d| (p, d)))
            .filter(|(p, d)| (d.answers() || Some(&d.name) == f.name.as_ref() || p.starts_with(m.lies.dir.join("proofs/Invariants")) || p.ends_with("proofs/Invariants.antt")) && function_of(&d.name, functions).is_some_and(|of| of.id == f.id))
            .map(|(p, d)| (p, d.first, d.name.as_str()))
            .collect()
    }

    /// Where proofs/ has an answer to a goal, by the goal's own name or the function's.
    fn answer(&self, m: &Member, goal: &Goal) -> Option<(&PathBuf, u32)> {
        let own = self.proofs.iter().filter(|(p, _)| p.starts_with(m.lies.dir.join(PROOFS)));
        // An invariant has the function's name too, and answers no goal.
        let answers = own.filter(|(p, _)| !p.ends_with("proofs/Invariants.antt") && !p.starts_with(m.lies.dir.join("proofs/Invariants")));
        answers.flat_map(|(p, read)| read.declared.iter().map(move |d| (p, d))).find(|(_, d)| goal.is_answered_by(&d.name)).map(|(p, d)| (p, d.first))
    }

    /// Where a function's proofs are, or a proof's function, as the protocol names places.
    pub fn proofs_at(&self, file: &Path, line: usize) -> Vec<Value> {
        match self.at(file, line) {
            At::Function(m, f) if !self.proofs.contains_key(file) => self.proofs_of(m, f).into_iter().map(|(p, line, _)| self.location(p, line as usize)).collect(),
            _ => vec![],
        }
    }

    pub fn function_at(&self, file: &Path, line: usize) -> Vec<Value> {
        match self.at(file, line) {
            At::Function(m, f) if self.proofs.contains_key(file) => vec![self.location(&m.lies.at(&f.file), f.line)],
            _ => vec![],
        }
    }

    fn location(&self, file: &Path, line: usize) -> Value {
        let text = self.texts.get(file).map_or("", |t| t);
        json!({"uri": place::uri_of(file), "range": place::range(text, line as u32, None)})
    }
}

enum At<'a> {
    Function(&'a Member, &'a Function),
    None,
    /// The member's source does not read.
    Unread(&'a Member, &'a Unread),
}

/// Where the start of a proof is written, or why it is not.
pub enum Starting {
    /// It is there already, at this line, from 1, of this file.
    There(PathBuf, usize),
    Refused(String),
    Write { file: PathBuf, new: bool, insertions: Vec<Insertion> },
}

/// What a project's checks left for the panel.
#[derive(Default)]
pub struct Goals {
    last: Option<Rc<Checked>>,
    /// The check whose answer a file still shows, where it did not take the last one's.
    kept: BTreeMap<PathBuf, Option<Rc<Checked>>>,
    seen: BTreeMap<(PathBuf, String), LastSeen>,
    /// The function that was last shown, for a source that does not read for now.
    shown: Option<(PathBuf, String)>,
}

/// The parts of a panel that the protocol's answer has beside its state.
struct Shown<'a> {
    can_edit: bool,
    goals: Vec<Value>,
    text: Vec<String>,
    checked: Option<&'a Checked>,
}

impl Goals {
    /// Takes what a check left. The files in `left` did not take its answer, as with their marks.
    pub fn take(&mut self, checked: Checked, left: BTreeSet<PathBuf>) {
        let before = self.last.take();
        self.kept.retain(|file, _| left.contains(file));
        for file in left {
            self.kept.entry(file).or_insert_with(|| before.clone());
        }
        match checked.answer {
            Answer::Passed => self.seen.clear(),
            Answer::NotChecked => {}
            Answer::Failed => self.remember(&checked),
        }
        self.last = Some(Rc::new(checked));
    }

    /// Keeps the goals listed, since the compiler lists one no more once it has an answer, right or not.
    fn remember(&mut self, checked: &Checked) {
        for m in &checked.members {
            for f in checked.functions.get(&m.lies.dir).into_iter().flatten() {
                let Some(text) = text_of(m, f, &checked.texts) else { continue };
                let key = (m.lies.dir.clone(), f.id.clone());
                let listed: Vec<Goal> = checked.within(m, f).flat_map(|x| x.goals.iter().cloned()).collect();
                match self.seen.get_mut(&key) {
                    Some(seen) if seen.text == text => seen.goals.extend(listed.into_iter().map(|g| (g.answer.clone(), g))),
                    _ if listed.is_empty() => {
                        self.seen.remove(&key);
                    }
                    _ => {
                        self.seen.insert(key, LastSeen { text, goals: listed.into_iter().map(|g| (g.answer.clone(), g)).collect() });
                    }
                }
            }
        }
    }

    /// The check whose answer a file shows.
    fn of(&self, file: &Path) -> Option<&Checked> {
        self.kept.get(file).unwrap_or(&self.last).as_deref()
    }

    /// Finds a goal by the name of its answer, with the function that it is of now.
    fn find<'a>(&'a self, now: &'a Now, file: &Path, answer: &str) -> Option<(&'a Member, &'a Function, &'a Goal)> {
        let m = now.member(file)?;
        let checked = self.of(file)?;
        (*now.functions[&m.lies.dir]).as_ref().ok()?.iter().filter(|f| m.lies.at(&f.file) == file).find_map(|f| {
            let as_read = checked.function(m, &f.id)?;
            let goal = checked.within(m, as_read).flat_map(|x| &x.goals).find(|g| g.answer == answer)?;
            Some((m, f, goal))
        })
    }

    fn unedited(checked: &Checked, now: &Now, m: &Member, f: &Function) -> bool {
        checked.function(m, &f.id).is_some_and(|r| text_of(m, r, &checked.texts) == text_of(m, f, &now.texts))
    }

    fn starting(&self, now: &Now, checked: &Checked, m: &Member, f: &Function, goal: &Goal) -> Starting {
        let there = now.answer(m, goal);
        let read = goal.start.as_deref().and_then(|s| Beginning::read(s, &goal.answer));
        let file = m.lies.dir.join(LIBRARY);
        let library = now.proofs.get(&file).map_or(ProofsFile::Absent, |p| p.as_library());
        // One that is there and does not read as text is no absent one.
        let library = if library == ProofsFile::Absent && fs::symlink_metadata(&file).is_ok() { ProofsFile::Declares } else { library };
        let refused = |why: &str| Starting::Refused(why.into());
        if !m.lies.takes_proofs() {
            return refused(&format!("a program of one file has no proofs. Move it to src/bin/{0}/main.rt: its proofs then go to src/bin/{0}/proofs/", m.asked));
        }
        let decided = start(StartFacts { answered: there.is_some(), known: read.is_some(), as_read: Self::unedited(checked, now, m, f), file: library });
        match (decided, there, read) {
            (Start::ShowAnswer, Some((file, line)), _) => Starting::There(file.clone(), line as usize),
            (Start::WriteNewFile | Start::WriteBelowHeader | Start::WriteWithHeader, _, Some(start)) => {
                match start.insertions(now.texts.get(&file).map_or("", |t| t)) {
                    Some(insertions) => Starting::Write { file, new: decided == Start::WriteNewFile, insertions },
                    None => refused("the comments of proofs/Lib.antt leave no line for it. Copy the start, and place it yourself"),
                }
            }
            (Start::RefuseEdited, ..) => refused("the function was edited since the check: save, and start from what the next one says"),
            (Start::RefuseDeclares, ..) => refused("proofs/Lib.antt has more than imports, and does not take the target as a file that answers goals has to: it needs `mod proofs ⦃this_target : ThisTarget⦄ where` with all else at the first column below it, which would change what it declares. Copy the start, and place it yourself"),
            _ if goal.start.is_some() => refused("the compiler's text for the start is not of the form that rack knows. Copy it, and place it yourself"),
            _ => refused("the compiler gives the start of one goal at a time: this one's comes once the goal that has one is answered"),
        }
    }

    /// Where the start of the proof `answer`, of a function of `file`, is written.
    pub fn start(&self, now: &Now, file: &Path, answer: &str) -> Starting {
        match (self.find(now, file, answer), self.of(file)) {
            (Some((m, f, goal)), Some(checked)) => self.starting(now, checked, m, f, goal),
            _ => Starting::Refused(format!("the last check lists no open goal {answer}")),
        }
    }

    /// The names of the goals of the function at a line whose proof can be started.
    pub fn startable(&self, now: &Now, file: &Path, line: usize) -> Vec<(PathBuf, String)> {
        let At::Function(m, f) = now.at(file, line) else { return vec![] };
        let source = m.lies.at(&f.file);
        let Some((checked, as_read)) = self.of(&source).and_then(|c| Some((c, c.function(m, &f.id)?))) else { return vec![] };
        let goals = checked.within(m, as_read).flat_map(|x| &x.goals);
        goals.filter(|g| matches!(self.starting(now, checked, m, f, g), Starting::Write { .. })).map(|g| (source.clone(), g.answer.clone())).collect()
    }

    /// What the panel shows for a line, from 1, of a file.
    pub fn panel(&mut self, now: &Now, file: &Path, line: usize, checking: bool, can_edit: bool) -> Value {
        let (m, f, unread) = match now.at(file, line) {
            At::Function(m, f) => {
                self.shown = Some((m.lies.dir.clone(), f.id.clone()));
                (m, f.clone(), None)
            }
            At::None => return self.no_function(now, file, checking),
            // The function shown stays, as the check read it, while its file does not read.
            At::Unread(m, why) => {
                let last = self.shown.as_ref().filter(|(dir, _)| *dir == m.lies.dir).and_then(|(_, id)| self.last.as_ref()?.function(m, id));
                match last {
                    Some(f) => (m, f.clone(), Some(why)),
                    None => return nothing("unreadable", vec![format!("rack cannot read {}:{}: {}", why.place.file, why.place.line, why.why)], checking),
                }
            }
        };
        let source = m.lies.at(&f.file);
        let checked = self.of(&source);
        let as_read = checked.and_then(|c| Some((c, c.function(m, &f.id)?)));
        let edited = checked.is_some_and(|c| c.answer != Answer::NotChecked) && (unread.is_some() || !checked.is_some_and(|c| Self::unedited(c, now, m, &f)));
        let elsewhere = !edited && checked.is_some_and(|c| now.texts != c.texts);
        let listed: Vec<&Failure> = as_read.iter().flat_map(|(c, r)| c.within(m, r)).collect();
        let goals: Vec<&Goal> = listed.iter().flat_map(|x| &x.goals).collect();
        let faulty: Vec<(String, &Failure)> = as_read.iter().flat_map(|(c, r)| c.in_proofs(m, r)).collect();
        let reached = !checked.is_some_and(|c| c.unreached.iter().any(|dir| source.starts_with(dir)));
        let says = panel(PanelFacts {
            checked: checked.is_some(),
            answer: checked.map_or(Answer::NotChecked, |c| c.answer),
            reached,
            compiled: checked.is_none_or(|c| c.compiled),
            listed: !goals.is_empty(),
            proof_faulty: !faulty.is_empty(),
            current: !edited && !elsewhere,
        });
        // What the function has beside its goals.
        // Nothing says that a goal's line is one of its function's: one that has no place in the file now is given none.
        let shift = |line: usize| as_read.filter(|_| !edited).and_then(|(_, r)| (line + f.lines.first).checked_sub(r.lines.first)).filter(|line| *line > 0);
        let here = |line: Option<usize>| line.and_then(shift).map(|line| now.location(&source, line));
        let seen = self.seen.get(&(m.lies.dir.clone(), f.id.clone()));
        let last_seen: Vec<&Goal> = seen.iter().flat_map(|s| s.goals.values()).filter(|g| faulty.iter().any(|(name, _)| g.is_answered_by(name)) && !goals.iter().any(|o| o.answer == g.answer)).collect();

        let mut text = vec![format!("{} · {}:{}", f.name.as_deref().unwrap_or(&f.shown), f.file, f.line)];
        if checking {
            text.push("Checking…".into());
        }
        if let Some(why) = unread {
            text.push(format!("From before your edit: rack cannot read {}:{}: {}", why.place.file, why.place.line, why.why));
        } else if edited && says != Says::NoneBeforeEdit {
            text.push("From before your edit. Save to check again.".into());
        } else if elsewhere && matches!(says, Says::OpenGoals | Says::ProofFails | Says::NoneListed) {
            text.push("Something else was edited since the check. Save to check again.".into());
        }
        let first = checked.and_then(|c| c.failures.first().map(|x| (c, x)));
        let place = |x: &Failure| x.file.as_ref().map(|p| format!("{}:{}", p.strip_prefix(&m.lies.dir).unwrap_or(p).display(), x.line));
        let elsewhere_failed = || first.map(|(_, x)| format!("{}: {}", place(x).unwrap_or_else(|| "The check failed".into()), x.message)).unwrap_or_default();
        text.push(match says {
            Says::NotCheckedYet => format!("Not checked yet. {FIRST_CHECK}"),
            Says::NotChecked => format!("Not checked: {}", checked.map_or("", |c| &c.notice)),
            Says::NotReached => {
                let of = first.and_then(|(c, x)| c.members.iter().filter(|o| x.file.as_ref().is_some_and(|p| p.starts_with(&o.lies.dir))).max_by_key(|o| o.lies.dir.components().count()));
                format!("Not checked: the check ended at the errors of {}. Mend those first.", of.map_or("another member of the workspace", |o| &o.name))
            }
            Says::OpenGoals if goals.len() == 1 => "1 open goal".into(),
            Says::OpenGoals => format!("{} open goals", goals.len()),
            Says::ProofFails => "Its proof does not check.".into(),
            Says::DoesNotCompile => format!("Its goals are not known: the code does not compile.\n{}", elsewhere_failed()),
            Says::NoneListed => format!("rack check listed no goal here, but it failed, and an error can hide goals.\n{}", elsewhere_failed()),
            Says::NoneBeforeEdit => "No goal was open before your edit. Save to check again.".into(),
            Says::NoOpenGoal => "No open goal. A check is not a build: `rack build` checks every proof.".into(),
        });
        let message = text[1..].join("\n");
        let more: u64 = listed.iter().map(|x| x.more_goals).sum();

        let mut shown = Shown { can_edit, goals: vec![], text: vec![], checked };
        for g in &goals {
            self.show_goal(&mut shown, now, m, &f, g, here(g.line), false);
        }
        if more > 0 {
            shown.text.push(format!("{more} more open goals are in {}.", checked.map_or("the check's log", Checked::whole)));
        }
        let mut errors = Vec::new();
        for (x, name) in faulty.iter().map(|(name, x)| (*x, Some(name))).chain(listed.iter().filter(|x| x.goals.is_empty()).map(|x| (*x, None))) {
            let at = match (&x.file, name) {
                // The place is right while its file is as it was read.
                (Some(p), Some(_)) if checked.is_some_and(|c| c.texts.get(p) == now.texts.get(p)) => Some(now.location(p, x.line)),
                (_, None) => here(Some(x.line)),
                _ => None,
            };
            shown.text.push(format!("{}: {}", place(x).unwrap_or_default(), x.message));
            errors.push(json!({"message": x.message, "place": place(x), "proof": name, "location": at}));
        }
        for g in last_seen {
            self.show_goal(&mut shown, now, m, &f, g, here(g.line), true);
        }
        let advice: Vec<&str> = listed.iter().map(|x| x.advice.as_str()).filter(|a| !a.is_empty()).collect();
        shown.text.extend(advice.iter().map(|a| a.to_string()));
        let proofs: Vec<Value> = now
            .proofs_of(m, &f)
            .into_iter()
            .map(|(p, line, name)| {
                shown.text.push(format!("Proof {name} · {}:{line}", p.strip_prefix(&m.lies.dir).unwrap_or(p).display()));
                json!({"name": name, "location": now.location(p, line as usize)})
            })
            .collect();
        text.append(&mut shown.text);
        // The goal nearest the line asked for, which a panel shows open.
        let nearest = (0..shown.goals.len()).min_by_key(|i| {
            let at = shown.goals[*i]["location"]["range"]["start"]["line"].as_u64();
            at.filter(|_| source == file).map_or(u64::MAX, |l| (l + 1).abs_diff(line as u64))
        });
        json!({
            "state": state(says),
            "message": message,
            "checking": checking,
            "edited": edited,
            "editedElsewhere": elsewhere,
            "function": {"name": f.name.as_deref().unwrap_or(&f.shown), "location": now.location(&source, f.line)},
            "goals": shown.goals,
            "nearest": nearest,
            "moreGoals": more,
            "log": checked.and_then(|c| c.log.as_ref()),
            "errors": errors,
            "advice": advice.join("\n\n"),
            "proofs": proofs,
            "functions": [],
            "rendered": text.join("\n\n"),
        })
    }

    #[allow(clippy::too_many_arguments)]
    fn show_goal(&self, shown: &mut Shown, now: &Now, m: &Member, f: &Function, g: &Goal, location: Option<Value>, last_seen: bool) {
        let (mut can, mut why_not, mut there) = (false, None::<String>, None);
        if !last_seen && let Some(checked) = shown.checked {
            match self.starting(now, checked, m, f, g) {
                Starting::Write { .. } if shown.can_edit => can = true,
                Starting::Write { .. } => why_not = Some("this editor does not take edits from a language server. Copy the start".into()),
                Starting::Refused(why) => why_not = Some(why),
                // The compiler lists a goal that has an answer only when it did not take that for one.
                Starting::There(file, line) => {
                    why_not = Some(if checked.texts.get(&file) == now.texts.get(&file) {
                        "proofs/ declares its answer, and the compiler did not take that for one: it is not `pub`, or `proofs/Lib.antt` does not export it, or it has another type".into()
                    } else {
                        "proofs/ has an answer to it since the check: save to check again".to_string()
                    });
                    there = Some(now.location(&file, line));
                }
            }
        }
        let mut text = vec![format!("goal {}{}", g.answer, if last_seen { ", as it was last open" } else { "" })];
        text.push(indented(&g.statement));
        text.extend((!g.names.is_empty()).then(|| indented(&format!("where {}", g.names))));
        text.extend((!g.why.is_empty()).then(|| format!("  why it is open:\n{}", indented(&indented(&g.why)))));
        text.extend((!g.known.is_empty()).then(|| format!("  what is known:\n{}", indented(&indented(&g.known)))));
        text.extend(g.start.as_ref().filter(|_| !last_seen).map(|s| format!("  a start for proofs/:\n{}", indented(&indented(s)))));
        if let (Some(at), Some(why)) = (&there, &why_not) {
            let line = at["range"]["start"]["line"].as_u64().unwrap_or(0) + 1;
            let file = at["uri"].as_str().and_then(place::path_of).unwrap_or_default();
            text.push(indented(&format!("{why}\n{}:{line}", file.strip_prefix(&m.lies.dir).unwrap_or(&file).display())));
        }
        shown.text.push(text.join("\n"));
        shown.goals.push(json!({
            "name": g.name, "answer": g.answer, "statement": g.statement, "names": g.names, "why": g.why, "known": g.known, "cut": g.cut,
            "lastSeen": last_seen, "location": location, "start": g.start.as_ref().filter(|_| !last_seen), "canStart": can, "whyNot": why_not, "answered": there,
        }));
    }

    /// What is shown where no function is: those of the file that have open goals.
    fn no_function(&self, now: &Now, file: &Path, checking: bool) -> Value {
        let mut functions = Vec::new();
        let mut text = vec!["No function here.".to_string()];
        let mut listed = Vec::new();
        if let (Some(m), Some(checked)) = (now.member(file), self.of(file)) {
            for f in now.functions[&m.lies.dir].as_ref().iter().flatten().filter(|f| m.lies.at(&f.file) == file) {
                let goals = checked.function(m, &f.id).map_or(0, |r| checked.within(m, r).map(|x| x.goals.len()).sum());
                if goals > 0 {
                    let name = f.name.as_deref().unwrap_or(&f.shown);
                    listed.push(format!("{name} · {}:{} · {goals} open", f.file, f.line));
                    functions.push(json!({"name": name, "goals": goals, "location": now.location(file, f.line)}));
                }
            }
            if checked.answer == Answer::NotChecked {
                text.push(format!("Not checked: {}", checked.notice));
            } else if checked.more {
                text.push(format!("The check found more failures than it lists. All are in {}.", checked.whole()));
            }
        }
        let mut v = nothing("noFunction", text.clone(), checking);
        text.extend(listed);
        v["rendered"] = text.join("\n\n").into();
        v["functions"] = functions.into();
        v
    }
}

fn indented(text: &str) -> String {
    text.lines().map(|l| format!("  {l}")).collect::<Vec<_>>().join("\n")
}

/// The answer for a place that has no function to tell of.
pub fn nothing(state: &str, text: Vec<String>, checking: bool) -> Value {
    json!({"state": state, "message": text.join("\n"), "checking": checking, "edited": false, "editedElsewhere": false, "function": null, "goals": [], "nearest": null, "moreGoals": 0, "log": null, "errors": [], "advice": "", "proofs": [], "functions": [], "rendered": text.join("\n\n")})
}

fn state(s: Says) -> &'static str {
    match s {
        Says::NotCheckedYet => "notCheckedYet",
        Says::NotChecked => "notChecked",
        Says::NotReached => "notReached",
        Says::OpenGoals => "openGoals",
        Says::ProofFails => "proofFails",
        Says::DoesNotCompile => "doesNotCompile",
        Says::NoneListed => "noneListed",
        Says::NoneBeforeEdit => "noneBeforeEdit",
        Says::NoOpenGoal => "noOpenGoal",
    }
}
