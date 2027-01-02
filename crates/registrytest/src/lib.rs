//! A registry for tests: a fixture signing key that no release trusts, signed catalogs built
//! with rack's own schema and canonical encoding, toolchain and can archives packed as the
//! release packs them, and a local HTTPS origin that serves both the registry's
//! catalogs and its release registry (specification section 14); and the harness of the test binaries that run
//! the sandbox. Only tests use it.

use std::collections::BTreeMap;
use std::io::Write;
use std::path::{Path, PathBuf};

use ed25519_dalek::{Signer, SigningKey};
use rack_schema::names::ToolchainNames;
use rack_schema::{Archive, Cans, Envelope, Payload, PlatformFile, Platforms, Promotion, Promotions, ReviewPolicy, Status, Time, ToolchainBazel, ToolchainManifest, ToolchainRecord, ToolchainTools};
use rack_trust::Root;

mod harness;
pub mod https;
mod origin;
mod cans;
mod releases;

pub use harness::{Outcome, Test, run_tests};
pub use origin::{Origin, REGISTRY_HOST, TOOLCHAIN_HOST};
pub use releases::{RELEASES, ReleaseKey, ReleaseLine, stand_in};
pub use cans::{Library, OWNER, PROOF, fixtures, can_asset_url, fill_in, publish};

/// The fixture registry's UUID.
pub const REGISTRY_ID: &str = "7d4f9a2e-3c1b-4e8a-9f60-1b2c3d4e5f60";

/// The fixture registry's origin. Tests reach it through a transport that dials the local
/// server.
pub const ORIGIN: &str = "https://registry.rattlerack.test";

/// The fixture signing key. It is derived from a fixed seed, so that a test build can embed its
/// public key; no release ever trusts it.
pub fn key() -> SigningKey {
    SigningKey::from_bytes(&[0x5a; 32])
}

/// The trust root of a test build.
pub fn root() -> Root {
    Root { origin: ORIGIN.into(), registry_id: REGISTRY_ID.into(), public_key: key().verifying_key().to_bytes(), review: ReviewPolicy::Required }
}

/// The lowercase hex SHA-256 of `b`.
pub fn digest(b: &[u8]) -> String {
    rack_transport::sha256_hex(b)
}

/// A record that a later registry may write, of which this rack knows no more than the first three fields, and a proof of it.
pub const LATER_RECORD: &str = r#"{"name":"tools","version":"3.0.0","rack":"999.0.0","programs":["saw","drill"],"license":{"of":"a kind"},"owner":7}"#;
pub const LATER_PROOF: &str = r#"{"name":"tools","version":"3.0.0","platform":"moon","seal":[1,2]}"#;

/// A catalog payload under construction.
#[derive(Clone, Debug)]
pub struct Catalog {
    pub sequence: i64,
    pub issued: Time,
    pub previous: Option<String>,
    pub toolchains: Vec<ToolchainRecord>,
    /// The can releases; each can's owner is its releases' owner. The list of cans beside the catalog has those under a
    /// licence that older racks do not know or with a version that they do not read, and those that ask for one of them; the catalog has the others.
    pub cans: Vec<rack_schema::CanRecord>,
    /// The files that the platform list beside it has, besides Linux's of each toolchain ([`linux_file`]) or in
    /// its place.
    pub files: Vec<PlatformFile>,
    /// The digest of the platform list before it.
    pub before: Option<String>,
    /// The digest of the list of cans before it.
    pub before_cans: Option<String>,
}

impl Catalog {
    /// The releases that the catalog lists, or those of the list `beside` it.
    fn listed(&self, beside: bool) -> Vec<rack_schema::CanRecord> {
        let mut late: Vec<(&str, &str)> = Vec::new();
        loop {
            let more: Vec<_> = self
                .cans
                .iter()
                .filter(|r| !rack_schema::FIRST_LICENCES.contains(&r.license.as_str()) || !r.dependencies.values().chain([&r.version]).all(|v| rack_schema::check_version_string(v).is_ok()) || r.dependencies.iter().any(|(n, v)| late.contains(&(n.as_str(), v.as_str()))))
                .map(|r| (r.name.as_str(), r.version.as_str()))
                .collect();
            if more.len() == late.len() {
                break;
            }
            late = more;
        }
        self.cans.iter().filter(|r| late.contains(&(r.name.as_str(), r.version.as_str())) == beside).cloned().collect()
    }

    /// The list of cans that stands beside the catalog.
    pub fn beside(&self) -> Cans {
        let cans = self.listed(true);
        Cans {
            registry_id: REGISTRY_ID.into(),
            sequence: self.sequence,
            catalog_payload_sha256: digest(&self.payload()),
            owners: cans.iter().map(|r| (r.name.clone(), r.owner.clone())).collect(),
            needs: cans.iter().map(|r| rack_schema::Need { name: r.name.clone(), version: r.version.clone(), rack: rack_schema::rack_for(r).into() }).collect(),
            cans,
            proofs: vec![],
            previous_payload_sha256: self.before_cans.clone(),
        }
    }

    /// The signed list of cans with these records too, each a JSON object and its can's owner, and these proofs: what a later registry
    /// may write.
    pub fn cans_envelope_with(&self, records: &[(&str, &str)], proofs: &[&str]) -> Vec<u8> {
        let list = String::from_utf8(self.cans_payload()).expect("a list is text");
        let (mut v, more) = (rack_schema::parse(list.as_bytes(), rack_schema::Mode::Strict, 1 << 24).expect("a list"), |s: &str| rack_schema::parse(s.as_bytes(), rack_schema::Mode::Strict, 1 << 16).expect("a record"));
        let rack_schema::Value::Object(members) = &mut v else { panic!("a list is an object") };
        for m in members {
            match (m.name.as_str(), &mut m.value) {
                ("cans", rack_schema::Value::Array(all)) => all.extend(records.iter().map(|(r, _)| more(r))),
                ("proofs", rack_schema::Value::Array(all)) => all.extend(proofs.iter().map(|p| more(p))),
                ("owners", rack_schema::Value::Object(owners)) => {
                    for (r, owner) in records {
                        let record = more(r);
                        let rack_schema::Value::Object(fields) = &record else { panic!("a record is an object") };
                        let rack_schema::Value::String(name) = &fields.iter().find(|f| f.name == "name").expect("a name").value else { panic!("a name is text") };
                        if !owners.iter().any(|o| o.name == *name) {
                            owners.push(rack_schema::m(name, rack_schema::Value::str(*owner)));
                        }
                    }
                }
                _ => {}
            }
        }
        sign(rack_schema::canonical(&v).expect("a list encodes"))
    }

    fn cans_payload(&self) -> Vec<u8> {
        rack_schema::canonical(&self.beside().value()).expect("a fixture list encodes")
    }

    /// The list of cans signed with the fixture key.
    pub fn cans_envelope(&self) -> Vec<u8> {
        sign(self.cans_payload())
    }

    /// The catalog's canonical payload.
    pub fn payload(&self) -> Vec<u8> {
        let cans = self.listed(false);
        let owners: BTreeMap<String, String> = cans.iter().map(|r| (r.name.clone(), r.owner.clone())).collect();
        let p = Payload {
            registry_id: REGISTRY_ID.into(),
            sequence: self.sequence,
            issued_at: self.issued,
            toolchains: self.toolchains.clone(),
            cans,
            owners,
            previous_payload_sha256: self.previous.clone(),
        };
        rack_schema::canonical(&p.value()).expect("a fixture payload encodes")
    }

    /// The catalog signed with the fixture key.
    pub fn envelope(&self) -> Vec<u8> {
        sign(self.payload())
    }

    /// The platform list that stands beside the catalog.
    pub fn platforms(&self) -> Platforms {
        let given = |id: &str| self.files.iter().any(|f| f.toolchain == id && f.platform == rack_schema::LINUX_X86_64);
        let linux = self.toolchains.iter().filter(|r| !given(&r.id)).map(linux_file);
        Platforms {
            registry_id: REGISTRY_ID.into(),
            sequence: self.sequence,
            catalog_payload_sha256: digest(&self.payload()),
            files: linux.chain(self.files.iter().cloned()).collect(),
            proofs: vec![],
            previous_payload_sha256: self.before.clone(),
        }
    }

    /// The platform list's canonical payload.
    fn platforms_payload(&self) -> Vec<u8> {
        rack_schema::canonical(&self.platforms().value()).expect("a fixture list encodes")
    }

    /// The platform list signed with the fixture key.
    pub fn platforms_envelope(&self) -> Vec<u8> {
        sign(self.platforms_payload())
    }

    /// Serves the catalog as the registry's latest and as its snapshot, with the lists beside it.
    pub fn serve(&self, origin: &Origin) {
        serve_envelopes(origin, self.sequence, self.envelope(), self.platforms_envelope(), self.cans_envelope());
    }

    /// The first promotion list, made with this catalog: each entry by its platform, its toolchain and the oldest rack that can use that.
    pub fn promotions(&self, entries: &[(&str, &str, &str)]) -> Promotions {
        let of = |(platform, toolchain, rack): &(&str, &str, &str)| Promotion::new(platform, toolchain, rack, self.issued).expect("a fixture promotion");
        Promotions {
            needs: vec![],
            registry_id: REGISTRY_ID.into(),
            number: 1,
            issued_at: self.issued,
            catalog_sequence: self.sequence,
            catalog_payload_sha256: digest(&self.payload()),
            promotions: entries.iter().map(of).collect(),
            previous_payload_sha256: None,
            others: vec![],
        }
    }

    /// The catalog after this one, chained to it, issued a second later.
    pub fn next(&self) -> Catalog {
        Catalog {
            sequence: self.sequence + 1,
            issued: self.issued.add(1),
            previous: Some(digest(&self.payload())),
            toolchains: self.toolchains.clone(),
            cans: self.cans.clone(),
            files: self.files.clone(),
            before: Some(digest(&self.platforms_payload())),
            before_cans: Some(digest(&self.cans_payload())),
        }
    }
}

/// The promotion list after `before`, to change.
pub fn promotions_after(before: &Promotions) -> Promotions {
    let payload = rack_schema::canonical(&before.value()).expect("a fixture promotion list encodes");
    Promotions { number: before.number + 1, previous_payload_sha256: Some(digest(&payload)), ..before.clone() }
}

/// Serves a promotion list as the registry's newest.
pub fn serve_promotions(origin: &Origin, list: &Promotions) {
    origin.put(&format!("{ORIGIN}/catalog/promotions/latest.json"), sign(rack_schema::canonical(&list.value()).expect("a fixture promotion list encodes")));
}

/// A payload signed with the fixture key.
pub fn sign(payload: Vec<u8>) -> Vec<u8> {
    let k = key();
    let e = Envelope { key_id: digest(&k.verifying_key().to_bytes()), signature: k.sign(&payload).to_bytes().to_vec(), payload };
    rack_schema::canonical(&e.value()).expect("a fixture envelope encodes")
}

/// Serves a signed catalog as the registry's latest and as snapshot `sequence`, and the lists beside it.
pub fn serve_envelopes(origin: &Origin, sequence: i64, catalog: Vec<u8>, platforms: Vec<u8>, cans: Vec<u8>) {
    origin.put(&format!("{ORIGIN}/catalog/cans/{sequence}.json"), cans);
    origin.put(&format!("{ORIGIN}/catalog/platforms/{sequence}.json"), platforms);
    origin.put(&format!("{ORIGIN}/catalog/snapshots/{sequence}.json"), catalog.clone());
    origin.put(&format!("{ORIGIN}/catalog/latest.json"), catalog);
}

/// Where the archive of this digest is downloaded from in the end: the address that GitHub sends a client on to.
pub fn download_url(digest: &str) -> String {
    format!("https://{}/{digest}", rack_schema::DOWNLOAD_HOSTS[1])
}

/// The address on GitHub of a toolchain's file for a platform.
fn github_url(id: &str, platform: &str, digest: &str) -> String {
    format!("https://github.com/rattlerack/rattle/releases/download/toolchain-{id}/toolchain-{id}-{platform}-{digest}.tar.gz")
}

/// Linux's file of a toolchain, by its record: the same archive, at its address on GitHub.
pub fn linux_file(r: &ToolchainRecord) -> PlatformFile {
    PlatformFile {
        toolchain: r.id.clone(),
        platform: rack_schema::LINUX_X86_64.into(),
        archive: Archive { url: github_url(&r.id, rack_schema::LINUX_X86_64, &r.archive.sha256), ..r.archive.clone() },
        compiler_sha256: r.compiler_sha256.clone(),
        upstream_inputs_sha256: digest(format!("the upstream inputs of {}", r.id).as_bytes()),
        proof_report_sha256: r.proof_report_sha256.clone(),
        created_at: r.created_at,
        status: Status::Active,
        notes: "fixture file".into(),
    }
}

/// The URL that the catalog gives of a toolchain archive, at the toolchains' host, named as section 13.3 names it.
pub fn asset_url(id: &str, digest: &str) -> String {
    format!("https://{TOOLCHAIN_HOST}/rattle-toolchain/release/{id}/toolchain-{id}-{}-{digest}.tar.gz", rack_schema::platform(rack_schema::LINUX_X86_64).unwrap().target)
}

/// The catalog record of a toolchain archive whose toolchain.json is `m`.
pub fn record(m: &ToolchainManifest, archive: &[u8], status: Status, created: Time) -> ToolchainRecord {
    let d = digest(archive);
    ToolchainRecord {
        id: m.id.clone(),
        toolchain_module_version: m.toolchain_module_version.clone(),
        target: m.target.clone(),
        source_repo: m.source_repo.clone(),
        source_commit: m.source_commit.clone(),
        patch_set_sha256: m.patch_set_sha256.clone(),
        deps_lock_sha256: m.deps_lock_sha256.clone(),
        bazel_version: m.bazel_version.clone(),
        compiler_sha256: m.compiler_sha256.clone(),
        archive: Archive { url: asset_url(&m.id, &d), sha256: d, size_bytes: archive.len() as i64 },
        status,
        created_at: created,
        proof_report_sha256: m.proof_report_sha256.clone(),
        notes: "fixture toolchain".into(),
    }
}

/// The record of a toolchain's archive for a platform, at its address on GitHub.
pub fn platform_record(m: &ToolchainManifest, archive: &[u8], platform: &str, created: Time) -> PlatformFile {
    let (d, top) = (digest(archive), format!("{}{}", rack_schema::TOOLCHAIN_ARCHIVE_TOP_PREFIX, m.id));
    let inventory = rack_transport::read_member(archive, &format!("{top}/{}", rack_schema::TOOLCHAIN_INVENTORY_NAME), 16 << 20).expect("a fixture toolchain unpacks").expect("it has an inventory");
    let inputs = rack_schema::upstream_input_lines(std::str::from_utf8(&inventory).expect("an inventory is text"), &m.bazel);
    PlatformFile {
        toolchain: m.id.clone(),
        platform: platform.into(),
        archive: Archive { url: github_url(&m.id, platform, &d), sha256: d, size_bytes: archive.len() as i64 },
        compiler_sha256: m.compiler_sha256.clone(),
        upstream_inputs_sha256: digest(inputs.as_bytes()),
        proof_report_sha256: m.proof_report_sha256.clone(),
        created_at: created,
        status: Status::Active,
        notes: "fixture file".into(),
    }
}

/// One member of an archive; `link` makes it a symbolic link to `body`.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Entry {
    pub body: Vec<u8>,
    pub executable: bool,
    pub link: bool,
}

impl Entry {
    /// A regular file.
    pub fn file(body: impl Into<Vec<u8>>) -> Entry {
        Entry { body: body.into(), executable: false, link: false }
    }

    /// An executable file.
    pub fn exe(body: impl Into<Vec<u8>>) -> Entry {
        Entry { body: body.into(), executable: true, link: false }
    }
}

/// Packs entries as a deterministic tar.gz under one top folder, as a released toolchain is packed: folders first
/// as their paths need them, then each entry in path order, every time zero.
pub fn pack(top: &str, entries: &BTreeMap<String, Entry>) -> Vec<u8> {
    let mut tar = Vec::new();
    let mut dirs = std::collections::BTreeSet::new();
    let mut put_dir = |tar: &mut Vec<u8>, d: String| {
        if dirs.insert(d.clone()) {
            put(tar, &format!("{d}/"), b'5', 0o755, &[], "");
        }
    };
    put_dir(&mut tar, top.to_string());
    for (p, e) in entries {
        let parts: Vec<&str> = p.split('/').collect();
        for i in 1..parts.len() {
            put_dir(&mut tar, format!("{top}/{}", parts[..i].join("/")));
        }
        let name = format!("{top}/{p}");
        if e.link {
            put(&mut tar, &name, b'2', 0o644, &[], std::str::from_utf8(&e.body).expect("a link's target is text"));
        } else {
            put(&mut tar, &name, b'0', if e.executable { 0o755 } else { 0o644 }, &e.body, "");
        }
    }
    tar.extend_from_slice(&[0u8; 1024]);
    let mut gz = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::default());
    gz.write_all(&tar).expect("writing to memory");
    gz.finish().expect("writing to memory")
}

fn octal(field: &mut [u8], n: u64) {
    let s = format!("{:0width$o}", n, width = field.len() - 1);
    field[..s.len()].copy_from_slice(s.as_bytes());
}

/// Appends one ustar member: its header and its body padded to whole blocks.
fn put(tar: &mut Vec<u8>, name: &str, typeflag: u8, mode: u32, body: &[u8], linkname: &str) {
    let mut h = [0u8; 512];
    let n = name.as_bytes();
    let (prefix, base) = if n.len() > 100 {
        let cut = name[..name.len().min(156)].rfind('/').expect("a long fixture path has a folder to split at");
        (&n[..cut], &n[cut + 1..])
    } else {
        (&n[..0], n)
    };
    assert!(base.len() <= 100 && prefix.len() <= 155, "fixture path {name:?} is too long for ustar");
    h[..base.len()].copy_from_slice(base);
    octal(&mut h[100..108], mode as u64);
    octal(&mut h[108..116], 0);
    octal(&mut h[116..124], 0);
    octal(&mut h[124..136], body.len() as u64);
    octal(&mut h[136..148], 0);
    h[156] = typeflag;
    h[157..157 + linkname.len()].copy_from_slice(linkname.as_bytes());
    h[257..263].copy_from_slice(b"ustar\0");
    h[263..265].copy_from_slice(b"00");
    h[345..345 + prefix.len()].copy_from_slice(prefix);
    h[148..156].copy_from_slice(b"        ");
    let sum: u64 = h.iter().map(|b| *b as u64).sum();
    h[148..156].copy_from_slice(format!("{sum:06o}\0 ").as_bytes());
    tar.extend_from_slice(&h);
    tar.extend_from_slice(body);
    while !tar.len().is_multiple_of(512) {
        tar.push(0);
    }
}

/// files.sha256 for entries: every regular entry but itself, in path order.
pub fn inventory(entries: &BTreeMap<String, Entry>) -> Vec<u8> {
    let mut out = String::new();
    for (p, e) in entries {
        if p != rack_schema::TOOLCHAIN_INVENTORY_NAME && !e.link {
            out.push_str(&format!("{}  {p}\n", digest(&e.body)));
        }
    }
    out.into_bytes()
}

/// The synthetic toolchain's compiled interface of its library, where the real one has its own: under the key of its step.
pub const LIBRARY_INTERFACE: &str = "rattle/build/checked/6f3b1c0d6f3b1c0d6f3b1c0d6f3b1c0d6f3b1c0d6f3b1c0d6f3b1c0d6f3b1c0d/library/json/json.rti";

/// A small toolchain with the real layout, for testing the installer: its tools are scripts that
/// answer the smoke check as the real ones do. It compiles nothing; builds are tested with the
/// real toolchain.
#[derive(Clone, Debug)]
pub struct SyntheticToolchain {
    pub manifest: ToolchainManifest,
    pub entries: BTreeMap<String, Entry>,
}

impl SyntheticToolchain {
    /// The synthetic toolchain `id`, with a consistent toolchain.json and files.sha256.
    pub fn new(id: &str) -> SyntheticToolchain {
        let entries: BTreeMap<String, Entry> = [
            ("bin/bazel", Entry::exe("#!/bin/sh\n[ \"$1\" = --version ] && echo 'bazel 9.3.1'\n")),
            ("bin/rattle", Entry::exe("#!/bin/sh\necho 'usage: rattle STEP --crate-name NAME --output FILE [OPTION]... INPUT...'\n")),
            ("bin/antt", Entry::exe("#!/bin/sh\necho 'antt 0.0.0 (fixture)'\n")),
            ("rattle/MODULE.bazel", Entry::file("module(name = \"rattle\")\n")),
            ("rattle/library/json/BUILD.bazel", Entry::file("")),
            (LIBRARY_INTERFACE, Entry::file("the interface of json\n")),
            ("rattle/library/process/BUILD.bazel", Entry::file("")),
            ("rattle/bazel/rules.bzl", Entry::file("\ndef rattle_library(name, deps = [], test_deps = [], has_tests = True, **kwargs):\n    pass\n\ndef rattle_build_script(name, **kwargs):\n    pass\n")),
            ("bootstrap-registry/modules/zlib/1.3.1/MODULE.bazel", Entry::file("module(name = \"zlib\")\n")),
            ("bootstrap-registry/bazel_registry.json", Entry::file("{\"module_base_path\": \"..\"}\n")),
            ("distfiles/rules.tar.gz", Entry::file("not really an archive")),
            ("PROOF-REPORT.md", Entry::file(format!("# Proof trust report: fixture toolchain {id}\n"))),
            ("sbom.spdx.json", Entry::file("{\"spdxVersion\": \"SPDX-2.3\"}\n")),
            ("LICENSE", Entry::file("Apache-2.0\n")),
        ]
        .into_iter()
        .map(|(k, v)| (k.to_string(), v))
        .collect();
        let manifest = ToolchainManifest {
            id: id.into(),
            toolchain_module_version: id.into(),
            target: rack_schema::platform(rack_schema::LINUX_X86_64).unwrap().target.clone(),
            source_repo: "https://github.com/anthropics/rattle".into(),
            source_commit: "3237c1496bb7566637d2bacf51c67d8c984d4e56".into(),
            patch_set_sha256: digest(b"patches"),
            deps_lock_sha256: digest(b"lock"),
            bazel_version: "9.3.1".into(),
            compiler_sha256: digest(&entries["bin/rattle"].body),
            proof_report_sha256: digest(&entries["PROOF-REPORT.md"].body),
            tools: ToolchainTools { bazel: "bin/bazel".into(), rattle: "bin/rattle".into(), antt: "bin/antt".into() },
            bazel: ToolchainBazel { module: "rattle".into(), registry: "bootstrap-registry".into(), distdir: "distfiles".into(), build_flags: vec!["--define=checked=take".into()] },
            proof_report: "PROOF-REPORT.md".into(),
            sbom: "sbom.spdx.json".into(),
        };
        SyntheticToolchain { manifest, entries }
    }

    /// Every file of the unpacked toolchain: toolchain.json from the manifest, files.sha256 over every other
    /// regular entry.
    pub fn files(&self) -> BTreeMap<String, Entry> {
        let mut entries = self.entries.clone();
        let data = rack_schema::canonical(&self.manifest.value()).expect("a fixture toolchain.json encodes");
        entries.insert(rack_schema::TOOLCHAIN_MANIFEST_NAME.into(), Entry::file(data));
        let inv = inventory(&entries);
        entries.insert(rack_schema::TOOLCHAIN_INVENTORY_NAME.into(), Entry::file(inv));
        entries
    }

    /// The names the toolchain takes, as its files.sha256 gives them.
    pub fn names(&self) -> ToolchainNames {
        let rules = self.entries.get("rattle/bazel/rules.bzl").is_some_and(|e| rack_schema::names::can_leave_tests_out(&String::from_utf8_lossy(&e.body)));
        ToolchainNames { can_leave_tests_out: rules, ..ToolchainNames::read(&self.files()[rack_schema::TOOLCHAIN_INVENTORY_NAME].body, &self.manifest.bazel) }
    }

    /// The toolchain packed under rattle-toolchain-ID.
    pub fn archive(&self) -> Vec<u8> {
        pack(&format!("{}{}", rack_schema::TOOLCHAIN_ARCHIVE_TOP_PREFIX, self.manifest.id), &self.files())
    }
}

/// A fresh home folder for a test that installs toolchains, removed with everything under it when
/// dropped. Installed toolchains are read-only, which only root may remove as they are: the removal
/// makes every folder writable first.
pub struct Home(pub PathBuf);

impl Home {
    pub fn new(name: &str) -> Home {
        use std::hash::{BuildHasher, Hasher};
        let n = std::collections::hash_map::RandomState::new().build_hasher().finish();
        let dir = std::env::temp_dir().join(format!("rack-{name}-{}-{n}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("a test's home folder");
        // As a process in it names it: macOS's folder for temporary files lies behind a link.
        Home(std::fs::canonicalize(dir).expect("a test's home folder"))
    }

    pub fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for Home {
    fn drop(&mut self) {
        if let Err(e) = rack_project::remove_tree(&self.0)
            && !std::thread::panicking()
        {
            panic!("cannot remove {}: {e}", self.0.display());
        }
    }
}
