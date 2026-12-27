//! The project files with which AnTT reads a Rattle project's specs and proofs.
//!
//! AnTT checks a file only as a module of a library that an `antt-project.json` declares, and a Rattle project has none:
//! `rattle` makes the libraries of a crate in memory. rack lays the same ones out in a folder of its own, a link for each
//! file, under the names that Rattle's imports give them: `Rattle.NAME.specs` for specs/ and lemmas/, and
//! `Rattle.NAME.crate.proofs`, `invariants` and `impls` for proofs/. The logic's own libraries have project files.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};

use rack_bazel::{GIVEN_PATH, TOOLCHAIN_PATH};
use rack_failure::{Code, Error, Result};
use serde_json::{Value, json};

/// The project file that AnTT reads.
const PROJECT_FILE: &str = "antt-project.json";
/// The names of the folders given to the sandbox: this layout, and the project or workspace.
pub const EDITOR: &str = "editor";
pub const PROJECT: &str = "project";
/// Where the toolchain keeps the standard library's crates and its logic.
const LIBRARY: &str = "rattle/library/";
const LOGIC: [&str; 2] = ["rattle/logic/", "rattle/antt/"];

/// The path of a given folder inside the sandbox, without the root that it lies under on a Mac.
pub fn given(name: &str) -> String {
    format!("{GIVEN_PATH}/{name}")
}

/// A crate whose AnTT files are laid out.
pub struct Crate {
    pub name: String,
    /// Its folder, on the host and inside the sandbox, there without its root.
    pub host: PathBuf,
    pub inside: String,
    /// Its .antt files, from its folder.
    pub files: BTreeSet<String>,
    /// Whether it is the user's own, whose text may come to import whatever it can.
    pub own: bool,
}

/// One library: where Rattle's imports find it, its modules' files by path under src/, and what it may import.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Library {
    mount: String,
    /// The file inside the sandbox of each module.
    links: BTreeMap<String, String>,
    /// The other libraries here that it mounts, by folder.
    needs: BTreeSet<String>,
}

/// The whole layout: each library by its folder, and the logic's by name.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Layout {
    libraries: BTreeMap<String, Library>,
    logic: BTreeMap<String, String>,
}

fn io_err(what: String) -> impl FnOnce(std::io::Error) -> Error {
    move |e| Error::wrap(Code::Io, e, what)
}

/// The .antt files in a crate's specs/, lemmas/ and proofs/. No link is followed, as a build stages none.
pub fn antt_files(folder: &Path) -> Result<BTreeSet<String>> {
    fn walk(root: &Path, dir: &Path, out: &mut BTreeSet<String>) -> std::io::Result<()> {
        for e in fs::read_dir(dir)? {
            let e = e?;
            let kind = e.file_type()?;
            if kind.is_dir() {
                walk(root, &e.path(), out)?;
            } else if kind.is_file() && e.path().extension().is_some_and(|x| x == "antt") {
                out.extend(e.path().strip_prefix(root).ok().and_then(Path::to_str).map(str::to_string));
            }
        }
        Ok(())
    }
    let mut out = BTreeSet::new();
    for tree in ["specs", "lemmas", "proofs"] {
        let dir = folder.join(tree);
        if dir.is_dir() {
            walk(folder, &dir, &mut out).map_err(io_err(format!("cannot read {}", dir.display())))?;
        }
    }
    Ok(out)
}

/// Which library of its crate a file belongs to, and its path there.
fn home(file: &str) -> Option<(&'static str, String)> {
    let (tree, rest) = file.split_once('/')?;
    match tree {
        "specs" => Some(("specs", rest.into())),
        "lemmas" => Some(("specs", format!("Lemmas/{rest}"))),
        _ => {
            for (kind, root) in [("invariants", "Invariants"), ("impls", "Impls")] {
                if rest.strip_suffix(".antt") == Some(root) {
                    return Some((kind, "Lib.antt".into()));
                }
                if let Some(below) = rest.strip_prefix(root).and_then(|r| r.strip_prefix('/')) {
                    return Some((kind, below.into()));
                }
            }
            Some(("proofs", rest.into()))
        }
    }
}

fn mount_of(krate: &str, kind: &str) -> String {
    if kind == "specs" { format!("Rattle.{krate}.specs") } else { format!("Rattle.{krate}.crate.{kind}") }
}

/// The module paths of Rattle's crates that a text names.
fn named(text: &str) -> impl Iterator<Item = &str> {
    text.match_indices("Rattle.").map(|(at, _)| {
        let rest = &text[at..];
        &rest[..rest.find(|c: char| !(c.is_alphanumeric() || matches!(c, '.' | '_' | '-'))).unwrap_or(rest.len())]
    })
}

/// Whether `path` is the module `mount` or one below it.
fn under(path: &str, mount: &str) -> bool {
    path.strip_prefix(mount).is_some_and(|rest| rest.is_empty() || rest.starts_with('.'))
}

impl Layout {
    /// The layout of these crates over the logic of the toolchain, whose files are `inventory`, installed at `toolchain`.
    pub fn new<'a>(crates: &[Crate], inventory: impl Iterator<Item = &'a str>, toolchain: &Path) -> Result<Layout> {
        let mut logic: BTreeMap<String, String> = BTreeMap::new();
        for file in inventory.filter(|f| LOGIC.iter().any(|l| f.starts_with(l)) && f.ends_with(PROJECT_FILE)) {
            let folder = file.trim_end_matches(PROJECT_FILE).trim_end_matches('/');
            let data = fs::read(toolchain.join(file)).map_err(io_err(format!("cannot read the toolchain's {file}")))?;
            let v: Value = serde_json::from_slice(&data).map_err(|e| Error::wrap(Code::Integrity, e, format!("the toolchain's {file} is not JSON")))?;
            let name = v["name"].as_str().ok_or_else(|| Error::new(Code::Integrity, format!("the toolchain's {file} has no name")))?;
            // A platform's own files of a library lie in a folder of it, as a library of its name: the outer one is the library.
            let within = |inner: &str, outer: &str| inner.strip_prefix(outer).is_some_and(|rest| rest.starts_with('/'));
            match logic.get(name) {
                Some(other) if within(folder, other) => {}
                Some(other) if !within(other, folder) => return Err(Error::new(Code::Integrity, format!("the toolchain's {other} and {folder} are both the library {name}"))),
                _ => {
                    logic.insert(name.to_string(), folder.to_string());
                }
            }
        }
        let mut libraries: BTreeMap<String, Library> = BTreeMap::new();
        let mut texts: BTreeMap<String, String> = BTreeMap::new();
        for k in crates {
            for file in &k.files {
                let Some((kind, at)) = home(file) else { continue };
                let folder = format!("{}_{kind}", k.name);
                let l = libraries.entry(folder.clone()).or_insert_with(|| Library { mount: mount_of(&k.name, kind), links: BTreeMap::new(), needs: BTreeSet::new() });
                l.links.insert(at, format!("{}/{file}", k.inside));
                let text = fs::read_to_string(k.host.join(file)).map_err(io_err(format!("cannot read {}", k.host.join(file).display())))?;
                texts.entry(folder).or_default().push_str(&text);
            }
        }
        // Without its root a library has no modules.
        libraries.retain(|_, l| l.links.contains_key("Lib.antt"));
        let mounts: Vec<(String, String)> = libraries.iter().map(|(folder, l)| (folder.clone(), l.mount.clone())).collect();
        let mut layout = Layout { libraries, logic };
        // What the texts import comes first: an edge that is only offered never keeps one of these out.
        for (folder, text) in &texts {
            let paths: BTreeSet<&str> = named(text).collect();
            for (other, mount) in &mounts {
                if paths.iter().any(|p| under(p, mount)) {
                    layout.need(folder, other);
                }
            }
        }
        let own: BTreeSet<&str> = crates.iter().filter(|k| k.own).map(|k| k.name.as_str()).collect();
        for (folder, _) in &mounts {
            if folder.rsplit_once('_').is_some_and(|(name, _)| own.contains(name)) {
                for (other, _) in &mounts {
                    layout.need(folder, other);
                }
            }
        }
        Ok(layout)
    }

    /// Has a library mount another, unless that one already reaches it: AnTT refuses a cycle.
    fn need(&mut self, folder: &str, other: &str) {
        if folder != other && self.libraries.contains_key(folder) && !self.reaches(other, folder) {
            self.libraries.get_mut(folder).expect("it is there").needs.insert(other.to_string());
        }
    }

    fn reaches(&self, from: &str, to: &str) -> bool {
        let (mut seen, mut open) = (BTreeSet::new(), vec![from]);
        while let Some(at) = open.pop() {
            if at == to {
                return true;
            }
            if seen.insert(at) {
                open.extend(self.libraries.get(at).into_iter().flat_map(|l| l.needs.iter().map(String::as_str)));
            }
        }
        false
    }

    /// Writes it into the empty folder `dir`, for a sandbox whose paths lie under `root`. What it names there it names whole:
    /// on a Mac the folder is a link inside, and a path that climbs out of it would end up elsewhere.
    pub fn write(&self, dir: &Path, root: &str) -> Result<()> {
        for (folder, l) in &self.libraries {
            let mut mounts: BTreeMap<&str, String> = self.logic.iter().map(|(name, at)| (name.as_str(), format!("{root}{TOOLCHAIN_PATH}/{at}"))).collect();
            mounts.insert(&l.mount, ".".into());
            mounts.extend(l.needs.iter().map(|n| (self.libraries[n].mount.as_str(), format!("../{n}"))));
            let project = json!({"name": folder, "mounts": mounts, "native-extensions": ["nat", "char", "string"]});
            let at = dir.join(folder);
            let cannot = || io_err(format!("cannot write {}", at.display()));
            fs::create_dir_all(at.join("src")).map_err(cannot())?;
            fs::write(at.join(PROJECT_FILE), project.to_string()).map_err(cannot())?;
            for (path, target) in &l.links {
                let link = at.join("src").join(path);
                fs::create_dir_all(link.parent().expect("a link lies in src/")).map_err(cannot())?;
                std::os::unix::fs::symlink(format!("{root}{target}"), &link).map_err(cannot())?;
            }
        }
        Ok(())
    }

    /// Each file laid out, inside the sandbox, by the path that AnTT knows it by, both without the sandbox's root.
    pub fn links(&self) -> impl Iterator<Item = (String, &str)> {
        self.libraries.iter().flat_map(|(folder, l)| l.links.iter().map(move |(path, target)| (format!("{}/{folder}/src/{path}", given(EDITOR)), target.as_str())))
    }

    /// The folders of the toolchain that AnTT reads.
    pub fn reads(file: &str) -> bool {
        file == "bin/antt" || LOGIC.iter().any(|l| file.starts_with(l)) || (file.starts_with(LIBRARY) && file.ends_with(".antt"))
    }
}

/// The standard library's crates in a toolchain, whose files are `inventory`.
pub fn library_crates<'a>(inventory: impl Iterator<Item = &'a str>, toolchain: &Path) -> Vec<Crate> {
    let mut crates: BTreeMap<&str, BTreeSet<String>> = BTreeMap::new();
    for (name, file) in inventory.filter_map(|f| f.strip_prefix(LIBRARY)?.split_once('/')) {
        // Its proofs are no user's to import.
        if file.ends_with(".antt") && (file.starts_with("specs/") || file.starts_with("lemmas/")) {
            crates.entry(name).or_default().insert(file.to_string());
        }
    }
    crates.into_iter().map(|(name, files)| Crate { name: name.into(), host: toolchain.join(LIBRARY).join(name), inside: format!("{TOOLCHAIN_PATH}/{LIBRARY}{name}"), files, own: false }).collect()
}

/// An import of a module that only the compiler has, such as `Rattle.wire.crate.given`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Written {
    pub module: String,
    /// Its bytes in the text, the whole import's.
    pub at: std::ops::Range<usize>,
    /// The line of its first word, from 1.
    pub line: u32,
}

/// The imports in a text of what the compiler writes: it hands no AnTT text of it to anybody, and the modules that a check
/// keeps are of the compiler's own build of AnTT, which `antt` does not take.
pub fn written(text: &str) -> Vec<Written> {
    let mut out: Vec<Written> = Vec::new();
    let mut open = false;
    let mut at = 0;
    for (n, line) in text.split_inclusive('\n').enumerate() {
        let end = at + line.len();
        // An import goes on over the lines that are indented under it.
        if open && line.starts_with([' ', '\t']) {
            out.last_mut().expect("one is open").at.end = end;
        } else {
            open = false;
            let mut words = line.strip_prefix("pub ").unwrap_or(line).split_whitespace();
            if let (Some("from" | "use"), Some(module)) = (words.next(), words.next())
                && let Some((_, rest)) = module.strip_prefix("Rattle.").and_then(|m| m.split_once('.'))
                && !["specs", "crate.proofs", "crate.invariants", "crate.impls"].iter().any(|m| under(rest, m))
            {
                out.push(Written { module: module.into(), at: at..end, line: n as u32 + 1 });
                open = true;
            }
        }
        at = end;
    }
    out
}

/// The text without those imports, every other character at its line and column.
pub fn without_written(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut at = 0;
    for w in written(text) {
        out.push_str(&text[at..w.at.start]);
        for c in text[w.at.clone()].chars() {
            if matches!(c, '\n' | '\r') { out.push(c) } else { out.extend(std::iter::repeat_n(' ', c.len_utf16())) }
        }
        at = w.at.end;
    }
    out.push_str(&text[at..]);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Folder(PathBuf);

    impl Folder {
        fn new(name: &str) -> Folder {
            let dir = std::env::temp_dir().join(format!("rack-layout-{name}-{}", std::process::id()));
            let _ = fs::remove_dir_all(&dir);
            fs::create_dir_all(&dir).unwrap();
            Folder(dir)
        }

        fn krate(&self, name: &str, own: bool, files: &[(&str, &str)]) -> Crate {
            let host = self.0.join(name);
            for (f, text) in files {
                fs::create_dir_all(host.join(f).parent().unwrap()).unwrap();
                fs::write(host.join(f), text).unwrap();
            }
            Crate { name: name.into(), files: antt_files(&host).unwrap(), host, inside: format!("/given/project/{name}"), own }
        }
    }

    impl Drop for Folder {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn each_file_is_a_module_under_the_name_that_rattle_gives_it() {
        let f = Folder::new("names");
        let k = f.krate("wire", true, &[("specs/Lib.antt", ""), ("specs/Sizes.antt", ""), ("lemmas/Lists.antt", ""), ("proofs/Lib.antt", ""), ("proofs/Invariants.antt", ""), ("proofs/Impls/A.antt", ""), ("src/x.antt", "")]);
        let l = Layout::new(&[k], std::iter::empty(), &f.0).unwrap();
        let links: Vec<_> = l.links().map(|(a, b)| format!("{} {}", a.trim_start_matches("/given/editor/"), b.trim_start_matches("/given/project/wire/"))).collect();
        assert_eq!(links, [
            "wire_invariants/src/Lib.antt proofs/Invariants.antt",
            "wire_proofs/src/Lib.antt proofs/Lib.antt",
            "wire_specs/src/Lemmas/Lists.antt lemmas/Lists.antt",
            "wire_specs/src/Lib.antt specs/Lib.antt",
            "wire_specs/src/Sizes.antt specs/Sizes.antt",
        ], "and Impls/ without its root is no library");
        assert_eq!(l.libraries["wire_specs"].mount, "Rattle.wire.specs");
        assert_eq!(l.libraries["wire_invariants"].mount, "Rattle.wire.crate.invariants");
    }

    #[test]
    fn libraries_mount_what_they_import_and_never_in_a_circle() {
        let f = Folder::new("mounts");
        let crates = [
            f.krate("core", false, &[("specs/Lib.antt", "")]),
            f.krate("std", false, &[("specs/Lib.antt", "from Rattle.core.specs.Text use a\n")]),
            f.krate("app", true, &[("specs/Lib.antt", ""), ("proofs/Lib.antt", "from Rattle.app.specs use b\n")]),
            f.krate("app_kit", true, &[("specs/Lib.antt", "from Rattle.std.specs use c\n")]),
        ];
        let l = Layout::new(&crates, std::iter::empty(), &f.0).unwrap();
        let needs = |n: &str| l.libraries[n].needs.iter().map(String::as_str).collect::<Vec<_>>();
        assert_eq!(needs("core_specs"), [""; 0]);
        assert_eq!(needs("std_specs"), ["core_specs"]);
        assert!(needs("app_proofs").contains(&"app_specs") && needs("app_kit_specs").contains(&"std_specs"));
        // A user's text may import the standard library's specs before it does.
        assert!(needs("app_specs").contains(&"core_specs"));
        for a in l.libraries.keys() {
            assert!(l.libraries[a].needs.iter().all(|b| !l.reaches(b, a)), "{a} is in a circle");
        }
    }

    #[test]
    fn a_layout_is_written_as_antt_reads_it() {
        let f = Folder::new("written");
        let toolchain = f.0.join("toolchain");
        fs::create_dir_all(toolchain.join("rattle/logic/sep")).unwrap();
        fs::write(toolchain.join("rattle/logic/sep/antt-project.json"), r#"{"name": "RattleSep"}"#).unwrap();
        let k = f.krate("wire", true, &[("specs/Lib.antt", "")]);
        let l = Layout::new(&[k], ["rattle/logic/sep/antt-project.json", "rattle/compiler/x/antt-project.json"].into_iter(), &toolchain).unwrap();
        let out = f.0.join("out");
        l.write(&out, "/slot/0").unwrap();
        let project: Value = serde_json::from_slice(&fs::read(out.join("wire_specs/antt-project.json")).unwrap()).unwrap();
        assert_eq!(project["mounts"], json!({"Rattle.wire.specs": ".", "RattleSep": "/slot/0/toolchain/rattle/logic/sep"}));
        assert_eq!(fs::read_link(out.join("wire_specs/src/Lib.antt")).unwrap(), Path::new("/slot/0/given/project/wire/specs/Lib.antt"));
    }

    // A toolchain keeps a platform's own files of a library in a folder of that library, under the same name.
    #[test]
    fn of_two_libraries_of_a_name_the_outer_folder_is_mounted_and_strangers_are_refused() {
        let f = Folder::new("same-name");
        let toolchain = f.0.join("toolchain");
        let project = |folder: &str| {
            fs::create_dir_all(toolchain.join(folder)).unwrap();
            fs::write(toolchain.join(folder).join(PROJECT_FILE), r#"{"name": "RattleSystem"}"#).unwrap();
            format!("{folder}/{PROJECT_FILE}")
        };
        let (outer, inner) = (project("rattle/logic/system"), project("rattle/logic/system/macos"));
        for order in [[&outer, &inner], [&inner, &outer]] {
            let l = Layout::new(&[], order.into_iter().map(String::as_str), &toolchain).unwrap();
            assert_eq!(l.logic["RattleSystem"], "rattle/logic/system", "{order:?}");
        }
        let other = project("rattle/logic/systematic");
        let e = Layout::new(&[], [&outer, &other].into_iter().map(String::as_str), &toolchain).unwrap_err();
        assert!(e.code == Code::Integrity && e.to_string().contains("rattle/logic/systematic"), "{e}");
    }

    #[test]
    fn only_imports_of_what_the_compiler_writes_are_left_out_and_nothing_moves() {
        let text = "from Rattle.w.specs use a\npub from Rattle.w.crate.given use\n    𝓁-given,\n  b\nfrom std.Path use ◌≡◌\nuse Rattle.w.types as t\nfrom Rattle.w.crate.proofs.X use c\nd = Rattle.w.types.e\n";
        let found: Vec<_> = written(text).into_iter().map(|w| (w.module, w.line)).collect();
        assert_eq!(found, [("Rattle.w.crate.given".to_string(), 2), ("Rattle.w.types".to_string(), 6)]);
        let left = without_written(text);
        let units = |t: &str| t.lines().map(|l| l.encode_utf16().count()).collect::<Vec<_>>();
        assert_eq!(units(&left), units(text));
        let kept: Vec<_> = left.lines().map(str::trim).filter(|l| !l.is_empty()).collect();
        assert_eq!(kept, ["from Rattle.w.specs use a", "from std.Path use ◌≡◌", "from Rattle.w.crate.proofs.X use c", "d = Rattle.w.types.e"]);
        assert_eq!(without_written("x = 1\n"), "x = 1\n");
    }
}
