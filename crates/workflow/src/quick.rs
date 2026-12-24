//! The quick check of a crate and its tests (rack check, sections 7.6 and 8.2, F21): the toolchain's own
//! trial of the crate's theorem, run over a cache of the last trial's, without Bazel. Bazel only
//! prepares it: it builds what the trial reads, once for each toolchain and once for each lock.
//!
//! The trial gives no verdict, and no build, test or verify reads anything kept here.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::os::unix::fs::DirBuilderExt;
use std::path::Path;

use rack_bazel::{Confine, GIVEN_PATH, Spec, Tree, build_tree, read_links};
use rack_failure::{Code, Error, Result};
use rack_project::{BUILD_FILE, CheckFacts, MANIFEST_FILE, MODULE_FILE, PartAction, decide_check, decide_part, member_path};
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
/// In the project's part: the trial's script, without the names of the proof files; the arguments
/// of the compiler's step that reads the source alone; and the folders of the project's cans.
const SCRIPT: &str = "trial.sh";
const SOURCE_STEP: &str = "source.sh";
const MODULES: &str = "modules";
/// Where the names of the proof files go in the script.
const PROOF_WORDS: &str = "@RACK_PROOF_WORDS@";

/// Runs the trial and, when it fails, the step that reads the source alone, to tell a crate that
/// does not compile (3) from one whose proofs do not check (4).
const RUN: &str = "cd _main; status=0; bash ../trial.sh \"$@\" || status=$?; [ $status -ne 0 ] || exit 0; [ $status -lt 125 ] || exit $status; bash ../source.sh > /dev/null 2>&1 || exit 3; exit 4";
const DOES_NOT_COMPILE: i32 = 3;
const DOES_NOT_PROVE: i32 = 4;

/// What a quick check works on.
pub struct Quick<'a> {
    st: &'a Staged,
    /// The installed toolchain's inventory.
    inventory: &'a Inventory,
    /// Checks the whole installed toolchain, which Bazel is about to read.
    check_toolchain: &'a dyn Fn() -> Result<()>,
    shared: Part,
    project: Part,
    cache: Part,
    say: &'a dyn Fn(&str),
    /// Gives the kept proof results to what prepares the project's part.
    reusing: Option<StartReusing<'a>>,
}

/// Starts a reuse of kept proof results, where the toolchain and the run allow one.
pub type StartReusing<'a> = &'a dyn Fn() -> Result<Option<Reusing<'a>>>;

/// How a trial ended.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Trial {
    Passed,
    /// The compiler's own report.
    DoesNotCompile(String),
    DoesNotProve(String),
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
    Ok((trial, format!("exec {} mir --output /scratch/tmp/source.mir {}\n", quoted(&all[0]), source.join(" "))))
}

/// What Bazel built for a project's trial.
struct Prepared {
    /// The script it wrote.
    script: String,
    /// The folders of the modules it reads, on the host.
    modules: std::path::PathBuf,
    /// The links in them, into the toolchain.
    links: BTreeMap<String, String>,
}

/// Has Bazel build what a project's trial reads, and exports it to `out`.
fn prepare(cancel: &Cancel, s: &dyn Confine, st: &Staged, input: &Path, out: &Path) -> Result<Prepared> {
    let (name, own) = (&st.targets[0], own_folder(st));
    let target = format!("{name}.tests.dev");
    let tree = format!("{}/{target}.runfiles", st.built(name));
    let (_, built) = build_tree(cancel, s, &st.bazel_workspace(input), &[st.label(name, &target)], &tree, out);
    built.map_err(|e| st.with_folders(e))?;
    let modules = out.join("trees").join(&tree);
    let script = modules.join(&own).join(&target);
    let script = fs::read_to_string(&script).map_err(io_err(format!("cannot read {}", script.display())))?;
    // The project's own files are staged for each check, and Bazel's lists serve no trial.
    for name in [own.as_str(), MAIN, "MANIFEST", "_repo_mapping"] {
        rack_project::remove_tree(&modules.join(name)).map_err(io_err("cannot clear what Bazel exported"))?;
    }
    let links = read_links(out, &tree)?.into_iter().filter(|(at, _)| ![own.as_str(), MAIN].contains(&top(at))).collect();
    Ok(Prepared { script, modules, links })
}

/// The folder of the crate checked, among those of the modules that its trial reads.
fn own_folder(st: &Staged) -> String {
    if st.workspace.listed { rack_bazel::can_repo(&st.targets[0]) } else { MAIN.into() }
}

/// What leads to the crate's folder from the one its trial runs in, the root module's.
fn to_own(st: &Staged) -> String {
    if st.workspace.listed { format!("../{}/", own_folder(st)) } else { String::new() }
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
        let format = 2;
        let listed: String = inventory.iter().map(|(path, digest)| format!("{digest}  {path}\n")).collect();
        let toolchain_key = rack_project::sha256(format!("{format}\n{toolchain_sha256}\n{listed}").as_bytes());
        let kept = st.state.join("check");
        // Each member of a workspace has its own.
        let kept = if st.workspace.listed { kept.join(&st.targets[0]) } else { kept };
        Ok(Quick {
            st,
            inventory,
            check_toolchain,
            project: Part { dir: kept.join("project"), key: project_key(&toolchain_key, lock, st)? },
            cache: Part { dir: kept.join("cache"), key: rack_project::sha256(format!("{toolchain_key}\n{}", rack_project::sha256(lock)).as_bytes()) },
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

    /// What the check does about each part.
    fn facts(&self) -> CheckFacts {
        CheckFacts { shared: self.shared.look(), project: self.project.look(), cache: self.cache.look() }
    }

    /// Makes the project's own parts where they are missing or cannot be used.
    fn make(&self, cancel: &Cancel, s: &dyn Confine) -> Result<()> {
        let plan = decide_check(self.facts());
        if plan.project != PartAction::Use {
            (self.check_toolchain)()?;
            (self.say)(&reason(plan.project, &format!("preparing {} for quick checks", self.st.targets[0])));
            self.make_project(cancel, s)?;
        }
        if let PartAction::Remake(why_) = plan.cache {
            (self.say)(&format!("starting the quick check's cache again: {}", why(why_)));
        }
        Ok(())
    }

    /// The part every project shares is made from a crate of rack's own, in a sandbox that holds no
    /// project's files. That crate says const-eval, so that the part has the library's layouts for
    /// the projects that say it too.
    fn make_shared(&self, cancel: &Cancel, s: &dyn Confine) -> Result<()> {
        let temp = self.shared.workshop()?;
        let result = (|| {
            let seed = rack_project::init(&temp, "seed", "lib", &self.st.toolchain)?.path;
            let mut manifest = rack_project::read_manifest(&seed)?;
            manifest.const_eval = true;
            let overrides = BTreeMap::from([(MANIFEST_FILE.to_string(), manifest.text().into_bytes()), (BUILD_FILE.to_string(), rack_project::generate_build(&manifest)?)]);
            let workspace = rack_project::Workspace::alone(manifest, vec![])?;
            let (state, targets) = (seed.join(rack_project::STATE_DIR), vec!["seed".to_string()]);
            let st = Staged { top: seed.clone(), state, workspace, targets, releases: vec![], cas_dir: None, overrides, expect: None, results: None, ..self.st.clone() };
            let made = prepare(cancel, s, &st, &st.stage()?, &temp.join("out"))?;
            self.shared.put(&made.modules, &made.links)
        })();
        let _ = rack_project::remove_tree(&temp);
        result
    }

    /// The project's own part: its cans' folders, and its scripts.
    fn make_project(&self, cancel: &Cancel, s: &dyn Confine) -> Result<()> {
        let temp = self.project.workshop()?;
        let result = (|| {
            let input = self.st.stage()?;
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
                    r.finish(&temp.join("out"))?;
                }
                Ok((prepared, proof_files(&sources)?))
            })();
            let _ = rack_project::remove_tree(&input);
            let (made, files) = made?;
            let (trial, source) = scripts(&made.script, &files, &to_own(self.st))?;
            let part = temp.join("part");
            fs::create_dir_all(part.join(MODULES)).map_err(io_err("cannot prepare the project"))?;
            fs::write(part.join(SCRIPT), trial).map_err(io_err("cannot prepare the project"))?;
            fs::write(part.join(SOURCE_STEP), source).map_err(io_err("cannot prepare the project"))?;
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
    fn copy_toolchain(&self, to: &Path) -> Result<()> {
        for target in self.shared.links()?.values().chain(self.project.links()?.values()) {
            let Some(rel) = target.strip_prefix(&format!("{}/", rack_bazel::TOOLCHAIN_PATH)) else {
                return Err(Error::new(Code::Integrity, format!("a quick check's file leads to {target}, outside the toolchain")));
            };
            let file = to.join(rel);
            if file.exists() {
                continue;
            }
            let from = self.st.toolchain_dir.join(rel);
            let data = fs::read(&from).map_err(|e| self.damaged(rel, &e.to_string()))?;
            if self.inventory.get(rel) != Some(&rack_project::sha256(&data)) {
                return Err(self.damaged(rel, "it no longer matches files.sha256"));
            }
            let parent = file.parent().expect("a file lies in a folder");
            fs::create_dir_all(parent).and_then(|()| fs::write(&file, data)).map_err(io_err(format!("cannot stage the toolchain's {rel}")))?;
        }
        Ok(())
    }

    fn damaged(&self, rel: &str, why: &str) -> Error {
        let id = &self.st.toolchain.id;
        Error::new(Code::Integrity, format!("installed toolchain {id} is damaged: run `rack toolchain remove {id}` and install it again: {rel}: {why}")).with("toolchain", id).with("file", rel)
    }

    /// Runs the trial, of the functions whose names start with `only` or of all. Every part but the
    /// cache is ready.
    pub fn trial(&self, cancel: &Cancel, s: &dyn Confine, only: Option<&str>) -> Result<Trial> {
        self.st.validate()?;
        let temp = self.cache.workshop()?;
        let result = self.trial_in(cancel, s, only, &temp);
        let _ = rack_project::remove_tree(&temp);
        result
    }

    fn trial_in(&self, cancel: &Cancel, s: &dyn Confine, only: Option<&str>, temp: &Path) -> Result<Trial> {
        let (input, toolchain) = (temp.join("input"), temp.join("toolchain"));
        let main = input.join(MAIN);
        for dir in [&main, &toolchain] {
            fs::DirBuilder::new().recursive(true).mode(0o755).create(dir).map_err(io_err("cannot stage the check"))?;
        }
        let own = input.join(own_folder(self.st));
        self.st.copy_sources(self.st.member(&self.st.targets[0]), &own)?;
        self.copy_toolchain(&toolchain)?;
        let read = |name: &str| fs::read_to_string(self.project.files().join(name)).map_err(io_err(format!("cannot read {name}")));
        let script = read(SCRIPT)?.replacen(PROOF_WORDS, &proof_words(&proof_files(&own)?, &to_own(self.st)), 1);
        for (name, text) in [(SCRIPT, script), (SOURCE_STEP, read(SOURCE_STEP)?)] {
            fs::write(input.join(name), text).map_err(io_err("cannot stage the check"))?;
        }
        let mut links = BTreeMap::new();
        for (part, dir) in [("shared", self.shared.files()), ("project", self.project.files().join(MODULES))] {
            for module in folders(&dir)? {
                links.insert(module.clone(), format!("{GIVEN_PATH}/{part}/{module}"));
            }
        }
        let mut given = BTreeMap::from([("shared".to_string(), self.shared.files()), ("project".to_string(), self.project.files().join(MODULES))]);
        let mut copies = BTreeMap::new();
        if decide_part(self.cache.look()) == PartAction::Use {
            given.insert("cache".into(), self.cache.files());
            copies.insert(STATE.to_string(), format!("{GIVEN_PATH}/cache"));
        }
        let mut command: Vec<String> = ["bash", "-c", RUN, "rack-check"].map(String::from).into();
        command.extend(only.iter().flat_map(|name| ["--only".to_string(), name.to_string()]));
        let out = temp.join("out");
        let said = std::sync::Arc::new(std::sync::Mutex::new(Vec::<u8>::new()));
        let spec = Spec {
            toolchain: Some(toolchain),
            input: Some(input),
            given,
            copies,
            links,
            command,
            env: BTreeMap::from([("RATTLE_DEV_STATE".to_string(), format!("{}/{STATE}", rack_bazel::SCRATCH_PATH))]),
            trees: vec![Tree { path: STATE.into(), always: true }],
            export_dir: Some(out.clone()),
            stdout: Some(said.clone() as rack_bazel::Sink),
            stderr: Some(said.clone() as rack_bazel::Sink),
            limits: self.st.limits,
            ..Spec::default()
        };
        let ended = s.run(cancel, &spec)?;
        let said = String::from_utf8_lossy(&said.lock().expect("the check's output is never poisoned")).into_owned();
        if let Some(why) = ended.ended() {
            return Err(Error::new(Code::BuildFailed, format!("the check was ended: {why}")));
        }
        if ended.oom_kills > 0 {
            return Err(Error::new(Code::BuildFailed, "the check ran out of its memory limit"));
        }
        let trial = match ended.exit_code {
            0 => Trial::Passed,
            DOES_NOT_COMPILE => Trial::DoesNotCompile(said),
            DOES_NOT_PROVE => {
                if let Some(name) = only
                    && said.contains(&format!("no function's name starts with `{name}`"))
                {
                    return Err(Error::new(Code::InvalidArgument, format!("no function's name starts with {name:?}")).with("name", name));
                }
                Trial::DoesNotProve(said)
            }
            status => return Err(Error::new(Code::BuildFailed, format!("the check failed with status {status}")).with("diagnostics", said)),
        };
        // A failed trial's cache serves the next one as well.
        let cache = out.join("trees").join(STATE);
        if cache.is_dir() {
            self.cache.put(&cache, &BTreeMap::new())?;
        }
        Ok(trial)
    }
}

fn reason(action: PartAction, doing: &str) -> String {
    match action {
        PartAction::Remake(r) => format!("{doing}: {}", why(r)),
        _ => doing.to_string(),
    }
}

/// What the project's part is made from, beside the toolchain: the lock, the crate's generated files,
/// and all the sources of the workspace's members below it, whose interfaces and contracts the
/// part holds.
fn project_key(toolchain_key: &str, lock: &[u8], st: &Staged) -> Result<String> {
    let mut all = format!("{toolchain_key}\n{}\n", rack_project::sha256(lock));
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
    Ok(rack_project::sha256(all.as_bytes()))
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
        assert_eq!(source, "exec './../rattle+/rattle' mir --output /scratch/tmp/source.mir '--crate-name' 'demo' '--tests' '--interface' 'std.rti' 'src/lib.rt'\n");
        // The rules leave two spaces where a list of options between the two is empty.
        let both = files(&["proofs/Lib.antt", "specs/Lib.antt"]);
        let spaced = WRITTEN.replace("NAMES", &proof_words(&both, "").replace(" '--antt'", "  '--antt'"));
        assert_eq!(scripts(&spaced, &both, "").unwrap().0, trial);
        // A project with no proof file yet.
        let bare = WRITTEN.replace("NAMES ", "");
        let (trial, _) = scripts(&bare, &files(&[]), "").unwrap();
        assert_eq!(trial.replacen(PROOF_WORDS, &proof_words(&have, ""), 1), written);
    }

    #[test]
    fn a_script_rack_does_not_know_is_refused() {
        let have = files(&["specs/Lib.antt"]);
        for written in [WRITTEN.replace("NAMES", "'--spec' 'Other=specs/Lib.antt'"), "echo\n".into(), WRITTEN.replace("'--trial' ", "").replace("NAMES", &proof_words(&have, ""))] {
            assert_eq!(scripts(&written, &have, "").unwrap_err().code, Code::Internal, "{written}");
        }
    }
}
