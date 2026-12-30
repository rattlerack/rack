//! What a project names in [downloads] (sections 7.1 and 8.3): fetched for its build script, which is told the folder of each by a variable,
//! and for the files that it installs.

use std::collections::BTreeMap;
use std::path::PathBuf;

use rack_failure::{Code, Error, Result};
use rack_schema::{Download, Manifest};
use rack_transport::InUse;

use crate::consumer::Env;

/// The downloads of a project that are for this computer's system, by name.
pub(crate) fn here<'a>(e: &Env, m: &'a Manifest) -> impl Iterator<Item = (&'a String, &'a Download)> {
    let platform = e.manager.host.platform();
    let system = platform.split('-').next().unwrap_or_default().to_string();
    m.several.downloads.iter().filter(move |(_, d)| d.system.as_ref().is_none_or(|s| *s == system))
}

fn wanted(d: &Download) -> rack_transport::Download<'_> {
    rack_transport::Download { url: &d.url, sha256: &d.sha256, file: d.file_name(), unpack: d.unpack }
}

/// The folder of one that is for this computer.
pub(crate) fn folder(e: &Env, d: &Download) -> PathBuf {
    e.manager.downloads().folder(wanted(d))
}

/// The variables that tell a build script where the downloads of its project lie.
pub(crate) fn variables(e: &Env, m: &Manifest) -> BTreeMap<String, String> {
    here(e, m).map(|(name, d)| (format!("RACK_DOWNLOAD_{}", name.to_uppercase()), folder(e, d).to_string_lossy().into_owned())).collect()
}

/// Has the downloads of a project there, whole, for as long as what this returns is kept. It fetches those that are missing, unless
/// the command is offline.
pub(crate) fn ready(e: &Env, m: &Manifest, offline: bool) -> Result<Vec<InUse>> {
    let all = e.manager.downloads();
    let one = |(name, d): (&String, &Download)| {
        let what = format!("{name} of {}", m.name);
        if offline {
            return all.at_hand(wanted(d))?.ok_or_else(|| Error::new(Code::CacheMiss, format!("the download {what} is not in the cache, or was changed there: run `rack fetch` online first")).with("url", &d.url));
        }
        all.get(e.cancel, &e.manager.download_policy(), &e.progress, &what, wanted(d))
    };
    here(e, m).map(one).collect()
}
