//! rack's release registry for tests: a release line of three roots and a release key they
//! certify, none of which a release trusts, and the charter, manifest and archives it signs, in
//! the form a release registry publishes them.
//!
//! The formats are written out here and not taken from the code under test, which would agree with
//! itself whatever it said. Adapted from QuickRust's tests/common/release_line.rs; NOTICE records
//! the copy.

use std::collections::BTreeMap;

use ed25519_dalek::{Signer, SigningKey};
use rack_schema::Time;
use serde_json::json;

use crate::{Entry, Origin, digest, pack};

/// The fixture release registry's anchor, a folder of the fixture origin.
pub const RELEASES: &str = "https://registry.rattlerack.test/releases";
const CHANNEL: &str = "nightly";
const ENVIRONMENT: &str = "staging";
/// The registry's name for the platform that the tests run on, for which the fixture's rack is published.
const PLATFORM: &str = if cfg!(target_os = "macos") { "darwin-arm64" } else { "linux-x86_64" };

/// An Ed25519 key with a minisign key id.
pub struct ReleaseKey(SigningKey, [u8; 8]);

impl ReleaseKey {
    /// The key made from `seed`, which its key id repeats.
    pub fn new(seed: u8) -> ReleaseKey {
        ReleaseKey(SigningKey::from_bytes(&[seed; 32]), [seed; 8])
    }

    fn id(&self) -> String {
        self.1.iter().map(|b| format!("{b:02x}")).collect()
    }

    /// The public key in minisign's form: `Ed`, the key id and the key, in base64.
    pub fn public(&self) -> String {
        rack_schema::base64::encode(&[b"Ed".as_slice(), &self.1, self.0.verifying_key().as_bytes()].concat())
    }

    fn sign(&self, bytes: &[u8]) -> String {
        rack_schema::base64::encode(&self.0.sign(bytes).to_bytes())
    }
}

/// A release line: its roots and its release key.
pub struct ReleaseLine {
    pub roots: [ReleaseKey; 3],
    pub release: ReleaseKey,
}

impl Default for ReleaseLine {
    fn default() -> ReleaseLine {
        ReleaseLine::new()
    }
}

impl ReleaseLine {
    pub fn new() -> ReleaseLine {
        ReleaseLine { roots: [1, 2, 3].map(ReleaseKey::new), release: ReleaseKey::new(9) }
    }

    /// Another line, whose keys share none with [`ReleaseLine::new`]'s.
    pub fn stranger() -> ReleaseLine {
        ReleaseLine { roots: [21, 22, 23].map(ReleaseKey::new), release: ReleaseKey::new(29) }
    }

    /// What a release build of rack is given to follow this line.
    pub fn build_inputs(&self) -> BTreeMap<&'static str, String> {
        let roots = self.roots.each_ref().map(ReleaseKey::public).join(",");
        BTreeMap::from([
            ("RATTLERACK_RELEASE_CHANNEL", CHANNEL.into()),
            ("RATTLERACK_RELEASES_REGISTRY_URL", RELEASES.into()),
            ("RATTLERACK_SIGNING_ENVIRONMENT", ENVIRONMENT.into()),
            ("RATTLERACK_ROOT_PUBKEYS", roots.clone()),
            ("RATTLERACK_CHARTER_ROOT_PUBKEYS", roots),
        ])
    }

    /// The signature file of `document`, whose signature is its member `member`: the release key
    /// certified for `environment` until `valid` seconds from now by `signers`.
    pub fn envelope(&self, format: &str, member: &str, document: &[u8], environment: &str, valid: i64, signers: &[&ReleaseKey]) -> Vec<u8> {
        let now = Time::now().unix();
        let certificate = json!({
            "format": "rattlerack-release-key-cert/1", "release_pubkey": self.release.public(), "key_id": self.release.id(),
            "environment": environment, "issued_at": now - 7200, "not_after": now + valid,
        })
        .to_string();
        let roots: Vec<_> = signers.iter().map(|k| json!({ "root_key_id": k.id(), "signature": k.sign(certificate.as_bytes()) })).collect();
        let mut envelope = json!({ "format": format, "certificates": [{ "certificate": certificate, "root_signatures": roots }] });
        envelope[member] = json!({ "key_id": self.release.id(), "signature": self.release.sign(document) });
        envelope.to_string().into_bytes()
    }

    /// `manifest` signed as a publication signs it.
    pub fn sign(&self, manifest: &[u8]) -> Vec<u8> {
        self.envelope("rattlerack-manifest-sig/1", "manifest_signature", manifest, ENVIRONMENT, 86_400, &[&self.roots[0], &self.roots[2]])
    }

    /// The registry's charter, for the registry at `anchor`.
    pub fn charter(&self, anchor: &str) -> Vec<u8> {
        json!({
            "format": "rattlerack-registry-charter/1", "anchor": anchor, "kind": "releases", "slug": "fixture-releases",
            "environment": ENVIRONMENT, "experiment": null, "locations": { "manifest": format!("{anchor}/{{app_id}}/manifest") },
            "issued_at": Time::now().unix() - 3600, "not_after": null,
        })
        .to_string()
        .into_bytes()
    }

    pub fn sign_charter(&self, charter: &[u8]) -> Vec<u8> {
        self.envelope("rattlerack-charter-sig/1", "charter_signature", charter, "prod", 86_400, &[&self.roots[0], &self.roots[1]])
    }

    /// Charters the registry on `origin`.
    pub fn deploy_charter(&self, origin: &Origin) {
        let charter = self.charter(RELEASES);
        origin.put(&format!("{RELEASES}/charter.json.sig"), self.sign_charter(&charter));
        origin.put(&format!("{RELEASES}/charter.json"), charter);
    }

    /// A release's CLI archive, whose `rack` is `executable`.
    pub fn archive(executable: Vec<u8>) -> Vec<u8> {
        pack("rack", &BTreeMap::from([("rack".to_string(), Entry::exe(executable)), ("LICENSE".to_string(), Entry::file("Apache-2.0\n"))]))
    }

    /// The URL of the archive of `version`.
    pub fn archive_url(version: &str) -> String {
        format!("{RELEASES}/rack/{CHANNEL}/{version}/rack-{version}-{PLATFORM}.tar.gz")
    }

    /// rack's manifest with `version` on the line's channel, its archive described by `sha256` and
    /// `size`, and nothing on the other channel.
    pub fn manifest(version: &str, sha256: &str, size: usize) -> Vec<u8> {
        let installer = json!({ "type": "targz", "label": "archive", "description": "", "name": format!("rack-{version}-{PLATFORM}.tar.gz"),
            "path": ReleaseLine::archive_url(version), "sha256": sha256, "size": size });
        let platforms = json!({ PLATFORM: { "label": "This platform", "description": "", "minOS": "", "installers": [installer] } });
        json!({
            "schemaVersion": "5.0", "appId": "rack", "name": "rack", "description": "", "lastUpdated": "2026-12-21T00:00:00Z",
            "channels": {
                CHANNEL: { "latestVersion": version, "versions": { version: { "publishedAt": "2026-12-21T00:00:00Z", "notesUrl": "https://example.test/notes.md", "platforms": platforms } } },
                "release": { "latestVersion": null, "versions": {} },
            },
        })
        .to_string()
        .into_bytes()
    }

    /// Serves `manifest` and its signature.
    pub fn deploy_manifest(origin: &Origin, manifest: Vec<u8>, signature: Vec<u8>) {
        origin.put(&format!("{RELEASES}/rack/manifest"), manifest);
        origin.put(&format!("{RELEASES}/rack/manifest.sig"), signature);
    }

    /// Publishes `version`, whose `rack` is `executable`: the charter, the archive, and the signed
    /// manifest naming it as the newest.
    pub fn publish(&self, origin: &Origin, version: &str, executable: Vec<u8>) {
        self.deploy_charter(origin);
        let archive = ReleaseLine::archive(executable);
        let manifest = ReleaseLine::manifest(version, &digest(&archive), archive.len());
        origin.put(&ReleaseLine::archive_url(version), archive);
        let signature = self.sign(&manifest);
        ReleaseLine::deploy_manifest(origin, manifest, signature);
    }
}

/// A stand-in `rack` that says it is `version`.
pub fn stand_in(version: &str) -> Vec<u8> {
    format!("#!/bin/sh\necho 'rack {version}'\n").into_bytes()
}
