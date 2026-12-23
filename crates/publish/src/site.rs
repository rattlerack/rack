//! The static site (sections 8.6 and 13.3): the registry's index, a page per can, the
//! search index, a stylesheet and every signed snapshot. Its pages are escaped as Go's
//! html/template escapes each place a value goes: element text,
//! and a URL attribute, filtered at its start and normalized.

use std::collections::BTreeMap;
use std::fs;
use std::path::Path;

use rack_failure::{Code, Error, Result};
use rack_schema::{CanRecord, Payload, Status, Value, format_time, m};

use crate::policy::{policy_error, RULE_CAPACITY};
use crate::snapshot::{envelope_size, prepare_out};
use crate::state::{State, create_file};

/// The site's paths: the catalog's latest envelope and every snapshot by sequence, and the
/// search index.
pub const LATEST_PATH: &str = "catalog/latest.json";
pub const SEARCH_INDEX_PATH: &str = "search-index.json";

/// The most the static site may hold, every snapshot ever issued included (sections 7.4 and
/// N09).
pub const MAX_SITE_BYTES: i64 = 900 << 20;

/// The site path of a signed snapshot.
pub fn snapshot_path(sequence: i64) -> String {
    format!("catalog/snapshots/{}", snapshot_file(sequence))
}

/// The file name of a signed snapshot.
pub fn snapshot_file(sequence: i64) -> String {
    format!("{sequence}.json")
}

/// The static site's files, by path, without the newest snapshot's envelope: that is added at
/// deployment, once signed, as catalog/latest.json and catalog/snapshots/N.json.
#[derive(Debug, Clone, Default)]
pub struct Site {
    pub files: BTreeMap<String, Vec<u8>>,
    /// The size of the two envelope files still to come.
    pub reserved: i64,
}

impl Site {
    /// The site's size once deployed.
    pub fn size(&self) -> i64 {
        self.reserved + self.files.values().map(|d| d.len() as i64).sum::<i64>()
    }

    /// Writes the site's files under `dir`, which must not exist or be empty.
    pub fn write(&self, dir: &Path) -> Result<()> {
        prepare_out(dir)?;
        for (p, data) in &self.files {
            let target = dir.join(p);
            let parent = target.parent().unwrap_or(dir);
            fs::create_dir_all(parent).map_err(|e| Error::wrap(Code::Io, e, format!("cannot create {}", parent.display())))?;
            create_file(&target, data, 0o644)?;
        }
        Ok(())
    }
}

/// A can's newest active release, if it has one.
pub fn latest_active(releases: &[&CanRecord]) -> Option<usize> {
    let mut latest: Option<usize> = None;
    for (i, r) in releases.iter().enumerate() {
        if r.state == Status::Active && latest.is_none_or(|l| rack_schema::version_less(&releases[l].version, &r.version)) {
            latest = Some(i);
        }
    }
    latest
}

// --- html/template's escaping --------------------------------------------------------------

/// Element text and attribute values: html/template's htmlEscaper and attrEscaper.
fn html(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '\0' => out.push('\u{FFFD}'),
            '"' => out.push_str("&#34;"),
            '&' => out.push_str("&amp;"),
            '\'' => out.push_str("&#39;"),
            '+' => out.push_str("&#43;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            c => out.push(c),
        }
    }
    out
}

/// html/template's urlNormalizer: what a URL must not hold raw, percent-encoded, keeping valid
/// escapes.
fn url_normalize(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len() + 16);
    for (i, &c) in b.iter().enumerate() {
        let keep = match c {
            b'!' | b'#' | b'$' | b'&' | b'*' | b'+' | b',' | b'/' | b':' | b';' | b'=' | b'?' | b'@' | b'[' | b']' => true,
            b'-' | b'.' | b'_' | b'~' => true,
            b'%' => i + 2 < b.len() && b[i + 1].is_ascii_hexdigit() && b[i + 2].is_ascii_hexdigit(),
            c => c.is_ascii_alphanumeric(),
        };
        if keep {
            out.push(c);
        } else {
            out.extend_from_slice(format!("%{c:02x}").as_bytes());
        }
    }
    String::from_utf8(out).expect("percent-encoding keeps UTF-8")
}

/// A value at the start of a URL attribute: filtered to http, https or mailto (or none),
/// normalized, then escaped for the attribute.
fn url_start(s: &str) -> String {
    let safe = match s.split_once(':') {
        Some((protocol, _)) if !protocol.contains('/') => ["http", "https", "mailto"].iter().any(|p| p.eq_ignore_ascii_case(protocol)),
        _ => true,
    };
    if safe { html(&url_normalize(s)) } else { "#ZgotmplZ".to_string() }
}

/// A value inside a URL attribute, after its start: normalized, then escaped for the attribute.
fn url_part(s: &str) -> String {
    html(&url_normalize(s))
}

// --- the pages ----------------------------------------------------------------------------

struct CanRow {
    name: String,
    latest: String,
    description: String,
    license: String,
    status: String,
    owner: String,
    sdks: Vec<String>,
}

struct Page<'a> {
    title: &'a str,
    root: &'a str,
    payload: &'a Payload,
    issued: String,
    key_id: String,
}

const NOTICE: &str = "<p class=\"notice\"><strong>Independent and experimental.</strong> RattleRack is independent, community-operated tooling, not affiliated with or endorsed by Rattle's authors, and this is not an official Rattle registry. Rattle is an experimental research language: a proof this registry reports was checked by that research toolchain under the trust assumptions its proof report states, and is not a production-safety guarantee.</p>\n";

fn head(p: &Page, out: &mut String) {
    out.push_str("<!DOCTYPE html>\n<html lang=\"en\">\n<head>\n<meta charset=\"utf-8\">\n<meta name=\"viewport\" content=\"width=device-width, initial-scale=1\">\n");
    out.push_str(&format!("<title>{}</title>\n", html(p.title)));
    out.push_str(&format!("<link rel=\"stylesheet\" href=\"{}style.css\">\n</head>\n<body>\n", url_start(p.root)));
    out.push_str(&format!("<header><a href=\"{}index.html\">RattleRack registry</a></header>\n<main>\n", url_start(p.root)));
    out.push_str(NOTICE);
}

fn foot(p: &Page, out: &mut String) {
    out.push_str(&format!(
        "</main>\n<footer>Catalog sequence {}, issued {}. Signed with key {}.</footer>\n</body>\n</html>\n",
        p.payload.sequence,
        html(&p.issued),
        html(&p.key_id)
    ));
}

fn index_page(p: &Page, install: &str, rows: &[CanRow]) -> String {
    let mut out = String::new();
    head(p, &mut out);
    out.push_str("<h1>RattleRack registry</h1>\n");
    out.push_str(&format!(
        "<p><a href=\"{}\">Install rack and an SDK</a>. Search with <code>rack search</code> or use the <a href=\"{}\">search index</a>; the signed catalog is <a href=\"catalog/latest.json\">catalog/latest.json</a>.</p>\n",
        url_start(install),
        url_start(SEARCH_INDEX_PATH)
    ));
    out.push_str("<h2>SDKs</h2>\n<table>\n<thead><tr><th>SDK</th><th>Target</th><th>Status</th><th>Archive</th><th>Notes</th></tr></thead>\n<tbody>\n");
    for s in &p.payload.sdks {
        out.push_str(&format!(
            "<tr><td>{}</td><td>{}</td><td>{}</td><td><a href=\"{}\">archive</a> <code>sha256 {}</code></td><td>{}</td></tr>\n",
            html(&s.id),
            html(&s.target),
            html(s.status.as_str()),
            url_start(&s.archive.url),
            html(&s.archive.sha256),
            html(&s.notes)
        ));
    }
    out.push_str("</tbody>\n</table>\n<h2>Cans</h2>\n<p>A rattle can (a can, for short) is a Rattle library published here: its source, specifications and proofs, in one archive that never changes, every proof checked before it is published and again when you build with it.</p>\n");
    if rows.is_empty() {
        out.push_str("<p>No can is published yet.</p>");
    } else {
        out.push_str("<table>\n<thead><tr><th>Can</th><th>Latest</th><th>Description</th><th>Licence</th><th>SDKs</th><th>Status</th></tr></thead>\n<tbody>\n");
        for r in rows {
            let sdks = r.sdks.iter().map(|s| html(s)).collect::<Vec<_>>().join(", ");
            out.push_str(&format!(
                "<tr><td><a href=\"cans/{}/index.html\">{}</a></td><td>{}</td><td>{}</td><td>{}</td><td>{sdks}</td><td>{}</td></tr>\n",
                url_part(&r.name),
                html(&r.name),
                html(&r.latest),
                html(&r.description),
                html(&r.license),
                html(&r.status)
            ));
        }
        out.push_str("</tbody>\n</table>");
    }
    out.push('\n');
    foot(p, &mut out);
    out
}

fn can_page(p: &Page, row: &CanRow, homepage: &str, source_repo: &str, releases: &[&CanRecord]) -> String {
    let mut out = String::new();
    head(p, &mut out);
    out.push_str(&format!("<h1>{}</h1>\n<p>{}</p>\n<dl>\n", html(&row.name), html(&row.description)));
    out.push_str(&format!("<dt>Owner</dt><dd>{}</dd>\n", html(&row.owner)));
    out.push_str(&format!("<dt>Homepage</dt><dd><a href=\"{}\">{}</a></dd>\n", url_start(homepage), html(homepage)));
    out.push_str(&format!("<dt>Licence</dt><dd>{}</dd>\n", html(&row.license)));
    out.push_str(&format!("<dt>Latest active version</dt><dd>{}</dd>\n", html(&row.latest)));
    out.push_str(&format!("<dt>Install</dt><dd><code>rack add {}@VERSION</code></dd>\n</dl>\n", html(&row.name)));
    out.push_str(&format!("<p class=\"notice\">{}</p>\n<h2>Versions</h2>\n", html(rack_schema::PROOF_TRUST_STATEMENT)));
    for r in releases.iter().rev() {
        out.push_str(&format!("<section>\n<h3>{} <span class=\"status\">{}</span></h3>\n", html(&r.version), html(r.state.as_str())));
        if let Some(reason) = r.reason.as_deref().filter(|r| !r.is_empty()) {
            out.push_str(&format!("<p>Reason: {}</p>", html(reason)));
        }
        out.push_str("\n<dl>\n");
        out.push_str(&format!("<dt>Published</dt><dd>{} by {}</dd>\n", html(&format_time(r.published_at)), html(&r.owner)));
        out.push_str(&format!("<dt>Licence</dt><dd>{}</dd>\n", html(&r.license)));
        let deps: Vec<String> = r.dependencies.iter().map(|(d, v)| html(&format!("{d} ≥ {v}"))).collect();
        out.push_str(&format!("<dt>Dependencies</dt><dd>{}</dd>\n", if deps.is_empty() { "none".to_string() } else { deps.join(", ") }));
        out.push_str(&format!(
            "<dt>Archive</dt><dd><a href=\"{}\">source archive</a>, {} bytes, <code>sha256 {}</code></dd>\n",
            url_start(&r.archive.url),
            r.archive.size_bytes,
            html(&r.archive.sha256)
        ));
        let source = format!("{source_repo}/tree/{}/{}", r.source_commit, r.source_path);
        out.push_str(&format!("<dt>Source</dt><dd><a href=\"{}\">{} at {}</a></dd>\n", url_start(&source), html(&r.source_path), html(&r.source_commit)));
        if !r.reviewed {
            out.push_str(&format!("<dt>Review</dt><dd>{}</dd>\n", html(rack_registry::NOT_REVIEWED)));
        }
        out.push_str("<dt>Checked SDKs</dt><dd><ul>");
        for sdk in &r.supported_sdks {
            let url = r.proof_report_url_by_sdk.get(sdk).map(String::as_str).unwrap_or("");
            let sha = r.proof_report_sha256_by_sdk.get(sdk).map(String::as_str).unwrap_or("");
            out.push_str(&format!("<li>SDK {}: <a href=\"{}\">proof report</a> <code>sha256 {}</code></li>", html(sdk), url_start(url), html(sha)));
        }
        out.push_str("</ul></dd>\n</dl>\n</section>\n");
    }
    foot(p, &mut out);
    out
}

const STYLESHEET: &str = "body { font-family: system-ui, sans-serif; margin: 0 auto; max-width: 72rem; padding: 1rem; line-height: 1.5; color: #1b1b1b; }
header { font-weight: 600; margin-bottom: 1rem; }
.notice { border-left: 4px solid #b26b00; background: #fff6e5; padding: 0.5rem 1rem; }
table { border-collapse: collapse; width: 100%; }
th, td { border-bottom: 1px solid #ddd; padding: 0.3rem 0.5rem; text-align: left; vertical-align: top; }
code { font-size: 0.85em; word-break: break-all; }
.status { font-size: 0.8em; text-transform: uppercase; color: #555; }
footer { margin-top: 2rem; font-size: 0.85em; color: #555; }
";

/// Generates the static site for a payload (sections 8.6 and 13.3): an escaped HTML index of
/// SDKs and cans, a page per can with every version, its status, licence, dependencies,
/// archive, source and proof reports, the search index, a stylesheet, and every earlier signed
/// snapshot. It fails when the site, with the payload's two envelope files, would pass 900 MiB.
pub fn build_site(s: &State, p: &Payload, payload: &[u8]) -> Result<Site> {
    let mut site = Site { files: BTreeMap::new(), reserved: 2 * envelope_size(payload.len()) as i64 };
    for snap in &s.snapshots {
        site.files.insert(snapshot_path(snap.parsed.sequence), snap.envelope.clone());
    }
    let key_id = s.root().key_id();
    let page = |title: &'static str, root: &'static str| Page { title, root, payload: p, issued: format_time(p.issued_at), key_id: key_id.clone() };

    let mut groups: BTreeMap<&str, Vec<&CanRecord>> = BTreeMap::new();
    for r in &p.cans {
        groups.entry(&r.name).or_default().push(r);
    }
    let mut rows = Vec::new();
    let mut index = Vec::new();
    for (name, releases) in &mut groups {
        releases.sort_by(|a, b| {
            if rack_schema::version_less(&a.version, &b.version) {
                std::cmp::Ordering::Less
            } else if rack_schema::version_less(&b.version, &a.version) {
                std::cmp::Ordering::Greater
            } else {
                std::cmp::Ordering::Equal
            }
        });
        let latest = latest_active(releases);
        let (shown, latest_text, status) = match latest {
            Some(i) => (releases[i], releases[i].version.clone(), Status::Active.as_str().to_string()),
            None => {
                let last = releases[releases.len() - 1];
                (last, "none active".to_string(), format!("{} {}", last.version, last.state.as_str()))
            }
        };
        let row = CanRow {
            name: name.to_string(),
            latest: latest_text,
            description: shown.description.clone(),
            license: shown.license.clone(),
            status: if shown.reviewed { status } else { format!("{status}, not reviewed") },
            owner: p.owners.get(*name).cloned().unwrap_or_default(),
            sdks: shown.supported_sdks.clone(),
        };
        let title = format!("{name} — RattleRack registry");
        let mut pg = page("", "../../");
        pg.title = &title;
        let html = can_page(&pg, &row, &shown.homepage, &s.config.source_repo, releases);
        site.files.insert(format!("cans/{name}/index.html"), html.into_bytes());
        rows.push(row);

        if let Some(i) = latest {
            let l = releases[i];
            index.push(Value::obj(vec![
                m("name", Value::str(*name)),
                m("description", Value::str(&l.description)),
                m("latest", Value::str(&l.version)),
                m("license", Value::str(&l.license)),
                m("supportedSdks", Value::arr(l.supported_sdks.iter().map(Value::str).collect())),
            ]));
        }
    }
    let install = format!("{}#readme", s.config.source_repo);
    site.files.insert("index.html".into(), index_page(&page("RattleRack registry", ""), &install, &rows).into_bytes());
    site.files.insert("style.css".into(), STYLESHEET.as_bytes().to_vec());
    let search = rack_schema::canonical(&Value::obj(vec![m("schema", Value::int(1)), m("catalogSequence", Value::int(p.sequence)), m("cans", Value::arr(index))]))
        .map_err(|e| Error::wrap(Code::Internal, e, "cannot encode the search index"))?;
    site.files.insert(SEARCH_INDEX_PATH.into(), search);
    let size = site.size();
    if size > MAX_SITE_BYTES {
        return Err(policy_error(RULE_CAPACITY, "", format!("the site would have {size} bytes, more than {MAX_SITE_BYTES}: publication is refused rather than dropping history")));
    }
    Ok(site)
}
