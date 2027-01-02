//! The registry maintainer's commands.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use rack_failure::{Code, Error, Result};
use rack_publish::{Followed, Index, Listed, Next, State, Step};
use rack_schema::names::ToolchainNames;
use rack_schema::{LedgerEvent, PlatformFile, Review, ReviewPolicy, Seen, SeenCan, ToolchainManifest, ToolchainRecord, Status, Time};
use rack_toolchain::{Installed, Manager};
use rack_transport::Cancel;

use crate::json::J;
use crate::project::registry_env;
use crate::Context;
use crate::speak::{Answer, Session};

/// Installed toolchains' toolchain.json and the names each takes, each verified and held against removal until released.
struct ToolchainSource<'a> {
    m: &'a Manager,
    cancel: &'a Cancel,
    held: Mutex<Vec<Installed>>,
}

impl ToolchainSource<'_> {
    fn get(&self, id: &str) -> Result<(ToolchainManifest, ToolchainNames)> {
        let mut held = self.held.lock().expect("the held toolchains");
        if let Some(h) = held.iter().find(|h| h.id == id) {
            return Ok((h.manifest.clone(), h.names()?));
        }
        let installed = self.m.use_toolchain(self.cancel, id)?;
        let found = (installed.manifest.clone(), installed.names()?);
        held.push(installed);
        Ok(found)
    }

    fn release(self) {
        for h in self.held.into_inner().expect("the held toolchains") {
            let _ = h.release();
        }
    }
}

/// The flags a line gives: each path among them read against the current folder, and the rest as given.
#[derive(Default)]
struct Opts {
    texts: BTreeMap<&'static str, String>,
    paths: BTreeMap<&'static str, PathBuf>,
}

impl Opts {
    fn text(&self, flag: &str) -> String {
        self.texts.get(flag).cloned().unwrap_or_default()
    }

    /// A path the command needs.
    fn path(&self, flag: &str) -> &Path {
        self.paths.get(flag).expect("a needed path is given")
    }

    /// The bytes of the file that a flag names.
    fn read(&self, flag: &str) -> Result<Vec<u8>> {
        std::fs::read(self.path(flag)).map_err(|e| Error::wrap(Code::InvalidArgument, e, format!("cannot read {}", self.shown(flag))))
    }

    /// The flag with its path, for a message.
    fn shown(&self, flag: &str) -> String {
        format!("--{flag} {}", self.path(flag).display())
    }
}

pub(crate) fn registry_command(s: &Session, sub: &str) -> Result<Answer> {
    let mut opts = Opts::default();
    for f in s.line.command.flags {
        match s.line.one(f.name) {
            Some(v) if f.is_path() => {
                opts.paths.insert(f.name, s.path(f.name, v)?);
            }
            Some(v) => {
                opts.texts.insert(f.name, v.to_string());
            }
            // Nothing is asked: these commands sign, publish and revoke.
            None if f.needed => return Err(s.missing(f.name, vec![])),
            None => {}
        }
    }
    run_registry(s, sub, &opts)
}

/// What following the index would do, one object for each step.
fn plan(s: &State, index: &Index) -> Result<Answer> {
    let (mut steps, mut lines) = (Vec::new(), Vec::new());
    for step in s.ledger.plan(index)? {
        steps.push(match &step {
            Step::SetOwner { name, owner } => {
                lines.push(format!("give {name} the owner {owner}"));
                J::obj([("step", J::str("owner")), ("name", J::str(name)), ("owner", J::str(owner))])
            }
            Step::SetState { name, version, state } => {
                lines.push(format!("make {name}@{version} {state}"));
                J::obj([("step", J::str("state")), ("name", J::str(name)), ("version", J::str(version)), ("state", J::str(state.as_str()))])
            }
            Step::Publish { release, owner } => {
                let (name, version) = (&release.name, &release.version);
                let v = index.version(name, version)?.1;
                lines.push(format!("publish {name}@{version} from {} at {}", v.repository, v.commit));
                J::obj([
                    ("step", J::str("publish")),
                    ("name", J::str(name)),
                    ("version", J::str(version)),
                    ("owner", J::str(owner)),
                    ("repository", J::str(&v.repository)),
                    ("folder", J::str(&v.folder)),
                    ("commit", J::str(&v.commit)),
                    ("sha256", J::str(&v.sha256)),
                    ("recipe", J::opt(&v.recipe)),
                    ("packages", J::strs(&v.packages)),
                ])
            }
        });
    }
    if lines.is_empty() {
        lines.push("nothing to do: the registry has what the index says".to_string());
    }
    Ok(Answer::shows(J::sorted(vec![("steps".into(), J::Arr(steps))]), lines.join("\n") + "\n"))
}

/// The cans whose newest version a recipe packages, and which new version of each is to be brought.
fn news(index: &Index, seen: Option<Seen>) -> Result<Answer> {
    let cans = rack_publish::followed(index)?;
    let of = |c: &Followed| {
        let v = c.newest;
        vec![("name".to_string(), J::str(c.name)), ("version".into(), J::str(&v.version)), ("repository".into(), J::str(&v.repository)), ("folder".into(), J::str(&v.folder))]
    };
    let (mut out, mut lines) = (Vec::new(), Vec::new());
    match seen {
        None => {
            for c in cans.iter().filter(|c| !c.stopped()) {
                lines.push(format!("look at {} for a version newer than {}@{}", c.newest.repository, c.name, c.newest.version));
                out.push(J::sorted(of(c)));
            }
            if lines.is_empty() {
                lines.push("no can to look at: none has a recipe for its newest version, but those that say bot = false".into());
            }
        }
        Some(seen) => {
            for (c, seen) in cans.iter().zip(rack_publish::match_seen(&cans, &seen)?) {
                let n = c.news(seen.unwrap_or(&SeenCan::default()))?;
                let answer = match n.next {
                    Next::Bring { .. } => "bring",
                    Next::Current => "current",
                    Next::Asked { .. } => "asked",
                    Next::Unclear { .. } => "unclear",
                    Next::Stopped => "stopped",
                    Next::Untagged { .. } => "untagged",
                    Next::Moved { .. } => "moved",
                    Next::Unlisted | Next::ByAuthor => unreachable!("a followed can has a recipe"),
                };
                let mut members = of(c);
                members.extend([("answer".into(), J::str(answer)), ("why".into(), J::str(&n.why))]);
                if let Some(b) = n.brought {
                    let digest = b.recipe.digest();
                    let recipe = String::from_utf8(b.recipe.manifest).expect("a rack.toml is UTF-8");
                    let script = b.recipe.script.map(|script| String::from_utf8(script).map_err(|_| rack_failure::Error::new(rack_failure::Code::Policy, format!("the build script of the recipe of {}@{} is not UTF-8 text", c.name, c.newest.version)))).transpose()?;
                    members.push(("next".into(), J::obj([("version", J::str(&b.version)), ("commit", J::str(&b.commit)), ("tag", J::str(&b.tag)), ("recipe", J::str(recipe)), ("script", J::opt(&script)), ("recipeSha256", J::str(digest))])));
                }
                lines.push(n.why);
                out.push(J::sorted(members));
            }
            if lines.is_empty() {
                lines.push("no can has a recipe for its newest version".into());
            }
        }
    }
    Ok(Answer::shows(J::sorted(vec![("cans".into(), J::Arr(out))]), lines.join("\n") + "\n"))
}

fn promoted_json(promoted: &[(String, String)]) -> J {
    J::Arr(promoted.iter().map(|(platform, toolchain)| J::obj([("platform", J::str(platform)), ("toolchain", J::str(toolchain))])).collect())
}

fn promoted_lines(promoted: &[(String, String)]) -> Vec<String> {
    promoted.iter().map(|(platform, toolchain)| format!("toolchain {toolchain} is promoted for {platform}")).collect()
}

/// Writes the payload of the next promotion list.
fn promote(s: &State, opts: &Opts, first: bool, now: Time) -> Result<Answer> {
    let (toolchain, platform, rack, reason) = (opts.text("toolchain"), opts.text("platform"), opts.text("rack"), opts.text("take-back"));
    let wrong = |why: &str| Err(Error::new(Code::InvalidArgument, why));
    let change = match (first, platform.is_empty(), rack.is_empty(), reason.is_empty()) {
        (true, true, false, true) => rack_publish::PromotionChange::First { last: &toolchain, rack: &rack },
        (true, ..) => return wrong("--first goes with --toolchain, the last one of the list, and --rack, the oldest rack that can use them, and with nothing else"),
        (false, true, ..) => return wrong("--platform is missing: a toolchain is promoted for each platform by itself"),
        (false, _, false, true) => rack_publish::PromotionChange::Promote { toolchain: &toolchain, platform: &platform, rack: &rack },
        (false, _, true, false) => rack_publish::PromotionChange::TakeBack { toolchain: &toolchain, platform: &platform, reason: &reason },
        (false, _, same, _) => return wrong(if same { "give --rack, the oldest rack that can use the toolchain, or --take-back and why" } else { "--rack and --take-back exclude each other" }),
    };
    let out = opts.path("out");
    let made = rack_publish::make_promotions(s, &change, now, out)?;
    let result = J::obj([("number", J::Int(made.number)), ("payloadPath", J::str(shown(out))), ("sha256", J::str(rack_project::sha256(&made.payload))), ("promoted", promoted_json(&made.promoted))]);
    let a = Answer::did(result, format!("wrote the payload of promotion list {}", made.number)).made(vec![shown(out)]);
    Ok(promoted_lines(&made.promoted).into_iter().fold(a, Answer::more).more("sign it offline"))
}

/// The result of a command that adds a ledger event.
fn event_of(e: &LedgerEvent) -> Answer {
    let path = format!("{}/{}/{:06}.json", rack_publish::STATE_DIR, rack_publish::LEDGER_DIR, e.index);
    let kind = e.change.kind();
    let result = J::obj([("event", J::Int(e.index)), ("change", J::str(kind)), ("path", J::str(&path))]);
    Answer::did(result, format!("recorded ledger event {} ({kind})", e.index)).made(vec![path]).more("review and commit it")
}

fn status_for(sub: &str) -> Status {
    match sub {
        "yank-toolchain" => Status::Yanked,
        "revoke-toolchain" => Status::Revoked,
        _ => Status::Active,
    }
}

fn shown(p: &Path) -> String {
    p.to_string_lossy().into_owned()
}

fn run_registry(session: &Session, sub: &str, opts: &Opts) -> Result<Answer> {
    let now = Time::now();
    let opt = |k: &str| opts.text(k);
    match sub {
        "init" => {
            let key: [u8; 32] = rack_schema::base64::decode_canonical(&opt("public-key"))
                .and_then(|k| k.try_into().ok())
                .ok_or_else(|| Error::new(Code::InvalidArgument, "--public-key must be the standard base64 of a 32-byte Ed25519 public key"))?;
            let review = ReviewPolicy::of(&opt("review"))
                .ok_or_else(|| Error::new(Code::InvalidArgument, format!("--review must be required or optional, not {}", rack_publish::go_quote(&opt("review")))))?;
            let c = rack_schema::RegistryConfig { registry_id: opt("registry-id"), origin: opt("origin"), public_key: key, release_registry: opt("release-registry"), review };
            let repo = opts.path("repo");
            rack_publish::check_review_policy(&c, || Ok(session.manager()?.root.clone()))?;
            rack_publish::init_state(repo, &c)?;
            let path = shown(&repo.join(rack_publish::STATE_DIR).join(rack_publish::CONFIG_FILE));
            return Ok(Answer::did(J::sorted(vec![("path".into(), J::str(&path))]), "started the registry's catalog state").made(vec![path]).more("review and commit it"));
        }
        "news" => {
            let index = Index::read(opts.path("index"))?;
            let read = |data: Vec<u8>| Seen::parse(&data).map_err(|e| Error::wrap(Code::InvalidArgument, e, format!("{} is not what was seen of the cans", opts.shown("seen"))));
            let seen = if opts.paths.contains_key("seen") { Some(read(opts.read("seen")?)?) } else { None };
            return news(&index, seen);
        }
        "sign" => return sign(session, opts, now),
        "reference" => return reference(session.ctx, opts),
        "proved" => return proved(session.ctx, opts),
        _ => {}
    }
    let mut s = State::open(opts.path("repo"))?;
    rack_publish::check_review_policy(&s.config, || Ok(session.manager()?.root.clone()))?;
    let reason = opt("reason");
    let event = match sub {
        "yank-toolchain" | "unyank-toolchain" | "revoke-toolchain" if !opt("platform").is_empty() => {
            rack_publish::set_platform_file(&mut s, &opt("id"), &opt("platform"), status_for(sub), &reason, now)?
        }
        "yank-toolchain" | "unyank-toolchain" | "revoke-toolchain" => rack_publish::set_toolchain(&mut s, &opt("id"), status_for(sub), &reason, now)?,
        "plan" => return plan(&s, &Index::read(opts.path("index"))?),
        "update" => {
            let events = rack_publish::follow(&mut s, &Index::read(opts.path("index"))?, now)?;
            let paths: Vec<String> = events.iter().map(|e| format!("{}/{}/{:06}.json", rack_publish::STATE_DIR, rack_publish::LEDGER_DIR, e.index)).collect();
            let each = events.iter().zip(&paths).map(|(e, path)| J::obj([("event", J::Int(e.index)), ("change", J::str(e.change.kind())), ("path", J::str(path))])).collect();
            let res = J::sorted(vec![("events".into(), J::Arr(each))]);
            return Ok(match events.len() {
                0 => Answer::did(res, "recorded nothing: the registry has every yank, revocation and owner of the index"),
                n => Answer::did(res, format!("recorded {n} ledger event{}", if n == 1 { "" } else { "s" })).made(paths).more("review and commit them"),
            });
        }
        "promote" => return promote(&s, opts, session.line.on("first"), now),
        "check-promotions" => {
            let promoted = rack_publish::promoted_now(&s)?;
            let n = s.promotions.len();
            let did = if n == 0 { "the registry has no promotion list yet".to_string() } else { format!("racks take the {n} signed promotion list{}, one after another", if n == 1 { "" } else { "s" }) };
            return Ok(promoted_lines(&promoted).into_iter().fold(Answer::did(J::obj([("number", J::Int(n as i64)), ("promoted", promoted_json(&promoted))]), did), Answer::more));
        }
        "snapshot" => {
            let seq = opt("sequence").parse::<i64>().ok().filter(|n| *n >= 1).ok_or_else(|| {
                Error::new(Code::InvalidArgument, format!("--sequence must be a positive integer, not {}", rack_publish::go_quote(&opt("sequence"))))
            })?;
            let out = opts.path("out");
            let made = rack_publish::make_snapshot(&s, seq, now, out)?;
            let [sha, platforms, cans] = [&made.payload, &made.platforms, &made.cans].map(|data| rack_project::sha256(data));
            let paths = [rack_publish::PAYLOAD_FILE, rack_publish::PLATFORMS_FILE, rack_publish::CANS_FILE].map(|file| shown(&out.join(file)));
            let res = J::sorted(vec![
                ("sequence".into(), J::Int(seq)),
                ("payloadPath".into(), J::str(&paths[0])),
                ("sha256".into(), J::str(&sha)),
                ("platformsPath".into(), J::str(&paths[1])),
                ("platformsSha256".into(), J::str(&platforms)),
                ("cansPath".into(), J::str(&paths[2])),
                ("cansSha256".into(), J::str(&cans)),
            ]);
            let a = Answer::did(res, format!("wrote snapshot {seq}'s payload, its platform list and its list of cans")).made(paths.to_vec());
            return Ok(a.more(format!("payload sha256 {sha}")).more(format!("platform list sha256 {platforms}")).more(format!("list of cans sha256 {cans}")).more("sign all three offline"));
        }
        _ => {
            let m = session.manager()?;
            let toolchains = ToolchainSource { m, cancel: session.ctx.cancel, held: Mutex::new(vec![]) };
            let result = maintainer(session.ctx, sub, &mut s, m, &toolchains, opts, now);
            toolchains.release();
            match result? {
                Done::Event(e) => *e,
                Done::Answer(a) => return Ok(*a),
            }
        }
    };
    Ok(event_of(&event))
}

enum Done {
    Event(Box<LedgerEvent>),
    Answer(Box<Answer>),
}

fn maintainer(ctx: &Context, sub: &str, s: &mut State, m: &Manager, toolchains: &ToolchainSource, opts: &Opts, now: Time) -> Result<Done> {
    let opt = |k: &str| opts.text(k);
    let get = |id: &str| toolchains.get(id);
    let (name, version) = (opt("name"), opt("version"));
    let listed = |index| Listed { index, name: &name, version: &version, clone: opts.path("source") };
    let scratch = scratch(ctx);
    let uploads = |policy: &rack_transport::Policy| rack_publish::Uploads { policy: policy.clone(), scratch: scratch.clone(), cancel: ctx.cancel };
    match sub {
        "validate" => {
            let index = Index::read(opts.path("index"))?;
            let c = rack_publish::review(s, listed(&index), "", &get, &uploads(&m.archive_policy), now)?;
            let res = J::sorted(vec![
                ("name".into(), J::str(&c.record.name)),
                ("version".into(), J::str(&c.record.version)),
                ("change".into(), J::str(c.kind())),
                ("toolchain".into(), J::str(&c.toolchain.id)),
                ("sourceCommit".into(), J::str(&c.record.source_commit)),
                ("archiveSha256".into(), J::str(&c.record.archive.sha256)),
                // Whether its check needs a computer with more memory than others'.
                ("large".into(), J::Bool(c.can.manifest.large)),
                // What the can would have of its author's files and cannot hold.
                ("notHeld".into(), crate::project::not_held(&c.not_held)),
            ]);
            let did = format!("{}@{} passes review at commit {}", c.record.name, c.record.version, c.record.source_commit);
            let told = Answer::did(res, did).more(format!("archive sha256 {}", c.record.archive.sha256));
            let told = c.not_held.iter().fold(told, |a, n| a.more(format!("not in the can: {}", n.told())));
            Ok(Done::Answer(Box::new(told.more("build it with `rack registry build`"))))
        }
        "build" => {
            let index = Index::read(opts.path("index"))?;
            let c = rack_publish::review(s, listed(&index), &opt("toolchain"), &get, &uploads(&m.archive_policy), now)?;
            toolchains.get(&c.toolchain.id)?;
            let held = toolchains.held.lock().expect("the held toolchains");
            let inst = held.iter().find(|h| h.id == c.toolchain.id).expect("the toolchain just held");
            let env = rack_workflow::Env { downloads: opts.paths.get("downloads").map(PathBuf::as_path), ..registry_env(ctx, m)? };
            let shared = opts.paths.get("shared").map(|dir| rack_workflow::registry_shared(&env, inst, dir)).transpose()?;
            let results = opts.paths.get("results").map(PathBuf::as_path);
            results.map(rack_publish::prepare_out).transpose()?;
            let prove = |req: &rack_publish::CheckRequest| rack_workflow::registry_prove(&env, inst, shared.as_deref(), results, req);
            let out = opts.path("out");
            let rec = rack_publish::build(s, &c, &prove, &m.cache(), ctx.cancel, &m.archive_policy, out, now)?;
            let report = rec.proof_report_sha256_by_toolchain.get(&c.toolchain.id).cloned().unwrap_or_default();
            let res = J::sorted(vec![
                ("name".into(), J::str(&rec.name)),
                ("version".into(), J::str(&rec.version)),
                ("toolchain".into(), J::str(&c.toolchain.id)),
                ("change".into(), J::str(c.kind())),
                ("archiveSha256".into(), J::str(&rec.archive.sha256)),
                ("proofReportSha256".into(), J::str(&report)),
                ("out".into(), J::str(shown(out))),
            ]);
            let did = format!("built {}@{} with toolchain {}, every proof checked", rec.name, rec.version, c.toolchain.id);
            Ok(Done::Answer(Box::new(Answer::did(res, did).made(vec![shown(out)]).more(format!("run its tests with `rack registry test --build {}`", out.display())))))
        }
        "test" => {
            let index = Index::read(opts.path("index"))?;
            let dir = opts.path("build");
            let built = rack_publish::read_built(dir)?.record;
            let (name, version, id) = (&built.name, &built.version, &built.supported_toolchains[0]);
            let c = rack_publish::review(s, Listed { index: &index, name, version, clone: opts.path("source") }, id, &get, &uploads(&m.archive_policy), now)?;
            toolchains.get(id)?;
            let held = toolchains.held.lock().expect("the held toolchains");
            let inst = held.iter().find(|h| h.id == *id).expect("the toolchain just held");
            let env = rack_workflow::Env { downloads: opts.paths.get("downloads").map(PathBuf::as_path), ..registry_env(ctx, m)? };
            let shared = opts.paths.get("shared").map(|dir| rack_workflow::registry_shared(&env, inst, dir)).transpose()?;
            let results = opts.paths.get("results").map(PathBuf::as_path);
            let run = |req: &rack_publish::CheckRequest| rack_workflow::registry_test(&env, inst, shared.as_deref(), results, req);
            let rec = rack_publish::test(s, &c, dir, &run, &m.cache(), ctx.cancel, &m.archive_policy, now)?;
            let res = J::sorted(vec![
                ("name".into(), J::str(name)),
                ("version".into(), J::str(version)),
                ("toolchain".into(), J::str(id)),
                ("proofReportSha256".into(), J::str(&rec.proof_report_sha256_by_toolchain[id])),
                ("out".into(), J::str(shown(dir))),
            ]);
            let did = format!("tested {name}@{version} with toolchain {id}, every test passing");
            let next = format!("publish its archive, its proof report and, where there are any, its proof results as {name} {version}, then run `rack registry publish --build {}`", dir.display());
            Ok(Done::Answer(Box::new(Answer::did(res, did).made(vec![shown(dir)]).more(next))))
        }
        "publish" => {
            let data = opts.read("review")?;
            let reviewed = Review::parse(&data).map_err(|e| Error::wrap(Code::InvalidArgument, e, format!("{} is not a valid review", opts.shown("review"))))?;
            let index = Index::read(opts.path("index"))?;
            Ok(Done::Event(Box::new(rack_publish::publish(s, &index, opts.path("source"), opts.path("build"), &reviewed, &get, &uploads(&m.archive_policy), now)?)))
        }
        "prove" => {
            let id = opt("toolchain");
            get(&id)?;
            let held = toolchains.held.lock().expect("the held toolchains");
            let inst = held.iter().find(|h| h.id == id).expect("the toolchain just held");
            let env = rack_workflow::Env { downloads: opts.paths.get("downloads").map(PathBuf::as_path), ..registry_env(ctx, m)? };
            let shared = opts.paths.get("shared").map(|dir| rack_workflow::registry_shared(&env, inst, dir)).transpose()?;
            let prove = |req: &rack_publish::CheckRequest| rack_workflow::registry_prove(&env, inst, shared.as_deref(), None, req);
            let test = |req: &rack_publish::CheckRequest| rack_workflow::registry_test(&env, inst, shared.as_deref(), None, req);
            let (out, platform) = (opts.path("out"), m.host.platform());
            let proof = rack_publish::prove(s, (&name, &version), &platform, &inst.manifest, &inst.record.archive_sha256, (&prove, &test), &m.cache(), ctx.cancel, &m.archive_policy, out, now)?;
            let res = J::sorted(vec![
                ("name".into(), J::str(&name)),
                ("version".into(), J::str(&version)),
                ("toolchain".into(), J::str(&id)),
                ("platform".into(), J::str(&platform)),
                ("proofReportSha256".into(), J::str(&proof.report_sha256)),
                ("out".into(), J::str(shown(out))),
            ]);
            let next = format!("publish its proof report and, where there are any, its proof results as {name} {version}, then run `rack registry add-proof --build {}`", out.display());
            Ok(Done::Answer(Box::new(Answer::did(res, format!("checked {name}@{version} with toolchain {id} on {platform}, every proof and test passing")).made(vec![shown(out)]).more(next))))
        }
        "add-proof" => Ok(Done::Event(Box::new(rack_publish::add_proof(s, opts.path("build"), &uploads(&m.archive_policy), now)?))),
        "add-platform" => {
            let data = opts.read("record")?;
            let record = PlatformFile::parse(&data).map_err(|e| Error::wrap(Code::InvalidArgument, e, format!("{} is not a valid record of a toolchain's file", opts.shown("record"))))?;
            Ok(Done::Event(Box::new(rack_publish::add_platform_file(s, record, &uploads(&m.toolchain_policy), now)?)))
        }
        _ => {
            let data = opts.read("record")?;
            let record = ToolchainRecord::parse(&data).map_err(|e| Error::wrap(Code::InvalidArgument, e, format!("{} is not a valid toolchain record", opts.shown("record"))))?;
            Ok(Done::Event(Box::new(rack_publish::add_toolchain(s, record, &uploads(&m.recorded_policy), now)?)))
        }
    }
}

/// The review policy a payload is signed under: this rack's trust root's when the payload is of that
/// registry and the key is its own, and a required one for any other.
fn signing_policy(session: &Session, registry_id: &str, cans: &[rack_schema::CanRecord], key: &[u8; 32]) -> Result<ReviewPolicy> {
    if cans.iter().all(|r| r.reviewed) {
        return Ok(ReviewPolicy::Required);
    }
    let root = &session.manager()?.root;
    Ok(if root.registry_id == registry_id && &root.public_key == key { root.review } else { ReviewPolicy::Required })
}

/// The folder for what need not stay. An empty TMPDIR is as one that is not set.
fn scratch(ctx: &Context) -> PathBuf {
    (ctx.getenv)("TMPDIR").filter(|t| !t.is_empty()).map_or_else(|| PathBuf::from("/tmp"), PathBuf::from)
}

fn reference(ctx: &Context, opts: &Opts) -> Result<Answer> {
    let mut payload = rack_schema::Payload::parse(&opts.read("payload")?).map_err(|e| Error::wrap(Code::InvalidArgument, e, format!("{} is not a catalog's payload", opts.shown("payload"))))?;
    let out = opts.path("out");
    if opts.paths.contains_key("cans") {
        payload.join(&rack_schema::Cans::parse(&opts.read("cans")?).and_then(rack_schema::Cans::whole).map_err(|e| Error::wrap(Code::InvalidArgument, e, format!("{} is not the payload of a list of cans", opts.shown("cans"))))?);
    }
    let n = rack_workflow::registry_reference(&payload, opts.path("archives"), out, &scratch(ctx))?;
    let result = J::sorted(vec![("releases".into(), J::Int(n as i64)), ("out".into(), J::str(shown(out)))]);
    Ok(Answer::did(result, format!("drew the pages of {n} release{}", if n == 1 { "" } else { "s" })).made(vec![shown(out)]))
}

/// What is proved of a release. With a statement it is what the release's page says; without one, also what is left to write.
fn proved(ctx: &Context, opts: &Opts) -> Result<Answer> {
    let invalid = |flag: &str, what: &str, e| Error::wrap(Code::InvalidArgument, e, format!("{} is not {what}", opts.shown(flag)));
    let report = rack_schema::ProofReport::parse(&opts.read("report")?).map_err(|e| invalid("report", "a release's proof report", e))?;
    let read = |data: Vec<u8>| rack_schema::Statement::parse(&data).map_err(|e| invalid("statement", "a statement of what is proved", e));
    let statement = if opts.paths.contains_key("statement") { Some(read(opts.read("statement")?)?) } else { None };
    let d = rack_workflow::registry_proved(&opts.read("archive")?, &report, &scratch(ctx))?;
    if let Some(s) = &statement {
        d.check(s)?;
    }
    let contracts: Vec<_> = d.held.functions.iter().filter(|f| f.public && f.ensures).collect();
    let loops: Vec<_> = d.held.functions.iter().filter(|f| f.public && f.only_ends).collect();
    let place = |p: &rack_source::Place| J::obj([("file", J::str(&p.file)), ("line", J::Int(p.line as i64))]);
    let named = |n: &str, p: &rack_source::Place| J::obj([("name", J::str(n)), ("place", place(p))]);
    let written = |s: &rack_schema::Statement| {
        let points = s.proved.iter().map(|p| J::obj([("functions", J::strs(&p.functions)), ("says", J::str(&p.says))])).collect();
        let word = s.author.as_ref().map_or(J::Null, |a| J::obj([("agreed", J::str(&a.agreed)), ("link", J::opt(&a.link)), ("adds", J::opt(&a.adds))]));
        J::obj([("summary", J::str(&s.summary)), ("proved", J::Arr(points)), ("notProved", J::strs(&s.not_proved)), ("author", word)])
    };
    let result = J::obj([
        ("name", J::str(&d.name)),
        ("version", J::str(&d.version)),
        ("archive", J::str(&d.archive)),
        ("toolchain", J::str(&d.toolchain)),
        ("checked", J::str(&d.checked)),
        ("proved", J::strs(&d.proved)),
        ("notProved", J::strs(&d.not_proved)),
        ("relies", J::opt(&d.relies_on())),
        ("trusted", J::str(rack_publish::TRUSTED)),
        ("checkedBy", J::str(d.checked_by())),
        ("contracts", J::Arr(contracts.iter().map(|f| named(&f.name, &f.place)).collect())),
        ("loops", J::Arr(loops.iter().map(|f| named(&f.name, &f.place)).collect())),
        ("promises", J::Arr(d.held.promises.iter().map(|(n, p)| named(n, p)).collect())),
        ("unsettled", J::Arr(d.held.unsettled.iter().map(|u| J::obj([("place", place(&u.place)), ("why", J::str(&u.why))])).collect())),
        ("statement", statement.as_ref().map_or(J::Null, written)),
    ]);
    let mut text = format!("{} {}\n", d.name, d.version);
    let mut part = |title: &str, lines: Vec<String>| {
        if !lines.is_empty() {
            text.push_str(&format!("\n{title}\n"));
            lines.iter().for_each(|l| text.push_str(&format!("- {l}\n")));
        }
    };
    let says = |of: fn(&rack_schema::Statement) -> Vec<String>| statement.as_ref().map(of).unwrap_or_default();
    part("In short", says(|s| vec![s.summary.clone()]));
    part("Proved", [says(|s| s.proved.iter().map(|p| p.says.clone()).collect()), d.proved.clone()].concat());
    part("Not proved", [says(|s| s.not_proved.clone()), d.not_proved.clone()].concat());
    part("What this relies on", d.relies_on().into_iter().chain([rack_publish::TRUSTED.to_string(), d.checked_by()]).collect());
    part("What its author adds", says(|s| s.author.iter().filter_map(|a| a.adds.clone()).collect()));
    if statement.is_none() {
        let line = |n: &str, p: &rack_source::Place| format!("{n} ({}:{})", p.file, p.line);
        part("To put in words: these have a contract on their result", contracts.iter().map(|f| line(&f.name, &f.place)).collect());
        part("Left out: all that these say of their result is that a loop over it ends", loops.iter().map(|f| line(&f.name, &f.place)).collect());
        part("To read with them: these types keep a promise", d.held.promises.iter().map(|(n, p)| line(n, p)).collect());
        part("Not settled by the source, so that no statement can be shown", d.held.unsettled.iter().map(|u| line(&u.why, &u.place)).collect());
    }
    Ok(Answer::shows(result, text))
}

fn sign(session: &Session, opts: &Opts, now: Time) -> Result<Answer> {
    let payload = opts.read("payload")?;
    let key = rack_publish::read_signing_key(opts.path("key"))?;
    let previous = opts.paths.contains_key("previous").then(|| opts.read("previous")).transpose()?;
    let envelope = if opts.paths.contains_key("catalog") {
        let catalog = opts.read("catalog")?;
        if rack_schema::Promotions::is(&payload) {
            if !opts.paths.contains_key("platforms") {
                return Err(Error::new(Code::InvalidArgument, "a promotion list is signed with --platforms too, the signed platform list beside the catalog"));
            }
            rack_publish::sign_promotions(&payload, &key, (&catalog, &opts.read("platforms")?), previous.as_deref())?
        } else if opts.paths.contains_key("platforms") {
            let list = rack_schema::Cans::parse(&payload).and_then(rack_schema::Cans::whole).map_err(|e| Error::wrap(Code::InvalidArgument, e, "the list of cans is invalid"))?;
            let review = signing_policy(session, &list.registry_id, &list.cans, &key.verifying_key().to_bytes())?;
            rack_publish::sign_cans(&payload, &key, (&catalog, &opts.read("platforms")?), previous.as_deref(), review)?
        } else {
            rack_publish::sign_platforms(&payload, &key, &catalog, previous.as_deref())?
        }
    } else {
        let p = rack_schema::Payload::parse(&payload).map_err(|e| Error::wrap(Code::InvalidArgument, e, "the payload is invalid"))?;
        let review = signing_policy(session, &p.registry_id, &p.cans, &key.verifying_key().to_bytes())?;
        rack_publish::sign(&payload, &key, previous.as_deref(), review, now)?
    };
    let out = opts.path("out");
    rack_publish::write_new(out, &envelope).map_err(rack_publish::unwritable(out))?;
    let res = J::sorted(vec![("path".into(), J::str(shown(out))), ("sha256".into(), J::str(rack_project::sha256(&envelope)))]);
    Ok(Answer::did(res, format!("signed {}", opts.path("payload").display())).made(vec![shown(out)]))
}
