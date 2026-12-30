//! The registry's append-only ledger of events, `release/catalog-state/ledger/NNNNNN.json`.

use crate::licence::check_licence;
use crate::canonical::canonical;
use crate::documents::{CanRecord, ToolchainRecord, Status, check_status, MAX_REASON_CHARACTERS};
use crate::encode::{m, nullable};
use crate::fields::*;
use crate::json::{MAX_SAFE_INTEGER, Mode, Value, parse};
use crate::platforms::{PlatformFile, PlatformProof, check_platform};
use crate::publish::Review;
use crate::time::{Time, format_time};
use crate::Error;

/// The bound on one event of the registry's ledger.
pub const MAX_LEDGER_EVENT_BYTES: usize = 256 << 10;

/// The kinds of change a ledger event makes (the Lean model's events,
/// `formal/RackFormal/Ledger.lean`).
pub const CHANGE_ADD_TOOLCHAIN: &str = "add-toolchain";
pub const CHANGE_SET_TOOLCHAIN: &str = "set-toolchain";
pub const CHANGE_PUBLISH: &str = "publish";
pub const CHANGE_ATTEST: &str = "attest";
pub const CHANGE_SET_RELEASE: &str = "set-release";
pub const CHANGE_SET_OWNER: &str = "set-owner";
/// The kinds that change the platform list (`formal/RackFormal/Platforms.lean`).
pub const CHANGE_ADD_FILE: &str = "add-platform-file";
pub const CHANGE_SET_FILE: &str = "set-platform-file";
pub const CHANGE_PROVE: &str = "prove-on-platform";

/// One file of the ledger: its index from 1, the SHA-256 of the previous event's file (none
/// for the first), when it was made, and the change.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LedgerEvent {
    pub index: i64,
    pub previous_sha256: Option<String>,
    pub at: Time,
    pub change: Change,
}

/// What an event changes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Change {
    /// A new toolchain record.
    AddToolchain(ToolchainRecord),
    /// A toolchain's new status, and why.
    SetToolchain { id: String, status: Status, reason: String },
    /// A release record and its review.
    Publish { release: CanRecord, review: Review },
    /// A release's record with one more checked toolchain, and its review.
    Attest { release: CanRecord, review: Review },
    /// A release's new state, and why.
    SetRelease { name: String, version: String, status: Status, reason: String },
    /// A can's new owner, and why.
    SetOwner { name: String, owner: String, reason: String },
    /// A toolchain's file for a platform.
    AddFile(PlatformFile),
    /// The new status of a toolchain's file for a platform, and why.
    SetFile { toolchain: String, platform: String, status: Status, reason: String },
    /// That a release's proofs passed on a platform.
    Prove(PlatformProof),
}

impl Change {
    /// The change's kind, as the ledger spells it.
    pub fn kind(&self) -> &'static str {
        match self {
            Change::AddToolchain(_) => CHANGE_ADD_TOOLCHAIN,
            Change::SetToolchain { .. } => CHANGE_SET_TOOLCHAIN,
            Change::Publish { .. } => CHANGE_PUBLISH,
            Change::Attest { .. } => CHANGE_ATTEST,
            Change::SetRelease { .. } => CHANGE_SET_RELEASE,
            Change::SetOwner { .. } => CHANGE_SET_OWNER,
            Change::AddFile(_) => CHANGE_ADD_FILE,
            Change::SetFile { .. } => CHANGE_SET_FILE,
            Change::Prove(_) => CHANGE_PROVE,
        }
    }

    fn read(o: &mut Object) -> Result<Change, Error> {
        const KINDS: &[&str] =
            &[CHANGE_ADD_TOOLCHAIN, CHANGE_SET_TOOLCHAIN, CHANGE_PUBLISH, CHANGE_ATTEST, CHANGE_SET_RELEASE, CHANGE_SET_OWNER, CHANGE_ADD_FILE, CHANGE_SET_FILE, CHANGE_PROVE];
        let kind = o.string("kind", &one_of(KINDS))?;
        let reason = |o: &mut Object| o.string("reason", &bounded_text(1, MAX_REASON_CHARACTERS));
        let change = match kind.as_str() {
            CHANGE_ADD_TOOLCHAIN => {
                let (v, path) = o.field("record")?;
                Change::AddToolchain(ToolchainRecord::read(v, &path)?)
            }
            CHANGE_SET_TOOLCHAIN => {
                let id = o.string("id", &check_version)?;
                let status = Status::of(&o.string("status", &check_status)?);
                Change::SetToolchain { id, status, reason: reason(o)? }
            }
            CHANGE_PUBLISH | CHANGE_ATTEST => {
                let (v, path) = o.field("record")?;
                let release = CanRecord::read(v, &path, &check_licence)?;
                let mut ro = o.object("review")?;
                ro.schema_version()?;
                let review = Review::read(&mut ro)?;
                ro.done()?;
                if kind == CHANGE_PUBLISH { Change::Publish { release, review } } else { Change::Attest { release, review } }
            }
            CHANGE_SET_RELEASE => {
                let name = o.string("name", &check_can_name)?;
                let version = o.string("version", &check_can_version)?;
                let status = Status::of(&o.string("status", &check_status)?);
                Change::SetRelease { name, version, status, reason: reason(o)? }
            }
            CHANGE_ADD_FILE => {
                let (v, path) = o.field("record")?;
                Change::AddFile(PlatformFile::read(v, &path)?)
            }
            CHANGE_SET_FILE => {
                let toolchain = o.string("toolchain", &check_version)?;
                let platform = o.string("platform", &check_platform)?;
                let status = Status::of(&o.string("status", &check_status)?);
                Change::SetFile { toolchain, platform, status, reason: reason(o)? }
            }
            CHANGE_PROVE => {
                let (v, path) = o.field("record")?;
                Change::Prove(PlatformProof::read(v, &path)?)
            }
            _ => {
                let name = o.string("name", &check_can_name)?;
                let owner = o.string("owner", &check_login)?;
                Change::SetOwner { name, owner, reason: reason(o)? }
            }
        };
        o.done()?;
        Ok(change)
    }

    /// The change as a JSON value.
    pub fn value(&self) -> Value {
        let mut members = vec![m("kind", Value::str(self.kind()))];
        match self {
            Change::AddToolchain(record) => members.push(m("record", record.value())),
            Change::SetToolchain { id, status, reason } => {
                members.extend([m("id", Value::str(id)), m("status", Value::str(status.as_str())), m("reason", Value::str(reason))]);
            }
            Change::Publish { release, review } | Change::Attest { release, review } => {
                members.extend([m("record", release.value()), m("review", review.value())]);
            }
            Change::SetRelease { name, version, status, reason } => members.extend([
                m("name", Value::str(name)),
                m("version", Value::str(version)),
                m("status", Value::str(status.as_str())),
                m("reason", Value::str(reason)),
            ]),
            Change::SetOwner { name, owner, reason } => {
                members.extend([m("name", Value::str(name)), m("owner", Value::str(owner)), m("reason", Value::str(reason))]);
            }
            Change::AddFile(record) => members.push(m("record", record.value())),
            Change::SetFile { toolchain, platform, status, reason } => members.extend([
                m("toolchain", Value::str(toolchain)),
                m("platform", Value::str(platform)),
                m("status", Value::str(status.as_str())),
                m("reason", Value::str(reason)),
            ]),
            Change::Prove(record) => members.push(m("record", record.value())),
        }
        Value::obj(members)
    }
}

impl LedgerEvent {
    /// Reads and validates one ledger event, which must be in RFC 8785 canonical form.
    pub fn parse(data: &[u8]) -> Result<LedgerEvent, Error> {
        must_be_canonical(data, MAX_LEDGER_EVENT_BYTES)?;
        let v = parse(data, Mode::Strict, MAX_LEDGER_EVENT_BYTES)?;
        let mut o = as_object(&v, "")?;
        o.schema_version()?;
        let index = o.integer("index", 1, MAX_SAFE_INTEGER)?;
        let previous_sha256 = o.nullable_string("previousSha256", &check_digest)?;
        match (index, &previous_sha256) {
            (1, Some(_)) => return Err(field_error("previousSha256", "must be null for the first event")),
            (2.., None) => return Err(field_error("previousSha256", "is required after the first event")),
            _ => {}
        }
        let at = o.time("at")?;
        let change = Change::read(&mut o.object("change")?)?;
        o.done()?;
        Ok(LedgerEvent { index, previous_sha256, at, change })
    }

    /// The event as a JSON value.
    pub fn value(&self) -> Value {
        Value::obj(vec![
            m("schema", Value::int(1)),
            m("index", Value::int(self.index)),
            m("previousSha256", nullable(&self.previous_sha256)),
            m("at", Value::str(format_time(self.at))),
            m("change", self.change.value()),
        ])
    }
}

/// Fails unless `data` is a JSON document in RFC 8785 canonical form.
fn must_be_canonical(data: &[u8], limit: usize) -> Result<(), Error> {
    let v = parse(data, Mode::Strict, limit)?;
    if canonical(&v)? != data {
        return Err(field_error("", "the document is not in RFC 8785 canonical form"));
    }
    Ok(())
}

impl ToolchainRecord {
    /// Reads and validates one toolchain record, as a release's build writes it for the ledger.
    pub fn parse(data: &[u8]) -> Result<ToolchainRecord, Error> {
        ToolchainRecord::read(&parse(data, Mode::Strict, MAX_LEDGER_EVENT_BYTES)?, "")
    }
}

impl CanRecord {
    /// Reads and validates one release record.
    pub fn parse(data: &[u8]) -> Result<CanRecord, Error> {
        CanRecord::read(&parse(data, Mode::Strict, MAX_LEDGER_EVENT_BYTES)?, "", &check_licence)
    }
}
