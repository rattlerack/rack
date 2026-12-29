//! Search and show the cans of the verified catalog (rack search and rack info, section
//! 8.2, F06).

use std::collections::BTreeMap;

use rack_failure::{Code, Error, Result};
use rack_schema::{CanRecord, Payload, Status};

use crate::words::Query;

/// The most cans rack search lists.
pub const MAX_SEARCH_RESULTS: usize = 100;

/// The bound on a search query.
pub const MAX_QUERY_BYTES: usize = 256;

/// One can rack search lists: its newest active release.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Hit {
    pub name: String,
    pub description: String,
    pub latest: String,
    pub supported_toolchains: Vec<String>,
}

/// rack search's result.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SearchResult {
    pub catalog_sequence: i64,
    pub cans: Vec<Hit>,
    /// More than [`MAX_SEARCH_RESULTS`] cans matched.
    pub truncated: bool,
}

/// Each can's newest active release, by numeric version, keyed by name.
fn latest_active(p: &Payload) -> BTreeMap<&str, &CanRecord> {
    let mut latest: BTreeMap<&str, &CanRecord> = BTreeMap::new();
    for r in &p.cans {
        if r.state != Status::Active {
            continue;
        }
        match latest.get(r.name.as_str()) {
            Some(l) if !rack_schema::version_less(&l.version, &r.version) => {}
            _ => {
                latest.insert(&r.name, r);
            }
        }
    }
    latest
}

/// Validates a search query: UTF-8 of at most 256 bytes with no control characters.
pub fn check_query(query: &str) -> Result<()> {
    if query.len() > MAX_QUERY_BYTES {
        return Err(Error::new(Code::InvalidArgument, format!("the query must be UTF-8 of at most {MAX_QUERY_BYTES} bytes")));
    }
    if query.chars().any(|r| r < '\u{20}' || r == '\u{7f}') {
        return Err(Error::new(Code::InvalidArgument, "the query has a control character"));
    }
    Ok(())
}

/// Lists the cans whose name and description have every word of the query, as `words` reads
/// them; an empty query lists every can. Each is listed by its newest active release, at most
/// 100: those with a word in their name first, then those with a whole word, and of them those
/// that have it earlier; else by name. A can with no active release is not listed.
pub fn search(p: &Payload, query: &str) -> Result<SearchResult> {
    check_query(query)?;
    let query = Query::read(query);
    let mut found: Vec<_> = latest_active(p).into_values().filter_map(|r| Some((query.place(&r.name, &r.description)?, r))).collect();
    // The sort keeps the order by name.
    found.sort_by_key(|(place, _)| *place);
    let truncated = found.len() > MAX_SEARCH_RESULTS;
    let hit = |(_, r): (_, &CanRecord)| Hit { name: r.name.clone(), description: r.description.clone(), latest: r.version.clone(), supported_toolchains: r.supported_toolchains.clone() };
    Ok(SearchResult { catalog_sequence: p.sequence, cans: found.into_iter().take(MAX_SEARCH_RESULTS).map(hit).collect(), truncated })
}

/// One toolchain's proof report of a release.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProofReport {
    pub toolchain: String,
    pub sha256: String,
    pub url: String,
}

/// A release's source archive.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InfoArchive {
    pub url: String,
    pub sha256: String,
    pub size_bytes: i64,
}

/// One version of a can and its state.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InfoVersion {
    pub version: String,
    pub state: String,
    pub reason: Option<String>,
}

/// What a release no second person reviewed is said to be.
pub const NOT_REVIEWED: &str = "not reviewed: nobody but its author and the registry's maintainer has read it";

/// rack info's result: one release's immutable record, its status, its can's owner, and the
/// can's versions.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InfoResult {
    pub catalog_sequence: i64,
    pub name: String,
    pub version: String,
    pub owner: String,
    pub publisher: String,
    pub description: String,
    pub homepage: String,
    pub license: String,
    pub dependencies: BTreeMap<String, String>,
    pub supported_toolchains: Vec<String>,
    pub proof_reports: Vec<ProofReport>,
    pub archive: InfoArchive,
    pub source_repo: String,
    pub source_commit: String,
    pub source_path: String,
    /// Whether someone other than its author and the maintainer reviewed it.
    pub reviewed: bool,
    pub state: String,
    pub reason: Option<String>,
    pub published_at: String,
    /// Newest first.
    pub versions: Vec<InfoVersion>,
    /// What the proof reports establish and what they do not.
    pub proof_scope: String,
}

/// Shows a release of a can: the given version, in any state, or with none the newest
/// active version. A can the catalog does not list, or a version it does not, fails
/// resolution, as does a can with no active version when none is given.
pub fn info(p: &Payload, name: &str, version: Option<&str>) -> Result<InfoResult> {
    rack_schema::check_can_name_string(name).map_err(|e| Error::wrap(Code::InvalidArgument, e, format!("{name:?} is not a can's name")))?;
    if let Some(v) = version {
        rack_schema::check_version_string(v).map_err(|e| Error::wrap(Code::InvalidArgument, e, format!("{v:?} is not a version")))?;
    }
    let mut releases: Vec<&CanRecord> = p.cans.iter().filter(|r| r.name == name).collect();
    if releases.is_empty() {
        return Err(Error::new(Code::Resolution, format!("the catalog lists no can {name}")).with("can", name));
    }
    releases.sort_by(|a, b| {
        if rack_schema::version_less(&a.version, &b.version) {
            std::cmp::Ordering::Less
        } else if rack_schema::version_less(&b.version, &a.version) {
            std::cmp::Ordering::Greater
        } else {
            std::cmp::Ordering::Equal
        }
    });
    let chosen = match version {
        Some(v) => match releases.iter().rev().find(|r| r.version == v) {
            Some(r) => *r,
            None => return Err(Error::new(Code::Resolution, format!("the catalog lists no release {name}@{v}")).with("can", format!("{name}@{v}"))),
        },
        None => match latest_active(p).get(name) {
            Some(r) => *r,
            None => return Err(Error::new(Code::Resolution, format!("{name} has no active release: give --version to show a yanked or revoked one")).with("can", name)),
        },
    };
    Ok(InfoResult {
        catalog_sequence: p.sequence,
        name: chosen.name.clone(),
        version: chosen.version.clone(),
        owner: p.owners.get(name).cloned().unwrap_or_default(),
        publisher: chosen.owner.clone(),
        description: chosen.description.clone(),
        homepage: chosen.homepage.clone(),
        license: chosen.license.clone(),
        dependencies: chosen.dependencies.clone(),
        supported_toolchains: chosen.supported_toolchains.clone(),
        proof_reports: chosen
            .supported_toolchains
            .iter()
            .map(|toolchain| ProofReport {
                toolchain: toolchain.clone(),
                sha256: chosen.proof_report_sha256_by_toolchain.get(toolchain).cloned().unwrap_or_default(),
                url: chosen.proof_report_url_by_toolchain.get(toolchain).cloned().unwrap_or_default(),
            })
            .collect(),
        archive: InfoArchive { url: chosen.archive.url.clone(), sha256: chosen.archive.sha256.clone(), size_bytes: chosen.archive.size_bytes },
        source_repo: chosen.source_repo.clone(),
        source_commit: chosen.source_commit.clone(),
        source_path: chosen.source_path.clone(),
        reviewed: chosen.reviewed,
        state: chosen.state.as_str().to_string(),
        reason: chosen.reason.clone(),
        published_at: rack_schema::format_time(chosen.published_at),
        versions: releases.iter().rev().map(|r| InfoVersion { version: r.version.clone(), state: r.state.as_str().to_string(), reason: r.reason.clone() }).collect(),
        proof_scope: rack_schema::PROOF_TRUST_STATEMENT.to_string(),
    })
}
