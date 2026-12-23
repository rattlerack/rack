//! rack search and rack info, on the verified catalog.

use rack_failure::{Code, Error};
use rack_registry::{InfoResult, SearchResult};

use crate::json::J;
use crate::{Context, INFO_USAGE, Invocation, SEARCH_USAGE, split_command};

pub(crate) fn discover_command(ctx: &Context, inv: &Invocation) -> i32 {
    let command = inv.words[0].as_str();
    let help = if command == "info" { INFO_USAGE } else { SEARCH_USAGE };
    if inv.dashdash {
        return ctx.fail(inv.json, &Error::new(Code::InvalidArgument, format!("{command} takes no arguments after --")), help);
    }
    let valued: &[&str] = if command == "info" { &["--version"] } else { &[] };
    let line = match split_command(&inv.words[1..], valued, &[]) {
        Ok(l) => l,
        Err(e) => return ctx.fail(inv.json, &e, help),
    };
    if command == "search" && line.args.len() > 1 {
        return ctx.fail(inv.json, &Error::new(Code::InvalidArgument, "search takes at most one query; quote a query with spaces"), help);
    }
    if command == "info" && line.args.len() != 1 {
        return ctx.fail(inv.json, &Error::new(Code::InvalidArgument, "info takes one can's name"), help);
    }
    let m = match ctx.manager(inv.json) {
        Ok(m) => m,
        Err(e) => return ctx.fail(inv.json, &e, ""),
    };
    let cat = match m.catalog(ctx.cancel, inv.offline) {
        Ok(c) => c,
        Err(e) => return ctx.fail(inv.json, &e, ""),
    };
    if inv.offline {
        ctx.err(&format!(
            "rack: from cached catalog {}, issued {}; offline, rack cannot learn of later yanks or revocations\n",
            cat.parsed.sequence,
            rack_schema::format_time(cat.parsed.issued_at)
        ));
    }
    if command == "search" {
        let query = line.args.first().map(String::as_str).unwrap_or("");
        return match rack_registry::search(&cat.parsed, query) {
            Ok(res) => ctx.succeed(inv.json, search_json(&res), &search_text(&res)),
            Err(e) => ctx.fail(inv.json, &e, help),
        };
    }
    let version = line.values.get("--version").map(String::as_str).filter(|v| !v.is_empty());
    match rack_registry::info(&cat.parsed, &line.args[0], version) {
        Ok(res) => ctx.succeed(inv.json, info_json(&res), &info_text(&res)),
        Err(e) => ctx.fail(inv.json, &e, ""),
    }
}

fn search_json(res: &SearchResult) -> J {
    let cans = J::Arr(
        res.cans
            .iter()
            .map(|p| J::obj([("name", J::str(&p.name)), ("description", J::str(&p.description)), ("latest", J::str(&p.latest)), ("supportedSdks", J::strs(&p.supported_sdks))]))
            .collect(),
    );
    J::obj([("catalogSequence", J::Int(res.catalog_sequence)), ("cans", cans), ("truncated", J::Bool(res.truncated))])
}

fn search_text(res: &SearchResult) -> String {
    let mut b = String::new();
    if res.cans.is_empty() {
        b.push_str("no can matches\n");
    }
    for p in &res.cans {
        b.push_str(&format!("{} {}  {}  (SDK {})\n", p.name, p.latest, p.description, p.supported_sdks.join(", ")));
    }
    if res.truncated {
        b.push_str(&format!("more than {} cans match: narrow the query\n", rack_registry::MAX_SEARCH_RESULTS));
    }
    b
}

fn info_json(r: &InfoResult) -> J {
    J::obj([
        ("catalogSequence", J::Int(r.catalog_sequence)),
        ("name", J::str(&r.name)),
        ("version", J::str(&r.version)),
        ("owner", J::str(&r.owner)),
        ("publisher", J::str(&r.publisher)),
        ("description", J::str(&r.description)),
        ("homepage", J::str(&r.homepage)),
        ("license", J::str(&r.license)),
        ("dependencies", J::map(&r.dependencies)),
        ("supportedSdks", J::strs(&r.supported_sdks)),
        ("proofReports", J::Arr(r.proof_reports.iter().map(|p| J::obj([("sdk", J::str(&p.sdk)), ("sha256", J::str(&p.sha256)), ("url", J::str(&p.url))])).collect())),
        ("archive", J::obj([("url", J::str(&r.archive.url)), ("sha256", J::str(&r.archive.sha256)), ("sizeBytes", J::Int(r.archive.size_bytes))])),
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

fn info_text(r: &InfoResult) -> String {
    let mut b = format!("{} {} ({})\n", r.name, r.version, r.state);
    if let Some(reason) = &r.reason {
        b.push_str(&format!("  reason:       {reason}\n"));
    }
    b.push_str(&format!("  {}\n", r.description));
    b.push_str(&format!("  owner:        {} (published by {} at {})\n", r.owner, r.publisher, r.published_at));
    b.push_str(&format!("  homepage:     {}\n", r.homepage));
    b.push_str(&format!("  licence:      {}\n", r.license));
    let deps: Vec<String> = r.dependencies.iter().map(|(n, v)| format!("{n} >= {v}")).collect();
    b.push_str(&format!("  dependencies: {}\n", if deps.is_empty() { "none".to_string() } else { deps.join(", ") }));
    b.push_str(&format!("  archive:      {}\n                sha256 {}, {} bytes\n", r.archive.url, r.archive.sha256, r.archive.size_bytes));
    b.push_str(&format!("  source:       {} at {}\n", r.source_path, r.source_commit));
    b.push_str(&format!("  review:       {}\n", if r.reviewed { "by someone other than its author and the maintainer" } else { rack_registry::NOT_REVIEWED }));
    for p in &r.proof_reports {
        b.push_str(&format!("  checked with SDK {}: proof report {}\n                sha256 {}\n", p.sdk, p.url, p.sha256));
    }
    let versions: Vec<String> = r.versions.iter().map(|v| format!("{} ({})", v.version, v.state)).collect();
    b.push_str(&format!("  versions:     {}\n", versions.join(", ")));
    b.push_str(&format!("\n{}\n", r.proof_scope));
    b
}
