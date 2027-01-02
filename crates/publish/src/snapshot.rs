//! Catalog snapshots (sections 7.4 and 8.5): the payload generated from the ledger, and its
//! offline signature; and those of the platform list and the list of cans that stand beside each.

use std::collections::BTreeMap;
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::Path;

use ed25519_dalek::{Signer, SigningKey};
use rack_failure::{Code, Error, Result};
use rack_schema::{Cans, Envelope, Payload, Platforms, ReviewPolicy, Time, format_time};
use rack_trust::{Candidate, CansCandidate, CansListing, FUTURE_SKEW, PlatformCandidate, PlatformListing, Root, Status, cans_listing_of, decide_cans, decide_platforms, listing_of, Snapshot as Facts, Verdict, decide, payload_hash, snapshot_of, verify_signature};

use crate::ledger::MAX_RELEASES;
use crate::policy::{policy_error, RULE_CAPACITY, RULE_TOOLCHAIN};
use crate::state::{SNAPSHOTS_DIR, STATE_DIR, State, create_file};
use crate::tree::read_regular;

/// The file a snapshot writes in its output folder: the canonical payload to sign.
pub const PAYLOAD_FILE: &str = "payload.json";
/// And the platform list that stands beside it, to sign with it.
pub const PLATFORMS_FILE: &str = "platforms.json";

/// And the list of cans that stands beside both, to sign with them.
pub const CANS_FILE: &str = "cans.json";

/// What the next snapshot is made of, each to be signed: the catalog's payload, and the lists that stand beside it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Made {
    pub payload: Vec<u8>,
    pub platforms: Vec<u8>,
    pub cans: Vec<u8>,
}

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
/// no history is ever dropped to fit. The platform list and the list of cans of the same number go with it, made and
/// checked the same way.
pub fn make_snapshot(s: &State, sequence: i64, now: Time, out: &Path) -> Result<Made> {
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
    let platforms = make_platforms(s, sequence, &c.snapshot)?;
    let cans = make_cans(s, sequence, &c.snapshot, &parsed.owners, &platforms)?;
    prepare_out(out)?;
    for (file, data) in [(PAYLOAD_FILE, &payload), (PLATFORMS_FILE, &platforms), (CANS_FILE, &cans)] {
        create_file(&out.join(file), data, 0o644).map_err(unwritable(out))?;
    }
    Ok(Made { payload, platforms, cans })
}

/// The list of cans beside the catalog whose facts are `catalog` and the platform list `platforms`, chained to the list
/// before it, if there is one.
fn make_cans(s: &State, sequence: i64, catalog: &Facts, owners: &BTreeMap<String, String>, platforms: &[u8]) -> Result<Vec<u8>> {
    let prior = s.latest().and_then(|l| l.cans.as_ref()).map(|(_, listing)| listing);
    let p = s.ledger.cans(&s.config.registry_id, sequence, catalog.payload_hash.clone(), prior.map(|l| l.payload_hash.clone()));
    let list = rack_schema::canonical(&p.value()).map_err(|e| Error::wrap(Code::Internal, e, "cannot encode the list of cans"))?;
    if list.len() > rack_schema::MAX_PAYLOAD_BYTES {
        return Err(policy_error(RULE_CAPACITY, "", format!("the list of cans would have {} bytes, more than {}", list.len(), rack_schema::MAX_PAYLOAD_BYTES)));
    }
    let files = Platforms::parse(platforms).and_then(|p| listing_of(&p, platforms)).map_err(|e| Error::wrap(Code::Internal, e, "cannot compute the platform list's facts"))?;
    check_cans(&list, s.config.review, (catalog, owners), &files, prior)?;
    Ok(list)
}

/// Checks a list of cans as a client would that trusts `prior` and has just taken the catalog and the platform list, but for
/// its signature and its registry's id, which the caller compares. It returns the list.
fn check_cans(list: &[u8], review: ReviewPolicy, (catalog, owners): (&Facts, &BTreeMap<String, String>), files: &PlatformListing, prior: Option<&CansListing>) -> Result<Cans> {
    let p = Cans::parse(list).and_then(Cans::whole).map_err(|e| Error::wrap(Code::InvalidArgument, e, "the list of cans is invalid"))?;
    let listing = cans_listing_of(&p, list).map_err(|e| Error::wrap(Code::Internal, e, "cannot compute the facts of the list of cans"))?;
    let c = CansCandidate { key_matches: true, signature_valid: true, registry_matches: true, review_optional: review == ReviewPolicy::Optional, listing };
    match decide_cans(prior, catalog, owners, &files.files, &c) {
        Some(reason) => Err(Error::new(Code::Integrity, format!("a client would refuse this list of cans: {reason}"))),
        None => Ok(p),
    }
}

/// The platform list beside the catalog whose facts are `catalog`, chained to the list before it, if there is one.
fn make_platforms(s: &State, sequence: i64, catalog: &Facts) -> Result<Vec<u8>> {
    let prior = s.latest().and_then(|l| l.platforms.as_ref()).map(|(_, listing)| listing);
    let p = s.ledger.platforms(&s.config.registry_id, sequence, catalog.payload_hash.clone(), prior.map(|l| l.payload_hash.clone()));
    let list = rack_schema::canonical(&p.value()).map_err(|e| Error::wrap(Code::Internal, e, "cannot encode the platform list"))?;
    if list.len() > rack_schema::MAX_PAYLOAD_BYTES {
        return Err(policy_error(RULE_CAPACITY, "", format!("the platform list would have {} bytes, more than {}", list.len(), rack_schema::MAX_PAYLOAD_BYTES)));
    }
    check_platforms(&list, true, catalog, prior)?;
    Ok(list)
}

/// Checks a platform list as a client would that trusts `prior` and has just taken the catalog, but for its signature; and that
/// every toolchain that a client may install has its file for Linux in it. A client installs by the list alone, so without the file
/// the toolchain would be out for nobody.
fn check_platforms(list: &[u8], registry_matches: bool, catalog: &Facts, prior: Option<&PlatformListing>) -> Result<()> {
    let p = Platforms::parse(list).map_err(|e| Error::wrap(Code::InvalidArgument, e, "the platform list is invalid"))?;
    let listing = listing_of(&p, list).map_err(|e| Error::wrap(Code::Internal, e, "cannot compute the platform list's facts"))?;
    if let Some(reason) = decide_platforms(prior, catalog, &PlatformCandidate { key_matches: true, signature_valid: true, registry_matches, listing }) {
        return Err(Error::new(Code::Integrity, format!("a client would refuse this platform list: {reason}")));
    }
    let lacking = catalog.toolchains.iter().find(|t| t.status == Status::Active && p.file(&t.id, rack_schema::LINUX_X86_64).is_none());
    match lacking {
        Some(t) => Err(policy_error(
            RULE_TOOLCHAIN,
            "",
            format!("toolchain {} is active and has no file for {} in the platform list, so nobody could install it: put its archive on GitHub, then add that file's record with `rack registry add-platform`", t.id, rack_schema::LINUX_X86_64),
        )
        .with("toolchain", &t.id)),
        None => Ok(()),
    }
}

/// Opens a signed document that the registry's key signed, for its payload.
pub(crate) fn opened(public: &[u8; 32], what: &'static str, envelope: &[u8]) -> Result<Vec<u8>> {
    let env = Envelope::parse(envelope).map_err(|e| Error::wrap(Code::InvalidArgument, e, format!("{what} is invalid")))?;
    if env.key_id != payload_hash(public) || !verify_signature(public, &env.payload, &env.signature) {
        return Err(Error::new(Code::Signature, format!("{what} is not signed with this key")));
    }
    Ok(env.payload)
}

pub(crate) fn invalid(what: &'static str) -> impl FnOnce(rack_schema::Error) -> Error {
    move |e| Error::wrap(Code::InvalidArgument, e, what)
}

/// The signed snapshot that a list stands beside, and its facts.
pub(crate) fn beside(public: &[u8; 32], catalog: &[u8]) -> Result<(Payload, Facts)> {
    let payload = opened(public, "the catalog", catalog)?;
    let p = Payload::parse(&payload).map_err(invalid("the catalog's payload is invalid"))?;
    let facts = snapshot_of(&p, &payload).map_err(|e| Error::wrap(Code::Internal, e, "cannot compute the catalog's facts"))?;
    Ok((p, facts))
}

/// Refuses a list that names one before it when none is given, or none when one is.
pub(crate) fn check_follows(what: &str, names: bool, given: bool) -> Result<()> {
    if names == given {
        return Ok(());
    }
    let why = if given { format!("{what} names none before it, and one is given") } else { format!("{what} follows another: give the signed one it follows") };
    Err(Error::new(Code::InvalidArgument, why))
}

pub(crate) fn signed(payload: &[u8], key: &SigningKey) -> Result<Vec<u8>> {
    let env = Envelope { key_id: payload_hash(&key.verifying_key().to_bytes()), payload: payload.to_vec(), signature: key.sign(payload).to_bytes().to_vec() };
    rack_schema::canonical(&env.value()).map_err(|e| Error::wrap(Code::Internal, e, "cannot encode the envelope"))
}

/// Signs a platform list with the registry's key, after checking it beside `catalog`, the signed snapshot of its number, and
/// after `previous`, the signed list before it, which only the registry's first has none of. It returns the envelope's bytes.
pub fn sign_platforms(list: &[u8], key: &SigningKey, catalog: &[u8], previous: Option<&[u8]>) -> Result<Vec<u8>> {
    let public = key.verifying_key().to_bytes();
    let (catalog, facts) = beside(&public, catalog)?;
    let p = Platforms::parse(list).map_err(invalid("the platform list is invalid"))?;
    let prior = previous
        .map(|envelope| {
            let before = opened(&public, "the previous platform list", envelope)?;
            let parsed = Platforms::parse(&before).map_err(invalid("the previous platform list is invalid"))?;
            listing_of(&parsed, &before).map_err(|e| Error::wrap(Code::Internal, e, "cannot compute the previous platform list's facts"))
        })
        .transpose()?;
    check_follows("the platform list", p.previous_payload_sha256.is_some(), prior.is_some())?;
    check_platforms(list, p.registry_id == catalog.registry_id, &facts, prior.as_ref())?;
    signed(list, key)
}

/// Signs a list of cans with the registry's key, after checking it beside `catalog` and `platforms`, the signed snapshot and
/// platform list of its number, and after `previous`, the signed list before it, which only the registry's first has none of.
/// `review` is the policy of the registry's trust root. It returns the envelope's bytes.
pub fn sign_cans(list: &[u8], key: &SigningKey, (catalog, platforms): (&[u8], &[u8]), previous: Option<&[u8]>, review: ReviewPolicy) -> Result<Vec<u8>> {
    let public = key.verifying_key().to_bytes();
    let (catalog, facts) = beside(&public, catalog)?;
    let platforms = opened(&public, "the platform list", platforms)?;
    let files = Platforms::parse(&platforms).map_err(invalid("the platform list is invalid"))?;
    if files.catalog_payload_sha256 != facts.payload_hash {
        return Err(Error::new(Code::InvalidArgument, "the platform list is not that of the catalog"));
    }
    let files = listing_of(&files, &platforms).map_err(|e| Error::wrap(Code::Internal, e, "cannot compute the platform list's facts"))?;
    let prior = previous
        .map(|envelope| {
            let before = opened(&public, "the previous list of cans", envelope)?;
            let parsed = Cans::parse(&before).map_err(invalid("the previous list of cans is invalid"))?;
            cans_listing_of(&parsed, &before).map_err(|e| Error::wrap(Code::Internal, e, "cannot compute the facts of the previous list of cans"))
        })
        .transpose()?;
    let p = check_cans(list, review, (&facts, &catalog.owners), &files, prior.as_ref())?;
    if p.registry_id != catalog.registry_id {
        return Err(Error::new(Code::InvalidArgument, "the list of cans is of another registry than the catalog"));
    }
    check_follows("the list of cans", p.previous_payload_sha256.is_some(), prior.is_some())?;
    signed(list, key)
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
