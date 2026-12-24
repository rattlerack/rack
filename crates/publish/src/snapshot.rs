//! Catalog snapshots (sections 7.4 and 8.5): the payload generated from the ledger, and its
//! offline signature.

use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::Path;

use ed25519_dalek::{Signer, SigningKey};
use rack_failure::{Code, Error, Result};
use rack_schema::{Envelope, Payload, ReviewPolicy, Time, format_time};
use rack_trust::{Candidate, FUTURE_SKEW, Root, Snapshot as Facts, Verdict, decide, payload_hash, snapshot_of, verify_signature};

use crate::ledger::MAX_RELEASES;
use crate::policy::{policy_error, RULE_CAPACITY};
use crate::state::{SNAPSHOTS_DIR, STATE_DIR, State, create_file};
use crate::tree::read_regular;

/// The file a snapshot writes in its output folder: the canonical payload to sign.
pub const PAYLOAD_FILE: &str = "payload.json";

/// The file name of a signed snapshot.
pub fn snapshot_file(sequence: i64) -> String {
    format!("{sequence}.json")
}

/// The size of a raw Ed25519 seed.
pub const SEED_SIZE: u64 = 32;

fn base64_len(n: usize) -> usize {
    n.div_ceil(3) * 4
}

/// The exact size of the canonical envelope that signs a payload of `n` bytes: its members are
/// in a fixed order, its key id and signature have fixed lengths, and base64 needs no escaping.
pub fn envelope_size(n: usize) -> usize {
    r#"{"keyId":"","payload":"","schema":1,"signature":""}"#.len() + 64 + base64_len(n) + base64_len(64)
}

/// A payload as a client would decide on it, signed by the registry's key.
fn candidate(s: &State, p: &Payload, payload: &[u8]) -> Result<Candidate> {
    let f = snapshot_of(p, payload).map_err(|e| Error::wrap(Code::Internal, e, "cannot compute the payload's facts"))?;
    Ok(Candidate {
        key_matches: true,
        signature_valid: true,
        registry_matches: p.registry_id == s.config.registry_id,
        review_optional: s.config.review == ReviewPolicy::Optional,
        issued_at: p.issued_at.unix(),
        snapshot: f,
    })
}

/// Generates the catalog payload of `sequence` from the ledger, issued at `now` (sections 7.4 and
/// 8.5), into `out`. The sequence must be the one after the
/// last signed snapshot, the payload must chain to that snapshot's payload, and a client that
/// trusts that snapshot must accept it: nothing is dropped or changed and no revoked record
/// returns. A payload over 8 MiB or a catalog over 500 releases is refused:
/// no history is ever dropped to fit. It returns the payload.
pub fn make_snapshot(s: &State, sequence: i64, now: Time, out: &Path) -> Result<Vec<u8>> {
    let want = s.snapshots.len() as i64 + 1;
    if sequence != want {
        return Err(Error::new(
            Code::InvalidArgument,
            format!("the next snapshot is sequence {want}, not {sequence}: {} signed snapshots are in {STATE_DIR}/{SNAPSHOTS_DIR}", s.snapshots.len()),
        ));
    }
    if s.ledger.releases.len() > MAX_RELEASES {
        return Err(policy_error(RULE_CAPACITY, "", format!("the ledger has {} releases, more than a catalog's {MAX_RELEASES}", s.ledger.releases.len())));
    }
    let mut previous = None;
    let mut prior: Option<Facts> = None;
    if let Some(latest) = s.latest() {
        previous = Some(payload_hash(&latest.payload));
        if now < latest.parsed.issued_at {
            return Err(Error::new(
                Code::InvalidArgument,
                format!("the clock says {}, before snapshot {}'s issue time {}", format_time(now), latest.parsed.sequence, format_time(latest.parsed.issued_at)),
            ));
        }
        prior = Some(
            snapshot_of(&latest.parsed, &latest.payload).map_err(|e| Error::wrap(Code::Internal, e, format!("cannot compute snapshot {}'s facts", latest.parsed.sequence)))?,
        );
    }
    let p = s.ledger.payload(&s.config.registry_id, sequence, now, previous);
    let payload = rack_schema::canonical(&p.value()).map_err(|e| Error::wrap(Code::Internal, e, "cannot encode the payload"))?;
    if payload.len() > rack_schema::MAX_PAYLOAD_BYTES {
        return Err(policy_error(RULE_CAPACITY, "", format!("the payload would have {} bytes, more than {}", payload.len(), rack_schema::MAX_PAYLOAD_BYTES)));
    }
    let parsed = Payload::parse(&payload).map_err(|e| Error::wrap(Code::Internal, e, "the ledger gives an invalid payload"))?;
    let c = candidate(s, &parsed, &payload)?;
    if let Verdict::Reject(reason) = decide(prior.as_ref(), &c, c.issued_at) {
        return Err(Error::new(Code::Integrity, format!("a client that trusts snapshot {} would refuse this one: {reason}", sequence - 1)));
    }
    prepare_out(out)?;
    create_file(&out.join(PAYLOAD_FILE), &payload, 0o644).map_err(unwritable(out))?;
    Ok(payload)
}

/// Makes the output folder `--out` names, which must not exist or be empty.
pub fn prepare_out(out: &Path) -> Result<()> {
    match fs::read_dir(out) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => fs::create_dir_all(out).map_err(|e| Error::wrap(Code::Io, e, format!("cannot create --out {}", out.display()))),
        Err(e) => Err(Error::wrap(Code::Io, e, format!("cannot read --out {}", out.display()))),
        Ok(mut entries) => {
            if entries.next().is_some() {
                return Err(Error::new(Code::InvalidArgument, format!("--out {} is not empty: give a new output folder", out.display())));
            }
            Ok(())
        }
    }
}

/// The failure to write what a command makes to the `--out` it was given.
pub fn unwritable(out: &Path) -> impl FnOnce(Error) -> Error {
    move |e| Error::wrap(e.code, e, format!("cannot write --out {}", out.display()))
}

/// Reads the registry's signing key: a regular file, not a link, readable by its owner only, of
/// the raw 32-byte Ed25519 seed (section 8.5).
pub fn read_signing_key(path: &Path) -> Result<SigningKey> {
    let shown = format!("--key {}", path.display());
    let meta = fs::symlink_metadata(path).map_err(|e| Error::wrap(Code::InvalidArgument, e, format!("cannot read the signing key {shown}")))?;
    let mode = meta.permissions().mode() & 0o777;
    if meta.file_type().is_symlink() {
        return Err(Error::new(Code::InvalidArgument, format!("the signing key {shown} is a link: give the key file itself")));
    }
    if !meta.file_type().is_file() {
        return Err(Error::new(Code::InvalidArgument, format!("the signing key {shown} is not a regular file")));
    }
    if mode & 0o077 != 0 {
        return Err(Error::new(Code::InvalidArgument, format!("the signing key {shown} has mode {mode:04o}: it must be readable by its owner only (0600)")));
    }
    if meta.len() != SEED_SIZE {
        return Err(Error::new(Code::InvalidArgument, format!("the signing key {shown} has {} bytes, not the {SEED_SIZE} of a raw Ed25519 seed", meta.len())));
    }
    let seed = read_regular(path, meta.len())?;
    let seed: [u8; 32] = seed.as_slice().try_into().map_err(|_| Error::new(Code::Io, format!("{shown} changed while it was read")))?;
    Ok(SigningKey::from_bytes(&seed))
}

/// Signs a snapshot payload with the registry's key (sections 7.4 and 8.5), after checking it:
/// its schema, and, after the first, that it follows the previous signed snapshot as a client
/// that trusts that one would accept (same registry and key, the next sequence, chained to its
/// payload, nothing dropped or changed). The first snapshot has no previous one. It refuses a
/// payload issued further after `now` than clients accept, and one that lists a release no second
/// person reviewed unless `review`, the policy of the registry's trust root, allows it. It returns the envelope's bytes.
pub fn sign(payload: &[u8], key: &SigningKey, previous: Option<&[u8]>, review: ReviewPolicy, now: Time) -> Result<Vec<u8>> {
    let p = Payload::parse(payload).map_err(|e| Error::wrap(Code::InvalidArgument, e, "the payload is invalid"))?;
    let public = key.verifying_key().to_bytes();
    let root = Root { origin: String::new(), registry_id: p.registry_id.clone(), public_key: public, review };
    let mut prior: Option<Facts> = None;
    match (p.sequence, previous) {
        (1, Some(_)) => return Err(Error::new(Code::InvalidArgument, "the payload is sequence 1, which has no previous snapshot")),
        (seq, None) if seq > 1 => {
            return Err(Error::new(Code::InvalidArgument, format!("the payload is sequence {seq}: give the signed snapshot {} it follows", seq - 1)));
        }
        (_, Some(previous)) => {
            let env = Envelope::parse(previous).map_err(|e| Error::wrap(Code::InvalidArgument, e, "the previous snapshot is invalid"))?;
            if env.key_id != root.key_id() || !verify_signature(&public, &env.payload, &env.signature) {
                return Err(Error::new(Code::Signature, "the previous snapshot is not signed with this key"));
            }
            let pp = Payload::parse(&env.payload).map_err(|e| Error::wrap(Code::InvalidArgument, e, "the previous snapshot's payload is invalid"))?;
            if pp.registry_id != p.registry_id {
                return Err(Error::new(Code::Signature, format!("the previous snapshot is of registry {}, not {}", pp.registry_id, p.registry_id)));
            }
            if p.sequence != pp.sequence + 1 {
                return Err(Error::new(
                    Code::InvalidArgument,
                    format!("the payload is sequence {}, but the previous snapshot is {}: snapshots are signed in order", p.sequence, pp.sequence),
                ));
            }
            prior = Some(snapshot_of(&pp, &env.payload).map_err(|e| Error::wrap(Code::Internal, e, "cannot compute the previous snapshot's facts"))?);
        }
        _ => {}
    }
    let facts = snapshot_of(&p, payload).map_err(|e| Error::wrap(Code::Internal, e, "cannot compute the payload's facts"))?;
    let c = Candidate { key_matches: true, signature_valid: true, registry_matches: true, review_optional: review == ReviewPolicy::Optional, issued_at: p.issued_at.unix(), snapshot: facts };
    if let Verdict::Reject(reason) = decide(prior.as_ref(), &c, c.issued_at) {
        return Err(Error::new(Code::Integrity, format!("a client would refuse this snapshot: {reason}")));
    }
    // Clients refuse a catalog issued more than FUTURE_SKEW ahead of their clock.
    if p.issued_at > now.add(FUTURE_SKEW) {
        return Err(Error::new(
            Code::InvalidArgument,
            format!(
                "the payload is issued at {}, more than {FUTURE_SKEW} seconds after now ({}): check this machine's clock and the payload's",
                format_time(p.issued_at),
                format_time(now)
            ),
        ));
    }
    let env = Envelope { key_id: root.key_id(), payload: payload.to_vec(), signature: key.sign(payload).to_bytes().to_vec() };
    let data = rack_schema::canonical(&env.value()).map_err(|e| Error::wrap(Code::Internal, e, "cannot encode the envelope"))?;
    if data.len() != envelope_size(payload.len()) {
        return Err(Error::new(Code::Internal, format!("the envelope has {} bytes, not the {} expected", data.len(), envelope_size(payload.len()))));
    }
    Ok(data)
}

/// Writes a new file, which must not exist, creating its folder.
pub fn write_new(path: &Path, data: &[u8]) -> Result<()> {
    let dir = path.parent().unwrap_or(Path::new("."));
    fs::create_dir_all(dir).map_err(|e| Error::wrap(Code::Io, e, format!("cannot create {}", dir.display())))?;
    create_file(path, data, 0o644)
}
