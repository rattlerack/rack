//! The quick check of a crate and its tests (rack check, sections 7.6 and 8.2, F21): the toolchain's own
//! trials of the crate's theorem, run over a cache of the last ones', without Bazel. Bazel only
//! prepares it: it builds what the trials read, once for each toolchain and once for each lock.
//!
//! There are two trials, each a theorem of the whole crate: with its tests, and as it ships. The
//! first proves nothing of a crate that has no tests, and says so with a status of 0; so a check rests on what
//! each trial says, never on its status alone ([`rack_project::say`]).
//!
//! A trial gives no verdict, and no build, test or verify reads anything kept here.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::os::unix::fs::{DirBuilderExt, symlink};
use std::path::Path;

use rack_bazel::{Confine, GIVEN_PATH, Spec, Tree, build_tree, read_links};
use rack_failure::{Code, Error, Result};
use rack_project::{Answer, BUILD_FILE, CheckFacts, MANIFEST_FILE, MODULE_FILE, Of, PartAction, Said, decide_check, decide_part, goes_on, member_path, say};
use rack_schema::{LIBRARIES, Libraries};
use rack_toolchain::Inventory;
use rack_transport::Cancel;

use crate::kept::{Part, why};
use crate::proofs::Reusing;
use crate::staged::{Staged, graph_text, same_graph};

/// The folder of a project that is the root module in the sandbox, beside the folders of the modules that its trial reads, as
/// Bazel lays them out.
const MAIN: &str = "_main";
/// The trial's cache, under /scratch.
const STATE: &str = "state";
/// In the project's part: the folders of the project's cans.
const MODULES: &str = "modules";

/// In the project's part too: a trial's script, without the names of the proof files, and the
/// compiler's step that reads the trial's source alone.
fn script_names(of: Of) -> [&'static str; 2] {
    match of {
        Of::WithTests => ["tests.sh", "tests-source.sh"],
        Of::Shipped => ["shipped.sh", "shipped-source.sh"],
    }
}

/// In the project's part: what the trials read of the crate's build script, by the names that Rattle's rules give it in the
/// crate's folder.
const SCRIPTS: &str = "script";

/// Those names, of the crate `name`: the folder of the texts that the crate can include, and the file of options.
fn script_files(name: &str) -> [String; 2] {
    let target = rack_project::script_target(name);
    [format!("{target}.texts"), format!("{target}.options")]
}

/// Where the names of the proof files go in the script.
const PROOF_WORDS: &str = "@RACK_PROOF_WORDS@";

/// Runs the trial whose two scripts it is given and, when it refuses the crate, the step that reads the source alone, to tell a
/// crate that does not compile (3) from one whose proofs do not check (4). The compiler refuses with 1. A trial that a signal
/// ended, or that could not start, has no answer, and its status is the script's; any other status is none either (125). Where the second
/// step has no answer, the crate is refused all the same (5). The file that a trial leaves when it proves nothing is never an
/// earlier trial's.
const RUN: &str = "cd _main; trial=$1 source=$2; shift 2; rm -f \"$RATTLE_DEV_STATE/theorem\"; status=0; bash \"../$trial\" \"$@\" || status=$?; \
case $status in 0) exit 0;; 1) ;; *) [ $status -lt 125 ] || exit $status; exit 125;; esac; \
bash \"../$source\" > /dev/null 2>&1 || status=$((status + $?)); case $status in 1) exit 4;; 2) exit 3;; *) exit 5;; esac";
const DOES_NOT_COMPILE: i32 = 3;
const DOES_NOT_PROVE: i32 = 4;
const REFUSED: i32 = 5;

/// What a quick check works on.
pub struct Quick<'a> {
    st: &'a Staged,
    /// The installed toolchain's inventory.
    inventory: &'a Inventory,
    /// Checks the whole installed toolchain, which Bazel is about to read.
    check_toolchain: &'a dyn Fn() -> Result<()>,
    shared: Part,
    project: Part,
    /// The caches of the trials with the crate's tests and of the crate as it ships.
    tests: Part,
    shipped: Part,
    say: &'a dyn Fn(&str),
    /// Gives the kept proof results to what prepares the project's part.
    reusing: Option<StartReusing<'a>>,
}

/// Starts a reuse of kept proof results, where the toolchain and the run allow one.
pub type StartReusing<'a> = &'a dyn Fn() -> Result<Option<Reusing<'a>>>;

/// How a check ended.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Trial {
    /// The crate and its tests were checked, and no goal is open.
    Passed,
    /// The compiler's own report.
    DoesNotCompile(String),
    DoesNotProve(String),
    /// It does not compile, or a proof of it does not check: what tells the two apart was ended.
    Refused(String),
}

/// How one trial ended.
enum Tried {
    Answered(Answer, String),
    /// It refused the crate, with this report, and rack cannot tell for which of the two reasons.
    Refused(String),
}

fn io_err(what: impl Into<String>) -> impl FnOnce(std::io::Error) -> Error {
    let what = what.into();
    move |e| Error::wrap(Code::Io, e, what)
}

fn unknown(what: &str) -> Error {
    Error::new(Code::Internal, format!("this toolchain's quick check is not one rack knows: {what}"))
}

/// A word in a shell script, as Rattle's rules quote it.
fn quoted(word: &str) -> String {
    format!("'{}'", word.replace('\'', "'\\''"))
}

/// Splits a line of single-quoted and plain words, as Rattle's rules write one.
fn words(line: &str) -> Vec<String> {
    let mut out = Vec::new();
    let (mut word, mut open, mut any) = (String::new(), false, false);
    let mut chars = line.chars();
    while let Some(c) = chars.next() {
        match c {
            '\'' => (open, any) = (!open, true),
            '\\' if !open => word.extend(chars.next()),
            c if c.is_whitespace() && !open => {
                if any || !word.is_empty() {
                    out.push(std::mem::take(&mut word));
                }
                any = false;
            }
            c => word.push(c),
        }
    }
    if any || !word.is_empty() {
        out.push(word);
    }
    out
}

/// The options that name a project's specs and proofs to the trial, as Rattle's rules name them:
/// lemmas/ stands for specs/Lemmas/, and proofs/Impls goes with the specs too. `at` leads from the
/// folder the trial runs in to the crate's.
fn proof_words(files: &BTreeSet<String>, at: &str) -> String {
    let under = |folder: &'static str| files.iter().filter_map(move |f| f.strip_prefix(folder).map(|rest| (f, rest)));
    let mut out = Vec::new();
    let mut add = |option: &str, name: String, file: &str| out.extend([quoted(option), quoted(&format!("{name}={at}{file}"))]);
    for (file, rest) in under("lemmas/") {
        add("--spec", format!("Lemmas/{rest}"), file);
    }
    for (file, rest) in under("specs/") {
        add("--spec", rest.to_string(), file);
    }
    for (file, rest) in under("proofs/") {
        if rest == "Impls.antt" || rest.starts_with("Impls/") {
            add("--spec", format!("../{file}"), file);
        }
    }
    for (file, rest) in under("proofs/") {
        add("--antt", rest.to_string(), file);
    }
    out.join(" ")
}

/// The .antt files of a staged project, by path in it.
fn proof_files(root: &Path) -> Result<BTreeSet<String>> {
    fn walk(root: &Path, dir: &Path, out: &mut BTreeSet<String>) -> std::io::Result<()> {
        for e in fs::read_dir(dir)? {
            let path = e?.path();
            if path.is_dir() {
                walk(root, &path, out)?;
            } else if path.extension().is_some_and(|e| e == "antt") {
                out.insert(path.strip_prefix(root).expect("a walked path lies under its root").to_string_lossy().into_owned());
            }
        }
        Ok(())
    }
    let mut out = BTreeSet::new();
    for tree in ["lemmas", "specs", "proofs"] {
        let dir = root.join(tree);
        if dir.is_dir() {
            walk(root, &dir, &mut out).map_err(io_err(format!("cannot read {}", dir.display())))?;
        }
    }
    Ok(out)
}

/// The two scripts of a project's part, from the one Bazel wrote for a project with these files.
fn scripts(written: &str, files: &BTreeSet<String>, at_crate: &str) -> Result<(String, String)> {
    let named = proof_words(files, at_crate);
    // Where a list of options is empty, the rules leave the spaces around it.
    let mut written = written.to_string();
    while written.contains("'  '") {
        written = written.replace("'  '", "' '");
    }
    if !named.is_empty() && written.matches(&named).count() != 1 {
        return Err(unknown("it names the proof files another way"));
    }
    let mut lines = written.lines().filter(|l| l.starts_with("./") && l.contains(" theorem "));
    let (Some(line), None) = (lines.next(), lines.next()) else { return Err(unknown("it does not run one theorem step")) };
    let trial = if named.is_empty() {
        // The names go before the crate's root, the last word.
        let (before, root) = line.rsplit_once(' ').ok_or_else(|| unknown("its theorem step has no root"))?;
        written.replacen(line, &format!("{before} {PROOF_WORDS} {root}"), 1)
    } else {
        written.replacen(&named, PROOF_WORDS, 1)
    };
    let all = words(line);
    let at = |word: &str| all.iter().position(|w| w == word).ok_or_else(|| unknown(&format!("its theorem step has no {word}")));
    let (from, to) = (at("--trial")? + 1, at("--logic-hashes")?);
    let mut source: Vec<String> = all.get(from..to).ok_or_else(|| unknown("its options are in another order"))?.to_vec();
    for pair in all.windows(2) {
        if pair[0] == "--interface" || pair[0] == "--codegen-interface" {
            source.extend_from_slice(pair);
        }
    }
    source.push(all.last().expect("a line with words").clone());
    let source: Vec<String> = source.iter().map(|w| quoted(w)).collect();
    Ok((trial, format!("exec {} mir --output \"$TMPDIR/source.mir\" {}\n", quoted(&all[0]), source.join(" "))))
}

/// The interfaces that the step names which reads a trial's source, by path among the modules: a module's folder and then what is in
/// it. The step runs in the folder of the root module.
fn interface_paths(script: &str) -> Result<Vec<String>> {
    let all = words(script);
    let paths = all.windows(2).filter(|w| w[0] == "--interface").map(|w| {
        let path = w[1].strip_prefix("./").unwrap_or(&w[1]);
        let path = path.strip_prefix("../").or_else(|| path.strip_prefix("external/")).ok_or_else(|| unknown(&format!("an interface at {path}")))?;
        let names = path.split('/').all(|p| !matches!(p, "" | "." | ".."));
        if names { Ok(path.to_string()) } else { Err(unknown(&format!("an interface at {path}"))) }
    });
    paths.collect()
}

/// The path from the toolchain's folder that a link of a prepared part leads to.
fn in_toolchain(target: &str) -> Result<&str> {
    let rel = target.strip_prefix(rack_bazel::TOOLCHAIN_PATH).and_then(|rest| rest.strip_prefix('/'));
    rel.ok_or_else(|| Error::new(Code::Integrity, format!("a quick check's file leads to {target}, outside the toolchain")))
}

/// What Bazel built for a project's trials.
struct Prepared {
    /// The scripts it wrote, of the trial with the crate's tests and of the crate as it ships.
    scripts: [(Of, String); 2],
    /// The folders of the modules they read, on the host.
    modules: std::path::PathBuf,
    /// The links in them, into the toolchain.
    links: BTreeMap<String, String>,
    /// What they read of the crate's build script, if it has one, on the host.
    script: Option<std::path::PathBuf>,
}

/// Has Bazel build what a project's trials read, and exports it to `out`. The trial of the crate as it
/// ships reads nothing that the one with its tests does not.
fn prepare(cancel: &Cancel, s: &dyn Confine, st: &Staged, input: &Path, out: &Path) -> Result<Prepared> {
    let (name, own) = (&st.targets[0], own_folder(st));
    let (target, shipped) = (format!("{name}.tests.dev"), format!("{name}.dev"));
    let tree = format!("{}/{target}.runfiles", st.built(name));
    let result = format!("{}/{shipped}", st.built(name));
    let (_, built) = build_tree(cancel, s, &st.bazel_workspace(input), &[st.label(name, &target), st.label(name, &shipped)], std::slice::from_ref(&result), &tree, out);
    built.map_err(|e| st.explained(e))?;
    let modules = out.join("trees").join(&tree);
    let read = |script: std::path::PathBuf| fs::read_to_string(&script).map_err(io_err(format!("cannot read {}", script.display())));
    let scripts = [(Of::WithTests, read(modules.join(&own).join(&target))?), (Of::Shipped, read(out.join("results").join(&result))?)];
    let script = if st.has_script_of(name) { Some(keep_script(&modules.join(&own), name, &out.join(SCRIPTS)).map_err(io_err("cannot keep what the build script left"))?) } else { None };
    // The project's own files are staged for each check, and Bazel's lists serve no trial.
    for name in [own.as_str(), MAIN, "MANIFEST", "_repo_mapping"] {
        rack_project::remove_tree(&modules.join(name)).map_err(io_err("cannot clear what Bazel exported"))?;
    }
    let links = read_links(out, &tree)?.into_iter().filter(|(at, _)| ![own.as_str(), MAIN].contains(&top(at))).collect();
    Ok(Prepared { scripts, modules, links, script })
}

/// Moves what Bazel made of the crate's build script from the crate's folder to `kept`.
fn keep_script(own: &Path, name: &str, kept: &Path) -> std::io::Result<std::path::PathBuf> {
    fs::create_dir_all(kept)?;
    for file in script_files(name) {
        // Bazel lays out no folder that holds nothing.
        if own.join(&file).exists() { fs::rename(own.join(&file), kept.join(&file))? } else { fs::create_dir(kept.join(&file))? }
    }
    Ok(kept.to_path_buf())
}

/// What a crate is given besides libraries, by its build script and its rack.toml.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Written {
    /// The texts that the crate can include, each by its path in `OUT_DIR`.
    pub texts: Vec<(String, String)>,
    /// The options that the compiler takes for it, each with its value.
    pub options: Vec<(String, String)>,
}

/// Reads what [`keep_script`] kept in `kept`.
fn written(kept: &Path, name: &str) -> Result<Written> {
    fn walk(dir: &Path, path: &str, out: &mut Vec<(String, String)>) -> std::io::Result<()> {
        for e in fs::read_dir(dir)? {
            let e = e?;
            let path = format!("{path}{}", e.file_name().to_str().ok_or_else(|| std::io::Error::other("a name there is not UTF-8"))?);
            // The rules lay out some of them as links.
            if fs::metadata(e.path())?.is_dir() { walk(&e.path(), &format!("{path}/"), out)? } else { out.push((path, fs::read_to_string(e.path())?)) }
        }
        Ok(())
    }
    let [texts, options] = script_files(name).map(|file| kept.join(file));
    let mut all = Written::default();
    walk(&texts, "", &mut all.texts).map_err(io_err(format!("cannot read {}", texts.display())))?;
    all.texts.sort();
    let said = fs::read_to_string(&options).map_err(io_err(format!("cannot read {}", options.display())))?;
    let mut lines = said.lines();
    while let Some(option) = lines.next() {
        let value = lines.next().ok_or_else(|| unknown(&format!("{} ends with an option that has no value", options.display())))?;
        all.options.push((option.to_string(), value.to_string()));
    }
    Ok(all)
}

/// A crate of nothing, made in the folder `temp`, whose build has the toolchain's own parts prepared as `st` would have them. It is none of
/// `st`'s crates, so it takes nothing that is said of those. It is `given` the libraries that the toolchain has, which not every crate is: they are
/// prepared here for those that are.
fn seed(st: &Staged, temp: &Path, given: Libraries) -> Result<Staged> {
    let top = rack_project::init(temp, "seed", "lib", &st.toolchain)?.path;
    let mut manifest = rack_project::read_manifest(&top)?;
    manifest.const_eval = true;
    let mut shown = rack_project::project_shows(&top)?;
    shown.given.own = given;
    let overrides = BTreeMap::from([(MANIFEST_FILE.to_string(), manifest.text().into_bytes()), (BUILD_FILE.to_string(), rack_project::generate_build(&manifest, shown)?)]);
    let workspace = rack_project::Workspace::alone(manifest, vec![])?;
    let (state, targets) = (top.join(rack_project::STATE_DIR), vec!["seed".to_string()]);
    let (scripts, code, cans) = Default::default();
    Ok(Staged { top, state, workspace, targets, releases: vec![], cas_dir: None, overrides, expect: None, results: None, scripts, code, cans, ..st.clone() })
}

/// The libraries that the toolchain has, but for those that every crate is given.
fn libraries_of(st: &Staged, inventory: &Inventory) -> Libraries {
    let has = |name: &str| inventory.contains_key(&format!("{}/library/{name}/BUILD.bazel", st.toolchain.bazel.module));
    LIBRARIES.iter().filter(|l| has(l.name)).filter_map(|l| Libraries::named(l.name)).collect()
}

/// The folder of the crate checked, among those of the modules that its trial reads.
fn own_folder(st: &Staged) -> String {
    if st.workspace.is_apart() { rack_bazel::can_repo(&st.targets[0]) } else { MAIN.into() }
}

/// What leads to the crate's folder from the one its trial runs in, the root module's.
fn to_own(st: &Staged) -> String {
    if st.workspace.is_apart() { format!("../{}/", own_folder(st)) } else { String::new() }
}

fn top(path: &str) -> &str {
    path.split('/').next().unwrap_or(path)
}

fn folders(dir: &Path) -> Result<BTreeSet<String>> {
    let entries = fs::read_dir(dir).map_err(io_err(format!("cannot read {}", dir.display())))?;
    Ok(entries.flatten().map(|e| e.file_name().to_string_lossy().into_owned()).collect())
}

impl<'a> Quick<'a> {
    /// The check of the one target of a frozen project whose rack.lock is `lock`, with the toolchain that its archive's
    /// digest names. `prepared` holds the parts that projects share.
    #[allow(clippy::too_many_arguments)]
    pub fn new(st: &'a Staged, inventory: &'a Inventory, check_toolchain: &'a dyn Fn() -> Result<()>, prepared: &Path, toolchain_sha256: &str, lock: &[u8], say: &'a dyn Fn(&str)) -> Result<Quick<'a>> {
        // Raised when what a part holds changes.
        let format = 5;
        let listed: String = inventory.iter().map(|(path, digest)| format!("{digest}  {path}\n")).collect();
        let toolchain_key = rack_project::sha256(format!("{format}\n{toolchain_sha256}\n{:?}\n{listed}", libraries_of(st, inventory)).as_bytes());
        let kept = st.state.join("check");
        // Each member of a workspace has its own.
        let kept = if st.workspace.is_apart() { kept.join(&st.targets[0]) } else { kept };
        // The lock has the digests of the BUILD.bazel files, and not what a build script changed since.
        let cache_key = rack_project::sha256(format!("{toolchain_key}\n{}\n{:?}", rack_project::sha256(lock), st.workspace.asked).as_bytes());
        Ok(Quick {
            st,
            inventory,
            check_toolchain,
            project: Part { dir: kept.join("project"), key: project_key(&toolchain_key, lock, st)? },
            tests: Part { dir: kept.join("cache"), key: cache_key.clone() },
            shipped: Part { dir: kept.join("shipped-cache"), key: cache_key },
            shared: Part { dir: prepared.join(toolchain_sha256), key: toolchain_key },
            say,
            reusing: None,
        })
    }

    /// The check, with what it prepares of the project taking kept proof results.
    pub fn with_results(mut self, reusing: StartReusing<'a>) -> Quick<'a> {
        self.reusing = Some(reusing);
        self
    }

    /// Makes what is missing or cannot be used, saying so, and holds the shared part: until the lock
    /// returned is dropped, no other check replaces it and no prune removes it.
    pub fn prepare(&self, cancel: &Cancel, s: &dyn Confine, prepared: &Path, wait: rack_project::Wait) -> Result<rack_project::Lock> {
        rack_project::ensure_private_dir(prepared)?;
        let name = self.shared.dir.file_name().unwrap_or_default().to_string_lossy();
        let at = prepared.join(format!("{name}.lock"));
        let wait = wait.or(rack_project::DEFAULT_PROJECT_WAIT);
        loop {
            let held = rack_project::acquire_shared_telling(&at, wait)?;
            if decide_part(self.shared.look()) == PartAction::Use {
                self.make(cancel, s)?;
                return Ok(held);
            }
            held.release()?;
            let alone = rack_project::acquire_telling(&at, wait)?;
            // Another check may have made it meanwhile.
            let action = decide_part(self.shared.look());
            if action != PartAction::Use {
                (self.check_toolchain)()?;
                (self.say)(&reason(action, &format!("preparing toolchain {} for quick checks, once for all projects", self.st.toolchain.id)));
                self.make_shared(cancel, s)?;
            }
            alone.release()?;
        }
    }

    /// Holds the shared part as it is, as [`Quick::prepare`] does, but makes nothing: there is none to hold where no check ever ran. It waits so
    /// long for a check that prepares it.
    pub fn hold(&self, prepared: &Path, wait: std::time::Duration) -> Result<Option<rack_project::Lock>> {
        let name = self.shared.dir.file_name().unwrap_or_default().to_string_lossy();
        let at = prepared.join(format!("{name}.lock"));
        if !at.exists() { Ok(None) } else { rack_project::acquire_shared(&at, Some(wait)).map(Some) }
    }

    /// The interfaces that the crate is compiled with, in the order that the compiler is given them, each by its crate's name: those that a
    /// check has prepared for this very lock and toolchain, or nothing where none has since. The caller holds the shared part.
    pub fn interfaces(&self) -> Result<Option<Vec<(String, Vec<u8>)>>> {
        let f = self.facts();
        if decide_part(f.shared) != PartAction::Use || decide_part(f.project) != PartAction::Use {
            return Ok(None);
        }
        let [_, script] = script_names(Of::WithTests);
        let at = self.project.files().join(script);
        let script = fs::read_to_string(&at).map_err(io_err(format!("cannot read {}", at.display())))?;
        let kept = [(&self.project, format!("{MODULES}/")), (&self.shared, String::new())];
        let links = [self.project.links()?, self.shared.links()?];
        let read = |path: &str| {
            for ((part, below), links) in kept.iter().zip(&links) {
                let at = format!("{below}{path}");
                // A link names the sandbox's path of a file that the toolchain brings.
                if let Some(target) = links.get(&at) {
                    return self.of_toolchain(in_toolchain(target)?);
                }
                let host = part.files().join(at);
                if host.is_file() {
                    return fs::read(&host).map_err(io_err(format!("cannot read {}", host.display())));
                }
            }
            Err(unknown(&format!("nothing was prepared at {path}")))
        };
        interface_paths(&script)?.into_iter().map(|path| {
            let name = path.rsplit('/').next().and_then(|f| f.strip_suffix(".rti")).ok_or_else(|| unknown(&format!("{path} is no interface")))?;
            Ok((name.to_string(), read(&path)?))
        }).collect::<Result<Vec<_>>>().map(Some)
    }

    /// What the crate is compiled with that its source does not say, and that a type may rest on: the features of its rack.toml, and what its build script
    /// gave it, as the last check has it, which has to have prepared it ([`Quick::interfaces`]). The edition is not here: no type rests on it, and
    /// `rattle-names` takes no such option.
    pub fn written(&self) -> Result<Written> {
        let name = &self.st.targets[0];
        let mut all = if self.st.has_script_of(name) { written(&self.project.files().join(SCRIPTS), name)? } else { Written::default() };
        let features = self.st.member(name).manifest.crate_features.iter().map(|f| ("--feature".to_string(), f.clone()));
        all.options.splice(0..0, features);
        Ok(all)
    }

    /// What the check does about each part.
    fn facts(&self) -> CheckFacts {
        CheckFacts { shared: self.shared.look(), project: self.project.look(), tests: self.tests.look(), shipped: self.shipped.look() }
    }

    /// Makes the project's own parts where they are missing or cannot be used.
    fn make(&self, cancel: &Cancel, s: &dyn Confine) -> Result<()> {
        let plan = decide_check(self.facts());
        if plan.project != PartAction::Use {
            (self.check_toolchain)()?;
            (self.say)(&reason(plan.project, &format!("preparing {} for quick checks", self.st.targets[0])));
            self.make_project(cancel, s)?;
        }
        for (action, whose) in [(plan.tests, "cache"), (plan.shipped, "cache of the crate without its tests")] {
            if let PartAction::Remake(why_) = action {
                (self.say)(&format!("starting the quick check's {whose} again: {}", why(why_)));
            }
        }
        Ok(())
    }

    /// The part every project shares is made from a crate of rack's own, in a sandbox that holds no
    /// project's files. That crate says const-eval, so that the part has the library's layouts for
    /// the projects that say it too.
    fn make_shared(&self, cancel: &Cancel, s: &dyn Confine) -> Result<()> {
        let temp = self.shared.workshop()?;
        let result = (|| {
            let st = seed(self.st, &temp, libraries_of(self.st, self.inventory))?;
            let made = prepare(cancel, s, &st, &st.stage(s.root())?, &temp.join("out"))?;
            self.shared.put(&made.modules, &made.links)
        })();
        let _ = rack_project::remove_tree(&temp);
        result
    }

    /// The project's own part: its cans' folders, and its scripts.
    fn make_project(&self, cancel: &Cancel, s: &dyn Confine) -> Result<()> {
        let temp = self.project.workshop()?;
        let result = (|| {
            let input = self.st.stage(s.root())?;
            let made = (|| {
                let graph = self.st.resolve_staged(cancel, s, &input)?.graph;
                if let Some(expect) = &self.st.expect
                    && !same_graph(&graph, expect)
                {
                    return Err(Error::new(Code::StaleLock, format!("Bazel resolves the frozen inputs to {}, not the graph rack.lock pins ({}): run `rack lock`", graph_text(&graph), graph_text(expect))));
                }
                let sources = temp.join("sources");
                self.st.copy_sources(self.st.member(&self.st.targets[0]), &sources)?;
                let reusing = self.reusing.map_or(Ok(None), |start| start())?;
                let st = Staged { results: reusing.as_ref().map(Reusing::given), ..self.st.clone() };
                let prepared = prepare(cancel, s, &st, &input, &temp.join("out"))?;
                if let Some(r) = reusing {
                    r.finish(&temp.join("out"), true)?;
                }
                Ok((prepared, proof_files(&sources)?))
            })();
            let _ = rack_project::remove_tree(&input);
            let (made, files) = made?;
            let part = temp.join("part");
            fs::create_dir_all(part.join(MODULES)).map_err(io_err("cannot prepare the project"))?;
            for (of, written) in &made.scripts {
                let (trial, source) = scripts(written, &files, &to_own(self.st))?;
                for (name, text) in script_names(*of).into_iter().zip([trial, source]) {
                    fs::write(part.join(name), text).map_err(io_err("cannot prepare the project"))?;
                }
            }
            if let Some(script) = &made.script {
                fs::rename(script, part.join(SCRIPTS)).map_err(io_err("cannot prepare the project"))?;
            }
            // What the toolchain alone decides is the shared part's: a project's copy of it is not kept.
            let shared = folders(&self.shared.files())?;
            for module in folders(&made.modules)?.difference(&shared) {
                fs::rename(made.modules.join(module), part.join(MODULES).join(module)).map_err(io_err("cannot prepare the project"))?;
            }
            let links = made.links.into_iter().filter(|(at, _)| !shared.contains(top(at))).map(|(at, to)| (format!("{MODULES}/{at}"), to)).collect();
            self.project.put(&part, &links)
        })();
        let _ = rack_project::remove_tree(&temp);
        result
    }

    /// Copies the toolchain's files that the trial reads to `to`, each hashed as it is read, so that what
    /// was checked is what the sandbox is given.
    fn copy_toolchain(&self, cancel: &Cancel, to: &Path) -> Result<()> {
        for target in self.shared.links()?.values().chain(self.project.links()?.values()) {
            let rel = in_toolchain(target)?;
            let file = to.join(rel);
            if file.exists() {
                continue;
            }
            if cancel.is_cancelled() {
                return Err(rack_toolchain::cancelled());
            }
            let data = self.of_toolchain(rel)?;
            let parent = file.parent().expect("a file lies in a folder");
            fs::create_dir_all(parent).and_then(|()| fs::write(&file, data)).map_err(io_err(format!("cannot stage the toolchain's {rel}")))?;
        }
        Ok(())
    }

    /// A file of the installed toolchain, which has to be as it was installed.
    fn of_toolchain(&self, rel: &str) -> Result<Vec<u8>> {
        let data = fs::read(self.st.toolchain_dir.join(rel)).map_err(|e| self.damaged(rel, &e.to_string()))?;
        if self.inventory.get(rel) != Some(&rack_project::sha256(&data)) {
            return Err(self.damaged(rel, "it no longer matches files.sha256"));
        }
        Ok(data)
    }

    fn damaged(&self, rel: &str, why: &str) -> Error {
        let id = &self.st.toolchain.id;
        rack_toolchain::damaged(id, format!("{rel}: {why}")).with("file", rel)
    }

    /// Runs the trials, of the functions whose names start with `only` or of all. Every part but the
    /// caches is ready.
    pub fn trial(&self, cancel: &Cancel, s: &dyn Confine, only: Option<&str>) -> Result<Trial> {
        self.st.validate()?;
        let temp = self.tests.workshop()?;
        let result = self.trials_in(cancel, s, only, &temp);
        let _ = rack_project::remove_tree(&temp);
        result
    }

    /// The crate with its tests is tried first, since what it finds of the crate itself needs no
    /// other trial to report it.
    fn trials_in(&self, cancel: &Cancel, s: &dyn Confine, only: Option<&str>, temp: &Path) -> Result<Trial> {
        let staged = self.stage(cancel, s.root(), temp)?;
        // A refusal of either is the check's, whatever the other would say.
        let (tests, tests_said) = match self.try_one(cancel, s, only, temp, &staged, Of::WithTests)? {
            Tried::Answered(answer, said) => (answer, said),
            Tried::Refused(report) => return Ok(Trial::Refused(report)),
        };
        let (shipped, shipped_said) = match goes_on(tests).then(|| self.try_one(cancel, s, only, temp, &staged, Of::Shipped)).transpose()? {
            Some(Tried::Answered(answer, said)) => (answer, said),
            Some(Tried::Refused(report)) => return Ok(Trial::Refused(report)),
            None => (Answer::NotRun, String::new()),
        };
        let of = |of: Of| if of == Of::WithTests { tests_said.clone() } else { shipped_said.clone() };
        let name = &self.st.targets[0];
        match (say(tests, shipped), only) {
            (Said::NoOpenGoals, _) => Ok(Trial::Passed),
            (Said::DoesNotCompile(it), _) => Ok(Trial::DoesNotCompile(of(it))),
            (Said::DoesNotProve(it), _) => Ok(Trial::DoesNotProve(of(it))),
            (Said::NoSuchName, Some(only)) => Err(Error::new(Code::InvalidArgument, format!("no function's name starts with {only:?}")).with("name", only)),
            (Said::NoSuchName, None) | (Said::CannotTell, _) => {
                let said = format!("{tests_said}{shipped_said}");
                Err(unknown(&format!("rack cannot tell from its answer that {name} and its tests were checked, so take nothing as proved: run `rack build`")).with("diagnostics", said))
            }
        }
    }

    /// Stages what both trials read in `temp`, for a sandbox whose paths lie under `root`.
    fn stage(&self, cancel: &Cancel, root: &str, temp: &Path) -> Result<TrialInputs> {
        let (input, toolchain) = (temp.join("input"), temp.join("toolchain"));
        for dir in [&input.join(MAIN), &toolchain] {
            fs::DirBuilder::new().recursive(true).mode(0o755).create(dir).map_err(io_err("cannot stage the check"))?;
        }
        let own = input.join(own_folder(self.st));
        self.st.copy_sources(self.st.member(&self.st.targets[0]), &own)?;
        if self.st.has_script_of(&self.st.targets[0]) {
            for file in script_files(&self.st.targets[0]) {
                copy_all(&self.project.files().join(SCRIPTS).join(&file), &own.join(&file)).map_err(io_err("cannot stage what the build script left"))?;
            }
        }
        self.copy_toolchain(cancel, &toolchain)?;
        let named = proof_words(&proof_files(&own)?, &to_own(self.st));
        for name in [Of::WithTests, Of::Shipped].into_iter().flat_map(script_names) {
            let script = fs::read_to_string(self.project.files().join(name)).map_err(io_err(format!("cannot read {name}")))?;
            fs::write(input.join(name), script.replacen(PROOF_WORDS, &named, 1)).map_err(io_err("cannot stage the check"))?;
        }
        let mut parts = BTreeMap::new();
        let mut links = BTreeMap::new();
        for (part, kept, below) in [("shared", &self.shared, ""), ("project", &self.project, MODULES)] {
            let dir = kept.files().join(below);
            let mut seen = part.to_string();
            if !root.is_empty() {
                seen.push_str("-seen");
                let prefix = if below.is_empty() { String::new() } else { format!("{below}/") };
                let inside = kept.links()?.into_iter().filter_map(|(at, to)| Some((at.strip_prefix(&prefix)?.to_string(), to))).collect();
                let view = temp.join(&seen);
                lay_view(&dir, &inside, &format!("{GIVEN_PATH}/{part}"), root, "", &view).map_err(io_err(format!("cannot stage {}", dir.display())))?;
                parts.insert(seen.clone(), view);
            }
            for module in folders(&dir)? {
                links.insert(module.clone(), format!("{GIVEN_PATH}/{seen}/{module}"));
            }
            parts.insert(part.to_string(), dir);
        }
        Ok(TrialInputs { input, toolchain, parts, links })
    }

    /// Runs one trial over its own cache, and gives its answer with all that it wrote.
    fn try_one(&self, cancel: &Cancel, s: &dyn Confine, only: Option<&str>, temp: &Path, staged: &TrialInputs, of: Of) -> Result<Tried> {
        let (cache, out) = match of {
            Of::WithTests => (&self.tests, temp.join("out-tests")),
            Of::Shipped => (&self.shipped, temp.join("out-shipped")),
        };
        let (mut given, mut copies) = (staged.parts.clone(), BTreeMap::new());
        if decide_part(cache.look()) == PartAction::Use {
            given.insert("cache".into(), cache.files());
            copies.insert(STATE.to_string(), format!("{GIVEN_PATH}/cache"));
        }
        let mut command: Vec<String> = ["bash", "-c", RUN, "rack-check"].into_iter().chain(script_names(of)).map(String::from).collect();
        command.extend(only.iter().flat_map(|name| ["--only".to_string(), name.to_string()]));
        let said = std::sync::Arc::new(std::sync::Mutex::new(Vec::<u8>::new()));
        let spec = Spec {
            toolchain: Some(staged.toolchain.clone()),
            input: Some(staged.input.clone()),
            given,
            copies,
            links: staged.links.clone(),
            command,
            env: BTreeMap::from([
                ("RATTLE_DEV_STATE".to_string(), format!("{}{}/{STATE}", s.root(), rack_bazel::SCRATCH_PATH)),
                // Rattle's script gives the trial as many threads as nproc counts, which are the host's
                // processors unless this says otherwise.
                ("OMP_NUM_THREADS".to_string(), self.st.jobs.to_string()),
            ]),
            trees: vec![Tree { path: STATE.into(), always: true }],
            export_dir: Some(out.clone()),
            stdout: Some(said.clone() as rack_bazel::Sink),
            stderr: Some(said.clone() as rack_bazel::Sink),
            limits: self.st.limits,
            watch_room: true,
            ..Spec::default()
        };
        let ended = s.run(cancel, &spec)?;
        let said = String::from_utf8_lossy(&said.lock().expect("the check's output is never poisoned")).into_owned();
        if let Some(e) = ended.watchdog_ended("the check", &self.st.limits).or_else(|| ended.limit_reached("the check", &self.st.limits, self.st.jobs, &said)).or_else(|| ended.without_answer("the check", &said)) {
            return Err(e);
        }
        let Some(answer) = answer(&self.st.targets[0], ended.exit_code, &said, only) else {
            if ended.exit_code == REFUSED {
                return Ok(Tried::Refused(said));
            }
            return Err(rack_bazel::unfinished("the check ended without an answer of the prover's", None).with("diagnostics", rack_bazel::excerpt(&said)));
        };
        // A failed trial's cache serves the next one as well.
        let made = out.join("trees").join(STATE);
        if made.is_dir() {
            cache.put(&made, &BTreeMap::new())?;
        }
        Ok(Tried::Answered(answer, said))
    }
}

/// Copies a file or a folder of a part, which holds plain files alone.
fn copy_all(from: &Path, to: &Path) -> std::io::Result<()> {
    if !fs::symlink_metadata(from)?.is_dir() {
        return fs::write(to, fs::read(from)?);
    }
    fs::create_dir(to)?;
    fs::read_dir(from)?.try_for_each(|e| e.and_then(|e| copy_all(&e.path(), &to.join(e.file_name()))))
}

/// Lays out in the new folder `to` what a part's folder `dir`, given to the sandbox at `inside`, holds below `rel`. A part's
/// links name the sandbox's paths, which lie under `root` on a Mac, in another folder for each sandbox that runs. So each
/// link leads there, and all else is a link to where it is given: a folder without links below it is one.
fn lay_view(dir: &Path, links: &BTreeMap<String, String>, inside: &str, root: &str, rel: &str, to: &Path) -> std::io::Result<()> {
    fs::DirBuilder::new().mode(0o755).create(to)?;
    for e in fs::read_dir(dir.join(rel))? {
        let name = e?.file_name().into_string().map_err(|_| std::io::Error::other("a name that is not UTF-8"))?;
        let at = if rel.is_empty() { name.clone() } else { format!("{rel}/{name}") };
        let below = format!("{at}/");
        let target = match links.get(&at) {
            Some(target) => format!("{root}{target}"),
            None if links.range(below.clone()..).next().is_some_and(|(link, _)| link.starts_with(&below)) => {
                lay_view(dir, links, inside, root, &at, &to.join(name))?;
                continue;
            }
            None => format!("{root}{inside}/{at}"),
        };
        symlink(target, to.join(name))?;
    }
    Ok(())
}

/// What both trials of a check read, staged on the host.
struct TrialInputs {
    input: std::path::PathBuf,
    toolchain: std::path::PathBuf,
    parts: BTreeMap<String, std::path::PathBuf>,
    links: BTreeMap<String, String>,
}

/// What a trial of the crate `name` answered, from its status and all that it wrote; `None` for a
/// status that is no answer, or that does not say which it is. A status of 0 is a pass only with the line that Rattle's script
/// ends a pass with: a trial that checked nothing has that status too.
fn answer(name: &str, status: i32, said: &str, only: Option<&str>) -> Option<Answer> {
    let last = said.lines().rev().find(|l| !l.trim().is_empty()).unwrap_or_default();
    let given = only.map(|only| format!(", given --only {only}")).unwrap_or_default();
    Some(match status {
        0 if last.starts_with(&format!("{name} passes its trial{given}. ")) => Answer::Passed,
        0 if last == format!("{name} has no tests to prove.") => Answer::NoTests,
        0 => Answer::Unclear,
        DOES_NOT_COMPILE => Answer::DoesNotCompile,
        DOES_NOT_PROVE | REFUSED if only.is_some_and(|only| said.contains(&format!("no function's name starts with `{only}`"))) => Answer::NoName,
        DOES_NOT_PROVE => Answer::DoesNotProve,
        _ => return None,
    })
}

fn reason(action: PartAction, doing: &str) -> String {
    match action {
        PartAction::Remake(r) => format!("{doing}: {}", why(r)),
        _ => doing.to_string(),
    }
}

/// What the project's part is made from, beside the toolchain: the lock, the crate's generated files,
/// the name of its root, which its scripts give, and all the sources of the workspace's members below it, whose interfaces and contracts the
/// part holds, with what the build scripts of all of them left.
fn project_key(toolchain_key: &str, lock: &[u8], st: &Staged) -> Result<String> {
    let mut all = format!("{toolchain_key}\n{}\n", rack_project::sha256(lock));
    let own = st.member(&st.targets[0]);
    let (mut left, mut made) = (String::new(), String::new());
    all.push_str(&format!("{}\n", own.root(&st.top)));
    let mut add = |path: &Path, shown: &str| -> Result<()> {
        let data = fs::read(path).map_err(io_err(format!("cannot read {shown}")))?;
        all.push_str(&format!("{shown} {}\n", rack_project::sha256(&data)));
        Ok(())
    };
    fn walk(path: &Path, shown: &str, add: &mut dyn FnMut(&Path, &str) -> Result<()>) -> Result<()> {
        if !fs::symlink_metadata(path).is_ok_and(|m| m.is_dir()) {
            return add(path, shown);
        }
        let mut entries: Vec<_> = fs::read_dir(path).and_then(|d| d.collect::<std::io::Result<_>>()).map_err(io_err(format!("cannot read {shown}")))?;
        entries.sort_by_key(|e: &fs::DirEntry| e.file_name());
        entries.iter().try_for_each(|e| walk(&e.path(), &format!("{shown}/{}", e.file_name().to_string_lossy()), add))
    }
    for m in st.workspace.closure(&st.targets) {
        for name in [MODULE_FILE, BUILD_FILE] {
            let file = member_path(&m.folder, name);
            add(&st.top.join(&file), &file)?;
        }
        if m.is_bin() {
            // Which of its package's cans it names, and what else its own files show, are in no file of the package's.
            made.push_str(&format!("{} {}\n", m.manifest.name, st.generated_for(m)?));
        }
        if let Some(script) = st.scripts.get(m.package()) {
            left.push_str(&format!("{} left {}\n", m.manifest.name, script.left()?));
        }
        if m.manifest.name == st.targets[0] {
            continue;
        }
        for tree in rack_project::SOURCE_FOLDERS {
            let tree = member_path(&m.folder, tree);
            if st.top.join(&tree).exists() {
                walk(&st.top.join(&tree), &tree, &mut add)?;
            }
        }
    }
    for (can, script) in st.scripts.iter().filter(|(name, _)| st.workspace.by_name(name).is_none()) {
        left.push_str(&format!("the can {can} left {}\n", script.left()?));
    }
    Ok(rack_project::sha256(format!("{all}{made}{left}").as_bytes()))
}

/// Removes the parts in `prepared` that no check is using, and what ended preparations left. It
/// returns the bytes it removed and those it kept.
pub(crate) fn prune(prepared: &Path) -> Result<(u64, u64)> {
    fn size(path: &Path) -> std::io::Result<u64> {
        let m = fs::symlink_metadata(path)?;
        if !m.is_dir() {
            return Ok(if m.is_file() { m.len() } else { 0 });
        }
        fs::read_dir(path)?.map(|e| size(&e?.path())).sum()
    }
    let (mut removed, mut retained) = (0, 0);
    let read = |e| Error::wrap(Code::Io, e, format!("cannot read {}", prepared.display()));
    let locks: Vec<_> = match fs::read_dir(prepared) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok((0, 0)),
        entries => entries.map_err(read)?.flatten().map(|e| e.path()).filter(|p| p.extension().is_some_and(|e| e == "lock")).collect(),
    };
    for lock in locks {
        let part = lock.with_extension("");
        match rack_project::acquire(&lock, Some(std::time::Duration::ZERO)) {
            Err(e) if e.code == Code::Locked => retained += if part.exists() { size(&part).map_err(read)? } else { 0 },
            Err(e) => return Err(e),
            Ok(held) => {
                removed += if part.exists() { size(&part).map_err(read)? } else { 0 };
                rack_project::remove_tree(&part).map_err(io_err(format!("cannot remove {}", part.display())))?;
                held.release()?;
            }
        }
    }
    Ok((removed, retained))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn files(names: &[&str]) -> BTreeSet<String> {
        names.iter().map(|n| n.to_string()).collect()
    }

    #[test]
    fn proof_files_are_named_as_the_rules_name_them() {
        let all = files(&["lemmas/A.antt", "specs/Lib.antt", "specs/deep/B.antt", "proofs/Impls.antt", "proofs/Impls/C.antt", "proofs/Lib.antt"]);
        assert_eq!(
            proof_words(&all, ""),
            "'--spec' 'Lemmas/A.antt=lemmas/A.antt' '--spec' 'Lib.antt=specs/Lib.antt' '--spec' 'deep/B.antt=specs/deep/B.antt' '--spec' '../proofs/Impls.antt=proofs/Impls.antt' '--spec' '../proofs/Impls/C.antt=proofs/Impls/C.antt' '--antt' 'Impls.antt=proofs/Impls.antt' '--antt' 'Impls/C.antt=proofs/Impls/C.antt' '--antt' 'Lib.antt=proofs/Lib.antt'"
        );
        assert_eq!(proof_words(&files(&[]), ""), "");
        assert_eq!(proof_words(&files(&["specs/Lib.antt"]), "../can.wire+/"), "'--spec' 'Lib.antt=../can.wire+/specs/Lib.antt'");
        assert_eq!(quoted("a'b"), r"'a'\''b'");
    }

    // On a Mac /toolchain and /given lie in the sandbox's own folder, and are links to the host's.
    #[test]
    fn a_part_is_read_whole_in_a_sandbox_that_lies_in_a_folder() {
        let home = rack_registrytest::Home::new("quick-view");
        let (host, root) = (home.path().join("host"), home.path().join("rack-sandbox/0"));
        for (file, text) in [("toolchain/lib/Logic.antt", "logic"), ("part/std/src/made/a.rti", "made"), ("part/std/src/b.rti", "beside"), ("part/plain/c", "plain")] {
            let file = host.join(file);
            fs::create_dir_all(file.parent().unwrap()).unwrap();
            fs::write(file, text).unwrap();
        }
        let links = BTreeMap::from([("std/src/Logic.antt".to_string(), "/toolchain/lib/Logic.antt".to_string())]);
        symlink("/toolchain/lib/Logic.antt", host.join("part/std/src/Logic.antt")).unwrap();
        lay_view(&host.join("part"), &links, "/given/shared", root.to_str().unwrap(), "", &host.join("view")).unwrap();

        fs::create_dir_all(root.join("given")).unwrap();
        for (at, given) in [("toolchain", "toolchain"), ("given/shared", "part"), ("given/shared-seen", "view")] {
            symlink(host.join(given), root.join(at)).unwrap();
        }
        let seen = root.join("given/shared-seen");
        for (file, text) in [("std/src/Logic.antt", "logic"), ("std/src/made/a.rti", "made"), ("std/src/b.rti", "beside"), ("plain/c", "plain")] {
            assert_eq!(fs::read_to_string(seen.join(file)).unwrap_or_else(|e| format!("{e}")), text, "{file}");
        }
        assert_eq!(folders(&seen.join("std/src")).unwrap(), files(&["Logic.antt", "b.rti", "made"]));
        assert!(fs::symlink_metadata(seen.join("plain")).unwrap().is_symlink() && fs::symlink_metadata(seen.join("std/src/made")).unwrap().is_symlink(), "a folder without links is laid out file by file");
    }

    // The trial names both of them, also where the script wrote no text and Bazel laid out no folder.
    #[test]
    fn what_a_build_script_left_is_kept_for_the_trials() {
        let home = rack_registrytest::Home::new("quick-script");
        let (own, kept, staged) = (home.path().join("own"), home.path().join("kept"), home.path().join("staged"));
        fs::create_dir_all(own.join("demo.build_script.texts/deep")).unwrap();
        fs::write(own.join("demo.build_script.texts/deep/table.rt"), "text").unwrap();
        fs::write(own.join("demo.build_script.options"), "--cfg\nfast\n").unwrap();
        keep_script(&own, "demo", &kept).unwrap();
        fs::create_dir(&staged).unwrap();
        script_files("demo").iter().for_each(|file| copy_all(&kept.join(file), &staged.join(file)).unwrap());
        assert_eq!(fs::read_to_string(staged.join("demo.build_script.texts/deep/table.rt")).unwrap(), "text");
        assert_eq!(fs::read_to_string(staged.join("demo.build_script.options")).unwrap(), "--cfg\nfast\n");

        fs::write(kept.join("demo.build_script.options"), "--cfg\nfast\n--env\nWORD=a b\n--cfg\nlevel=3\n").unwrap();
        let pairs = |all: &[(&str, &str)]| all.iter().map(|(a, b)| (a.to_string(), b.to_string())).collect::<Vec<_>>();
        assert_eq!(written(&kept, "demo").unwrap(), Written { texts: pairs(&[("deep/table.rt", "text")]), options: pairs(&[("--cfg", "fast"), ("--env", "WORD=a b"), ("--cfg", "level=3")]) });
        fs::write(kept.join("demo.build_script.options"), "--cfg\n").unwrap();
        assert!(written(&kept, "demo").unwrap_err().to_string().contains("no value"));

        let (bare, kept) = (home.path().join("bare"), home.path().join("kept-bare"));
        fs::create_dir(&bare).unwrap();
        fs::write(bare.join("demo.build_script.options"), "").unwrap();
        keep_script(&bare, "demo", &kept).unwrap();
        assert_eq!(written(&kept, "demo").unwrap(), Written::default());
    }

    // The features of a rack.toml are the crate's with a build script and without one, before what the script gives. The edition is no option of the program
    // that tells the types.
    #[test]
    fn the_features_of_a_rack_toml_are_among_what_the_types_are_told_by() {
        let home = rack_registrytest::Home::new("quick-features");
        let top = rack_project::init(home.path(), "app", "bin", &crate::generation_toolchain("0.1.0")).unwrap().path;
        let mut st = crate::members_test::staged(&top, &["app"]);
        let (inventory, feature) = (Inventory::new(), |f: &str| ("--feature".to_string(), f.to_string()));
        let given = |st: &Staged, options: Option<&str>| {
            let q = Quick::new(st, &inventory, &|| Ok(()), &home.path().join("prepared"), "a toolchain", b"a lock", &|_| {}).unwrap();
            if let Some(options) = options {
                let own = home.path().join("own");
                fs::create_dir_all(own.join(SCRIPTS).join("app.build_script.texts")).unwrap();
                fs::write(own.join(SCRIPTS).join("app.build_script.options"), options).unwrap();
                q.project.put(&own, &BTreeMap::new()).unwrap();
            }
            q.written().unwrap().options
        };
        assert_eq!(given(&st, None), []);
        let m = &mut st.workspace.members[0].manifest;
        (m.crate_features, m.crate_edition) = (["fast", "std"].map(String::from).into(), Some("2021".into()));
        assert_eq!(given(&st, None), [feature("fast"), feature("std")]);
        fs::write(top.join("build.rt"), "fn main() {}").unwrap();
        st.scripts.insert("app".into(), crate::script::of(&st.state, "app"));
        fs::create_dir_all(st.state.join("scripts/app/out")).unwrap();
        fs::create_dir_all(st.state.join("scripts/app/libraries")).unwrap();
        fs::write(st.state.join("scripts/app/said"), "").unwrap();
        assert_eq!(given(&st, Some("--cfg\nslow\n")), [feature("fast"), feature("std"), ("--cfg".into(), "slow".into())]);
    }

    // Some toolchains bring the library's interfaces, and then what Bazel made of them is links into the toolchain, by its path in the sandbox.
    #[test]
    fn an_interface_that_the_toolchain_brings_is_read_from_there() {
        let home = rack_registrytest::Home::new("quick-interfaces");
        let tools = home.path().join("toolchain");
        fs::create_dir_all(tools.join("rattle")).unwrap();
        fs::write(tools.join("rattle/core.rti"), "core's").unwrap();
        let toolchain = crate::generation_toolchain("0.1.0");
        let top = rack_project::init(home.path(), "app", "bin", &toolchain).unwrap().path;
        let st = Staged { toolchain_dir: tools.clone(), ..crate::members_test::staged(&top, &["app"]) };
        let inventory = Inventory::from([("rattle/core.rti".to_string(), rack_project::sha256(b"core's"))]);
        let q = Quick::new(&st, &inventory, &|| Ok(()), &home.path().join("prepared"), "a toolchain", b"a lock", &|_| {}).unwrap();
        let part = |name: &str, files: &[(&str, &str)], link: &str| {
            let dir = home.path().join(name);
            for (path, text) in files {
                fs::create_dir_all(dir.join(path).parent().unwrap()).unwrap();
                fs::write(dir.join(path), text).unwrap();
            }
            fs::create_dir_all(dir.join(link).parent().unwrap()).unwrap();
            (dir, BTreeMap::from([(link.to_string(), "/toolchain/rattle/core.rti".to_string())]))
        };
        let (shared, links) = part("shared", &[("rattle+/std.rti", "std's")], "rattle+/core.rti");
        q.shared.put(&shared, &links).unwrap();
        let script = "rattle '--interface' '../rattle+/core.rti' '--interface' '../rattle+/std.rti' '--interface' '../other+/other.rti'\n";
        let (own, links) = part("own", &[("tests-source.sh", script)], "modules/other+/other.rti");
        q.project.put(&own, &links).unwrap();
        let read = |q: &Quick| q.interfaces().map(|all| all.unwrap().into_iter().map(|(name, data)| format!("{name}: {}", String::from_utf8(data).unwrap())).collect::<Vec<_>>());
        assert_eq!(read(&q).unwrap(), ["core: core's", "std: std's", "other: core's"]);
        // One that is not as it was installed is not read.
        fs::write(tools.join("rattle/core.rti"), "another's").unwrap();
        assert!(read(&q).unwrap_err().to_string().contains("no longer matches files.sha256"));
    }

    #[test]
    fn what_all_projects_share_is_prepared_without_the_projects_build_script() {
        let home = rack_registrytest::Home::new("quick-seed");
        let toolchain = crate::generation_toolchain("0.1.0");
        let top = rack_project::init(home.path(), "app", "bin", &toolchain).unwrap().path;
        fs::write(top.join("build.rt"), "fn main() {}").unwrap();
        let mut st = crate::members_test::staged(&top, &["app"]);
        st.scripts.insert("app".into(), crate::script::of(&st.state, "app"));
        let seeded = seed(&st, home.path(), Libraries::default()).unwrap();
        assert_eq!(seeded.targets, ["seed"]);
        // Its stage has its own files, and nothing of app's.
        let stage = seeded.stage("").unwrap();
        assert!(stage.join("src/lib.rt").exists() && !stage.join("build.rt").exists() && !stage.join(".rack/cans").exists());
        rack_project::remove_tree(&stage).unwrap();
        assert!(!fs::read_to_string(stage_file(&seeded)).unwrap().contains("library/process"));
        // A project keeps no copy of anything of the toolchain's, so what only some crates use of it has to be here too.
        let other = home.path().join("other");
        fs::create_dir(&other).unwrap();
        let seeded = seed(&st, &other, ["arena", "process"].into_iter().filter_map(Libraries::named).collect()).unwrap();
        assert!(fs::read_to_string(stage_file(&seeded)).unwrap().contains("        \"@rattle//library/arena\",\n        \"@rattle//library/process\",\n"));
    }

    /// The BUILD.bazel that a stage of this has.
    fn stage_file(st: &Staged) -> std::path::PathBuf {
        let stage = st.stage("").unwrap();
        let kept = st.top.join("staged");
        fs::copy(stage.join(BUILD_FILE), &kept).unwrap();
        rack_project::remove_tree(&stage).unwrap();
        kept
    }

    #[test]
    fn a_prune_removes_only_parts_that_no_check_uses() {
        let home = rack_registrytest::Home::new("quick-prune");
        let dir = home.path().join("prepared");
        assert_eq!(prune(&dir).unwrap(), (0, 0));
        for name in ["used", "idle"] {
            fs::create_dir_all(dir.join(name)).unwrap();
            fs::write(dir.join(name).join("file"), "12345").unwrap();
            fs::write(dir.join(format!("{name}.lock")), "").unwrap();
        }
        let _check = rack_project::acquire_shared(&dir.join("used.lock"), None).unwrap();
        assert_eq!(prune(&dir).unwrap(), (5, 5));
        assert!(dir.join("used/file").exists() && !dir.join("idle").exists());
    }

    const WRITTEN: &str = "#!/bin/bash\nset -eu\n./../rattle+/rattle theorem --threads \"$(nproc)\" \"$@\" '--trial' '--crate-name' 'demo' '--tests' '--logic-hashes' 'h' '--interface' 'std.rti' '--contracts' 'c' NAMES 'src/lib.rt'\necho done\n";

    #[test]
    fn a_script_takes_other_proof_files_and_the_source_step_its_options() {
        let have = files(&["specs/Lib.antt"]);
        let written = WRITTEN.replace("NAMES", &proof_words(&have, ""));
        let (trial, source) = scripts(&written, &have, "").unwrap();
        assert_eq!(trial.replacen(PROOF_WORDS, &proof_words(&have, ""), 1), written);
        assert_eq!(source, "exec './../rattle+/rattle' mir --output \"$TMPDIR/source.mir\" '--crate-name' 'demo' '--tests' '--interface' 'std.rti' 'src/lib.rt'\n");
        // The rules leave two spaces where a list of options between the two is empty.
        let both = files(&["proofs/Lib.antt", "specs/Lib.antt"]);
        let spaced = WRITTEN.replace("NAMES", &proof_words(&both, "").replace(" '--antt'", "  '--antt'"));
        assert_eq!(scripts(&spaced, &both, "").unwrap().0, trial);
        // A project with no proof file yet.
        let bare = WRITTEN.replace("NAMES ", "");
        let (trial, _) = scripts(&bare, &files(&[]), "").unwrap();
        assert_eq!(trial.replacen(PROOF_WORDS, &proof_words(&have, ""), 1), written);
    }

    // The crate as it ships has the same script but for `--tests`.
    #[test]
    fn the_shipped_crates_source_step_has_no_tests() {
        let (trial, source) = scripts(&WRITTEN.replace("'--tests' ", "").replace("NAMES", "'--spec' 'Lib.antt=specs/Lib.antt'"), &files(&["specs/Lib.antt"]), "").unwrap();
        assert!(!trial.contains("--tests") && !source.contains("--tests"), "{trial}{source}");
    }

    // The lines are those that Rattle's bazel/dev.bzl ends a trial with.
    // The script that a check runs, on stand-ins for the trial and for the step that reads the source alone.
    #[test]
    fn a_refusal_stays_one_and_what_was_ended_is_no_answer() {
        let home = rack_registrytest::Home::new("quick-run");
        fs::create_dir_all(home.path().join("_main")).unwrap();
        for (trial, source, want) in [
            ("exit 0", "exit 1", 0),
            ("exit 1", "exit 0", DOES_NOT_PROVE),
            ("exit 1", "exit 1", DOES_NOT_COMPILE),
            ("exit 1", "kill -TERM $$", REFUSED),
            ("exit 1", "kill -KILL $$", REFUSED),
            ("exit 1", "exit 127", REFUSED),
            ("kill -TERM $$", "exit 1", 143),
            ("kill -KILL $$", "exit 0", 137),
            ("kill -SEGV $$", "exit 1", 139),
            ("exit 127", "exit 1", 127),
            ("exit 3", "exit 1", 125),
        ] {
            fs::write(home.path().join("trial"), trial).unwrap();
            fs::write(home.path().join("source"), source).unwrap();
            let ran = std::process::Command::new("bash").args(["-c", RUN, "rack-check", "trial", "source"]).env("RATTLE_DEV_STATE", home.path()).current_dir(home.path()).output().unwrap();
            assert_eq!(ran.status.code(), Some(want), "{trial}, then {source}: {ran:?}");
        }
        assert_eq!(answer("demo", REFUSED, "error: x\n", None), None);
        assert_eq!(answer("demo", REFUSED, "error: no function's name starts with `next`\n", Some("next")), Some(Answer::NoName));
    }

    #[test]
    fn a_status_of_0_is_a_pass_only_when_the_trial_says_so() {
        let passes = "demo passes its trial. Only a build checks the rest, and gives a verdict.\n";
        let named = "demo passes its trial, given --only next. Only a build checks the rest, and gives a verdict.\n";
        for (status, said, only, want) in [
            (0, passes, None, Some(Answer::Passed)),
            (0, named, Some("next"), Some(Answer::Passed)),
            (0, "demo has no tests to prove.\n", None, Some(Answer::NoTests)),
            (0, "demo has no tests to prove.\n", Some("next"), Some(Answer::NoTests)),
            // A trial of other functions than those asked for, of another crate, or that says nothing.
            (0, named, None, Some(Answer::Unclear)),
            (0, passes, Some("next"), Some(Answer::Unclear)),
            (0, named, Some("nex"), Some(Answer::Unclear)),
            (0, "demo2 passes its trial. Only a build\n", None, Some(Answer::Unclear)),
            (0, "demo passes its trial. Only a build\nand more\n", None, Some(Answer::Unclear)),
            (0, "", None, Some(Answer::Unclear)),
            (3, passes, None, Some(Answer::DoesNotCompile)),
            (4, "error: no function's name starts with `next`\n", Some("next"), Some(Answer::NoName)),
            (4, "error: no function's name starts with `next`\n", None, Some(Answer::DoesNotProve)),
            (4, "error: goals\n", Some("next"), Some(Answer::DoesNotProve)),
            (1, passes, None, None),
            (137, "", None, None),
        ] {
            assert_eq!(answer("demo", status, said, only), want, "{status} {said:?} {only:?}");
        }
    }

    #[test]
    fn a_script_rack_does_not_know_is_refused() {
        let have = files(&["specs/Lib.antt"]);
        for written in [WRITTEN.replace("NAMES", "'--spec' 'Other=specs/Lib.antt'"), "echo\n".into(), WRITTEN.replace("'--trial' ", "").replace("NAMES", &proof_words(&have, ""))] {
            assert_eq!(scripts(&written, &have, "").unwrap_err().code, Code::Internal, "{written}");
        }
    }
}
