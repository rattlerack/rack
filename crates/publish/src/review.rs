//! The review of a version that the index lists (sections 8.4 and 8.5), read from a clone of the
//! can's own repository at the commit the index names.

use std::path::Path;

use rack_failure::{Code, Error, Result};
use rack_project::MANIFEST_FILE;
use rack_registry::{Catalogs, Mode, Release, Roots, Running};
use rack_schema::names::ToolchainNames;
use rack_schema::{CanKind, Archive, CanRecord, Change, Manifest, ReadFrom, Review, ToolchainManifest, Status, Time, address_part};
use rack_trust::Catalog;

use crate::archive::{archive_name, pack};
use crate::index::Index;
use crate::policy::{Can, RULE_DEPENDENCY, RULE_DUPLICATE, RULE_MANIFEST, RULE_MUTATION, RULE_NAME, RULE_REVIEW, RULE_TOOLCHAIN, RULE_STATUS, check_can, policy_error, read_manifest};
use crate::state::State;
use crate::proof::published_tree;
use crate::publication::Uploads;
use crate::recipe::Packaged;
use crate::tree::{Git, NotHeld, Tree};

/// The product the release registry publishes toolchains as. A can is published as a product of its
/// own name.
pub const TOOLCHAIN_PRODUCT: &str = "rattle-toolchain";
/// The channel toolchains and cans are published on.
pub const CHANNEL: &str = "release";

/// The published file name of a proof report.
pub fn report_name(name: &str, version: &str, toolchain: &str, digest: &str) -> String {
    format!("proof-{name}-{version}-toolchain-{toolchain}-{digest}.json")
}

/// The published file name of a release's proof results with a toolchain.
pub fn results_name(name: &str, version: &str, toolchain: &str, digest: &str) -> String {
    format!("results-{name}-{version}-toolchain-{toolchain}-{digest}.tar.gz")
}

/// The URL a release registry publishes a file of a product's version at.
pub fn asset_url(registry: &str, product: &str, version: &str, file: &str) -> String {
    format!("{registry}/{product}/{CHANNEL}/{}/{}", address_part(version), address_part(file))
}

/// Gives the toolchain.json of an installed toolchain.
pub type ToolchainSource<'a> = &'a dyn Fn(&str) -> Result<(ToolchainManifest, ToolchainNames)>;

/// A version to review: the index that lists it, and a clone of its repository.
#[derive(Clone, Copy)]
pub struct Listed<'a> {
    pub index: &'a Index,
    pub name: &'a str,
    pub version: &'a str,
    pub clone: &'a Path,
}

/// A version that passed review: its source, and the release record it would be published as, all
/// but its proof report.
#[derive(Debug, Clone)]
pub struct Candidate {
    /// The bytes of the can's entry in the index.
    pub entry: Vec<u8>,
    pub can: Can,
    /// What the can would have of its author's files and cannot hold, each with the reason; none for a published version.
    pub not_held: Vec<NotHeld>,
    /// The digest of the recipe that packages the can, or none when its author does.
    pub recipe: Option<String>,
    /// The can's canonical archive.
    pub archive: Vec<u8>,
    /// Whether publication adds a new version, or adds a toolchain to a published one.
    pub attest: bool,
    /// The toolchain.json of the toolchain the release is checked against.
    pub toolchain: ToolchainManifest,
    /// The release record, with no proof report: its state active, its one toolchain the target, and
    /// publishedAt the published record's for an attestation or the review's time otherwise.
    /// Whether a second person reviewed it is not known before its review is recorded, and
    /// the record says until then that nobody did.
    pub record: CanRecord,
}

impl Candidate {
    /// The change publication would make, as the ledger names it.
    pub fn kind(&self) -> &'static str {
        if self.attest { rack_schema::CHANGE_ATTEST } else { rack_schema::CHANGE_PUBLISH }
    }

    /// The same of these kinds, as its build has them: those that its source shows, and with a build script [`CanKind::InstalledFiles`].
    pub(crate) fn with_kinds(&self, kinds: std::collections::BTreeSet<CanKind>) -> Result<Candidate> {
        let told: Vec<&CanKind> = kinds.symmetric_difference(&self.record.kinds).collect();
        let script = self.can.tree.get(rack_project::SCRIPT_FILE).is_some();
        if told.iter().any(|k| **k != CanKind::InstalledFiles || !script) {
            return Err(policy_error(RULE_REVIEW, "", format!("the record of {}@{} is not of the kinds that its source is", self.record.name, self.record.version)).with("field", "kinds"));
        }
        Ok(Candidate { record: CanRecord { kinds, ..self.record.clone() }, ..self.clone() })
    }

    /// The candidate's change with its review and a proof report.
    pub fn change(&self, review: &Review, report_sha256: &str, report_url: &str) -> Change {
        let mut r = self.record.clone();
        let toolchain = r.supported_toolchains[0].clone();
        r.reviewed = review.reviewer.is_some();
        r.proof_report_sha256_by_toolchain = [(toolchain.clone(), report_sha256.to_string())].into();
        r.proof_report_url_by_toolchain = [(toolchain, report_url.to_string())].into();
        let review = review.clone();
        if self.attest { Change::Attest { release: r, review } } else { Change::Publish { release: r, review } }
    }

    /// A review such as the candidate may yet have, for asking the ledger everything but whether
    /// a second person reviewed it. A `published` release has said that already, and never says another.
    fn review_to_come(&self, published: Option<&CanRecord>) -> Review {
        Review {
            name: self.record.name.clone(),
            version: self.record.version.clone(),
            submitter: self.record.owner.clone(),
            index_commit: String::new(),
            reviewer: published.is_none_or(|p| p.reviewed).then(String::new),
            recipe: self.recipe.clone(),
        }
    }
}

impl State {
    /// An installed toolchain's toolchain.json, after checking that it is the ledger's toolchain of that id.
    fn ledger_toolchain(&self, toolchains: ToolchainSource, id: &str) -> Result<(ToolchainManifest, ToolchainNames)> {
        let Some(record) = self.ledger.toolchain(id) else {
            return Err(policy_error(RULE_TOOLCHAIN, "", format!("the ledger has no toolchain {id}")));
        };
        let (m, names) = toolchains(id)?;
        m.match_record(record).map_err(|e| Error::wrap(Code::Integrity, e, format!("the installed toolchain {id} is not the ledger's")))?;
        Ok((m, names))
    }

    /// Refuses a can whose name the toolchain it is checked with has for something of its own.
    fn check_name(&self, name: &str, toolchain: &ToolchainManifest, names: &ToolchainNames) -> Result<()> {
        match names.clash(name, self.ledger.owner(name).is_none()) {
            Some(why) => Err(policy_error(RULE_NAME, MANIFEST_FILE, format!("{name} {why} {}: a can needs a name of its own", toolchain.id))),
            None => Ok(()),
        }
    }

    /// Refuses a can whose tests need cans of their own, unless a user of it can be spared them: the toolchain's rules have to be
    /// able to leave its tests out, and each of those cans has to be a release that the check of this one can use. The
    /// record names none of them, so the ledger's own rules do not see them.
    fn check_test_dependencies(&self, m: &Manifest, toolchain: &ToolchainManifest, names: &ToolchainNames, now: Time) -> Result<()> {
        if m.test_dependencies.is_empty() {
            return Ok(());
        }
        if !names.can_leave_tests_out {
            return Err(policy_error(RULE_TOOLCHAIN, MANIFEST_FILE, no_test_dependencies(&toolchain.id)));
        }
        self.discover(m, &toolchain.id, now).map(drop)
    }

    /// The releases that the check of a can reads, for its tests too, from the ledger as it is.
    pub(crate) fn discover(&self, m: &Manifest, toolchain: &str, now: Time) -> Result<Vec<Release>> {
        let payload = self.ledger.whole(&self.config.registry_id, 1, now);
        let cat = Catalog { envelope: vec![], payload: vec![], parsed: payload, platforms: None, later: vec![] };
        let found = rack_registry::discover(Catalogs { snapshot: &cat.parsed, latest: &cat }, &Running::for_registry(toolchain), &Roots::project(&m.name, m.asks(ReadFrom::Folder)), Mode::ForNewLock)
            .map_err(|e| Error::wrap(Code::Policy, e, format!("the dependencies of {}@{} cannot be resolved from the ledger", m.name, m.version)).with("rule", RULE_DEPENDENCY))?;
        Ok(found.exposed(&cat))
    }

    /// The releases that the check of a can reads and that the ledger has not checked with `toolchain`, each NAME@VERSION. None where that is not all that its
    /// dependencies lack.
    fn unchecked(&self, m: &Manifest, toolchain: &str, now: Time) -> Vec<String> {
        let cat = Catalog { envelope: vec![], payload: vec![], parsed: self.ledger.whole(&self.config.registry_id, 1, now), platforms: None, later: vec![] };
        let running = Running::for_user(toolchain, rack_schema::LINUX_X86_64);
        let found = rack_registry::discover(Catalogs { snapshot: &cat.parsed, latest: &cat }, &running, &Roots::project(&m.name, m.asks(ReadFrom::Folder)), Mode::ForNewLock);
        let releases = found.map(|f| f.exposed(&cat)).unwrap_or_default();
        releases.iter().map(|r| &r.record).filter(|r| !r.supported_toolchains.iter().any(|t| t == toolchain)).map(|r| rack_registry::key(&r.name, &r.version)).collect()
    }

    /// The refusal of a can for its dependencies, with what has to be checked with which toolchain where that would mend it.
    fn naming_unchecked(&self, e: Error, m: &Manifest, toolchain: &str, now: Time) -> Error {
        let unchecked = if e.text("rule") == Some(RULE_DEPENDENCY) { self.unchecked(m, toolchain, now) } else { vec![] };
        if unchecked.is_empty() { e } else { e.with("toolchain", toolchain).with("unchecked", unchecked.join(" ")) }
    }
}

/// Why a toolchain takes no crate with test-only cans.
pub fn no_test_dependencies(toolchain: &str) -> String {
    format!("[test-dependencies] needs a toolchain that can leave a crate's tests out, and {toolchain} cannot: whoever used the crate would build its tests, and need their cans")
}

/// Reviews a version that the index lists against the publication policy and the ledger (sections
/// 8.4 and 8.5): that its commit is on a branch or tag of its repository, the can's files, licence
/// and generated Bazel files, that the archive made from them is the one the index names by its
/// digest, and that the ledger lets the can's owner publish this version checked against the
/// target toolchain. It reads only the commit, never the clone's working tree, and runs nothing of the
/// can's. A published version is its archive, held to the digest that the ledger and the index both name: what was compared with the commit when it was
/// published is not made from it again, so no later rule of which files a can has changes one. The target is the toolchain of the can's rack.toml (an empty `target`), or another one, which
/// is added to a published version. Each toolchain must be installed and be the ledger's.
pub fn review(s: &State, listed: Listed, target: &str, toolchains: ToolchainSource, u: &Uploads, now: Time) -> Result<Candidate> {
    let (indexed, v) = listed.index.version(listed.name, listed.version)?;
    let published = s.ledger.release(listed.name, listed.version);
    if v.state != Status::Active && published.is_none() {
        return Err(policy_error(RULE_STATUS, "", format!("{}@{} is {} in the index and was never published: it is not published now", listed.name, listed.version, v.state)));
    }
    let git = Git::new(listed.clone);
    git.check_source(v)?;
    let recipe = listed.index.recipe(listed.name, v)?;
    let from = match (published, recipe) {
        (Some(p), _) => {
            check_same_source(p, v)?;
            From::Archive(published_tree(s, p, u)?)
        }
        (None, None) => {
            let (tree, not_held) = git.read_version(v)?;
            From::Author(tree, not_held)
        }
        (None, Some((recipe, file))) => From::Recipe(Box::new(git.package(&v.commit, &v.folder, recipe, &file)?)),
    };
    let selected = match &from {
        From::Archive(tree) | From::Author(tree, _) => read_manifest(tree)?.toolchain,
        From::Recipe(p) => p.manifest.toolchain.clone(),
    };
    let target = if target.is_empty() { selected.clone() } else { target.to_string() };
    let (own, own_names) = s.ledger_toolchain(toolchains, &selected)?;
    let (target_toolchain, target_names) = if target != selected { s.ledger_toolchain(toolchains, &target)? } else { (own.clone(), own_names.clone()) };
    let (tree, not_held) = match from {
        From::Archive(tree) => (tree, vec![]),
        From::Author(tree, not_held) => (tree, not_held),
        // The build holds these against the sources of the cans below it.
        From::Recipe(p) => (p.tree(&own, &v.foreign, &rack_project::Given::of_table(&v.libraries))?, p.not_held),
    };
    let can = check_can(&tree, &own)?;
    let m = &can.manifest;
    if m.name != listed.name || m.version != listed.version {
        return Err(policy_error(RULE_MANIFEST, MANIFEST_FILE, format!("rack.toml is {}@{}, but the index lists it as {}@{}", m.name, m.version, listed.name, listed.version)));
    }
    s.check_name(&m.name, &own, &own_names)?;
    s.check_name(&m.name, &target_toolchain, &target_names)?;
    s.check_test_dependencies(m, &target_toolchain, &target_names, now).map_err(|e| s.naming_unchecked(e, m, &target, now))?;
    let archive = pack(&m.name, &m.version, &tree)?;
    let digest = rack_project::sha256(&archive);
    if digest != v.sha256 {
        return Err(policy_error(
            RULE_MUTATION,
            "",
            format!("{}@{} is not the can the index names: the archive of its source at commit {} has sha256 {digest}, not {}", m.name, m.version, v.commit, v.sha256),
        ));
    }
    let record = CanRecord {
        owner: indexed.entry.owner.clone(),
        archive: Archive { url: asset_url(&s.config.release_registry, &m.name, &m.version, &archive_name(&m.name, &m.version, &digest)), sha256: digest, size_bytes: archive.len() as i64 },
        source_repo: v.repository.clone(),
        source_commit: v.commit.clone(),
        source_path: v.folder.clone(),
        ..unproved_record(&can, &archive, target.clone(), published.map_or(now, |p| p.published_at))
    };
    let c = Candidate { entry: indexed.data.clone(), can, not_held, recipe: v.recipe.clone(), archive, attest: published.is_some(), toolchain: target_toolchain, record };
    // Whether the ledger would take the change does not depend on the proof report, which the
    // checked build has yet to write, nor on what that build says of a published release, whose kinds are known.
    let known = c.with_kinds(published.map_or(c.record.kinds.clone(), |p| p.kinds.clone()))?;
    s.ledger.apply(&known.change(&known.review_to_come(published), "", "")).map_err(|e| s.naming_unchecked(e, &c.can.manifest, &target, now))?;
    Ok(c)
}

/// What the registry's record of a can says by the can itself, before its proofs are checked. Where it comes from, who owns it and where its
/// archive lies is left empty.
fn unproved_record(can: &crate::policy::Can, archive: &[u8], toolchain: String, published_at: Time) -> CanRecord {
    let m = &can.manifest;
    CanRecord {
        name: m.name.clone(),
        version: m.version.clone(),
        owner: String::new(),
        description: can.metadata.description.clone(),
        homepage: can.metadata.homepage.clone(),
        license: can.metadata.license.clone(),
        dependencies: m.asks(ReadFrom::Registry),
        kinds: shown_kinds(can),
        archive: Archive { url: String::new(), sha256: rack_project::sha256(archive), size_bytes: archive.len() as i64 },
        source_repo: String::new(),
        source_commit: String::new(),
        source_path: String::new(),
        reviewed: false,
        supported_toolchains: vec![toolchain],
        proof_report_sha256_by_toolchain: Default::default(),
        proof_report_url_by_toolchain: Default::default(),
        state: Status::Active,
        reason: None,
        published_at,
    }
}

/// The record that a can which its author has just prepared will have in the registry, as far as those that use it are resolved by it, and
/// its archive.
pub fn record_to_come(tree: &crate::tree::Tree, toolchain: &ToolchainManifest, now: Time) -> Result<(CanRecord, Vec<u8>)> {
    let can = check_can(tree, toolchain)?;
    let archive = pack(&can.manifest.name, &can.manifest.version, tree)?;
    Ok((unproved_record(&can, &archive, toolchain.id.clone(), now), archive))
}

/// The kinds that a can is of by its source. Whether its build script leaves files to install is told by the build.
fn shown_kinds(can: &crate::policy::Can) -> std::collections::BTreeSet<CanKind> {
    let programs = can.manifest.kind == "bin" && can.tree.files.iter().any(|f| f.path.starts_with(&format!("{}/", rack_project::BINS)));
    let licence = rack_schema::Expr::parse(&can.metadata.license).expect("a can that passed the policy has a licence that is read");
    // A rack that takes a can with a build script takes any file in it.
    let files = can.tree.files.iter().filter(|f| rack_licenses::terms(&f.path).is_some()).map(|f| rack_licenses::TermsFile::of(&f.path)).collect::<Vec<_>>();
    let terms = can.tree.get(rack_project::SCRIPT_FILE).is_none() && rack_licenses::names_terms(&licence, &files);
    programs.then_some(CanKind::Programs).into_iter().chain(can.has_libraries.then_some(CanKind::Libraries)).chain(can.manifest.has_settings().then_some(CanKind::Settings)).chain(terms.then_some(CanKind::Terms)).collect()
}

/// Refuses an entry that names another source or archive for a published version than the ledger has.
fn check_same_source(p: &CanRecord, v: &rack_schema::EntryVersion) -> Result<()> {
    let same = [("repository", &p.source_repo, &v.repository), ("commit", &p.source_commit, &v.commit), ("folder", &p.source_path, &v.folder), ("sha256", &p.archive.sha256, &v.sha256)];
    match same.into_iter().find(|(_, had, has)| had != has) {
        None => Ok(()),
        Some((field, had, has)) => Err(policy_error(RULE_DUPLICATE, "", format!("{}@{} is published with the {field} {had}, and the index names {has}", p.name, p.version))),
    }
}

/// A version's can: as it was published, as its author has it, or as a recipe packages it.
enum From {
    Archive(Tree),
    Author(Tree, Vec<NotHeld>),
    Recipe(Box<Packaged>),
}

/// Checks that a review record is of this candidate.
pub(crate) fn check_review(c: &Candidate, r: &Review) -> Result<()> {
    if r.name != c.record.name || r.version != c.record.version {
        return Err(policy_error(RULE_REVIEW, "", format!("the review is of {}@{}, not of {}@{}", r.name, r.version, c.record.name, c.record.version)));
    }
    if r.recipe != c.recipe {
        let says = |r: &Option<String>| r.clone().unwrap_or_else(|| "none".into());
        return Err(policy_error(RULE_REVIEW, "", format!("the review names the recipe {}, and the index {}", says(&r.recipe), says(&c.recipe))));
    }
    Ok(())
}
