//! The fixture libraries of section 14: real Rattle crates, packed as source packages.

use std::collections::BTreeMap;

use rack_schema::{Archive, Manifest, PackageRecord, SdkBazel, SdkManifest, SdkTools, Status, Time};

use crate::{Entry, Origin, digest, pack};

/// A fixture library release: a real Rattle crate, packed as a source package (section 8.4)
/// under the root folder NAME-VERSION.
#[derive(Clone, Debug)]
pub struct Library {
    pub name: String,
    pub version: String,
    pub deps: BTreeMap<String, String>,
    /// src/lib.rt.
    pub source: String,
    /// The SDKs its record says it was checked with; the first is the one its rack.json
    /// selects.
    pub sdks: Vec<String>,
    /// Its record's state and reason.
    pub state: Status,
    pub reason: String,
}

/// The fixture packages' owner.
pub const OWNER: &str = "rack-fixture";

/// The fixture libraries' proof script: upstream's default tactic.
pub const PROOF: &str = "pub from Rattle.core.specs.Lemmas.Auto use auto as default_tactic\n";

/// The text of the Apache License 2.0, as the Apache Software Foundation publishes it: the
/// repository's own LICENSE.
const APACHE_2: &[u8] = include_bytes!("../../../LICENSE");

/// The SDK manifest generation reads for an SDK id: its module version is its id.
fn generation_sdk(id: &str) -> SdkManifest {
    SdkManifest {
        id: id.into(),
        sdk_module_version: id.into(),
        target: String::new(),
        source_repo: String::new(),
        source_commit: String::new(),
        patch_set_sha256: String::new(),
        deps_lock_sha256: String::new(),
        bazel_version: String::new(),
        compiler_sha256: String::new(),
        proof_report_sha256: String::new(),
        tools: SdkTools { bazel: String::new(), rattle: String::new(), antt: String::new() },
        bazel: SdkBazel { module: "rattle".into(), registry: String::new(), distdir: String::new(), build_flags: vec![] },
        proof_report: String::new(),
        sbom: String::new(),
    }
}

impl Library {
    fn new(name: &str, version: &str, deps: &[(&str, &str)], source: String, sdks: &[&str]) -> Library {
        Library {
            name: name.into(),
            version: version.into(),
            deps: deps.iter().map(|(n, v)| (n.to_string(), v.to_string())).collect(),
            source,
            sdks: sdks.iter().map(|s| s.to_string()).collect(),
            state: Status::Active,
            reason: String::new(),
        }
    }

    fn with_state(mut self, state: Status, reason: &str) -> Library {
        self.state = state;
        self.reason = reason.into();
        self
    }

    /// The library's package files, as rack package prepare lays them out: its manifest, the
    /// generated MODULE.bazel and BUILD.bazel, its source, proofs, metadata and licence.
    pub fn files(&self) -> rack_failure::Result<BTreeMap<String, Entry>> {
        let m = Manifest { name: self.name.clone(), kind: "lib".into(), version: self.version.clone(), sdk: self.sdks[0].clone(), dependencies: self.deps.clone() };
        let manifest = rack_project::encode_manifest(&m)?;
        let module = rack_project::generate_module(&m, &generation_sdk(&self.sdks[0]))?;
        let build = rack_project::generate_build(&m)?;
        let metadata = format!(r#"{{"description":"A fixture library","homepage":"https://example.test/{}","license":"Apache-2.0","schema":1}}"#, self.name);
        Ok([
            (rack_project::MANIFEST_FILE, Entry::file(manifest)),
            (rack_project::MODULE_FILE, Entry::file(module)),
            (rack_project::BUILD_FILE, Entry::file(build)),
            ("package.json", Entry::file(metadata)),
            ("LICENSE", Entry::file(APACHE_2)),
            ("src/lib.rt", Entry::file(self.source.clone())),
            ("proofs/Lib.antt", Entry::file(PROOF)),
        ]
        .into_iter()
        .map(|(k, v)| (k.to_string(), v))
        .collect())
    }

    /// The library packed deterministically.
    pub fn archive(&self) -> rack_failure::Result<Vec<u8>> {
        Ok(pack(&format!("{}-{}", self.name, self.version), &self.files()?))
    }

    /// The library's catalog record for its archive.
    pub fn record(&self, archive: &[u8], published: Time) -> PackageRecord {
        let d = digest(archive);
        let reports = self.sdks.iter().map(|id| (id.clone(), digest(format!("proof report of {}@{} with SDK {id}", self.name, self.version).as_bytes()))).collect();
        let urls = self
            .sdks
            .iter()
            .map(|id| (id.clone(), format!("https://github.com/rattlerack-test/rack/releases/download/pkg-{}-{}/report-{id}.md", self.name, self.version)))
            .collect();
        let active = self.state == Status::Active;
        PackageRecord {
            name: self.name.clone(),
            version: self.version.clone(),
            owner: OWNER.into(),
            description: "A fixture library".into(),
            homepage: format!("https://example.test/{}", self.name),
            license: "Apache-2.0".into(),
            dependencies: self.deps.clone(),
            archive: Archive { url: package_asset_url(&self.name, &self.version, &d), sha256: d, size_bytes: archive.len() as i64 },
            source_commit: digest(format!("{}{}", self.name, self.version).as_bytes())[..40].to_string(),
            source_path: format!("registry/submissions/{}/{}", self.name, self.version),
            supported_sdks: self.sdks.clone(),
            proof_report_sha256_by_sdk: reports,
            proof_report_url_by_sdk: urls,
            state: self.state,
            reason: (!active).then(|| self.reason.clone()),
            published_at: published,
        }
    }
}

/// The GitHub Release asset URL of a package archive, named as section 13.3 names it.
pub fn package_asset_url(name: &str, version: &str, digest: &str) -> String {
    format!("https://github.com/rattlerack-test/rack/releases/download/pkg-{name}-{version}/pkg-{name}-{version}-{digest}.tar.gz")
}

/// A library whose level() is n, proved.
fn level_source(n: u32) -> String {
    format!("//! A fixture library: its level is {n}.\n\n/// This release's level.\n#[total]\npub fn level() -> u8\n    ensures {{ result ≡ {n} }}\n{{\n    {n}\n}}\n")
}

/// A library whose function returns a dependency's level.
fn caller_source(f: &str, dep: &str) -> String {
    format!("//! A fixture library that calls {dep}.\n\n/// {dep}'s level.\n#[total]\npub fn {f}() -> u8 {{\n    {dep}::level()\n}}\n")
}

/// The fixture libraries of section 14, for SDK `sdk`, with `other` an SDK that the catalog also
/// lists:
///
/// - rt_base 1.0.0, 1.1.0, 1.2.0 and 2.0.0, whose level() is 10, 11, 12 and 20; rt_left and
///   rt_right ask for rt_base 1.0.0 and 1.1.0, a diamond whose MVS selection is 1.1.0, not the
///   newest 1.2.0;
/// - rt_major, which asks for rt_base 2.0.0, another major version;
/// - rt_cycle_a and rt_cycle_b, which ask for each other;
/// - rt_yanked 1.0.0 (yanked) and 1.1.0, and rt_on_yanked, which asks for the yanked one;
/// - rt_revoked 1.0.0 (revoked);
/// - rt_other_sdk, checked only with `other`;
/// - rt_on_missing, which asks for rt_ghost, which no catalog lists.
pub fn fixtures(sdk: &str, other: &str) -> Vec<Library> {
    let on = [sdk];
    vec![
        Library::new("rt_base", "1.0.0", &[], level_source(10), &on),
        Library::new("rt_base", "1.1.0", &[], level_source(11), &on),
        Library::new("rt_base", "1.2.0", &[], level_source(12), &on),
        Library::new("rt_base", "2.0.0", &[], level_source(20), &on),
        Library::new("rt_left", "1.0.0", &[("rt_base", "1.0.0")], caller_source("left", "rt_base"), &on),
        Library::new("rt_right", "1.0.0", &[("rt_base", "1.1.0")], caller_source("right", "rt_base"), &on),
        Library::new("rt_major", "1.0.0", &[("rt_base", "2.0.0")], caller_source("major", "rt_base"), &on),
        Library::new("rt_cycle_a", "1.0.0", &[("rt_cycle_b", "1.0.0")], level_source(1), &on),
        Library::new("rt_cycle_b", "1.0.0", &[("rt_cycle_a", "1.0.0")], level_source(2), &on),
        Library::new("rt_yanked", "1.0.0", &[], level_source(3), &on).with_state(Status::Yanked, "superseded by 1.1.0"),
        Library::new("rt_yanked", "1.1.0", &[], level_source(4), &on),
        Library::new("rt_on_yanked", "1.0.0", &[("rt_yanked", "1.0.0")], caller_source("on_yanked", "rt_yanked"), &on),
        Library::new("rt_revoked", "1.0.0", &[], level_source(5), &on).with_state(Status::Revoked, "a defect"),
        Library::new("rt_other_sdk", "1.0.0", &[], level_source(6), &[other]),
        Library::new("rt_on_missing", "1.0.0", &[("rt_ghost", "1.0.0")], caller_source("on_missing", "rt_ghost"), &on),
    ]
}

/// Packs each library, puts its archive on the origin when one is given, and returns the
/// records.
pub fn publish(origin: Option<&Origin>, libs: &[Library], published: Time) -> rack_failure::Result<Vec<PackageRecord>> {
    let mut records = Vec::new();
    for l in libs {
        let archive = l.archive()?;
        let r = l.record(&archive, published);
        if let Some(o) = origin {
            o.put(&r.archive.url, archive);
        }
        records.push(r);
    }
    Ok(records)
}
