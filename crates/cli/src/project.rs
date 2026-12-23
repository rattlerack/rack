//! The commands that make a project or work on the project in the current folder.

use rack_failure::{Code, Error, Result};
use rack_publish::{Compared, Difference};
use rack_sdk::{Installed, Manager};
use rack_workflow::{CanList, CanRef, Env, LockOptions};

use crate::json::J;
use crate::{CACHE_USAGE, Context, INIT_USAGE, Invocation, CAN_USAGE, PROJECT_USAGE, split_command};

/// The commands that work on the project in the current folder: the arguments each takes,
/// whether --offline is allowed, and its flags.
fn project_spec(name: &str) -> Option<(usize, bool, &'static [&'static str])> {
    Some(match name {
        "add" | "remove" | "update" => (1, false, &[]),
        "lock" => (0, false, &["--regenerate"]),
        "deps" => (0, true, &[]),
        "fetch" => (0, false, &[]),
        "build" | "test" | "verify" | "run" | "check" => (0, true, &[]),
        _ => return None,
    })
}

pub(crate) fn is_project_command(name: &str) -> bool {
    project_spec(name).is_some()
}

/// The CPUs this process may run on.
fn cpus() -> i32 {
    // SAFETY: a zeroed cpu_set_t is a valid empty set for sched_getaffinity to fill.
    unsafe {
        let mut set: libc::cpu_set_t = std::mem::zeroed();
        if libc::sched_getaffinity(0, std::mem::size_of::<libc::cpu_set_t>(), &mut set) == 0 {
            return libc::CPU_COUNT(&set).max(1);
        }
    }
    1
}

/// What the project commands run with on this host.
pub(crate) fn workflow_env<'a>(ctx: &'a Context, m: &'a Manager) -> Env<'a> {
    Env {
        manager: m,
        sandbox: ctx.sandbox,
        jobs: cpus().min(rack_bazel::BUILD_LIMITS.cpus),
        memory_mb: 12 << 10,
        limits: rack_bazel::BUILD_LIMITS,
        run_limits: rack_bazel::RUN_LIMITS,
        progress: Some(ctx.stderr.clone()),
        lock_wait: m.lock_wait,
        cancel: ctx.cancel,
    }
}

pub(crate) fn stale_note(stale: bool) -> &'static str {
    if stale { "; rack.lock is stale: run `rack lock`" } else { "" }
}

fn refs_json(ps: &[CanRef]) -> J {
    J::Arr(ps.iter().map(|p| J::obj([("name", J::str(&p.name)), ("version", J::str(&p.version)), ("sha256", J::str(&p.sha256))])).collect())
}

/// Verifies an installed SDK for a new project: the one --sdk names, or the default.
fn select_sdk(m: &Manager, given: Option<&String>) -> Result<Installed> {
    let id = match given.filter(|g| !g.is_empty()) {
        Some(id) => id.clone(),
        None => m.default_sdk()?.ok_or_else(|| {
            Error::new(Code::SdkMissing, "no SDK is given and none is the default: pass --sdk ID, or run `rack sdk install ID` and `rack sdk default ID`")
        })?,
    };
    rack_schema::check_version_string(&id).map_err(|e| Error::wrap(Code::InvalidArgument, e, format!("--sdk {} is not an SDK id", rack_publish::go_quote(&id))))?;
    m.use_sdk(&id)
}

pub(crate) fn init_command(ctx: &Context, inv: &Invocation) -> i32 {
    let cl = match split_command(&inv.words[1..], &["--kind", "--sdk"], &[]) {
        Ok(cl) => cl,
        Err(e) => return ctx.fail(inv.json, &e, INIT_USAGE),
    };
    let kind = cl.values.get("--kind").cloned().unwrap_or_default();
    let err = if inv.offline {
        Some(Error::new(Code::InvalidArgument, "--offline is not allowed with init"))
    } else if cl.args.len() != 1 {
        Some(Error::new(Code::InvalidArgument, format!("init takes one name, got {}", cl.args.len())))
    } else if kind.is_empty() {
        Some(Error::new(Code::InvalidArgument, "init needs --kind bin or --kind lib"))
    } else {
        None
    };
    if let Some(e) = err {
        return ctx.fail(inv.json, &e, INIT_USAGE);
    }
    let m = match ctx.manager(inv.json) {
        Ok(m) => m,
        Err(e) => return ctx.fail(inv.json, &e, ""),
    };
    let installed = match select_sdk(&m, cl.values.get("--sdk")) {
        Ok(i) => i,
        Err(e) => return ctx.fail(inv.json, &e, INIT_USAGE),
    };
    let name = &cl.args[0];
    let result = installed.names().and_then(|names| match names.clash(name, true) {
        Some(why) => Err(Error::new(Code::InvalidArgument, format!("{name:?} is not a valid project name: it {why} {}", installed.id)).with("name", name)),
        None => ctx.cwd().and_then(|cwd| rack_project::init(&cwd, name, &kind, &installed.manifest)),
    });
    let released = installed.release();
    let res = match (result, released) {
        (Ok(res), Ok(())) => res,
        (Err(e), _) => return ctx.fail(inv.json, &e, INIT_USAGE),
        (_, Err(e)) => return ctx.fail(inv.json, &e, ""),
    };
    let path = res.path.to_string_lossy().into_owned();
    ctx.succeed(
        inv.json,
        J::obj([("path", J::str(&path)), ("name", J::str(&res.name)), ("sdk", J::str(&res.sdk))]),
        &format!("made {kind} project {} at {path} for SDK {}\n", res.name, res.sdk),
    )
}

pub(crate) fn project_command(ctx: &Context, inv: &Invocation) -> i32 {
    let name = inv.words[0].as_str();
    let (nargs, offline_ok, flags) = project_spec(name).expect("a project command");
    let cl = match split_command(&inv.words[1..], &[], flags) {
        Ok(cl) => cl,
        Err(e) => return ctx.fail(inv.json, &e, PROJECT_USAGE),
    };
    // rack check takes a function's name, or none.
    let nargs = if name == "check" { cl.args.len().min(1) } else { nargs };
    let err = if cl.args.len() != nargs {
        Some(Error::new(Code::InvalidArgument, format!("{name} takes {nargs} argument(s), got {}", cl.args.len())))
    } else if inv.offline && !offline_ok {
        Some(Error::new(Code::InvalidArgument, format!("--offline is not allowed with {name}")))
    } else if name == "run" && inv.json {
        Some(Error::new(Code::InvalidArgument, "run takes no --json: the program owns stdout"))
    } else {
        None
    };
    if let Some(e) = err {
        return ctx.fail(inv.json, &e, PROJECT_USAGE);
    }
    let m = match ctx.manager(inv.json) {
        Ok(m) => m,
        Err(e) => return ctx.fail(inv.json, &e, ""),
    };
    let e = workflow_env(ctx, &m);
    let dir = match ctx.cwd() {
        Ok(d) => d,
        Err(err) => return ctx.fail(inv.json, &err, ""),
    };
    let outcome: Result<(J, String)> = match name {
        "add" => rack_workflow::add(&e, &dir, &cl.args[0]).map(|r| {
            let text = format!("rack.toml requires {}@{} or later{}\n", r.name, r.minimum, stale_note(r.lock_stale));
            (J::obj([("name", J::str(&r.name)), ("minimum", J::str(&r.minimum)), ("lockStale", J::Bool(r.lock_stale))]), text)
        }),
        "remove" => rack_workflow::remove(&e, &dir, &cl.args[0]).map(|r| {
            let text = if r.removed { format!("removed {} from rack.toml{}\n", r.name, stale_note(r.lock_stale)) } else { format!("{} is not a dependency of rack.toml\n", r.name) };
            (J::obj([("name", J::str(&r.name)), ("removed", J::Bool(r.removed)), ("lockStale", J::Bool(r.lock_stale))]), text)
        }),
        "update" | "lock" => {
            let opts = LockOptions { regenerate: cl.set.contains("--regenerate"), update: (name == "update").then(|| cl.args[0].clone()) };
            rack_workflow::lock(&e, &dir, &opts).map(|r| {
                let mut text = format!("locked {} can(s) from catalog {} for SDK {} (rack.lock sha256 {})\n", r.cans.len(), r.catalog_sequence, r.sdk, r.lock_sha256);
                for p in &r.cans {
                    text.push_str(&format!("  {}@{}  {}\n", p.name, p.version, p.sha256));
                }
                let j = J::obj([("sdk", J::str(&r.sdk)), ("catalogSequence", J::Int(r.catalog_sequence)), ("cans", refs_json(&r.cans)), ("lockSha256", J::str(&r.lock_sha256))]);
                (j, text)
            })
        }
        "deps" => rack_workflow::deps(&e, &dir).map(|r| {
            let mut text = format!("SDK {}\n", r.sdk);
            if r.cans.is_empty() {
                text.push_str("no can\n");
            }
            for p in &r.cans {
                text.push_str(&format!("{:<10} {}@{}  {}\n", p.label, p.name, p.version, p.sha256));
                for (d, v) in &p.dependencies {
                    text.push_str(&format!("             requires {d}@{v}\n"));
                }
            }
            let cans = J::Arr(
                r.cans
                    .iter()
                    .map(|p| {
                        J::obj([
                            ("name", J::str(&p.name)),
                            ("version", J::str(&p.version)),
                            ("sha256", J::str(&p.sha256)),
                            ("label", J::str(&p.label)),
                            ("dependencies", J::map(&p.dependencies)),
                        ])
                    })
                    .collect(),
            );
            (J::obj([("sdk", J::str(&r.sdk)), ("cans", cans)]), text)
        }),
        "fetch" => rack_workflow::fetch(&e, &dir).map(|r| {
            let text = format!("prepared SDK {} and {} can(s) for offline use\n", r.sdk, r.cans.len());
            (J::obj([("sdk", J::str(&r.sdk)), ("cans", refs_json(&r.cans)), ("prepared", J::Bool(r.prepared))]), text)
        }),
        "build" => rack_workflow::build(&e, &dir, inv.offline).map(|r| {
            let path = r.artifact_path.to_string_lossy().into_owned();
            let text = format!("built {} with every proof checked: {path}\n", r.target);
            (J::obj([("target", J::str(&r.target)), ("artifactPath", J::str(&path)), ("sdk", J::str(&r.sdk)), ("proofsChecked", J::Bool(r.proofs_checked))]), text)
        }),
        "check" => rack_workflow::check(&e, &dir, inv.offline, cl.args.first().map(String::as_str)).map(|r| {
            let what = match &r.only {
                Some(name) => format!("the functions of {} whose names start with {name}", r.target),
                None => format!("{} and its tests", r.target),
            };
            let text = format!("no open goals in {what}. This is a quick check, not a build: `rack build` checks every proof\n");
            (J::obj([("target", J::str(&r.target)), ("only", J::opt(&r.only)), ("sdk", J::str(&r.sdk)), ("openGoals", J::Int(0)), ("proofsChecked", J::Bool(false))]), text)
        }),
        "test" => rack_workflow::test(&e, &dir, inv.offline)
            .map(|r| {
                let text = match r.tests.len() {
                    1 => format!("{} passed, with every proof checked: 1 test\n", r.target),
                    n => format!("{} passed, with every proof checked: {n} tests\n", r.target),
                };
                (J::obj([("target", J::str(&r.target)), ("passed", J::Bool(r.passed)), ("tests", J::strs(&r.tests))]), text)
            }),
        "verify" => rack_workflow::verify(&e, &dir, inv.offline).map(|r| {
            let path = r.trust_report_path.to_string_lossy().into_owned();
            let text = format!("every proof checked from scratch with SDK {}; trust report: {path}\n", r.sdk);
            (J::obj([("sdk", J::str(&r.sdk)), ("lockSha256", J::str(&r.lock_sha256)), ("proofsChecked", J::Bool(r.proofs_checked)), ("trustReportPath", J::str(&path))]), text)
        }),
        _ => {
            return match rack_workflow::run(&e, &dir, inv.offline, &inv.passthrough, ctx.stdout.clone(), ctx.stderr.clone()) {
                Err(err) => ctx.fail(false, &err, PROJECT_USAGE),
                Ok(status) => {
                    if status != 0 {
                        ctx.err(&format!("rack: the program exited with status {status}\n"));
                    }
                    status
                }
            };
        }
    };
    match outcome {
        Ok((j, text)) => ctx.succeed(inv.json, j, &text),
        Err(err) => ctx.fail(inv.json, &err, PROJECT_USAGE),
    }
}

pub(crate) fn cache_command(ctx: &Context, inv: &Invocation) -> i32 {
    let checked = split_command(&inv.words[1..], &[], &[]).and_then(|cl| {
        if cl.args.len() != 1 || cl.args[0] != "prune" {
            return Err(Error::new(Code::InvalidArgument, "cache takes one subcommand, prune"));
        }
        if inv.offline {
            return Err(Error::new(Code::InvalidArgument, "--offline is not allowed with cache prune"));
        }
        Ok(())
    });
    if let Err(e) = checked {
        return ctx.fail(inv.json, &e, CACHE_USAGE);
    }
    let m = match ctx.manager(inv.json) {
        Ok(m) => m,
        Err(e) => return ctx.fail(inv.json, &e, ""),
    };
    match rack_workflow::cache_prune(&workflow_env(ctx, &m)) {
        Ok(r) => ctx.succeed(
            inv.json,
            J::obj([("removedBytes", J::Int(r.removed_bytes as i64)), ("retainedBytes", J::Int(r.retained_bytes as i64))]),
            &format!("removed {} bytes; the cache keeps {}\n", r.removed_bytes, r.retained_bytes),
        ),
        Err(e) => ctx.fail(inv.json, &e, ""),
    }
}

pub(crate) fn can_command(ctx: &Context, inv: &Invocation) -> i32 {
    if inv.words.get(1).is_some_and(|w| w == "list") {
        return can_list_command(ctx, inv);
    }
    let checked = split_command(&inv.words[1..], &["--out"], &[]).and_then(|cl| {
        if cl.args.len() != 1 || cl.args[0] != "prepare" {
            return Err(Error::new(Code::InvalidArgument, "can takes one subcommand, list or prepare"));
        }
        let out = cl.values.get("--out").cloned().unwrap_or_default();
        if out.is_empty() {
            return Err(Error::new(Code::InvalidArgument, "can prepare needs --out DIR"));
        }
        if inv.offline {
            return Err(Error::new(Code::InvalidArgument, "--offline is not allowed with can prepare"));
        }
        Ok(out)
    });
    let out = match checked {
        Ok(out) => out,
        Err(e) => return ctx.fail(inv.json, &e, CAN_USAGE),
    };
    let m = match ctx.manager(inv.json) {
        Ok(m) => m,
        Err(e) => return ctx.fail(inv.json, &e, ""),
    };
    let dir = match ctx.cwd() {
        Ok(d) => d,
        Err(e) => return ctx.fail(inv.json, &e, ""),
    };
    match rack_workflow::can_prepare(&workflow_env(ctx, &m), &dir, std::path::Path::new(&out)) {
        Ok(r) => {
            let (archive, manifest) = (r.archive_path.to_string_lossy().into_owned(), r.manifest_path.to_string_lossy().into_owned());
            ctx.succeed(
                inv.json,
                J::obj([("archivePath", J::str(&archive)), ("manifestPath", J::str(&manifest)), ("sha256", J::str(&r.sha256))]),
                &format!(
                    "prepared {archive} (sha256 {}) and {manifest}: submit {} and source/ through the registry's pull request; the archive is not committed\n",
                    r.sha256,
                    rack_publish::SUBMISSION_FILE
                ),
            )
        }
        Err(e) => ctx.fail(inv.json, &e, CAN_USAGE),
    }
}

fn can_list_command(ctx: &Context, inv: &Invocation) -> i32 {
    let checked = split_command(&inv.words[1..], &[], &[]).and_then(|cl| {
        if cl.args.len() != 1 {
            return Err(Error::new(Code::InvalidArgument, "can list takes no argument"));
        }
        if inv.offline {
            return Err(Error::new(Code::InvalidArgument, "--offline is not allowed with can list"));
        }
        Ok(())
    });
    if let Err(e) = checked {
        return ctx.fail(inv.json, &e, CAN_USAGE);
    }
    let list = match ctx.cwd().and_then(|dir| rack_workflow::can_list(&dir)) {
        Ok(l) => l,
        Err(e) => return ctx.fail(inv.json, &e, CAN_USAGE),
    };
    let (repository, commit, differences) = match &list.compared {
        Compared::NoRepository => (false, J::Null, &[][..]),
        Compared::NoCommit => (true, J::Null, &[][..]),
        Compared::Commit { commit, differences } => (true, J::str(commit), differences.as_slice()),
    };
    let result = J::obj([
        ("name", J::str(&list.name)),
        ("version", J::str(&list.version)),
        ("files", J::Arr(list.tree.files.iter().map(|f| J::obj([("path", J::str(&f.path)), ("sizeBytes", J::Int(f.data.len() as i64))])).collect())),
        ("leftOut", J::strs(&list.left_out)),
        ("noticeOutside", list.notice_outside.as_ref().map_or(J::Null, |p| J::str(p.to_string_lossy()))),
        ("repository", J::Bool(repository)),
        ("commit", commit),
        ("notAsCommitted", J::Arr(differences.iter().map(|d| J::obj([("path", J::str(&d.path)), ("state", J::str(d.state.name()))])).collect())),
    ]);
    ctx.succeed(inv.json, result, &can_list_text(&list, differences))
}

fn can_list_text(list: &CanList, differences: &[Difference]) -> String {
    let mut b = format!("{}@{} holds:\n", list.name, list.version);
    for f in &list.tree.files {
        b.push_str(&format!("  {}\n", f.path));
    }
    if !list.left_out.is_empty() {
        b.push_str("not in the can:\n");
        for p in &list.left_out {
            b.push_str(&format!("  {p}\n"));
        }
    }
    if let Some(notice) = &list.notice_outside {
        b.push_str(&format!("{}\n", rack_publish::notice_remark(notice)));
    }
    match &list.compared {
        Compared::NoRepository => b.push_str("The project is in no git repository: rack can prepare packs the files as they are here.\n"),
        Compared::NoCommit => b.push_str("The repository has no commit yet: rack can prepare refuses the can until its files are committed.\n"),
        Compared::Commit { .. } if differences.is_empty() => {}
        Compared::Commit { .. } => {
            b.push_str("rack can prepare refuses the can until these are as committed:\n");
            for d in differences {
                b.push_str(&format!("  {} {}\n", d.path, d.state.text()));
            }
        }
    }
    b
}
