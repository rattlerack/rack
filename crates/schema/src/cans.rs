//! The list of cans of specification section 7.4: the third signed document beside the catalog. It has the releases
//! that a rack from before it could not take, which the catalog therefore does not list, and their proofs on the
//! platforms that the catalog does not speak of. It is signed in an [`Envelope`](crate::Envelope), as the catalog is.

use std::collections::{BTreeMap, BTreeSet};

use crate::Error;
use crate::canonical::canonical;
use crate::documents::{CanRecord, MAX_CAN_RELEASES, MAX_PAYLOAD_BYTES, Payload, check_owners};
use crate::encode::{m, nullable, string_map};
use crate::fields::*;
use crate::json::{MAX_SAFE_INTEGER, Mode, Value, parse};
use crate::licence::check_licence;
use crate::platforms::{MAX_PROOFS, PlatformProof, read_proofs};

/// What the document says it is, so that it is never taken for a catalog or a platform list: one key signs all three.
const KIND: &str = "cans";

/// A list of cans, the bytes an envelope signs. It has the number of the catalog it stands beside.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Cans {
    pub registry_id: String,
    pub sequence: i64,
    pub catalog_payload_sha256: String,
    /// The releases, whose licences are held to the form of an expression alone: a newer registry may take one that this
    /// rack does not know.
    pub cans: Vec<CanRecord>,
    pub owners: BTreeMap<String, String>,
    pub proofs: Vec<PlatformProof>,
    /// The digest of the list before it; none for the first, which may stand beside any catalog.
    pub previous_payload_sha256: Option<String>,
}

impl Cans {
    /// Reads a list, which must be in RFC 8785 canonical form.
    pub fn parse(data: &[u8]) -> Result<Cans, Error> {
        let v = parse(data, Mode::Strict, MAX_PAYLOAD_BYTES)?;
        if canonical(&v)? != data {
            return Err(field_error("", "the list of cans is not in RFC 8785 canonical form"));
        }
        let mut o = as_object(&v, "")?;
        o.schema_version()?;
        o.string("kind", &one_of(&[KIND]))?;
        let registry_id = o.string("registryId", &check_uuid)?;
        let sequence = o.integer("sequence", 1, MAX_SAFE_INTEGER)?;
        let catalog_payload_sha256 = o.string("catalogPayloadSha256", &check_digest)?;
        let (values, path) = o.array("cans", MAX_CAN_RELEASES)?;
        let (mut cans, mut seen) = (Vec::new(), BTreeSet::new());
        for (i, v) in values.iter().enumerate() {
            let r = CanRecord::read(v, &index(&path, i), &check_licence)?;
            if !seen.insert((r.name.clone(), r.version.clone())) {
                return Err(field_error(&index(&path, i), format!("repeats release {}@{}", r.name, r.version)));
            }
            cans.push(r);
        }
        let owners = o.string_map("owners", Some(MAX_CAN_RELEASES), &check_can_name, &check_login)?;
        check_owners(&cans, &owners)?;
        let (values, path) = o.array("proofs", MAX_PROOFS)?;
        let proofs = read_proofs(values, &path)?;
        let previous_payload_sha256 = o.nullable_string("previousPayloadSha256", &check_digest)?;
        o.done()?;
        Ok(Cans { registry_id, sequence, catalog_payload_sha256, cans, owners, proofs, previous_payload_sha256 })
    }

    /// The list as a JSON value.
    pub fn value(&self) -> Value {
        Value::obj(vec![
            m("schema", Value::int(1)),
            m("kind", Value::str(KIND)),
            m("registryId", Value::str(&self.registry_id)),
            m("sequence", Value::int(self.sequence)),
            m("catalogPayloadSha256", Value::str(&self.catalog_payload_sha256)),
            m("cans", Value::arr(self.cans.iter().map(CanRecord::value).collect())),
            m("owners", string_map(&self.owners)),
            m("proofs", Value::arr(self.proofs.iter().map(PlatformProof::value).collect())),
            m("previousPayloadSha256", nullable(&self.previous_payload_sha256)),
        ])
    }
}

impl Payload {
    /// Adds the releases of the list beside this catalog, and their owners: what a client reads as one.
    pub fn join(&mut self, l: &Cans) {
        self.cans.extend(l.cans.iter().cloned());
        self.owners.extend(l.owners.clone());
    }
}
