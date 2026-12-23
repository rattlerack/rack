//! The registry maintainer's commands.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use rack_failure::{Code, Error, Result};
use rack_publish::State;
use rack_schema::names::SdkNames;
use rack_schema::{LedgerEvent, ReviewPolicy, SdkManifest, SdkRecord, Status, Time};
use rack_sdk::{Installed, Manager};

use crate::json::J;
use crate::project::workflow_env;
use crate::{Context, Invocation, REGISTRY_USAGE, split_command};

/// The maintainer's commands and the options each takes, all required but sign's --previous.
fn options_of(sub: &str) -> Option<&'static [&'static str]> {
    Some(match sub {
        "init" => &["repo", "registry-id", "origin", "release-registry", "source-repo", "public-key", "review"],
        "validate" => &["repo", "submission"],
        "build" => &["repo", "submission", "sdk", "out"],
        "publish" => &["repo", "build"],
        "add-sdk" => &["repo", "record"],
        "snapshot" => &["repo", "sequence", "out"],
        "sign" => &["payload", "key", "previous", "out"],
        "yank" | "unyank" | "revoke" => &["repo", "name", "version", "reason"],
        "yank-sdk" | "unyank-sdk" | "revoke-sdk" => &["repo", "id", "reason"],
        "owner" => &["repo", "name", "owner", "reason"],
        _ => return None,
    })
}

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

pub(crate) fn registry_command(ctx: &Context, inv: &Invocation) -> i32 {
    let words = &inv.words[1..];
    let Some(sub) = words.first() else {
        return ctx.fail(inv.json, &Error::new(Code::InvalidArgument, "registry needs a command"), REGISTRY_USAGE);
    };
    let Some(names) = options_of(sub) else {
        return ctx.fail(inv.json, &Error::new(Code::InvalidArgument, format!("unknown registry command {}", rack_publish::go_quote(sub))), REGISTRY_USAGE);
    };
    if inv.offline {
        return ctx.fail(inv.json, &Error::new(Code::InvalidArgument, format!("--offline is not allowed with registry {sub}")), REGISTRY_USAGE);
    }
    if inv.dashdash {
        return ctx.fail(inv.json, &Error::new(Code::InvalidArgument, format!("registry {sub} takes no arguments after --")), REGISTRY_USAGE);
    }
    let valued: Vec<String> = names.iter().map(|n| format!("--{n}")).collect();
    let valued: Vec<&str> = valued.iter().map(String::as_str).collect();
    let line = match split_command(&words[1..], &valued, &[]) {
        Ok(l) => l,
        Err(e) => return ctx.fail(inv.json, &e, REGISTRY_USAGE),
    };
    if let Some(arg) = line.args.first() {
        return ctx.fail(inv.json, &Error::new(Code::InvalidArgument, format!("registry {sub} takes options only, not {}", rack_publish::go_quote(arg))), REGISTRY_USAGE);
    }
    let opts: BTreeMap<String, String> = line.values.iter().map(|(k, v)| (k.trim_start_matches("--").to_string(), v.clone())).collect();
    for n in names {
        if !opts.contains_key(*n) && !(sub == "sign" && *n == "previous") {
            return ctx.fail(inv.json, &Error::new(Code::InvalidArgument, format!("registry {sub} needs --{n}")), REGISTRY_USAGE);
        }
    }
    match run_registry(ctx, sub, &opts, inv.json) {
        Ok((res, text)) => ctx.succeed(inv.json, res, &text),
        Err(e) => ctx.fail(inv.json, &e, ""),
    }
}

/// The result of a command that adds a ledger event.
fn event_of(e: &LedgerEvent) -> (J, String) {
    let path = format!("{}/{}/{:06}.json", rack_publish::STATE_DIR, rack_publish::LEDGER_DIR, e.index);
    let kind = e.change.kind();
    (
        J::obj([("event", J::Int(e.index)), ("change", J::str(kind)), ("path", J::str(&path))]),
        format!("recorded ledger event {} ({kind}) in {path}: review and commit it\n", e.index),
    )
}

fn status_for(sub: &str) -> Status {
    match sub {
        "yank" => Status::Yanked,
        "revoke" => Status::Revoked,
        _ => Status::Active,
    }
}

fn shown(p: &Path) -> String {
    p.to_string_lossy().into_owned()
}

fn run_registry(ctx: &Context, sub: &str, opts: &BTreeMap<String, String>, json: bool) -> Result<(J, String)> {
    let now = Time::now();
    let opt = |k: &str| opts.get(k).cloned().unwrap_or_default();
    match sub {
        "init" => {
            let key: [u8; 32] = rack_schema::base64::decode_canonical(&opt("public-key"))
                .and_then(|k| k.try_into().ok())
                .ok_or_else(|| Error::new(Code::InvalidArgument, "--public-key must be the standard base64 of a 32-byte Ed25519 public key"))?;
            let review = ReviewPolicy::of(&opt("review"))
                .ok_or_else(|| Error::new(Code::InvalidArgument, format!("--review must be required or optional, not {}", rack_publish::go_quote(&opt("review")))))?;
            let c = rack_schema::RegistryConfig { registry_id: opt("registry-id"), origin: opt("origin"), public_key: key, release_registry: opt("release-registry"), review, source_repo: opt("source-repo") };
            let repo = PathBuf::from(opt("repo"));
            rack_publish::check_review_policy(&c, || Ok(ctx.manager(json)?.root))?;
            rack_publish::init_state(&repo, &c)?;
            let path = shown(&repo.join(rack_publish::STATE_DIR).join(rack_publish::CONFIG_FILE));
            return Ok((J::sorted(vec![("path".into(), J::str(&path))]), format!("wrote {path}: review and commit it\n")));
        }
        "sign" => return sign(ctx, opts, now, json),
        _ => {}
    }
    let mut s = State::open(Path::new(&opt("repo")))?;
    rack_publish::check_review_policy(&s.config, || Ok(ctx.manager(json)?.root))?;
    let reason = opt("reason");
    let event = match sub {
        "yank" | "unyank" | "revoke" => rack_publish::set_release(&mut s, &opt("name"), &opt("version"), status_for(sub), &reason, now)?,
        "yank-sdk" | "unyank-sdk" | "revoke-sdk" => rack_publish::set_sdk(&mut s, &opt("id"), status_for(sub.trim_end_matches("-sdk")), &reason, now)?,
        "owner" => rack_publish::set_owner(&mut s, &opt("name"), &opt("owner"), &reason, now)?,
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
                ("siteDir".into(), J::str(shown(&out.join(rack_publish::SITE_DIR)))),
                ("sha256".into(), J::str(&sha)),
            ]);
            return Ok((res, format!("wrote snapshot {seq}'s payload (sha256 {sha}) and site in {}: sign the payload offline\n", opt("out"))));
        }
        _ => {
            let m = ctx.manager(json)?;
            let sdks = SdkSource { m: &m, held: Mutex::new(vec![]) };
            let result = maintainer(ctx, sub, &mut s, &m, &sdks, opts, now);
            sdks.release();
            match result? {
                Done::Event(e) => *e,
                Done::Result(res, text) => return Ok((res, text)),
            }
        }
    };
    Ok(event_of(&event))
}

enum Done {
    Event(Box<LedgerEvent>),
    Result(J, String),
}

fn maintainer(ctx: &Context, sub: &str, s: &mut State, m: &Manager, sdks: &SdkSource, opts: &BTreeMap<String, String>, now: Time) -> Result<Done> {
    let opt = |k: &str| opts.get(k).cloned().unwrap_or_default();
    let get = |id: &str| sdks.get(id);
    let uploads = rack_publish::Uploads { policy: m.archive_policy.clone(), scratch: std::env::temp_dir(), cancel: ctx.cancel };
    match sub {
        "validate" => {
            let rel = rack_publish::submission_rel(Path::new(&opt("repo")), Path::new(&opt("submission")))?;
            let c = rack_publish::review(s, &rel, "", &get, now)?;
            let res = J::sorted(vec![
                ("name".into(), J::str(&c.record.name)),
                ("version".into(), J::str(&c.record.version)),
                ("change".into(), J::str(c.kind())),
                ("sdk".into(), J::str(&c.sdk.id)),
                ("sourceCommit".into(), J::str(&c.commit)),
                ("archiveSha256".into(), J::str(&c.record.archive.sha256)),
            ]);
            let text = format!(
                "{}@{} passes review at commit {} (archive sha256 {}): build it with rack registry build\n",
                c.record.name, c.record.version, c.commit, c.record.archive.sha256
            );
            Ok(Done::Result(res, text))
        }
        "build" => {
            let rel = rack_publish::submission_rel(Path::new(&opt("repo")), Path::new(&opt("submission")))?;
            let c = rack_publish::review(s, &rel, &opt("sdk"), &get, now)?;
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
            let text = format!(
                "checked {}@{} with SDK {}, every proof and test passing; its archive, proof report and release record are in {}: publish the archive and proof report as {} {}, then run rack registry publish --build {}\n",
                rec.name,
                rec.version,
                c.sdk.id,
                opt("out"),
                rec.name,
                rec.version,
                opt("out")
            );
            Ok(Done::Result(res, text))
        }
        "publish" => Ok(Done::Event(Box::new(rack_publish::publish(s, Path::new(&opt("build")), &get, &uploads, now)?))),
        _ => {
            let data = std::fs::read(opt("record")).map_err(|e| Error::wrap(Code::InvalidArgument, e, format!("cannot read {}", opt("record"))))?;
            let record = SdkRecord::parse(&data).map_err(|e| Error::wrap(Code::InvalidArgument, e, format!("{} is not a valid SDK record", opt("record"))))?;
            Ok(Done::Event(Box::new(rack_publish::add_sdk(s, record, &uploads, now)?)))
        }
    }
}

/// The review policy a payload is signed under: this rack's trust root's when the payload is of that
/// registry and the key is its own, and a required one for any other.
fn signing_policy(ctx: &Context, payload: &[u8], key: &[u8; 32], json: bool) -> Result<ReviewPolicy> {
    let payload = rack_schema::Payload::parse(payload).map_err(|e| Error::wrap(Code::InvalidArgument, e, "the payload is invalid"))?;
    if payload.cans.iter().all(|r| r.reviewed) {
        return Ok(ReviewPolicy::Required);
    }
    let root = ctx.manager(json)?.root;
    Ok(if root.registry_id == payload.registry_id && &root.public_key == key { root.review } else { ReviewPolicy::Required })
}

fn sign(ctx: &Context, opts: &BTreeMap<String, String>, now: Time, json: bool) -> Result<(J, String)> {
    let opt = |k: &str| opts.get(k).cloned().unwrap_or_default();
    let payload = std::fs::read(opt("payload")).map_err(|e| Error::wrap(Code::InvalidArgument, e, format!("cannot read the payload {}", opt("payload"))))?;
    let key = rack_publish::read_signing_key(Path::new(&opt("key")))?;
    let previous = match opts.get("previous") {
        Some(p) => Some(std::fs::read(p).map_err(|e| Error::wrap(Code::InvalidArgument, e, format!("cannot read the previous snapshot {p}")))?),
        None => None,
    };
    let review = signing_policy(ctx, &payload, &key.verifying_key().to_bytes(), json)?;
    let envelope = rack_publish::sign(&payload, &key, previous.as_deref(), review, now)?;
    rack_publish::write_new(Path::new(&opt("out")), &envelope)?;
    let res = J::sorted(vec![("path".into(), J::str(opt("out"))), ("sha256".into(), J::str(rack_project::sha256(&envelope)))]);
    Ok((res, format!("signed {} into {}\n", opt("payload"), opt("out"))))
}
