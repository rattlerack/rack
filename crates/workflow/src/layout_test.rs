//! rack fmt over a project whose formatters are played: a text is laid out once it has no two spaces
//! together, and one with REFUSED in it is refused. tests/staged.rs has the toolchain's own.

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use rack_bazel::{Confine, RunResult, Spec};
use rack_failure::{Code, Error, Failure, Result};
use rack_transport::Cancel;

use crate::workflow_test::{Fixture, want_code};
use crate::*;

#[derive(Clone, Default)]
struct Played {
    /// The paths in the stage of the files laid out.
    asked: Arc<Mutex<Vec<String>>>,
    /// A file that somebody edits meanwhile.
    edited: Option<PathBuf>,
    /// What the paths inside lie under, as on a Mac.
    root: &'static str,
}

impl Confine for Played {
    fn root(&self) -> &str {
        self.root
    }

    fn run(&self, _: &Cancel, spec: &Spec) -> Result<RunResult> {
        let (input, out) = (spec.input.as_ref().unwrap(), spec.export_dir.as_ref().unwrap().join("trees/out"));
        std::fs::create_dir_all(&out).unwrap();
        for line in std::fs::read_to_string(input.join("list")).unwrap().lines() {
            let [n, kind, path] = line.splitn(3, ' ').collect::<Vec<_>>()[..] else { panic!("{line}") };
            self.asked.lock().unwrap().push(format!("{kind} {path}"));
            // A proof file is a link in the layout, to a path inside the sandbox.
            let inside = |path: &str| {
                let (name, rest) = path.strip_prefix(self.root)?.strip_prefix("/given/")?.split_once('/')?;
                Some(spec.given[name].join(rest))
            };
            let at = inside(path).map_or(input.join(path), |link| inside(std::fs::read_link(link).unwrap().to_str().unwrap()).unwrap());
            let mut text = std::fs::read_to_string(at).unwrap();
            let refused = text.contains("REFUSED");
            let said = match kind {
                "proof" => format!("{path}:3:7: Parse: it says REFUSED\n"),
                _ => format!("error: {}/scratch/out/{n}: line 3: it says REFUSED\n", self.root),
            };
            while text.contains("  ") {
                text = text.replace("  ", " ");
            }
            for (name, body) in [(n.to_string(), text), (format!("{n}.said"), if refused { said } else { String::new() }), (format!("{n}.status"), format!("{}\n", i32::from(refused)))] {
                std::fs::write(out.join(name), body).unwrap();
            }
        }
        if let Some(file) = &self.edited {
            std::fs::write(file, "an edit").unwrap();
        }
        Ok(RunResult::default())
    }
}

/// A project of one Rattle file and two proof files, none of them laid out.
fn project(f: &Fixture) -> PathBuf {
    let dir = f.project("wire", "lib");
    for tree in ["src", "specs", "proofs", "lemmas"] {
        let _ = std::fs::remove_dir_all(dir.join(tree));
    }
    write(&dir, "src/lib.rt", "a  b\n");
    write(&dir, "specs/Lib.antt", "c  d\n");
    write(&dir, "lemmas/Deep/One.antt", "e  f\n");
    write(&dir, "src/notes.md", "g  h\n");
    dir
}

fn write(dir: &Path, path: &str, text: &str) {
    std::fs::create_dir_all(dir.join(path).parent().unwrap()).unwrap();
    std::fs::write(dir.join(path), text).unwrap();
}

fn read(dir: &Path, path: &str) -> String {
    std::fs::read_to_string(dir.join(path)).unwrap()
}

/// Puts a formatter of Rattle files in the fixture's toolchain, as a later toolchain has one.
fn with_rattle_formatter(f: &Fixture) {
    use std::os::unix::fs::PermissionsExt;
    let inst = f.manager.use_toolchain("0.1.0").unwrap();
    // An installed toolchain is read-only; this one is the test's own.
    for (path, mode) in [("", 0o755), ("bin", 0o755), ("files.sha256", 0o644)] {
        std::fs::set_permissions(inst.dir.join(path), std::fs::Permissions::from_mode(mode)).unwrap();
    }
    write(&inst.dir, RATTLE_FORMATTER, "it formats");
    let listed = read(&inst.dir, "files.sha256");
    let mut lines: Vec<String> = listed.lines().map(String::from).chain([format!("{}  {RATTLE_FORMATTER}", rack_project::sha256(b"it formats"))]).collect();
    lines.sort_by(|a, b| a[66..].cmp(&b[66..]));
    std::fs::write(inst.dir.join("files.sha256"), lines.join("\n") + "\n").unwrap();
    inst.release().unwrap();
}

fn run(f: &Fixture, dir: &Path, files: &[&str], check: bool, played: &Played) -> Result<FmtResult> {
    let sandbox = || Ok(Box::new(played.clone()) as Box<dyn Confine>);
    let files: Vec<PathBuf> = files.iter().map(|p| dir.join(p)).collect();
    fmt(&Env { sandbox: &sandbox, ..f.env() }, dir, &Pick::Here, &files, check)
}

/// What a failure says of each file.
fn failures(e: &Error) -> Vec<(String, String, Option<u32>)> {
    let of = |f: &Failure| match f {
        Failure::Layout { file, reason, place } => (file.clone(), reason.clone(), place.as_ref().map(|p| p.line)),
        other => panic!("{other:?}"),
    };
    e.failures.iter().map(of).collect()
}

fn not_laid_out(file: &str) -> (String, String, Option<u32>) {
    (file.into(), "it is not laid out".into(), None)
}

#[test]
fn a_projects_files_are_laid_out_once() {
    use std::os::unix::fs::PermissionsExt;
    let f = Fixture::new();
    with_rattle_formatter(&f);
    let dir = project(&f);
    std::fs::set_permissions(dir.join("src/lib.rt"), std::fs::Permissions::from_mode(0o600)).unwrap();
    let played = Played::default();
    let r = run(&f, &dir, &[], false, &played).unwrap();
    assert_eq!((r.files, r.changed), (3, vec!["src/lib.rt".to_string(), "specs/Lib.antt".into(), "lemmas/Deep/One.antt".into()]));
    assert_eq!(*played.asked.lock().unwrap(), ["rattle 0", "proof /given/editor/wire_specs/src/Lib.antt", "proof /given/editor/wire_specs/src/Lemmas/Deep/One.antt"]);
    assert_eq!([read(&dir, "src/lib.rt"), read(&dir, "specs/Lib.antt"), read(&dir, "lemmas/Deep/One.antt"), read(&dir, "src/notes.md")], ["a b\n", "c d\n", "e f\n", "g  h\n"]);
    assert_eq!(std::fs::metadata(dir.join("src/lib.rt")).unwrap().permissions().mode() & 0o777, 0o600);
    assert_eq!(run(&f, &dir, &[], false, &played).unwrap().changed, Vec::<String>::new());
    assert_eq!(run(&f, &dir, &[], true, &played).unwrap().files, 3);
    // The modules that rack declares in its copies are no files of the project's.
    let own: Vec<_> = ["specs", "lemmas", "lemmas/Deep"].iter().flat_map(|d| std::fs::read_dir(dir.join(d)).unwrap()).map(|e| e.unwrap().file_name()).collect();
    assert_eq!(own, ["Lib.antt", "Deep", "One.antt"]);
    let left: Vec<_> = std::fs::read_dir(dir.join(".rack")).unwrap().flatten().map(|e| e.file_name()).filter(|n| n.to_string_lossy().contains("fmt-")).collect();
    assert!(left.is_empty(), "{left:?}");
}

#[test]
fn a_check_names_each_file_and_changes_none() {
    let f = Fixture::new();
    with_rattle_formatter(&f);
    let dir = project(&f);
    write(&dir, "specs/Lib.antt", "laid out\n");
    let e = run(&f, &dir, &[], true, &Played::default()).unwrap_err();
    assert_eq!((e.code, e.code.exit_status(), e.message.as_str()), (Code::NotFormatted, 10, "2 of 3 files are not laid out"));
    assert_eq!(failures(&e), [not_laid_out("src/lib.rt"), not_laid_out("lemmas/Deep/One.antt")]);
    assert_eq!([read(&dir, "src/lib.rt"), read(&dir, "lemmas/Deep/One.antt")], ["a  b\n", "e  f\n"]);
}

#[test]
fn a_refused_file_is_named_and_left_and_the_others_are_done() {
    let f = Fixture::new();
    with_rattle_formatter(&f);
    let dir = project(&f);
    write(&dir, "src/bad.rt", "REFUSED  x\n");
    write(&dir, "specs/Bad.antt", "REFUSED  y\n");
    let e = run(&f, &dir, &[], false, &Played::default()).unwrap_err();
    assert_eq!((e.code, e.message.as_str()), (Code::NotFormatted, "2 of 5 files could not be laid out"));
    assert_eq!(failures(&e), [("src/bad.rt".into(), "it says REFUSED".into(), Some(3)), ("specs/Bad.antt".into(), "Parse: it says REFUSED".into(), Some(3))]);
    assert_eq!(e.details["changed"], "src/lib.rt,specs/Lib.antt,lemmas/Deep/One.antt");
    assert_eq!([read(&dir, "src/bad.rt"), read(&dir, "specs/Bad.antt"), read(&dir, "src/lib.rt")], ["REFUSED  x\n", "REFUSED  y\n", "a b\n"]);
}

#[test]
fn a_toolchain_without_a_rattle_formatter_fails_for_those_files_alone() {
    let f = Fixture::new();
    let dir = project(&f);
    let lacks = ("src/lib.rt".to_string(), "toolchain 0.1.0 has no formatter of Rattle files; a later toolchain has".to_string(), None);
    let e = run(&f, &dir, &[], true, &Played::default()).unwrap_err();
    assert_eq!(e.message, "2 of 3 files are not laid out, and 1 of 3 files could not be laid out");
    assert_eq!(failures(&e), [lacks.clone(), not_laid_out("specs/Lib.antt"), not_laid_out("lemmas/Deep/One.antt")]);
    let e = run(&f, &dir, &[], false, &Played::default()).unwrap_err();
    assert_eq!((e.code, failures(&e)), (Code::NotFormatted, vec![lacks]));
    assert_eq!([read(&dir, "src/lib.rt"), read(&dir, "specs/Lib.antt")], ["a  b\n", "c d\n"]);
}

#[test]
fn only_the_projects_own_files_can_be_named() {
    let f = Fixture::new();
    with_rattle_formatter(&f);
    let dir = project(&f);
    let r = run(&f, &dir, &["specs/Lib.antt", "src/../specs/Lib.antt"], false, &Played::default()).unwrap();
    assert_eq!((r.files, r.changed), (1, vec!["specs/Lib.antt".to_string()]));
    assert_eq!(read(&dir, "src/lib.rt"), "a  b\n");
    write(&dir, ".rack/check/a.rt", "a  b\n");
    std::os::unix::fs::symlink(dir.join("src/lib.rt"), dir.join("src/link.rt")).unwrap();
    for (file, why) in [
        (".rack/check/a.rt", "is no source of the project's"),
        ("BUILD.bazel", "is no source of the project's"),
        ("../elsewhere.rt", "cannot read"),
        ("src/notes.md", "is neither a Rattle file (.rt) nor a proof file (.antt)"),
        ("src/link.rt", "is not a regular file"),
        ("src", "is not a regular file"),
    ] {
        want_code(file, run(&f, &dir, &[file], false, &Played::default()), Code::InvalidArgument, why);
    }
}

// On a Mac the sandbox's paths lie under a folder of its own: the commands get them so, and no message shows it.
#[test]
fn a_sandbox_with_a_root_gives_the_same_answers() {
    let f = Fixture::new();
    with_rattle_formatter(&f);
    let dir = project(&f);
    write(&dir, "src/bad.rt", "REFUSED  x\n");
    write(&dir, "specs/Bad.antt", "REFUSED  y\n");
    let played = Played { root: "/slot/0", ..Played::default() };
    let e = run(&f, &dir, &[], false, &played).unwrap_err();
    assert!(played.asked.lock().unwrap().contains(&"proof /slot/0/given/editor/wire_specs/src/Lib.antt".to_string()));
    assert_eq!(failures(&e), [("src/bad.rt".into(), "it says REFUSED".into(), Some(3)), ("specs/Bad.antt".into(), "Parse: it says REFUSED".into(), Some(3))]);
    assert_eq!([read(&dir, "src/lib.rt"), read(&dir, "lemmas/Deep/One.antt")], ["a b\n", "e f\n"]);
}

#[test]
fn an_edit_made_meanwhile_is_kept() {
    let f = Fixture::new();
    with_rattle_formatter(&f);
    let dir = project(&f);
    let played = Played { edited: Some(dir.join("src/lib.rt")), ..Played::default() };
    let e = run(&f, &dir, &[], false, &played).unwrap_err();
    assert_eq!(failures(&e), [("src/lib.rt".into(), "it was changed while rack laid it out, and stays as it is now".into(), None)]);
    assert_eq!([read(&dir, "src/lib.rt"), read(&dir, "specs/Lib.antt")], ["an edit", "c d\n"]);
}
