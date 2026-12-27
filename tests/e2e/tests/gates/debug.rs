//! A person steps through a program: rack debug at a terminal, with the real toolchain, sandbox and debuggers.

use std::fs;
use std::time::Duration;

use rack_bazel::{PROGRAMS_PATH, look_path};
use rack_e2e::*;
use rack_journeys::Session;
use rack_registrytest::{Catalog, Outcome};

/// How long rack may take to check its inputs and build.
const LONG: Duration = Duration::from_secs(15 * 60);
/// How long a debugger may take to answer.
const ANSWER: Duration = Duration::from_secs(60);

const PROGRAM: &str = r#"//! stepped: what the gate steps through.

#[derive(Drop)]
struct Order {
    name: String,
    amounts: Vec<u64>,
}

fn add_up(order: &Order) -> u64 {
    let mut total: u64 = 0;
    for amount in order.amounts.iter() {
        total = total.wrapping_add(*amount);
    }
    total
}

#[unconfined]
fn main() -> u8 {
    let order = Order { name: String::from("tea"), amounts: vec![3, 4, 5] };
    let sum = add_up(&order);
    println!("{} {}", order.name, sum);
    if std::env::args().count() > 1 {
        std::thread::sleep(std::time::Duration::from_secs(600));
    }
    0
}
"#;

/// The line of the program that has this text, from 1.
fn line_of(text: &str) -> usize {
    PROGRAM.lines().position(|l| l.contains(text)).unwrap() + 1
}

/// Whether the toolchain's archive has a file, by its path from the toolchain's folder.
fn has(archive: &[u8], file: &str) -> bool {
    let mut tar = tar::Archive::new(flate2::read::GzDecoder::new(archive));
    tar.entries().unwrap().any(|e| e.unwrap().path().unwrap().iter().skip(1).collect::<std::path::PathBuf>() == std::path::Path::new(file))
}

pub fn a_program_is_stepped_through_in_a_debugger() -> Outcome {
    let (rack, archive) = real_toolchain()?;
    let origin = public_origin()?;
    let manifest = manifest_of(&archive);
    let issued = a_minute_ago();
    let toolchain = publish_toolchain(&origin, &manifest, &archive, issued);
    deploy(&origin, &Catalog { sequence: 1, issued, previous: None, toolchains: vec![toolchain], cans: vec![], files: vec![], before: None });
    let site = Site::new("e2e-debug", &origin);
    let mut a = site.place("a");
    a.set("TERM", "xterm-256color");
    a.rack(&rack, 0, &["toolchain", "install", &manifest.id]);
    a.rack(&rack, 0, &["toolchain", "default", &manifest.id]);
    let work = a.work();
    a.cli(&rack, &work, 0, &["init", "stepped", "--kind", "bin"]);
    let project = work.join("stepped");
    fs::write(project.join("src/main.rt"), PROGRAM).unwrap();
    // As a project from somebody else may bring them.
    for file in [".gdbinit", ".lldbinit", "stepped-gdb.gdb"] {
        fs::write(project.join(file), "shell echo INTRUDED\n").unwrap();
    }
    a.cli(&rack, &project, 0, &["lock"]);
    let debug = |args: &[&str]| Session::start(a.scoped(&rack, &project, &[&["debug"], args].concat()), [true, true, true], "", (120, 60));

    if !has(&archive, "bin/rattle-debug") {
        let e = debug(&[]).end_within(LONG);
        assert!(e.code == 3 && e.given_back && e.screen.iter().any(|l| l.contains(&format!("toolchain {} has no bin/rattle-debug", manifest.id))), "{e:?}");
        return Ok(());
    }

    a.cli(&rack, &project, 0, &["build"]);
    let program = fs::read(project.join(".rack/out/stepped")).unwrap();
    let (inside, asked) = (line_of("total.wrapping_add"), line_of("add_up(&order)"));
    let mut tried = 0;
    for debugger in ["gdb", "lldb"] {
        if look_path(debugger, PROGRAMS_PATH.as_ref()).is_none() {
            continue;
        }
        tried += 1;
        let shows = has(&archive, &format!("debugger/rattle_{debugger}.py"));
        let gdb = debugger == "gdb";
        let say = |of_gdb: &str, of_lldb: &str| if gdb { of_gdb.to_string() } else { of_lldb.to_string() };
        let mut s = debug(&["--debugger", debugger, "--", "stay"]);
        s.sees_within(LONG, "It is not the program that rack run starts.");
        if !shows {
            s.sees("tells a debugger lines and callers, and no variables");
        }
        s.sees_within(ANSWER, &format!("({debugger}) ")).waits(500);
        // At a line, with its callers.
        s.types(&say(&format!("break src/main.rt:{inside}\n"), &format!("breakpoint set -f main.rt -l {inside}\n")));
        s.sees_within(ANSWER, "Breakpoint 1").types("run\n");
        s.sees_within(ANSWER, &say("hit Breakpoint 1", "stop reason = breakpoint 1.1").replace("hit Breakpoint 1", "Breakpoint 1, stepped::add_up"));
        s.types("bt\n").sees_within(ANSWER, &format!("main.rt:{asked}"));
        // To the next line, which is the loop's head again.
        s.types("next\n").sees_within(ANSWER, &say(&format!("{}\t", inside - 1).replace('\t', "  "), &format!("main.rt:{}", inside - 1)));
        if shows {
            s.types(&say("print total\n", "frame variable total\n")).sees_within(ANSWER, &say("$1 = 3", "total = 3"));
            s.types(&say("print *order\n", "frame variable *order\n")).sees_within(ANSWER, &say(r#"name: "tea", amounts: Vec(3) = {3, 4, 5}"#, r#"name = "tea""#));
        }
        // Ctrl-C stops the program, which waits, and not the debugger or rack.
        s.types(&say("delete\n", "breakpoint delete -f\n")).waits(500);
        if gdb {
            s.types("y\n").waits(500);
        }
        s.types("continue\n").sees_within(ANSWER, "tea 12").waits(500).types("\x03");
        s.sees_within(ANSWER, &say("SIGINT", "SIGSTOP"));
        s.types(&say("kill\n", "process kill\n")).waits(500);
        if gdb {
            s.types("y\n").waits(500);
        }
        s.types("quit\n");
        let e = s.end_within(ANSWER);
        assert!(e.code == 0 && e.given_back, "{debugger}: {e:?}");
        assert!(!e.drawn.contains("INTRUDED"), "{debugger} ran what the project brought: {}", e.drawn);
    }
    if tried == 0 {
        return Err("needs gdb or lldb".into());
    }

    // The finished program is as it was, and rack run starts it without a build.
    assert_eq!(fs::read(project.join(".rack/out/stepped")).unwrap(), program);
    let ran = a.raw(&rack, &project, &["run"]);
    assert!(ran.code == 0 && ran.stdout == "tea 12\n" && ran.stderr.contains("uses the program built at"), "{ran:?}");

    // What does not compile is said on the project's own line, and no debugger starts.
    fs::write(project.join("src/main.rt"), PROGRAM.replace("let mut total: u64 = 0;", "let mut total: u64 = \"\";")).unwrap();
    let e = debug(&[]).end_within(LONG);
    assert!(e.code != 0 && e.given_back && e.screen.iter().any(|l| l.contains(&format!("src/main.rt:{}", line_of("let mut total")))), "{e:?}");
    Ok(())
}
