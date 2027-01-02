//! What `rack lock` asks the compiler: which libraries of the toolchain each crate needs beside `std`. It runs the step that reads every body
//! and proves nothing, on what the crate is given so far, and gives it what the compiler then says is missing. No reading of rack's own says it, since
//! a macro, a `*` or a file's place decides what a name means, and the compiler alone follows them all.
//!
//! The compiler reads the interfaces of the crates below. Bazel has built none when a lock is made, so they are made here, each can's with the
//! libraries that its own BUILD.bazel gives it. Everything is run in the sandbox, as a build is.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use rack_bazel::{Confine, GIVEN_PATH, SCRATCH_PATH, Spec, TOOLCHAIN_PATH, Tree};
use rack_failure::{Code, Error, Result};
use rack_project::ask::Answer;
use rack_project::{Asked, Given, Member, RAN_OUT, RAN_SAID, SCRIPT_FILE, Workspace, ask};
use rack_schema::{LIBRARIES, Libraries, LockedCan, ReadFrom};
use rack_toolchain::Installed;
use rack_transport::Cancel;

use crate::archive::{Cans, temp_dir};
use crate::consumer::Env;
use crate::staged::Staged;

/// What the compiler asked for.
#[derive(Debug, Default)]
pub(crate) struct Found {
    /// What each crate is given, by its name.
    pub given: BTreeMap<String, Given>,
    /// The crates that do not compile yet, each with what the compiler says first. They keep what they had.
    pub unfinished: Vec<(String, String)>,
    /// Those that cannot be read before a build script has run, their own or one below them. A build asks for them again once it has.
    pub waiting: Vec<String>,
    /// Those that seem to name a library, with a toolchain that cannot be asked.
    pub unasked: Vec<String>,
    /// The compiler was asked.
    pub by_compiler: bool,
}

/// Where the interfaces that a run makes lie in the scratch, and those of earlier runs among what is given.
const MADE: &str = "made";
/// What the compiler said of each step, by its number.
const SAID: &str = "said";

/// The end of the name of an interface, and that of what other crates' code needs of the crate.
const ENDS: [&str; 2] = ["rti", "rtc"];

/// What the compiler runs in.
pub(crate) enum Runs<'a> {
    /// The sandbox of a build, for which the toolchain was checked.
    In(&'a dyn Confine),
    /// A sandbox that is made only if there is something to ask, which there is not where no crate names a library but std. `whole` says that the toolchain's files
    /// were checked; else they are first, since the compiler reads and runs them.
    WhenNeeded { e: &'a Env<'a>, whole: bool },
}

/// Asks for each member of this workspace, which `st` stages and which is unrolled. `graph` are the cans below them, whose archives `st` can unpack.
pub(crate) fn asked(cancel: &Cancel, runs: Runs, st: &Staged, workspace: &Workspace, inst: &Installed, graph: &[LockedCan], cans: &Cans) -> Result<Found> {
    let mut crates = Vec::new();
    for name in &workspace.order {
        let m = workspace.by_name(name).expect("the order holds the members' names");
        crates.push(Crate { files: m.files(&st.top)?, script: read_script(st, m)?, had: m.shows(&st.top)?.given, member: m });
    }
    let mut found = Found::default();
    for c in &crates {
        let of_proofs = Given::imported(&c.files);
        found.given.insert(c.member.manifest.name.clone(), of_proofs);
    }
    let temp = temp_dir(&st.state, "asking-").map_err(|e| Error::wrap(Code::Io, e, "cannot make a folder to ask the compiler in"))?;
    let result = (|| {
        fs::create_dir_all(temp.join("input")).map_err(|e| Error::wrap(Code::Io, e, "cannot lay out the crates"))?;
        let mut unpacked = false;
        let mut unpack = || -> Result<()> {
            if !std::mem::replace(&mut unpacked, true) {
                for can in graph {
                    st.unpack(st.release(&can.name)?, &temp.join("input").join(&can.name))?;
                }
            }
            Ok(())
        };
        // A macro of a can may write a name into the crate that calls it.
        let mut from_below = false;
        if crates.iter().any(|c| c.member.asks().keys().any(|n| cans.contains_key(n))) {
            unpack()?;
            from_below = writes_a_library(&temp.join("input"))?;
        }
        let asks = |c: &Crate| from_below || c.script.is_some() || c.files.iter().any(|(path, text)| path.starts_with("src/") && names_a_library(text));
        let macros = crates.iter().any(|c| c.files.iter().any(|(_, text)| writes(text)));
        if !crates.iter().any(|c| macros || asks(c)) {
            return Ok(());
        }
        unpack()?;
        let Some(library) = Library::of(st, inst)? else {
            return keep(&crates, inst, &mut found);
        };
        let made;
        let s = match runs {
            Runs::In(s) => s,
            Runs::WhenNeeded { e, whole } => {
                if !whole {
                    inst.verify(cancel)?;
                }
                made = (e.sandbox)()?;
                &*made
            }
        };
        let mut run = Run { cancel, s, st, library: &library, cans, temp: &temp, runs: 0, made: BTreeSet::new() };
        found.by_compiler = true;
        run.interfaces_of(graph, cans)?;
        for c in &crates {
            run.ask_for(workspace, c, &mut found)?;
        }
        Ok(())
    })();
    let _ = rack_project::remove_tree(&temp);
    result.map(|()| found)
}

/// With a toolchain that has no interfaces of its library to read, which is one from before 0.33, nothing can be asked: each crate keeps what it has of
/// what the toolchain has. A source that seems to name another library is told of, or refused where the toolchain has none of that name.
fn keep(crates: &[Crate], inst: &Installed, found: &mut Found) -> Result<()> {
    let has = inst.names()?.crates;
    let there: Libraries = LIBRARIES.iter().filter(|l| has.contains(l.name)).filter_map(|l| Libraries::named(l.name)).collect();
    for c in crates {
        let name = &c.member.manifest.name;
        let given = found.given.get_mut(name).expect("each crate has its libraries");
        given.own = given.own.and(c.had.own.both(there));
        given.tests = given.tests.and(c.had.tests.both(there)).without(given.own);
        given.script = given.script.and(c.had.script.both(there));
        let sources = || c.files.iter().filter(|(path, _)| path.starts_with("src/"));
        let named: Libraries = LIBRARIES.iter().filter(|l| sources().any(|(_, text)| rack_source::names_crate(text, l.name))).filter_map(|l| Libraries::named(l.name)).collect();
        if let Some(l) = named.without(there).iter().next() {
            return Err(crate::scripts::needs_library(name, l.name, &inst.id));
        }
        if !named.without(given.own.and(given.tests)).is_empty() {
            found.unasked.push(name.clone());
        }
    }
    Ok(())
}

/// What the step says once it is done.
pub(crate) fn told(found: &Found) -> String {
    let named: Libraries = found.given.values().map(|g| g.own.and(g.tests)).collect();
    let names: Vec<&str> = named.iter().map(|l| l.name).collect();
    if names.is_empty() { "std alone".into() } else { format!("std, {}", names.join(", ")) }
}

/// A question to the compiler, by the digest of all that its answer rests on, and where the last answer is kept in the project's state. An answer that
/// fits is as good as asking again. It proves nothing: by a wrong one a build would fail or ask for another, and never claim what is not so.
struct Question {
    kept: PathBuf,
    /// Of what the compiler reads and runs.
    rests_on: String,
    /// What each crate has on record that keeps it, since what it asks for may differ between systems.
    had: BTreeMap<String, Given>,
}

impl Question {
    /// The question for the crates of this workspace, whose last answer is kept as `name`.
    fn of(st: &Staged, workspace: &Workspace, inst: &Installed, graph: &[LockedCan], cans: &Cans, name: &str) -> Result<Question> {
        let mut rests_on = String::new();
        let mut add = |part: &[u8]| rests_on.push_str(&rack_project::sha256(part));
        // How the compiler is asked, and how what it says is read, is this rack's.
        add(env!("CARGO_PKG_VERSION").as_bytes());
        add(inst.record.archive_sha256.as_bytes());
        for can in graph {
            add(rack_registry::key(&can.name, &can.version).as_bytes());
            add(can.archive_sha256.as_bytes());
        }
        let mut had = BTreeMap::new();
        for m in &workspace.members {
            add(m.manifest.name.as_bytes());
            // All of their rack.toml's but the version: what each is made of, and the settings that the compiler is given.
            add(rack_project::manifest_sha256(&m.manifest)?.as_bytes());
            add(rack_project::manifest_sha256(m.whole())?.as_bytes());
            let files = m.files(&st.top)?;
            for (path, data) in files.iter().map(|(p, d)| (p.as_str(), d)).chain(read_script(st, m)?.iter().map(|d| (SCRIPT_FILE, d))) {
                add(path.as_bytes());
                add(data);
            }
            add(b"");
            if depends_on_the_system(&files) {
                had.insert(m.manifest.name.clone(), m.shows(&st.top)?.given);
            }
        }
        let packages: BTreeSet<&str> = workspace.members.iter().map(Member::package).chain(cans.iter().filter(|(_, can)| can.shown.script).map(|(name, _)| name.as_str())).collect();
        for package in packages {
            let script = crate::script::of(&st.state, package);
            add(package.as_bytes());
            if script.has_run() {
                script.each_left(&mut add)?;
            }
            add(b"");
        }
        Ok(Question { kept: st.state.join(name), rests_on, had })
    }

    /// Its digest where these are on record.
    fn key(&self, had: &BTreeMap<String, Given>) -> String {
        let had: BTreeMap<String, Given> = self.had.keys().map(|name| (name.clone(), had.get(name).copied().unwrap_or_default())).collect();
        rack_project::sha256(format!("{}\n{}", self.rests_on, written(&had)).as_bytes())
    }

    /// The last answer, if it was to this question.
    fn answered(&self) -> Option<BTreeMap<String, Given>> {
        let text = fs::read_to_string(&self.kept).ok()?;
        let (keys, answer) = text.split_once('\n')?;
        keys.split(' ').any(|k| k == self.key(&self.had)).then(|| read_answer(answer))
    }

    /// Keeps an answer, if the compiler gave it and has nothing more to say: a crate that does not compile yet, or that waits for a build script, is asked
    /// for again. It is the same answer once it is on record itself.
    fn keep(&self, found: &Found) -> Result<()> {
        let answer = written(&found.given);
        if !found.by_compiler || !found.unfinished.is_empty() || !found.waiting.is_empty() {
            return Ok(());
        }
        rack_project::write_file_atomic(&self.kept, format!("{} {}\n{answer}", self.key(&self.had), self.key(&found.given)).as_bytes(), 0o600)
    }
}

/// What `rack lock` asks for the members of this workspace, as [`asked`] does, or the answer of the last time where it still holds: then nothing of the
/// toolchain is run.
pub(crate) fn asked_or_kept(e: &Env, st: &Staged, workspace: &Workspace, inst: &Installed, graph: &[LockedCan], cans: &Cans) -> Result<Found> {
    let question = Question::of(st, workspace, inst, graph, cans, ANSWER_TO_LOCK)?;
    if let Some(given) = question.answered() {
        // Every member is given something, if only nothing.
        let given = workspace.members.iter().map(|m| (m.manifest.name.clone(), given.get(&m.manifest.name).copied().unwrap_or_default())).collect();
        return Ok(Found { given, ..Found::default() });
    }
    let found = asked(e.cancel, Runs::WhenNeeded { e, whole: false }, st, workspace, inst, graph, cans)?;
    question.keep(&found)?;
    Ok(found)
}

/// Asks again for the members that `st` builds, once the build scripts below them have run, since those may write a part of a crate's source. Gives what
/// each is given where that is not what its BUILD.bazel has on record. The answer is kept for as long as nothing that it rests on changes.
pub(crate) fn after_scripts(e: &Env, s: &dyn Confine, st: &Staged, inst: &Installed) -> Result<BTreeMap<String, Given>> {
    if st.scripts.is_empty() {
        return Ok(BTreeMap::new());
    }
    let graph = st.expect.as_deref().unwrap_or_default();
    let question = Question::of(st, &st.workspace, inst, graph, &st.cans, ANSWER)?;
    let given = match question.answered() {
        Some(given) => given,
        None => {
            let step = e.progress.begin("libraries");
            e.progress.working_on("asking the compiler which of Rattle's libraries each crate needs, with what the build scripts wrote");
            let found = asked(e.cancel, Runs::In(s), st, &st.workspace, inst, graph, &st.cans)?;
            step.done(told(&found));
            // What does not compile is told by the build.
            question.keep(&found)?;
            found.given
        }
    };
    Ok(not_on_record(st, &given))
}

/// Those of these that are not what a crate's BUILD.bazel has on record.
fn not_on_record(st: &Staged, given: &BTreeMap<String, Given>) -> BTreeMap<String, Given> {
    let on_record = |name: &str| st.code.get(name).map(|(shown, _)| shown.given).unwrap_or_default();
    let names = st.workspace.members.iter().map(|m| &m.manifest.name);
    names.map(|name| (name.clone(), given.get(name).copied().unwrap_or_default())).filter(|(name, given)| *given != on_record(name)).collect()
}

/// What each crate that `st` builds is given by the compiler's answer of now, where its BUILD.bazel has another on record: a can is published with what
/// it needs, and no more. Of a crate that does not compile the build says why.
pub(crate) fn asked_now(e: &Env, s: &dyn Confine, st: &Staged, inst: &Installed) -> Result<BTreeMap<String, Given>> {
    let step = e.progress.begin("libraries");
    e.progress.working_on("asking the compiler which of Rattle's libraries each crate needs");
    let found = asked(e.cancel, Runs::In(s), st, &st.workspace, inst, st.expect.as_deref().unwrap_or_default(), &st.cans)?;
    step.done(told(&found));
    Ok(not_on_record(st, &found.given))
}

/// The refusal of a can whose BUILD.bazel has another answer on record.
pub(crate) fn another_on_record(given: &BTreeMap<String, Given>) -> Error {
    let of = |(name, given): (&String, &Given)| {
        let list = |l: Libraries| l.iter().map(|l| format!("`{}`", l.name)).collect::<Vec<_>>().join(", ");
        let of_script = given.script.without(Given::every_scripts());
        let parts = [("", given.own), (" for its tests", given.tests), (" for its build script", of_script)].into_iter().filter(|(_, l)| !l.is_empty()).map(|(who, l)| format!("{}{who}", list(l)));
        let parts: Vec<String> = parts.collect();
        format!("{name} needs {}", if parts.is_empty() { "none beside std".into() } else { parts.join(", ") })
    };
    let all: Vec<String> = given.iter().map(of).collect();
    rack_publish::policy_error(rack_publish::RULE_GENERATED, rack_project::BUILD_FILE, format!("BUILD.bazel does not give the libraries of Rattle's that the compiler asks for: {}. Run `rack lock`, which writes them, and commit the file", all.join("; ")))
}

/// What is said where a build goes by another answer than the record.
pub(crate) fn told_anew(given: &BTreeMap<String, Given>) -> String {
    let names: Vec<&str> = given.keys().map(String::as_str).collect();
    format!("what the build scripts wrote changes which of Rattle's libraries {} needs. This build goes by it, and `rack lock` writes it into BUILD.bazel", names.join(", "))
}

/// The answer of the last asking after the build scripts, in the project's state, and that of the last lock: a build takes in the members asked for, and
/// a lock all of them.
const ANSWER: &str = "libraries";
const ANSWER_TO_LOCK: &str = "libraries-of-lock";

/// An answer as it is kept: as the version's table in the index of cans has it.
fn written(given: &BTreeMap<String, Given>) -> String {
    Given::table(given).iter().map(|(name, l)| format!("{name} {}\n", l.iter().map(|l| l.name).collect::<Vec<_>>().join(" "))).collect()
}

fn read_answer(text: &str) -> BTreeMap<String, Given> {
    let table = text.lines().filter_map(|line| line.split_once(' ')).map(|(name, names)| (name.to_string(), names.split(' ').filter_map(Libraries::named).collect())).collect();
    Given::of_table(&table)
}

/// A member with what is read of it.
struct Crate<'a> {
    member: &'a Member,
    files: BTreeMap<String, Vec<u8>>,
    /// Its package's build script. That of a program in `src/bin` is asked for with its package.
    script: Option<Vec<u8>>,
    /// What its BUILD.bazel gives it now.
    had: Given,
}

fn read_script(st: &Staged, m: &Member) -> Result<Option<Vec<u8>>> {
    let path = st.top.join(&m.folder).join(SCRIPT_FILE);
    if m.is_bin() || !rack_project::project_has_script(&st.top.join(&m.folder))? {
        return Ok(None);
    }
    fs::read(&path).map(Some).map_err(|e| Error::wrap(Code::Io, e, format!("cannot read {}", path.display())))
}

/// Whether the name of a library that not every crate has stands in this text. Where it does not, the compiler can ask for none.
fn names_a_library(text: &[u8]) -> bool {
    let is_word = |b: Option<&u8>| b.is_some_and(|b| b.is_ascii_alphanumeric() || *b == b'_');
    LIBRARIES.iter().filter(|l| Libraries::named(l.name).is_some()).any(|l| {
        let name = l.name.as_bytes();
        text.windows(name.len()).enumerate().any(|(at, w)| w == name && !is_word(text.get(at + name.len())) && !is_word(at.checked_sub(1).and_then(|n| text.get(n))))
    })
}

/// Whether a macro in this text may write such a name.
fn writes(text: &[u8]) -> bool {
    text.windows(11).any(|w| w == b"macro_rules") && names_a_library(text)
}

/// Whether a macro of a crate below this folder may.
fn writes_a_library(at: &Path) -> Result<bool> {
    let cannot = |e| Error::wrap(Code::Io, e, format!("cannot read {}", at.display()));
    for entry in fs::read_dir(at).map_err(cannot)? {
        let entry = entry.map_err(cannot)?;
        let is_folder = entry.file_type().map_err(cannot)?.is_dir();
        if if is_folder { writes_a_library(&entry.path())? } else { writes(&fs::read(entry.path()).map_err(cannot)?) } {
            return Ok(true);
        }
    }
    Ok(false)
}

/// The interfaces of the toolchain's own library, by their paths in the toolchain without their ends.
struct Library(BTreeMap<String, String>);

impl Library {
    /// None where the toolchain has none that are made.
    fn of(st: &Staged, inst: &Installed) -> Result<Option<Library>> {
        let (inventory, module) = (inst.inventory()?, &st.toolchain.bazel.module);
        let mut all = BTreeMap::new();
        for path in inventory.keys().filter(|p| p.starts_with(&format!("{module}/"))) {
            let Some(without) = path.strip_suffix(&format!(".{}", ENDS[0])) else { continue };
            if let Some(l) = LIBRARIES.iter().find(|l| without.ends_with(&format!("/library/{0}/{0}", l.name)))
                && inventory.contains_key(&format!("{without}.{}", ENDS[1]))
            {
                all.insert(l.name.to_string(), without.to_string());
            }
        }
        Ok((all.contains_key("core") && all.contains_key("std")).then_some(Library(all)))
    }
}

/// A step of the compiler on one crate.
struct Step<'a> {
    /// The crate's folder and its name for the compiler, which are the same but for a build script.
    folder: &'a str,
    name: String,
    root: String,
    libraries: Libraries,
    /// The crates below that it names.
    below: Vec<&'a str>,
    with_tests: bool,
    /// Makes its interface, and does not only read it.
    makes: bool,
    /// The options of what its rack.toml says of how it is compiled, and of what its build script left the last time that it ran.
    ran: Vec<String>,
}

/// The compiler's options for what a crate's rack.toml says of how it is compiled, as Rattle's rule gives them.
fn settings(m: &rack_schema::Manifest) -> Vec<String> {
    let features = m.crate_features.iter().map(|f| ("--feature", f.clone()));
    let edition = m.crate_edition.iter().map(|e| ("--edition", e.clone()));
    let env = m.crate_env.iter().map(|(name, value)| ("--env", format!("{name}={value}")));
    features.chain(edition).chain(env).flat_map(|(option, value)| [option.to_string(), format!("{}/{value}", m.name)]).collect()
}

struct Run<'a> {
    cancel: &'a Cancel,
    s: &'a dyn Confine,
    st: &'a Staged,
    library: &'a Library,
    cans: &'a Cans,
    temp: &'a Path,
    runs: usize,
    /// The crates whose interfaces are made.
    made: BTreeSet<String>,
}

fn quoted(word: &str) -> String {
    format!("'{}'", word.replace('\'', "'\\''"))
}

impl Run<'_> {
    /// The libraries that the compiler says are missing. It names the places by their paths from the folder of all the crates.
    fn missing(&self, said: &str) -> Libraries {
        crate::lacks::missing_libraries(said, &|file, line| fs::read_to_string(self.temp.join("input").join(file)).ok()?.lines().nth(line.checked_sub(1)?).map(String::from))
    }

    fn folder_of(&self, name: &str) -> PathBuf {
        self.temp.join("input").join(name)
    }

    /// The line of the script that runs a step, whose words go to the file of the number `n`.
    fn line(&self, n: usize, step: &Step) -> String {
        let root = self.s.root();
        let mut words = vec![format!("{root}{TOOLCHAIN_PATH}/{}", self.st.toolchain.tools.rattle), if step.makes { "interface" } else { "mir" }.into(), format!("{}/{}", step.folder, step.root), "--crate-name".into(), step.name.clone()];
        let library: Vec<&str> = LIBRARIES.iter().filter(|l| l.in_std).map(|l| l.name).collect();
        words.extend(["--library-crates".into(), library.join(","), "--threads".into(), self.st.jobs.max(1).to_string()]);
        let given = ["core", "std"].into_iter().chain(step.libraries.iter().map(|l| l.name));
        let of_library = given.filter_map(|l| self.library.0.get(l)).map(|path| format!("{root}{TOOLCHAIN_PATH}/{path}"));
        // One that this very run makes is read where it is made.
        let of_below = step.below.iter().map(|name| if self.made.contains(*name) { format!("{root}{GIVEN_PATH}/{MADE}/{name}") } else { format!("{root}{SCRATCH_PATH}/{MADE}/{name}") });
        for path in of_library.chain(of_below) {
            words.extend(["--interface".into(), format!("{path}.{}", ENDS[0]), "--codegen-interface".into(), format!("{path}.{}", ENDS[1])]);
        }
        words.extend(step.ran.iter().cloned());
        if step.with_tests {
            words.push("--tests".into());
        }
        let out = format!("{root}{SCRATCH_PATH}/{MADE}/{}", step.folder);
        if step.makes {
            words.extend(["--output".into(), format!("{out}.{}", ENDS[0]), "--codegen-output".into(), format!("{out}.{}", ENDS[1])]);
        } else {
            words.extend(["--output".into(), format!("{root}{SCRATCH_PATH}/read")]);
        }
        let words: Vec<String> = words.iter().map(|w| quoted(w)).collect();
        format!("{} > {root}{SCRATCH_PATH}/{SAID}/{n} 2>&1 && : > {root}{SCRATCH_PATH}/{SAID}/{n}.passed\n", words.join(" "))
    }

    /// Runs these steps one after another, and says of each what the compiler refused it with, or nothing where it passed.
    fn steps(&mut self, steps: &[Step]) -> Result<Vec<Option<String>>> {
        self.runs += 1;
        let (root, out, made) = (self.s.root(), self.temp.join(format!("out-{}", self.runs)), self.temp.join(MADE));
        fs::create_dir_all(&made).map_err(|e| Error::wrap(Code::Io, e, "cannot keep what the compiler made"))?;
        let mut script = format!("mkdir -p {root}{SCRATCH_PATH}/{MADE} {root}{SCRATCH_PATH}/{SAID} || exit 1\n");
        for (n, step) in steps.iter().enumerate() {
            script.push_str(&self.line(n, step));
        }
        script.push_str("exit 0\n");
        let said = Arc::new(Mutex::new(Vec::<u8>::new()));
        let spec = Spec {
            toolchain: Some(self.st.toolchain_dir.clone()),
            input: Some(self.temp.join("input")),
            given: BTreeMap::from([(MADE.to_string(), made.clone())]),
            command: vec!["bash".into(), "-c".into(), script],
            trees: vec![Tree { path: MADE.into(), always: true }, Tree { path: SAID.into(), always: true }],
            export_dir: Some(out.clone()),
            stdout: Some(said.clone() as rack_bazel::Sink),
            stderr: Some(said.clone() as rack_bazel::Sink),
            limits: self.st.limits,
            watch_room: true,
            ..Spec::default()
        };
        let what = "the compiler's reading of the crates";
        let ended = self.s.run(self.cancel, &spec)?;
        let words = String::from_utf8_lossy(&said.lock().expect("the output is never poisoned")).into_owned();
        if let Some(e) = ended.watchdog_ended(what, &self.st.limits).or_else(|| ended.limit_reached(what, &self.st.limits, self.st.jobs, &words)).or_else(|| ended.without_answer(what, &words)) {
            return Err(e);
        }
        if ended.exit_code != 0 {
            return Err(rack_bazel::unfinished("the compiler could not be asked which libraries the crates need", None).with("diagnostics", rack_bazel::excerpt(&words)));
        }
        let trees = out.join("trees");
        let cannot = |e| Error::wrap(Code::Io, e, "cannot read what the compiler said");
        for step in steps.iter().filter(|step| step.makes) {
            let files = ENDS.map(|end| format!("{}.{end}", step.folder));
            if files.iter().all(|f| trees.join(MADE).join(f).is_file()) {
                files.iter().try_for_each(|f| fs::rename(trees.join(MADE).join(f), made.join(f))).map_err(cannot)?;
                self.made.insert(step.folder.to_string());
            }
        }
        let answers = (0..steps.len()).map(|n| {
            let at = trees.join(SAID);
            if at.join(format!("{n}.passed")).exists() { Ok(None) } else { fs::read(at.join(n.to_string())).map(|said| Some(String::from_utf8_lossy(&said).into_owned())).map_err(cannot) }
        });
        let answers = answers.collect();
        let _ = rack_project::remove_tree(&out);
        answers
    }

    /// Makes the interfaces of the cans, each after those that it uses. One that cannot be made is missing for what is above it, which then keeps
    /// what it had: a build says why.
    fn interfaces_of(&mut self, graph: &[LockedCan], cans: &Cans) -> Result<()> {
        let (mut order, mut left): (Vec<&LockedCan>, Vec<&LockedCan>) = (vec![], graph.iter().filter(|c| cans.get(&c.name).is_some_and(|can| can.manifest.kind == "lib")).collect());
        while !left.is_empty() {
            let waits = |c: &LockedCan| left.iter().any(|o| o.name != c.name && c.dependencies.contains_key(&o.name));
            let (ready, rest): (Vec<_>, Vec<_>) = left.iter().copied().partition(|c| !waits(c));
            if ready.is_empty() {
                return Err(Error::new(Code::Internal, "the cans of the lock need one another"));
            }
            order.extend(ready);
            left = rest;
        }
        if order.is_empty() {
            return Ok(());
        }
        let mut steps = Vec::new();
        for c in order {
            let can = &cans[&c.name];
            let below = can.manifest.is_made_of(ReadFrom::Registry).filter(|n| cans.contains_key(*n)).map(String::as_str).collect();
            steps.push(Step { folder: &c.name, name: c.name.clone(), root: self.root(&c.name, "lib"), libraries: can.shown.given.own, below, with_tests: false, makes: true, ran: [settings(&can.manifest), self.left_by(&c.name, &c.name)?].concat() });
        }
        self.steps(&steps).map(drop)
    }

    /// Whether a build script that this member rests on has left nothing yet: its own, one of a member below it, or one of a can.
    fn waits_for_a_script(&self, w: &Workspace, m: &Member) -> bool {
        let below = w.closure(std::slice::from_ref(&m.manifest.name));
        let of_members = below.iter().map(|m| m.package()).filter(|name| self.st.top.join(w.by_name(name).map_or("", |m| m.folder.as_str())).join(SCRIPT_FILE).exists());
        let of_cans = self.cans.iter().filter(|(_, can)| can.shown.script).map(|(name, _)| name.as_str());
        of_members.chain(of_cans).any(|name| !crate::script::of(&self.st.state, name).has_run())
    }

    fn root(&self, folder: &str, base: &str) -> String {
        let end = if !self.folder_of(folder).join(format!("src/{base}.rt")).exists() && self.folder_of(folder).join(format!("src/{base}.rs")).exists() { "rs" } else { "rt" };
        format!("src/{base}.{end}")
    }

    /// The compiler's options for what the build script of the package `package` left when it last ran, laid out for the crate `name`. Nothing where it has not run.
    fn left_by(&self, package: &str, name: &str) -> Result<Vec<String>> {
        let script = crate::script::of(&self.st.state, package);
        if !script.has_run() {
            return Ok(vec![]);
        }
        script.lay(&self.folder_of(name), name, true)?;
        let said = fs::read_to_string(self.folder_of(name).join(RAN_SAID)).map_err(|e| Error::wrap(Code::Io, e, "cannot read what a build script said"))?;
        let mut words = vec!["--out-dir".to_string(), format!("{name}={name}/{RAN_OUT}")];
        for line in said.lines() {
            // As Rattle's rule gives them to the compiler.
            if let Some(value) = line.strip_prefix("cargo::rustc-env=") {
                if !value.starts_with("OUT_DIR=") && !value.contains("@OUT_DIR@") {
                    words.extend(["--env".into(), format!("{name}/{value}")]);
                }
            } else if let Some(value) = line.strip_prefix("cargo::rustc-cfg=") {
                match value.strip_prefix("feature=\"").and_then(|v| v.strip_suffix('"')) {
                    Some(feature) => words.extend(["--feature".into(), format!("{name}/{feature}")]),
                    None => words.extend(["--cfg".into(), format!("{name}/{}", value.replacen("=\"", "=", 1).trim_end_matches('"'))]),
                }
            }
        }
        Ok(words)
    }

    /// Asks for one member, whose own members below have been asked for, and makes its interface for those above it.
    fn ask_for(&mut self, w: &Workspace, c: &Crate, found: &mut Found) -> Result<()> {
        let (m, name) = (c.member, &c.member.manifest.name);
        let to = self.folder_of(name);
        for (path, data) in c.files.iter().map(|(p, d)| (p.as_str(), d)).chain(c.script.iter().map(|d| (SCRIPT_FILE, d))) {
            let file = to.join(path);
            fs::create_dir_all(file.parent().expect("a file lies in a folder")).and_then(|()| fs::write(&file, data)).map_err(|e| Error::wrap(Code::Io, e, format!("cannot lay out {path} of {name}")))?;
        }
        let is_there = |n: &&String| w.by_name(n).is_some() || self.made.contains(*n);
        let own: Vec<&str> = m.manifest.is_made_of(ReadFrom::Registry).filter(is_there).map(String::as_str).collect();
        let with_tests: Vec<&str> = m.manifest.is_made_of(ReadFrom::Folder).filter(is_there).map(String::as_str).collect();
        let whole = m.whole();
        let of_script: Vec<&str> = whole.build_dependencies.keys().filter(is_there).map(String::as_str).collect();
        let of_proofs = found.given[name];
        let mut given = of_proofs;
        let mut first = None;
        if m.is_built() {
            let (root, ran) = (m.root(&self.st.top), [settings(&m.manifest), self.left_by(m.package(), name)?].concat());
            let step = |libraries, tests: bool, makes| Step { folder: name, name: name.clone(), root: root.clone(), libraries, below: if tests { with_tests.clone() } else { own.clone() }, with_tests: tests, makes, ran: ran.clone() };
            // The crate and its tests are read in one go, since most ask for nothing.
            let mut read: BTreeMap<(Vec<&str>, bool), Option<String>> = BTreeMap::new();
            let key = |l: Libraries, tests| (l.iter().map(|l| l.name).collect::<Vec<_>>(), tests);
            let may_drop = !depends_on_the_system(&c.files);
            let Asked { own: asked, tests, compiles } = ask((c.had.own, c.had.tests), may_drop, &mut |libraries, tests| -> Result<Answer> {
                if !read.contains_key(&key(libraries, tests)) {
                    let steps = if tests { vec![step(libraries, true, false)] } else { vec![step(libraries, false, false), step(libraries, true, false)] };
                    let said = self.steps(&steps)?;
                    read.extend(steps.iter().map(|s| key(s.libraries, s.with_tests)).zip(said));
                }
                Ok(match &read[&key(libraries, tests)] {
                    None => Answer::Compiles,
                    Some(said) => {
                        let missing = self.missing(said);
                        if let Some(l) = missing.iter().find(|l| !self.library.0.contains_key(l.name)) {
                            return Err(crate::scripts::needs_library(name, l.name, &self.st.toolchain.id));
                        }
                        if missing.without(libraries).is_empty() {
                            first.get_or_insert_with(|| said.lines().find(|l| l.contains("error")).unwrap_or(said).trim().to_string());
                            Answer::Fails
                        } else {
                            Answer::Asks(missing)
                        }
                    }
                })
            })?;
            given.own = of_proofs.own.and(asked);
            given.tests = of_proofs.tests.and(tests).without(given.own);
            if !compiles {
                if self.waits_for_a_script(w, m) {
                    found.waiting.push(name.clone());
                } else {
                    found.unfinished.push((name.clone(), first.take().unwrap_or_default()));
                }
            }
            if m.manifest.kind == "lib" {
                self.steps(&[step(given.own, false, true)])?;
            }
        }
        if c.script.is_some() {
            let crate_name = format!("{name}_build_script");
            let step = |libraries| Step { folder: name, name: crate_name.clone(), root: SCRIPT_FILE.into(), libraries, below: of_script.clone(), with_tests: false, makes: false, ran: vec![] };
            let every = Given::every_scripts();
            let asked = ask((c.had.script, Libraries::default()), true, &mut |libraries, tests| -> Result<Answer> {
                // A script has no tests.
                if tests {
                    return Ok(Answer::Compiles);
                }
                Ok(match &self.steps(&[step(libraries.and(every))])?[0] {
                    None => Answer::Compiles,
                    Some(said) => match self.missing(said).without(every) {
                        new if new.without(libraries).is_empty() => {
                            first.get_or_insert_with(|| said.lines().find(|l| l.contains("error")).unwrap_or(said).trim().to_string());
                            Answer::Fails
                        }
                        new => Answer::Asks(new),
                    },
                })
            })?;
            given.script = asked.own.and(every);
            if !asked.compiles {
                found.unfinished.push((format!("{SCRIPT_FILE} of {name}"), first.take().unwrap_or_default()));
            }
        }
        found.given.insert(name.clone(), given);
        Ok(())
    }
}

/// Whether what the compiler reads of these files may differ between systems, so that it asks for less here than elsewhere.
fn depends_on_the_system(files: &BTreeMap<String, Vec<u8>>) -> bool {
    const SYSTEMS: [&str; 4] = ["target_", "unix", "windows", "cfg_attr"];
    files.iter().filter(|(path, _)| path.ends_with(".rs")).any(|(_, text)| {
        let text = String::from_utf8_lossy(text);
        text.match_indices("cfg").any(|(at, _)| {
            let rest = &text[at..];
            let line = &rest[..rest.find(['\n', ']']).unwrap_or(rest.len())];
            SYSTEMS.iter().any(|word| line.contains(word))
        })
    })
}
