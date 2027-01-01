//! What rack itself says of a failure of the compiler's whose cause is a crate's build file or its rack.toml. The compiler's words name the cause
//! and not what to do in rack, and Bazel's name only the step. So rack's sentence is the error's message, and what the compiler says stands below it.

use std::collections::BTreeMap;

use rack_failure::{Error, Failure, Goal};
use rack_project::{BUILD_FILE, MANIFEST_FILE, Member, SCRIPT_FILE, member_path};
use rack_schema::ReadFrom;
use rack_source::{Source, Unvalued};

use crate::lacks::{Given, Lack, lack_of};
use crate::staged::Staged;

/// Whose the crate asked for is, which decides who can mend it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Whose {
    /// The user's: a project or a member of a workspace.
    #[default]
    Users,
    /// That of a can, which only its author can mend.
    Cans,
    /// That of an author, which a recipe packages.
    Recipes,
}

/// A crate of a build, as its user knows it.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
enum Named {
    /// The project's only one.
    This,
    /// The author's, of a recipe.
    Packaged,
    Member(String),
    /// Of `src/bin`, or the package's own beside those.
    Program(String),
    Can(String),
}

/// What a failure is in: a crate, or its build script.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Within {
    of: Named,
    script: bool,
    /// The package's folder, from the top. A can has none here.
    folder: String,
}

impl Within {
    fn at(&self, file: &str) -> String {
        member_path(&self.folder, file)
    }

    fn subject(&self) -> String {
        match &self.of {
            Named::Can(name) => format!("the can {name}"),
            _ if self.script => self.at(SCRIPT_FILE),
            Named::This | Named::Packaged => "this crate".into(),
            Named::Member(name) => format!("the crate {name}"),
            Named::Program(name) => format!("the program {name}"),
        }
    }

    /// The start of what is said of a can that is at fault itself.
    fn broken(&self, why: &str) -> String {
        format!("{} is broken: {why}. Use another version of it, or tell its author", self.subject())
    }

    fn is_can(&self) -> bool {
        matches!(self.of, Named::Can(_))
    }

    /// What is said where these libraries are missing. `has` says that the toolchain has them all.
    fn libraries(&self, names: &[&str], has: bool, toolchain: &str) -> String {
        let list = in_words(names);
        let (a_library, does) = if names.len() == 1 { ("is a library", "a library") } else { ("are libraries", "libraries") };
        let subject = self.subject();
        if !has {
            return format!("toolchain {toolchain} does not have {list}, {does} that {subject} uses: select a newer one with `rack toolchain use`");
        }
        if self.is_can() {
            return self.broken(&format!("its {BUILD_FILE} lacks {list}, which its {} uses", if self.script { SCRIPT_FILE } else { "source" }));
        }
        match &self.of {
            Named::Packaged => format!("{list} {a_library} of the toolchain that the recipe's can does not give {subject}: run `rack can prepare --recipe` again"),
            Named::Program(_) if !self.script => format!("{list} {a_library} of the toolchain that {subject} is not given yet: run `rack lock`"),
            _ => format!("{list} {a_library} of the toolchain that {} does not give {subject} yet: run `rack lock`", self.at(BUILD_FILE)),
        }
    }

    /// What is said of any other lack.
    fn sentence(&self, lack: &Lack, toolchain: &str) -> String {
        let subject = self.subject();
        match lack {
            Lack::Library(name) => self.libraries(&[*name], true, toolchain),
            Lack::Clash(name) if self.is_can() => self.broken(&format!("its {BUILD_FILE} gives it the toolchain's library `{name}`, and its source has another `{name}`")),
            Lack::Clash(name) => format!("`{name}` is a library of the toolchain that {subject} is given, and the name of something else in it: write `self::{name}` or `crate::{name}` for a module of your own, or run `rack lock` if you no longer use the library"),
            Lack::ConstEval if self.is_can() => self.broken("a constant of its needs `const-eval = true` in its rack.toml"),
            Lack::ConstEval if self.of == Named::Packaged => "a constant of this crate needs another crate's code or layout: write `const-eval = true` in the recipe, above [dependencies]".into(),
            Lack::ConstEval => format!("a constant of {subject} needs another crate's code or layout: write `const-eval = true` in {}, above [dependencies], then run `rack lock`", self.at(MANIFEST_FILE)),
            Lack::Variable(name) => {
                let (name, set) = (name.as_deref().map(|n| format!("`{n}`")), name.as_deref().unwrap_or("NAME"));
                if self.is_can() {
                    self.broken(&format!("it reads {} as it is compiled, which rack does not give it", name.unwrap_or("a variable".into())))
                } else if self.script {
                    format!("rack gives {subject} no variable{} as it is compiled: read it as the script runs, with `std::env::var`", name.map(|n| format!(" {n}")).unwrap_or_default())
                } else {
                    let none = name.map_or("this is none of them".into(), |n| format!("{n} is none of them"));
                    let manifest = if self.of == Named::Packaged { "the recipe".into() } else { self.at(MANIFEST_FILE) };
                    format!("rack gives a crate no variables but those of its `[crate-env]` and its build script, and {none}: write `{set} = \"VALUE\"` in [crate-env] of {manifest}, or have {} print `cargo::rustc-env={set}=VALUE`", self.at(SCRIPT_FILE))
                }
            }
            Lack::AnttLibrary(name) if self.is_can() => self.broken(&format!("its proofs import `{name}`, and rack gives no AnTT library beside Rattle's")),
            Lack::AnttLibrary(name) => format!("rack gives no AnTT library beside Rattle's, and {subject} has no module `{name}`: copy the files of it that you need into {}", self.at("proofs/")),
            Lack::Axiom(name) if self.is_can() => self.broken(&format!("its proofs rest on the axiom `{name}`, and rack accepts none")),
            Lack::Axiom(name) => format!("the proofs of {subject} rest on the axiom `{name}`, and rack accepts none: prove it without that"),
            Lack::InLibrary { library, item } if self.is_can() => self.broken(&format!("it uses `{library}::{item}`, which the library of toolchain {toolchain} does not have")),
            Lack::InLibrary { library, item } => {
                let first = item.split("::").next().unwrap_or_default();
                if matches!(*library, "alloc" | "core") && IN_STD.contains(&first) {
                    format!("Rattle's `{library}` has no `{item}`, unlike Rust's, and its `std` has: write `std::{item}`")
                } else {
                    format!("Rattle's `{library}` has no `{item}`: its library is its own, and lacks some of what Rust's has")
                }
            }
        }
    }
}

/// What Rust has in `alloc` or `core` and Rattle in `std` alone, which people who come from Rust look for there: modules and macros.
const IN_STD: [&str; 12] = ["borrow", "collections", "error", "ffi", "fmt", "format", "net", "rc", "string", "sync", "task", "vec"];

fn in_words(names: &[&str]) -> String {
    let quoted: Vec<String> = names.iter().map(|n| format!("`{n}`")).collect();
    match &quoted[..] {
        [all @ .., last] if !all.is_empty() => format!("{} and {last}", all.join(", ")),
        all => all.concat(),
    }
}

/// What this BUILD.bazel, which rack writes, gives the crate, or for a `script` that.
fn given_by(build: &str, script: bool) -> Given {
    let given = rack_project::Given::on_record(build.as_bytes());
    if script { Given { all: given.script, ..Given::default() } } else { Given { all: given.own, tests: given.tests } }
}

/// Whether a goal has a constant of this name among what it knows, and no value of it: the compiler then lists it as it lists a call, by its
/// name, with a dash and that of a variable where it is read twice.
fn leaves_unknown(goal: &Goal, constant: &str) -> bool {
    let names_it = |line: &str| line.trim_start().strip_prefix(constant).and_then(|rest| rest.split_once(" : { result :")).is_some_and(|(rest, _)| rest.is_empty() || rest.starts_with('-'));
    goal.parts.known.lines().any(names_it)
}

/// Reads what a failure needs of the crates of a build, each file once.
struct Files<'a> {
    st: &'a Staged,
    cans: BTreeMap<String, Option<BTreeMap<String, String>>>,
}

impl Files<'_> {
    /// The text files of a can, by path from its folder. What cannot be read of it leaves its failure as the compiler tells it: whether the archive
    /// is whole is not for this to say.
    fn can(&mut self, name: &str) -> Option<&BTreeMap<String, String>> {
        let st = self.st;
        self.cans.entry(name.into()).or_insert_with(|| {
            let release = st.release(name).ok()?;
            let dir = crate::archive::temp_path(&st.state, "explain-").ok()?;
            let read = st.unpack(release, &dir).ok().and_then(|()| {
                let whole = rack_project::Workspace::alone(st.can(name).ok()?.manifest.clone(), vec![]).ok()?;
                let mut files = texts(whole.members[0].files(&dir).ok()?);
                files.extend([BUILD_FILE, SCRIPT_FILE].into_iter().filter_map(|f| Some((f.to_string(), std::fs::read_to_string(dir.join(f)).ok()?))));
                Some(files)
            });
            let _ = rack_project::remove_tree(&dir);
            read
        });
        self.cans[name].as_ref()
    }

    fn text(&mut self, blamed: &Blamed, file: &str) -> Option<String> {
        match blamed {
            Blamed::Member(m) => std::fs::read_to_string(self.st.top.join(m.authors_path(file))).ok(),
            Blamed::Can(name) => self.can(name)?.get(file).cloned(),
        }
    }

    fn build(&mut self, blamed: &Blamed) -> Option<String> {
        match blamed {
            Blamed::Member(m) => self.st.build_text(m),
            Blamed::Can(name) => self.can(name)?.get(BUILD_FILE).cloned(),
        }
    }

    /// The constants of a crate whose values its proofs do not know. One whose items rack cannot read has none that it can name.
    fn unvalued(&mut self, blamed: &Blamed) -> Vec<Unvalued> {
        let (files, program) = match blamed {
            Blamed::Member(m) => (m.files(&self.st.top).ok().map(texts), m.manifest.kind == "bin"),
            Blamed::Can(name) => (self.can(name).cloned(), false),
        };
        let Some(files) = files else { return vec![] };
        rack_source::read_unvalued(Source { name: blamed.name(), files: &files, program, tests: matches!(blamed, Blamed::Member(_)) }).unwrap_or_default()
    }
}

fn texts(files: BTreeMap<String, Vec<u8>>) -> BTreeMap<String, String> {
    files.into_iter().filter_map(|(at, data)| Some((at, String::from_utf8(data).ok()?))).collect()
}

/// The crate that an error is in.
#[derive(Debug, Clone, Copy)]
enum Blamed<'a> {
    Member(&'a Member),
    Can(&'a str),
}

impl<'a> Blamed<'a> {
    fn name(&self) -> &'a str {
        match self {
            Blamed::Member(m) => &m.manifest.name,
            Blamed::Can(name) => name,
        }
    }

    /// The crate that a file is of, as Bazel and the compiler name the file, and its path there. The toolchain's own are nobody's here.
    fn of<'f>(st: &'a Staged, file: &'f str) -> Option<(Blamed<'a>, &'f str)> {
        if let Some(rest) = file.strip_prefix("external/").or_else(|| file.strip_prefix("../")) {
            let (repo, rest) = rest.split_once('/')?;
            let name = rack_schema::names::can_of_module(repo.strip_suffix('+')?)?;
            let can = || st.expect.iter().flatten().find(|c| c.name == name).map(|c| Blamed::Can(&c.name));
            return Some((st.workspace.by_name(name).map(Blamed::Member).or_else(can)?, rest));
        }
        if !st.workspace.is_apart() {
            return Some((Blamed::Member(&st.workspace.members[0]), file));
        }
        let m = st.workspace.members.iter().find(|m| file.starts_with(&format!("{}/", st.staged_folder(&m.manifest.name))))?;
        Some((Blamed::Member(m), &file[st.staged_folder(&m.manifest.name).len() + 1..]))
    }

    fn within(&self, st: &Staged, script: bool) -> Within {
        let Blamed::Member(m) = self else { return Within { of: Named::Can(self.name().into()), script, folder: ".".into() } };
        let of = match st.whose {
            Whose::Cans => Named::Can(m.package().into()),
            Whose::Recipes => Named::Packaged,
            Whose::Users if m.is_bin() || (st.workspace.is_apart() && !st.workspace.listed) => Named::Program(m.program().into()),
            Whose::Users if st.workspace.is_apart() => Named::Member(m.manifest.name.clone()),
            Whose::Users => Named::This,
        };
        Within { of, script, folder: m.folder.clone() }
    }

    fn says_const_eval(&self, st: &Staged) -> bool {
        match self {
            Blamed::Member(m) => m.whole().const_eval,
            Blamed::Can(name) => st.can(name).is_ok_and(|can| can.manifest.const_eval),
        }
    }
}

/// `e`, the failure of a run of `st`, with what rack itself says of the errors in it whose cause it knows. Each such error keeps its sentence as
/// its note. The error's message is that of the first, for all the libraries that the same crate lacks at once, and those of the others are the hint.
pub(crate) fn explained(st: &Staged, mut e: Error) -> Error {
    let mut files = Files { st, cans: BTreeMap::new() };
    let mut found: Vec<(Within, Lack, bool)> = vec![];
    for f in &mut e.failures {
        let Failure::Compiler { message, place: Some(place), note, .. } = f else { continue };
        let Some((blamed, file)) = Blamed::of(st, &place.file) else { continue };
        let script = file == SCRIPT_FILE;
        let given = files.build(&blamed).map(|build| given_by(&build, script)).unwrap_or_default();
        let text = files.text(&blamed, file);
        let spot = text.as_deref().zip(place.column).map(|(text, column)| (text, place.line as usize, column as usize));
        let Some(lack) = lack_of(message, spot, given) else { continue };
        // Then what the compiler was given of the crates below is what is out of date.
        if lack == Lack::ConstEval && (blamed.says_const_eval(st) || script) {
            continue;
        }
        let (within, has) = (blamed.within(st, script), !matches!(lack, Lack::Library(name) if !st.toolchain_has(name)));
        *note = match lack {
            Lack::Library(name) => within.libraries(&[name], has, &st.toolchain.id),
            _ => within.sentence(&lack, &st.toolchain.id),
        };
        found.push((within, lack, has));
    }
    let mut said: Vec<String> = vec![];
    for (within, lack, has) in &found {
        let sentence = match lack {
            Lack::Library(_) => {
                let mut names: Vec<&str> = found.iter().filter(|(w, _, h)| w == within && h == has).filter_map(|(_, l, _)| if let Lack::Library(name) = l { Some(*name) } else { None }).collect();
                names.sort();
                names.dedup();
                within.libraries(&names, *has, &st.toolchain.id)
            }
            _ => within.sentence(lack, &st.toolchain.id),
        };
        if !said.contains(&sentence) {
            said.push(sentence);
        }
    }
    if said.is_empty() {
        return with_unknown_constant(st, &mut files, e);
    }
    e.message = said.remove(0);
    if said.is_empty() { e } else { e.hint(said.join(". ")) }
}

/// `e` with a hint of a constant of which an open goal has no value, for want of `const-eval` in the crate that declares it. The compiler says
/// nothing of that, and where the constant is another crate's, no change of the failing one mends it.
fn with_unknown_constant(st: &Staged, files: &mut Files, mut e: Error) -> Error {
    for i in 0..e.failures.len() {
        let Failure::Compiler { place: Some(place), goals, .. } = &e.failures[i] else { continue };
        let Some((blamed, _)) = Blamed::of(st, &place.file).filter(|_| goals.iter().any(|g| g.parts.known.contains(" : { result :"))) else { continue };
        let found = below(st, blamed).into_iter().filter(|c| !c.says_const_eval(st)).find_map(|c| {
            let constant = files.unvalued(&c).into_iter().find(|u| goals.iter().any(|g| leaves_unknown(g, &u.name)))?;
            Some((c, constant))
        });
        let Some((of, constant)) = found else { continue };
        let said = unknown_constant(&of.within(st, false), &of, &constant);
        if let Failure::Compiler { note, .. } = &mut e.failures[i] {
            note.clone_from(&said);
        }
        return e.hint(said);
    }
    e
}

fn unknown_constant(within: &Within, of: &Blamed, constant: &Unvalued) -> String {
    let name = &constant.name;
    let place = |file: String| format!("{file}:{}", constant.place.line);
    match (of, &within.of) {
        (Blamed::Member(m), named) if !matches!(named, Named::Can(_)) => {
            let rest = if *named == Named::Packaged { "in the recipe, above [dependencies]".into() } else { format!("in {}, above [dependencies], and run `rack lock`", within.at(MANIFEST_FILE)) };
            format!("the proof does not know the value of `{name}` ({}), since {} is built without `const-eval`. If the goal needs it, write `const-eval = true` {rest}", place(m.authors_path(&constant.place.file)), within.subject())
        }
        _ => format!("the proof does not know the value of `{name}` in {}, which was published without `const-eval`. If the goal needs it, only its author can mend that, by a version with `const-eval = true` in its rack.toml", within.subject()),
    }
}

/// A crate, and then those that its proofs and those of its tests rest on: the members, the nearest first, and the cans.
fn below<'a>(st: &'a Staged, blamed: Blamed<'a>) -> Vec<Blamed<'a>> {
    let graph = st.expect.as_deref().unwrap_or_default();
    let cans = |asked: Vec<&'a String>| {
        let used = crate::without::reached_from(asked.into_iter(), graph);
        graph.iter().filter(move |c| used.contains(c.name.as_str())).map(|c| Blamed::Can(&c.name))
    };
    match blamed {
        Blamed::Member(m) => {
            let mut members = st.workspace.closure(std::slice::from_ref(&m.manifest.name));
            members.reverse();
            let asked = members.iter().flat_map(|m| m.manifest.is_made_of(ReadFrom::Folder)).collect();
            members.into_iter().map(Blamed::Member).chain(cans(asked)).collect()
        }
        Blamed::Can(name) => {
            let asked = graph.iter().filter(|c| c.name == name).flat_map(|c| c.dependencies.keys()).collect();
            [blamed].into_iter().chain(cans(asked)).collect()
        }
    }
}

#[cfg(test)]
mod tests {
    use rack_schema::Manifest;

    use rack_schema::Libraries;

    use super::*;

    /// The file is the one that rack writes, with more libraries in its lists.
    #[test]
    fn a_build_file_says_what_the_crate_its_tests_and_its_script_are_given() {
        let mut m = Manifest::new("wire", "lib", "1.0.0", "0.1.0");
        m.test_dependencies.insert("gauge".into(), "1.0.0".into());
        let shown = rack_project::Shown { script: true, tests: true, ..Default::default() };
        let written = String::from_utf8(rack_project::generate_build(&m, shown).unwrap()).unwrap();
        let names = |l: Libraries| l.iter().map(|l| l.name).collect::<Vec<_>>();
        let read = |build: &str, script: bool| {
            let given = given_by(build, script);
            (names(given.all), names(given.tests))
        };
        assert_eq!((read(&written, false), read(&written, true)), ((vec![], vec![]), (vec!["process"], vec![])), "{written}");
        let std = "        \"@rattle//library/std\",\n";
        let of_tests = "    test_deps = [\n";
        assert!(written.matches(std).count() == 1 && written.matches(of_tests).count() == 1, "{written}");
        let more = written.replace(std, &format!("        \"@rattle//library/alloc\",\n{std}")).replace(of_tests, &format!("{of_tests}        \"@rattle//library/arena\",\n"));
        assert_eq!((read(&more, false), read(&more, true)), ((vec!["alloc"], vec!["arena"]), (vec!["process"], vec![])), "{more}");
    }
}
