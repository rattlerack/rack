//! rack's tests of the skills that it writes for an AI agent.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::os::unix::fs::symlink;
use std::path::{Path, PathBuf};
use std::time::Duration;

use rack_failure::Code;

use super::*;
use crate::generate_test::test_toolchain;
use crate::race_test::{homes, open, temp_dir, wait};
use crate::skills::{Known, TOOLCHAINS};

const ID: &str = "0.3.58";

fn write(dir: &Path, skills: &Skills) -> rack_failure::Result<SkillsWritten> {
    let p = open(dir).unwrap();
    let did = p.write_skills(skills);
    p.close().unwrap();
    did
}

/// Every file and link below `dir`, but rack's own state, with its text or where it leads.
fn tree(dir: &Path) -> BTreeMap<String, String> {
    fn walk(root: &Path, dir: &Path, out: &mut BTreeMap<String, String>) {
        for e in fs::read_dir(dir).unwrap() {
            let path = e.unwrap().path();
            let rel = path.strip_prefix(root).unwrap().to_string_lossy().into_owned();
            let m = fs::symlink_metadata(&path).unwrap();
            if m.is_symlink() {
                out.insert(rel, format!("-> {}", fs::read_link(&path).unwrap().display()));
            } else if m.is_dir() {
                if rel != STATE_DIR {
                    walk(root, &path, out);
                }
            } else {
                out.insert(rel, String::from_utf8(fs::read(&path).unwrap()).unwrap());
            }
        }
    }
    let mut out = BTreeMap::new();
    walk(dir, dir, &mut out);
    out
}

/// The skills as an older rack had them: one text differs, one file is not there yet, and there is one that was given up.
fn older() -> Skills {
    let mut s = Skills::of(ID).unwrap();
    s.toolchain = "0.3.57".into();
    s.files.insert(".agents/skills/rattle/SKILL.md".into(), b"older".to_vec());
    s.files.insert(".agents/skills/antt/references/gone.md".into(), b"given up".to_vec());
    s.files.remove(".agents/skills/rattle/references/large.md").unwrap();
    s
}

#[test]
fn a_project_gets_every_file_once_and_an_update_changes_only_what_differs() {
    let (dir, skills) = (temp_dir("skills"), Skills::of(ID).unwrap());
    let did = write(&dir, &skills).unwrap();
    let on_disk = tree(&dir);
    assert_eq!(did.written, on_disk.keys().cloned().collect::<Vec<_>>());
    assert!(did.unchanged.is_empty() && did.removed.is_empty(), "{did:?}");
    for skill in SKILLS {
        assert_eq!(on_disk[&format!(".claude/skills/{skill}")], format!("-> ../../.agents/skills/{skill}"));
        let through = fs::read_to_string(dir.join(".claude/skills").join(skill).join("SKILL.md")).unwrap();
        assert!(through.starts_with(&format!("---\nname: {skill}\ndescription: ")) && through.contains(&format!("\n  toolchain: \"{ID}\"\n---\n")), "{through:.300}");
        for file in ["LICENSE", "NOTICE"] {
            assert!(on_disk.contains_key(&format!(".agents/skills/{skill}/{file}")), "{skill} has no {file}");
        }
    }
    assert_eq!(skills_toolchain(&dir).unwrap().as_deref(), Some(ID));

    let again = write(&dir, &skills).unwrap();
    assert!(again.written.is_empty() && again.removed.is_empty() && again.unchanged.len() == on_disk.len() - 1, "{again:?}");
    assert_eq!(tree(&dir), on_disk);
    remove_tree(&dir).unwrap();

    // From an older rack's, with a file and a link that were deleted since.
    let dir = temp_dir("skills-older");
    write(&dir, &older()).unwrap();
    fs::remove_file(dir.join(".agents/skills/rack/SKILL.md")).unwrap();
    fs::remove_file(dir.join(".claude/skills/antt")).unwrap();
    let did = write(&dir, &skills).unwrap();
    assert_eq!(did.written, [SKILLS_RECORD, ".agents/skills/rack/SKILL.md", ".agents/skills/rattle/SKILL.md", ".agents/skills/rattle/references/large.md", ".claude/skills/antt"]);
    assert_eq!(did.removed, [".agents/skills/antt/references/gone.md"]);
    assert_eq!(tree(&dir), on_disk);
    remove_tree(&dir).unwrap();
}

#[test]
fn a_file_that_is_not_as_rack_wrote_it_holds_back_everything() {
    type Change = (&'static str, fn(&Path), &'static [&'static str]);
    let cases: [Change; 6] = [
        ("a changed file", |d| fs::write(d.join(".agents/skills/rattle/SKILL.md"), "older, and mine").unwrap(), &[".agents/skills/rattle/SKILL.md"]),
        ("a changed file that this rack has no more", |d| fs::write(d.join(".agents/skills/antt/references/gone.md"), "mine").unwrap(), &[".agents/skills/antt/references/gone.md"]),
        ("a file in a new one's place", |d| fs::write(d.join(".agents/skills/rattle/references/large.md"), "mine").unwrap(), &[".agents/skills/rattle/references/large.md"]),
        (
            "a skill copied by hand for Claude Code, and a changed file",
            |d| {
                fs::remove_file(d.join(".claude/skills/rattle")).unwrap();
                fs::create_dir(d.join(".claude/skills/rattle")).unwrap();
                fs::write(d.join(".claude/skills/rattle/SKILL.md"), "mine").unwrap();
                fs::write(d.join(".agents/skills/rack/NOTICE"), "mine").unwrap();
            },
            &[".agents/skills/rack/NOTICE", ".claude/skills/rattle"],
        ),
        (
            "a link that leads elsewhere",
            |d| {
                fs::remove_file(d.join(".claude/skills/rack")).unwrap();
                symlink("/nowhere", d.join(".claude/skills/rack")).unwrap();
            },
            &[".claude/skills/rack"],
        ),
        ("no record of what rack wrote", |d| fs::remove_file(d.join(SKILLS_RECORD)).unwrap(), &[".agents/skills/rattle/SKILL.md"]),
    ];
    for (name, change, held) in cases {
        let dir = temp_dir("skills-held");
        write(&dir, &older()).unwrap();
        change(&dir);
        let before = tree(&dir);
        let e = write(&dir, &Skills::of(ID).unwrap()).expect_err(name);
        let hint = e.hinted().unwrap_or_default();
        assert!(e.code == Code::InvalidArgument && e.to_string().starts_with(&format!("{} ", held.join(", "))), "{name}: {e}");
        assert!(hint.contains("to keep your text, move") && hint.contains("to have rack's, delete"), "{name}: {hint}");
        assert_eq!(tree(&dir), before, "{name}: something was changed");
        // What the hint says to do ends it.
        for path in held {
            remove_tree(&dir.join(path)).unwrap();
        }
        write(&dir, &Skills::of(ID).unwrap()).unwrap_or_else(|e| panic!("{name}, once deleted: {e}"));
        remove_tree(&dir).unwrap();
    }
}

// A repository may be a stranger's: a link in the place of a folder leads to a person's own files, and a record names what is removed.
#[test]
fn nothing_is_written_or_removed_behind_a_link_or_outside_the_skills() {
    let skills = Skills::of(ID).unwrap();
    for link in [".agents", ".agents/skills", ".agents/skills/rattle", ".agents/skills/rattle/references", ".claude", ".claude/skills"] {
        let (dir, home) = (temp_dir("skills-link"), temp_dir("skills-home"));
        fs::create_dir_all(dir.join(link).parent().unwrap()).unwrap();
        symlink(&home, dir.join(link)).unwrap();
        let before = tree(&dir);
        write(&dir, &skills).expect_err(link);
        assert_eq!((tree(&dir), tree(&home)), (before, BTreeMap::new()), "{link}");
        remove_tree(&dir).unwrap();
        remove_tree(&home).unwrap();
    }
    for path in ["src/lib.rt", ".agents/skills/rattle/../../../rack.toml", ".agents/skills/mine/SKILL.md", ".agents/skills/rattle", "/etc/passwd", ".agents/skills/rattle//x", ".agents/skills/rattle/.git"] {
        let dir = temp_dir("skills-record");
        fs::create_dir_all(dir.join(".agents")).unwrap();
        fs::create_dir(dir.join("src")).unwrap();
        fs::write(dir.join("src/lib.rt"), "x").unwrap();
        fs::write(dir.join(SKILLS_RECORD), format!("{{\"schema\":1,\"toolchain\":\"{ID}\",\"files\":{{\"{path}\":\"{}\"}}}}", sha256(b"x"))).unwrap();
        let before = tree(&dir);
        let e = write(&dir, &skills).expect_err(path);
        assert!(e.to_string().contains("no file of a skill of rack's"), "{path}: {e}");
        assert_eq!(tree(&dir), before, "{path}");
        remove_tree(&dir).unwrap();
    }
}

// A person may have led Claude Code to the shared folder already.
#[test]
fn a_link_from_one_folder_to_the_other_needs_no_more_links() {
    for (link, to) in [(".claude/skills", "../.agents/skills"), (".claude", ".agents")] {
        let dir = temp_dir("skills-led");
        fs::create_dir_all(dir.join(link).parent().unwrap()).unwrap();
        symlink(to, dir.join(link)).unwrap();
        let did = write(&dir, &Skills::of(ID).unwrap()).unwrap();
        assert!(did.written.iter().all(|p| p.starts_with(".agents/")), "{did:?}");
        assert!(dir.join(".claude/skills/rattle/SKILL.md").is_file(), "{link}");
        assert!(write(&dir, &Skills::of(ID).unwrap()).unwrap().written.is_empty(), "{link}");
        remove_tree(&dir).unwrap();
    }
}

fn copy(from: &Path, to: &Path) {
    fs::create_dir_all(to).unwrap();
    fs::set_permissions(to, fs::metadata(from).unwrap().permissions()).unwrap();
    for e in fs::read_dir(from).unwrap().flatten() {
        let to = to.join(e.file_name());
        match e.file_type().unwrap() {
            t if t.is_symlink() => symlink(fs::read_link(e.path()).unwrap(), to).unwrap(),
            t if t.is_dir() => copy(&e.path(), &to),
            _ => fs::copy(e.path(), to).map(drop).unwrap(),
        }
    }
}

// Whenever an update is cut off, no file is then taken for a person's: the next run ends it.
#[test]
fn an_update_that_is_cut_off_is_ended_by_the_next() {
    let (top, copies) = (temp_dir("skills-crash"), temp_dir("skills-copies"));
    for (from, before) in [("nothing", None), ("older", Some(older()))] {
        let dir = top.join(from);
        fs::create_dir(&dir).unwrap();
        if let Some(older) = before {
            write(&dir, &older).unwrap();
        }
        let steps = std::rc::Rc::new(std::cell::RefCell::new(Vec::<PathBuf>::new()));
        let p = open(&dir).unwrap();
        crash::listen(Some(Box::new({
            let (dir, copies, steps) = (dir.clone(), copies.join(from), steps.clone());
            move |event| {
                if matches!(event, crash::Event::Changed) {
                    let to = copies.join(steps.borrow().len().to_string());
                    copy(&dir, &to);
                    steps.borrow_mut().push(to);
                }
            }
        })));
        let done = p.write_skills(&Skills::of(ID).unwrap());
        crash::listen(None);
        done.unwrap();
        p.close().unwrap();
        let want = tree(&dir);
        assert!(steps.borrow().len() > 5, "{from}: {} steps", steps.borrow().len());
        for cut in steps.borrow().iter() {
            write(cut, &Skills::of(ID).unwrap()).unwrap_or_else(|e| panic!("cut off at {}: {e}", cut.display()));
            assert_eq!(tree(cut), want, "cut off at {}", cut.display());
        }
    }
    remove_tree(&top).unwrap();
    remove_tree(&copies).unwrap();
}

#[test]
fn a_new_project_is_made_with_them_and_a_workspace_has_them_at_its_top() {
    let skills = Skills::of(ID).unwrap();
    let parent = temp_dir("skills-init");
    let made = init_with_skills(&parent, "demo", "lib", &test_toolchain(), Some(&skills)).unwrap();
    let on_disk: BTreeSet<PathBuf> = tree(&made.path).into_keys().filter(|p| p.starts_with(".agents") || p.starts_with(".claude")).map(|p| made.path.join(p)).collect();
    assert_eq!(made.skills.iter().cloned().collect::<BTreeSet<_>>(), on_disk);
    assert!(write(&made.path, &skills).unwrap().written.is_empty(), "rack skills has more to do");

    let top = parent.join("workspace");
    fs::create_dir_all(top.join("crates")).unwrap();
    fs::write(top.join(WORKSPACE_FILE), "schema = 1\nmembers = []\n").unwrap();
    let member = |name: &str| init_member(&top, &top.join("crates"), name, "lib", &test_toolchain(), Some(&skills), &homes(&parent), wait(Duration::from_secs(1)));
    let made = member("one").unwrap();
    assert!(made.skills.contains(&top.join(".agents/skills/rattle/SKILL.md")) && !top.join("crates/one/.agents").exists(), "{:?}", made.skills);
    assert!(member("two").unwrap().skills.is_empty(), "the second member wrote them again");
    // A changed file is found before anything is made.
    fs::write(top.join(".agents/skills/rattle/SKILL.md"), "mine").unwrap();
    let before = tree(&top);
    member("three").unwrap_err();
    assert_eq!(tree(&top), before);
    remove_tree(&parent).unwrap();
}

// A toolchain brings the skills of Rattle and AnTT, a page that rack does not know among them, and rack adds its own.
#[test]
fn a_toolchain_brings_its_skills() {
    assert!(Skills::of("9.9.9").is_none());
    let file = |path: &str| (path.to_string(), path.as_bytes().to_vec());
    let files: BTreeMap<String, Vec<u8>> = ["antt/SKILL.md", "rattle/SKILL.md", "rattle/references/new.md"].map(file).into();
    let skills = Skills::brought("9.9.9", files.clone()).unwrap();
    assert_eq!(skills.files[".agents/skills/rattle/references/new.md"], b"rattle/references/new.md");
    let own = String::from_utf8(skills.files[".agents/skills/rack/SKILL.md"].clone()).unwrap();
    assert!(own.contains("uses Rattle toolchain 9.9.9.") && !own.contains("{{"), "{own}");
    let dir = temp_dir("skills-brought");
    assert!(write(&dir, &skills).unwrap().written.contains(&".agents/skills/rattle/references/new.md".to_string()));
    // Whoever goes back to an older toolchain has its files, and the page that it lacks goes.
    assert!(write(&dir, &Skills::of(ID).unwrap()).unwrap().removed.contains(&".agents/skills/rattle/references/new.md".to_string()));
    remove_tree(&dir).unwrap();
    for (without, path, code, says) in [(Some("antt/SKILL.md"), None, Code::InvalidArgument, "brings no skill antt"), (None, Some("rattle/../../x"), Code::Integrity, "that no project may have"), (None, Some("rattle/.hidden"), Code::Integrity, "that no project may have")] {
        let mut files = files.clone();
        without.map(|path| files.remove(path));
        files.extend(path.map(file));
        let e = Skills::brought("9.9.9", files).unwrap_err();
        assert!(e.code == code && e.to_string().contains(says) && e.to_string().contains("9.9.9"), "{e}");
    }
}

// What differs between two toolchains is told of each as it is there.
#[test]
fn each_toolchain_has_its_own_platforms_and_calls() {
    let text = |id: &str, file: &str| String::from_utf8(Skills::of(id).unwrap().files[&format!(".agents/skills/rattle/references/{file}")].clone()).unwrap();
    for file in ["guide.md", "reference.md"] {
        assert!(!text("0.3.58", file).contains("read_ready") && text("0.27.376", file).contains("`std::io::read_ready`"), "{file}");
    }
    let (before, now) = (text("0.3.58", "reference.md"), text("0.27.376", "reference.md"));
    assert!(before.contains("That is the only target so far.") && !before.contains("macos"));
    assert!(!now.contains("only target so far") && now.contains("The targets are `x86_64-linux` and `aarch64-macos`.") && now.contains("\n\nA program for `aarch64-macos` has weaker guarantees."));
}

#[test]
fn only_a_toolchain_that_runs_build_scripts_is_said_to() {
    let text = |id: &str, file: &str| String::from_utf8(Skills::of(id).unwrap().files[&format!(".agents/skills/rattle/references/{file}")].clone()).unwrap();
    for known in TOOLCHAINS {
        let runs = !["0.3.58", "0.27.376"].contains(&known.id);
        for file in ["guide.md", "reference.md"] {
            let text = text(known.id, file);
            assert_eq!(text.contains("the crate `process`"), runs, "{} {file}", known.id);
            assert_eq!(text.contains("can't start a process"), !runs, "{} {file}", known.id);
            assert_eq!(text.contains("procedural macro or build script") || text.contains("procedural macros or build scripts"), !runs, "{} {file}", known.id);
            assert!(!text.contains("{{"), "{} {file} has a placeholder that nothing filled", known.id);
        }
        assert_eq!(text(known.id, "reference.md").contains("\n\n## Build scripts\n\nA `build.rt` beside `rack.toml`"), runs, "{}", known.id);
    }
}

/// The files of skills/, but the one that is for us, with the paths that a project has them at.
#[test]
fn the_skills_are_the_repositorys() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../skills");
    let on_disk: BTreeSet<String> = tree(&root).into_keys().filter(|p| p.contains('/')).collect();
    let mut written: BTreeSet<String> = Skills::of(ID).unwrap().files.into_keys().map(|p| p.strip_prefix(".agents/skills/").unwrap().to_string()).collect();
    for shared in ["antt/LICENSE", "antt/NOTICE", "rattle/LICENSE", "rattle/NOTICE", "rack/LICENSE"] {
        assert!(written.remove(shared), "{shared}");
    }
    assert_eq!(written, on_disk);
}

// An agent is sent to no command that a project of rack does not have, and to no file that is not there. A word that says so
// rightly has its line here.
#[test]
fn what_an_agent_reads_names_only_what_a_project_of_rack_has() {
    const RIGHT: [&str; 4] = [
        // What rack generates, and nobody edits.
        "| `rack.toml` | The crate's name, kind, toolchain and dependencies. rack generates `BUILD.bazel` and `MODULE.bazel` from it, so don't edit those. |",
        "| `rack.lock`, `MODULE.bazel`, `BUILD.bazel` | Written by `rack lock`. Never edit them. Commit them with `rack.toml`. |",
        // What a build script prints, in the words that rack reads.
        "- **It tells the build what to link by lines that it prints:** `cargo::rustc-link-lib=static=NAME`",
        "- **`cargo::rustc-cfg` reaches only `.rs` files,**",
    ];
    for known in TOOLCHAINS {
        names_only_what_is_there(known, &RIGHT);
    }
}

fn names_only_what_is_there(known: &Known, right: &[&str]) {
    let (repository, commit) = known.source.split_once("/blob/").unwrap();
    let skills = Skills::of(known.id).unwrap();
    for (path, data) in &skills.files {
        let text = std::str::from_utf8(data).unwrap();
        assert!(!text.contains("{{"), "{path} keeps a placeholder");
        if path.ends_with(".md") && !path.contains("/rack/") {
            assert!(text.contains("<!-- Changed by RattleRack contributors, 2026,"), "{path} does not say that it was changed");
        }
        for (n, line) in text.lines().enumerate() {
            let at = || format!("{path}:{}: {line}", n + 1);
            if right.iter().any(|right| line.contains(right)) {
                continue;
            }
            // Addresses on the web are at the toolchain's commit, and say where they lead.
            let mut own = String::new();
            for (i, part) in line.split(repository).enumerate() {
                let rest = if i == 0 { part } else { part.strip_prefix(&format!("/blob/{commit}")).unwrap_or_else(|| panic!("an address without the toolchain's commit: {}", at())) };
                own.push_str(if i == 0 { rest } else { rest.find([')', ' ']).map_or("", |end| &rest[end..]) });
            }
            let lower = own.to_lowercase();
            for word in ["bazel", "cargo", "proved = false", "unproved", "axioms = ", "rattle build", "rattle_library", "rattle_binary", ".dev`", "--only", "@rattle//", "antt_src"] {
                assert!(!lower.contains(word), "{word}: {}", at());
            }
            // Each path of Rattle's repository is one below the toolchain's folder.
            assert!(!own.contains(".rack/"), "a folder that no project has: {}", at());
            let bare = own.replace("$(rack path toolchain)/rattle/", "").replace("TOOLCHAIN/rattle/", "").replace("https://github.com/rattlerack/rattle", "");
            for start in ["rattle/library", "rattle/logic", "rattle/docs", "rattle/tests", "rattle/examples", "rattle/compiler", "rattle/bazel", "antt/docs", "antt/crates", "ANTT/", "](../", "mathlib/"] {
                let said = start == "rattle/library" || start == "rattle/logic";
                assert!(!bare.contains(start) || said && bare.contains("What they name below"), "{start}: {}", at());
            }
            // A file that it points to beside it is there.
            for link in own.split("](").skip(1).filter_map(|l| l.split([')', '#']).next()).filter(|l| l.ends_with(".md")) {
                let to = format!("{}/{link}", path.rsplit_once('/').unwrap().0);
                assert!(skills.files.contains_key(&to), "{to} is not there: {}", at());
            }
        }
    }
}
