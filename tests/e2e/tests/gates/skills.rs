//! What rack skills tells an agent, held against the real toolchain that it is written for: the crate that the rattle skill shows
//! passes a check as it stands there, a file of the toolchain that a skill names is there, and the scratch project that the antt
//! skill describes is checked by the toolchain's own AnTT.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use rack_e2e::*;
use rack_registrytest::{Catalog, Outcome};

/// The blocks of code in a Markdown text, each with its language.
fn blocks(text: &str) -> Vec<(&str, String)> {
    let mut out = Vec::new();
    let mut open: Option<(&str, String)> = None;
    for line in text.lines() {
        match (&mut open, line.strip_prefix("```")) {
            (Some(_), Some(_)) => out.extend(open.take()),
            (Some((_, code)), None) => code.push_str(&format!("{line}\n")),
            (None, Some(language)) => open = Some((language, String::new())),
            (None, None) => {}
        }
    }
    assert!(open.is_none(), "a block of code has no end");
    out
}

/// The paths below the toolchain's folder that a text names.
fn named(text: &str) -> Vec<String> {
    let of = |rest: &str| rest.split(|c: char| !(c.is_ascii_alphanumeric() || "._-/".contains(c))).next().unwrap().trim_end_matches(['.', '/']).to_string();
    let text = text.replace("$(rack path toolchain)/", "TOOLCHAIN/");
    text.split("TOOLCHAIN/").skip(1).map(of).collect()
}

pub fn what_the_skills_say_holds_on_the_toolchain() -> Outcome {
    let (rack, archive) = real_toolchain()?;
    let origin = public_origin()?;
    let manifest = manifest_of(&archive);
    let issued = a_minute_ago();
    let toolchain = publish_toolchain(&origin, &manifest, &archive, issued);
    deploy(&origin, &Catalog { sequence: 1, issued, previous: None, toolchains: vec![toolchain], cans: vec![], files: vec![], before: None, before_cans: None });
    let site = Site::new("e2e-skills", &origin);
    let a = site.place("a");
    a.rack(&rack, 0, &["toolchain", "install", &manifest.id]);
    a.rack(&rack, 0, &["toolchain", "default", &manifest.id]);
    let work = a.work();

    a.cli(&rack, &work, 0, &["init", "sift", "--kind", "lib", "--skills"]);
    let project = work.join("sift");
    let skill = |name: &str| fs::read_to_string(project.join(".claude/skills").join(name).join("SKILL.md")).unwrap();
    let rattle = skill("rattle");
    let shown = blocks(&rattle);
    let code: Vec<&String> = shown.iter().filter(|(l, _)| *l == "rattle").map(|(_, c)| c).collect();
    let antt: Vec<&String> = shown.iter().filter(|(l, _)| *l == "antt").map(|(_, c)| c).collect();
    // The imports that each file takes in place of a comment, the crate's three files, and a lemma that is no part of it.
    let ([source], [imports, specs, invariants, proofs, _]) = (&code[..], &antt[..]) else { panic!("the skill shows {} and {} blocks of code", code.len(), antt.len()) };
    fs::write(project.join("src/lib.rt"), source).unwrap();
    // As the skill says of a library: its line for the allowances is kept, and they let `small` use the heap.
    let specs = &format!("pub mod Allows\n\n{specs}");
    edit(&project.join("specs/Allows.antt"), "(\"\", no_more)", "(\"\", allocations)");
    for (file, text) in [("specs/Lib.antt", specs), ("proofs/Invariants.antt", invariants), ("proofs/Lib.antt", proofs)] {
        assert_eq!(text.matches("-- the imports above\n").count(), 1, "{file}");
        fs::write(project.join(file), text.replace("-- the imports above\n", imports)).unwrap();
    }
    a.cli(&rack, &project, 0, &["lock"]);
    let checked = a.cli(&rack, &project, 0, &["check"]);
    assert_eq!(checked["openGoals"], 0, "{checked}");
    // It is the contract that is proved: a body that breaks it is refused.
    edit(&project.join("src/lib.rt"), "if x < limit {", "if x <= limit {");
    let e = a.cli(&rack, &project, 6, &["check", "small"]);
    assert_eq!(e["code"], "PROOF_FAILED", "{e}");

    let at = PathBuf::from(text(&a.cli(&rack, &project, 0, &["path", "toolchain"])["path"]));
    let mut seen = 0;
    for path in files(&project.join(".agents")).into_keys() {
        for name in named(&fs::read_to_string(project.join(".agents").join(&path)).unwrap()) {
            assert!(at.join(&name).exists(), "{} names TOOLCHAIN/{name}, which is not there", path.display());
            seen += 1;
        }
    }
    assert!(seen > 20, "the skills name {seen} files of the toolchain");

    let text = skill("antt");
    let shown = blocks(&text);
    let of = |language: &str| shown.iter().find(|(l, _)| *l == language).map(|(_, code)| code).unwrap_or_else(|| panic!("the skill shows no {language}"));
    let scratch = work.join("scratch");
    fs::create_dir_all(scratch.join("src")).unwrap();
    fs::write(scratch.join("antt-project.json"), of("json").replace("TOOLCHAIN", &at.to_string_lossy())).unwrap();
    fs::write(scratch.join("src/Lib.antt"), of("antt")).unwrap();
    // Its last definition is left open on purpose.
    let ran = antt_in(&scratch, &at, &["check", "--allow-holes", "src/Lib.antt"]);
    assert!(ran.contains("0 rejected, 1 with holes"), "{ran}");
    Ok(())
}

/// Runs the toolchain's AnTT with a cache of its own, and returns what it said.
fn antt_in(dir: &Path, toolchain: &Path, args: &[&str]) -> String {
    let out = Command::new(toolchain.join("bin/antt")).args(args).current_dir(dir).env("ANTT_CACHE_DIR", dir.join("cache")).output().unwrap();
    let said = format!("{}{}", String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr));
    assert!(out.status.success(), "antt {args:?}: {said}");
    said
}
