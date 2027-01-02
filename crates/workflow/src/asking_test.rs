//! What `rack lock` asks the compiler, and what a build asks again. The compiler is played: it says of each `use NAME::..` and `NAME::..!` whose crate
//! it is not given what the real one says. All else is as it is run: the script, on this computer in the place of the sandbox, and the interfaces that
//! it makes and reads. What the real compiler says is tried with the real toolchain (tests/e2e).

use std::fs;
use std::path::Path;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use rack_bazel::{Confine, RunResult, Spec};
use rack_failure::{Code, Result};
use rack_project::Given;
use rack_registrytest::{Entry, Home};
use rack_schema::Libraries;
use rack_transport::Cancel;

use crate::script_test::Scripted;
use crate::workflow_test::{Fixture, want_code};
use crate::*;

/// It reads the root and what lies beside it. A line with `cfg(test)` is there with --tests alone, and one that is `broken` compiles never.
const COMPILER: &str = r#"#!/bin/bash
[ $# -gt 1 ] || { echo 'usage: rattle STEP --crate-name NAME --output FILE [OPTION]... INPUT...'; exit; }
root=$2 tests= given=' core std ' out= more= dir=
while [ $# -gt 0 ]; do
  case $1 in
    --interface) [ -s "$2" ] || { echo "error: can't read $2: No such file or directory (os error 2)"; exit 1; }; given+="$(basename "$2" .rti) " ;;
    --tests) tests=1 ;; --output) out=$2 ;; --codegen-output) more=$2 ;; --out-dir) dir=${2#*=} ;;
  esac
  shift
done
case $root in */build.rt) files=$root ;; *) files=$(find "$(dirname "$root")" ${dir:+"$dir"} -type f | sort) ;; esac
grep -q 'needs what its script writes' $files && [ -z "$dir" ] && { echo "error: this needs a UTF-8 file inside the folder of the crate's root"; exit 1; }
said=$(for f in $files; do awk -v f="$f" -v given="$given" -v tests="$tests" '
  /cfg\(test\)/ && !tests { next }
  /^broken/ { printf "error: expected an item\n  --> %s:%d:1\n", f, NR }
  match($0, /(use |  )[a-z_]+::/) {
    at = RSTART + (substr($0, RSTART, 4) == "use " ? 4 : 2); name = substr($0, at); sub(/::.*/, "", name)
    if (index(given, " " name " ") || name ~ /^(crate|self|super)$/) next
    if ($0 ~ /!\(/) printf "error: no macro named `%s` is in scope\n  --> %s:%d:%d\n", "m", f, NR, at
    else printf "error: nothing named `%s` is in scope\n  --> %s:%d:%d\n", name, f, NR, at
  }' "$f"; done)
[ -z "$said" ] || { echo "$said"; exit 1; }
echo "of $given" > "$out"; [ -z "$more" ] || cp "$out" "$more"
"#;

/// The sandbox, but for the compiler's runs, which are this computer's.
struct Here {
    machine: crate::script_test::Machine,
    runs: Arc<AtomicUsize>,
    /// The scripts that were run.
    scripts: Arc<Mutex<Vec<String>>>,
}

fn copy(from: &Path, to: &Path) {
    fs::create_dir_all(to).unwrap();
    for e in fs::read_dir(from).unwrap().map(|e| e.unwrap()) {
        if e.file_type().unwrap().is_dir() { copy(&e.path(), &to.join(e.file_name())) } else { fs::copy(e.path(), to.join(e.file_name())).unwrap(); }
    }
}

struct Rooted {
    home: Home,
    here: Here,
    root: String,
}

impl Confine for Rooted {
    fn root(&self) -> &str {
        &self.root
    }

    fn run(&self, cancel: &Cancel, spec: &Spec) -> Result<RunResult> {
        if spec.command[0] != "bash" || !spec.command[2].contains("--crate-name") {
            return self.here.machine.run(cancel, spec);
        }
        self.here.runs.fetch_add(1, Ordering::SeqCst);
        self.here.scripts.lock().unwrap().push(spec.command[2].clone());
        let root = self.home.path();
        for name in ["scratch", "given", "toolchain"] {
            let _ = fs::remove_file(root.join(name)).or_else(|_| fs::remove_dir_all(root.join(name)));
        }
        std::os::unix::fs::symlink(spec.toolchain.as_ref().unwrap(), root.join("toolchain")).unwrap();
        copy(spec.input.as_ref().unwrap(), &root.join("scratch/workspace"));
        spec.given.iter().for_each(|(name, from)| copy(from, &root.join("given").join(name)));
        let ran = std::process::Command::new(&spec.command[0]).args(&spec.command[1..]).current_dir(root.join("scratch/workspace")).output().unwrap();
        assert!(ran.stdout.is_empty() && ran.stderr.is_empty(), "{ran:?}");
        for tree in &spec.trees {
            copy(&root.join("scratch").join(&tree.path), &spec.export_dir.as_ref().unwrap().join("trees").join(&tree.path));
        }
        Ok(RunResult { exit_code: ran.status.code().unwrap(), ..RunResult::default() })
    }
}

struct Asks {
    s: Scripted,
    runs: Arc<AtomicUsize>,
    scripts: Arc<Mutex<Vec<String>>>,
}

impl Asks {
    fn new() -> Asks {
        let interface = |name: &str| ["rti", "rtc"].map(|end| (format!("rattle/build/checked/{}/library/{name}/{name}.{end}", "0".repeat(64)), Entry::file(format!("the interface of {name}\n"))));
        let mut files: Vec<(String, Entry)> = ["access", "alloc", "arena", "core", "heap", "process", "std"].iter().flat_map(|name| interface(name)).collect();
        files.push(("bin/rattle".into(), Entry::exe(COMPILER)));
        files.extend(["access", "alloc", "arena", "heap"].map(|name| (format!("rattle/library/{name}/BUILD.bazel"), Entry::file(""))));
        let s = Scripted::over(Fixture::with_files_in_both(&files), "true");
        fs::remove_file(s.dir.join("build.rt")).unwrap();
        Asks { s, runs: Default::default(), scripts: Default::default() }
    }

    /// Runs a command, and says how often the compiler was asked for something.
    fn on<T>(&self, go: impl FnOnce(&Env, &Path) -> Result<T>) -> (Result<T>, usize) {
        self.runs.store(0, Ordering::SeqCst);
        self.s.f.progress.lock().unwrap().clear();
        let sandbox = || {
            let home = Home::new("asked");
            let root = home.path().to_str().unwrap().to_string();
            Ok(Box::new(Rooted { home, here: Here { machine: self.s.m.clone(), runs: self.runs.clone(), scripts: self.scripts.clone() }, root }) as Box<dyn Confine>)
        };
        std::thread::sleep(std::time::Duration::from_millis(40));
        let r = go(&Env { sandbox: &sandbox, ..self.s.f.env() }, &self.s.dir);
        (r, self.runs.load(Ordering::SeqCst))
    }

    #[track_caller]
    fn lock(&self) -> usize {
        let (r, runs) = self.on(|e, dir| lock(e, dir, &LockOptions::default()));
        r.unwrap();
        runs
    }

    fn build_file(&self) -> Vec<u8> {
        fs::read(self.s.dir.join("BUILD.bazel")).unwrap()
    }

    fn given(&self) -> Given {
        Given::on_record(&self.build_file())
    }
}

fn set(names: &[&str]) -> Libraries {
    names.iter().map(|n| Libraries::named(n).unwrap()).collect()
}

fn of(own: &[&str], tests: &[&str]) -> Given {
    Given { own: set(own), tests: set(tests), ..Given::default() }
}

#[test]
fn a_crate_is_given_what_the_compiler_asks_for_and_no_more() {
    let a = Asks::new();
    // Where the name of no library stands, there is nothing to ask.
    a.s.write("src/part.rt", "use std::fs;\n");
    assert_eq!((a.lock(), a.given()), (0, of(&[], &[])));
    // A name that is something else asks for nothing either.
    a.s.write("src/part.rt", "mod heap;\nuse crate::heap::S;\n// process\n");
    assert_eq!((a.lock(), a.given()), (1, of(&[], &[])));
    // What only the tests name is theirs, and a macro is told by its path. Each answer may bring the next question.
    a.s.write("src/part.rt", "use alloc::vec::Vec;\nfn f() {\n  access::m!(1);\n}\n#[cfg(test)] use process::Command;\n#[cfg(test)] use alloc::boxed::Box;\n");
    let runs = a.lock();
    assert_eq!(a.given(), of(&["access", "alloc"], &["process"]), "{}", a.s.f.said());
    assert!(runs <= 4, "{runs}");
    // A later lock begins anew, so what nobody names any longer goes.
    a.s.write("src/part.rt", "use alloc::vec::Vec;\n");
    a.lock();
    assert_eq!(a.given(), of(&["alloc"], &[]));
    // The project's own file is the record, for a build too, which asks nothing.
    let (r, runs) = a.on(|e, dir| build(e, dir, &Pick::Here, false));
    r.unwrap();
    assert_eq!(runs, 0);
    assert!(a.s.read("BUILD.bazel").unwrap().contains("library/alloc"));
}

// The compiler reads and runs the toolchain, so a lock that has to ask it checks all of that first. One that does not has no need to.
#[test]
fn a_damaged_toolchain_is_asked_nothing() {
    use std::os::unix::fs::PermissionsExt;
    let a = Asks::new();
    let compiler = a.s.f.manager.dirs.toolchain("0.1.0").join("bin/rattle");
    let own = fs::read(&compiler).unwrap();
    fs::set_permissions(&compiler, fs::Permissions::from_mode(0o755)).unwrap();
    fs::write(&compiler, [own.as_slice(), b"# changed\n"].concat()).unwrap();
    a.s.write("src/part.rt", "use std::fs;\n");
    assert_eq!(a.lock(), 0);
    a.s.write("src/part.rt", "use alloc::vec::Vec;\n");
    let (r, runs) = a.on(|e, dir| lock(e, dir, &LockOptions::default()));
    want_code("a changed compiler", r, Code::Integrity, "bin/rattle no longer matches");
    assert_eq!(runs, 0);
    fs::write(&compiler, own).unwrap();
    a.lock();
    assert_eq!(a.given(), of(&["alloc"], &[]));
}

// A lock with nothing changed asks nothing. Whatever the answer rests on asks again, once.
#[test]
fn a_lock_keeps_the_compilers_answer_while_nothing_that_it_rests_on_changes() {
    let a = Asks::new();
    let tool = |version: &str, source: &str| rack_registrytest::Library::new("tool", version, &[], source.into(), &["0.1.0", "0.9.0"]);
    a.s.f.publish(&[tool("1.0.0", "// one\n"), tool("1.1.0", "// another\n")]);
    a.s.write("src/part.rt", "use alloc::vec::Vec;\n");
    let manifest = |change: &dyn Fn(&mut rack_schema::Manifest)| {
        let mut m = rack_project::read_manifest(&a.s.dir).unwrap();
        change(&mut m);
        a.s.write("rack.toml", &m.text());
    };
    let asks_once = |what: &str, given: Given| {
        assert!(a.lock() > 0, "{what}: the compiler is not asked");
        assert_eq!(a.given(), given, "{what}");
        let locked = (a.build_file(), fs::read(a.s.dir.join("rack.lock")).unwrap());
        assert_eq!(a.lock(), 0, "{what}: it is asked again");
        assert_eq!((a.build_file(), fs::read(a.s.dir.join("rack.lock")).unwrap()), locked, "{what}");
    };
    let alloc = of(&["alloc"], &[]);
    asks_once("the first lock", alloc);
    a.s.write("src/part.rt", "use alloc::vec::Vec;\nuse heap::X;\n");
    asks_once("a source", of(&["alloc", "heap"], &[]));
    a.s.write("src/part.rt", "use alloc::vec::Vec;\n");
    asks_once("the source as it was before", alloc);
    a.s.write("src/more.rt", "// more\n");
    asks_once("another file", alloc);
    manifest(&|m| drop(m.crate_env.insert("LEVEL".into(), "3".into())));
    asks_once("a variable for the compiler", alloc);
    manifest(&|m| m.crate_edition = Some("2024".into()));
    asks_once("the edition", alloc);
    manifest(&|m| drop(m.dependencies.insert("tool".into(), "1.0.0".into())));
    asks_once("a can", alloc);
    manifest(&|m| drop(m.dependencies.insert("tool".into(), "1.1.0".into())));
    asks_once("another version of it", alloc);
    // The project's own version is nothing to the compiler.
    manifest(&|m| m.version = "0.2.0".into());
    assert_eq!(a.lock(), 0);
    // A crate with code for another system keeps what it has, so what it has on record counts, also the answer that this lock writes there.
    a.s.write("src/sys.rs", "#[cfg(target_os = \"macos\")]\nmod mac;\n");
    a.s.write("src/part.rt", "use arena::Arena;\n");
    asks_once("code for another system", of(&["alloc", "arena"], &[]));
    fs::remove_file(a.s.dir.join("src/sys.rs")).unwrap();
    asks_once("no such code", of(&["arena"], &[]));
    manifest(&|m| drop(m.dependencies.remove("tool")));
    asks_once("no can", of(&["arena"], &[]));
    // The file of an older commit, which has less on record, is another question where what is there stays.
    let older = a.build_file();
    a.s.write("src/sys.rs", "#[cfg(target_os = \"macos\")]\nmod mac;\n");
    a.s.write("src/part.rt", "use arena::Arena;\nuse alloc::vec::Vec;\n");
    asks_once("code for another system again", of(&["alloc", "arena"], &[]));
    a.s.write("src/part.rt", "use arena::Arena;\n");
    asks_once("what is no longer named", of(&["alloc", "arena"], &[]));
    fs::write(a.s.dir.join("BUILD.bazel"), older).unwrap();
    asks_once("another record", of(&["arena"], &[]));
    fs::remove_file(a.s.dir.join("src/sys.rs")).unwrap();
    a.s.write("build.rt", "#!/bin/sh\ncp level.txt \"$OUT_DIR/made.txt\"\necho cargo::rerun-if-changed=level.txt\n");
    let with_script = Given { script: set(&["process"]), ..of(&["arena"], &[]) };
    for level in ["3\n", "4\n"] {
        a.s.write("level.txt", level);
        a.lock();
        a.on(|e, dir| build(e, dir, &Pick::Here, false)).0.unwrap();
        asks_once("what a build script left", with_script);
    }
    a.s.write("build.rt", "#!/bin/sh\n# Another.\necho cargo::rerun-if-changed=build.rt\n");
    asks_once("the build script", with_script);
    fs::remove_file(a.s.dir.join("build.rt")).unwrap();
    a.on(|e, dir| use_toolchain(e, dir, "0.9.0")).0.unwrap();
    asks_once("the toolchain", of(&["arena"], &[]));
}

// What the compiler has not said for good is asked for each time. With an answer at hand nothing of the toolchain runs, so a lock has no need of its compiler.
#[test]
fn an_answer_is_kept_only_when_it_is_whole_and_runs_nothing_then() {
    let a = Asks::new();
    a.s.write("src/part.rt", "use alloc::vec::Vec;\nbroken\n");
    for _ in 0..2 {
        assert!(a.lock() > 0);
        assert!(a.s.f.said().contains("app does not compile yet"), "{}", a.s.f.said());
    }
    a.s.write("src/part.rt", "use alloc::vec::Vec;\n");
    assert!(a.lock() > 0);
    let compiler = a.s.f.manager.dirs.toolchain("0.1.0").join("bin/rattle");
    use std::os::unix::fs::PermissionsExt;
    fs::set_permissions(&compiler, fs::Permissions::from_mode(0o755)).unwrap();
    fs::write(&compiler, "changed\n").unwrap();
    assert_eq!((a.lock(), a.given()), (0, of(&["alloc"], &[])));
    want_code("a build", a.on(|e, dir| build(e, dir, &Pick::Here, false)).0, Code::Integrity, "bin/rattle no longer matches");
}

// The crates below are compiled first, each with what its own BUILD.bazel gives it, and are read where they were made.
#[test]
fn the_interfaces_of_the_cans_below_are_made_first() {
    let a = Asks::new();
    let mut tool = rack_registrytest::Library::new("tool", "1.0.0", &[], "use heap::X;\n".into(), &["0.1.0"]);
    tool.given = vec!["heap"];
    let crc = rack_registrytest::Library::new("crc", "1.0.0", &[("tool", "1.0.0")], "use tool::one;\n".into(), &["0.1.0"]);
    a.s.f.publish(&[tool, crc]);
    let mut m = rack_project::read_manifest(&a.s.dir).unwrap();
    m.dependencies.insert("crc".into(), "1.0.0".into());
    a.s.write("rack.toml", &m.text());
    a.s.write("src/part.rt", "use crc::two;\nuse arena::Arena;\n");
    a.lock();
    assert_eq!(a.given(), of(&["arena"], &[]), "{}", a.s.f.said());
    let first = a.scripts.lock().unwrap()[0].clone();
    let at = |what: &str| first.find(what).unwrap_or_else(|| panic!("{what}: {first}"));
    assert!(at("'--crate-name' 'tool'") < at("'--crate-name' 'crc'") && first.contains("library/heap/heap.rti") && first.lines().filter(|l| l.contains("interface")).count() == 2, "{first}");
}

// The compiler is asked about each crate as a build compiles it: with the features, the edition and the variables of its rack.toml, each for that crate alone.
#[test]
fn the_compiler_is_asked_with_what_a_crate_is_compiled_with() {
    let a = Asks::new();
    let tool = rack_registrytest::Library::new("tool", "1.0.0", &[], "".into(), &["0.1.0"]);
    a.s.f.publish(&[tool, rack_registrytest::Library::new("crc", "1.0.0", &[("tool", "1.0.0")], "use tool::one;\n".into(), &["0.1.0"])]);
    let mut m = rack_project::read_manifest(&a.s.dir).unwrap();
    m.dependencies.insert("crc".into(), "1.0.0".into());
    m.crate_features = ["fast".to_string()].into();
    m.crate_edition = Some("2021".into());
    m.crate_env = [("WORD".to_string(), "a b".to_string())].into();
    a.s.write("rack.toml", &m.text());
    a.s.write("src/part.rt", "use arena::Arena;\n");
    a.lock();
    let scripts = a.scripts.lock().unwrap().join("\n");
    let of = |name: &str| scripts.lines().filter(|l| l.contains(&format!("'--crate-name' '{name}'"))).map(String::from).collect::<Vec<_>>();
    assert!(!of("app").is_empty() && of("app").iter().all(|l| l.contains("'--feature' 'app/fast' '--edition' 'app/2021' '--env' 'app/WORD=a b'")), "{scripts}");
    assert!(!of("crc").is_empty() && of("crc").iter().all(|l| !l.contains("--feature") && !l.contains("--edition") && !l.contains("--env")), "{scripts}");
}

// A crate can be locked while it is being written. It keeps what it had, with what was asked for so far, and is told of.
#[test]
fn a_crate_that_does_not_compile_yet_keeps_what_it_had() {
    let a = Asks::new();
    a.s.write("src/part.rt", "use alloc::vec::Vec;\n#[cfg(test)] use process::Command;\n");
    a.lock();
    a.s.write("src/part.rt", "use heap::X;\nbroken\n");
    a.lock();
    assert_eq!(a.given(), of(&["alloc", "heap"], &["process"]));
    let said = a.s.f.said();
    assert!(said.contains("app does not compile yet, so it keeps the libraries that it had") && said.contains("error: expected an item"), "{said}");
    a.s.write("src/part.rt", "use heap::X;\n");
    a.lock();
    assert_eq!(a.given(), of(&["heap"], &[]));
    // What a .rs file has for another system is not read here, so nothing goes.
    a.s.write("src/sys.rs", "#[cfg(target_os = \"macos\")]\nmod mac;\n");
    a.s.write("src/part.rt", "// heap\n");
    a.lock();
    assert_eq!(a.given(), of(&["heap"], &[]));
}

#[test]
fn a_library_that_the_toolchain_does_not_have_is_named() {
    let a = Asks::new();
    a.s.write("src/part.rt", "use bump::PerThread;\n");
    want_code("rack lock", a.on(|e, dir| lock(e, dir, &LockOptions::default())).0, Code::InvalidManifest, "app uses `bump` of Rattle's library, and toolchain 0.1.0 has none. Select a newer one with `rack toolchain use`");
}

// Proofs import by a library's full name, which rack reads itself: the steps that prove take too long to be asked.
#[test]
fn a_library_that_only_a_proof_imports_is_given_where_std_does_not_have_it() {
    let a = Asks::new();
    a.s.write("proofs/More.antt", "from Rattle.arena.specs use block\nfrom Rattle.alloc.specs.Vec use swap_remove\n");
    a.s.write("proofs/ForTests.antt", "use Rattle.process.specs as theirs\n");
    a.lock();
    assert_eq!(a.given(), of(&["arena"], &["process"]));
}

// The script's own libraries are asked for apart. What it writes is there once it has run, and the build then asks again by itself: once, for as
// long as nothing changes. A lock after it writes the answer down.
#[test]
fn a_build_asks_again_once_the_build_script_has_written() {
    let a = Asks::new();
    a.s.write("build.rt", "#!/bin/sh\n# needs nothing of the compiler but this:\n: <<'E'\nuse alloc::vec::Vec;\nE\nprintf '%s arena::Arena;\\n' use > \"$OUT_DIR/made.rt\"\necho cargo::rerun-if-changed=build.rt\n");
    a.s.write("src/part.rt", "// needs what its script writes\n");
    a.lock();
    let script = Given { script: set(&["alloc", "process"]), ..Given::default() };
    assert_eq!(a.given(), script);
    assert!(a.s.f.said().contains("app can be read in full only once a build script has run: the next build asks the compiler again"), "{}", a.s.f.said());

    let built = || {
        let (r, runs) = a.on(|e, dir| build(e, dir, &Pick::Here, false));
        r.unwrap();
        (runs > 0, a.s.f.said().contains("what the build scripts wrote changes which of Rattle's libraries app needs"))
    };
    assert_eq!(built(), (true, true), "{}", a.s.f.said());
    assert!(a.s.read("BUILD.bazel").unwrap().contains("        \"@rattle//library/std\",\n        \"@rattle//library/arena\",\n"));
    assert_eq!((built(), a.given()), ((false, true), script), "the answer is kept, and nothing is written in the project");
    a.lock();
    assert_eq!(a.given(), Given { own: set(&["arena"]), ..script });
    assert!(!built().1);
}

// A program of src/bin has no file of its own: its package's has it on record.
#[test]
fn each_program_of_a_package_is_asked_for_by_itself() {
    let a = Asks::new();
    a.s.write("src/bin/helper.rt", "use heap::X;\n#[cfg(test)] use arena::Arena;\nfn main() {}\n");
    a.lock();
    assert_eq!((a.given(), Given::of_program(&a.build_file(), "helper")), (of(&[], &[]), of(&["heap"], &["arena"])));
    a.on(|e, dir| build(e, dir, &Pick::Here, false)).0.unwrap();
    assert!(a.s.read(".rack/members/helper/BUILD.bazel").unwrap().contains("library/heap"));
}

// Every build script has `process`, so it is no news of a crate, least of all of one that has no script.
#[test]
fn a_refused_can_is_told_what_its_record_lacks_and_nothing_else() {
    let said = |given: Given| crate::asking::another_on_record(&[("wire".to_string(), given)].into()).message;
    let script = |names: &[&str]| set(names).and(Given::every_scripts());
    assert!(said(Given { script: script(&[]), ..of(&["alloc"], &["arena"]) }).contains(": wire needs `alloc`, `arena` for its tests. Run `rack lock`"));
    assert!(said(Given { script: script(&["heap"]), ..of(&[], &[]) }).contains(": wire needs `heap` for its build script. Run `rack lock`"));
    assert!(said(Given { script: script(&[]), ..of(&[], &[]) }).contains(": wire needs none beside std. Run `rack lock`"));
}
