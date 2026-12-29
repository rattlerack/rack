//! rack search and rack info, on the verified catalog, and what there is to choose of it.

use rack_failure::Result;
use rack_registry::{InfoResult, SearchResult, compare_versions};
use rack_schema::{Payload, Status};
use rack_terminal::{Choice, Paint, Style};
use rack_trust::Catalog;

use crate::json::J;
use crate::speak::{Answer, Session};

/// The cans with an active release, by name, each with what its newest one is.
pub(crate) fn cans(p: &Payload) -> Vec<Choice> {
    let mut newest: std::collections::BTreeMap<&str, &rack_schema::CanRecord> = Default::default();
    for r in p.cans.iter().filter(|r| r.state == Status::Active) {
        let n = newest.entry(&r.name).or_insert(r);
        if compare_versions(&r.version, &n.version).is_gt() {
            *n = r;
        }
    }
    newest.into_iter().map(|(name, r)| Choice { value: name.into(), what: format!("{}, {}", r.description, r.version) }).collect()
}

/// The active releases of a can that were checked with a toolchain, the newest first.
pub(crate) fn versions(p: &Payload, name: &str, toolchain: &str) -> Vec<Choice> {
    let mut all: Vec<_> = p.cans.iter().filter(|r| r.name == name && r.state == Status::Active && r.supported_toolchains.iter().any(|s| s == toolchain)).collect();
    all.sort_by(|a, b| compare_versions(&b.version, &a.version));
    let what = |i: usize| if i == 0 { "the newest".to_string() } else { String::new() };
    all.iter().enumerate().map(|(i, r)| Choice { value: r.version.clone(), what: what(i) }).collect()
}

/// The catalog a command shows, telling what one that is offline cannot know.
fn catalog(s: &Session) -> Result<Catalog> {
    let cat = s.manager()?.catalog(s.ctx.cancel, s.global.offline)?;
    if s.global.offline {
        s.progress.note(format!("from cached catalog {}, issued {}; offline, rack cannot learn of later yanks or revocations", cat.parsed.sequence, rack_schema::format_time(cat.parsed.issued_at)));
    }
    Ok(cat)
}

pub(crate) fn search(s: &Session) -> Result<Answer> {
    let res = rack_registry::search(&catalog(s)?.parsed, s.line.one("query").unwrap_or(""))?;
    Ok(Answer::shows(search_json(&res), search_text(&res, s.styles.out)))
}

pub(crate) fn info(s: &Session) -> Result<Answer> {
    // What cannot be asked for is refused before the catalog is.
    if s.line.one("name").is_none() && !s.asks() {
        return Err(s.missing("name", vec![]));
    }
    let cat = catalog(s)?;
    let name = s.choose("name", "a can", false, "the catalog lists no can", || Ok(cans(&cat.parsed)))?;
    let mut res = rack_registry::info(&cat.parsed, &name, s.line.one("version").filter(|v| !v.is_empty()))?;
    // Where rack fetches them, which a record made before the registry moved does not say.
    let root = &s.manager()?.root;
    for url in res.proof_reports.iter_mut().map(|p| &mut p.url).chain([&mut res.archive.url]) {
        *url = root.can_url(url);
    }
    let record = cat.parsed.cans.iter().find(|r| r.name == res.name && r.version == res.version).expect("the release just shown");
    let kind = rack_workflow::can_kind(&crate::project::workflow_env(s.ctx, s.manager()?)?, record, s.global.offline);
    if let Err(why) = &kind {
        s.progress.note(format!("whether it is a library or a program is not known here, since only its source says so: {why}"));
    }
    let kind = kind.ok();
    Ok(Answer::shows(info_json(&res, &kind), info_text(&res, kind.as_deref(), s.styles.out, s.verbose())))
}

fn search_json(res: &SearchResult) -> J {
    let cans = J::Arr(
        res.cans
            .iter()
            .map(|p| J::obj([("name", J::str(&p.name)), ("description", J::str(&p.description)), ("latest", J::str(&p.latest)), ("supportedToolchains", J::strs(&p.supported_toolchains))]))
            .collect(),
    );
    J::obj([("catalogSequence", J::Int(res.catalog_sequence)), ("cans", cans), ("truncated", J::Bool(res.truncated))])
}

fn search_text(res: &SearchResult, style: Style) -> String {
    let mut b = String::new();
    if res.cans.is_empty() {
        b.push_str("no can matches\n");
    }
    for p in &res.cans {
        b.push_str(&format!("{} {}  {}  (toolchain {})\n", style.paint(Paint::Name, &p.name), p.latest, p.description, p.supported_toolchains.join(", ")));
    }
    if res.truncated {
        b.push_str(&format!("more than {} cans match: narrow the query\n", rack_registry::MAX_SEARCH_RESULTS));
    }
    b
}

fn info_json(r: &InfoResult, kind: &Option<String>) -> J {
    let asks = rack_licenses::Asks::of(&r.license);
    J::obj([
        ("catalogSequence", J::Int(r.catalog_sequence)),
        ("name", J::str(&r.name)),
        ("version", J::str(&r.version)),
        ("kind", J::opt(kind)),
        ("owner", J::str(&r.owner)),
        ("publisher", J::str(&r.publisher)),
        ("description", J::str(&r.description)),
        ("homepage", J::str(&r.homepage)),
        ("license", J::str(&r.license)),
        ("licenseAsks", J::strs(&asks.asking)),
        ("licenseUnknown", J::strs(&asks.unknown)),
        ("dependencies", J::map(&r.dependencies)),
        ("supportedToolchains", J::strs(&r.supported_toolchains)),
        ("proofReports", J::Arr(r.proof_reports.iter().map(|p| J::obj([("toolchain", J::str(&p.toolchain)), ("sha256", J::str(&p.sha256)), ("url", J::str(&p.url))])).collect())),
        ("archive", J::obj([("url", J::str(&r.archive.url)), ("sha256", J::str(&r.archive.sha256)), ("sizeBytes", J::Int(r.archive.size_bytes))])),
        ("sourceRepo", J::str(&r.source_repo)),
        ("sourceCommit", J::str(&r.source_commit)),
        ("sourcePath", J::str(&r.source_path)),
        ("reviewed", J::Bool(r.reviewed)),
        ("state", J::str(&r.state)),
        ("reason", J::opt(&r.reason)),
        ("publishedAt", J::str(&r.published_at)),
        ("versions", J::Arr(r.versions.iter().map(|v| J::obj([("version", J::str(&v.version)), ("state", J::str(&v.state)), ("reason", J::opt(&v.reason))])).collect())),
        ("proofScope", J::str(&r.proof_scope)),
    ])
}

fn info_text(r: &InfoResult, kind: Option<&str>, style: Style, verbose: bool) -> String {
    let mut b = format!("{} {} ({})\n", style.paint(Paint::Name, &r.name), r.version, r.state);
    if let Some(reason) = &r.reason {
        b.push_str(&format!("  reason:       {reason}\n"));
    }
    b.push_str(&format!("  {}\n", r.description));
    let release = format!("{}@{}", r.name, r.version);
    match kind {
        Some("bin") => b.push_str(&format!("  a program:    `rack install {release}` builds it here and puts it on PATH\n")),
        Some(_) => b.push_str(&format!("  a library:    `rack add {release}` adds it to a project\n")),
        None => {}
    }
    b.push_str(&format!("  owner:        {} (published by {} at {})\n", r.owner, r.publisher, r.published_at));
    b.push_str(&format!("  homepage:     {}\n", r.homepage));
    b.push_str(&format!("  licence:      {}\n", r.license));
    let asks = rack_licenses::Asks::of(&r.license);
    if !asks.asking.is_empty() {
        b.push_str("                it asks something of whoever passes on a program made with the can\n");
    } else if !asks.unknown.is_empty() {
        b.push_str(&format!("                this rack does not know what {} asks\n", asks.unknown.join(" and ")));
    }
    let deps: Vec<String> = r.dependencies.iter().map(|(n, v)| format!("{n} >= {v}")).collect();
    b.push_str(&format!("  dependencies: {}\n", if deps.is_empty() { "none".to_string() } else { deps.join(", ") }));
    if verbose {
        b.push_str(&format!("  archive:      {}\n                sha256 {}, {} bytes\n", r.archive.url, r.archive.sha256, r.archive.size_bytes));
    }
    let folder = if r.source_path == rack_schema::ROOT_FOLDER { String::new() } else { format!(", folder {}", r.source_path) };
    b.push_str(&format!("  source:       {}{folder}\n", r.source_repo));
    if verbose {
        b.push_str(&format!("                commit {}\n", r.source_commit));
    }
    b.push_str(&format!("  review:       {}\n", if r.reviewed { "by someone other than its author and the maintainer" } else { rack_registry::NOT_REVIEWED }));
    for p in &r.proof_reports {
        b.push_str(&format!("  checked with: toolchain {}\n", p.toolchain));
        if verbose {
            b.push_str(&format!("                proof report {}\n                sha256 {}\n", p.url, p.sha256));
        }
    }
    let versions: Vec<String> = r.versions.iter().map(|v| format!("{} ({})", v.version, v.state)).collect();
    b.push_str(&format!("  versions:     {}\n", versions.join(", ")));
    b.push_str(&format!("\n{}\n", r.proof_scope));
    b
}
