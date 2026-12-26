//! Which releases rack trusts: the ones its registry's charter and its manifest's signature vouch
//! for, against the roots it was built with.

use rack_failure::Code;
use rack_registrytest::{Origin, RELEASES, ReleaseLine, stand_in};
use rack_schema::Time;
use rack_transport::Cancel;

use crate::*;

/// The fixture line as a released rack reads it, through the fixture origin.
pub fn source(origin: &Origin) -> Source {
    let inputs = ReleaseLine::new().build_inputs();
    let baked = bake(&|name| inputs.get(name).cloned().unwrap_or_default()).unwrap().unwrap();
    let mut source = Source::new(parse_baked(&baked)).unwrap();
    for p in [&mut source.documents, &mut source.archives] {
        p.transport = Some(origin.server.transport());
        p.delays = vec![std::time::Duration::from_millis(10)];
    }
    source
}

pub fn version(s: &str) -> Version {
    Version::parse(s).unwrap()
}

#[test]
fn only_a_chartered_registry_and_a_signed_manifest_are_read() {
    let (origin, line) = (Origin::new(), ReleaseLine::new());
    let source = source(&origin);
    let refused = |code: Code, want: &str| {
        let e = source.newest(&Cancel::new(), Time::now()).expect_err(want);
        assert!(e.code == code && e.to_string().contains(want), "want {code} {want:?}: {} {e}", e.code);
    };
    let (charter_url, manifest_url) = (format!("{RELEASES}/charter.json"), format!("{RELEASES}/rack/manifest"));

    refused(Code::Signature, "has no charter");
    let charter = line.charter(RELEASES);
    origin.put(&charter_url, charter.clone());
    refused(Code::Signature, "has a charter without a signature");
    // Signed by roots this rack was not built with; for another registry; signed for staging, when
    // charters are prod's; and changed after it was signed.
    let put_signature = |s: Vec<u8>| origin.put(&format!("{charter_url}.sig"), s);
    put_signature(ReleaseLine::stranger().sign_charter(&charter));
    refused(Code::Signature, "the charter of https://registry.rattlerack.test/releases was refused");
    let elsewhere = line.charter("https://elsewhere.test");
    origin.put(&charter_url, elsewhere.clone());
    put_signature(line.sign_charter(&elsewhere));
    refused(Code::Signature, "is for 'https://elsewhere.test'");
    origin.put(&charter_url, charter.clone());
    put_signature(line.envelope("rattlerack-charter-sig/1", "charter_signature", &charter, "staging", 86_400, &[&line.roots[0], &line.roots[1]]));
    refused(Code::Signature, "does not chain to the charter roots");
    put_signature(line.sign_charter(&charter));
    origin.put(&charter_url, [charter, b" ".to_vec()].concat());
    refused(Code::Signature, "does not verify over its bytes");
    line.deploy_charter(&origin);

    refused(Code::Network, "no rack release is published at");
    let manifest = ReleaseLine::manifest("9.0.0", &"a".repeat(64), 10);
    origin.put(&manifest_url, manifest.clone());
    refused(Code::Signature, "has no signature");
    let serve = |signature: Vec<u8>| ReleaseLine::deploy_manifest(&origin, manifest.clone(), signature);
    let signed = |environment: &str, valid: i64, signers: &[&rack_registrytest::ReleaseKey]| line.envelope("rattlerack-manifest-sig/1", "manifest_signature", &manifest, environment, valid, signers);
    let two = [&line.roots[0], &line.roots[1]];
    serve(ReleaseLine::stranger().sign(&manifest));
    refused(Code::Signature, "the release manifest https://registry.rattlerack.test/releases/rack/manifest was refused");
    serve(signed("staging", 86_400, &two[..1]));
    refused(Code::Signature, "was refused");
    serve(signed("prod", 86_400, &two));
    refused(Code::Signature, "was refused");
    serve(signed("staging", -3600, &two));
    refused(Code::Signature, "expired");
    serve(line.sign(&ReleaseLine::manifest("9.0.1", &"a".repeat(64), 10)));
    refused(Code::Signature, "does not verify");
    serve(line.sign(&manifest));
    let newest = source.newest(&Cancel::new(), Time::now()).unwrap().unwrap();
    assert_eq!((newest.version, newest.url), (version("9.0.0"), ReleaseLine::archive_url("9.0.0")));
}

#[test]
fn a_manifest_that_is_not_racks_or_not_whole_is_refused() {
    let base: serde_json::Value = serde_json::from_slice(&ReleaseLine::manifest("9.0.0", &"a".repeat(64), 10)).unwrap();
    let read = |pointer: &str, value: serde_json::Value| {
        let mut m = base.clone();
        *m.pointer_mut(pointer).unwrap_or_else(|| panic!("no {pointer}")) = value;
        latest(m.to_string().as_bytes(), "nightly")
    };
    assert!(latest(base.to_string().as_bytes(), "nightly").unwrap().is_some());
    assert_eq!(latest(base.to_string().as_bytes(), "release").unwrap(), None, "a channel with nothing published");
    let installer = format!("/channels/nightly/versions/9.0.0/platforms/{PLATFORM}/installers/0");
    for (pointer, value, want) in [
        ("/appId", "another".into(), "is another's, not rack's"),
        ("/schemaVersion", "6.0".into(), "is of schema 6.0"),
        ("/channels/nightly/latestVersion", "9.0.1".into(), "does not list it"),
        ("/channels/nightly/latestVersion", "nine".into(), "is not a version"),
        ("/channels/nightly/versions/9.0.0/platforms", serde_json::json!({ "linux-arm64": { "installers": [] } }), &format!("is not published for {PLATFORM} (it is for linux-arm64)")),
        (&format!("{installer}/type"), "deb".into(), "without a .tar.gz archive"),
        (&format!("{installer}/sha256"), "abc".into(), "as its SHA-256"),
        (&format!("{installer}/size"), 0.into(), "is listed as 0 bytes"),
        (&format!("{installer}/size"), (21u64 << 20).into(), "a release is at most"),
    ] {
        let e = read(pointer, value).expect_err(want);
        assert!(e.code == Code::Integrity && e.to_string().contains(want), "{pointer}: {e}");
    }
    assert!(latest(b"<html>", "nightly").is_err());
}

// A document and its signature are replaced together, so neither may come from a cache.
#[test]
fn documents_are_asked_for_fresh() {
    use rack_registrytest::https::{Certificates, Server};
    use std::sync::{Arc, Mutex};
    let asked = Arc::new(Mutex::new(vec![]));
    let seen = asked.clone();
    let server = Server::start(
        Arc::new(Certificates::new(&["registry.rattlerack.test"])),
        Arc::new(move |req, w| {
            seen.lock().unwrap().push(req.headers.get("cache-control").cloned());
            w.status(404);
        }),
    );
    let origin = Origin::new();
    ReleaseLine::new().publish(&origin, "9.0.0", stand_in("9.0.0"));
    let mut source = source(&origin);
    source.documents.transport = Some(server.transport());
    source.newest(&Cancel::new(), Time::now()).unwrap_err();
    assert_eq!(*asked.lock().unwrap(), [Some("no-cache".to_string())]);
}
