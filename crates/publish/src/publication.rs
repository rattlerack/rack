//! Publication (section 8.5, F14 and F15): a checked build's output, catalogued after its uploads
//! are compared byte for byte, and the maintainer's status and owner changes.

use std::fs;
use std::os::unix::fs::DirBuilderExt;
use std::path::{Path, PathBuf};

use rack_failure::{Code, Error, Result};
use rack_schema::names::ToolchainNames;
use rack_schema::{CanRecord, Change, LedgerEvent, PlatformFile, ProofReport, ProofReportToolchain, Review, ToolchainManifest, ToolchainRecord, Status, Time};
use rack_transport::{Cancel, Cas, Policy};

use crate::archive::archive_name;
use crate::policy::{go_quote, policy_error, MAX_ARCHIVE_BYTES, RULE_MUTATION, RULE_NAME, RULE_REPORT, RULE_REVIEW, RULE_TOOLCHAIN, RULE_STATUS, RULE_UPLOAD};
use crate::index::Index;
use crate::review::{Candidate, Listed, ToolchainSource, asset_url, check_review, report_name, results_name, review};
use crate::state::{State, create_file};
use crate::tree::{Tree, read_regular};

/// The most bytes of a toolchain archive's toolchain.json or files.sha256.
const MAX_TOOLCHAIN_MEMBER: u64 = 64 << 20;

/// The files of a checked build's output folder (rack registry build): the proposed release
/// record, the entry of the index it was built from, the archive and proof report under their
/// asset names, and the build's evidence. Whether a second person reviewed the release, and when
/// it is published, are settled at publication: the proposed record says nobody and the build's time.
pub const RELEASE_FILE: &str = "release.json";
pub const ENTRY_FILE: &str = "entry.toml";
pub const EVIDENCE_DIR: &str = "evidence";
/// The event log of the build, or of the tests, in the folder of that name in the evidence.
pub(crate) const EVENTS_FILE: &str = "events.json";

/// A checked build's output, read back.
#[derive(Debug, Clone)]
pub struct Built {
    pub record: CanRecord,
    /// The bytes of the can's entry in the index when it was built.
    pub entry: Vec<u8>,
    pub archive: Vec<u8>,
    pub report: Vec<u8>,
    pub parsed: ProofReport,
    /// The archive of the release's proof results, when the report names one.
    pub results: Option<Vec<u8>>,
}

/// Reads a checked build's output folder.
pub fn read_built(dir: &Path) -> Result<Built> {
    let data = fs::read(dir.join(RELEASE_FILE))
        .map_err(|e| Error::wrap(Code::InvalidArgument, e, format!("--build {} holds no {RELEASE_FILE}: give the output folder of rack registry build", dir.display())))?;
    let r = CanRecord::parse(&data).map_err(|e| Error::wrap(Code::Policy, e, format!("{RELEASE_FILE} is invalid")).with("rule", RULE_REVIEW))?;
    if r.supported_toolchains.len() != 1 {
        return Err(policy_error(RULE_TOOLCHAIN, RELEASE_FILE, format!("a checked build is checked against one toolchain, but {RELEASE_FILE} names {}", r.supported_toolchains.len())));
    }
    let toolchain = r.supported_toolchains[0].clone();
    let archive = read_asset(dir, &archive_name(&r.name, &r.version, &r.archive.sha256), MAX_ARCHIVE_BYTES as u64)?;
    let report_sha = r.proof_report_sha256_by_toolchain.get(&toolchain).cloned().unwrap_or_default();
    let report = read_asset(dir, &report_name(&r.name, &r.version, &toolchain, &report_sha), rack_schema::MAX_PROOF_REPORT_BYTES as u64)?;
    if rack_project::sha256(&archive) != r.archive.sha256 || archive.len() as i64 != r.archive.size_bytes {
        return Err(policy_error(RULE_MUTATION, &archive_name(&r.name, &r.version, &r.archive.sha256), format!("the archive is not the one {RELEASE_FILE} describes")));
    }
    if rack_project::sha256(&report) != report_sha {
        return Err(policy_error(RULE_REPORT, &report_name(&r.name, &r.version, &toolchain, &report_sha), format!("the proof report is not the one {RELEASE_FILE} names")));
    }
    let parsed = ProofReport::parse(&report).map_err(|e| Error::wrap(Code::Policy, e, "the proof report is invalid").with("rule", RULE_REPORT))?;
    let results = match &parsed.results {
        None => None,
        Some(a) => {
            let name = results_name(&r.name, &r.version, &toolchain, &a.sha256);
            let data = read_asset(dir, &name, rack_schema::MAX_PROOF_RESULTS_BYTES as u64)?;
            if rack_project::sha256(&data) != a.sha256 || data.len() as i64 != a.size_bytes {
                return Err(policy_error(RULE_REPORT, &name, "the proof results are not the ones the proof report names"));
            }
            Some(data)
        }
    };
    let entry = read_asset(dir, ENTRY_FILE, rack_schema::MAX_ENTRY_BYTES as u64)?;
    Ok(Built { record: r, entry, archive, report, parsed, results })
}

pub(crate) fn read_asset(dir: &Path, name: &str, limit: u64) -> Result<Vec<u8>> {
    let p = dir.join(name);
    let meta = fs::symlink_metadata(&p).map_err(|e| Error::wrap(Code::InvalidArgument, e, format!("the build output has no {name}")))?;
    if !meta.file_type().is_file() || meta.len() > limit {
        return Err(Error::new(Code::Integrity, format!("{} is not a regular file of at most {limit} bytes", p.display())));
    }
    read_regular(&p, meta.len())
}

/// A toolchain of the catalog's, as a proof report made with it names it.
fn catalogued(record: &ToolchainRecord, m: &ToolchainManifest) -> ProofReportToolchain {
    ProofReportToolchain { id: record.id.clone(), archive_sha256: record.archive.sha256.clone(), compiler_sha256: m.compiler_sha256.clone(), proof_report_sha256: m.proof_report_sha256.clone() }
}

/// Checks that a proof report is the evidence of exactly this release, built from its reviewed
/// source with this toolchain.
pub(crate) fn check_proved(r: &ProofReport, rec: &CanRecord, toolchain: &ProofReportToolchain) -> Result<()> {
    for (field, have, want) in [
        ("name", &r.name, &rec.name),
        ("version", &r.version, &rec.version),
        ("archiveSha256", &r.archive_sha256, &rec.archive.sha256),
        ("sourceRepo", &r.source_repo, &rec.source_repo),
        ("sourceCommit", &r.source_commit, &rec.source_commit),
        ("sourcePath", &r.source_path, &rec.source_path),
        ("toolchain.id", &r.toolchain.id, &toolchain.id),
        ("toolchain.archiveSha256", &r.toolchain.archive_sha256, &toolchain.archive_sha256),
        ("toolchain.compilerSha256", &r.toolchain.compiler_sha256, &toolchain.compiler_sha256),
        ("toolchain.proofReportSha256", &r.toolchain.proof_report_sha256, &toolchain.proof_report_sha256),
    ] {
        if have != want {
            return Err(policy_error(RULE_REPORT, "", format!("the proof report's {field} is {}, but the release's is {}", go_quote(have), go_quote(want))).with("field", field));
        }
    }
    Ok(())
}

/// Checks the same, and that the report records a run of tests exactly when the can has a test target.
pub(crate) fn check_report(r: &ProofReport, rec: &CanRecord, tree: &Tree, toolchain: &ProofReportToolchain) -> Result<()> {
    check_proved(r, rec, toolchain)?;
    let has_tests = tree.shows_tests();
    if r.test.is_some() != has_tests {
        let (says, has) = if has_tests { ("no", "has some") } else { ("a", "has none") };
        return Err(policy_error(RULE_REPORT, "", format!("the proof report records {says} run of tests, but the can {has}")).with("field", "test"));
    }
    Ok(())
}

/// Checks that a build is of this candidate: of the same entry of the index, and of the archive that its reviewed source gives.
pub(crate) fn check_same(b: &Built, c: &Candidate) -> Result<()> {
    if c.entry != b.entry {
        return Err(policy_error(RULE_MUTATION, ENTRY_FILE, format!("the index's entry of {} is not the one this build was made from: build it again", b.record.name)));
    }
    if b.archive != c.archive {
        return Err(policy_error(RULE_MUTATION, "", "the built archive is not the one rebuilt from the reviewed source"));
    }
    Ok(())
}

/// Fetches release assets from their public URLs.
pub struct Uploads<'a> {
    /// The hosts that the assets are fetched from: the cans' for a can, the toolchains' for a toolchain.
    pub policy: Policy,
    /// A folder for verifying large assets, such as a toolchain archive; what is made in it is
    /// removed afterwards.
    pub scratch: PathBuf,
    pub cancel: &'a Cancel,
}

impl Uploads<'_> {
    /// Fetches a public asset and compares it with the bytes reviewed.
    pub(crate) fn fetch(&self, url: &str, want: &[u8]) -> Result<()> {
        let got = rack_transport::fetch_bytes(self.cancel, &self.policy, url, want.len() as u64)
            .map_err(|e| Error::wrap(Code::Policy, e, format!("cannot fetch the uploaded asset {url}")).with("rule", RULE_UPLOAD).with("url", url))?;
        if got != want {
            return Err(policy_error(
                RULE_UPLOAD,
                "",
                format!("the asset uploaded at {url} is not the reviewed one (sha256 {}, not {})", rack_project::sha256(&got), rack_project::sha256(want)),
            )
            .with("url", url));
        }
        Ok(())
    }
}

/// Catalogues a checked build (section 8.5, F14) of a version that the index lists: it reviews
/// the version again from its repository's `clone`, checks that the entry is byte for byte the one
/// the build was made from, and that the build's record, archive and proof report are exactly what
/// that review and the ledger's toolchain give, fetches the archive, the report and the proof results
/// that the report names from their public release URLs and compares them byte for byte, and
/// appends the publication, or the toolchain's attestation of a published version, to the ledger with
/// the record of who reviewed it.
#[allow(clippy::too_many_arguments)]
pub fn publish(s: &mut State, index: &Index, clone: &Path, build_dir: &Path, reviewed: &Review, toolchains: ToolchainSource, u: &Uploads, now: Time) -> Result<LedgerEvent> {
    let b = read_built(build_dir)?;
    let rec = &b.record;
    let c = review(s, Listed { index, name: &rec.name, version: &rec.version, clone }, &rec.supported_toolchains[0], toolchains, u, now)?;
    check_review(&c, reviewed)?;
    let toolchain = &c.toolchain;
    check_same(&b, &c)?;
    let c = c.with_kinds(rec.kinds.clone())?;
    let want = release_of(&c.change(
        reviewed,
        rec.proof_report_sha256_by_toolchain.get(&toolchain.id).map(String::as_str).unwrap_or(""),
        rec.proof_report_url_by_toolchain.get(&toolchain.id).map(String::as_str).unwrap_or(""),
    ));
    let mut have = rec.clone();
    have.published_at = want.published_at;
    have.reviewed = want.reviewed;
    if !records_equal(&have, &want) {
        return Err(policy_error(RULE_MUTATION, RELEASE_FILE, format!("{RELEASE_FILE} is not the record the reviewed version gives")));
    }
    let report_url = asset_url(&s.config.release_registry, &rec.name, &rec.version, &report_name(&rec.name, &rec.version, &toolchain.id, &rack_project::sha256(&b.report)));
    let have_url = rec.proof_report_url_by_toolchain.get(&toolchain.id).map(String::as_str).unwrap_or("");
    if have_url != report_url {
        return Err(policy_error(RULE_REPORT, RELEASE_FILE, format!("the proof report's URL is {have_url}, not {report_url}")));
    }
    let ledger_toolchain = s.ledger.toolchain(&toolchain.id).cloned().ok_or_else(|| Error::new(Code::Internal, format!("the ledger has no toolchain {}", toolchain.id)))?;
    check_report(&b.parsed, rec, &c.can.tree, &catalogued(&ledger_toolchain, toolchain))?;
    if let Some(a) = &b.parsed.results {
        let want = asset_url(&s.config.release_registry, &rec.name, &rec.version, &results_name(&rec.name, &rec.version, &toolchain.id, &a.sha256));
        if a.url != want {
            return Err(policy_error(RULE_REPORT, "", format!("the proof results' URL is {}, not {want}", a.url)));
        }
    }
    let root = s.root();
    u.fetch(&root.can_url(&rec.archive.url), &b.archive)?;
    u.fetch(&root.can_url(&report_url), &b.report)?;
    if let (Some(a), Some(data)) = (&b.parsed.results, &b.results) {
        u.fetch(&root.can_url(&a.url), data)?;
    }
    let digest = rec.proof_report_sha256_by_toolchain.get(&toolchain.id).cloned().unwrap_or_default();
    s.append(c.change(reviewed, &digest, &report_url), now)
}

/// The release record of a publication or attestation.
pub(crate) fn release_of(c: &Change) -> CanRecord {
    match c {
        Change::Publish { release, .. } | Change::Attest { release, .. } => release.clone(),
        _ => unreachable!("a candidate's change is a publication or an attestation"),
    }
}

fn records_equal(a: &CanRecord, b: &CanRecord) -> bool {
    matches!((rack_schema::canonical(&a.value()), rack_schema::canonical(&b.value())), (Ok(x), Ok(y)) if x == y)
}

/// Adds a toolchain release to the ledger (section 7.2): its record, which must be active, whose
/// archive is fetched from its public release URL and checked against the record's digest and
/// size. A toolchain whose Rattle library has a crate named like a published can is refused: the can
/// keeps its name, and could not be built with it.
pub fn add_toolchain(s: &mut State, record: ToolchainRecord, u: &Uploads, now: Time) -> Result<LedgerEvent> {
    if record.status != Status::Active {
        return Err(policy_error(RULE_STATUS, "", format!("a new toolchain record must be active, not {}", record.status)));
    }
    // Refusals that need no download come first.
    let change = Change::AddToolchain(record.clone());
    s.ledger.apply(&change)?;
    if u.scratch.as_os_str().is_empty() {
        return Err(Error::new(Code::Internal, "verifying a toolchain upload needs a scratch folder"));
    }
    let scratch = make_temp_dir(&u.scratch, "toolchain-upload-").map_err(|e| Error::wrap(Code::Io, e, format!("cannot make a scratch folder in {}", u.scratch.display())))?;
    let cas = Cas::new(&scratch);
    let fetched = cas.fetch(u.cancel, &u.policy, &record.archive.url, &record.archive.sha256, record.archive.size_bytes as u64);
    let names = if fetched.is_ok() { toolchain_members(&cas, &record.id, &record.archive).map(|(manifest, inventory)| ToolchainNames::read(&inventory, &manifest.bazel)) } else { Ok(ToolchainNames::default()) };
    let _ = rack_project::remove_tree(&scratch);
    fetched.map_err(|e| {
        Error::wrap(Code::Policy, e, format!("the toolchain archive uploaded at {} is not the one its record describes", record.archive.url))
            .with("rule", RULE_UPLOAD)
            .with("url", record.archive.url.clone())
    })?;
    if let Some(name) = names?.crates.iter().find(|name| s.ledger.owner(name).is_some()) {
        return Err(policy_error(RULE_NAME, "", format!("toolchain {}'s Rattle library has a crate {name}, which is a published can: a can keeps its name, so the crate needs another", record.id)));
    }
    s.append(change, now)
}

/// Adds a toolchain's file for a platform to the ledger (section 7.4): its record, which must be active, whose archive is
/// fetched from its public address and is the one the record describes, with the compiler, the proof report and the bundled inputs
/// that it names. The file for the platform of the catalog's own toolchains is the catalog's, at another address.
pub fn add_platform_file(s: &mut State, record: PlatformFile, u: &Uploads, now: Time) -> Result<LedgerEvent> {
    let change = Change::AddFile(record.clone());
    s.ledger.apply(&change)?;
    let of = format!("toolchain {} for {}", record.toolchain, record.platform);
    let differs = |what: &str, is: &str, says: &str| if is == says { Ok(()) } else { Err(policy_error(RULE_UPLOAD, "", format!("the {what} of {of} is {is}, and its record says {says}"))) };
    let listed = s.ledger.toolchain(&record.toolchain).cloned().ok_or_else(|| Error::new(Code::Internal, format!("the ledger has no toolchain {}", record.toolchain)))?;
    if record.platform == rack_schema::LINUX_X86_64 {
        differs("archive that the catalog lists", &listed.archive.sha256, &record.archive.sha256)?;
    }
    let scratch = make_temp_dir(&u.scratch, "toolchain-upload-").map_err(|e| Error::wrap(Code::Io, e, format!("cannot make a scratch folder in {}", u.scratch.display())))?;
    let checked = (|| {
        let cas = Cas::new(&scratch);
        cas.fetch(u.cancel, &u.policy, &record.archive.url, &record.archive.sha256, record.archive.size_bytes as u64).map_err(|e| {
            Error::wrap(Code::Policy, e, format!("the archive at {} is not the one its record describes", record.archive.url)).with("rule", RULE_UPLOAD).with("url", record.archive.url.clone())
        })?;
        let (manifest, inventory) = toolchain_members(&cas, &record.toolchain, &record.archive)?;
        differs("version", &manifest.id, &record.toolchain)?;
        differs("target", &manifest.target, rack_schema::platform(&record.platform).map_or(record.platform.as_str(), |p| &p.target))?;
        differs("source commit", &manifest.source_commit, &listed.source_commit)?;
        differs("compiler", &manifest.compiler_sha256, &record.compiler_sha256)?;
        differs("proof report", &manifest.proof_report_sha256, &record.proof_report_sha256)?;
        let inputs = rack_schema::upstream_input_lines(&String::from_utf8_lossy(&inventory), &manifest.bazel);
        differs("set of bundled inputs", &rack_project::sha256(inputs.as_bytes()), &record.upstream_inputs_sha256)
    })();
    let _ = rack_project::remove_tree(&scratch);
    checked?;
    s.append(change, now)
}

/// Yanks, restores or revokes one platform's file of a toolchain, and leaves the others as they are.
pub fn set_platform_file(s: &mut State, toolchain: &str, platform: &str, status: Status, reason: &str, now: Time) -> Result<LedgerEvent> {
    check_reason(reason)?;
    s.append(Change::SetFile { toolchain: toolchain.into(), platform: platform.into(), status, reason: reason.into() }, now)
}

/// The toolchain.json and the files.sha256 of a fetched archive of toolchain `id`.
fn toolchain_members(cas: &Cas, id: &str, archive: &rack_schema::Archive) -> Result<(ToolchainManifest, Vec<u8>)> {
    let opened = || cas.open(&archive.sha256, archive.size_bytes as u64);
    let top = format!("{}{id}", rack_schema::TOOLCHAIN_ARCHIVE_TOP_PREFIX);
    let member = |name: &str| {
        rack_transport::read_member(opened()?, &format!("{top}/{name}"), MAX_TOOLCHAIN_MEMBER)?
            .ok_or_else(|| policy_error(RULE_UPLOAD, "", format!("the toolchain archive at {} has no {top}/{name}", archive.url)))
    };
    let manifest = ToolchainManifest::parse(&member(rack_schema::TOOLCHAIN_MANIFEST_NAME)?).map_err(|e| Error::wrap(Code::Policy, e, "the toolchain's toolchain.json is invalid").with("rule", RULE_UPLOAD))?;
    Ok((manifest, member(rack_schema::TOOLCHAIN_INVENTORY_NAME)?))
}

/// A new folder in `parent`, private to this user whatever the umask, named with rack's temporary
/// prefix and `stem`.
pub(crate) fn make_temp_dir(parent: &Path, stem: &str) -> std::io::Result<PathBuf> {
    for attempt in 0u32..10_000 {
        let nonce = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.subsec_nanos()).unwrap_or(0) ^ (std::process::id() << 8) ^ attempt;
        let dir = parent.join(format!("{}{stem}{nonce:08x}", rack_project::TEMP_PREFIX));
        match fs::DirBuilder::new().mode(0o700).create(&dir) {
            Ok(()) => return Ok(dir),
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(e),
        }
    }
    Err(std::io::Error::new(std::io::ErrorKind::AlreadyExists, "no free name"))
}

fn check_reason(reason: &str) -> Result<()> {
    rack_schema::check_reason(reason).map_err(|e| Error::wrap(Code::InvalidArgument, e, "the reason is invalid"))
}

/// Yanks, restores or revokes a release (sections 8.5 and F15): yanking stops new resolution,
/// revoking blocks every use, and restoring returns a yanked release to active. A revoked
/// release never changes again.
pub fn set_release(s: &mut State, name: &str, version: &str, status: Status, reason: &str, now: Time) -> Result<LedgerEvent> {
    check_reason(reason)?;
    s.append(Change::SetRelease { name: name.into(), version: version.into(), status, reason: reason.into() }, now)
}

/// Yanks, restores or revokes a toolchain; the reason becomes its notes.
pub fn set_toolchain(s: &mut State, id: &str, status: Status, reason: &str, now: Time) -> Result<LedgerEvent> {
    check_reason(reason)?;
    s.append(Change::SetToolchain { id: id.into(), status, reason: reason.into() }, now)
}

/// Gives a can another owner, after the maintainer's separate review of the transfer.
/// Published releases keep their publisher.
pub fn set_owner(s: &mut State, name: &str, owner: &str, reason: &str, now: Time) -> Result<LedgerEvent> {
    check_reason(reason)?;
    rack_schema::check_login_string(owner).map_err(|e| Error::wrap(Code::InvalidArgument, e, "the owner is invalid"))?;
    s.append(Change::SetOwner { name: name.into(), owner: owner.into(), reason: reason.into() }, now)
}

/// The release record that names this proof report, the report's published name, and the record's bytes.
fn naming(s: &State, rec: &CanRecord, toolchain: &str, report: &[u8]) -> Result<(CanRecord, String, Vec<u8>)> {
    let digest = rack_project::sha256(report);
    let name = report_name(&rec.name, &rec.version, toolchain, &digest);
    let mut release = rec.clone();
    release.proof_report_sha256_by_toolchain = [(toolchain.to_string(), digest)].into();
    release.proof_report_url_by_toolchain = [(toolchain.to_string(), asset_url(&s.config.release_registry, &rec.name, &rec.version, &name))].into();
    let data = rack_schema::canonical(&release.value()).map_err(|e| Error::wrap(Code::Internal, e, format!("cannot encode {RELEASE_FILE}")))?;
    CanRecord::parse(&data).map_err(|e| Error::wrap(Code::Internal, e, format!("{RELEASE_FILE} would be invalid")))?;
    Ok((release, name, data))
}

/// Puts a proof report in the place of the one, `old`, that the output `dir` of a checked build has, and has its release record `rec` name
/// it. It returns that record.
pub(crate) fn replace_report(s: &State, rec: &CanRecord, old: &[u8], report: &[u8], dir: &Path) -> Result<CanRecord> {
    let toolchain = &rec.supported_toolchains[0];
    let (release, name, data) = naming(s, rec, toolchain, report)?;
    create_file(&dir.join(name), report, 0o644)?;
    rack_project::write_file_atomic(&dir.join(RELEASE_FILE), &data, 0o644)?;
    let gone = dir.join(report_name(&rec.name, &rec.version, toolchain, &rack_project::sha256(old)));
    fs::remove_file(&gone).map_err(|e| Error::wrap(Code::Io, e, format!("cannot remove {}", gone.display())))?;
    Ok(release)
}

/// Writes a checked build's output in `out`, which exists: the candidate's archive and its proof
/// report under their asset names, the entry it was built from, and the release record that names
/// the archive and report. It returns that record.
pub fn write_built(s: &State, c: &Candidate, report: &[u8], out: &Path) -> Result<CanRecord> {
    let parsed = ProofReport::parse(report).map_err(|e| Error::wrap(Code::Internal, e, "the proof report is invalid"))?;
    let rec = &c.record;
    let ledger_toolchain = s.ledger.toolchain(&c.toolchain.id).cloned().ok_or_else(|| Error::new(Code::Internal, format!("the ledger has no toolchain {}", c.toolchain.id)))?;
    let toolchain = catalogued(&ledger_toolchain, &c.toolchain);
    // A build's own report has no run of the tests yet, whether or not the can has some.
    if parsed.test.is_some() { check_report(&parsed, rec, &c.can.tree, &toolchain)? } else { check_proved(&parsed, rec, &toolchain)? }
    let (release, name, data) = naming(s, rec, &c.toolchain.id, report)?;
    for (file, bytes) in [(archive_name(&rec.name, &rec.version, &rec.archive.sha256), c.archive.as_slice()), (name, report), (ENTRY_FILE.to_string(), c.entry.as_slice()), (RELEASE_FILE.to_string(), data.as_slice())] {
        create_file(&out.join(file), bytes, 0o644)?;
    }
    Ok(release)
}
