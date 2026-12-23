//! The commands that make a project or work on the project in the current folder.

use rack_failure::{Code, Error, Result};
use rack_publish::{Compared, Difference};
use rack_sdk::{Installed, Manager};
use rack_workflow::{Pick, CanList, CanRef, Env, LockOptions};

use crate::json::J;
use crate::{CACHE_USAGE, Context, INIT_USAGE, Invocation, CAN_USAGE, PROJECT_USAGE, split_command};

/// The commands that work on the project in the current folder: the arguments each takes,
/// whether --offline is allowed, and its flags.
/// How many arguments a project command takes, whether it may be offline, and its flags.
fn project_spec(name: &str) -> Option<(usize, bool, &'static [&'static str])> {
    Some(match name {
        "add" | "remove" | "update" => (1, false, &[]),
        "lock" => (0, false, &["--regenerate"]),
        "deps" => (0, true, &[]),
        "fetch" => (0, false, &[]),
        "build" | "test" | "verify" | "check" => (0, true, &["--all"]),
        "run" => (0, true, &[]),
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

/// A command's result: a project's own fields with the rest; or, in a workspace, a list of its
/// members, each by its name with its fields, whether one or many.
fn results<'a>(workspace: bool, each: impl Iterator<Item = (&'a String, Vec<(&'static str, J)>)>, rest: Vec<(&'static str, J)>) -> J {
    let mut out = Vec::new();
    if workspace {
        out.push(("members", J::Arr(each.map(|(name, fields)| J::obj([("name", J::str(name))].into_iter().chain(fields))).collect())));
    } else {
        out.extend(each.flat_map(|(_, fields)| fields));
    }
    out.extend(rest);
    J::obj(out)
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
    let name = &cl.args[0];
    let made = ctx.cwd().and_then(|cwd| {
        // Below a workspace, the project becomes its member, and has its SDK.
        let top = rack_project::workspace_above(&cwd)?;
        let has_members = |top: &std::path::Path| rack_project::Place { top: top.into(), listed: true, here: None }.read();
        let workspace = match &top {
            Some(top) if !rack_project::lists_none(top)? => Some(has_members(top)?),
            _ => None,
        };
        let mut sdk = cl.values.get("--sdk").cloned();
        if let Some(w) = &workspace {
            if let Some(m) = w.by_name(name) {
                return Err(Error::new(Code::InvalidArgument, format!("the workspace has a member named {name}, in {}", m.folder)).with("name", name));
            }
            if sdk.as_ref().is_some_and(|id| id != w.sdk()) {
                return Err(Error::new(Code::InvalidArgument, format!("--sdk is {}, and the workspace's members select SDK {}: they share one", sdk.unwrap_or_default(), w.sdk())));
            }
            sdk = Some(w.sdk().to_string());
        }
        let installed = select_sdk(&m, sdk.as_ref())?;
        let made = installed.names().and_then(|names| match names.clash(name, true) {
            Some(why) => Err(Error::new(Code::InvalidArgument, format!("{name:?} is not a valid project name: it {why} {}", installed.id)).with("name", name)),
            None => rack_project::init(&cwd, name, &kind, &installed.manifest),
        });
        installed.release()?;
        let made = made?;
        if let Some(top) = &top {
            rack_project::add_member(top, &made.path, m.lock_wait)?;
        }
        Ok((made, top))
    });
    let (res, top) = match made {
        Ok(made) => made,
        Err(e) => return ctx.fail(inv.json, &e, INIT_USAGE),
    };
    let path = res.path.to_string_lossy().into_owned();
    ctx.succeed(
        inv.json,
        J::obj([("path", J::str(&path)), ("name", J::str(&res.name)), ("sdk", J::str(&res.sdk))]),
        &format!("made {kind} project {} at {path} for SDK {}{}\n", res.name, res.sdk, if top.is_some() { ", a member of the workspace" } else { "" }),
    )
}

pub(crate) fn project_command(ctx: &Context, inv: &Invocation) -> i32 {
    let name = inv.words[0].as_str();
    let (nargs, offline_ok, flags) = project_spec(name).expect("a project command");
    let valued: &[&str] = if name == "run" || flags.contains(&"--all") { &["--member"] } else { &[] };
    let cl = match split_command(&inv.words[1..], valued, flags) {
        Ok(cl) => cl,
        Err(e) => return ctx.fail(inv.json, &e, PROJECT_USAGE),
    };
    let pick = match (cl.values.get("--member"), cl.set.contains("--all")) {
        (Some(_), true) => return ctx.fail(inv.json, &Error::new(Code::InvalidArgument, "--member and --all exclude each other"), PROJECT_USAGE),
        (Some(member), false) => Pick::Member(member.clone()),
        (None, true) => Pick::All,
        (None, false) => Pick::Here,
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
            for m in &r.members {
                text.push_str(&format!("member     {}@{}  {}\n", m.name, m.version, m.folder));
                for (d, v) in &m.dependencies {
                    text.push_str(&format!("             requires {d}@{v}\n"));
                }
            }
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
            let members = J::Arr(r.members.iter().map(|m| J::obj([("name", J::str(&m.name)), ("version", J::str(&m.version)), ("folder", J::str(&m.folder)), ("dependencies", J::map(&m.dependencies))])).collect());
            let mut j = vec![("sdk", J::str(&r.sdk)), ("cans", cans)];
            if !r.members.is_empty() {
                j.push(("members", members));
            }
            (J::obj(j), text)
        }),
        "fetch" => rack_workflow::fetch(&e, &dir).map(|r| {
            let text = format!("prepared SDK {} and {} can(s) for offline use\n", r.sdk, r.cans.len());
            (J::obj([("sdk", J::str(&r.sdk)), ("cans", refs_json(&r.cans)), ("prepared", J::Bool(r.prepared))]), text)
        }),
        "build" => rack_workflow::build(&e, &dir, &pick, inv.offline).map(|r| {
            let path = |b: &rack_workflow::Built| b.artifact_path.to_string_lossy().into_owned();
            let text = r.built.iter().map(|b| format!("built {} with every proof checked: {}\n", b.target, path(b))).collect();
            let of = |b: &rack_workflow::Built| vec![("target", J::str(&b.target)), ("artifactPath", J::str(path(b)))];
            (results(r.workspace, r.built.iter().map(|b| (&b.name, of(b))), vec![("sdk", J::str(&r.sdk)), ("proofsChecked", J::Bool(r.proofs_checked))]), text)
        }),
        "check" => rack_workflow::check(&e, &dir, &pick, inv.offline, cl.args.first().map(String::as_str)).map(|r| {
            let targets = r.checked.iter().map(|(_, target)| target.as_str()).collect::<Vec<_>>().join(", ");
            let what = match (&r.only, r.checked.len()) {
                (Some(name), _) => format!("the functions of {targets} whose names start with {name}"),
                (None, 1) => format!("{targets} and its tests"),
                (None, _) => format!("{targets} and their tests"),
            };
            let text = format!("no open goals in {what}. This is a quick check, not a build: `rack build` checks every proof\n");
            let rest = vec![("only", J::opt(&r.only)), ("sdk", J::str(&r.sdk)), ("openGoals", J::Int(0)), ("proofsChecked", J::Bool(false))];
            (results(r.workspace, r.checked.iter().map(|(name, target)| (name, vec![("target", J::str(target))])), rest), text)
        }),
        "test" => rack_workflow::test(&e, &dir, &pick, inv.offline).map(|r| {
            let text = r.tested.iter().map(|t| {
                let n = t.tests.len();
                format!("{} passed, with every proof checked: {n} test{}\n", t.target, if n == 1 { "" } else { "s" })
            });
            let of = |t: &rack_workflow::Tested| vec![("target", J::str(&t.target)), ("tests", J::strs(&t.tests))];
            (results(r.workspace, r.tested.iter().map(|t| (&t.name, of(t))), vec![("passed", J::Bool(r.passed))]), text.collect())
        }),
        "verify" => rack_workflow::verify(&e, &dir, &pick, inv.offline).map(|r| {
            let path = r.trust_report_path.to_string_lossy().into_owned();
            let whose = if r.workspace { format!(" of {}", r.verified.join(", ")) } else { String::new() };
            let text = format!("every proof{whose} checked from scratch with SDK {}; trust report: {path}\n", r.sdk);
            let rest = vec![("sdk", J::str(&r.sdk)), ("lockSha256", J::str(&r.lock_sha256)), ("proofsChecked", J::Bool(r.proofs_checked)), ("trustReportPath", J::str(&path))];
            (results(r.workspace, r.verified.iter().map(|name| (name, vec![])), rest), text)
        }),
        _ => {
            return match rack_workflow::run(&e, &dir, &pick, inv.offline, &inv.passthrough, ctx.stdout.clone(), ctx.stderr.clone()) {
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
