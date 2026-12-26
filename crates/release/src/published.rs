//! What rack's release registry publishes, and what makes a release trusted.
//!
//! A registry is named by its anchor. `<anchor>/charter.json` says where each product's manifest
//! is, and `<anchor>/charter.json.sig` signs those exact bytes, under the `prod` label whatever
//! the registry's environment, by a release key that two of the charter roots this rack was built
//! with certified. rack's manifest is read where the charter says, with a signature beside it at
//! the same address and `.sig`, by a release key that two of this rack's roots certified for its
//! environment. Nothing in a document is believed before its signature verifies over the exact
//! bytes fetched, and an archive is still held to the SHA-256 and size the manifest gives.
//!
//! Adapted from QuickRust's src/release.rs; NOTICE records the copy.

use std::collections::BTreeMap;
use std::time::Duration;

use mg_srel::{CharterExpectation, CharterRules, CharterTrust, Formats, KindRule, LocationRule, Trust};
use rack_failure::{Code, Error, Result};
use rack_schema::Time;
use rack_transport::{Cancel, Policy};
use serde::Deserialize;

use crate::decide::Version;
use crate::line::Line;

/// rack's name in the release registry.
pub const APP_ID: &str = "rack";
/// The registry's name for the platform this rack is published for.
#[cfg(not(target_os = "macos"))]
pub const PLATFORM: &str = "linux-x86_64";
#[cfg(target_os = "macos")]
pub const PLATFORM: &str = "darwin-arm64";

const CERTIFICATE_FORMAT: &str = "rattlerack-release-key-cert/1";
const MANIFEST_ENVELOPE_FORMAT: &str = "rattlerack-manifest-sig/1";
const CHARTER_FORMAT: &str = "rattlerack-registry-charter/1";
const CHARTER_ENVELOPE_FORMAT: &str = "rattlerack-charter-sig/1";
/// The label a charter's certificate carries, whatever environment the registry is.
const CHARTER_LABEL: &str = "prod";
const MANIFEST_SCHEMA_MAJOR: &str = "5";

const MAX_CHARTER_BYTES: u64 = 64 << 10;
const MAX_SIGNATURE_BYTES: u64 = 256 << 10;
const MAX_MANIFEST_BYTES: u64 = 16 << 20;
/// The most a CLI archive may be: specification section 11's N01.
const MAX_ARCHIVE_BYTES: u64 = 20 << 20;

/// How long each request of a daily check may take, from connecting to its last byte.
const CHECK_TIMEOUT: Duration = Duration::from_secs(10);

/// Where rack's releases are read from, and how.
#[derive(Debug, Clone)]
pub struct Source {
    pub line: Line,
    /// Fetches the registry's documents.
    pub documents: Policy,
    /// Fetches an archive.
    pub archives: Policy,
}

/// One published release of rack for this platform.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Release {
    pub version: Version,
    pub url: String,
    /// Lower-case hexadecimal.
    pub sha256: String,
    pub size: u64,
}

/// The one folder a release's archive unpacks to.
pub const ARCHIVE_ROOT: &str = "rack";

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Manifest {
    schema_version: String,
    app_id: String,
    channels: BTreeMap<String, Channel>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Channel {
    latest_version: Option<String>,
    versions: BTreeMap<String, Published>,
}

#[derive(Deserialize)]
struct Published {
    platforms: BTreeMap<String, Platform>,
}

#[derive(Deserialize)]
struct Platform {
    installers: Vec<Installer>,
}

#[derive(Deserialize)]
struct Installer {
    #[serde(rename = "type")]
    kind: String,
    path: String,
    sha256: String,
    size: u64,
}

/// The newest release of `channel` in a manifest already verified, or `None` when the channel has
/// published nothing yet. A manifest that is not rack's, or whose newest release has no usable
/// archive for this platform, is an error.
pub fn latest(manifest: &[u8], channel: &str) -> Result<Option<Release>> {
    let bad = |why: String| Error::new(Code::Integrity, why);
    let manifest: Manifest = serde_json::from_slice(manifest).map_err(|e| Error::wrap(Code::Integrity, e, "the release manifest cannot be read"))?;
    if manifest.schema_version.split('.').next() != Some(MANIFEST_SCHEMA_MAJOR) {
        return Err(bad(format!("the release manifest is of schema {}; this rack reads schema {MANIFEST_SCHEMA_MAJOR}", manifest.schema_version)));
    }
    if manifest.app_id != APP_ID {
        return Err(bad(format!("the release manifest is {}'s, not {APP_ID}'s", manifest.app_id)));
    }
    let Some(channel_of) = manifest.channels.get(channel) else {
        return Err(bad(format!("the release manifest has no {channel} channel")));
    };
    let Some(name) = channel_of.latest_version.as_deref().filter(|v| !v.is_empty()) else {
        return Ok(None);
    };
    let version = Version::parse(name).map_err(|e| bad(format!("the release manifest's newest {channel} version is not a version: {e}")))?;
    let Some(release) = channel_of.versions.get(name) else {
        return Err(bad(format!("the release manifest names {name} as the newest {channel} version and does not list it")));
    };
    let Some(platform) = release.platforms.get(PLATFORM) else {
        let others: Vec<&str> = release.platforms.keys().map(String::as_str).collect();
        return Err(bad(format!("rack {name} is not published for {PLATFORM} (it is for {})", others.join(", "))));
    };
    let Some(archive) = platform.installers.iter().find(|i| i.kind == "targz") else {
        return Err(bad(format!("rack {name} for {PLATFORM} is published without a .tar.gz archive")));
    };
    if !rack_transport::is_digest(&archive.sha256) {
        return Err(bad(format!("rack {name} for {PLATFORM} carries {:?} as its SHA-256", archive.sha256)));
    }
    if archive.size == 0 || archive.size > MAX_ARCHIVE_BYTES {
        return Err(bad(format!("rack {name} for {PLATFORM} is listed as {} bytes; a release is at most {MAX_ARCHIVE_BYTES}", archive.size)));
    }
    Ok(Some(Release { version, url: archive.path.clone(), sha256: archive.sha256.clone(), size: archive.size }))
}

/// RattleRack's charters: they charter release registries only, each saying where a product's
/// manifest is.
fn charter_rules() -> CharterRules {
    let manifest = LocationRule { name: "manifest".into(), placeholders: vec!["app_id".into()] };
    CharterRules {
        format: CHARTER_FORMAT.into(),
        fields: vec![],
        kinds: vec![KindRule { name: "releases".into(), locations: vec![manifest], urls: vec![] }],
        reserved_slugs: vec!["dev".into()],
    }
}

fn trust(roots: &[String], label: &str, envelope: &str) -> Result<Trust> {
    let roots: Vec<&str> = roots.iter().map(String::as_str).collect();
    let formats = Formats { certificate: CERTIFICATE_FORMAT.into(), envelope: envelope.into() };
    Trust::new(&roots, label, formats).map_err(|e| Error::wrap(Code::Signature, e, "this rack's release roots cannot be used"))
}

impl Source {
    /// Reads the releases of `line` from its registry, and from no other host.
    pub fn new(line: Line) -> Result<Source> {
        let anchor = rack_schema::parse_https_url(&line.registry).map_err(|e| Error::new(Code::Signature, format!("this rack's release registry {:?} is not an HTTPS URL: {e}", line.registry)))?;
        let hosts = [anchor.hostname().to_string()];
        Ok(Source { documents: rack_transport::catalog_policy(&hosts), archives: rack_transport::archive_policy(&hosts), line })
    }

    /// The same source as a daily check reads it: each request is made once and bounded, since the
    /// next check is tomorrow's.
    pub fn bounded(&self) -> Source {
        let mut s = self.clone();
        s.documents.connect = CHECK_TIMEOUT;
        s.documents.deadline = CHECK_TIMEOUT;
        s.documents.delays = vec![];
        s
    }

    /// Fetches one document; `missing` says what its absence means.
    fn document(&self, cancel: &Cancel, url: &str, limit: u64, missing: Error) -> Result<Vec<u8>> {
        match rack_transport::fetch_bytes(cancel, &self.documents, url, limit) {
            Err(e) if e.details.get("status").is_some_and(|s| s == "404") => Err(missing),
            other => other,
        }
    }

    /// The newest release of this source's channel, or `None` when the channel has published
    /// nothing yet, from a manifest whose charter and signature verify at `now`.
    pub fn newest(&self, cancel: &Cancel, now: Time) -> Result<Option<Release>> {
        let anchor = &self.line.registry;
        let unix = u64::try_from(now.unix()).map_err(|_| Error::new(Code::Signature, "the clock is before 1970, so no certificate's validity can be checked"))?;
        let charters = CharterTrust { trust: trust(&self.line.charter_roots, CHARTER_LABEL, CHARTER_ENVELOPE_FORMAT)? };
        let contents = trust(&self.line.roots, &self.line.environment, MANIFEST_ENVELOPE_FORMAT)?;
        let refused = |why: String| Error::new(Code::Signature, why);

        let url = format!("{anchor}/{}", mg_srel::CHARTER_FILE);
        let charter = self.document(cancel, &url, MAX_CHARTER_BYTES, refused(format!("{anchor} has no charter ({url} is missing), so it is not a RattleRack release registry")))?;
        let url = format!("{anchor}/{}", mg_srel::CHARTER_SIG_FILE);
        let envelope = self.document(cancel, &url, MAX_SIGNATURE_BYTES, refused(format!("{anchor} has a charter without a signature ({url} is missing)")))?;
        let expect = CharterExpectation { anchor: Some(anchor), kind: "releases", environment: Some(&self.line.environment) };
        let verified = mg_srel::verify_charter(&charter, &envelope, &charters, &charter_rules(), &expect, unix)
            .map_err(|e| Error::wrap(Code::Signature, e, format!("the charter of {anchor} was refused")))?;
        let url = verified.charter.location("manifest", &[("app_id", APP_ID)]).map_err(|e| refused(format!("the charter of {anchor} does not say where rack's manifest is: {e}")))?;

        let manifest = self.document(cancel, &url, MAX_MANIFEST_BYTES, Error::new(Code::Network, format!("no rack release is published at {anchor} yet")))?;
        let signature_url = format!("{url}.sig");
        let signature = self.document(cancel, &signature_url, MAX_SIGNATURE_BYTES, refused(format!("the release manifest {url} has no signature ({signature_url} is missing), so nothing in it can be trusted")))?;
        mg_srel::verify_manifest(&signature, &manifest, &contents, unix).map_err(|e| Error::wrap(Code::Signature, e, format!("the release manifest {url} was refused")))?;
        latest(&manifest, &self.line.channel)
    }
}
