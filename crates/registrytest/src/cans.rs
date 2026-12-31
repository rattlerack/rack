//! The fixture libraries of section 14: real Rattle crates, packed as source cans.

use std::collections::BTreeMap;
use std::path::Path;

use rack_schema::{Archive, Manifest, CanRecord, ToolchainBazel, ToolchainManifest, ToolchainTools, Status, Time};

use crate::{Entry, Origin, RELEASES, digest, pack};

/// A fixture library release: a real Rattle crate, packed as a source can (section 8.4)
/// under the root folder NAME-VERSION.
#[derive(Clone, Debug)]
pub struct Library {
    pub name: String,
    pub version: String,
    pub deps: BTreeMap<String, String>,
    /// The cans that only its tests need.
    pub test_deps: BTreeMap<String, String>,
    /// Whether its rack.toml says const-eval.
    pub const_eval: bool,
    /// The library that its rack.toml says is its own, if it says any.
    pub links: Option<String>,
    /// Its rack.toml says that it is large.
    pub large: bool,
    /// It is a program, and no library.
    pub program: bool,
    /// src/lib.rt, or src/main.rt.
    pub source: String,
    /// The cans of its build script.
    pub build_deps: BTreeMap<String, String>,
    /// More files, by path, such as a build.rt.
    pub more: BTreeMap<String, String>,
    /// The libraries of the toolchain that its BUILD.bazel gives it beside std.
    pub given: Vec<&'static str>,
    /// The toolchains its record says it was checked with; the first is the one its rack.toml
    /// selects.
    pub toolchains: Vec<String>,
    /// Its record's state and reason.
    pub state: Status,
    pub reason: String,
}

/// The fixture cans' owner.
pub const OWNER: &str = "rack-fixture";

/// The fixture libraries' proof script: upstream's default tactic.
pub const PROOF: &str = "pub from Rattle.core.specs.Lemmas.Auto use auto as default_tactic\n";

/// The text of the Apache License 2.0, as the Apache Software Foundation publishes it: the
/// repository's own LICENSE.
const APACHE_2: &[u8] = include_bytes!("../../../LICENSE");

/// The toolchain manifest generation reads for a toolchain id: its module version is its id.
fn generation_toolchain(id: &str) -> ToolchainManifest {
    ToolchainManifest {
        id: id.into(),
        toolchain_module_version: id.into(),
        target: String::new(),
        source_repo: String::new(),
        source_commit: String::new(),
        patch_set_sha256: String::new(),
        deps_lock_sha256: String::new(),
        bazel_version: String::new(),
        compiler_sha256: String::new(),
        proof_report_sha256: String::new(),
        tools: ToolchainTools { bazel: String::new(), rattle: String::new(), antt: String::new() },
        bazel: ToolchainBazel { module: "rattle".into(), registry: String::new(), distdir: String::new(), build_flags: vec![] },
        proof_report: String::new(),
        sbom: String::new(),
    }
}

impl Library {
    /// A library on these toolchains, with this src/lib.rt.
    pub fn new(name: &str, version: &str, deps: &[(&str, &str)], source: String, toolchains: &[&str]) -> Library {
        Library {
            name: name.into(),
            version: version.into(),
            deps: deps.iter().map(|(n, v)| (n.to_string(), v.to_string())).collect(),
            test_deps: BTreeMap::new(),
            const_eval: false,
            links: None,
            build_deps: BTreeMap::new(),
            more: BTreeMap::new(),
            source,
            toolchains: toolchains.iter().map(|s| s.to_string()).collect(),
            state: Status::Active,
            reason: String::new(),
            large: false,
            program: false,
            given: vec![],
        }
    }

    /// The program whose src/main.rt is this source, or that has none where this is empty: its programs are then those of src/bin.
    pub fn as_program(mut self) -> Library {
        self.program = true;
        self
    }

    fn with_state(mut self, state: Status, reason: &str) -> Library {
        self.state = state;
        self.reason = reason.into();
        self
    }

    /// The library's can files, as rack can prepare lays them out: its manifest, the
    /// generated MODULE.bazel and BUILD.bazel, its source, proofs and licence.
    pub fn files(&self) -> rack_failure::Result<BTreeMap<String, Entry>> {
        let mut m = Manifest::new(&self.name, if self.program { "bin" } else { "lib" }, &self.version, &self.toolchains[0]);
        m.description = Some("A fixture library".into());
        m.homepage = Some(format!("https://cans.test/{}", self.name));
        m.license = Some("Apache-2.0".into());
        m.dependencies = self.deps.clone();
        m.test_dependencies = self.test_deps.clone();
        m.build_dependencies = self.build_deps.clone();
        m.const_eval = self.const_eval;
        m.links = self.links.clone();
        m.large = self.large;
        let module = rack_project::generate_module(&m, &generation_toolchain(&self.toolchains[0]))?;
        let own = if self.program && self.source.is_empty() { vec![] } else { vec![(if self.program { "src/main.rt" } else { "src/lib.rt" }, self.source.as_str()), ("proofs/Lib.antt", PROOF)] };
        let given = rack_project::Given { own: self.given.iter().map(|l| rack_schema::Libraries::named(l).expect("a library")).collect(), ..Default::default() };
        let record = rack_project::generate_build(&m, rack_project::Shown { given, ..Default::default() })?;
        let mut sources: BTreeMap<String, &[u8]> = own.iter().copied().chain(self.more.iter().map(|(path, text)| (path.as_str(), text.as_str()))).map(|(path, text)| (path.to_string(), text.as_bytes())).collect();
        sources.insert(rack_project::BUILD_FILE.into(), &record);
        let build = rack_project::Workspace::build_of_package(&m, &sources, &Default::default(), |_| {})?;
        Ok([
            (rack_project::MANIFEST_FILE, Entry::file(m.text())),
            (rack_project::MODULE_FILE, Entry::file(module)),
            (rack_project::BUILD_FILE, Entry::file(build)),
            ("LICENSE", Entry::file(APACHE_2)),
        ]
        .into_iter()
        .chain(own.into_iter().map(|(path, text)| (path, Entry::file(text))))
        .map(|(k, v)| (k.to_string(), v))
        .chain(self.more.iter().map(|(path, text)| (path.clone(), Entry::file(text.clone()))))
        .collect())
    }

    /// The library packed deterministically.
    pub fn archive(&self) -> rack_failure::Result<Vec<u8>> {
        Ok(pack(&format!("{}-{}", self.name, self.version), &self.files()?))
    }

    /// The library's catalog record for its archive.
    pub fn record(&self, archive: &[u8], published: Time) -> CanRecord {
        let d = digest(archive);
        let reports = self.toolchains.iter().map(|id| (id.clone(), digest(format!("proof report of {}@{} with toolchain {id}", self.name, self.version).as_bytes()))).collect();
        let urls = self
            .toolchains
            .iter()
            .map(|id| (id.clone(), format!("{RELEASES}/{}/release/{}/report-{id}.json", self.name, rack_schema::address_part(&self.version))))
            .collect();
        let active = self.state == Status::Active;
        CanRecord {
            name: self.name.clone(),
            version: self.version.clone(),
            owner: OWNER.into(),
            description: "A fixture library".into(),
            homepage: format!("https://cans.test/{}", self.name),
            license: "Apache-2.0".into(),
            dependencies: self.deps.iter().chain(&self.build_deps).map(|(n, v)| (n.clone(), v.clone())).collect(),
            kinds: Default::default(),
            archive: Archive { url: can_asset_url(&self.name, &self.version, &d), sha256: d, size_bytes: archive.len() as i64 },
            source_repo: format!("https://github.com/{}/{}", OWNER, self.name),
            source_commit: digest(format!("{}{}", self.name, self.version).as_bytes())[..40].to_string(),
            source_path: ".".into(),
            reviewed: true,
            supported_toolchains: self.toolchains.clone(),
            proof_report_sha256_by_toolchain: reports,
            proof_report_url_by_toolchain: urls,
            state: self.state,
            reason: (!active).then(|| self.reason.clone()),
            published_at: published,
        }
    }
}

/// The release registry's URL of a can archive, named as section 13.3 names it.
pub fn can_asset_url(name: &str, version: &str, digest: &str) -> String {
    let version = rack_schema::address_part(version);
    format!("{RELEASES}/{name}/release/{version}/can-{name}-{version}-{digest}.tar.gz")
}

/// A library whose level() is n, proved.
fn level_source(n: u32) -> String {
    format!("//! A fixture library: its level is {n}.\n\n/// This release's level.\n#[total]\npub fn level() -> u8\n    ensures {{ result ≡ {n} }}\n{{\n    {n}\n}}\n")
}

/// A library whose function returns a dependency's level.
fn caller_source(f: &str, dep: &str) -> String {
    format!("//! A fixture library that calls {dep}.\n\n/// {dep}'s level.\n#[total]\npub fn {f}() -> u8 {{\n    {dep}::level()\n}}\n")
}

/// The fixture libraries of section 14, for toolchain `toolchain`, with `other` a toolchain that the catalog also
/// lists:
///
/// - base 1.0.0, 1.1.0, 1.2.0 and 2.0.0, whose level() is 10, 11, 12 and 20; left and
///   right ask for base 1.0.0 and 1.1.0, a diamond whose MVS selection is 1.1.0, not the
///   newest 1.2.0;
/// - major, which asks for base 2.0.0, another major version;
/// - cycle_a and cycle_b, which ask for each other;
/// - yanked 1.0.0 (yanked) and 1.1.0, and on_yanked, which asks for the yanked one;
/// - revoked 1.0.0 (revoked);
/// - other_toolchain, checked only with `other`;
/// - on_missing, which asks for phantom, which no catalog lists.
pub fn fixtures(toolchain: &str, other: &str) -> Vec<Library> {
    let on = [toolchain];
    vec![
        Library::new("base", "1.0.0", &[], level_source(10), &on),
        Library::new("base", "1.1.0", &[], level_source(11), &on),
        Library::new("base", "1.2.0", &[], level_source(12), &on),
        Library::new("base", "2.0.0", &[], level_source(20), &on),
        Library::new("left", "1.0.0", &[("base", "1.0.0")], caller_source("left", "base"), &on),
        Library::new("right", "1.0.0", &[("base", "1.1.0")], caller_source("right", "base"), &on),
        Library::new("major", "1.0.0", &[("base", "2.0.0")], caller_source("major", "base"), &on),
        Library::new("cycle_a", "1.0.0", &[("cycle_b", "1.0.0")], level_source(1), &on),
        Library::new("cycle_b", "1.0.0", &[("cycle_a", "1.0.0")], level_source(2), &on),
        Library::new("yanked", "1.0.0", &[], level_source(3), &on).with_state(Status::Yanked, "superseded by 1.1.0"),
        Library::new("yanked", "1.1.0", &[], level_source(4), &on),
        Library::new("on_yanked", "1.0.0", &[("yanked", "1.0.0")], caller_source("on_yanked", "yanked"), &on),
        Library::new("revoked", "1.0.0", &[], level_source(5), &on).with_state(Status::Revoked, "a defect"),
        Library::new("other_toolchain", "1.0.0", &[], level_source(6), &[other]),
        Library::new("on_missing", "1.0.0", &[("phantom", "1.0.0")], caller_source("on_missing", "phantom"), &on),
    ]
}

/// Packs each library, puts its archive on the origin when one is given, and returns the
/// records.
pub fn publish(origin: Option<&Origin>, libs: &[Library], published: Time) -> rack_failure::Result<Vec<CanRecord>> {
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

/// Writes, as its author does before publishing it, what the library made by `rack init` in `dir` is and where its homepage is.
pub fn fill_in(dir: &Path) {
    let file = dir.join(rack_project::MANIFEST_FILE);
    let made = std::fs::read_to_string(&file).unwrap();
    let line = |l: &str| match l.split_once(" = ") {
        Some(("description", _)) => "description = \"A library of a test\"\n".to_string(),
        Some(("homepage", _)) => "homepage = \"https://cans.test/library\"\n".to_string(),
        _ => format!("{l}\n"),
    };
    std::fs::write(&file, made.lines().map(line).collect::<String>()).unwrap();
}
