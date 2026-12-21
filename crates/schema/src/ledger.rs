//! The registry's append-only ledger of events, `release/catalog-state/ledger/NNNNNN.json`.

use crate::canonical::canonical;
use crate::documents::{PackageRecord, SdkRecord, Status, check_status, MAX_REASON_CHARACTERS};
use crate::encode::{m, nullable};
use crate::fields::*;
use crate::json::{MAX_SAFE_INTEGER, Mode, Value, parse};
use crate::publish::Review;
use crate::time::{Time, format_time};
use crate::Error;

/// The bound on one event of the registry's ledger.
pub const MAX_LEDGER_EVENT_BYTES: usize = 256 << 10;

/// The kinds of change a ledger event makes (the Lean model's events,
/// `formal/RackFormal/Ledger.lean`).
pub const CHANGE_ADD_SDK: &str = "add-sdk";
pub const CHANGE_SET_SDK: &str = "set-sdk";
pub const CHANGE_PUBLISH: &str = "publish";
pub const CHANGE_ATTEST: &str = "attest";
pub const CHANGE_SET_RELEASE: &str = "set-release";
pub const CHANGE_SET_OWNER: &str = "set-owner";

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
    /// A new SDK record.
    AddSdk(SdkRecord),
    /// An SDK's new status, and why.
    SetSdk { id: String, status: Status, reason: String },
    /// A release record and its review.
    Publish { release: PackageRecord, review: Review },
    /// A release's record with one more checked SDK, and its review.
    Attest { release: PackageRecord, review: Review },
    /// A release's new state, and why.
    SetRelease { name: String, version: String, status: Status, reason: String },
    /// A package's new owner, and why.
    SetOwner { name: String, owner: String, reason: String },
}

impl Change {
    /// The change's kind, as the ledger spells it.
    pub fn kind(&self) -> &'static str {
        match self {
            Change::AddSdk(_) => CHANGE_ADD_SDK,
            Change::SetSdk { .. } => CHANGE_SET_SDK,
            Change::Publish { .. } => CHANGE_PUBLISH,
            Change::Attest { .. } => CHANGE_ATTEST,
            Change::SetRelease { .. } => CHANGE_SET_RELEASE,
            Change::SetOwner { .. } => CHANGE_SET_OWNER,
        }
    }

    fn read(o: &mut Object) -> Result<Change, Error> {
        const KINDS: &[&str] = &[CHANGE_ADD_SDK, CHANGE_SET_SDK, CHANGE_PUBLISH, CHANGE_ATTEST, CHANGE_SET_RELEASE, CHANGE_SET_OWNER];
        let kind = o.string("kind", &one_of(KINDS))?;
        let reason = |o: &mut Object| o.string("reason", &bounded_text(1, MAX_REASON_CHARACTERS));
        let change = match kind.as_str() {
            CHANGE_ADD_SDK => {
                let (v, path) = o.field("record")?;
                Change::AddSdk(SdkRecord::read(v, &path)?)
            }
            CHANGE_SET_SDK => {
                let id = o.string("id", &check_version)?;
                let status = Status::of(&o.string("status", &check_status)?);
                Change::SetSdk { id, status, reason: reason(o)? }
            }
            CHANGE_PUBLISH | CHANGE_ATTEST => {
                let (v, path) = o.field("record")?;
                let release = PackageRecord::read(v, &path)?;
                let mut ro = o.object("review")?;
                ro.schema_version()?;
                let review = Review::read(&mut ro)?;
                ro.done()?;
                if kind == CHANGE_PUBLISH { Change::Publish { release, review } } else { Change::Attest { release, review } }
            }
            CHANGE_SET_RELEASE => {
                let name = o.string("name", &check_package_name)?;
                let version = o.string("version", &check_version)?;
                let status = Status::of(&o.string("status", &check_status)?);
                Change::SetRelease { name, version, status, reason: reason(o)? }
            }
            _ => {
                let name = o.string("name", &check_package_name)?;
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
            Change::AddSdk(record) => members.push(m("record", record.value())),
            Change::SetSdk { id, status, reason } => {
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

impl SdkRecord {
    /// Reads and validates one SDK record, as a release's build writes it for the ledger.
    pub fn parse(data: &[u8]) -> Result<SdkRecord, Error> {
        SdkRecord::read(&parse(data, Mode::Strict, MAX_LEDGER_EVENT_BYTES)?, "")
    }
}

impl PackageRecord {
    /// Reads and validates one release record.
    pub fn parse(data: &[u8]) -> Result<PackageRecord, Error> {
        PackageRecord::read(&parse(data, Mode::Strict, MAX_LEDGER_EVENT_BYTES)?, "")
    }
}
