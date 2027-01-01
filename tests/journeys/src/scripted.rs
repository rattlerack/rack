//! A sandbox that plays a script in place of Bazel.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;

use rack_bazel::{Confine, RunResult, Sink, Spec};
use rack_failure::{Code, Error, Result};
use rack_transport::{Cancel, Running};

/// What a build does, by the name a journey gives it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Build {
    #[default]
    Passes,
    /// A proof does not check.
    Refuted,
    /// It cannot start a thread, for rack's limit, and a proof step fails of that.
    Crowded,
    /// The kernel ends a proof step for want of memory.
    Starved,
    /// A proof step fails of a full scratch.
    Filled,
    /// A proof step ends with this status, and no answer.
    Ended(i32),
    /// It cannot start a thread at first, and passes all the same.
    Squeezed,
    /// It passes, and one of its tests takes long.
    Slow,
    /// It passes, and the first of its tests fails.
    Fails,
    /// It goes on when it is cancelled.
    Stubborn,
    /// rack itself fails in the middle of it.
    Panics,
}

/// The build events that Bazel leaves.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Left {
    #[default]
    Whole,
    /// It was ended in the middle of a line.
    Cut,
    /// It was ended before it wrote any.
    Nothing,
}

/// The sandbox: what builds do, and how long each line of Bazel's takes.
#[derive(Debug, Clone, Copy, Default)]
pub struct Scripted {
    pub build: Build,
    pub events: Left,
    pub line: Duration,
}

impl Scripted {
    /// The script that the variables RACK_WORLD_BUILD, RACK_WORLD_EVENTS and RACK_WORLD_LINE_MS name.
    pub fn from_env() -> Scripted {
        let build = match std::env::var("RACK_WORLD_BUILD").as_deref() {
            Err(_) => Build::Passes,
            Ok("refuted") => Build::Refuted,
            Ok("crowded") => Build::Crowded,
            Ok("starved") => Build::Starved,
            Ok("filled") => Build::Filled,
            Ok("squeezed") => Build::Squeezed,
            Ok("slow") => Build::Slow,
            Ok("fails") => Build::Fails,
            Ok("terminated") => Build::Ended(143),
            Ok("killed") => Build::Ended(137),
            Ok("crashed") => Build::Ended(139),
            Ok("stubborn") => Build::Stubborn,
            Ok("panics") => Build::Panics,
            Ok(other) => panic!("no build is {other:?}"),
        };
        let ms = std::env::var("RACK_WORLD_LINE_MS").map_or(1, |v| v.parse().expect("milliseconds"));
        let events = match std::env::var("RACK_WORLD_EVENTS").as_deref() {
            Err(_) => Left::Whole,
            Ok("cut") => Left::Cut,
            Ok("nothing") => Left::Nothing,
            Ok(other) => panic!("no build events are {other:?}"),
        };
        Scripted { build, events, line: Duration::from_millis(ms) }
    }
}

fn say(to: &Option<Sink>, text: &str) {
    if let Some(s) = to {
        s.lock().unwrap().write_all(text.as_bytes()).unwrap();
    }
}

/// A build under way, as the terminal's signals reach it.
#[derive(Default)]
struct Playing(AtomicBool);

impl Running for Playing {
    fn interrupt(&self) -> bool {
        false
    }

    fn freeze(&self, frozen: bool) {
        self.0.store(frozen, Ordering::SeqCst);
        // A real sandbox is processes of its own, which do not stop with rack: that they are told to is
        // for the journey to see.
        if let Ok(world) = std::env::var("RACK_WORLD") {
            let mut told = fs::OpenOptions::new().create(true).append(true).open(Path::new(&world).join("told")).unwrap();
            std::io::Write::write_all(&mut told, if frozen { b"stop\n" } else { b"go on\n" }).unwrap();
        }
    }
}

/// Bazel's lines for a build of one hundred actions, some of the compiler's among them.
fn lines(target: &str) -> Vec<String> {
    let mut out = vec!["Loading: 1 packages loaded".to_string(), "Analyzing: target (9 packages loaded, 6 targets configured)".into(), "INFO: Analyzed target (138 packages loaded, 5841 targets configured).".into()];
    for n in 1..=100 {
        let what = match n {
            ..30 => "Running the object step of @rattle//library/core:core".to_string(),
            30..60 => "Taking the theorem of @rattle//library/core:core".into(),
            _ => format!("Checking the theorem of {target}"),
        };
        out.push(format!("[{n} / 100] {what}; {}s processwrapper-sandbox ... (2 actions, 1 running)", n / 10));
        if n == 50 {
            out.push("warning: unused variable `x`".into());
        }
    }
    out
}

const REFUTED: &str = "ERROR: /scratch/workspace/BUILD.bazel:9:15: Checking the theorem of //:app failed: (Exit 1): rattle failed\n\nerror: `clamp` has goals that its tactic doesn't prove\n  --> src/main.rt:19:1\n   |\n19 | pub fn clamp(n: u32) -> u32\n   | ^\n    goal returns, line 21 : ⟦result ≤ 9⟧ where result = args.n\n      -- at `known.args.n` = `10`\n\nfound 1 error\nTarget //:app failed to build\n";

/// The module graph of a staged project, as Bazel chooses it from the staged registry: of each can,
/// the largest version anything asks for.
fn graph(input: &Path) -> String {
    type Deps = BTreeMap<String, String>;
    let deps = |file: &Path| -> Deps {
        let text = fs::read_to_string(file).unwrap_or_else(|e| panic!("{}: {e}", file.display()));
        let value = |line: &str, name: &str| line.split_once(&format!("{name} = \"")).and_then(|(_, rest)| rest.split('"').next()).map(str::to_string);
        text.lines().filter(|l| l.starts_with("bazel_dep(")).map(|l| (value(l, "name").unwrap(), value(l, "version").unwrap())).collect()
    };
    let member = |module: &str| input.join(".rack/members").join(module.trim_start_matches("can.")).join("MODULE.bazel");
    let file = |module: &str, version: &str| if member(module).exists() { member(module) } else { input.join(".rack/registry/modules").join(module).join(version).join("MODULE.bazel") };
    let root = deps(&input.join("MODULE.bazel"));
    let mut chosen: Deps = root.clone();
    loop {
        let mut next = chosen.clone();
        for (module, version) in chosen.iter().filter(|(m, _)| m.starts_with("can.")) {
            for (m, v) in deps(&file(module, version)) {
                let at = next.entry(m).or_insert_with(|| v.clone());
                if rack_schema_newer(&v, at) {
                    *at = v;
                }
            }
        }
        if next == chosen {
            break;
        }
        chosen = next;
    }
    let key = |module: &str| if module == "rattle" || member(module).exists() { format!("{module}@_") } else { format!("{module}@{}", chosen[module]) };
    let mut seen = BTreeSet::new();
    fn node(module: &str, key: &dyn Fn(&str) -> String, below: &dyn Fn(&str) -> Vec<String>, seen: &mut BTreeSet<String>) -> serde_json::Value {
        if !seen.insert(module.to_string()) {
            return serde_json::json!({ "key": key(module), "name": module, "unexpanded": true });
        }
        let children: Vec<_> = below(module).iter().map(|m| node(m, key, below, seen)).collect();
        serde_json::json!({ "key": key(module), "name": module, "dependencies": children })
    }
    let below = |module: &str| if module == "rattle" { vec![] } else { deps(&file(module, &chosen[module])).into_keys().collect() };
    let children: Vec<_> = root.keys().map(|m| node(m, &key, &below, &mut seen)).collect();
    serde_json::json!({ "key": "<root>", "name": "", "dependencies": children }).to_string()
}

fn rack_schema_newer(a: &str, b: &str) -> bool {
    let parts = |v: &str| v.split('.').map(|p| p.parse::<u64>().unwrap()).collect::<Vec<_>>();
    parts(a) > parts(b)
}

/// The file of a world with the limits of each command that ran in the sandbox, each a line.
pub const LIMITS: &str = "limits";

/// What a scratch in memory held when the build ran out of that: 5.4 GiB.
const SCRATCH_HELD: i64 = 5_798_205_850;

impl Scripted {
    /// What the sandbox's cgroup counts, of a command that ends with this status.
    fn ended(&self, spec: &Spec, exit_code: i32) -> RunResult {
        let (pids_denied, oom_kills) = match self.build {
            Build::Crowded | Build::Squeezed => (3, 0),
            Build::Starved => (0, 1),
            _ => (0, 0),
        };
        let least_room = (self.build == Build::Filled).then_some(0);
        RunResult { exit_code, pids_denied, oom_kills, least_room, scratch_held: (oom_kills > 0 && spec.limits.scratch_bytes.is_some()).then_some(SCRATCH_HELD), ..RunResult::default() }
    }

    /// Plays a build's lines, and says whether it was cancelled.
    fn play(&self, cancel: &Cancel, spec: &Spec, target: &str) -> bool {
        let playing = Arc::new(Playing::default());
        let _known = cancel.runs(playing.clone());
        for (n, line) in lines(target).iter().enumerate() {
            if n == 80 && self.build == Build::Panics {
                panic!("a defect in rack");
            }
            std::thread::sleep(self.line);
            while playing.0.load(Ordering::SeqCst) {
                std::thread::sleep(Duration::from_millis(5));
            }
            if cancel.is_cancelled() && self.build != Build::Stubborn {
                return true;
            }
            say(&spec.stderr, &format!("{line}\n"));
            // The first of the tests takes long, where that is told.
            if n == 60 && self.build == Build::Slow && let Some(told) = &spec.told {
                (told.to)(TESTS[0]);
            }
        }
        while cancel.is_cancelled() {
            std::thread::sleep(Duration::from_millis(5));
        }
        false
    }
}

/// The folder of the module that Bazel made this path for: a member of a workspace is one of its own, and a project alone is
/// the root.
fn own_of(path: &str) -> &str {
    path.split_once("/external/").and_then(|(_, rest)| rest.split('/').next()).unwrap_or("_main")
}

/// The script that Rattle's rules write for a trial of a quick check, by the path of the target that makes it: it names the
/// proof files of the module, which are staged in `input`.
fn trial(input: &Path, path: &str) -> Option<String> {
    let name = path.rsplit('/').next()?.trim_end_matches(".runfiles").strip_suffix(".dev")?;
    let name = name.strip_suffix(".tests").unwrap_or(name);
    let (staged, own) = match own_of(path) {
        "_main" => (input.to_path_buf(), String::new()),
        own => (input.join(".rack/members").join(own.trim_start_matches("can.").trim_end_matches('+')), format!("../{own}/")),
    };
    let named = |option: &str, tree: &str| {
        let mut files: Vec<String> = fs::read_dir(staged.join(tree)).into_iter().flatten().map(|e| e.unwrap().file_name().into_string().unwrap()).collect();
        files.sort();
        files.iter().map(|f| format!(" '{option}' '{f}={own}{tree}/{f}'")).collect::<String>()
    };
    Some(format!("#!/bin/bash\n./../rattle+/rattle theorem '--trial' '--crate-name' '{name}' '--logic-hashes' 'h'{}{} '{own}src/{name}.rt'\n", named("--spec", "specs"), named("--antt", "proofs")))
}

/// What the trial that `spec` runs says when it passes, as every one does: the crate's name is its script's.
fn passes(spec: &Spec) -> String {
    let script = fs::read_to_string(spec.input.as_ref().unwrap().join(&spec.command[4])).unwrap();
    let name = script.split_once("'--crate-name' '").and_then(|(_, rest)| rest.split('\'').next()).expect("a trial names its crate");
    let given = spec.command.iter().position(|w| w == "--only").map(|i| format!(", given --only {}", spec.command[i + 1])).unwrap_or_default();
    format!("{name} passes its trial{given}. Only a build checks the rest, and gives a verdict.\n")
}

impl Confine for Scripted {
    fn run(&self, cancel: &Cancel, spec: &Spec) -> Result<RunResult> {
        // The real sandbox refuses the same folders.
        spec.folders()?;
        // Which limits a command asked for is for the journey to see.
        if let Ok(world) = std::env::var("RACK_WORLD") {
            let mut limits = fs::OpenOptions::new().create(true).append(true).open(Path::new(&world).join(LIMITS)).unwrap();
            std::io::Write::write_all(&mut limits, format!("{:?}\n", spec.limits).as_bytes()).unwrap();
        }
        // The trial of a quick check, which passes.
        if spec.command[0] == "bash" {
            // rack check's own build has passed by now, so a script of one that fails is this trial's.
            say(&spec.stdout, &passes(spec));
            return Ok(self.ended(spec, match self.build {
                Build::Crowded | Build::Starved | Build::Filled => 4,
                Build::Ended(status) => status,
                _ => 0,
            }));
        }
        let has = |word: &str| spec.command.iter().any(|w| w == word);
        if has("mod") {
            say(&spec.stdout, &graph(spec.input.as_ref().unwrap()));
            return Ok(RunResult::default());
        }
        if !has("build") && !has("test") {
            return Err(Error::new(Code::Internal, format!("no script for {:?}", spec.command)));
        }
        let target = spec.command.last().unwrap();
        if self.play(cancel, spec, target) {
            return Ok(RunResult { cancelled: true, exit_code: 137, ..RunResult::default() });
        }
        // What rack check reads is built whole: it is the trial that fails.
        let prepares = !spec.trees.is_empty();
        let status = match self.build {
            Build::Ended(status) if !prepares => status,
            _ => 1,
        };
        let refuted = self.build == Build::Refuted || !prepares && matches!(self.build, Build::Crowded | Build::Starved | Build::Filled | Build::Ended(_));
        if status != 1 {
            say(&spec.stderr, "ERROR: /scratch/workspace/BUILD.bazel:9:15: Checking the theorem of //:app failed: (a signal): bash failed\nTarget //:app failed to build\n");
        } else if refuted {
            say(&spec.stderr, REFUTED);
        }
        let out = spec.export_dir.as_ref().unwrap();
        let write = |rel: String, body: String| {
            let path = out.join(rel);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, body).unwrap();
        };
        let fails = self.build == Build::Fails && has("test");
        let tested = if fails { "FAILED" } else { "PASSED" };
        let mut events = String::new();
        for t in spec.command.iter().skip_while(|w| *w != "--").skip(1) {
            if has("test") && t.ends_with("_test") {
                events.push_str(&format!("{{\"id\":{{\"testSummary\":{{\"label\":\"{t}\"}}}},\"testSummary\":{{\"overallStatus\":\"{tested}\"}}}}\n"));
            }
            if refuted {
                events.push_str(&format!("{{\"id\":{{}},\"action\":{{\"success\":false,\"exitCode\":1,\"label\":\"{t}\",\"type\":\"RattleTheorem\",\"failureDetail\":{{\"spawn\":{{\"code\":\"NON_ZERO_EXIT\",\"spawnExitCode\":{status}}}}}}}}}\n"));
            }
        }
        events.push_str("{\"id\":{},\"finished\":{}}\n");
        if self.events == Left::Cut && !prepares {
            events.truncate(events.len() - 9);
        }
        // The name of the tests to run, which Bazel is told of by the script that it runs them under.
        let named = spec.command.iter().any(|w| w.starts_with("--run_under=")).then(|| fs::read_to_string(spec.input.as_ref().unwrap().join(".rack/tests/name")).ok()).flatten();
        for log in spec.logs.iter().filter(|log| self.events != Left::Nothing || prepares || *log != rack_bazel::EVENTS_LOG) {
            let text = match &named {
                _ if log == rack_bazel::EVENTS_LOG => events.clone(),
                Some(_) if log.ends_with(".test-list") => TESTS.iter().enumerate().map(|(i, t)| format!("{i} {t} \n")).collect(),
                Some(name) => TESTS.iter().filter(|t| t.contains(name.as_str())).map(|t| format!("ok      {t}\n")).collect(),
                None if fails => format!("got 4\nFAILED  {}: panicked\nok      {}\n", TESTS[0], TESTS[1]),
                None => TESTS.iter().map(|t| format!("ok      {t}\n")).collect(),
            };
            write(format!("logs/{log}"), text);
        }
        if !refuted {
            // The compiler leaves an empty theorem for the tests of a crate that has none.
            for r in &spec.results {
                write(format!("results/{r}"), if r.ends_with(".tests.theorem") { String::new() } else { trial(spec.input.as_ref().unwrap(), r).unwrap_or_else(|| PROGRAM.into()) });
            }
            // What a quick check reads: a trial's script, and no link into the toolchain.
            for t in &spec.trees {
                let script = t.path.rsplit('/').next().unwrap().strip_suffix(".runfiles").unwrap();
                write(format!("trees/{}/{}/{script}", t.path, own_of(&t.path)), trial(spec.input.as_ref().unwrap(), &t.path).expect("a trial's target"));
                write(format!("links/{}.json", t.path), "{}".into());
            }
        }
        Ok(if prepares { RunResult { exit_code: i32::from(refuted), ..RunResult::default() } } else { self.ended(spec, if fails { 3 } else { i32::from(refuted) }) })
    }
}

/// The tests of a project whose tests are run by name.
const TESTS: [&str; 2] = ["app::adds", "app::clamps"];

/// The program every build makes: it runs until it is interrupted, and then ends as it likes. It ends with the journey that
/// started it too. Told `perl`, it becomes that.
const PROGRAM: &str = "#!/bin/sh\n[ \"$1\" = once ] && { echo \"hello $2\"; exit 0; }\n[ \"$1\" = perl ] && exec \"$@\"\ntrap 'echo interrupted; exit 7' INT\necho ready\nwhile kill -0 $PPID 2> /dev/null; do sleep 0.05; done\n";
