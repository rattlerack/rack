//! The trust root, the facts the decision reads from a signed catalog, the use policy applied
//! to an accepted catalog, and the trust state of one user.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::time::Duration;

use ed25519_dalek::{Signature, Verifier, VerifyingKey};
use rack_failure::{Code, Error, Result};
use rack_schema::version::names_release;
use rack_schema::{self as schema, Cans, Envelope, CanRecord, Need, Payload, PlatformFile, Platforms, ReviewPolicy, ToolchainRecord, Time, TrustState, Value};
use sha2::{Digest, Sha256};

use crate::decide::*;
use crate::cans::{CansListing, accept_cans, cans_beside};
use crate::platforms::{FileFact, PlatformListing, accept_platforms, file_use, worse};
use crate::promotions::{Client, Promoted, PromotionReason, take_promotions};

/// The lowercase hex SHA-256 of `data`.
pub fn sha256_hex(data: &[u8]) -> String {
    Sha256::digest(data).iter().map(|b| format!("{b:02x}")).collect()
}

/// The lowercase hex SHA-256 of a payload's bytes.
pub fn payload_hash(payload: &[u8]) -> String {
    sha256_hex(payload)
}

/// Whether `signature` is a valid Ed25519 signature (RFC 8032) of `message` by `public_key`,
/// with the rules of Go's `crypto/ed25519.Verify`: a 64-byte signature whose scalar is
/// canonical, under a key that decodes to a curve point, checked without the cofactor. A key
/// that is not a point verifies nothing.
pub fn verify_signature(public_key: &[u8; 32], message: &[u8], signature: &[u8]) -> bool {
    let Ok(key) = VerifyingKey::from_bytes(public_key) else {
        return false;
    };
    let Ok(signature) = Signature::from_slice(signature) else {
        return false;
    };
    key.verify(message, &signature).is_ok()
}

/// The trust root a CLI build embeds (section 7.4, S02): the registry's origin, its UUID and
/// its Ed25519 public key. Nothing a project or a catalog says can change it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Root {
    pub origin: String,
    pub registry_id: String,
    pub public_key: [u8; 32],
    /// Whether the registry may list a release that no second person reviewed.
    pub review: ReviewPolicy,
}

impl Root {
    /// The SHA-256 of the raw 32-byte public key, in lowercase hex.
    pub fn key_id(&self) -> String {
        sha256_hex(&self.public_key)
    }

    /// Where a can's file is fetched: at the registry's own host, by the path of the URL that its signed record or its
    /// proof report gives. A record's URL never changes ([`can_fact_of`]), so one made before the registry moved names
    /// the host it had then. The file's digest says that it is the right one.
    pub fn can_url(&self, recorded: &str) -> String {
        let after_scheme = |url: &'_ str| url.find("://").map_or(0, |at| at + 3);
        let host_end = |url: &'_ str| url[after_scheme(url)..].find('/').map_or(url.len(), |at| after_scheme(url) + at);
        format!("{}{}", &self.origin[..host_end(&self.origin)], &recorded[host_end(recorded)..])
    }

    /// Checks that the root is well formed.
    pub fn validate(&self) -> std::result::Result<(), String> {
        schema::parse_https_url(&self.origin).map_err(|e| format!("trust root origin: {e}"))?;
        if !schema::is_uuid(&self.registry_id) {
            return Err(format!("trust root registry id {:?} is not a lowercase UUID", self.registry_id));
        }
        Ok(())
    }
}

fn status_of(s: schema::Status) -> Status {
    match s {
        schema::Status::Active => Status::Active,
        schema::Status::Yanked => Status::Yanked,
        schema::Status::Revoked => Status::Revoked,
    }
}

/// The model's status of a catalog status, for [`Use::Locked`].
pub fn locked_state(s: schema::Status) -> Status {
    status_of(s)
}

/// The SHA-256 of the canonical JSON of a record without the fields that may change: the
/// record's immutable identity.
pub(crate) fn immutable_digest(v: Value, mutable: &[&str]) -> std::result::Result<String, schema::Error> {
    let Value::Object(members) = v else { unreachable!("a record is an object") };
    let kept = Value::Object(members.into_iter().filter(|m| !mutable.contains(&m.name.as_str())).collect());
    Ok(sha256_hex(&schema::canonical(&kept)?))
}

/// The decision's facts about a toolchain record. Its status and notes may change; every other
/// field is immutable.
pub fn toolchain_fact_of(r: &ToolchainRecord) -> std::result::Result<ToolchainFact, schema::Error> {
    Ok(ToolchainFact { id: r.id.clone(), immutable: immutable_digest(r.value(), &["status", "notes"])?, status: status_of(r.status) })
}

/// The decision's facts about a release record. Its state, reason, supported toolchains and proof
/// reports may change; every other field is immutable.
pub fn can_fact_of(r: &CanRecord) -> std::result::Result<CanFact, schema::Error> {
    let immutable = immutable_digest(r.value(), &["state", "reason", "supportedToolchains", "proofReportSha256ByToolchain", "proofReportUrlByToolchain"])?;
    Ok(CanFact {
        name: r.name.clone(),
        version: r.version.clone(),
        immutable,
        reviewed: r.reviewed,
        state: status_of(r.state),
        supported: r.supported_toolchains.clone(),
        reports: r.proof_report_sha256_by_toolchain.iter().map(|(id, digest)| report_of(id, digest, &r.proof_report_url_by_toolchain[id])).collect(),
    })
}

/// The decision's fact of one proof report: its toolchain, with its digest and URL.
pub fn report_of(toolchain: &str, digest: &str, url: &str) -> Report {
    Report { toolchain: toolchain.to_string(), value: format!("{digest} {url}") }
}

/// The decision's facts about a parsed payload.
pub fn snapshot_of(p: &Payload, payload: &[u8]) -> std::result::Result<Snapshot, schema::Error> {
    Ok(Snapshot {
        sequence: p.sequence,
        payload_hash: payload_hash(payload),
        previous_hash: p.previous_payload_sha256.clone(),
        toolchains: p.toolchains.iter().map(toolchain_fact_of).collect::<std::result::Result<_, _>>()?,
        cans: p.cans.iter().map(can_fact_of).collect::<std::result::Result<_, _>>()?,
    })
}

/// An accepted catalog: its envelope's bytes, its payload's bytes, what it says, and the platform list that was
/// taken with it. An earlier snapshot that a lock names has none, nor has a catalog that a rack from before the
/// first list took.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Catalog {
    pub envelope: Vec<u8>,
    pub payload: Vec<u8>,
    /// The payload, and in it the releases and owners of the list of cans beside it, which a client reads as one with it
    /// (the model's `whole`): what the payload's bytes list alone is what older racks read.
    pub parsed: Payload,
    /// The platform list, and in it the proofs of the list of cans.
    pub platforms: Option<Platforms>,
    /// The releases of the list of cans that need a later rack than this one, which knows nothing more of them.
    pub later: Vec<Need>,
}

/// A proof report that the registry signed for: its digest, and its address as it was recorded.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PublishedReport<'a> {
    pub sha256: &'a str,
    pub url: &'a str,
}

/// Where the registry says that a release's proofs passed with one toolchain.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Proved<'a> {
    /// The report for the platform that was asked for; none when its proofs are not published there.
    pub here: Option<PublishedReport<'a>>,
    /// Every platform that it has a report for, Linux first and the others as the list has them.
    pub platforms: Vec<&'a str>,
}

/// Checks an envelope's form, key and signature, and parses its payload when the signature
/// holds. It returns the candidate's facts and, when its signature verified, the parsed
/// catalog.
pub fn examine(root: &Root, envelope: &[u8]) -> Result<(Candidate, Option<Catalog>)> {
    let env = Envelope::parse(envelope).map_err(|e| Error::wrap(Code::Integrity, e, "the catalog envelope is malformed"))?;
    let key_matches = env.key_id == root.key_id();
    let signature_valid = verify_signature(&root.public_key, &env.payload, &env.signature);
    let empty = Snapshot { sequence: 0, payload_hash: String::new(), previous_hash: None, toolchains: vec![], cans: vec![] };
    if !key_matches || !signature_valid {
        // The model refuses on these facts alone, whatever the payload says.
        let c = Candidate { key_matches, signature_valid, registry_matches: false, review_optional: false, issued_at: 0, snapshot: empty };
        return Ok((c, None));
    }
    let p = Payload::parse(&env.payload).map_err(|e| Error::wrap(Code::Integrity, e, "the signed catalog payload is malformed"))?;
    let snapshot = snapshot_of(&p, &env.payload).map_err(|e| Error::wrap(Code::Internal, e, "cannot compute the catalog's records"))?;
    let c = Candidate {
        key_matches,
        signature_valid,
        registry_matches: p.registry_id == root.registry_id,
        review_optional: root.review == ReviewPolicy::Optional,
        issued_at: p.issued_at.unix(),
        snapshot,
    };
    Ok((c, Some(Catalog { envelope: envelope.to_vec(), payload: env.payload, parsed: p, platforms: None, later: vec![] })))
}

/// The failure code of a refusal (section 8.1): authenticity failures are SIGNATURE, and the rest
/// INTEGRITY. Both exit with status 4.
pub fn code_of(r: Reason) -> Code {
    match r {
        Reason::WrongKey | Reason::BadSignature | Reason::WrongRegistry => Code::Signature,
        _ => Code::Integrity,
    }
}

impl Catalog {
    /// Reads the list of cans beside this catalog as one with it.
    fn join(&mut self, list: Cans) {
        self.parsed.join(&list);
        self.later.extend(list.later().cloned());
        if let Some(p) = &mut self.platforms {
            p.proofs.extend(list.proofs);
        }
    }

    /// Whether the catalog, with the list of cans if it was read, has a release.
    pub fn lists(&self, name: &str, version: &str) -> bool {
        self.parsed.cans.iter().any(|r| r.name == name && names_release(version, &r.version))
    }

    /// What to tell of a release that a request names, or of any release of the can where it names none, when that needs a later rack.
    pub fn needs_later_rack(&self, name: &str, version: Option<&str>) -> Option<Error> {
        let named = |n: &&Need| n.name == name && version.is_none_or(|v| names_release(v, &n.version));
        let n = self.later.iter().rev().find(named)?;
        Some(Error::new(Code::Resolution, n.told()).with("can", format!("{}@{}", n.name, n.version)).with("rack", n.rack.as_str()))
    }

    /// What a user is told of a catalog that is old at `now` ([`old`]): its age, and what rack
    /// cannot know by it. Nothing is refused for it. `None` when it is not old.
    pub fn age_warning(&self, now: Time) -> Option<String> {
        let issued = self.parsed.issued_at;
        old(issued.unix(), now.unix()).then(|| {
            format!(
                "catalog {} is {} days old (issued {}), and rack has seen no newer one: it cannot refuse what was revoked or yanked since",
                self.parsed.sequence,
                (now.unix() - issued.unix()) / (24 * 60 * 60),
                schema::format_time(issued)
            )
        })
    }

    fn toolchain(&self, id: &str) -> Option<&ToolchainRecord> {
        self.parsed.toolchains.iter().rev().find(|r| r.id == id)
    }

    fn file(&self, id: &str, platform: &str) -> Option<&PlatformFile> {
        self.platforms.as_ref().and_then(|p| p.file(id, platform))
    }

    /// How a toolchain stands on `platform`: as the catalog says, or worse where its file there is withdrawn
    /// alone. `None` when the catalog does not list it.
    pub fn toolchain_status(&self, id: &str, platform: &str) -> Option<schema::Status> {
        let whole = self.toolchain(id)?.status;
        Some(self.file(id, platform).map_or(whole, |f| if worse(status_of(whole), status_of(f.status)) == status_of(whole) { whole } else { f.status }))
    }

    /// Applies the use policy ([`usable`]) to a toolchain of the catalog on `platform`, where its file may be
    /// withdrawn alone ([`file_use`]). It returns a warning when a yanked toolchain is used from a lock made
    /// while it was active, and a failure when the toolchain may not be used: REVOKED, YANKED, or
    /// TOOLCHAIN_MISSING when the catalog does not list it. Whether there is a file to install is
    /// [`Catalog::toolchain_file`]'s to say: one that is installed needs none.
    pub fn use_toolchain(&self, id: &str, platform: &str, use_: Use) -> Result<Option<String>> {
        let toolchain = self.toolchain(id).map(|r| status_of(r.status));
        let file = self.file(id, platform).map(|f| (status_of(f.status), f.notes.as_str()));
        let whole = usable(toolchain, use_);
        let verdict = match file {
            Some((file, _)) if toolchain.is_some() => file_use(toolchain, Some(file), use_),
            _ => whole,
        };
        // What is withdrawn: the toolchain, or its file for this platform alone.
        let (what, notes) = match file {
            Some((_, notes)) if verdict != whole => (format!("toolchain {id} for {platform}"), notes),
            _ => (format!("toolchain {id}"), self.toolchain(id).map_or("", |r| r.notes.as_str())),
        };
        match verdict {
            UseVerdict::Allow => Ok(None),
            UseVerdict::AllowWithWarning => Ok(Some(format!("{what} is yanked: {notes}"))),
            UseVerdict::RejectRevoked => Err(Error::new(Code::Revoked, format!("{what} is revoked and can no longer be used")).with("toolchain", id)),
            UseVerdict::RejectYanked => Err(Error::new(Code::Yanked, format!("{what} is yanked: choose another toolchain")).with("toolchain", id)),
            UseVerdict::RejectUnknown => Err(Error::new(Code::ToolchainMissing, format!("the catalog lists no toolchain {id}")).with("toolchain", id)),
        }
    }

    /// A toolchain's file for `platform`, which the platform list gives. A toolchain that is not out for it
    /// fails with TOOLCHAIN_MISSING, naming the platforms that it is out for. The file for Linux is the
    /// catalog's own, at another address: a list that gives another is refused.
    pub fn toolchain_file(&self, id: &str, platform: &str) -> Result<&PlatformFile> {
        let Some(list) = &self.platforms else {
            return Err(Error::new(Code::CacheMiss, format!("the platform list of catalog {} is not cached: go online to fetch it", self.parsed.sequence)));
        };
        let Some(file) = list.file(id, platform) else {
            let here = if platform.starts_with("macos-") { "this Mac" } else { "this computer" };
            let out: Vec<&str> = list.files.iter().filter(|f| f.toolchain == id).map(|f| f.platform.as_str()).collect();
            let elsewhere = if out.is_empty() { "It is out for no platform yet".into() } else { format!("It is out for {}", out.join(" and ")) };
            return Err(Error::new(Code::ToolchainMissing, format!("toolchain {id} is not out for {here}. {elsewhere}")).with("toolchain", id).with("platform", platform));
        };
        let own = self.toolchain(id).map_or("", |r| r.archive.sha256.as_str());
        if platform == schema::LINUX_X86_64 && file.archive.sha256 != own {
            return Err(Error::new(Code::Integrity, format!("the platform list gives toolchain {id} the archive {} for {platform}, and the catalog {own}", file.archive.sha256)).with("toolchain", id));
        }
        Ok(file)
    }

    /// Where a release's proofs passed with a toolchain, and the report for `platform`. The catalog's own
    /// record has Linux's, and the platform list beside it every other's. A release that the catalog does
    /// not list is proved nowhere.
    pub fn proved(&self, name: &str, version: &str, toolchain: &str, platform: &str) -> Proved<'_> {
        let record = self.parsed.cans.iter().find(|r| r.name == name && r.version == version);
        let linux = record.and_then(|r| {
            let (sha256, url) = (r.proof_report_sha256_by_toolchain.get(toolchain)?, r.proof_report_url_by_toolchain.get(toolchain)?);
            Some((schema::LINUX_X86_64, PublishedReport { sha256, url }))
        });
        let listed = self.platforms.iter().flat_map(|l| &l.proofs);
        let others = listed
            .filter(|p| record.is_some() && p.platform != schema::LINUX_X86_64 && (p.name.as_str(), p.version.as_str(), p.toolchain.as_str()) == (name, version, toolchain))
            .map(|p| (p.platform.as_str(), PublishedReport { sha256: &p.report_sha256, url: &p.report_url }));
        let mut proved = Proved::default();
        for (at, report) in linux.into_iter().chain(others) {
            proved.platforms.push(at);
            if at == platform {
                proved.here = Some(report);
            }
        }
        proved
    }

    /// Applies the use policy to a release of the catalog, as [`Catalog::use_toolchain`] does; an
    /// unknown release fails resolution.
    pub fn use_can(&self, name: &str, version: &str, use_: Use) -> Result<Option<String>> {
        let found = self.parsed.cans.iter().rev().find(|r| r.name == name && names_release(version, &r.version));
        let reason = found.and_then(|r| r.reason.as_deref()).unwrap_or("");
        let release = format!("{name}@{}", found.map_or(version, |r| &r.version));
        match usable(found.map(|r| status_of(r.state)), use_) {
            UseVerdict::Allow => Ok(None),
            UseVerdict::AllowWithWarning => Ok(Some(format!("{release} is yanked: {reason}"))),
            UseVerdict::RejectRevoked => Err(Error::new(Code::Revoked, format!("{release} is revoked: {reason}")).with("can", release)),
            UseVerdict::RejectYanked => Err(Error::new(Code::Yanked, format!("{release} is yanked: {reason}")).with("can", release)),
            UseVerdict::RejectUnknown => Err(self.needs_later_rack(name, Some(version)).unwrap_or_else(|| Error::new(Code::Resolution, format!("the catalog lists no release {release}")).with("can", release))),
        }
    }
}

/// The signed lists that a registry serves beside a catalog.
#[derive(Debug, Clone, Copy)]
pub struct Lists<'a> {
    pub platforms: &'a [u8],
    pub cans: &'a [u8],
}

/// What a user's store has of a promotion list.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Kept {
    /// None was ever taken, or no catalog that it could be held to.
    None,
    Taken(Box<Promoted>),
    /// A newer rack took it, and this one does not understand it: why.
    NeedsNewerRack(String),
}

/// The trust state of one user (section 7.6): the highest accepted catalog in
/// trust-state.json, every accepted envelope in catalog/<sequence>.json, and the platform list and list of cans taken
/// with it in platforms/<sequence>.json and cans/<sequence>.json, and the newest promotion list in promotions.json, under one
/// transaction lock.
#[derive(Debug, Clone)]
pub struct Store {
    pub root: Root,
    /// `$XDG_CACHE_HOME/rattlerack`.
    pub dir: PathBuf,
    /// How long an operation waits for another's lock.
    pub lock_wait: Duration,
}

/// The trusted catalog, with the lists taken with it, and the facts of each.
struct Trusted {
    catalog: Catalog,
    snapshot: Snapshot,
    listing: Option<PlatformListing>,
    cans: Option<CansListing>,
}

fn refused(reason: Reason) -> Error {
    Error::new(code_of(reason), format!("catalog refused: {reason}"))
}

/// How long an operation waits for another's lock unless its store says otherwise.
pub const DEFAULT_LOCK_WAIT: Duration = Duration::from_secs(5 * 60);

fn read_optional(path: &Path) -> Result<Option<Vec<u8>>> {
    match fs::read(path) {
        Ok(data) => Ok(Some(data)),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(Error::wrap(Code::Io, e, format!("cannot read {}", path.display()))),
    }
}

impl Store {
    /// The store of `root`'s trust state in `dir`.
    pub fn new(root: Root, dir: PathBuf) -> Store {
        Store { root, dir, lock_wait: DEFAULT_LOCK_WAIT }
    }

    fn state_path(&self) -> PathBuf {
        self.dir.join("trust-state.json")
    }

    /// Where the accepted envelope of sequence `seq` is kept.
    pub fn catalog_path(&self, seq: i64) -> PathBuf {
        self.dir.join("catalog").join(format!("{seq}.json"))
    }

    /// Where the platform list taken with the catalog of sequence `seq` is kept.
    pub fn platforms_path(&self, seq: i64) -> PathBuf {
        self.dir.join("platforms").join(format!("{seq}.json"))
    }

    /// Where the list of cans taken with the catalog of sequence `seq` is kept.
    pub fn cans_path(&self, seq: i64) -> PathBuf {
        self.dir.join("cans").join(format!("{seq}.json"))
    }

    /// Where the newest promotion list taken is kept.
    pub fn promotions_path(&self) -> PathBuf {
        self.dir.join("promotions.json")
    }

    /// Takes the store's transaction lock, which its holder releases by dropping it, on
    /// every path out of an operation.
    fn lock(&self) -> Result<rack_project::Lock> {
        rack_project::ensure_private_dir(&self.dir)?;
        rack_project::acquire(&self.dir.join("trust.lock"), Some(self.lock_wait))
    }

    /// Reads the trust state, verifies the envelope it holds again, and returns its catalog
    /// with the platform list taken with it, and the facts of both; none when there is none.
    fn trusted(&self) -> Result<Option<Trusted>> {
        let path = self.state_path();
        let Some(data) = read_optional(&path)? else {
            return Ok(None);
        };
        let damaged = |e: schema::Error| Error::wrap(Code::Io, e, format!("{} is damaged", path.display()));
        let state = TrustState::parse(&data).map_err(damaged)?;
        let envelope = schema::canonical(&state.envelope.value()).map_err(damaged)?;
        let refused = || {
            Error::new(
                Code::Io,
                format!("{} does not hold a catalog this rack trusts: remove it to authenticate the latest catalog afresh", path.display()),
            )
        };
        let Ok((c, Some(mut cat))) = examine(&self.root, &envelope) else {
            return Err(refused());
        };
        if !c.registry_matches
            || state.registry_id != self.root.registry_id
            || state.sequence != c.snapshot.sequence
            || state.payload_sha256 != c.snapshot.payload_hash
        {
            return Err(refused());
        }
        let path = self.platforms_path(state.sequence);
        let listing = match read_optional(&path)? {
            None => None,
            Some(list) => {
                let (list, listing) = accept_platforms(&self.root, &list, &c.snapshot, None)
                    .map_err(|e| Error::wrap(Code::Io, e, format!("{} is not the platform list of the catalog this rack trusts: remove it to fetch it afresh", path.display())))?;
                cat.platforms = Some(list);
                Some(listing)
            }
        };
        let path = self.cans_path(state.sequence);
        // A catalog that a rack from before the first list of cans took has none until it is fetched again.
        let cans = match (&listing, read_optional(&path)?) {
            (Some(files), Some(list)) => {
                let (list, cans) = accept_cans(&self.root, &list, &c.snapshot, &cat.parsed.owners, &files.files, None)
                    .map_err(|e| Error::wrap(Code::Io, e, format!("{} is not the list of cans of the catalog this rack trusts: remove it to fetch it afresh", path.display())))?;
                cat.join(list);
                Some(cans)
            }
            _ => None,
        };
        Ok(Some(Trusted { catalog: cat, snapshot: c.snapshot, listing, cans }))
    }

    /// Which lists a fetched envelope needs beside it to be accepted: those of its number, or none
    /// when it is the trusted catalog again and both are kept. An envelope that the registry's key did
    /// not sign is refused, before its number is read.
    pub fn list_wanted(&self, envelope: &[u8]) -> Result<Option<i64>> {
        let _lock = self.lock()?;
        let (c, cat) = examine(&self.root, envelope)?;
        let Some(cat) = cat else {
            let reason = if c.key_matches { Reason::BadSignature } else { Reason::WrongKey };
            return Err(refused(reason));
        };
        let kept = self.trusted()?.is_some_and(|t| t.listing.is_some() && t.cans.is_some() && t.snapshot.payload_hash == c.snapshot.payload_hash);
        Ok((!kept).then_some(cat.parsed.sequence))
    }

    /// Decides on a fetched envelope, and on the lists fetched beside it, against the trusted state at
    /// time `now`. All three are taken and recorded, or none: on refusal nothing changes, and the reason is
    /// returned as a failure with its code. Only the trusted catalog again, whose lists are kept
    /// ([`Store::list_wanted`]), needs none.
    pub fn accept(&self, envelope: &[u8], lists: Option<Lists>, now: Time) -> Result<Catalog> {
        let _lock = self.lock()?;
        let (prior, listed, cans_listed, kept) = match self.trusted()? {
            Some(t) => {
                let whole = t.listing.is_some() && t.cans.is_some();
                (Some(t.snapshot), t.listing, t.cans, whole.then_some(t.catalog))
            }
            None => (None, None, None, None),
        };
        let (c, cat) = examine(&self.root, envelope)?;
        if let Verdict::Reject(reason) = decide(prior.as_ref(), &c, now.unix()) {
            let mut e = refused(reason);
            if let Some(cat) = &cat {
                e = e.with("sequence", cat.parsed.sequence);
            }
            if let Some(p) = &prior {
                e = e.with("trustedSequence", p.sequence);
            }
            return Err(e);
        }
        let mut cat = cat.expect("an accepted catalog's signature verified");
        let again = prior.is_some_and(|p| p.sequence == cat.parsed.sequence);
        match lists {
            Some(lists) => {
                let (platforms, files) = accept_platforms(&self.root, lists.platforms, &c.snapshot, listed.as_ref())?;
                let (cans, _) = accept_cans(&self.root, lists.cans, &c.snapshot, &cat.parsed.owners, &files.files, cans_listed.as_ref())?;
                // Kept first: a rack that ends here leaves the trusted catalog as it was.
                self.keep(&self.platforms_path(cat.parsed.sequence), lists.platforms)?;
                self.keep(&self.cans_path(cat.parsed.sequence), lists.cans)?;
                cat.platforms = Some(platforms);
                cat.join(cans);
            }
            None => cat = kept.filter(|_| again).ok_or_else(|| Error::new(Code::Internal, format!("catalog {} was given without the lists beside it", cat.parsed.sequence)))?,
        }
        if !again {
            self.record(&cat)?;
        }
        Ok(cat)
    }

    /// Writes the signed `envelope` at `path`, which names its sequence, unless the same bytes are there;
    /// another envelope there is an error.
    fn keep(&self, path: &Path, envelope: &[u8]) -> Result<()> {
        rack_project::ensure_private_dir(path.parent().expect("an envelope is kept in a folder"))?;
        match read_optional(path)? {
            Some(existing) if existing != envelope => Err(Error::new(Code::Io, format!("{} already holds another envelope for its number", path.display()))),
            Some(_) => Ok(()),
            None => rack_project::write_file_atomic(path, envelope, 0o600),
        }
    }

    /// Stores an accepted catalog: its envelope by sequence, then the trust state that names
    /// it.
    fn record(&self, cat: &Catalog) -> Result<()> {
        self.keep(&self.catalog_path(cat.parsed.sequence), &cat.envelope)?;
        let env = Envelope::parse(&cat.envelope).map_err(|e| Error::wrap(Code::Internal, e, "an accepted envelope does not parse"))?;
        let state = TrustState {
            registry_id: cat.parsed.registry_id.clone(),
            sequence: cat.parsed.sequence,
            payload_sha256: payload_hash(&cat.payload),
            envelope: env,
        };
        let data = schema::canonical(&state.value()).map_err(|e| Error::wrap(Code::Internal, e, "cannot write the trust state"))?;
        rack_project::write_file_atomic(&self.state_path(), &data, 0o600)
    }

    /// The newest promotion list that was taken, as `client` reads it, held again to the key and to the trusted catalog.
    pub fn promoted(&self, client: &Client) -> Result<Kept> {
        let _lock = self.lock()?;
        match self.for_promotions()? {
            Some(at_hand) => self.kept_promotions(&at_hand, client),
            None => Ok(Kept::None),
        }
    }

    /// Takes a fetched promotion list as `client` does, decided on with the trusted catalog and its platform list and against the newest one
    /// taken, and keeps it in that one's place. On refusal nothing changes.
    pub fn accept_promotions(&self, envelope: &[u8], client: &Client) -> Result<Promoted> {
        let _lock = self.lock()?;
        let at_hand = self.for_promotions()?.ok_or_else(|| Error::new(Code::CacheMiss, "no trusted catalog with its platform list is cached: run online once to fetch one"))?;
        let prior = match self.kept_promotions(&at_hand, client)? {
            Kept::None => None,
            Kept::Taken(prior) => Some(prior.listing),
            // Whether the fetched one goes back behind it cannot be told.
            Kept::NeedsNewerRack(why) => return Err(Error::new(Code::Integrity, format!("the promotion list that is kept is of a newer rack: {why}"))),
        };
        let taken = take_promotions(&self.root, envelope, &at_hand.0, &at_hand.1, client, prior.as_ref()).map_err(|r| r.error)?;
        if prior.is_none_or(|p| p.number != taken.listing.number) {
            rack_project::write_file_atomic(&self.promotions_path(), envelope, 0o600)?;
        }
        Ok(taken)
    }

    /// The facts of the trusted catalog and of its platform list, which a promotion list is held to; none where there is no such catalog.
    fn for_promotions(&self) -> Result<Option<(Snapshot, Vec<FileFact>)>> {
        Ok(self.trusted()?.and_then(|t| Some((t.snapshot, t.listing?.files))))
    }

    fn kept_promotions(&self, (snapshot, files): &(Snapshot, Vec<FileFact>), client: &Client) -> Result<Kept> {
        let path = self.promotions_path();
        let Some(envelope) = read_optional(&path)? else { return Ok(Kept::None) };
        match take_promotions(&self.root, &envelope, snapshot, files, client, None) {
            Ok(kept) => Ok(Kept::Taken(Box::new(kept))),
            // Nothing is wrong with it.
            Err(r) if r.reason == Some(PromotionReason::NeedsNewerRack) => Ok(Kept::NeedsNewerRack(r.error.to_string())),
            Err(r) => Err(Error::wrap(Code::Io, r.error, format!("{} is not a promotion list this rack trusts: remove it to fetch it afresh", path.display()))),
        }
    }

    /// The trusted catalog for an explicitly offline operation, which must exist (S03), whatever
    /// its age. Offline, rack cannot learn of revocations newer than this catalog.
    pub fn current(&self) -> Result<Catalog> {
        let _lock = self.lock()?;
        let Some(trusted) = self.trusted()? else {
            return Err(Error::new(Code::CacheMiss, "no trusted catalog is cached: run online once to fetch one"));
        };
        Ok(trusted.catalog)
    }

    /// The cached signed snapshot of sequence `seq` that a lock names by its payload's digest
    /// (sections 7.5 and S03): its envelope must be signed with the root's key for its
    /// registry, and its payload must have that digest. Its age does not matter; the
    /// latest catalog's states apply to what it lists. It fails with CACHE_MISS when the
    /// snapshot is not cached.
    pub fn snapshot(&self, seq: i64, payload_sha256: &str) -> Result<Catalog> {
        let _lock = self.lock()?;
        let path = self.catalog_path(seq);
        let Some(envelope) = read_optional(&path)? else {
            return Err(Error::new(Code::CacheMiss, format!("catalog snapshot {seq} is not cached: go online to fetch it")).with("sequence", seq));
        };
        let cat = self.verify_snapshot(&envelope, seq, payload_sha256)?;
        Ok(cat)
    }

    /// Verifies a fetched historical snapshot as [`Store::snapshot`] does and caches it by its
    /// sequence.
    pub fn record_snapshot(&self, envelope: &[u8], seq: i64, payload_sha256: &str) -> Result<Catalog> {
        let _lock = self.lock()?;
        let cat = self.verify_snapshot(envelope, seq, payload_sha256)?;
        self.keep(&self.catalog_path(seq), envelope)?;
        Ok(cat)
    }

    /// Adds to an earlier snapshot, which a lock names, the list of cans that stood beside it: the fetched one, which is
    /// then kept, or the one that is kept. It says whether there was one.
    pub fn join_snapshot(&self, cat: &mut Catalog, fetched: Option<&[u8]>) -> Result<bool> {
        let _lock = self.lock()?;
        let path = self.cans_path(cat.parsed.sequence);
        let kept = if fetched.is_some() { None } else { read_optional(&path)? };
        let Some(envelope) = fetched.or(kept.as_deref()) else { return Ok(false) };
        let list = cans_beside(&self.root, envelope, cat.parsed.sequence, &payload_hash(&cat.payload))?;
        if fetched.is_some() {
            self.keep(&path, envelope)?;
        }
        cat.join(list);
        Ok(true)
    }

    fn verify_snapshot(&self, envelope: &[u8], seq: i64, payload_sha256: &str) -> Result<Catalog> {
        let (c, cat) = examine(&self.root, envelope)?;
        if !c.key_matches {
            return Err(Error::new(Code::Signature, format!("catalog snapshot {seq} is not signed with this rack's registry key")));
        }
        if !c.signature_valid {
            return Err(Error::new(Code::Signature, format!("catalog snapshot {seq} has an invalid signature")));
        }
        let cat = cat.expect("a verified signature yields the catalog");
        if !c.registry_matches {
            return Err(Error::new(Code::Signature, format!("catalog snapshot {seq} is another registry's")));
        }
        if cat.parsed.sequence != seq {
            return Err(Error::new(Code::Integrity, format!("catalog snapshot {seq} holds sequence {}", cat.parsed.sequence)));
        }
        let digest = payload_hash(&cat.payload);
        if digest != payload_sha256 {
            return Err(Error::new(
                Code::Integrity,
                format!("catalog snapshot {seq} is not the one the lock names: its payload's digest is {digest}, not {payload_sha256}"),
            )
            .with("sequence", seq));
        }
        Ok(cat)
    }
}
