//! The proofs of a published release on a platform (section 7.4): its checked build there, and what the platform list
//! then says of it. Linux's are the catalog's own, which publication records.

use std::path::Path;

use rack_failure::{Code, Error, Result};
use rack_schema::{CanRecord, Change, LINUX_X86_64, LedgerEvent, Manifest, PlatformFile, PlatformProof, ProofReport, ProofReportToolchain, Time, ToolchainManifest};
use rack_transport::{CAN_LIMITS, Cancel, Cas, Policy};

use crate::archive::archive_root;
use crate::build::{Checker, Subject, checked, toolchain_on};
use crate::policy::{RULE_REPORT, RULE_SOURCE, RULE_STATUS, RULE_TOOLCHAIN, policy_error, read_manifest};
use crate::publication::{Uploads, check_report, make_temp_dir, read_asset};
use crate::review::{asset_url, report_name, results_name};
use crate::snapshot::{prepare_out, write_new};
use crate::state::State;
use crate::tree::{Tree, read_dir};

/// The file of a platform's checked build that says what it proved: the record for the platform list.
pub const PROOF_FILE: &str = "platform-proof.json";

/// A published release as its archive has it, and the platform's file of the toolchain it is checked with.
struct Release {
    record: CanRecord,
    file: PlatformFile,
    tree: Tree,
    manifest: Manifest,
}

/// The ledger's records of a release and of a toolchain's file for a platform.
fn records(s: &State, name: &str, version: &str, toolchain: &str, platform: &str) -> Result<(CanRecord, PlatformFile)> {
    if platform == LINUX_X86_64 {
        return Err(policy_error(RULE_STATUS, "", format!("the catalog itself lists the proofs on {platform}: `rack registry build` checks a release there")));
    }
    let record = s.ledger.release(name, version).ok_or_else(|| policy_error(RULE_STATUS, "", format!("{name}@{version} is not published")))?;
    let file = s.ledger.files.iter().find(|f| f.toolchain == toolchain && f.platform == platform);
    let file = file.ok_or_else(|| policy_error(RULE_TOOLCHAIN, "", format!("the ledger has no file of toolchain {toolchain} for {platform}")))?;
    Ok((record.clone(), file.clone()))
}

/// Takes a published release from its archive, whose digest the ledger has: its source was reviewed when it was published, so
/// neither the index nor its repository is asked again. `scratch` is a folder to unpack it in.
fn release(s: &State, (record, file): (CanRecord, PlatformFile), cancel: &Cancel, policy: &Policy, scratch: &Path) -> Result<Release> {
    let io = |e: std::io::Error| Error::wrap(Code::Io, e, format!("cannot make a folder in {}", scratch.display()));
    let dir = make_temp_dir(scratch, "release-").map_err(io)?;
    let tree = (|| {
        let cas = Cas::new(dir.join("cas"));
        let size = record.archive.size_bytes as u64;
        let archive = cas.fetch(cancel, policy, &s.root().can_url(&record.archive.url), &record.archive.sha256, size).and_then(|_| cas.open(&record.archive.sha256, size))?;
        let unpacked = dir.join("can");
        rack_transport::extract(archive, &unpacked, CAN_LIMITS, &archive_root(&record.name, &record.version))?;
        read_dir(&unpacked, &|_| false)
    })();
    rack_project::remove_tree(&dir).map_err(|e| Error::wrap(Code::Io, e, format!("cannot remove {}", dir.display())))?;
    let tree = tree?;
    let manifest = read_manifest(&tree)?;
    Ok(Release { record, file, tree, manifest })
}

impl Release {
    /// The toolchain as a proof report made on this platform names it.
    fn toolchain(&self) -> ProofReportToolchain {
        let f = &self.file;
        ProofReportToolchain { id: f.toolchain.clone(), archive_sha256: f.archive.sha256.clone(), compiler_sha256: f.compiler_sha256.clone(), proof_report_sha256: f.proof_report_sha256.clone() }
    }
}

/// Refuses a release whose crate says that it does not support the platform, which the compiler would only after most of a build.
fn check_targets(r: &Release) -> Result<()> {
    let target = rack_schema::rattle_target(&r.file.platform).ok_or_else(|| Error::new(Code::Internal, format!("no target of Rattle's is known for {}", r.file.platform)))?;
    let root = ["src/lib.rt", "src/lib.rs"].into_iter().find_map(|p| Some((p, std::str::from_utf8(r.tree.get(p)?).ok()?)));
    if let Some((path, text)) = root
        && let Some((line, targets)) = rack_source::written_targets(text)
        && !targets.iter().any(|t| t == target)
    {
        let (name, version) = (&r.record.name, &r.record.version);
        return Err(policy_error(
            RULE_SOURCE,
            path,
            format!("{name}@{version} does not support {target}: line {line} of its {path} names {} alone, in #![targets(…)]. Its author adds \"{target}\" to that line, or takes the line out, in a new version", targets.join(" and ")),
        )
        .with("line", line.to_string()));
    }
    Ok(())
}

/// The address that a file of a release is published at.
fn url_of(s: &State, record: &CanRecord, file: &str) -> String {
    asset_url(&s.config.release_registry, &record.name, &record.version, file)
}

/// Checks a published release on the platform that this host is, with every proof checked and its tests run, and writes to
/// `out`, a new folder, the proof report, the proof results where the toolchain's rules record them, the record for the
/// platform list and the build's evidence. `toolchain` is the installed one, from the archive of the digest `archive`.
#[allow(clippy::too_many_arguments)]
pub fn prove(s: &State, (name, version): (&str, &str), platform: &str, toolchain: &ToolchainManifest, archive: &str, check: Checker, cas: &Cas, cancel: &Cancel, policy: &Policy, out: &Path, now: Time) -> Result<PlatformProof> {
    let found = records(s, name, version, &toolchain.id, platform)?;
    if found.1.archive.sha256 != archive {
        return Err(Error::new(Code::Integrity, format!("the installed toolchain {} came from the archive {archive}, and the ledger's for {platform} is {}", toolchain.id, found.1.archive.sha256)));
    }
    let mut proof = PlatformProof { name: name.into(), version: version.into(), toolchain: toolchain.id.clone(), platform: platform.into(), report_sha256: String::new(), report_url: String::new() };
    // Whether the ledger would take it does not depend on the report, which the build has yet to write.
    s.ledger.apply(&Change::Prove(proof.clone()))?;
    prepare_out(out)?;
    let release = release(s, found, cancel, policy, out)?;
    check_targets(&release)?;
    let subject = Subject { record: &release.record, tree: &release.tree, manifest: &release.manifest, toolchain, toolchain_archive: archive, platform: Some(platform) };
    let report = checked(s, &subject, check, cas, cancel, policy, out, now)?;
    check_report(&ProofReport::parse(&report).map_err(|e| Error::wrap(Code::Internal, e, "the proof report is invalid"))?, &release.record, &release.tree, &release.toolchain())?;
    proof.report_sha256 = rack_project::sha256(&report);
    let file = report_name(name, version, &toolchain_on(&toolchain.id, platform), &proof.report_sha256);
    proof.report_url = url_of(s, &release.record, &file);
    let data = rack_schema::canonical(&proof.value()).map_err(|e| Error::wrap(Code::Internal, e, format!("cannot encode {PROOF_FILE}")))?;
    PlatformProof::parse(&data).map_err(|e| Error::wrap(Code::Internal, e, format!("{PROOF_FILE} would be invalid")))?;
    write_new(&out.join(file), &report)?;
    write_new(&out.join(PROOF_FILE), &data)?;
    Ok(proof)
}

/// Records that a release's proofs passed on a platform, from the output of [`prove`]: its report is of exactly the published
/// release and of the platform's toolchain, and the report and the results it names are fetched from their public addresses and
/// compared byte for byte.
pub fn add_proof(s: &mut State, dir: &Path, u: &Uploads, now: Time) -> Result<LedgerEvent> {
    let data = read_asset(dir, PROOF_FILE, rack_schema::MAX_PROOF_REPORT_BYTES as u64)?;
    let proof = PlatformProof::parse(&data).map_err(|e| Error::wrap(Code::Policy, e, format!("{PROOF_FILE} is invalid")).with("rule", RULE_REPORT))?;
    let change = Change::Prove(proof.clone());
    s.ledger.apply(&change)?;
    let release = release(s, records(s, &proof.name, &proof.version, &proof.toolchain, &proof.platform)?, u.cancel, &u.policy, &u.scratch)?;
    let checked_with = toolchain_on(&proof.toolchain, &proof.platform);
    let name = report_name(&proof.name, &proof.version, &checked_with, &proof.report_sha256);
    let report = read_asset(dir, &name, rack_schema::MAX_PROOF_REPORT_BYTES as u64)?;
    if rack_project::sha256(&report) != proof.report_sha256 {
        return Err(policy_error(RULE_REPORT, &name, format!("the proof report is not the one {PROOF_FILE} names")));
    }
    let want = url_of(s, &release.record, &name);
    if proof.report_url != want {
        return Err(policy_error(RULE_REPORT, PROOF_FILE, format!("the proof report's URL is {}, not {want}", proof.report_url)));
    }
    let parsed = ProofReport::parse(&report).map_err(|e| Error::wrap(Code::Policy, e, "the proof report is invalid").with("rule", RULE_REPORT))?;
    check_report(&parsed, &release.record, &release.tree, &release.toolchain())?;
    let root = s.root();
    u.fetch(&root.can_url(&proof.report_url), &report)?;
    if let Some(a) = &parsed.results {
        let name = results_name(&proof.name, &proof.version, &checked_with, &a.sha256);
        let want = url_of(s, &release.record, &name);
        if a.url != want {
            return Err(policy_error(RULE_REPORT, "", format!("the proof results' URL is {}, not {want}", a.url)));
        }
        let results = read_asset(dir, &name, rack_schema::MAX_PROOF_RESULTS_BYTES as u64)?;
        if rack_project::sha256(&results) != a.sha256 || results.len() as i64 != a.size_bytes {
            return Err(policy_error(RULE_REPORT, &name, "the proof results are not the ones the proof report names"));
        }
        u.fetch(&root.can_url(&a.url), &results)?;
    }
    s.append(change, now)
}
