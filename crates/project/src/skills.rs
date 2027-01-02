//! rack skills (specification section 8.2): the skills that tell an AI agent how to work in a project, in the Agent Skills
//! format, at the version of the project's toolchain.
//!
//! The files are in `.agents/skills`, where the agents look that share it, and `.claude/skills` has a link to each skill for
//! Claude Code. A record beside them has the digest of each file that rack wrote, so that one that somebody changed is told from
//! rack's own. [`decide_file`] and [`decide_skills`] follow formal/RackFormal/Skills.lean: `file` and `plan`.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::io;
use std::os::unix::fs::symlink;
use std::path::{Component, Path, PathBuf};

use rack_failure::{Code, Error, Result};
use rack_schema::{Mode, Value};

use crate::folders::{self, Found as Place};
use crate::manifest::{read_bounded, sha256};
use crate::{Project, sync_dir};

/// The skills, each a folder.
pub const SKILLS: [&str; 3] = ["antt", "rack", "rattle"];
/// Those of them that a toolchain brings. The other is about rack's own commands.
pub const BROUGHT_SKILLS: [&str; 2] = ["antt", "rattle"];
/// Where the skills are for the agents that share a folder.
const SHARED: [&str; 2] = [".agents", "skills"];
/// Where Claude Code looks.
const CLAUDE: [&str; 2] = [".claude", "skills"];
/// What rack wrote, by path and digest.
pub const SKILLS_RECORD: &str = ".agents/rack-skills.json";
const RECORD_SCHEMA: i64 = 1;
/// The bound on a file that rack compares or reads here.
const FILE_LIMIT: u64 = 1 << 20;

/// A toolchain from before the archives had the skills: what rack's texts say of it.
pub(crate) struct Known {
    pub id: &'static str,
    /// Where its sources are on the web, at the commit that it was made from.
    pub source: &'static str,
    /// What the texts say of it alone, by the placeholder that stands there.
    says: [(&'static str, &'static str); 10],
}

/// Every later toolchain brings its own, so none is added here.
pub(crate) const TOOLCHAINS: &[Known] = &[
    Known {
        id: "0.3.58",
        source: "https://github.com/anthropics/rattle/blob/3237c1496bb7566637d2bacf51c67d8c984d4e56",
        says: [
            ("{{calls that return, in short}}", ""),
            ("{{calls that return}}", ""),
            ("{{targets}}", "That is the only target so far. Without the line a crate still builds for it, but its goals have to hold for a 32-bit `usize` too."),
            ("{{build scripts}}", ""),
            ("{{or build scripts}}", " or build scripts"),
            ("{{or build script}}", " or build script"),
            ("{{and processes, in short}}", " and can't start a process"),
            ("{{and processes}}", ", and can't start a process"),
            ("{{a program that C calls}}", "A program that foreign code calls into can't be proved, so rack can't build it."),
            ("{{one that C calls}}", "One that foreign code calls can't be proved, so rack can't build it."),
        ],
    },
    Known {
        id: "0.27.376",
        source: "https://github.com/rattlerack/rattle/blob/20cce0d9f729082dbd15954f90fe0d75d563b800",
        says: [
            ("{{calls that return, in short}}", " but the calls that Linux answers at once: reading a clock, as `SystemTime::checked_now` does, random bytes by `std::random::fill_ready`, a wait with a finite timeout, and reads and writes that don't wait (`std::io::read_ready`, `std::io::write_ready`)"),
            ("{{calls that return}}", "for the calls that Linux answers at once, which return: a read of the real or the monotonic clock (`std::os::linux::read_clock`, `Instant::checked_now`, `SystemTime::checked_now`), random bytes (`std::os::linux::read_random`, `std::random::fill_ready`), a wait with a finite timeout (`std::os::linux::wait_ready`) and a read or write that doesn't wait (`std::io::read_ready`, `std::io::write_ready`); or "),
            ("{{targets}}", "The targets are `x86_64-linux` and `aarch64-macos`. Without the line a crate builds for each target that all of its dependencies support, but its goals have to hold for a 32-bit `usize` too. It is proved only for a target where its proofs have passed, and a compiler proves only for the system that it runs on.\n\nA program for `aarch64-macos` has weaker guarantees. Its contracts are proved, and so is the generator that writes each function's code. No theorem covers the whole executable: how it starts, its memory and threads, its link, and macOS's library. Its verdict says so, and also if the program can start a thread, since the order in which threads see each other's memory isn't proved there. `TOOLCHAIN/rattle/docs/THREAT_MODEL.md` has the details, under macOS. Only the baseline generator writes that code, so it is slow. A program that calls foreign code gets no verdict there."),
            ("{{build scripts}}", ""),
            ("{{or build scripts}}", " or build scripts"),
            ("{{or build script}}", " or build script"),
            ("{{and processes, in short}}", " and can't start a process"),
            ("{{and processes}}", ", and can't start a process"),
            ("{{a program that C calls}}", "A program that foreign code calls into can't be proved, so rack can't build it."),
            ("{{one that C calls}}", "One that foreign code calls can't be proved, so rack can't build it."),
        ],
    },
    Known {
        id: "0.33.440",
        source: "https://github.com/rattlerack/rattle/blob/fe75f810cd328c9d0ce34ea1aae9a68f5b1003c7",
        says: [
            ("{{calls that return, in short}}", " but the calls that Linux answers at once: reading a clock, as `SystemTime::checked_now` does, random bytes by `std::random::fill_ready`, a wait with a finite timeout, and reads and writes that don't wait (`std::io::read_ready`, `std::io::write_ready`)"),
            ("{{calls that return}}", "for the calls that Linux answers at once, which return: a read of the real or the monotonic clock (`std::os::linux::read_clock`, `Instant::checked_now`, `SystemTime::checked_now`), random bytes (`std::os::linux::read_random`, `std::random::fill_ready`), a wait with a finite timeout (`std::os::linux::wait_ready`) and a read or write that doesn't wait (`std::io::read_ready`, `std::io::write_ready`); or "),
            ("{{targets}}", "The targets are `x86_64-linux` and `aarch64-macos`. Without the line a crate builds for each target that all of its dependencies support, but its goals have to hold for a 32-bit `usize` too. It is proved only for a target where its proofs have passed, and a compiler proves only for the system that it runs on.\n\nA program for `aarch64-macos` has weaker guarantees. Its contracts are proved, and so is the generator that writes each function's code. No theorem covers the whole executable: how it starts, its memory and threads, its link, and macOS's library. Its verdict says so, and also if the program can start a thread, since the order in which threads see each other's memory isn't proved there. `TOOLCHAIN/rattle/docs/THREAT_MODEL.md` has the details, under macOS. Only the baseline generator writes that code, so it is slow. A program that calls foreign code gets no verdict there, and loads that code from a library beside it."),
            ("{{build scripts}}", "## Build scripts\n\nA `build.rt` beside `rack.toml` is compiled and run before its crate is compiled, like Rust's `build.rs`. Run `rack lock` after you add one. The script and the C that it compiles aren't proved.\n\n- **The crate takes in what the script writes** by `include!(concat!(env!(\"OUT_DIR\"), \"/table.rt\"));`, which puts the file's items in the place of the call. Their contracts are proved with the crate's own. `include_str!` takes the same path, for a text. Either also takes a string, for a file beside the source.\n- **An included file stands for items,** and not for an expression. It is read by the rules of the file that includes it, and may have no `mod name;` or `include!` of its own. A macro can't write the call.\n- **`env!(\"OUT_DIR\")` works only inside `include!` and `include_str!`,** in that one form.\n- **It tells the build what to link by lines that it prints:** `cargo::rustc-link-lib=static=NAME`, with `cargo::rustc-link-search=native=FOLDER` for where that is. `cargo::error=TEXT` fails the build with that text.\n- **`cargo::rustc-cfg` reaches only `.rs` files,** as any `cfg` does, and can't set what the compiler decides, such as `target_os`.\n- **A crate can include only files of `OUT_DIR` that are UTF-8.**\n- **To start a program,** such as a C compiler, write `use process::Command;`. The crate `process` comes with the toolchain, in the form of Rust's `std::process`.\n\n"),
            ("{{or build scripts}}", ""),
            ("{{or build script}}", ""),
            ("{{and processes, in short}}", ". Starting another program takes the crate `process`, which calls C"),
            ("{{and processes}}", ". Starting another program takes the crate `process`, which calls C"),
            ("{{a program that C calls}}", "A program that foreign code calls into gets no verdict, but rack still checks the proofs of each of its crates by itself, and says so."),
            ("{{one that C calls}}", "One that foreign code calls gets no verdict: rack checks the proofs of each of its crates by itself, not that they fit together, and says so."),
        ],
    },
];

const LICENSE: &str = include_str!("../../../skills/LICENSE");
const NOTICE: &str = include_str!("../../../skills/NOTICE");

/// The skills' files. A text may name the project's toolchain as {{toolchain}}, its sources on the web as {{source}}, and hold the
/// placeholders of [`Known::says`].
const TEXTS: &[(&str, &str)] = &[
    ("antt/LICENSE", LICENSE),
    ("antt/NOTICE", NOTICE),
    ("antt/SKILL.md", include_str!("../../../skills/antt/SKILL.md")),
    ("rack/LICENSE", LICENSE),
    ("rack/NOTICE", include_str!("../../../skills/rack/NOTICE")),
    ("rack/SKILL.md", include_str!("../../../skills/rack/SKILL.md")),
    ("rattle/LICENSE", LICENSE),
    ("rattle/NOTICE", NOTICE),
    ("rattle/SKILL.md", include_str!("../../../skills/rattle/SKILL.md")),
    ("rattle/references/errors.md", include_str!("../../../skills/rattle/references/errors.md")),
    ("rattle/references/guide.md", include_str!("../../../skills/rattle/references/guide.md")),
    ("rattle/references/large.md", include_str!("../../../skills/rattle/references/large.md")),
    ("rattle/references/lemmas.md", include_str!("../../../skills/rattle/references/lemmas.md")),
    ("rattle/references/reference.md", include_str!("../../../skills/rattle/references/reference.md")),
];

/// What is at a path where rack has, or had, a file of a skill.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Found {
    Missing,
    /// What this rack writes there.
    Wanted,
    /// What the record says that rack wrote there, and this rack would not.
    Recorded,
    /// Anything else: a file that somebody changed or made.
    Other,
}

/// What is done at one path.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Action {
    Leave,
    Write,
    /// Remove the file that an earlier rack wrote.
    Remove,
    /// It is somebody's: it stays.
    Refuse,
}

/// The model's file: `has` says whether this rack writes a file at the path.
pub fn decide_file(has: bool, found: Found) -> Action {
    match (has, found) {
        (true, Found::Missing) => Action::Write,
        (true, Found::Wanted) => Action::Leave,
        (true, Found::Recorded) => Action::Write,
        (false, Found::Missing) => Action::Leave,
        (false, Found::Wanted) => Action::Remove,
        (false, Found::Recorded) => Action::Remove,
        (_, Found::Other) => Action::Refuse,
    }
}

/// A path from the project's top, whether this rack writes something there, and what is there.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct At {
    pub path: String,
    pub has: bool,
    pub found: Found,
}

/// What is done in the project: each path with what is done there, or nothing, for these files are somebody's.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SkillsPlan {
    Go(Vec<(String, Action)>),
    Held(Vec<String>),
}

/// The model's plan.
pub fn decide_skills(all: &[At]) -> SkillsPlan {
    let held: Vec<String> = all.iter().filter(|a| decide_file(a.has, a.found) == Action::Refuse).map(|a| a.path.clone()).collect();
    if held.is_empty() { SkillsPlan::Go(all.iter().map(|a| (a.path.clone(), decide_file(a.has, a.found))).collect()) } else { SkillsPlan::Held(held) }
}

/// The skills for one toolchain.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Skills {
    pub toolchain: String,
    /// Each file by its path from the project's top.
    pub files: BTreeMap<String, Vec<u8>>,
}

/// What rack skills did, by paths from the project's top.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SkillsWritten {
    pub written: Vec<String>,
    pub unchanged: Vec<String>,
    pub removed: Vec<String>,
}

/// The record of what rack wrote.
struct Record {
    toolchain: String,
    files: BTreeMap<String, String>,
}

fn io_err(what: &str, path: &Path) -> impl FnOnce(io::Error) -> Error {
    let what = format!("cannot {what} {}", path.display());
    move |e| Error::wrap(Code::Io, e, what)
}

/// Where a project has a skill's file, from its top.
fn in_project(path: &str) -> String {
    format!("{}/{path}", SHARED.join("/"))
}

fn link_of(skill: &str) -> String {
    format!("{}/{skill}", CLAUDE.join("/"))
}

/// Where the link in Claude Code's folder leads, from there.
fn target_of(skill: &str) -> String {
    format!("../../{}/{skill}", SHARED.join("/"))
}

/// Whether a path from a project's top is one where rack may have a skill's file: in the folder of a skill, each name on the
/// way plain. A record is the project's, which may be a stranger's, and says what rack removes.
fn is_skill_file(path: &str) -> bool {
    let plain = |s: &str| s.starts_with(|c: char| c.is_ascii_alphanumeric()) && s.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-'));
    let names: Vec<&str> = path.split('/').collect();
    names.len() > 3 && names[..2] == SHARED && SKILLS.contains(&names[2]) && names[3..].iter().all(|n| plain(n))
}

/// Whether a project's transaction may write the file: a skill's, or the record of them.
pub(crate) fn is_skills_own(path: &str) -> bool {
    path == SKILLS_RECORD || is_skill_file(path)
}

impl Skills {
    /// The skills for a toolchain from before the archives had them, whose texts are rack's: none for any other.
    pub fn of(id: &str) -> Option<Skills> {
        let of = TOOLCHAINS.iter().find(|known| known.id == id)?;
        let filled = |text: &str| {
            let text = of.says.iter().fold(text.to_string(), |text, (place, said)| text.replace(place, said));
            text.replace("{{toolchain}}", id).replace("{{source}}", of.source).into_bytes()
        };
        Some(Skills { toolchain: id.to_string(), files: TEXTS.iter().map(|(path, text)| (in_project(path), filled(text))).collect() })
    }

    /// The skills for a toolchain that brings those of Rattle and AnTT, as `files` has them by their paths below its skills/, with rack's own about its commands.
    pub fn brought(id: &str, files: BTreeMap<String, Vec<u8>>) -> Result<Skills> {
        if let Some(skill) = BROUGHT_SKILLS.iter().find(|skill| !files.contains_key(&format!("{skill}/SKILL.md"))) {
            return Err(Error::new(Code::InvalidArgument, format!("toolchain {id} brings no skill {skill} for an AI agent, and rack has none for it")).with("toolchain", id));
        }
        let own = TEXTS.iter().filter(|(path, _)| path.starts_with("rack/")).map(|(path, text)| (in_project(path), text.replace("{{toolchain}}", id).into_bytes()));
        let files: BTreeMap<String, Vec<u8>> = files.into_iter().map(|(path, data)| (in_project(&path), data)).chain(own).collect();
        match files.keys().find(|path| !is_skill_file(path)) {
            Some(path) => Err(Error::new(Code::Integrity, format!("toolchain {id} has a skill's file that no project may have: {path}")).with("toolchain", id)),
            None => Ok(Skills { toolchain: id.to_string(), files }),
        }
    }

    /// The record of these files, a line for each, so that a change of one is a change of its line.
    fn record(&self) -> Vec<u8> {
        let files: Vec<String> = self.files.iter().map(|(path, data)| format!("    \"{path}\": \"{}\"", sha256(data))).collect();
        format!("{{\n  \"schema\": {RECORD_SCHEMA},\n  \"toolchain\": \"{}\",\n  \"files\": {{\n{}\n  }}\n}}\n", self.toolchain, files.join(",\n")).into_bytes()
    }

    /// Every file for a new project, the record among them.
    pub(crate) fn all(&self) -> BTreeMap<String, Vec<u8>> {
        let mut all = self.files.clone();
        all.insert(SKILLS_RECORD.to_string(), self.record());
        all
    }

    /// What a new project gets, by path.
    pub(crate) fn paths(&self) -> Vec<String> {
        self.all().into_keys().chain(SKILLS.map(link_of)).collect()
    }

    /// Makes the links of a new project.
    pub(crate) fn link(top: &Path) -> Result<()> {
        make_links(top, &SKILLS.map(link_of))
    }

    /// What rack would do for the project or workspace at `top`, whose files it only reads. It fails, naming every file that is not as rack
    /// wrote it, when there is one.
    pub fn plan(&self, top: &Path) -> Result<Vec<(String, Action)>> {
        let recorded = read_record(top)?.map(|r| r.files).unwrap_or_default();
        let paths: BTreeSet<&String> = self.files.keys().chain(recorded.keys()).collect();
        let mut all = Vec::new();
        for path in paths {
            let wanted = self.files.get(path);
            let found = look(top, path, wanted.map(Vec::as_slice), recorded.get(path))?;
            all.push(At { path: path.clone(), has: wanted.is_some(), found });
        }
        if !claude_reads_shared(top)? {
            for skill in SKILLS {
                all.push(At { path: link_of(skill), has: true, found: look_at_link(top, skill)? });
            }
        }
        match decide_skills(&all) {
            SkillsPlan::Go(steps) => Ok(steps),
            SkillsPlan::Held(held) => Err(held_back(&held)),
        }
    }
}

/// Files that are somebody's: what they are, and what to do to keep them or to have rack's.
fn held_back(held: &[String]) -> Error {
    let (are, them) = if held.len() == 1 { ("is not as rack wrote it", "it") } else { ("are not as rack wrote them", "them") };
    Error::new(Code::InvalidArgument, format!("{} {are}, so nothing was written", held.join(", "))).with("files", held.join(",")).hint(format!(
        "to keep your text, move {them} into a skill of another name; to have rack's, delete {them}. Then run `rack skills` again"
    ))
}

/// What is at a skill's file's path.
fn look(top: &Path, path: &str, wanted: Option<&[u8]>, recorded: Option<&String>) -> Result<Found> {
    let names: Vec<&str> = path.split('/').collect();
    let (_, above) = names.split_last().expect("a path has a name");
    match folders::find(top, above) {
        Place::None => return Ok(Found::Missing),
        // rack's skills are not put behind a link; where a skill's own folder is one, or a file, that is somebody's skill.
        Place::Refused(at) if at.strip_prefix(top).is_ok_and(|p| p.components().count() <= SHARED.len()) => return Err(Error::new(Code::Io, folders::refused(&at))),
        Place::Refused(_) => return Ok(Found::Other),
        Place::Folder(_) => {}
    }
    let file = top.join(path);
    match fs::symlink_metadata(&file) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(Found::Missing),
        Err(e) => return Err(io_err("read", &file)(e)),
        Ok(m) if !m.is_file() || m.len() > FILE_LIMIT => return Ok(Found::Other),
        Ok(_) => {}
    }
    let data = fs::read(&file).map_err(io_err("read", &file))?;
    Ok(if wanted == Some(&data) {
        Found::Wanted
    } else if recorded == Some(&sha256(&data)) {
        Found::Recorded
    } else {
        Found::Other
    })
}

/// Where the link at `link` leads, without looking at what is there: its own folder is known to be reached through no link.
fn leads_to(link: &Path) -> Result<PathBuf> {
    let to = fs::read_link(link).map_err(io_err("read", link))?;
    let mut at = link.parent().expect("a link lies in a folder").to_path_buf();
    for part in to.components() {
        match part {
            Component::ParentDir => drop(at.pop()),
            Component::CurDir => {}
            part => at.push(part),
        }
    }
    Ok(at)
}

/// Whether Claude Code's folder is the shared one already, by a link that somebody made. Another link there, or a file, is refused.
fn claude_reads_shared(top: &Path) -> Result<bool> {
    let Place::Refused(at) = folders::find(top, &CLAUDE) else { return Ok(false) };
    let is_link = fs::symlink_metadata(&at).is_ok_and(|m| m.is_symlink());
    let depth = at.strip_prefix(top).map_or(0, |p| p.components().count());
    if is_link && leads_to(&at)? == SHARED[..depth].iter().fold(top.to_path_buf(), |p, name| p.join(name)) {
        return Ok(true);
    }
    Err(Error::new(Code::Io, folders::refused(&at)))
}

fn look_at_link(top: &Path, skill: &str) -> Result<Found> {
    let link = top.join(link_of(skill));
    match fs::symlink_metadata(&link) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(Found::Missing),
        Err(e) => Err(io_err("read", &link)(e)),
        Ok(m) if m.is_symlink() && leads_to(&link)? == top.join(SHARED[0]).join(SHARED[1]).join(skill) => Ok(Found::Wanted),
        Ok(_) => Ok(Found::Other),
    }
}

fn make_links(top: &Path, links: &[String]) -> Result<()> {
    if links.is_empty() {
        return Ok(());
    }
    let dir = folders::make(top, &CLAUDE).map_err(|at| Error::new(Code::Io, folders::refused(&at)))?;
    for link in links {
        let skill = link.rsplit('/').next().expect("a path has a name");
        symlink(target_of(skill), dir.join(skill)).map_err(io_err("make the link", &dir.join(skill)))?;
    }
    dir.ancestors().take(CLAUDE.len() + 1).try_for_each(sync_dir)
}

/// Reads the record, if the project has one.
fn read_record(top: &Path) -> Result<Option<Record>> {
    if let Place::Refused(at) = folders::find(top, &SHARED[..1]) {
        return Err(Error::new(Code::Io, folders::refused(&at)));
    }
    let Some(data) = read_bounded(&top.join(SKILLS_RECORD), FILE_LIMIT)? else { return Ok(None) };
    let bad = |why: String| Error::new(Code::InvalidArgument, format!("{SKILLS_RECORD} is not as rack writes it: {why}")).with("file", SKILLS_RECORD).hint("restore it from version control");
    let v = rack_schema::parse(&data, Mode::Strict, 0).map_err(|e| bad(e.to_string()))?;
    let Value::Object(members) = v else { return Err(bad("it is no object".into())) };
    let get = |name: &str| members.iter().find(|m| m.name == name).map(|m| &m.value);
    if get("schema") != Some(&Value::Number(RECORD_SCHEMA as f64)) {
        return Err(bad(format!("its schema is not {RECORD_SCHEMA}")));
    }
    let Some(Value::String(toolchain)) = get("toolchain") else { return Err(bad("it names no toolchain".into())) };
    let Some(Value::Object(listed)) = get("files") else { return Err(bad("it lists no files".into())) };
    let mut files = BTreeMap::new();
    for m in listed {
        let Value::String(digest) = &m.value else { return Err(bad(format!("{:?} has no digest", m.name))) };
        if !is_skill_file(&m.name) {
            return Err(bad(format!("{:?} is no file of a skill of rack's", m.name)));
        }
        files.insert(m.name.clone(), digest.clone());
    }
    Ok(Some(Record { toolchain: toolchain.clone(), files }))
}

/// The toolchain that the skills of the project or workspace at `top` were written for, if rack wrote any.
pub fn skills_toolchain(top: &Path) -> Result<Option<String>> {
    Ok(read_record(top)?.map(|r| r.toolchain))
}

impl Project {
    /// Writes the skills into the project, all or none, and removes what an earlier rack wrote and this one does not have.
    /// Nothing is changed when somebody changed any of the files.
    pub fn write_skills(&self, skills: &Skills) -> Result<SkillsWritten> {
        let steps = skills.plan(&self.dir)?;
        let of = |want: Action| steps.iter().filter(|(_, a)| *a == want).map(|(p, _)| p.clone()).collect::<Vec<_>>();
        let mut did = SkillsWritten { written: of(Action::Write), unchanged: of(Action::Leave).into_iter().filter(|p| self.dir.join(p).exists()).collect(), removed: of(Action::Remove) };
        for path in &did.removed {
            let file = self.dir.join(path);
            fs::remove_file(&file).map_err(io_err("remove", &file))?;
            sync_dir(file.parent().expect("a file lies in a folder"))?;
        }
        let (links, files): (Vec<String>, Vec<String>) = did.written.iter().cloned().partition(|p| !skills.files.contains_key(p));
        let mut commit: BTreeMap<String, Vec<u8>> = files.iter().map(|p| (p.clone(), skills.files[p].clone())).collect();
        let record = skills.record();
        if read_bounded(&self.dir.join(SKILLS_RECORD), FILE_LIMIT)?.as_ref() != Some(&record) {
            commit.insert(SKILLS_RECORD.to_string(), record);
            did.written.push(SKILLS_RECORD.to_string());
        }
        self.commit(&commit)?;
        make_links(&self.dir, &links)?;
        did.written.sort();
        Ok(did)
    }
}
