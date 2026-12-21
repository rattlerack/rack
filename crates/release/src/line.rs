//! The release line: where a released rack's releases are published and how they are trusted.
//! `build.rs` bakes it from what the release build is given, and nothing at run time changes it:
//!
//! - `RATTLERACK_RELEASE_CHANNEL`: the channel rack is published on, `release` or `nightly`;
//! - `RATTLERACK_RELEASES_REGISTRY_URL`: the anchor of the release registry it is published in,
//!   the URL under which the registry's charter says where its manifests are;
//! - `RATTLERACK_SIGNING_ENVIRONMENT`: the environment the registry's release key is certified
//!   for, `prod` or `staging`;
//! - `RATTLERACK_ROOT_PUBKEYS`: the root public keys a release-key certificate must be signed by,
//!   comma-separated: at least three, of which two must sign;
//! - `RATTLERACK_CHARTER_ROOT_PUBKEYS`: the root public keys the registry's charter must chain
//!   to, likewise.
//!
//! The channel is what makes a build a release. A build given none is one from source, whatever
//! else is set around it: it has no release line and checks nothing. A build given a channel is
//! given the other four with it, or it fails: a rack that knew where to look for releases and not
//! how to trust them could only refuse every update or install what it cannot check.
//!
//! Adapted from QuickRust's build.rs and src/release.rs; NOTICE records the copy.

const CHANNEL: &str = "RATTLERACK_RELEASE_CHANNEL";
const REGISTRY: &str = "RATTLERACK_RELEASES_REGISTRY_URL";
const ENVIRONMENT: &str = "RATTLERACK_SIGNING_ENVIRONMENT";
const ROOTS: &str = "RATTLERACK_ROOT_PUBKEYS";
const CHARTER_ROOTS: &str = "RATTLERACK_CHARTER_ROOT_PUBKEYS";

/// What a release build is given.
pub const INPUTS: [&str; 5] = [CHANNEL, REGISTRY, ENVIRONMENT, ROOTS, CHARTER_ROOTS];

/// Two roots must sign a certificate, so fewer than three leaves none that can be lost.
const MIN_ROOTS: usize = 3;

/// What a released rack knows about its own releases.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Line {
    /// The anchor of the release registry this rack was published in.
    pub registry: String,
    /// The channel it was published on: `release` or `nightly`.
    pub channel: String,
    /// The environment a release-key certificate must be for: `prod` or `staging`.
    pub environment: String,
    /// The root keys a release-key certificate is checked against, in minisign's base64 form.
    pub roots: Vec<String>,
    /// The root keys the registry's charter must chain to.
    pub charter_roots: Vec<String>,
}

/// The release line as the build bakes it, from the build's variables: the registry, channel,
/// environment, roots and charter roots (each comma-separated), with a space between them, so
/// that it is there whole or not at all. `None` for a build from source.
pub fn bake(given: &dyn Fn(&str) -> String) -> Result<Option<String>, String> {
    let value = |name: &str| given(name).trim().to_string();
    let channel = value(CHANNEL);
    if channel.is_empty() {
        return Ok(None);
    }
    let missing: Vec<&str> = INPUTS.into_iter().filter(|n| value(n).is_empty()).collect();
    if !missing.is_empty() {
        return Err(format!("{CHANNEL} makes this a release build of rack, which is not given {}", missing.join(", ")));
    }
    if !matches!(channel.as_str(), "release" | "nightly") {
        return Err(format!("{CHANNEL} must be release or nightly, not {channel:?}"));
    }
    let registry = value(REGISTRY);
    if !registry.starts_with("https://") || registry.ends_with('/') || registry.contains(char::is_whitespace) {
        return Err(format!("{REGISTRY} must be an https URL with no trailing slash, not {registry:?}"));
    }
    let environment = value(ENVIRONMENT);
    if !matches!(environment.as_str(), "prod" | "staging") {
        return Err(format!("{ENVIRONMENT} must be prod or staging, not {environment:?}"));
    }
    let (roots, charter_roots) = (root_set(ROOTS, &value(ROOTS))?, root_set(CHARTER_ROOTS, &value(CHARTER_ROOTS))?);
    Ok(Some(format!("{registry} {channel} {environment} {roots} {charter_roots}")))
}

/// Checks the roots a variable gives, so that a mistyped one stops the build and not every
/// update of what was built.
fn root_set(name: &str, given: &str) -> Result<String, String> {
    let roots: Vec<&str> = given.split(',').map(str::trim).collect();
    for (i, root) in roots.iter().enumerate() {
        mg_srel::PublicKey::parse(root).map_err(|e| format!("{name} entry {root:?} is not a minisign public key: {e}"))?;
        if roots[..i].contains(root) {
            return Err(format!("{name} names the root {root} twice"));
        }
    }
    if roots.len() < MIN_ROOTS {
        return Err(format!("{name} has {} root(s); a certificate needs two of at least {MIN_ROOTS}", roots.len()));
    }
    Ok(roots.join(","))
}

/// Reads back what [`bake`] wrote.
pub fn parse_baked(baked: &str) -> Line {
    let parts: Vec<&str> = baked.split(' ').collect();
    let [registry, channel, environment, roots, charter_roots] = parts[..] else {
        panic!("this rack's baked release line has {} parts, not 5: {baked:?}", parts.len());
    };
    let keys = |s: &str| s.split(',').map(str::to_string).collect();
    Line { registry: registry.into(), channel: channel.into(), environment: environment.into(), roots: keys(roots), charter_roots: keys(charter_roots) }
}
