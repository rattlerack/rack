//! The registry maintainer's commands.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use rack_failure::{Code, Error, Result};
use rack_publish::{Index, Listed, State, Step};
use rack_schema::names::SdkNames;
use rack_schema::{LedgerEvent, Review, ReviewPolicy, SdkManifest, SdkRecord, Status, Time};
use rack_sdk::{Installed, Manager};

use crate::json::J;
use crate::project::workflow_env;
use crate::Context;
use crate::speak::{Answer, Session};

/// Installed SDKs' sdk.json and the names each takes, each verified and held against removal until released.
struct SdkSource<'a> {
    m: &'a Manager,
    held: Mutex<Vec<Installed>>,
}

impl SdkSource<'_> {
    fn get(&self, id: &str) -> Result<(SdkManifest, SdkNames)> {
        let mut held = self.held.lock().expect("the held SDKs");
        if let Some(h) = held.iter().find(|h| h.id == id) {
            return Ok((h.manifest.clone(), h.names()?));
        }
        let installed = self.m.use_sdk(id)?;
        let found = (installed.manifest.clone(), installed.names()?);
        held.push(installed);
        Ok(found)
    }

    fn release(self) {
        for h in self.held.into_inner().expect("the held SDKs") {
            let _ = h.release();
        }
    }
}

pub(crate) fn registry_command(s: &Session, sub: &str) -> Result<Answer> {
    let mut opts = BTreeMap::new();
    for f in s.line.command.flags {
        match s.line.one(f.name) {
            Some(v) => {
                opts.insert(f.name.to_string(), v.to_string());
            }
            // Nothing is asked: these commands sign, publish and revoke.
            None if f.needed => return Err(s.missing(f.name, vec![])),
            None => {}
        }
    }
    run_registry(s, sub, &opts)
}

/// GitHub ids, as `--agreed` and `--maintainers` give them.
fn ids(flag: &str, given: &str) -> Result<Vec<u64>> {
    let id = |s: &str| s.parse::<u64>().ok().filter(|n| *n > 0).ok_or_else(|| Error::new(Code::InvalidArgument, format!("--{flag} must be GitHub ids separated by commas, not {}", rack_publish::go_quote(given))));
    given.split(',').map(id).collect()
}

/// How a run about an entry stands, as `--entry` and `--build` give it.
fn run_of(flag: &str, given: &str) -> Result<rack_publish::Run> {
    rack_publish::Run::of(given).ok_or_else(|| Error::new(Code::InvalidArgument, format!("--{flag} must be none, going, passed or failed, not {}", rack_publish::go_quote(given))))
}

fn index_at(dir: &str) -> Result<Index> {
    Index::read(Path::new(dir))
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
                ])
            }
        });
    }
    if lines.is_empty() {
        lines.push("nothing to do: the registry has what the index says".to_string());
    }
    Ok(Answer::shows(J::sorted(vec![("steps".into(), J::Arr(steps))]), lines.join("\n") + "\n"))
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
        "yank-sdk" => Status::Yanked,
        "revoke-sdk" => Status::Revoked,
        _ => Status::Active,
    }
}

fn shown(p: &Path) -> String {
    p.to_string_lossy().into_owned()
}

fn run_registry(session: &Session, sub: &str, opts: &BTreeMap<String, String>) -> Result<Answer> {
    let now = Time::now();
    let opt = |k: &str| opts.get(k).cloned().unwrap_or_default();
    match sub {
        "init" => {
            let key: [u8; 32] = rack_schema::base64::decode_canonical(&opt("public-key"))
                .and_then(|k| k.try_into().ok())
                .ok_or_else(|| Error::new(Code::InvalidArgument, "--public-key must be the standard base64 of a 32-byte Ed25519 public key"))?;
            let review = ReviewPolicy::of(&opt("review"))
                .ok_or_else(|| Error::new(Code::InvalidArgument, format!("--review must be required or optional, not {}", rack_publish::go_quote(&opt("review")))))?;
            let c = rack_schema::RegistryConfig { registry_id: opt("registry-id"), origin: opt("origin"), public_key: key, release_registry: opt("release-registry"), review };
            let repo = PathBuf::from(opt("repo"));
            rack_publish::check_review_policy(&c, || Ok(session.manager()?.root.clone()))?;
            rack_publish::init_state(&repo, &c)?;
            let path = shown(&repo.join(rack_publish::STATE_DIR).join(rack_publish::CONFIG_FILE));
            return Ok(Answer::did(J::sorted(vec![("path".into(), J::str(&path))]), "started the registry's catalog state").made(vec![path]).more("review and commit it"));
        }
        "sign" => return sign(session, opts, now),
        _ => {}
    }
    let mut s = State::open(Path::new(&opt("repo")))?;
    rack_publish::check_review_policy(&s.config, || Ok(session.manager()?.root.clone()))?;
    let reason = opt("reason");
    let event = match sub {
        "yank-sdk" | "unyank-sdk" | "revoke-sdk" => rack_publish::set_sdk(&mut s, &opt("id"), status_for(sub), &reason, now)?,
        "plan" => return plan(&s, &index_at(&opt("index"))?),
        "update" => {
            let events = rack_publish::follow(&mut s, &index_at(&opt("index"))?, now)?;
            let paths: Vec<String> = events.iter().map(|e| format!("{}/{}/{:06}.json", rack_publish::STATE_DIR, rack_publish::LEDGER_DIR, e.index)).collect();
            let each = events.iter().zip(&paths).map(|(e, path)| J::obj([("event", J::Int(e.index)), ("change", J::str(e.change.kind())), ("path", J::str(path))])).collect();
            let res = J::sorted(vec![("events".into(), J::Arr(each))]);
            return Ok(match events.len() {
                0 => Answer::did(res, "recorded nothing: the registry has every yank, revocation and owner of the index"),
                n => Answer::did(res, format!("recorded {n} ledger event{}", if n == 1 { "" } else { "s" })).made(paths).more("review and commit them"),
            });
        }
        "change" => {
            let (agreed, maintainers) = (ids("agreed", &opt("agreed"))?, ids("maintainers", &opt("maintainers"))?);
            let (entry, build) = (run_of("entry", &opt("entry"))?, run_of("build", &opt("build"))?);
            let c = rack_publish::check_change(&s.ledger, &index_at(&opt("before"))?, &index_at(&opt("index"))?, &agreed, &maintainers)?;
            let next = rack_publish::next(rack_publish::Progress { entry, approved: c.approved, publishes: !c.versions.is_empty(), build });
            let res = J::sorted(vec![
                ("name".into(), J::str(&c.name)),
                ("approved".into(), J::Bool(c.approved)),
                ("next".into(), J::str(next.as_str())),
                ("versions".into(), J::Arr(c.versions.iter().map(J::str).collect())),
            ]);
            let a = Answer::did(res, format!("the change to {} is allowed", c.name));
            let a = if c.versions.is_empty() { a } else { a.more(format!("to publish: {}", c.versions.join(", "))) };
            return Ok(a.more(format!("next: {}", next.as_str())));
        }
        "snapshot" => {
            let seq = opt("sequence").parse::<i64>().ok().filter(|n| *n >= 1).ok_or_else(|| {
                Error::new(Code::InvalidArgument, format!("--sequence must be a positive integer, not {}", rack_publish::go_quote(&opt("sequence"))))
            })?;
            let out = PathBuf::from(opt("out"));
            let payload = rack_publish::make_snapshot(&s, seq, now, &out)?;
            let sha = rack_project::sha256(&payload);
            let res = J::sorted(vec![
                ("sequence".into(), J::Int(seq)),
                ("payloadPath".into(), J::str(shown(&out.join(rack_publish::PAYLOAD_FILE)))),
                ("sha256".into(), J::str(&sha)),
            ]);
            let a = Answer::did(res, format!("wrote snapshot {seq}'s payload")).made(vec![shown(&out.join(rack_publish::PAYLOAD_FILE))]);
            return Ok(a.more(format!("payload sha256 {sha}")).more("sign the payload offline"));
        }
        _ => {
            let m = session.manager()?;
            let sdks = SdkSource { m, held: Mutex::new(vec![]) };
            let result = maintainer(session.ctx, sub, &mut s, m, &sdks, opts, now);
            sdks.release();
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

fn maintainer(ctx: &Context, sub: &str, s: &mut State, m: &Manager, sdks: &SdkSource, opts: &BTreeMap<String, String>, now: Time) -> Result<Done> {
    let opt = |k: &str| opts.get(k).cloned().unwrap_or_default();
    let get = |id: &str| sdks.get(id);
    let (name, version, source) = (opt("name"), opt("version"), PathBuf::from(opt("source")));
    let listed = |index| Listed { index, name: &name, version: &version, clone: &source };
    let uploads = rack_publish::Uploads { policy: m.archive_policy.clone(), scratch: std::env::temp_dir(), cancel: ctx.cancel };
    match sub {
        "validate" => {
            let index = index_at(&opt("index"))?;
            let c = rack_publish::review(s, listed(&index), "", &get, now)?;
            let res = J::sorted(vec![
                ("name".into(), J::str(&c.record.name)),
                ("version".into(), J::str(&c.record.version)),
                ("change".into(), J::str(c.kind())),
                ("sdk".into(), J::str(&c.sdk.id)),
                ("sourceCommit".into(), J::str(&c.record.source_commit)),
                ("archiveSha256".into(), J::str(&c.record.archive.sha256)),
            ]);
            let did = format!("{}@{} passes review at commit {}", c.record.name, c.record.version, c.record.source_commit);
            Ok(Done::Answer(Box::new(Answer::did(res, did).more(format!("archive sha256 {}", c.record.archive.sha256)).more("build it with `rack registry build`"))))
        }
        "build" => {
            let index = index_at(&opt("index"))?;
            let c = rack_publish::review(s, listed(&index), &opt("sdk"), &get, now)?;
            sdks.get(&c.sdk.id)?;
            let held = sdks.held.lock().expect("the held SDKs");
            let inst = held.iter().find(|h| h.id == c.sdk.id).expect("the SDK just held");
            let env = workflow_env(ctx, m);
            let check = |req: &rack_publish::CheckRequest| rack_workflow::registry_check(&env, inst, req);
            let out = PathBuf::from(opt("out"));
            let rec = rack_publish::build(s, &c, &check, &m.cache(), ctx.cancel, &m.archive_policy, &out, now)?;
            let report = rec.proof_report_sha256_by_sdk.get(&c.sdk.id).cloned().unwrap_or_default();
            let res = J::sorted(vec![
                ("name".into(), J::str(&rec.name)),
                ("version".into(), J::str(&rec.version)),
                ("sdk".into(), J::str(&c.sdk.id)),
                ("change".into(), J::str(c.kind())),
                ("archiveSha256".into(), J::str(&rec.archive.sha256)),
                ("proofReportSha256".into(), J::str(&report)),
                ("out".into(), J::str(opt("out"))),
            ]);
            let did = format!("checked {}@{} with SDK {}, every proof and test passing", rec.name, rec.version, c.sdk.id);
            let next = format!("publish its archive, its proof report and, where there are any, its proof results as {} {}, then run `rack registry publish --build {}`", rec.name, rec.version, opt("out"));
            Ok(Done::Answer(Box::new(Answer::did(res, did).made(vec![opt("out")]).more(next))))
        }
        "publish" => {
            let data = std::fs::read(opt("review")).map_err(|e| Error::wrap(Code::InvalidArgument, e, format!("cannot read {}", opt("review"))))?;
            let reviewed = Review::parse(&data).map_err(|e| Error::wrap(Code::InvalidArgument, e, format!("{} is not a valid review", opt("review"))))?;
            let index = index_at(&opt("index"))?;
            Ok(Done::Event(Box::new(rack_publish::publish(s, &index, &source, Path::new(&opt("build")), &reviewed, &get, &uploads, now)?)))
        }
        _ => {
            let data = std::fs::read(opt("record")).map_err(|e| Error::wrap(Code::InvalidArgument, e, format!("cannot read {}", opt("record"))))?;
            let record = SdkRecord::parse(&data).map_err(|e| Error::wrap(Code::InvalidArgument, e, format!("{} is not a valid SDK record", opt("record"))))?;
            Ok(Done::Event(Box::new(rack_publish::add_sdk(s, record, &uploads, now)?)))
        }
    }
}

/// The review policy a payload is signed under: this rack's trust root's when the payload is of that
/// registry and the key is its own, and a required one for any other.
fn signing_policy(session: &Session, payload: &[u8], key: &[u8; 32]) -> Result<ReviewPolicy> {
    let payload = rack_schema::Payload::parse(payload).map_err(|e| Error::wrap(Code::InvalidArgument, e, "the payload is invalid"))?;
    if payload.cans.iter().all(|r| r.reviewed) {
        return Ok(ReviewPolicy::Required);
    }
    let root = &session.manager()?.root;
    Ok(if root.registry_id == payload.registry_id && &root.public_key == key { root.review } else { ReviewPolicy::Required })
}

fn sign(session: &Session, opts: &BTreeMap<String, String>, now: Time) -> Result<Answer> {
    let opt = |k: &str| opts.get(k).cloned().unwrap_or_default();
    let payload = std::fs::read(opt("payload")).map_err(|e| Error::wrap(Code::InvalidArgument, e, format!("cannot read the payload {}", opt("payload"))))?;
    let key = rack_publish::read_signing_key(Path::new(&opt("key")))?;
    let previous = match opts.get("previous") {
        Some(p) => Some(std::fs::read(p).map_err(|e| Error::wrap(Code::InvalidArgument, e, format!("cannot read the previous snapshot {p}")))?),
        None => None,
    };
    let review = signing_policy(session, &payload, &key.verifying_key().to_bytes())?;
    let envelope = rack_publish::sign(&payload, &key, previous.as_deref(), review, now)?;
    rack_publish::write_new(Path::new(&opt("out")), &envelope)?;
    let res = J::sorted(vec![("path".into(), J::str(opt("out"))), ("sha256".into(), J::str(rack_project::sha256(&envelope)))]);
    Ok(Answer::did(res, format!("signed {}", opt("payload"))).made(vec![opt("out")]))
}
